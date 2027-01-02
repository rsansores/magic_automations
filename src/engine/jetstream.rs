//! The trigger on events in NATS JetStream (the `jetstream` feature): a
//! durable consumer of a stream of the engine's own, which sources the
//! events' streams — the CloudEvents a [magic_events] relay publishes, or
//! any other publisher's in its binary mode, from one stream or several —
//! and keeps each message until the engine has handled it.
//!
//! Each event runs only its owner's rules. The owner is where the event's
//! type, registered with the engine
//! ([`Builder::event`](super::Builder::event)), says it is
//! ([`EventType::owner`](super::EventType::owner)); for any other event,
//! the CloudEvents extension attribute `owner` — the header
//! [`OWNER_HEADER`], `ce-owner`, as every attribute in binary mode — unless
//! the application reads it otherwise ([`Listener::owner`]): from a token
//! of the subject, say, where its publisher names the tenant. A message
//! with no owner is acknowledged and logged, and runs no rule.
//!
//! The engine's stream keeps a message while a consumer still has to
//! acknowledge it (interest retention), and no longer than its `max_age`: an
//! engine away longer misses what expired. The events' streams are left as
//! they are, for their other readers.
//!
//! [magic_events]: https://github.com/rsansores/magic_events

use super::walk::is_slow;
use super::{Engine, Error, Event, OwnerAt};
use async_nats::jetstream::consumer::{pull, AckPolicy, Consumer};
use async_nats::jetstream::context::GetStreamErrorKind;
use async_nats::jetstream::stream::{Config, RetentionPolicy, Source, StorageType};
use async_nats::jetstream::{AckKind, Context, ErrorCode, Message};
use async_nats::HeaderMap;
use futures_util::StreamExt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// The header of an event's owner ([`Event::owner`]): the CloudEvents
/// extension attribute `owner`, in binary mode. Its value is the owner as
/// [`Rule::owner`](super::Rule::owner) names it, percent-encoded as every
/// `ce-` header.
pub const OWNER_HEADER: &str = "ce-owner";

/// How long the broker waits for an acknowledgement before it delivers an
/// event again: a handler still at work says so every [`PROGRESS_EVERY`].
const ACK_WAIT: Duration = Duration::from_secs(30);

/// How often a handler still at work tells the broker it is.
const PROGRESS_EVERY: Duration = Duration::from_secs(10);

/// The first wait before an event the engine failed on is delivered again;
/// it doubles with each delivery, up to [`LONGEST_WAIT`].
const FIRST_WAIT: Duration = Duration::from_secs(1);

/// The longest wait before an event the engine failed on is delivered again.
const LONGEST_WAIT: Duration = Duration::from_secs(60);

/// The same of an event whose rows took too long to read: each delivery reads
/// them again, as long as a read may take, while every other event waits. A
/// few of them, and the engine gives it up an hour after the first.
const FIRST_SLOW_WAIT: Duration = Duration::from_secs(60);
const LONGEST_SLOW_WAIT: Duration = Duration::from_secs(30 * 60);

/// How long an event the engine failed on, delivered again `redelivered`
/// times already, waits to be once more: `slow` if its rows took too long to
/// read.
fn wait_before(redelivered: u32, slow: bool) -> Duration {
    let (first, longest) = match slow {
        true => (FIRST_SLOW_WAIT, LONGEST_SLOW_WAIT),
        false => (FIRST_WAIT, LONGEST_WAIT),
    };
    first.saturating_mul(1 << redelivered.min(16)).min(longest)
}

/// The engine's stream, the streams it sources and its consumer.
///
/// ```no_run
/// use magic_automations::engine::{jetstream::Listener, Engine};
/// use std::time::Duration;
///
/// # async fn run(engine: Engine, nats: async_nats::Client) -> Result<(), magic_automations::engine::Error> {
/// let jetstream = async_nats::jetstream::new(nats);
/// Listener::new("AUTOMATIONS", "SHOP_EVENTS")
///     .max_age(Duration::from_secs(3 * 24 * 60 * 60))
///     .listen(&jetstream, &engine)
///     .await
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Listener {
    name: String,
    sources: Vec<Sourced>,
    durable: String,
    max_age: Duration,
    owner: Option<OwnerOf>,
}

/// A stream the engine's sources, and the subjects of it it takes: every
/// one when no filter.
#[derive(Debug, Clone, PartialEq)]
struct Sourced {
    stream: String,
    filter: Option<String>,
}

