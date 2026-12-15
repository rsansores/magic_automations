//! The JetStream trigger: events a magic_events relay publishes, read
//! through the engine's own stream of interest retention, in a database
//! `#[sqlx::test]` makes from `DATABASE_URL` and the JetStream at
//! `NATS_URL` (a local server by default), each test with streams of its
//! own.

use async_nats::jetstream::stream::RetentionPolicy;
use async_nats::jetstream::Context;
use async_trait::async_trait;
use magic_automations::engine::jetstream::{Listener, OWNER_HEADER};
use magic_automations::engine::{
    self, Action, Ai, AiCondition, Cost, Decision, Definition, Engine, Error, EventKey, EventType,
    Failure, Notice, Notifier, OwnerAt, Question, Reply, Trigger,
};
use magic_automations::{Catalog, Facts};
use sqlx::PgPool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

#[derive(serde::Serialize, magic_events::Event)]
#[event(
    type = "customer.paid",
    version = 1,
    subject = "customers.{owner}.{id}.paid",
    ce_subject = "{id}"
)]
struct CustomerPaid {
    owner: String,
    id: i64,
}

async fn jetstream() -> Context {
    let url = std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".to_owned());
    let client = async_nats::connect(&url)
        .await
        .unwrap_or_else(|e| panic!("no NATS at {url} (NATS_URL): {e}"));
    async_nats::jetstream::new(client)
}

/// A name no other test, or run, has.
fn named(what: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("TEST_{what}_{}_{nanos}", std::process::id())
}

#[derive(Clone, Default)]
struct Notices(Arc<Mutex<Vec<Notice>>>);

#[async_trait]
impl Notifier for Notices {
    async fn notify(&self, notice: &Notice) -> Result<(), Failure> {
        self.0.lock().unwrap().push(notice.clone());
        Ok(())
    }
}

/// An AI that fails the first `failing` questions, and says yes after.
#[derive(Clone, Default)]
struct Flaky {
    failing: Arc<Mutex<usize>>,
}

#[async_trait]
impl Ai for Flaky {
    async fn decide(&self, _: &Question) -> Result<Decision, Failure> {
        let mut failing = self.failing.lock().unwrap();
        if *failing > 0 {
            *failing -= 1;
            return Err(Failure::transient("busy"));
        }
        Ok(Decision::new(true, 1.0, Cost::default()))
    }

    async fn answer(&self, _: &Question) -> Result<Reply, Failure> {
        Ok(Reply::new("", Cost::default()))
    }
}

struct Shop {
    pool: PgPool,
    engine: Engine,
    notices: Notices,
    ai: Flaky,
    jetstream: Context,
    events: String,
    business: String,
    automations: String,
}

async fn shop(pool: PgPool) -> Shop {
    sqlx::raw_sql(
        "DO $$ BEGIN
             CREATE ROLE automations_reader NOLOGIN;
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../examples/schema.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO districts (name) VALUES ('North');
         INSERT INTO customers (district_id, name) VALUES (1, 'Ann'), (1, 'Bob');",
    )
    .execute(&pool)
    .await
    .unwrap();
    engine::install(&pool).await.unwrap();
    magic_events::Events::install(&pool).await.unwrap();
    let facts = Facts::new(
        Catalog::introspect(&pool, "automations_reader")
            .await
            .unwrap(),
    );
    let (notices, ai) = (Notices::default(), Flaky::default());
    let engine = Engine::builder(pool.clone(), facts)
        .notifier(notices.clone())
        .ai(ai.clone())
        .poll(Duration::from_millis(20))
        .event(
            EventType::new("customer.promoted.v1", Some("customers"))
                .key(EventKey::Body("/ids".into()))
                .owner(OwnerAt::Body("/tenant".into())),
        )
        .build();
    Shop {
        pool,
        engine,
        notices,
        ai,
        jetstream: jetstream().await,
        events: named("EVENTS"),
        business: named("BUSINESS"),
        automations: named("AUTOMATIONS"),
    }
}

impl Shop {
    /// The relay of the shop's events, publishing to its stream.
    async fn relay(&self) -> magic_events::Events {
        let settings = magic_events::Settings::new(
            magic_events::StreamSettings::new(self.events.clone())
                .storage(magic_events::Storage::Memory),
            "//shop",
        )
        .idle(Duration::from_millis(10));
        magic_events::Events::start(self.pool.clone(), self.jetstream.clone(), settings)
            .await
            .unwrap()
    }

