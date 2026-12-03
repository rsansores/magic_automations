//! The trigger on events in NATS JetStream (the `jetstream` feature): a
//! durable consumer of a stream of the engine's own, which sources the
//! events' stream — the CloudEvents a [magic_events] relay publishes, or
//! any other publisher's in its binary mode — and keeps each message until
//! the engine has handled it.
//!
//! The engine's stream keeps a message while a consumer still has to
//! acknowledge it (interest retention), and no longer than its `max_age`: an
//! engine away longer misses what expired. The events' stream is left as it
//! is, for its other readers.
//!
//! [magic_events]: https://github.com/rsansores/magic_events

use super::{Engine, Error, Event};
use async_nats::jetstream::consumer::{pull, AckPolicy, Consumer};
use async_nats::jetstream::context::GetStreamErrorKind;
use async_nats::jetstream::stream::{Config, RetentionPolicy, Source, StorageType};
use async_nats::jetstream::{AckKind, Context, ErrorCode, Message};
use futures_util::StreamExt;
use std::time::{Duration, SystemTime};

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

/// The engine's stream and its consumer.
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
    source: String,
    filter: Option<String>,
    durable: String,
    max_age: Duration,
}

impl Listener {
    /// The engine's stream `name`, sourcing every event of the stream
    /// `source`, read by the durable consumer `engine`, keeping a message 7
    /// days at most.
    pub fn new(name: impl Into<String>, source: impl Into<String>) -> Self {
        Listener {
            name: name.into(),
            source: source.into(),
            filter: None,
            durable: "engine".to_owned(),
            max_age: Duration::from_secs(7 * 24 * 60 * 60),
        }
    }

    /// Only the events of `source` on subjects under `filter`
    /// (`shop_events.orders.>`).
    #[must_use]
    pub fn filter(mut self, filter: impl Into<String>) -> Self {
        self.filter = Some(filter.into());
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

    /// Hands every event to [`Engine::handle`], one at a time, in order:
    /// acknowledged once handled, delivered again after a backoff (1 s,
    /// doubling, up to a minute) when the engine failed on it — what fired
    /// for it does not fire again. While the engine works, the broker is
    /// told so every 10 seconds. A message that is no event (no `ce-id`, no
    /// `ce-type`, a body that is not JSON) is logged and never delivered
    /// again. The stream and the consumer are made, or brought to these
    /// settings, first. Runs until the broker ends the consumer; spawn it,
    /// and abort it to stop.
    ///
    /// # Errors
    ///
    /// [`Error::Broker`] when the streams cannot be read or set up, the
    /// engine's stream is not one of interest retention, or the broker ends
    /// the consumer.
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
    /// settings. The source is added once the consumer is there, from that
    /// moment: a stream of interest retention keeps nothing that no
    /// consumer is there to read, and an event before it is no news.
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

        let sources = config.sources.get_or_insert_with(Vec::new);
        let kept = sources
            .iter()
            .any(|s| s.name == self.source && s.filter_subject == self.filter);
        let changed = !kept || config.max_age != self.max_age;
        if !kept {
            sources.retain(|s| s.name != self.source);
            sources.push(Source {
                name: self.source.clone(),
                filter_subject: self.filter.clone(),
                start_time: Some(async_nats::datetime::now()),
                ..Default::default()
            });
        }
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
        let Some(event) = event_of(message) else {
            tracing::error!(subject = %message.subject, "automations: a message that is no event — terminated");
            self.answer(message, AckKind::Term).await;
            return;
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
                let wait = FIRST_WAIT
                    .saturating_mul(1 << redelivered.min(16))
                    .min(LONGEST_WAIT);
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

/// The event a message carries in CloudEvents' binary mode: `ce-id`,
/// `ce-type`, `ce-subject` and `ce-time` headers, percent-encoded, and a
/// JSON body.
fn event_of(message: &Message) -> Option<Event> {
    let header = |name: &str| {
        message
            .headers
            .as_ref()
            .and_then(|h| h.get(name))
            .map(|v| decoded(v.as_str()))
    };
    let body = serde_json::from_slice(&message.payload).ok()?;
    let mut event = Event::new(header("ce-id")?, header("ce-type")?, body);
    event.subject = header("ce-subject");
    event.time = header("ce-time")
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
        .map(|t| SystemTime::from(t.with_timezone(&chrono::Utc)));
    Some(event)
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
    fn a_header_is_percent_decoded() {
        assert_eq!(decoded("order%20placed"), "order placed");
        assert_eq!(decoded("caf%C3%A9"), "café");
        assert_eq!(decoded("100%"), "100%");
        assert_eq!(decoded("%zz"), "%zz");
    }
}