/// How a listener reads an event's owner off its message, when not from
/// [`OWNER_HEADER`].
#[derive(Clone)]
struct OwnerOf(Arc<ReadOwner>);

/// A function that reads an event's owner off its message.
type ReadOwner =
    dyn Fn(&async_nats::Message) -> Option<String> + Send + Sync + std::panic::RefUnwindSafe;

impl std::fmt::Debug for OwnerOf {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnerOf(..)")
    }
}

impl Listener {
    /// The engine's stream `name`, sourcing every event of the stream
    /// `source`, read by the durable consumer `engine`, keeping a message 7
    /// days at most.
    pub fn new(name: impl Into<String>, source: impl Into<String>) -> Self {
        Listener {
            name: name.into(),
            sources: vec![Sourced {
                stream: source.into(),
                filter: None,
            }],
            durable: "engine".to_owned(),
            max_age: Duration::from_secs(7 * 24 * 60 * 60),
            owner: None,
        }
    }

    /// Only the events on subjects under `filter` (`shop_events.orders.>`)
    /// of the stream named last — by [`Listener::new`], or by
    /// [`Listener::source`].
    #[must_use]
    pub fn filter(mut self, filter: impl Into<String>) -> Self {
        if let Some(last) = self.sources.last_mut() {
            last.filter = Some(filter.into());
        }
        self
    }

    /// Every event of the stream `source` too, from the moment the engine's
    /// stream first sources it: the engine hears events from each stream
    /// named, one at a time, as they come. A stream named no more is no
    /// longer sourced once the listener sets the engine's stream up.
    ///
    /// ```
    /// use magic_automations::engine::jetstream::Listener;
    ///
    /// Listener::new("AUTOMATIONS", "CHANGES")
    ///     .source("ORDERS")
    ///     .filter("orders.*.delivered");
    /// ```
    ///
    /// # Panics
    ///
    /// When `source` is named already: a stream is sourced once.
    #[must_use]
    pub fn source(mut self, source: impl Into<String>) -> Self {
        let stream = source.into();
        assert!(
            self.sources.iter().all(|s| s.stream != stream),
            "the stream `{stream}` is sourced twice"
        );
        self.sources.push(Sourced {
            stream,
            filter: None,
        });
        self
    }

    /// The name of the durable consumer: every process of one engine reads
    /// through the one consumer, each event handled by one of them.
    #[must_use]
    pub fn durable(mut self, durable: impl Into<String>) -> Self {
        self.durable = durable.into();
        self
    }

    /// How long the engine's stream keeps a message the engine has not
    /// handled: 7 days by default.
    #[must_use]
    pub fn max_age(mut self, max_age: Duration) -> Self {
        self.max_age = max_age;
        self
    }

    /// Reads the owner of each event whose type is not registered with one
    /// ([`EventType::owner`](super::EventType::owner)) with `owner` — from
    /// its subject, its headers or its body — rather than from
    /// [`OWNER_HEADER`]: for a
    /// publisher that names the owner otherwise, as a
    /// [magic_events](https://github.com/rsansores/magic_events) event whose
    /// subject holds its tenant. What `owner` answers is the owner as it
    /// is, not percent-decoded; `None`, or an empty owner, is no owner: the
    /// event runs no rule.
    ///
    /// ```
    /// use magic_automations::engine::jetstream::Listener;
    ///
    /// // `subject = "customers.{tenant}.{id}.paid"`, under the relay's
    /// // prefix, a token of its own: `shop_events.customers.<tenant>.<id>.paid`.
    /// Listener::new("AUTOMATIONS", "SHOP_EVENTS")
    ///     .owner(|message| message.subject.split('.').nth(2).map(str::to_owned));
    /// ```
    #[must_use]
    pub fn owner(
        mut self,
        owner: impl Fn(&async_nats::Message) -> Option<String>
            + Send
            + Sync
            + std::panic::RefUnwindSafe
            + 'static,
    ) -> Self {
        self.owner = Some(OwnerOf(Arc::new(owner)));
        self
    }