    /// Publishes `owner`'s payments of `ids` to the events' stream, as a
    /// publisher that names the owner does: `ce-owner` among the
    /// CloudEvents headers.
    async fn publish(&self, owner: &str, ids: &[i64]) {
        for &id in ids {
            let event = format!("{owner}-{id}-{}", named("paid"));
            let mut headers = async_nats::HeaderMap::new();
            headers.insert("ce-specversion", "1.0");
            headers.insert("ce-id", event.as_str());
            headers.insert("ce-source", "//shop");
            headers.insert("ce-type", "customer.paid.v1");
            headers.insert("ce-subject", id.to_string().as_str());
            headers.insert(OWNER_HEADER, owner);
            headers.insert("Nats-Msg-Id", event.as_str());
            self.jetstream
                .publish_with_headers(
                    format!("{}.customers.{id}.paid", self.events.to_lowercase()),
                    headers,
                    serde_json::to_vec(&serde_json::json!({ "id": id }))
                        .unwrap()
                        .into(),
                )
                .await
                .unwrap()
                .await
                .unwrap();
        }
    }

    /// Emits `owner`'s payments of `ids` through the shop's outbox: the
    /// owner in the subject, and no `ce-owner`.
    async fn emit(&self, owner: &str, ids: &[i64]) {
        let mut tx = self.pool.begin().await.unwrap();
        for &id in ids {
            let paid = CustomerPaid {
                owner: owner.to_owned(),
                id,
            };
            magic_events::emit(&mut tx, &paid).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    fn listener(&self) -> Listener {
        Listener::new(self.automations.clone(), self.events.clone())
            .filter(format!("{}.customers.>", self.events.to_lowercase()))
            .max_age(Duration::from_secs(60 * 60))
    }

    /// Waits until the engine's stream took `n` events and acknowledged
    /// every one, or ten seconds passed; answers how many it took and kept.
    async fn acknowledged(&self, n: u64) -> (u64, u64) {
        let mut stream = self.jetstream.get_stream(&self.automations).await.unwrap();
        let mut seen = (0, 0);
        for _ in 0..500 {
            let state = &stream.info().await.unwrap().state;
            seen = (state.last_sequence, state.messages);
            if seen == (n, 0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        seen
    }

    /// Waits until `n` notices came, or ten seconds passed.
    async fn notices(&self, n: usize) -> Vec<String> {
        self.notices_within(n, Duration::from_secs(10)).await
    }

    /// Waits until `n` notices came, or `within` passed.
    async fn notices_within(&self, n: usize, within: Duration) -> Vec<String> {
        let deadline = tokio::time::Instant::now() + within;
        while tokio::time::Instant::now() < deadline {
            if self.notices.0.lock().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut titles: Vec<String> = self
            .notices
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|n| n.title.clone())
            .collect();
        titles.sort();
        titles
    }

    /// Publishes a business event of `tenant`'s customers `ids` promoted
    /// to the business stream, made first: the owner and the rows in its
    /// body, and no `ce-owner`, no `ce-subject`.
    async fn promote(&self, tenant: &str, ids: &[i64]) {
        let subjects = format!("{}.>", self.business.to_lowercase());
        self.jetstream
            .get_or_create_stream(async_nats::jetstream::stream::Config {
                name: self.business.clone(),
                subjects: vec![subjects],
                storage: async_nats::jetstream::stream::StorageType::Memory,
                ..Default::default()
            })
            .await
            .unwrap();
        let event = named("promoted");
        let mut headers = async_nats::HeaderMap::new();
        headers.insert("ce-specversion", "1.0");
        headers.insert("ce-id", event.as_str());
        headers.insert("ce-source", "//crm");
        headers.insert("ce-type", "customer.promoted.v1");
        self.jetstream
            .publish_with_headers(
                format!("{}.{tenant}.promoted", self.business.to_lowercase()),
                headers,
                serde_json::to_vec(&serde_json::json!({ "tenant": tenant, "ids": ids }))
                    .unwrap()
                    .into(),
            )
            .await
            .unwrap()
            .await
            .unwrap();
    }

    async fn clean(self) {
        let _ = self.jetstream.delete_stream(&self.automations).await;
        let _ = self.jetstream.delete_stream(&self.events).await;
        let _ = self.jetstream.delete_stream(&self.business).await;
    }
}

fn paid() -> Definition {
    Definition::new(
        "customers",
        Trigger::Event {
            types: vec!["customer.paid.v1".into()],
            key: EventKey::Subject,
        },
    )
    .action(Action::notify("sales", "{{name}} paid", "-"))
}

async fn active(engine: &Engine, definition: Definition) {
    let rule = engine
        .create("acme", "Paid", definition, None)
        .await
        .unwrap();
    engine.activate(rule.id).await.unwrap();
}

#[sqlx::test]
async fn an_owners_event_sets_its_rule_off_once(pool: PgPool) {
    let shop = shop(pool).await;
    active(
        &shop.engine,
        paid().action(Action::notify("sales", "thanks {{name}}", "-")),
    )
    .await;
    let relay = shop.relay().await;
    let listening = tokio::spawn({
        let (listener, jetstream, engine) =
            (shop.listener(), shop.jetstream.clone(), shop.engine.clone());
        async move { listener.listen(&jetstream, &engine).await }
    });
    let running = shop.engine.start().await.unwrap();
    // The listener's stream and consumer are there before the event is.
    for _ in 0..500 {
        if shop.jetstream.get_stream(&shop.automations).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    shop.publish("acme", &[1, 2]).await;

    assert_eq!(
        shop.notices(4).await,
        ["Ann paid", "Bob paid", "thanks Ann", "thanks Bob"]
    );
    let fired: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.fired")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(fired, 2);

    let mut stream = shop.jetstream.get_stream(&shop.automations).await.unwrap();
    let info = stream.info().await.unwrap();
    assert_eq!(info.config.retention, RetentionPolicy::Interest);
    assert_eq!(info.config.max_age, Duration::from_secs(60 * 60));
    let sources = info.config.sources.clone().unwrap_or_default();
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].name, shop.events);
    // Handled and acknowledged: the engine's stream keeps nothing more.
    let mut kept = info.state.messages;
    for _ in 0..250 {
        if kept == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        kept = stream.info().await.unwrap().state.messages;
    }
    assert_eq!(kept, 0);

    // Listening again takes the stream and its consumer as they are.
    listening.abort();
    let again = tokio::spawn({
        let (listener, jetstream, engine) =
            (shop.listener(), shop.jetstream.clone(), shop.engine.clone());
        async move { listener.listen(&jetstream, &engine).await }
    });
    shop.publish("acme", &[1]).await;
    // The listener aborted may have left a pull request the broker answers
    // before it sees no one is there: the event then comes again once its
    // acknowledgement is overdue (30 s), to the listener that is.
    assert_eq!(
        shop.notices_within(6, Duration::from_secs(45)).await.len(),
        6
    );
    again.abort();
    running.stop().await;
    relay.stop().await;
    shop.clean().await;
}

#[sqlx::test]
async fn an_event_the_engine_failed_on_comes_again_and_fires_once(pool: PgPool) {
    let shop = shop(pool).await;
    active(
        &shop.engine,
        paid().ask(AiCondition::new("Is {{name}} happy?", ["name"], 0.5)),
    )
    .await;
    *shop.ai.failing.lock().unwrap() = 2;
    let relay = shop.relay().await;
    let listening = tokio::spawn({
        let (listener, jetstream, engine) =
            (shop.listener(), shop.jetstream.clone(), shop.engine.clone());
        async move { listener.listen(&jetstream, &engine).await }
    });
    let running = shop.engine.start().await.unwrap();
    for _ in 0..500 {
        if shop.jetstream.get_stream(&shop.automations).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    shop.publish("acme", &[2]).await;
    assert_eq!(shop.notices(1).await, ["Bob paid"]);
    let failed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM magic_automations.log WHERE entry->>'kind' = 'ask_failed'",
    )
    .fetch_one(&shop.pool)
    .await
    .unwrap();
    assert_eq!(failed, 2, "delivered three times");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(shop.notices.0.lock().unwrap().len(), 1);
    listening.abort();
    running.stop().await;
    relay.stop().await;
    shop.clean().await;
}

/// An event that names no owner — as a magic_events relay publishes it,
/// with no `ce-owner` — runs no rule, and is acknowledged; another owner's
/// runs none of this owner's.
#[sqlx::test]
async fn an_event_with_no_owner_or_another_owners_runs_nothing(pool: PgPool) {
    let shop = shop(pool).await;
    active(&shop.engine, paid()).await;
    let relay = shop.relay().await;
    let listening = tokio::spawn({
        let (listener, jetstream, engine) =
            (shop.listener(), shop.jetstream.clone(), shop.engine.clone());
        async move { listener.listen(&jetstream, &engine).await }
    });
    let running = shop.engine.start().await.unwrap();
    for _ in 0..500 {
        if shop.jetstream.get_stream(&shop.automations).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    shop.emit("acme", &[1]).await;
    shop.publish("globex", &[2]).await;
    assert_eq!(
        shop.acknowledged(2).await,
        (2, 0),
        "two events came, and were acknowledged"
    );
    let runs: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.log")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(runs, 0, "no rule ran, nor logged either");
    assert!(shop.notices.0.lock().unwrap().is_empty());
    listening.abort();
    running.stop().await;
    relay.stop().await;
    shop.clean().await;
}

/// A listener that reads the owner where its publisher writes it — here, a
/// token of a magic_events subject — runs the owner's rules for a relay's
/// events, and no other owner's.
#[sqlx::test]
async fn a_listener_reads_the_owner_where_the_publisher_names_it(pool: PgPool) {
    let shop = shop(pool).await;
    active(&shop.engine, paid()).await;
    let relay = shop.relay().await;
    let listening = tokio::spawn({
        // `<events>.customers.<owner>.<id>.paid`
        let listener = shop
            .listener()
            .owner(|message| message.subject.split('.').nth(2).map(str::to_owned));
        let (jetstream, engine) = (shop.jetstream.clone(), shop.engine.clone());
        async move { listener.listen(&jetstream, &engine).await }
    });
    let running = shop.engine.start().await.unwrap();
    for _ in 0..500 {
        if shop.jetstream.get_stream(&shop.automations).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    shop.emit("globex", &[2]).await;
    shop.emit("acme", &[1]).await;
    assert_eq!(shop.notices(1).await, ["Ann paid"]);
    assert_eq!(shop.acknowledged(2).await, (2, 0));
    let runs: i64 = sqlx::query_scalar("SELECT count(DISTINCT run) FROM magic_automations.log")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(runs, 1, "acme's event alone ran acme's rule");
    listening.abort();
    running.stop().await;
    relay.stop().await;
    shop.clean().await;
}

#[sqlx::test]
async fn a_stream_of_that_name_that_is_not_of_interest_is_refused(pool: PgPool) {
    let shop = shop(pool).await;
    shop.jetstream
        .create_stream(async_nats::jetstream::stream::Config {
            name: shop.automations.clone(),
            subjects: vec![format!("{}.>", shop.automations.to_lowercase())],
            storage: async_nats::jetstream::stream::StorageType::Memory,
            ..Default::default()
        })
        .await
        .unwrap();
    let refused = shop.listener().listen(&shop.jetstream, &shop.engine).await;
    assert!(
        matches!(&refused, Err(Error::Broker(why)) if why.contains("by interest")),
        "{refused:?}"
    );
    shop.clean().await;
}

/// The engine hears two streams: a payment with its owner in `ce-owner`, and
/// a business event registered with its owner and its rows in its body.
#[sqlx::test]
async fn events_of_two_streams_set_their_rules_off(pool: PgPool) {
    let shop = shop(pool).await;
    active(&shop.engine, paid()).await;
    let promoted = Definition::new(
        "customers",
        Trigger::Event {
            types: vec!["customer.promoted.v1".into()],
            key: EventKey::Subject,
        },
    )
    .action(Action::notify("sales", "{{name}} promoted", "-"));
    let rule = shop
        .engine
        .create("acme", "Promoted", promoted, None)
        .await
        .unwrap();
    shop.engine.activate(rule.id).await.unwrap();
    // The business stream is there before the listener sources it.
    shop.promote("globex", &[]).await;
    let relay = shop.relay().await;
    let listener = shop.listener().source(shop.business.clone());
    let listening = tokio::spawn({
        let (jetstream, engine) = (shop.jetstream.clone(), shop.engine.clone());
        async move { listener.listen(&jetstream, &engine).await }
    });
    let running = shop.engine.start().await.unwrap();
    for _ in 0..500 {
        if shop.jetstream.get_stream(&shop.automations).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    shop.publish("acme", &[1]).await;
    shop.promote("acme", &[1, 2]).await;
    shop.promote("globex", &[1]).await;

    assert_eq!(
        shop.notices(3).await,
        ["Ann paid", "Ann promoted", "Bob promoted"]
    );
    assert_eq!(shop.acknowledged(3).await, (3, 0), "globex's ran no rule");
    let mut stream = shop.jetstream.get_stream(&shop.automations).await.unwrap();
    let sources = stream.info().await.unwrap().config.sources.clone().unwrap();
    let mut names: Vec<&str> = sources.iter().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    let mut expected = [shop.events.as_str(), shop.business.as_str()];
    expected.sort_unstable();
    assert_eq!(names, expected);
    listening.abort();

    // Listening to the payments alone takes the business stream out.
    let again = tokio::spawn({
        let (listener, jetstream, engine) =
            (shop.listener(), shop.jetstream.clone(), shop.engine.clone());
        async move { listener.listen(&jetstream, &engine).await }
    });
    let mut sourced = Vec::new();
    for _ in 0..500 {
        sourced = stream.info().await.unwrap().config.sources.clone().unwrap();
        if sourced.len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(sourced.len(), 1);
    assert_eq!(sourced[0].name, shop.events);
    again.abort();
    running.stop().await;
    relay.stop().await;
    shop.clean().await;
}