    /// Hands every event to [`Engine::handle`], one at a time, in order:
    /// acknowledged once handled, delivered again after a backoff (1 s,
    /// doubling, up to a minute; 1 minute, doubling, up to 30, when a row
    /// took too long to read, until the engine gives it up) when the engine
    /// failed on it — what fired for it does not fire again. While the engine
    /// works, the broker is told so every 10 seconds. A message that is no
    /// event (no `ce-id`, no `ce-type`, a body that is not JSON) is logged
    /// and never delivered again; one with no owner (where its registered type
    /// says, else [`OWNER_HEADER`] or what [`Listener::owner`] reads; empty or
    /// absent) is logged, acknowledged, and handed to no rule — never to every
    /// owner's. The stream and the consumer are made, or brought to these
    /// settings, first. Runs until the broker ends the consumer; spawn it, and
    /// abort it to stop.
    ///
    /// # Errors
    ///
    /// [`Error::Broker`] when the streams cannot be read or set up — a
    /// source stream that is not there, say —, the engine's stream is not
    /// one of interest retention, or the broker ends the consumer.
    pub async fn listen(&self, jetstream: &Context, engine: &Engine) -> Result<(), Error> {
        let consumer = self.ensure(jetstream).await?;
        let mut messages = consumer
            .stream()
            .max_messages_per_batch(1)
            .messages()
            .await
            .map_err(|e| self.broker("its messages could not be read", &e))?;
        while let Some(message) = messages.next().await {
            match message {
                Ok(message) => self.deliver(&message, engine).await,
                Err(e) => {
                    tracing::warn!(durable = %self.durable, "automations: the consumer's broker failed, and is waited for: {e}");
                }
            }
        }
        Err(self.broker("the broker ended its messages", &"no more"))
    }

    fn broker(&self, what: &str, e: &dyn std::fmt::Display) -> Error {
        Error::Broker(format!(
            "the consumer `{}` of `{}`: {what}: {e}",
            self.durable, self.name
        ))
    }

    /// Makes the engine's stream and its consumer, or brings them to the
    /// settings. A source is added once the consumer is there, from that
    /// moment: a stream of interest retention keeps nothing that no
    /// consumer is there to read, and an event before it is no news. A
    /// source kept keeps its moment; one no longer named is taken out.
    async fn ensure(&self, jetstream: &Context) -> Result<Consumer<pull::Config>, Error> {
        let found = match jetstream.get_stream(&self.name).await {
            Ok(stream) => Some(stream.cached_info().config.clone()),
            Err(e) => match e.kind() {
                GetStreamErrorKind::JetStream(api)
                    if api.error_code() == ErrorCode::STREAM_NOT_FOUND =>
                {
                    None
                }
                _ => return Err(self.broker("the stream could not be read", &e)),
            },
        };
        let mut config = match found {
            Some(config) if config.retention != RetentionPolicy::Interest => {
                return Err(Error::Broker(format!(
                    "the stream `{}` keeps its messages by {:?}, and the engine's keeps them by \
                     interest: delete it, or name the engine's stream otherwise",
                    self.name, config.retention
                )));
            }
            Some(config) => config,
            None => {
                let config = Config {
                    name: self.name.clone(),
                    retention: RetentionPolicy::Interest,
                    storage: StorageType::File,
                    max_age: self.max_age,
                    ..Config::default()
                };
                jetstream
                    .create_stream(config.clone())
                    .await
                    .map_err(|e| self.broker("the stream could not be created", &e))?;
                config
            }
        };
        let consumer = jetstream
            .get_stream(&self.name)
            .await
            .map_err(|e| self.broker("the stream could not be read", &e))?
            .get_or_create_consumer(
                &self.durable,
                pull::Config {
                    durable_name: Some(self.durable.clone()),
                    ack_policy: AckPolicy::Explicit,
                    ack_wait: ACK_WAIT,
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| self.broker("it could not be made", &e))?;
        // A durable that was there already is taken only if it reads every
        // message and acknowledges each, as the engine does.
        let found = &consumer.cached_info().config;
        if found.ack_policy != AckPolicy::Explicit
            || !found.filter_subject.is_empty()
            || !found.filter_subjects.is_empty()
        {
            return Err(Error::Broker(format!(
                "the consumer `{}` of `{}` acknowledges {:?} and reads {:?}, not every message \
                 acknowledging each: it is another's — delete it, or take another name",
                self.durable,
                self.name,
                found.ack_policy,
                std::iter::once(&found.filter_subject)
                    .chain(&found.filter_subjects)
                    .filter(|f| !f.is_empty())
                    .collect::<Vec<_>>()
            )));
        }

        let found = config.sources.take().unwrap_or_default();
        let sources: Vec<Source> = self
            .sources
            .iter()
            .map(|wanted| {
                found
                    .iter()
                    .find(|s| s.name == wanted.stream && s.filter_subject == wanted.filter)
                    .cloned()
                    .unwrap_or_else(|| Source {
                        name: wanted.stream.clone(),
                        filter_subject: wanted.filter.clone(),
                        start_time: Some(async_nats::datetime::now()),
                        ..Default::default()
                    })
            })
            .collect();
        let same =
            |a: &Source, b: &Source| a.name == b.name && a.filter_subject == b.filter_subject;
        let changed = found.len() != sources.len()
            || found.iter().zip(&sources).any(|(a, b)| !same(a, b))
            || config.max_age != self.max_age;
        config.sources = Some(sources);
        config.max_age = self.max_age;
        if changed {
            jetstream
                .update_stream(&config)
                .await
                .map_err(|e| self.broker("the stream could not be set up", &e))?;
        }
        Ok(consumer)
    }

    /// Hands one message to the engine, and tells the broker what became of
    /// it.
    async fn deliver(&self, message: &Message, engine: &Engine) {
        let event = match self.event_of(message, engine) {
            Ok(event) => event,
            Err(Unread::NoEvent) => {
                tracing::error!(subject = %message.subject, "automations: a message that is no event — terminated");
                self.answer(message, AckKind::Term).await;
                return;
            }
            Err(Unread::NoOwner { id }) => {
                tracing::warn!(subject = %message.subject, %id, "automations: an event with no owner — acknowledged, and handed to no rule");
                self.answer(message, AckKind::Ack).await;
                return;
            }
        };
        let handled = engine.handle(&event);
        tokio::pin!(handled);
        let mut progress =
            tokio::time::interval_at(tokio::time::Instant::now() + PROGRESS_EVERY, PROGRESS_EVERY);
        let handled = loop {
            tokio::select! {
                handled = &mut handled => break handled,
                _ = progress.tick() => {
                    let _ = message.ack_with(AckKind::Progress).await;
                }
            }
        };
        match handled {
            Ok(_) => self.answer(message, AckKind::Ack).await,
            Err(e) => {
                let redelivered = message
                    .info()
                    .map(|i| u32::try_from(i.delivered.saturating_sub(1)).unwrap_or(u32::MAX))
                    .unwrap_or(0);
                let wait = wait_before(redelivered, is_slow(&e));
                tracing::warn!(id = %event.id, redelivered, "automations: an event the engine failed on — delivered again in {wait:?}: {e}");
                self.answer(message, AckKind::Nak(Some(wait))).await;
            }
        }
    }

    /// Tells the broker what became of `message`. An answer lost on its way
    /// is no error: the broker delivers the message again, and the engine
    /// fires for it once all the same.
    async fn answer(&self, message: &Message, kind: AckKind) {
        if let Err(e) = message.ack_with(kind).await {
            tracing::warn!(durable = %self.durable, "automations: an answer to the broker was lost — the event comes again: {e}");
        }
    }
}

/// Why a message is not handed to the engine.
#[derive(Debug, PartialEq)]
enum Unread {
    /// No `ce-id`, no `ce-type`, or a body that is not JSON.
    NoEvent,
    /// An event with no owner: its id.
    NoOwner { id: String },
}

impl Listener {
    /// The event a message carries, and its owner: where its type,
    /// registered with `engine`, says, else as the listener reads it.
    fn event_of(&self, message: &Message, engine: &Engine) -> Result<Event, Unread> {
        let headers = message.headers.as_ref();
        let registered = header(headers, "ce-type")
            .and_then(|ty| engine.event_type(&ty).and_then(|t| t.owner.clone()));
        event_from(headers, &message.payload, |body| {
            match (&registered, &self.owner) {
                (Some(at), _) => owner_at(at, headers, body),
                (None, Some(OwnerOf(owner))) => owner(message),
                (None, None) => header(headers, OWNER_HEADER),
            }
        })
    }
}

/// The header `name`, percent-decoded.
fn header(headers: Option<&HeaderMap>, name: &str) -> Option<String> {
    headers
        .and_then(|h| h.get(name))
        .map(|v| decoded(v.as_str()))
}

/// The owner an event names `at`, given its headers and its body.
fn owner_at(at: &OwnerAt, headers: Option<&HeaderMap>, body: &serde_json::Value) -> Option<String> {
    at.read(header(headers, OWNER_HEADER).as_deref(), body)
}

/// The event a message carries in CloudEvents' binary mode: `ce-id`,
/// `ce-type`, `ce-subject` and `ce-time` headers, percent-encoded, and a
/// JSON body; its owner what `owner` reads of the body.
fn event_from(
    headers: Option<&HeaderMap>,
    payload: &[u8],
    owner: impl FnOnce(&serde_json::Value) -> Option<String>,
) -> Result<Event, Unread> {
    let body = serde_json::from_slice(payload).map_err(|_| Unread::NoEvent)?;
    let (Some(id), Some(ty)) = (header(headers, "ce-id"), header(headers, "ce-type")) else {
        return Err(Unread::NoEvent);
    };
    let Some(owner) = owner(&body).filter(|o| !o.is_empty()) else {
        return Err(Unread::NoOwner { id });
    };
    let mut event = Event::new(owner, id, ty, body);
    event.subject = header(headers, "ce-subject");
    event.time = header(headers, "ce-time")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| SystemTime::from(t.with_timezone(&chrono::Utc)));
    Ok(event)
}

/// A header value as the binding writes it, percent-decoded: as it was, when
/// it does not decode.
fn decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_event_whose_rows_are_slow_is_delivered_few_times_in_an_hour() {
        let waits = |slow: bool| (0..8).map(move |n| wait_before(n, slow).as_secs());
        assert!(waits(false).eq([1, 2, 4, 8, 16, 32, 60, 60]));
        let minutes = waits(true).map(|secs| secs / 60);
        assert!(minutes.eq([1, 2, 4, 8, 16, 30, 30, 30]));
        // The seventh delivery is past the hour the engine gives it up after.
        assert!(waits(true).take(6).sum::<u64>() > 60 * 60);
        assert_eq!(wait_before(u32::MAX, true), LONGEST_SLOW_WAIT);
    }

    #[test]
    fn a_header_is_percent_decoded() {
        assert_eq!(decoded("order%20placed"), "order placed");
        assert_eq!(decoded("caf%C3%A9"), "café");
        assert_eq!(decoded("100%"), "100%");
        assert_eq!(decoded("%zz"), "%zz");
    }

    #[test]
    fn an_event_is_its_owners_and_one_with_no_owner_is_none() {
        let headers = |owner: Option<&str>| {
            let mut h = HeaderMap::new();
            h.insert("ce-id", "e-1");
            h.insert("ce-type", "order.placed.v1");
            if let Some(owner) = owner {
                h.insert(OWNER_HEADER, owner);
            }
            h
        };
        let read = |h: Option<&HeaderMap>, payload: &[u8]| {
            event_from(h, payload, |_| header(h, OWNER_HEADER))
        };
        let event = read(Some(&headers(Some("acme%20north"))), b"{}").unwrap();
        assert_eq!(
            (event.owner.as_str(), event.id.as_str()),
            ("acme north", "e-1")
        );
        for owner in [None, Some("")] {
            assert_eq!(
                read(Some(&headers(owner)), b"{}"),
                Err(Unread::NoOwner { id: "e-1".into() })
            );
        }
        assert_eq!(
            read(Some(&headers(Some("acme"))), b"not json"),
            Err(Unread::NoEvent)
        );
        assert_eq!(read(None, b"{}"), Err(Unread::NoEvent));
    }

    #[test]
    fn a_registered_event_is_the_owners_its_type_names() {
        let mut headers = HeaderMap::new();
        headers.insert("ce-id", "e-1");
        headers.insert("ce-type", "order.delivered.v1");
        headers.insert(OWNER_HEADER, "header%20owner");
        let read = |at: OwnerAt, payload: &[u8]| {
            event_from(Some(&headers), payload, |body| {
                owner_at(&at, Some(&headers), body)
            })
            .map(|e| e.owner)
        };
        let body = br#"{"tenant": "acme", "number": 7, "list": ["x"], "blank": ""}"#;
        assert_eq!(
            read(OwnerAt::Body("/tenant".into()), body),
            Ok("acme".into())
        );
        assert_eq!(read(OwnerAt::Body("/number".into()), body), Ok("7".into()));
        assert_eq!(read(OwnerAt::Attribute, body), Ok("header owner".into()));
        for pointer in ["/list", "/blank", "/missing"] {
            assert_eq!(
                read(OwnerAt::Body(pointer.into()), body),
                Err(Unread::NoOwner { id: "e-1".into() }),
                "{pointer}"
            );
        }
    }
}
