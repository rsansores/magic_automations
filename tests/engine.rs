//! The engine against `examples/schema.sql`, its customers owing for some
//! days, in a database `#[sqlx::test]` makes from `DATABASE_URL`: rules and
//! versions, sweeps, events and requests, guards, jobs, the log and the
//! backtest. The application's side — notices, channels, the AI, writes,
//! documents, the past — is played by recorders.

use async_trait::async_trait;
use chrono::{DateTime, Datelike, Duration as Days, TimeZone, Utc};
use magic_automations::engine::{
    self, Action, ActionExecutor, Ai, AiCondition, Block, CalculatedFact, CancelCause, Cause,
    Channel, Channels, Content, Cost, Decision, Definition, Delivery, Document, DocumentRequest,
    Documents, DraftReply, DraftRequest, Engine, Entry, Error, Event, EventKey, EventType,
    Execution, Existing, Failure, Format, Formatter, Formatting, Guard, Guards, History, Interval,
    InvalidCode, JobState, MissingKind, Named, Neutral, Notice, NoticeContent, Notifier, Outcome,
    Owners, Question, QuietHours, Reply, Row, RuleStatus, RunOutcome, Saving, SharedFact,
    SharedFacts, Trigger, Variable, Vocabulary,
};
use magic_automations::{
    Aggregation, Catalog, Facts, RlsBypass, Subject, Thresholds, Value, Window,
};
use magic_channels::{
    Chat, DeliveryStatus, DeliveryUpdate, Mailer, Message, Refusal, SendError, WhatsApp,
};
use serde_json::json;
use sqlx::{Connection, PgConnection, PgPool};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const ROLE: &str = "automations_reader";

/// Wednesday, 2 December 2026, noon UTC.
fn noon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
}

#[derive(Clone)]
struct Clock(Arc<Mutex<SystemTime>>);

impl Clock {
    fn set(&self, at: DateTime<Utc>) {
        *self.0.lock().unwrap() = at.into();
    }

    fn advance(&self, by: Duration) {
        *self.0.lock().unwrap() += by;
    }

    fn now(&self) -> SystemTime {
        *self.0.lock().unwrap()
    }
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

impl Notices {
    fn titles(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|n| n.title.clone())
            .collect()
    }

    /// The titles, in order: the jobs of one batch run side by side.
    fn sorted(&self) -> Vec<String> {
        let mut titles = self.titles();
        titles.sort();
        titles
    }
}

/// Every channel's messages, and the failure each channel answers with.
#[derive(Clone, Default)]
struct Outbox {
    sent: Arc<Mutex<Vec<(&'static str, Message)>>>,
    failing: Arc<Mutex<BTreeMap<&'static str, SendError>>>,
}

impl Outbox {
    fn fail(&self, channel: &'static str, error: Option<SendError>) {
        let mut failing = self.failing.lock().unwrap();
        match error {
            Some(error) => failing.insert(channel, error),
            None => failing.remove(channel),
        };
    }

    fn sent(&self, channel: &str) -> Vec<Message> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|(c, _)| *c == channel)
            .map(|(_, m)| m.clone())
            .collect()
    }

    fn take(&self, channel: &'static str, message: &Message) -> Result<(), SendError> {
        if let Some(error) = self.failing.lock().unwrap().get(channel) {
            return Err(error.clone());
        }
        self.sent.lock().unwrap().push((channel, message.clone()));
        Ok(())
    }
}

struct Pipe(&'static str, Outbox);

#[async_trait]
impl Mailer for Pipe {
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        self.1.take(self.0, message)
    }
}

#[async_trait]
impl WhatsApp for Pipe {
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        self.1.take(self.0, message)
    }
}

#[async_trait]
impl Chat for Pipe {
    async fn post(&self, message: &Message) -> Result<(), SendError> {
        self.1.take(self.0, message)
    }
}

#[async_trait]
impl Channels for Outbox {
    async fn mailer(&self, _: &str) -> Result<Arc<dyn Mailer>, Failure> {
        Ok(Arc::new(Pipe("email", self.clone())))
    }
    async fn whatsapp(&self, _: &str) -> Result<Arc<dyn WhatsApp>, Failure> {
        Ok(Arc::new(Pipe("whatsapp", self.clone())))
    }
    async fn chat(&self, _: &str) -> Result<Arc<dyn Chat>, Failure> {
        Ok(Arc::new(Pipe("chat", self.clone())))
    }
}

/// The AI: answers what it is told to, and counts the questions.
#[derive(Clone)]
struct Oracle {
    decision: Arc<Mutex<Result<Decision, Failure>>>,
    asked: Arc<Mutex<Vec<Question>>>,
    /// How long it thinks.
    delay: Arc<Mutex<Duration>>,
    /// A statement it runs as it is asked: the world changing meanwhile.
    meanwhile: Arc<Mutex<Option<(PgPool, String)>>>,
    /// What it drafts, and what it was asked to draft from.
    draft: Arc<Mutex<serde_json::Value>>,
    drafts: Arc<Mutex<Vec<DraftRequest>>>,
}

impl Default for Oracle {
    fn default() -> Self {
        Oracle {
            decision: Arc::new(Mutex::new(Ok(Decision::new(true, 1.0, Cost::default())))),
            asked: Arc::default(),
            delay: Arc::default(),
            meanwhile: Arc::default(),
            draft: Arc::default(),
            drafts: Arc::default(),
        }
    }
}

impl Oracle {
    fn answers(&self, decision: Result<Decision, Failure>) {
        *self.decision.lock().unwrap() = decision;
    }

    fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

#[async_trait]
impl Ai for Oracle {
    async fn decide(&self, question: &Question) -> Result<Decision, Failure> {
        self.asked.lock().unwrap().push(question.clone());
        let meanwhile = self.meanwhile.lock().unwrap().clone();
        if let Some((pool, sql)) = meanwhile {
            sqlx::raw_sql(&sql).execute(&pool).await.unwrap();
        }
        let delay = *self.delay.lock().unwrap();
        tokio::time::sleep(delay).await;
        self.decision.lock().unwrap().clone()
    }

    async fn answer(&self, question: &Question) -> Result<Reply, Failure> {
        self.asked.lock().unwrap().push(question.clone());
        Ok(Reply::new(
            format!("A kind word for {}", question.question),
            Cost::new(100, 20, 0.0003),
        ))
    }

    async fn draft(&self, request: &DraftRequest) -> Result<DraftReply, Failure> {
        self.drafts.lock().unwrap().push(request.clone());
        Ok(DraftReply::new(
            self.draft.lock().unwrap().clone(),
            Cost::new(2400, 380, 0.012),
        ))
    }
}

#[derive(Clone, Default)]
struct Writes(Arc<Mutex<Vec<Execution>>>);

#[async_trait]
impl ActionExecutor for Writes {
    async fn execute(&self, execution: &Execution) -> Result<serde_json::Value, Failure> {
        self.0.lock().unwrap().push(execution.clone());
        Ok(json!({"ok": true}))
    }

    fn check(&self, operation: &str, _: &serde_json::Value) -> Result<(), String> {
        if operation == "block_customer" {
            Ok(())
        } else {
            Err(format!("no operation is named `{operation}`"))
        }
    }
}

struct Statements;

#[async_trait]
impl Documents for Statements {
    async fn generate(&self, request: &DocumentRequest) -> Result<Document, Failure> {
        let id = engine_key(&request.origin.key);
        Ok(Document::new(
            format!("Statement {id}"),
            format!("https://docs.example/{id}.pdf"),
        ))
    }
}

fn engine_key(key: &[Value]) -> String {
    match key {
        [Value::Int(i)] => i.to_string(),
        other => format!("{other:?}"),
    }
}

/// Customers as they were: `customers_history`, a row per change; and a
/// payment by Bob each day, of `acme`'s.
struct Past;

#[async_trait]
impl History for Past {
    fn table_at(&self, subject: &Subject) -> Option<String> {
        (subject.name() == "customers").then(|| {
            "SELECT DISTINCT ON (id) id, district_id, name, created_at, birthday, tags, notes, \
                    overdue_days, phone, email \
             FROM customers_history \
             WHERE valid_from <= current_setting('magic_automations.at')::timestamptz \
             ORDER BY id, valid_from DESC"
                .to_owned()
        })
    }

    async fn events(
        &self,
        owner: &str,
        _: &[String],
        from: SystemTime,
        to: SystemTime,
    ) -> Result<Vec<Event>, Failure> {
        let mut events = Vec::new();
        if owner != "acme" {
            return Ok(events);
        }
        let mut at = from;
        while at < to {
            at += Duration::from_secs(24 * 60 * 60);
            events.push(
                Event::new(
                    "acme",
                    format!("{at:?}"),
                    "customer.paid.v1",
                    json!({"id": 2}),
                )
                .time(at),
            );
        }
        Ok(events)
    }
}

/// The owners the application holds back, and those it cannot tell of:
/// their rules do not run. Counts how often it is asked.
#[derive(Clone, Default)]
struct Held(Arc<Mutex<HeldOwners>>);

#[derive(Default)]
struct HeldOwners {
    held: BTreeSet<String>,
    failing: BTreeSet<String>,
    asked: usize,
}

#[async_trait]
impl Owners for Held {
    async fn run(&self, owner: &str) -> Result<bool, Failure> {
        let mut owners = self.0.lock().unwrap();
        owners.asked += 1;
        if owners.failing.contains(owner) {
            return Err(Failure::transient("the subscriptions are away"));
        }
        Ok(!owners.held.contains(owner))
    }
}

impl Held {
    fn hold(&self, owner: &str, held: bool) {
        set(&mut self.0.lock().unwrap().held, owner, held);
    }

    fn fail(&self, owner: &str, failing: bool) {
        set(&mut self.0.lock().unwrap().failing, owner, failing);
    }

    /// How often it was asked since the last time this was.
    fn asked(&self) -> usize {
        std::mem::take(&mut self.0.lock().unwrap().asked)
    }
}

fn set(owners: &mut BTreeSet<String>, owner: &str, member: bool) {
    if member {
        owners.insert(owner.to_owned());
    } else {
        owners.remove(owner);
    }
}

/// The facts each owner shares, as the application keeps them.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<BTreeMap<String, Vec<SharedFact>>>>);

#[async_trait]
impl SharedFacts for Shared {
    async fn shared(&self, _: &mut PgConnection, owner: &str) -> Result<Vec<SharedFact>, Failure> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(owner)
            .cloned()
            .unwrap_or_default())
    }
}

impl Shared {
    fn of(&self, owner: &str) -> Vec<SharedFact> {
        self.0
            .lock()
            .unwrap()
            .get(owner)
            .cloned()
            .unwrap_or_default()
    }

    fn keep(&self, owner: &str, facts: Vec<SharedFact>) {
        self.0.lock().unwrap().insert(owner.to_owned(), facts);
    }
}

struct Shop {
    pool: PgPool,
    engine: Engine,
    clock: Clock,
    notices: Notices,
    outbox: Outbox,
    oracle: Oracle,
    writes: Writes,
    shared: Shared,
    held: Held,
}

/// A role of the whole server with `attributes`, made once.
async fn role(pool: &PgPool, name: &str, attributes: &str) {
    sqlx::raw_sql(&format!(
        "DO $$ BEGIN
             CREATE ROLE {name} NOLOGIN {attributes};
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$"
    ))
    .execute(pool)
    .await
    .unwrap();
}

/// The shop, its role and the engine's tables, with Ann and Bob in the
/// North and Cid in the South, none owing; the clock at noon.
async fn shop(pool: PgPool) -> Shop {
    role(&pool, ROLE, "").await;
    sqlx::raw_sql(include_str!("../examples/schema.sql"))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        "ALTER TABLE customers ADD COLUMN overdue_days int NOT NULL DEFAULT 0,
                               ADD COLUMN phone text, ADD COLUMN email text;
         INSERT INTO districts (name) VALUES ('North'), ('South');
         INSERT INTO customers (district_id, name, phone, email) VALUES
             (1, 'Ann', '+525550001', 'ann@example.com'),
             (1, 'Bob', '+525550002', 'bob@example.com'),
             (2, 'Cid', '+525550003', 'cid@example.com');
         CREATE TABLE customers_history (LIKE customers, valid_from timestamptz NOT NULL);
         GRANT SELECT ON customers_history TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    engine::install(&pool).await.unwrap();
    let clock = Clock(Arc::new(Mutex::new(noon().into())));
    let mut shop = Shop {
        engine: Engine::builder(
            pool.clone(),
            Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
        )
        .build(),
        pool: pool.clone(),
        clock: clock.clone(),
        notices: Notices::default(),
        outbox: Outbox::default(),
        oracle: Oracle::default(),
        writes: Writes::default(),
        shared: Shared::default(),
        held: Held::default(),
    };
    shop.engine = shop.another(pool, clock).await;
    shop
}

impl Shop {
    /// An engine of the shop, through `pool`, reading `clock`: another
    /// process.
    async fn another(&self, pool: PgPool, clock: Clock) -> Engine {
        let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
        Engine::builder(pool, facts)
            .clock(move || clock.now())
            .notifier(self.notices.clone())
            .channels(self.outbox.clone())
            .ai(self.oracle.clone())
            .executor(self.writes.clone())
            .documents(Statements)
            .history(Past)
            .shared_facts(self.shared.clone())
            .owners(self.held.clone())
            .retries(3, Duration::from_secs(30), Duration::from_secs(60))
            .build()
    }

    async fn owes(&self, name: &str, days: i32) {
        sqlx::query("UPDATE customers SET overdue_days = $2 WHERE name = $1")
            .bind(name)
            .bind(days)
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// Runs every job due, until none is.
    async fn work(&self) {
        while self.engine.work().await.unwrap() > 0 {}
    }
}

fn notify(title: &str) -> Action {
    Action::notify(
        "collections",
        title,
        "{{name}} owes for {{overdue_days}} days",
    )
}

fn whatsapp(text: &str) -> Action {
    Action::Send {
        channel: Channel::WhatsApp,
        to: "{{phone}}".into(),
        content: Content::Text {
            subject: None,
            text: text.into(),
            html: None,
        },
    }
}

fn email(text: &str) -> Action {
    Action::Send {
        channel: Channel::Email,
        to: "{{email}}".into(),
        content: Content::Text {
            subject: Some("Your account".into()),
            text: text.into(),
            html: None,
        },
    }
}

/// Overdue customers, swept every morning.
fn overdue() -> Definition {
    Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
        .condition("overdue_days > 0")
        .action(notify("{{name}} is overdue"))
}

/// `definition` set off by `trigger`.
fn on(mut definition: Definition, trigger: Trigger) -> Definition {
    definition.trigger = trigger;
    definition
}

/// A customer who paid, by the event that says so.
fn paid() -> Definition {
    Definition::new(
        "customers",
        Trigger::Event {
            types: vec!["customer.paid.v1".into()],
            key: EventKey::Body("/id".into()),
        },
    )
    .condition("overdue_days == 0")
    .action(notify("{{name}} paid"))
}

/// The rule `name`, active, and set to fire for the rows its condition
/// holds of already: its first sweep fires for every one of them.
async fn active(shop: &Shop, name: &str, definition: Definition) -> engine::Rule {
    let rule = shop
        .engine
        .create("acme", name, definition, Some("ann"))
        .await
        .unwrap();
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    rule
}

fn outcome(log: &[engine::LogEntry]) -> (u64, u64, RunOutcome) {
    log.iter()
        .find_map(|e| match &e.entry {
            Entry::Finished {
                evaluated,
                fired,
                outcome,
                ..
            } => Some((*evaluated, *fired, outcome.clone())),
            _ => None,
        })
        .expect("a finished run")
}

/// The keys a run logged it could not read, and how many its end counts.
fn not_readable(log: &[engine::LogEntry]) -> (Vec<Vec<Value>>, u64) {
    let keys = log
        .iter()
        .filter(|e| e.entry == Entry::NotReadable)
        .filter_map(|e| e.key.clone())
        .collect();
    let counted = log
        .iter()
        .find_map(|e| match &e.entry {
            Entry::Finished { not_readable, .. } => Some(*not_readable),
            _ => None,
        })
        .expect("a finished run");
    (keys, counted)
}

fn fired(log: &[engine::LogEntry]) -> usize {
    log.iter()
        .filter(|e| matches!(e.entry, Entry::Fired { .. }))
        .count()
}

// Rules and versions.

#[sqlx::test]
async fn editing_a_rule_saves_a_version_and_a_run_says_which(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = shop
        .engine
        .create("acme", "Overdue", overdue(), Some("ann"))
        .await
        .unwrap();
    assert_eq!((rule.version, rule.active, rule.halted), (1, false, false));
    let edited = shop
        .engine
        .edit(
            rule.id,
            overdue().condition("overdue_days > 5"),
            Some("bob"),
        )
        .await
        .unwrap();
    assert_eq!(edited.version, 2);
    assert_eq!(
        edited.definition.condition.as_deref(),
        Some("overdue_days > 5")
    );
    let versions = shop.engine.versions(rule.id).await.unwrap();
    assert_eq!(versions.len(), 2);
    assert_eq!(versions[0].definition, overdue());
    assert_eq!(versions[1].created_by.as_deref(), Some("bob"));

    shop.owes("Ann", 7).await;
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    let run = shop.engine.sweep(rule.id).await.unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert!(log
        .iter()
        .all(|e| e.version == 2 && e.rule == rule.id && e.run == run));
    assert_eq!(fired(&log), 1);
}

#[sqlx::test]
async fn a_rule_that_does_not_check_is_not_saved(pool: PgPool) {
    let shop = shop(pool).await;
    let refused = |e: Error| match e {
        Error::Invalid(invalid) => invalid.part().to_owned(),
        other => panic!("{other:?}"),
    };
    let unknown = overdue().condition("colour == 'red'");
    let err = shop
        .engine
        .create("acme", "R", unknown, None)
        .await
        .unwrap_err();
    assert_eq!(refused(err), "condition");
    let untold = overdue().action(notify("{{surname}}"));
    let err = shop
        .engine
        .create("acme", "R", untold, None)
        .await
        .unwrap_err();
    assert_eq!(refused(err), "actions[1].content.subject");
    let no_answer = overdue().action(notify("{{ai.answer}}"));
    let err = shop
        .engine
        .create("acme", "R", no_answer, None)
        .await
        .unwrap_err();
    assert_eq!(refused(err), "actions[1].content.subject");
    let operation = overdue().action(Action::Execute {
        operation: "delete_everything".into(),
        input: json!({}),
    });
    let err = shop
        .engine
        .create("acme", "R", operation, None)
        .await
        .unwrap_err();
    assert_eq!(refused(err), "actions[1].operation");
    let zone = overdue().time_zone("Mars/Olympus");
    let err = shop
        .engine
        .create("acme", "R", zone, None)
        .await
        .unwrap_err();
    assert_eq!(refused(err), "time_zone");
    let composite = Definition::new(
        "order_lines",
        Trigger::Event {
            types: vec!["line.added.v1".into()],
            key: EventKey::Subject,
        },
    )
    .action(notify("a line"));
    let err = shop
        .engine
        .create("acme", "R", composite, None)
        .await
        .unwrap_err();
    assert_eq!(refused(err), "trigger.key");

    shop.engine
        .create("acme", "R", overdue(), None)
        .await
        .unwrap();
    assert!(matches!(
        shop.engine.create("acme", "R", overdue(), None).await,
        Err(Error::NameTaken { .. })
    ));
    shop.engine
        .create("other", "R", overdue(), None)
        .await
        .unwrap();
    assert_eq!(
        shop.engine
            .rules("acme", RuleStatus::Live)
            .await
            .unwrap()
            .len(),
        1
    );
}

// Sweeps.

#[sqlx::test]
async fn a_sweep_fires_once_each_time_a_row_enters_the_state(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    shop.owes("Ann", 1).await;
    let first = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(first).await.unwrap()).1, 1);

    shop.clock.advance(Duration::from_secs(60));
    shop.owes("Bob", 3).await;
    let second = shop.engine.sweep(rule.id).await.unwrap();
    let log = shop.engine.log(second).await.unwrap();
    assert_eq!(
        outcome(&log),
        (1, 1, RunOutcome::Completed),
        "Bob alone: Ann still owes"
    );

    shop.clock.advance(Duration::from_secs(60));
    shop.owes("Ann", 0).await;
    let third = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(third).await.unwrap()).1, 0);

    shop.clock.advance(Duration::from_secs(60));
    shop.owes("Ann", 2).await;
    let fourth = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(fourth).await.unwrap()).1,
        1,
        "Ann again"
    );

    shop.work().await;
    assert_eq!(
        shop.notices.sorted(),
        ["Ann is overdue", "Ann is overdue", "Bob is overdue"]
    );
}

#[sqlx::test]
async fn a_sweep_runs_at_its_ticks_once_in_however_many_processes(pool: PgPool) {
    let shop = shop(pool).await;
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 2, 8, 0, 0).unwrap());
    active(&shop, "Overdue", overdue().time_zone("-06:00")).await;
    shop.owes("Ann", 1).await;
    // 09:00 at -06:00 is 15:00 UTC.
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 2, 14, 59, 0).unwrap());
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 2, 15, 0, 0).unwrap());
    let runs = shop.engine.sweep_due().await.unwrap();
    assert_eq!(runs.len(), 1);
    let log = shop.engine.log(runs[0]).await.unwrap();
    let tick = Utc.with_ymd_and_hms(2026, 12, 2, 15, 0, 0).unwrap();
    assert_eq!(
        log[0].entry,
        Entry::Triggered {
            by: Cause::Sweep { tick: tick.into() }
        }
    );
    assert!(
        shop.engine.sweep_due().await.unwrap().is_empty(),
        "the tick is taken"
    );
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 15, 0, 0).unwrap());
    assert_eq!(
        shop.engine.sweep_due().await.unwrap().len(),
        1,
        "the next morning"
    );
}

#[sqlx::test]
async fn a_sweep_fires_its_most_per_run_and_the_rest_at_the_next(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().guards(Guards::default().max_per_run(2)),
    )
    .await;
    for name in ["Ann", "Bob", "Cid"] {
        shop.owes(name, 1).await;
    }
    let first = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(first).await.unwrap()),
        (3, 2, RunOutcome::LimitReached)
    );
    shop.clock.advance(Duration::from_secs(60));
    let second = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(second).await.unwrap()),
        (1, 1, RunOutcome::Completed)
    );
}

#[sqlx::test]
async fn a_daily_schedule_runs_only_on_its_weekdays_in_its_zone_across_a_dst_change(pool: PgPool) {
    let shop = shop(pool).await;
    // Thursday, 11 March 2027; New York moves its clocks on Sunday the 14th.
    shop.clock
        .set(Utc.with_ymd_and_hms(2027, 3, 11, 12, 0, 0).unwrap());
    let rule = active(
        &shop,
        "Overdue",
        on(
            overdue().time_zone("America/New_York"),
            Trigger::sweep("daily mon fri 09:00".parse().unwrap()),
        ),
    )
    .await;
    shop.owes("Ann", 1).await;
    let swept_at = |runs: Vec<engine::RunId>| {
        let shop = &shop;
        async move {
            let mut ticks = Vec::new();
            for run in runs {
                if let Entry::Triggered {
                    by: Cause::Sweep { tick },
                } = &shop.engine.log(run).await.unwrap()[0].entry
                {
                    ticks.push(DateTime::<Utc>::from(*tick));
                }
            }
            ticks
        }
    };
    // Thursday at 09:00 in New York, 14:00 UTC: not one of its days.
    shop.clock
        .set(Utc.with_ymd_and_hms(2027, 3, 11, 14, 0, 0).unwrap());
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    // Friday at 09:00 EST.
    let friday = Utc.with_ymd_and_hms(2027, 3, 12, 14, 0, 0).unwrap();
    shop.clock.set(friday);
    assert_eq!(
        swept_at(shop.engine.sweep_due().await.unwrap()).await,
        [friday]
    );
    // The weekend: nothing, the Sunday of the change included.
    for day in [13, 14] {
        shop.clock
            .set(Utc.with_ymd_and_hms(2027, 3, day, 14, 0, 0).unwrap());
        assert!(shop.engine.sweep_due().await.unwrap().is_empty(), "{day}");
    }
    // Monday at 09:00 EDT is 13:00 UTC, an hour earlier than Friday's.
    shop.clock
        .set(Utc.with_ymd_and_hms(2027, 3, 15, 12, 59, 0).unwrap());
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    let monday = Utc.with_ymd_and_hms(2027, 3, 15, 13, 0, 0).unwrap();
    shop.clock.set(monday);
    assert_eq!(
        swept_at(shop.engine.sweep_due().await.unwrap()).await,
        [monday]
    );

    // A backtest runs it at the same ticks.
    let backtest = shop
        .engine
        .backtest(rule.id, friday.into(), monday.into())
        .await
        .unwrap();
    assert_eq!(backtest.moments, 1, "Monday's; Friday's is the start");
}

#[sqlx::test]
async fn a_sweep_that_fires_at_every_run_fires_for_every_row_in_the_state(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        on(
            overdue(),
            Trigger::sweep_every_run("daily 09:00".parse().unwrap()),
        ),
    )
    .await;
    shop.owes("Ann", 1).await;
    let first = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(first).await.unwrap()).1, 1);
    // A row fires again once what it started has run.
    shop.work().await;

    shop.clock.advance(Duration::from_secs(60));
    shop.owes("Bob", 3).await;
    let second = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(second).await.unwrap()),
        (2, 2, RunOutcome::Completed),
        "Ann again, and Bob"
    );
    shop.work().await;

    shop.clock.advance(Duration::from_secs(60));
    shop.owes("Ann", 0).await;
    let third = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(third).await.unwrap()).1, 1, "Bob");
    shop.work().await;

    // Edited back to firing on entering, it fires for no row already in
    // the state.
    shop.engine
        .edit(rule.id, overdue(), Some("ann"))
        .await
        .unwrap();
    shop.clock.advance(Duration::from_secs(60));
    shop.owes("Cid", 2).await;
    let fourth = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(fourth).await.unwrap()),
        (1, 1, RunOutcome::Completed),
        "Cid alone: Bob still owes"
    );

    shop.work().await;
    assert_eq!(
        shop.notices.sorted(),
        [
            "Ann is overdue",
            "Ann is overdue",
            "Bob is overdue",
            "Bob is overdue",
            "Cid is overdue"
        ]
    );
}

#[sqlx::test]
async fn the_guards_hold_a_sweep_that_fires_at_every_run(pool: PgPool) {
    let shop = shop(pool).await;
    let every_run = || {
        on(
            overdue(),
            Trigger::sweep_every_run("every 15m".parse().unwrap()),
        )
    };
    let cooled = active(
        &shop,
        "Cooled",
        every_run().guards(Guards::default().cooldown(Interval::days(1))),
    )
    .await;
    let hourly = active(
        &shop,
        "Hourly",
        every_run().guards(Guards::default().max_per_hour(1)),
    )
    .await;
    let per_run = active(
        &shop,
        "Per run",
        every_run().guards(Guards::default().max_per_run(1)),
    )
    .await;
    for name in ["Ann", "Bob"] {
        shop.owes(name, 1).await;
    }
    let held = |log: &[engine::LogEntry]| {
        log.iter()
            .filter_map(|e| match &e.entry {
                Entry::Held { guard } => Some(guard.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    let first = shop.engine.sweep(cooled.id).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(first).await.unwrap()).1, 2);
    shop.work().await;
    shop.clock.advance(Duration::from_secs(15 * 60));
    let second = shop.engine.sweep(cooled.id).await.unwrap();
    let log = shop.engine.log(second).await.unwrap();
    assert_eq!(outcome(&log).1, 0);
    let until: SystemTime = (noon() + Days::days(1)).into();
    assert_eq!(
        held(&log),
        [Guard::Cooldown { until }, Guard::Cooldown { until }]
    );

    let first = shop.engine.sweep(hourly.id).await.unwrap();
    let log = shop.engine.log(first).await.unwrap();
    assert_eq!(outcome(&log).1, 1);
    assert_eq!(held(&log), [Guard::MaxPerHour { most: 1 }]);

    let first = shop.engine.sweep(per_run.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(first).await.unwrap()),
        (2, 1, RunOutcome::LimitReached)
    );
    shop.work().await;
    shop.clock.advance(Duration::from_secs(60));
    let second = shop.engine.sweep(per_run.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(second).await.unwrap()),
        (2, 1, RunOutcome::LimitReached),
        "the first row again: every row in the state is a candidate"
    );
}

#[sqlx::test]
async fn a_message_of_a_sweep_that_fires_at_every_run_waits_for_quiet_hours_to_end_once(
    pool: PgPool,
) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        Definition::new(
            "customers",
            Trigger::sweep_every_run("every 15m".parse().unwrap()),
        )
        .condition("overdue_days > 0")
        .guards(Guards::default().quiet_hours(QuietHours {
            from: "21:00".parse().unwrap(),
            to: "08:00".parse().unwrap(),
        }))
        .action(whatsapp("You owe us, {{name}}"))
        .time_zone("America/Mexico_City"),
    )
    .await;
    shop.owes("Ann", 1).await;
    // 21:00 in Mexico City is 03:00 UTC.
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 3, 0, 0).unwrap());
    let run = shop.engine.sweep(rule.id).await.unwrap();
    shop.work().await;
    assert!(shop.outbox.sent("whatsapp").is_empty(), "it waits");
    let eight: SystemTime = Utc.with_ymd_and_hms(2026, 12, 3, 14, 0, 0).unwrap().into();
    let log = shop.engine.log(run).await.unwrap();
    assert!(log.iter().any(|e| matches!(
        &e.entry,
        Entry::Quiet { until, step, action, .. }
            if *until == eight && step == "0" && action == "send"
    )));

    // The sweeps of the night find her message waiting: they queue no other.
    for minute in [15, 30, 45] {
        shop.clock
            .set(Utc.with_ymd_and_hms(2026, 12, 3, 3, minute, 0).unwrap());
        let run = shop.engine.sweep(rule.id).await.unwrap();
        let log = shop.engine.log(run).await.unwrap();
        assert_eq!(fired(&log), 0, "at 03:{minute}");
        assert!(log.iter().any(|e| matches!(
            &e.entry,
            Entry::Repeated { window } if window.starts_with("sweep:")
        )));
    }
    // The 08:00 sweep comes before the worker sends it: still one message.
    shop.clock.set(eight.into());
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(fired(&shop.engine.log(run).await.unwrap()), 0, "at 08:00");
    shop.work().await;
    assert_eq!(
        shop.outbox.sent("whatsapp").len(),
        1,
        "one message at 08:00"
    );

    // Once it went out, the next sweep fires for her again.
    shop.clock.advance(Duration::from_secs(15 * 60));
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(fired(&shop.engine.log(run).await.unwrap()), 1, "at 08:15");
    shop.work().await;
    assert_eq!(shop.outbox.sent("whatsapp").len(), 2, "the next at 08:15");
}

#[sqlx::test]
async fn a_sweep_that_fires_at_every_run_waits_for_a_follow_up_it_started(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        Definition::new(
            "customers",
            Trigger::sweep_every_run("every 15m".parse().unwrap()),
        )
        .condition("overdue_days > 0")
        .guards(Guards::default().quiet_hours(QuietHours {
            from: "21:00".parse().unwrap(),
            to: "08:00".parse().unwrap(),
        }))
        .action(Action::FollowUp {
            after: Interval::hours(1),
            recheck: None,
            then: vec![whatsapp("You owe us, {{name}}")],
        })
        .time_zone("America/Mexico_City"),
    )
    .await;
    shop.owes("Ann", 1).await;
    // 21:00 in Mexico City is 03:00 UTC: the follow-up waits until 22:00.
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 3, 0, 0).unwrap());
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(fired(&shop.engine.log(run).await.unwrap()), 1, "at 21:00");
    shop.work().await;

    // The sweeps before the follow-up runs, and after it queued her message
    // for the morning, start no other chain.
    for (hour, minute) in [(3, 15), (3, 30), (3, 45), (4, 0), (4, 15)] {
        shop.clock
            .set(Utc.with_ymd_and_hms(2026, 12, 3, hour, minute, 0).unwrap());
        let run = shop.engine.sweep(rule.id).await.unwrap();
        assert_eq!(
            fired(&shop.engine.log(run).await.unwrap()),
            0,
            "at {hour}:{minute} UTC"
        );
        shop.work().await;
    }
    assert!(shop.outbox.sent("whatsapp").is_empty(), "it waits");
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 14, 0, 0).unwrap());
    shop.work().await;
    assert_eq!(
        shop.outbox.sent("whatsapp").len(),
        1,
        "one message at 08:00"
    );
}

// Events and requests.

#[sqlx::test]
async fn an_event_fires_for_the_rows_it_names_once_however_often_it_comes(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Paid", paid()).await;
    shop.owes("Ann", 4).await;
    let event = Event::new("acme", "e-1", "customer.paid.v1", json!({"id": 2}));
    let runs = shop.engine.handle(&event).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(fired(&shop.engine.log(runs[0]).await.unwrap()), 1);
    let again = shop.engine.handle(&event).await.unwrap();
    let log = shop.engine.log(again[0]).await.unwrap();
    assert!(log
        .iter()
        .any(|e| matches!(&e.entry, Entry::Repeated { window } if window == "event:e-1")));
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Bob paid"]);

    // Ann still owes: her event does not fire.
    let ann = Event::new("acme", "e-2", "customer.paid.v1", json!({"id": 1}));
    let run = shop.engine.handle(&ann).await.unwrap()[0];
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (1, 0, RunOutcome::Completed));
    assert!(log
        .iter()
        .any(|e| matches!(e.entry, Entry::Evaluated { holds: false, .. })));

    // An event of another type, or one that names no row, runs nothing.
    let other = Event::new("acme", "e-3", "customer.created.v1", json!({"id": 2}));
    assert!(shop.engine.handle(&other).await.unwrap().is_empty());
    let nameless = Event::new("acme", "e-4", "customer.paid.v1", json!({}));
    let run = shop.engine.handle(&nameless).await.unwrap()[0];
    assert!(matches!(
        outcome(&shop.engine.log(run).await.unwrap()).2,
        RunOutcome::Failed { .. }
    ));

    // A key the database refuses fails the run, and is not worth handing again.
    let misnamed = Event::new("acme", "e-6", "customer.paid.v1", json!({"id": "abc"}));
    let run = shop.engine.handle(&misnamed).await.unwrap()[0];
    assert!(matches!(
        outcome(&shop.engine.log(run).await.unwrap()).2,
        RunOutcome::Failed { .. }
    ));

    shop.engine.deactivate(rule.id).await.unwrap();
    let later = Event::new("acme", "e-5", "customer.paid.v1", json!({"id": 3}));
    assert!(shop.engine.handle(&later).await.unwrap().is_empty());
}

/// A registered event type names the rows of its subject where it says,
/// whatever key a rule listening to it stored; a rule about another subject
/// is refused it.
#[sqlx::test]
async fn a_registered_event_names_its_rows_where_its_type_says(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let from: SystemTime = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to: SystemTime = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap().into();
    let settled = |id: &str, at: SystemTime| {
        Event::new("acme", id, "customers.settled.v1", json!({"ids": [1, 3]}))
            .subject("2")
            .time(at)
    };
    let ledger = Ledger(BTreeMap::from([(
        "acme".to_owned(),
        vec![settled("past", from + Duration::from_secs(24 * 60 * 60))],
    )]));
    let clock = shop.clock.clone();
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    let engine = Engine::builder(pool, facts)
        .clock(move || clock.now())
        .notifier(shop.notices.clone())
        .history(ledger)
        .event(
            EventType::new("customers.settled.v1", Some("customers"))
                .label("Customers settled")
                .key(EventKey::Body("/ids".into())),
        )
        .event(
            EventType::new("districts.closed.v1", Some("districts"))
                .key(EventKey::Body("/ids".into())),
        )
        .build();
    assert_eq!(engine.events().len(), 2);
    assert_eq!(
        engine
            .event_type("customers.settled.v1")
            .unwrap()
            .label
            .as_deref(),
        Some("Customers settled")
    );
    let listening = |ty: &str| {
        Definition::new(
            "customers",
            Trigger::Event {
                types: vec![ty.into()],
                key: EventKey::Subject,
            },
        )
        .action(notify("{{name}} settled"))
    };
    let rule = engine
        .create("acme", "Settled", listening("customers.settled.v1"), None)
        .await
        .unwrap();
    engine.activate(rule.id, Existing::Include).await.unwrap();

    let run = engine.handle(&settled("e-1", to)).await.unwrap()[0];
    let log = engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (2, 2, RunOutcome::Completed));

    // A backtest reads the rows where the type says too: 1 and 3, not 2.
    let test = engine.backtest(rule.id, from, to).await.unwrap();
    assert_eq!(test.moments, 1);
    let keys: Vec<_> = test.firings.iter().map(|f| f.key.clone()).collect();
    assert_eq!(keys, [[Value::Int(1)], [Value::Int(3)]]);

    // A rule about customers listening to a type about districts is
    // refused when saved…
    let Err(Error::Invalid(refused)) = engine
        .create("acme", "Closed", listening("districts.closed.v1"), None)
        .await
    else {
        panic!("a rule about another subject than its event's is refused");
    };
    assert_eq!(refused.part(), "trigger.types[0]");
    assert_eq!(refused.code(), InvalidCode::NotListed);
    // …the same when an editor's saving is checked…
    let refused = engine
        .check_saving(
            &Saving::new(listening("districts.closed.v1")),
            &[],
            &[],
            None,
        )
        .unwrap_err();
    assert_eq!(refused.part(), "definition.trigger.types[0]");
    assert_eq!(refused.code(), InvalidCode::NotListed);
    // …and one saved before the type was registered fails each event.
    let before = shop
        .engine
        .create("acme", "Closed", listening("districts.closed.v1"), None)
        .await
        .unwrap();
    shop.engine
        .activate(before.id, Existing::Include)
        .await
        .unwrap();
    let closed = Event::new("acme", "e-2", "districts.closed.v1", json!({"ids": [1]}));
    let run = engine.handle(&closed).await.unwrap()[0];
    assert!(matches!(
        outcome(&engine.log(run).await.unwrap()).2,
        RunOutcome::Failed { .. }
    ));
}

#[sqlx::test]
#[should_panic(expected = "a key and no subject")]
async fn a_registered_key_names_rows_of_a_subject(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let facts = Facts::new(Catalog::introspect(&shop.pool, ROLE).await.unwrap());
    let _ = Engine::builder(pool, facts)
        .event(EventType::new("a.v1", None).key(EventKey::Body("/ids".into())));
}

#[sqlx::test]
#[should_panic(expected = "registered twice")]
async fn an_event_type_is_registered_once(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let facts = Facts::new(Catalog::introspect(&shop.pool, ROLE).await.unwrap());
    let _ = Engine::builder(pool, facts)
        .event(EventType::new("a.v1", None))
        .event(EventType::new("a.v1", Some("customers")));
}

/// An event runs its owner's rules and no other owner's, which neither run
/// for it nor log it.
#[sqlx::test]
async fn an_event_runs_only_its_owners_rules(pool: PgPool) {
    let shop = shop(pool).await;
    let paid_for = |owner: &str| {
        Definition::new(
            "customers",
            Trigger::Event {
                types: vec!["customer.paid.v1".into()],
                key: EventKey::Body("/id".into()),
            },
        )
        .action(notify(&format!("{owner}: {{{{name}}}} paid")))
    };
    let mut rules = BTreeMap::new();
    for owner in ["acme", "globex"] {
        let rule = shop
            .engine
            .create(owner, "Paid", paid_for(owner), None)
            .await
            .unwrap();
        shop.engine
            .activate(rule.id, Existing::Include)
            .await
            .unwrap();
        rules.insert(owner, rule.id);
    }
    for (owner, id) in [("acme", 1), ("globex", 2)] {
        let event = Event::new(
            owner,
            format!("e-{owner}"),
            "customer.paid.v1",
            json!({"id": id}),
        );
        let runs = shop.engine.handle(&event).await.unwrap();
        assert_eq!(runs.len(), 1, "{owner}'s rule alone");
        let log = shop.engine.log(runs[0]).await.unwrap();
        assert!(log.iter().all(|e| e.rule == rules[owner]));
    }
    shop.work().await;
    assert_eq!(
        shop.notices.titles(),
        ["acme: Ann paid", "globex: Bob paid"]
    );
    for owner in ["acme", "globex"] {
        let logged = shop.engine.rule_log(rules[owner], None, 100).await.unwrap();
        let causes: Vec<_> = logged
            .iter()
            .filter_map(|e| match &e.entry {
                Entry::Triggered {
                    by: Cause::Event { id, .. },
                } => Some(id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(causes, [format!("e-{owner}")]);
    }
}

#[sqlx::test]
async fn an_owner_held_back_runs_no_rule_and_runs_again_with_no_backlog(pool: PgPool) {
    let shop = shop(pool).await;
    let day = |d, h| Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap();
    shop.clock.set(day(1, 8));
    let swept = active(&shop, "Overdue", overdue()).await;
    let heard = active(&shop, "Paid", paid()).await;
    shop.owes("Ann", 1).await;
    shop.held.hold("acme", true);
    let event = |id: &str| Event::new("acme", id, "customer.paid.v1", json!({"id": 2}));

    for d in [1, 2] {
        shop.clock.set(day(d, 9));
        assert!(shop.engine.sweep_due().await.unwrap().is_empty(), "day {d}");
    }
    assert!(shop.engine.handle(&event("held")).await.unwrap().is_empty());
    shop.work().await;
    for rule in [swept.id, heard.id] {
        assert!(
            shop.engine
                .rule_log(rule, None, 100)
                .await
                .unwrap()
                .is_empty(),
            "nothing of a rule held back is logged"
        );
    }
    let rule = shop.engine.rule(swept.id).await.unwrap();
    assert!(rule.active, "its rules are left as they are");

    shop.held.hold("acme", false);
    shop.clock.set(day(3, 10));
    let runs = shop.engine.sweep_due().await.unwrap();
    assert_eq!(runs.len(), 1, "one sweep, not one per tick held back");
    assert_eq!(
        shop.engine.log(runs[0]).await.unwrap()[0].entry,
        Entry::Triggered {
            by: Cause::Sweep {
                tick: day(3, 9).into()
            }
        },
        "at its latest tick"
    );
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    assert_eq!(shop.engine.handle(&event("back")).await.unwrap().len(), 1);
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann is overdue", "Bob paid"]);
}

#[sqlx::test]
async fn an_owner_is_asked_once_a_pass_and_a_failure_holds_its_rules(pool: PgPool) {
    let shop = shop(pool).await;
    let day = |d, h| Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap();
    shop.clock.set(day(1, 8));
    let mut early = overdue();
    early.trigger = Trigger::sweep("daily 08:30".parse().unwrap());
    active(&shop, "Overdue", overdue()).await;
    active(&shop, "Overdue early", early).await;
    active(&shop, "Paid", paid()).await;
    shop.owes("Ann", 1).await;
    shop.held.asked();
    let event = |id: &str, ty: &str| Event::new("acme", id, ty, json!({"id": 2}));

    shop.held.hold("acme", true);
    shop.clock.set(day(1, 10));
    for _ in 0..3 {
        assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    }
    assert_eq!(shop.held.asked(), 3, "once a pass, not once a rule");
    assert!(shop
        .engine
        .handle(&event("other", "customer.left.v1"))
        .await
        .unwrap()
        .is_empty());
    assert_eq!(shop.held.asked(), 0, "not asked when no rule listens");

    shop.held.hold("acme", false);
    shop.held.fail("acme", true);
    assert!(matches!(
        shop.engine.handle(&event("failed", "customer.paid.v1")).await,
        Err(Error::Failure(f)) if f.is_transient()
    ));
    assert!(matches!(
        shop.engine.sweep_due().await,
        Err(Error::Failure(_))
    ));
    assert_eq!(
        shop.held.asked(),
        2,
        "once for the event, once for the pass"
    );
    shop.work().await;
    assert!(shop.notices.titles().is_empty(), "nothing ran");

    shop.held.fail("acme", false);
    assert_eq!(shop.engine.sweep_due().await.unwrap().len(), 2, "left due");
    assert_eq!(
        shop.engine
            .handle(&event("failed", "customer.paid.v1"))
            .await
            .unwrap()
            .len(),
        1,
        "the event handed again runs"
    );
}

#[sqlx::test]
async fn a_held_owners_rules_are_not_read(pool: PgPool) {
    let shop = shop(pool).await;
    let day = |d, h| Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap();
    shop.clock.set(day(1, 8));
    active(&shop, "Overdue", overdue()).await;
    // A rule that cannot be read fails the pass that reads it.
    sqlx::query("UPDATE magic_automations.versions SET definition = '{}'")
        .execute(&shop.pool)
        .await
        .unwrap();
    shop.clock.set(day(1, 10));

    shop.held.hold("acme", true);
    assert!(shop.engine.sweep_due().await.unwrap().is_empty(), "unread");
    shop.held.hold("acme", false);
    assert!(shop.engine.sweep_due().await.is_err(), "read once it runs");
}

#[sqlx::test]
async fn a_request_runs_a_rule_once(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = shop
        .engine
        .create("acme", "Paid", paid(), None)
        .await
        .unwrap();
    let keys = vec![vec![Value::Int(1)], vec![Value::Int(3)]];
    assert!(matches!(
        shop.engine.run(rule.id, keys.clone(), "r-0", None).await,
        Err(Error::Inactive(_))
    ));
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    let run = shop
        .engine
        .run(rule.id, keys.clone(), "r-1", Some("ann"))
        .await
        .unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(
        log[0].entry,
        Entry::Triggered {
            by: Cause::Manual {
                request: "r-1".into(),
                by: Some("ann".into())
            }
        }
    );
    assert_eq!(outcome(&log), (2, 2, RunOutcome::Completed));
    let again = shop.engine.run(rule.id, keys, "r-1", None).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(again).await.unwrap()).1, 0);
}

/// A rule reads the rows its role's policies show it, and never as a role
/// that bypasses them, whatever its session sets.
#[sqlx::test]
async fn a_rule_reads_only_as_a_role_row_level_security_holds(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    sqlx::raw_sql(
        "ALTER TABLE customers ENABLE ROW LEVEL SECURITY;
         CREATE POLICY north ON customers FOR SELECT TO automations_reader
             USING (district_id = 1);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let rule = active(&shop, "Paid", paid()).await;
    let sweep = active(&shop, "Overdue", overdue()).await;
    let keys = vec![vec![Value::Int(1)], vec![Value::Int(3)]];
    let run = shop
        .engine
        .run(rule.id, keys.clone(), "r-1", None)
        .await
        .unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(
        outcome(&log),
        (1, 1, RunOutcome::Completed),
        "Cid, in the South, is not read"
    );
    assert_eq!(not_readable(&log), (vec![vec![Value::Int(3)]], 1));

    role(&pool, "automations_superuser", "SUPERUSER").await;
    role(&pool, "automations_bypass", "BYPASSRLS").await;
    // Granted the read, so without the check Cid would fire.
    sqlx::raw_sql("GRANT SELECT ON ALL TABLES IN SCHEMA public TO automations_bypass")
        .execute(&pool)
        .await
        .unwrap();
    for (name, why) in [
        ("automations_superuser", RlsBypass::Superuser),
        ("automations_bypass", RlsBypass::BypassRls),
    ] {
        let past = Engine::builder(
            pool.clone(),
            Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
        )
        .session(engine::AsRole(name.into()))
        .history(Past)
        .build();
        let refused = |e: &Error| {
            matches!(
                e,
                Error::Facts(magic_automations::Error::BypassesRowSecurity { role, reason })
                    if role == name && *reason == why
            )
        };
        // A run that fails so is logged, and handing it again would not help.
        let run = past
            .run(rule.id, keys.clone(), &format!("r-{name}"), None)
            .await
            .unwrap();
        let log = past.log(run).await.unwrap();
        let reason = Error::Facts(magic_automations::Error::BypassesRowSecurity {
            role: name.into(),
            reason: why,
        })
        .to_string();
        assert_eq!(
            outcome(&log),
            (0, 0, RunOutcome::Failed { reason }),
            "{name}"
        );
        let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
        let to = Utc.with_ymd_and_hms(2026, 11, 2, 0, 0, 0).unwrap().into();
        let err = past.backtest(sweep.id, from, to).await.unwrap_err();
        assert!(refused(&err), "{name}: {err}");
    }
}

/// A key an event names that has no row is not read, as one the reader may
/// not see: neither is evaluated. A row read whose condition — computed in
/// the database when it is filtered by — is false is evaluated, with its
/// facts.
#[sqlx::test]
async fn an_event_says_which_rows_it_could_not_read_apart_from_those_that_do_not_hold(
    pool: PgPool,
) {
    let shop = shop(pool).await;
    active(&shop, "Paid", paid()).await;
    shop.owes("Bob", 2).await;
    let event = Event::new("acme", "a", "customer.paid.v1", json!({"id": [1, 2, 99]}));
    let run = shop.engine.handle(&event).await.unwrap()[0];
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (2, 1, RunOutcome::Completed));
    assert_eq!(not_readable(&log), (vec![vec![Value::Int(99)]], 1));
    let bob = log
        .iter()
        .find_map(|e| match &e.entry {
            Entry::Evaluated {
                holds: false,
                facts,
                error,
            } => Some((e.key.clone(), facts.clone(), error.clone())),
            _ => None,
        })
        .expect("Bob evaluated");
    assert_eq!(bob.0, Some(vec![Value::Int(2)]));
    assert_eq!(bob.1.get("overdue_days"), Some(&json!(2)));
    assert_eq!(bob.1.get("name"), Some(&json!("Bob")));
    assert_eq!(bob.2, None);
}

/// A run that could not read a row is recorded once beside the firings —
/// a run that read every row it names and fired nothing is not — at its
/// first row not read; `Engine::rule_runs` lists both kinds, the latest
/// first, a page at a time; and `Engine::prune` deletes and counts them
/// with the firings.
#[sqlx::test]
async fn a_run_that_could_not_read_a_row_is_kept_beside_the_firings(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Paid", paid()).await;
    shop.owes("Bob", 2).await;
    let unread = || async {
        sqlx::query_as::<_, (i64, i32, i64, DateTime<Utc>)>(
            "SELECT rule_id, version, run, at FROM magic_automations.listed ORDER BY run",
        )
        .fetch_all(&shop.pool)
        .await
        .unwrap()
    };
    let event = |id: &str, ids: serde_json::Value| {
        Event::new("acme", id, "customer.paid.v1", json!({"id": ids}))
    };
    let handle = |id: &'static str, ids: serde_json::Value| {
        let engine = &shop.engine;
        let event = event(id, ids);
        async move { engine.handle(&event).await.unwrap()[0] }
    };
    let quiet = handle("a", json!([2])).await;
    assert_eq!(outcome(&shop.engine.log(quiet).await.unwrap()).1, 0);
    assert_eq!(unread().await, []);

    let paid = handle("b", json!([1])).await;
    assert_eq!(outcome(&shop.engine.log(paid).await.unwrap()).1, 1);

    shop.clock.advance(Duration::from_secs(10));
    let blind = handle("c", json!([98, 99])).await;
    let log = shop.engine.log(blind).await.unwrap();
    assert_eq!(not_readable(&log).1, 2);
    let first = log
        .iter()
        .find(|e| e.entry == Entry::NotReadable)
        .unwrap()
        .at;
    assert_eq!(
        unread().await,
        [(
            rule.id.0,
            rule.version,
            blind.0,
            DateTime::<Utc>::from(first)
        )]
    );

    shop.clock.advance(Duration::from_secs(10));
    let both = handle("d", json!([1, 97])).await;
    let log = shop.engine.log(both).await.unwrap();
    assert_eq!((outcome(&log).1, not_readable(&log).1), (1, 1));

    let runs = |before: Option<engine::RunId>, limit| shop.engine.rule_runs(rule.id, before, limit);
    assert_eq!(runs(None, 10).await.unwrap(), [both, blind, paid]);
    assert_eq!(runs(None, 2).await.unwrap(), [both, blind]);
    assert_eq!(runs(Some(blind), 2).await.unwrap(), [paid]);
    assert_eq!(runs(Some(paid), 2).await.unwrap(), []);

    let pruned = shop
        .engine
        .prune(first - Duration::from_secs(1))
        .await
        .unwrap();
    assert_eq!(pruned, 1, "the firing of `paid` alone");
    assert_eq!(unread().await.len(), 2);
    assert_eq!(runs(None, 10).await.unwrap(), [both, blind]);

    shop.clock.advance(Duration::from_secs(60));
    let pruned = shop.engine.prune(shop.clock.now()).await.unwrap();
    assert_eq!(pruned, 3, "the firing and the two unread runs");
    assert_eq!(unread().await, []);
    assert_eq!(runs(None, 10).await.unwrap(), []);
}

/// An event's rows are read with their whole condition evaluated in memory,
/// and it decides as the database would have: a calculated fact, arithmetic
/// and a nullable field together; a null compared does not hold, with no
/// error, as a sweep would leave the row out.
#[sqlx::test]
async fn an_event_decides_a_condition_the_database_would_have_computed_as_it_would(pool: PgPool) {
    let shop = shop(pool).await;
    // Ann and Cid: two open orders in the last 30 days, owing; Ann born in
    // 1990, Cid's birthday unknown. Bob: one open order.
    sqlx::raw_sql(
        "INSERT INTO orders (id, customer_id, status, total, placed_at) VALUES
             (gen_random_uuid(), 1, 'open', 10, '2026-11-20 08:00Z'),
             (gen_random_uuid(), 1, 'open', 10, '2026-11-25 08:00Z'),
             (gen_random_uuid(), 2, 'open', 10, '2026-11-25 08:00Z'),
             (gen_random_uuid(), 3, 'open', 10, '2026-11-20 08:00Z'),
             (gen_random_uuid(), 3, 'open', 10, '2026-11-25 08:00Z');
         UPDATE customers SET overdue_days = 3;
         UPDATE customers SET birthday = '1990-05-01' WHERE name IN ('Ann', 'Bob');",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    let definition = on(
        open_orders(),
        Trigger::Event {
            types: vec!["customer.paid.v1".into()],
            key: EventKey::Body("/id".into()),
        },
    )
    .condition(
        "open_30d >= 2 && overdue_days * 2 > 5 \
         && birthday < timestamp('2000-01-01T00:00:00Z')",
    );
    active(&shop, "Open orders", definition).await;

    let event = Event::new("acme", "a", "customer.paid.v1", json!({"id": [1, 2, 3]}));
    let run = shop.engine.handle(&event).await.unwrap()[0];
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (3, 1, RunOutcome::Completed));
    assert_eq!(not_readable(&log), (vec![], 0));
    let not_held: Vec<_> = log
        .iter()
        .filter_map(|e| match &e.entry {
            Entry::Evaluated {
                holds: false,
                facts,
                error,
            } => Some((e.key.clone(), facts["open_30d"].clone(), error.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(
        not_held,
        [
            (Some(vec![Value::Int(2)]), json!(1), None),
            (Some(vec![Value::Int(3)]), json!(2), None),
        ]
    );
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann has 2 open orders"]);
}

/// A follow-up whose row its reader can no longer see says so, rather than
/// that its condition no longer holds; nothing more runs.
#[sqlx::test]
async fn a_follow_up_that_cannot_read_its_row_again_says_so(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().action(Action::FollowUp {
            after: Interval::days(3),
            recheck: None,
            then: vec![notify("{{name}} still owes")],
        }),
    )
    .await;
    shop.owes("Ann", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    shop.work().await;
    sqlx::raw_sql(
        "ALTER TABLE customers ENABLE ROW LEVEL SECURITY;
         CREATE POLICY south ON customers FOR SELECT TO automations_reader
             USING (district_id = 2);",
    )
    .execute(&pool)
    .await
    .unwrap();
    shop.clock.advance(Duration::from_secs(3 * 24 * 60 * 60));
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann is overdue"]);
    let outcomes: Vec<Outcome> = shop
        .engine
        .rule_log(rule.id, None, 100)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.entry {
            Entry::Action {
                action, outcome, ..
            } if action == "follow_up" => Some(outcome),
            _ => None,
        })
        .collect();
    assert_eq!(outcomes, [Outcome::NotReadable]);
}

/// The dead job of an overdue follow-up of Ann's, its recheck read as
/// `session`'s role once `setup` ran after the facts were read; and the
/// notices sent.
async fn dead_follow_up(pool: PgPool, session: &str, setup: &str) -> (engine::Job, Vec<String>) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().action(Action::FollowUp {
            after: Interval::days(3),
            recheck: None,
            then: vec![notify("{{name}} still owes")],
        }),
    )
    .await;
    shop.owes("Ann", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    shop.work().await;
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    sqlx::raw_sql(setup).execute(&pool).await.unwrap();
    let clock = shop.clock.clone();
    let engine = Engine::builder(pool.clone(), facts)
        .session(engine::AsRole(session.into()))
        .notifier(shop.notices.clone())
        .clock(move || clock.now())
        .build();
    shop.clock.advance(Duration::from_secs(3 * 24 * 60 * 60));
    while engine.work().await.unwrap() > 0 {}
    let mut dead = engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    assert_eq!(dead.len(), 1, "{:?}", shop.notices.titles());
    assert_eq!(dead[0].attempts, 1);
    (dead.remove(0), shop.notices.titles())
}

/// A follow-up's recheck refused for its session's role is dead at once,
/// though the role may read the table.
#[sqlx::test]
async fn a_follow_up_read_as_a_role_that_bypasses_row_level_security_is_dead(pool: PgPool) {
    role(&pool, "automations_bypass", "BYPASSRLS").await;
    let (job, notices) = dead_follow_up(
        pool,
        "automations_bypass",
        "GRANT SELECT ON customers TO automations_bypass",
    )
    .await;
    assert!(
        job.error
            .as_deref()
            .is_some_and(|e| e.contains("bypasses row-level security")),
        "{:?}",
        job.error
    );
    assert_eq!(notices, ["Ann is overdue"]);
}

/// A recheck the database refuses for what it says fails the same however
/// often it runs: dead at once, as a run is not handed again.
#[sqlx::test]
async fn a_follow_up_whose_recheck_the_database_refuses_is_dead(pool: PgPool) {
    let (job, notices) = dead_follow_up(
        pool,
        ROLE,
        "REVOKE SELECT ON customers FROM automations_reader",
    )
    .await;
    assert!(
        job.error
            .as_deref()
            .is_some_and(|e| e.contains("permission denied")),
        "{:?}",
        job.error
    );
    assert_eq!(notices, ["Ann is overdue"]);
}

// Guards.

#[sqlx::test]
async fn a_row_does_not_fire_within_the_cooldown(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Paid",
        paid().guards(Guards::default().cooldown(Interval::days(7))),
    )
    .await;
    let fire = |id: &str| Event::new("acme", id, "customer.paid.v1", json!({"id": 2}));
    shop.engine.handle(&fire("a")).await.unwrap();
    shop.clock.advance(Duration::from_secs(6 * 24 * 60 * 60));
    let held = shop.engine.handle(&fire("b")).await.unwrap()[0];
    let log = shop.engine.log(held).await.unwrap();
    let until: SystemTime = (noon() + Days::days(7)).into();
    assert!(log.iter().any(|e| e.entry
        == Entry::Held {
            guard: Guard::Cooldown { until }
        }));
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    let again = shop.engine.handle(&fire("c")).await.unwrap()[0];
    assert_eq!(fired(&shop.engine.log(again).await.unwrap()), 1);
    assert_eq!(shop.engine.rule(rule.id).await.unwrap().version, 1);
}

/// A customer who paid, thanked by WhatsApp alone.
fn thanked() -> Definition {
    let mut definition = paid();
    definition.actions = vec![whatsapp("Thank you, {{name}}")];
    definition
}

/// A firing whose every action died told nobody: it holds the row in no
/// cooldown and counts toward no most per hour — though the event that
/// made it, handed again, still fires once.
#[sqlx::test]
async fn a_firing_whose_every_action_died_holds_no_guard_back(pool: PgPool) {
    let shop = shop(pool).await;
    let guards = Guards::default()
        .cooldown(Interval::days(7))
        .max_per_hour(1);
    let rule = active(&shop, "Paid", thanked().guards(guards)).await;
    let fire = |id: &str, row: i64| Event::new("acme", id, "customer.paid.v1", json!({"id": row}));
    shop.outbox.fail(
        "whatsapp",
        Some(SendError::Refused(Refusal::other("not a WhatsApp number"))),
    );
    shop.engine.handle(&fire("a", 2)).await.unwrap();
    shop.work().await;
    let dead = shop.engine.jobs(rule.id, Some(JobState::Dead), 10);
    assert_eq!(dead.await.unwrap().len(), 1);

    let again = shop.engine.handle(&fire("a", 2)).await.unwrap()[0];
    let log = shop.engine.log(again).await.unwrap();
    assert_eq!(fired(&log), 0, "the same event fires once");
    assert!(log
        .iter()
        .any(|e| matches!(e.entry, Entry::Repeated { .. })));

    shop.outbox.fail("whatsapp", None);
    let next = shop.engine.handle(&fire("b", 2)).await.unwrap()[0];
    assert_eq!(fired(&shop.engine.log(next).await.unwrap()), 1);
    shop.work().await;
    assert_eq!(shop.outbox.sent("whatsapp").len(), 1);

    // The firing that told Bob counts.
    let third = shop.engine.handle(&fire("c", 3)).await.unwrap()[0];
    assert!(shop.engine.log(third).await.unwrap().iter().any(|e| e.entry
        == Entry::Held {
            guard: Guard::MaxPerHour { most: 1 }
        }));
}

/// A dead job retried by hand makes its firing count again.
#[sqlx::test]
async fn a_dead_job_retried_makes_its_firing_hold_the_cooldown_again(pool: PgPool) {
    let shop = shop(pool).await;
    let guards = Guards::default().cooldown(Interval::days(7));
    let rule = active(&shop, "Paid", thanked().guards(guards)).await;
    let fire = |id: &str| Event::new("acme", id, "customer.paid.v1", json!({"id": 2}));
    shop.outbox.fail(
        "whatsapp",
        Some(SendError::Refused(Refusal::other("not a WhatsApp number"))),
    );
    shop.engine.handle(&fire("a")).await.unwrap();
    shop.work().await;
    let dead = shop
        .engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    shop.outbox.fail("whatsapp", None);
    shop.engine.retry(dead[0].id).await.unwrap();
    shop.work().await;
    assert_eq!(shop.outbox.sent("whatsapp").len(), 1);

    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    let held = shop.engine.handle(&fire("b")).await.unwrap()[0];
    let until: SystemTime = (noon() + Days::days(7)).into();
    assert!(shop.engine.log(held).await.unwrap().iter().any(|e| e.entry
        == Entry::Held {
            guard: Guard::Cooldown { until }
        }));
}

#[sqlx::test]
async fn a_rule_fires_its_most_per_hour(pool: PgPool) {
    let shop = shop(pool).await;
    active(
        &shop,
        "Paid",
        paid().guards(Guards::default().max_per_hour(2)),
    )
    .await;
    let fire = |id: &str, row: i64| Event::new("acme", id, "customer.paid.v1", json!({"id": row}));
    for (id, row) in [("a", 1), ("b", 2)] {
        shop.owes("Ann", 0).await;
        shop.engine.handle(&fire(id, row)).await.unwrap();
    }
    let third = shop.engine.handle(&fire("c", 3)).await.unwrap()[0];
    let log = shop.engine.log(third).await.unwrap();
    assert!(log.iter().any(|e| e.entry
        == Entry::Held {
            guard: Guard::MaxPerHour { most: 2 }
        }));
    shop.clock.advance(Duration::from_secs(60 * 60));
    let later = shop.engine.handle(&fire("d", 3)).await.unwrap()[0];
    assert_eq!(fired(&shop.engine.log(later).await.unwrap()), 1);
}

#[sqlx::test]
async fn a_message_in_quiet_hours_waits_for_them_to_end(pool: PgPool) {
    let shop = shop(pool).await;
    let quiet = QuietHours {
        from: "21:00".parse().unwrap(),
        to: "08:00".parse().unwrap(),
    };
    let rule = active(
        &shop,
        "Paid",
        Definition::new(
            "customers",
            Trigger::Event {
                types: vec!["customer.paid.v1".into()],
                key: EventKey::Body("/id".into()),
            },
        )
        .guards(Guards::default().quiet_hours(quiet))
        .action(whatsapp("Thank you, {{name}}"))
        .action(notify("{{name}} paid"))
        .time_zone("America/Mexico_City"),
    )
    .await;
    // 20:59 in Mexico City is 02:59 UTC.
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 2, 59, 0).unwrap());
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    shop.work().await;
    assert_eq!(shop.outbox.sent("whatsapp").len(), 1);

    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 3, 0, 0).unwrap());
    let run = shop
        .engine
        .handle(&Event::new(
            "acme",
            "b",
            "customer.paid.v1",
            json!({"id": 2}),
        ))
        .await
        .unwrap()[0];
    shop.work().await;
    assert_eq!(shop.outbox.sent("whatsapp").len(), 1, "it waits");
    assert_eq!(
        shop.notices.titles(),
        ["Ann paid", "Bob paid"],
        "a notice does not"
    );
    let eight: SystemTime = Utc.with_ymd_and_hms(2026, 12, 3, 14, 0, 0).unwrap().into();
    let log = shop.engine.log(run).await.unwrap();
    assert!(log
        .iter()
        .any(|e| matches!(e.entry, Entry::Quiet { until, .. } if until == eight)));
    let pending = shop
        .engine
        .jobs(rule.id, Some(JobState::Pending), 10)
        .await
        .unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].run_at, eight);

    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 14, 0, 0).unwrap());
    shop.work().await;
    let sent = shop.outbox.sent("whatsapp");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1].to, "+525550002");
}

#[sqlx::test]
async fn nothing_fires_or_runs_while_a_kill_switch_is_on(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Paid", paid()).await;
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    shop.engine.halt(rule.id).await.unwrap();
    assert_eq!(shop.engine.work().await.unwrap(), 0, "its jobs wait");
    assert!(shop
        .engine
        .handle(&Event::new(
            "acme",
            "b",
            "customer.paid.v1",
            json!({"id": 2})
        ))
        .await
        .unwrap()
        .is_empty());
    let run = shop
        .engine
        .run(rule.id, vec![vec![Value::Int(2)]], "r", None)
        .await
        .unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()).2,
        RunOutcome::Halted
    );
    shop.engine.resume(rule.id).await.unwrap();

    shop.engine.halt_all(true).await.unwrap();
    assert!(shop.engine.is_halted().await.unwrap());
    assert_eq!(shop.engine.work().await.unwrap(), 0);
    shop.engine.halt_all(false).await.unwrap();
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann paid"]);
}

// Jobs.

#[sqlx::test]
async fn an_action_that_fails_does_not_stop_the_others_and_a_refusal_is_not_retried(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Paid",
        paid()
            .action(whatsapp("Thank you, {{name}}"))
            .action(email("Thank you, {{name}}")),
    )
    .await;
    shop.outbox.fail(
        "whatsapp",
        Some(SendError::Refused(Refusal::other("not a WhatsApp number"))),
    );
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    shop.work().await;
    assert_eq!(shop.outbox.sent("email").len(), 1);
    assert_eq!(shop.notices.titles(), ["Ann paid"]);
    let dead = shop
        .engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    assert_eq!(dead.len(), 1);
    assert_eq!(dead[0].attempts, 1, "a refusal is not asked again");
    assert_eq!(
        dead[0].error.as_deref(),
        Some("refused: not a WhatsApp number")
    );

    // Retried by hand, once the cause is fixed.
    shop.outbox.fail("whatsapp", None);
    shop.engine.retry(dead[0].id).await.unwrap();
    shop.work().await;
    assert_eq!(shop.outbox.sent("whatsapp").len(), 1);
    assert!(matches!(
        shop.engine.retry(dead[0].id).await,
        Err(Error::Job(_, _))
    ));
}

#[sqlx::test]
async fn a_provider_that_failed_is_asked_again_later_as_often_as_allowed(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Paid", paid().action(whatsapp("Thanks"))).await;
    shop.outbox
        .fail("whatsapp", Some(SendError::Failed("503".into())));
    let run = shop
        .engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap()[0];
    shop.work().await;
    let send = |jobs: Vec<engine::Job>| {
        jobs.into_iter()
            .find(|j| matches!(j.action, Action::Send { .. }))
            .unwrap()
    };
    let job = send(shop.engine.jobs(rule.id, None, 10).await.unwrap());
    assert_eq!((job.state, job.attempts), (JobState::Pending, 1));
    assert_eq!(job.run_at, shop.clock.now() + Duration::from_secs(30));

    shop.clock.advance(Duration::from_secs(30));
    shop.work().await;
    let job = send(shop.engine.jobs(rule.id, None, 10).await.unwrap());
    assert_eq!(
        job.run_at,
        shop.clock.now() + Duration::from_secs(60),
        "it doubles"
    );

    shop.clock.advance(Duration::from_secs(60));
    shop.work().await;
    let job = send(shop.engine.jobs(rule.id, None, 10).await.unwrap());
    assert_eq!((job.state, job.attempts), (JobState::Dead, 3));

    let outcomes: Vec<Outcome> = shop
        .engine
        .log(run)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.entry {
            Entry::Action {
                action, outcome, ..
            } if action == "send" => Some(outcome),
            _ => None,
        })
        .collect();
    assert!(matches!(outcomes[0], Outcome::Retrying { attempt: 1, .. }));
    assert!(matches!(outcomes[1], Outcome::Retrying { attempt: 2, .. }));
    assert!(matches!(outcomes[2], Outcome::Dead { .. }));
}

#[sqlx::test]
async fn a_job_whose_run_was_interrupted_is_never_run_again(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Paid", paid()).await;
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    // A process took it and stopped.
    sqlx::query(
        "UPDATE magic_automations.jobs SET state = 'running', attempts = 1, locked_until = $1",
    )
    .bind(noon() + Days::minutes(11))
    .execute(&shop.pool)
    .await
    .unwrap();
    assert_eq!(shop.engine.work().await.unwrap(), 0);
    shop.clock.advance(Duration::from_secs(12 * 60));
    assert_eq!(shop.engine.work().await.unwrap(), 0);
    let dead = shop
        .engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    assert_eq!(dead.len(), 1);
    assert!(shop.notices.titles().is_empty());
}

#[sqlx::test]
async fn a_follow_up_runs_only_if_its_condition_still_holds(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
            .condition("overdue_days > 0")
            .action(Action::FollowUp {
                after: Interval::days(3),
                recheck: None,
                then: vec![notify("{{name}} still owes, {{overdue_days}} days")],
            }),
    )
    .await;
    shop.owes("Ann", 1).await;
    shop.owes("Bob", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    shop.work().await;
    assert!(shop.notices.titles().is_empty(), "it waits 3 days");
    shop.owes("Ann", 4).await;
    shop.owes("Bob", 0).await;
    shop.clock.advance(Duration::from_secs(3 * 24 * 60 * 60));
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann still owes, 4 days"]);
    let outcomes: Vec<Outcome> = shop
        .engine
        .rule_log(rule.id, None, 100)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.entry {
            Entry::Action {
                action, outcome, ..
            } if action == "follow_up" => Some(outcome),
            _ => None,
        })
        .collect();
    assert!(outcomes.contains(&Outcome::StillHolds));
    assert!(outcomes.contains(&Outcome::NoLongerHolds));
}

/// A status its provider posted of a message, about the message whose
/// reference is `reference`.
fn status(reference: Option<String>, message: &str, status: DeliveryStatus) -> DeliveryUpdate {
    let mut update = DeliveryUpdate::new(message, status);
    update.reference = reference;
    update
}

/// What the log says of the messages of `rule`'s jobs, in order: the job,
/// its step, the status and why it failed.
async fn deliveries(
    shop: &Shop,
    rule: engine::RuleId,
) -> Vec<(engine::JobId, String, Delivery, String, Option<String>)> {
    let mut log = shop.engine.rule_log(rule, None, 100).await.unwrap();
    log.reverse();
    log.into_iter()
        .filter_map(|e| match e.entry {
            Entry::Delivery {
                job,
                step,
                status,
                message_id,
                reason,
                ..
            } => Some((job, step, status, message_id, reason)),
            _ => None,
        })
        .collect()
}

#[sqlx::test]
async fn each_message_carries_its_jobs_reference_and_its_status_never_goes_back(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Paid",
        paid()
            .action(whatsapp("Thank you, {{name}}"))
            .action(email("Thank you, {{name}}")),
    )
    .await;
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    shop.work().await;
    let jobs = shop.engine.jobs(rule.id, None, 10).await.unwrap();
    let job = |step: &str| jobs.iter().find(|j| j.step == step).unwrap().clone();
    let (notice, whatsapp, mail) = (job("0"), job("1"), job("2"));
    assert_eq!(whatsapp.delivery, None);

    // Each message, and the notice the application sends, carries its job's.
    let sent = shop.outbox.sent("whatsapp");
    assert_eq!(sent[0].reference, Some(whatsapp.id.reference()));
    assert_eq!(
        shop.outbox.sent("email")[0].reference,
        Some(mail.id.reference())
    );
    let told = shop.notices.0.lock().unwrap()[0].origin.reference.clone();
    assert_eq!(told, Some(notice.id.reference()));
    assert_eq!(
        engine::JobId::from_reference(sent[0].reference.as_deref().unwrap()),
        Some(whatsapp.id)
    );

    // Read before delivered stays read; a status told again is logged once.
    let on_whatsapp = |s| status(Some(whatsapp.id.reference()), "wamid.1", s);
    let mut read = on_whatsapp(DeliveryStatus::Read);
    let read_at = SystemTime::from(noon()) - Duration::from_secs(30);
    read.at = Some(read_at);
    assert!(shop.engine.record_delivery("acme", &read).await.unwrap());
    for later in [
        DeliveryStatus::Delivered,
        DeliveryStatus::Sent,
        DeliveryStatus::Failed,
        DeliveryStatus::Read,
    ] {
        assert!(!shop
            .engine
            .record_delivery("acme", &on_whatsapp(later))
            .await
            .unwrap());
    }
    let found = shop.engine.job("acme", whatsapp.id).await.unwrap().unwrap();
    assert_eq!(found.delivery, Some(Delivery::Read));
    assert_eq!(
        (found.run, found.rule, found.step.as_str()),
        (whatsapp.run, rule.id, "1")
    );

    // Another owner's status of the job is no status of it, nor is its job
    // that owner's to read.
    let mut failed = status(Some(mail.id.reference()), "m-1", DeliveryStatus::Failed);
    failed.reason = Some("550: no such mailbox".into());
    assert!(!shop
        .engine
        .record_delivery("globex", &failed)
        .await
        .unwrap());
    assert_eq!(shop.engine.job("globex", mail.id).await.unwrap(), None);
    // A failure, then the delivery that came after all.
    assert!(shop.engine.record_delivery("acme", &failed).await.unwrap());
    let delivered = status(Some(mail.id.reference()), "m-1", DeliveryStatus::Delivered);
    assert!(shop
        .engine
        .record_delivery("acme", &delivered)
        .await
        .unwrap());

    // A reference that is no job's, or none, is the application's own.
    for reference in [
        None,
        Some("order-42".to_owned()),
        Some(engine::JobId(999).reference()),
    ] {
        let update = status(reference, "x", DeliveryStatus::Delivered);
        assert!(!shop.engine.record_delivery("acme", &update).await.unwrap());
    }

    assert_eq!(
        deliveries(&shop, rule.id).await,
        [
            (
                whatsapp.id,
                "1".into(),
                Delivery::Read,
                "wamid.1".into(),
                None
            ),
            (
                mail.id,
                "2".into(),
                Delivery::Failed,
                "m-1".into(),
                Some("550: no such mailbox".into())
            ),
            (mail.id, "2".into(), Delivery::Delivered, "m-1".into(), None),
        ]
    );
    let log = shop.engine.log(whatsapp.run).await.unwrap();
    let entry = log
        .iter()
        .find(|e| matches!(e.entry, Entry::Delivery { .. }))
        .unwrap();
    assert_eq!(
        (entry.rule, entry.version, entry.key.clone()),
        (rule.id, whatsapp.version, Some(vec![Value::Int(1)]))
    );
    // Logged as it is told, at the moment the provider says it was read.
    assert_eq!(entry.at, shop.clock.now());
    assert!(matches!(entry.entry, Entry::Delivery { at: Some(at), .. } if at == read_at));

    // Once its job is pruned, a status of it is recorded nowhere.
    shop.clock.advance(Duration::from_secs(60));
    shop.engine.prune(shop.clock.now()).await.unwrap();
    assert_eq!(shop.engine.job("acme", whatsapp.id).await.unwrap(), None);
    assert!(!shop
        .engine
        .record_delivery("acme", &on_whatsapp(DeliveryStatus::Read))
        .await
        .unwrap());
}

#[sqlx::test]
async fn a_job_retried_by_hand_sends_a_new_message_whose_status_starts_afresh(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Paid", paid().action(whatsapp("Thank you"))).await;
    shop.outbox.fail("whatsapp", Some(SendError::Timeout));
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    shop.work().await;
    let dead = shop
        .engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    let job = dead[0].id;
    // The provider took it after all, and could not deliver it.
    let mut failed = status(Some(job.reference()), "wamid.1", DeliveryStatus::Failed);
    failed.reason = Some("131026".into());
    assert!(shop.engine.record_delivery("acme", &failed).await.unwrap());

    shop.outbox.fail("whatsapp", None);
    shop.engine.retry(job).await.unwrap();
    assert_eq!(
        shop.engine
            .job("acme", job)
            .await
            .unwrap()
            .unwrap()
            .delivery,
        None
    );
    shop.work().await;
    assert_eq!(
        shop.outbox.sent("whatsapp")[0].reference,
        Some(job.reference())
    );
    let sent = status(Some(job.reference()), "wamid.2", DeliveryStatus::Sent);
    assert!(shop.engine.record_delivery("acme", &sent).await.unwrap());
    assert_eq!(
        shop.engine
            .job("acme", job)
            .await
            .unwrap()
            .unwrap()
            .delivery,
        Some(Delivery::Sent)
    );
}

#[sqlx::test]
async fn an_approval_runs_what_it_approves_once_approved(pool: PgPool) {
    let shop = shop(pool).await;
    let approve = |title: &str| Action::Approval {
        audience: "managers".into(),
        title: "Block {{name}}?".into(),
        message: "{{name}} owes for {{overdue_days}} days.".into(),
        expires: Interval::hours(72),
        then: vec![Action::Execute {
            operation: "block_customer".into(),
            input: json!({"customer": "{{id}}", "reason": title}),
        }],
    };
    let rule = active(
        &shop,
        "Block",
        Definition::new("customers", Trigger::Manual).action(approve("overdue")),
    )
    .await;
    let keys = vec![
        vec![Value::Int(1)],
        vec![Value::Int(2)],
        vec![Value::Int(3)],
    ];
    shop.engine.run(rule.id, keys, "r", None).await.unwrap();
    shop.work().await;
    let asked: Vec<_> = shop.notices.0.lock().unwrap().clone();
    assert_eq!(asked.len(), 3, "{asked:?}");
    let approval = |name: &str| {
        let notice = asked
            .iter()
            .find(|n| n.title == format!("Block {name}?"))
            .unwrap();
        assert_eq!(notice.audience, "managers");
        assert!(notice.body.ends_with("owes for 0 days."));
        notice.approval.unwrap()
    };

    shop.engine.approve(approval("Ann"), "carol").await.unwrap();
    shop.engine.reject(approval("Bob"), "carol").await.unwrap();
    assert!(matches!(
        shop.engine.approve(approval("Bob"), "carol").await,
        Err(Error::Job(_, "answered"))
    ));
    shop.work().await;
    let writes = shop.writes.0.lock().unwrap().clone();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        writes[0].input,
        json!({"customer": "1", "reason": "overdue"})
    );
    assert_eq!(writes[0].origin.key, [Value::Int(1)]);
    assert!(writes[0].origin.idempotency_key.ends_with(":0.0"));

    shop.clock.advance(Duration::from_secs(72 * 60 * 60));
    shop.work().await;
    assert!(matches!(
        shop.engine.approve(approval("Cid"), "carol").await,
        Err(Error::Job(_, _))
    ));
    let outcomes: Vec<Outcome> = shop
        .engine
        .rule_log(rule.id, None, 100)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.entry {
            Entry::Action { outcome, .. } => Some(outcome),
            _ => None,
        })
        .collect();
    assert!(outcomes.contains(&Outcome::Approved { by: "carol".into() }));
    assert!(outcomes.contains(&Outcome::Rejected { by: "carol".into() }));
    assert!(outcomes.contains(&Outcome::Expired));
}

/// The approvals `rule` asked, by the name of the customer each is about.
fn approvals_of(shop: &Shop) -> BTreeMap<String, engine::JobId> {
    shop.notices
        .0
        .lock()
        .unwrap()
        .iter()
        .filter_map(|n| Some((n.title.clone(), n.approval?)))
        .collect()
}

#[sqlx::test]
async fn an_approval_answered_in_the_applications_transaction_rolls_back_with_it(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Block", block_after_approval()).await;
    let keys = vec![
        vec![Value::Int(1)],
        vec![Value::Int(2)],
        vec![Value::Int(3)],
    ];
    shop.engine.run(rule.id, keys, "r", None).await.unwrap();
    shop.work().await;
    let approvals = approvals_of(&shop);
    let (ann, bob, cid) = (
        approvals["Block Ann?"],
        approvals["Block Bob?"],
        approvals["Block Cid?"],
    );
    let answers = |shop: &Shop| {
        let engine = shop.engine.clone();
        async move {
            engine
                .rule_log(rule.id, None, 100)
                .await
                .unwrap()
                .into_iter()
                .filter(|e| {
                    matches!(
                        &e.entry,
                        Entry::Action {
                            outcome: Outcome::Approved { .. } | Outcome::Rejected { .. },
                            ..
                        }
                    )
                })
                .count()
        }
    };

    // Answered, then rolled back: nothing was answered, nothing runs.
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine.approve_in(&mut tx, ann, "carol").await.unwrap();
    shop.engine.reject_in(&mut tx, bob, "carol").await.unwrap();
    tx.rollback().await.unwrap();
    shop.work().await;
    assert!(shop.writes.0.lock().unwrap().is_empty());
    assert_eq!(answers(&shop).await, 0);
    assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await.len(), 3);

    // Answered with what the application records, committed together.
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine.approve_in(&mut tx, ann, "carol").await.unwrap();
    shop.engine.reject_in(&mut tx, bob, "carol").await.unwrap();
    // Answered already, in this transaction or another: refused.
    assert!(matches!(
        shop.engine.reject_in(&mut tx, ann, "dave").await,
        Err(Error::Job(job, "answered")) if job == ann
    ));
    // A refusal leaves the transaction as it was.
    sqlx::query("SELECT 1").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(matches!(
        shop.engine.approve(bob, "dave").await,
        Err(Error::Job(_, "answered"))
    ));
    shop.work().await;
    assert_eq!(shop.writes.0.lock().unwrap().len(), 1);
    assert_eq!(answers(&shop).await, 2);

    // Its time over, Cid's is answered no more, even before the engine
    // gives it up.
    shop.clock.advance(Duration::from_secs(72 * 60 * 60));
    let mut tx = shop.pool.begin().await.unwrap();
    assert!(matches!(
        shop.engine.approve_in(&mut tx, cid, "carol").await,
        Err(Error::Job(job, "answered")) if job == cid
    ));
    tx.commit().await.unwrap();
    assert!(matches!(
        shop.engine.reject(cid, "carol").await,
        Err(Error::Job(_, "answered"))
    ));
    assert!(matches!(
        shop.engine.approve(engine::JobId(999_999), "carol").await,
        Err(Error::Job(_, "answered"))
    ));
    shop.work().await;
    assert_eq!(shop.writes.0.lock().unwrap().len(), 1);
    assert!(cancellations(&shop, rule.id).await.is_empty());
}

#[sqlx::test]
async fn an_owners_waiting_approvals_are_those_neither_answered_expired_nor_cancelled(
    pool: PgPool,
) {
    let shop = shop(pool).await;
    let block = active(&shop, "Block", block_after_approval()).await;
    let soon = Definition::new("customers", Trigger::Manual).action(Action::Approval {
        audience: "{{name}}'s manager".into(),
        title: "Call {{name}}?".into(),
        message: "{{name}} owes for {{overdue_days}} days.".into(),
        expires: Interval::hours(1),
        then: vec![notify("call")],
    });
    let call = active(&shop, "Call", soon).await;
    let gone = active(&shop, "Gone", block_after_approval()).await;
    let theirs = shop
        .engine
        .create("globex", "Block", block_after_approval(), None)
        .await
        .unwrap();
    shop.engine
        .activate(theirs.id, Existing::Include)
        .await
        .unwrap();
    shop.owes("Bob", 4).await;
    let all = || {
        vec![
            vec![Value::Int(1)],
            vec![Value::Int(2)],
            vec![Value::Int(3)],
        ]
    };
    for rule in [block.id, call.id, gone.id, theirs.id] {
        shop.engine.run(rule, all(), "r", None).await.unwrap();
    }
    shop.work().await;
    let jobs = |rule: engine::RuleId| {
        let engine = shop.engine.clone();
        async move {
            let mut ids: Vec<engine::JobId> = engine
                .jobs(rule, Some(JobState::Waiting), 100)
                .await
                .unwrap()
                .into_iter()
                .map(|j| j.id)
                .collect();
            ids.sort();
            ids
        }
    };
    let (blocks, calls) = (jobs(block.id).await, jobs(call.id).await);
    assert_eq!((blocks.len(), calls.len()), (3, 3));

    let waiting = shop
        .engine
        .waiting_approvals("acme", None, 100)
        .await
        .unwrap();
    assert_eq!(waiting.len(), 9);
    let bob = waiting
        .iter()
        .find(|w| w.rule == call.id && w.key == [Value::Int(2)])
        .unwrap();
    assert_eq!(bob.rule_name, "Call");
    assert_eq!(bob.version, 1);
    assert_eq!(bob.audience, "Bob's manager");
    assert_eq!(bob.title, "Call Bob?");
    assert_eq!(bob.message, "Bob owes for 4 days.");
    assert_eq!(
        bob.expires_at,
        SystemTime::from(noon()) + Duration::from_secs(60 * 60)
    );
    let json = serde_json::to_value(bob).unwrap();
    assert_eq!(json["key"], json!([2]));
    assert_eq!(json["expires_at"], json!("2026-12-02T13:00:00Z"));
    assert!(waiting.iter().all(|w| w.rule != theirs.id));
    // In the order they were made, a page at a time.
    let ids: Vec<engine::JobId> = waiting.iter().map(|w| w.job).collect();
    let mut sorted = ids.clone();
    sorted.sort();
    assert_eq!(ids, sorted);
    let first = shop
        .engine
        .waiting_approvals("acme", None, 4)
        .await
        .unwrap();
    let rest = shop
        .engine
        .waiting_approvals("acme", Some(first[3].job), 100)
        .await
        .unwrap();
    let paged: Vec<engine::JobId> = first.iter().chain(&rest).map(|w| w.job).collect();
    assert_eq!(paged, ids);
    assert_eq!(
        shop.engine
            .waiting_approvals("globex", None, 100)
            .await
            .unwrap()
            .len(),
        3
    );

    // Answered, cancelled with their rule, or expired: no longer waiting.
    shop.engine.approve(blocks[0], "carol").await.unwrap();
    shop.engine.reject(blocks[1], "carol").await.unwrap();
    shop.engine.deactivate(gone.id).await.unwrap();
    shop.clock.advance(Duration::from_secs(2 * 60 * 60));
    let waiting: Vec<engine::JobId> = shop
        .engine
        .waiting_approvals("acme", None, 100)
        .await
        .unwrap()
        .iter()
        .map(|w| w.job)
        .collect();
    assert_eq!(waiting, [blocks[2]]);
    shop.work().await;
    assert_eq!(
        shop.engine
            .waiting_approvals("acme", None, 100)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(shop
        .engine
        .waiting_approvals("nobody", None, 100)
        .await
        .unwrap()
        .is_empty());
}

#[sqlx::test]
async fn a_new_version_cancels_the_follow_ups_and_approvals_that_wait_and_deactivating_cancels_every_job(
    pool: PgPool,
) {
    let shop = shop(pool).await;
    let definition = overdue()
        .action(Action::FollowUp {
            after: Interval::days(3),
            recheck: None,
            then: vec![notify("again")],
        })
        .action(whatsapp("Please pay"))
        .guards(Guards::default().quiet_hours(QuietHours {
            from: "00:00".parse().unwrap(),
            to: "23:59".parse().unwrap(),
        }));
    let rule = active(&shop, "Overdue", definition.clone()).await;
    for name in ["Ann", "Bob"] {
        shop.owes(name, 1).await;
    }
    shop.engine.sweep(rule.id).await.unwrap();
    shop.work().await;
    assert_eq!(kinds(&shop, rule.id, JobState::Pending).await.len(), 4);

    shop.engine.edit(rule.id, definition, None).await.unwrap();
    assert_eq!(
        kinds(&shop, rule.id, JobState::Pending).await,
        ["send", "send"]
    );
    let log = shop.engine.rule_log(rule.id, None, 100).await.unwrap();
    let cancelled = log
        .iter()
        .filter(|e| {
            matches!(&e.entry, Entry::Action { outcome: Outcome::Cancelled { cause, detail: None }, .. }
                if *cause == CancelCause::NewVersion)
        })
        .count();
    assert_eq!(cancelled, 2);

    shop.engine.deactivate(rule.id).await.unwrap();
    assert!(kinds(&shop, rule.id, JobState::Pending).await.is_empty());
    assert_eq!(kinds(&shop, rule.id, JobState::Cancelled).await.len(), 4);
}

/// The kinds of the jobs of `rule` in `state`.
async fn kinds(shop: &Shop, rule: engine::RuleId, state: JobState) -> Vec<&'static str> {
    shop.engine
        .jobs(rule, Some(state), 100)
        .await
        .unwrap()
        .into_iter()
        .map(|j| j.action.kind())
        .collect()
}

// Archiving and restoring.

/// Archives `rule` in a transaction of the application's, by `by`.
async fn archive(shop: &Shop, rule: engine::RuleId) -> Result<engine::Rule, Error> {
    let mut tx = shop.pool.begin().await.unwrap();
    let archived = shop.engine.archive_in(&mut tx, rule, Some("ann")).await?;
    tx.commit().await.unwrap();
    Ok(archived)
}

/// Restores `rule` in a transaction of the application's.
async fn restore(shop: &Shop, rule: engine::RuleId) -> Result<engine::Rule, Error> {
    let mut tx = shop.pool.begin().await.unwrap();
    let restored = shop.engine.restore_in(&mut tx, rule).await?;
    tx.commit().await.unwrap();
    Ok(restored)
}

/// The causes of the cancellations the log of `rule` says.
async fn cancellations(shop: &Shop, rule: engine::RuleId) -> Vec<(CancelCause, Option<String>)> {
    shop.engine
        .rule_log(rule, None, 100)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.entry {
            Entry::Action {
                outcome: Outcome::Cancelled { cause, detail },
                ..
            } => Some((cause, detail)),
            _ => None,
        })
        .collect()
}

fn block_after_approval() -> Definition {
    Definition::new("customers", Trigger::Manual)
        .action(Action::Approval {
            audience: "managers".into(),
            title: "Block {{name}}?".into(),
            message: "{{name}} owes.".into(),
            expires: Interval::hours(72),
            then: vec![Action::Execute {
                operation: "block_customer".into(),
                input: json!({"customer": "{{id}}"}),
            }],
        })
        .action(Action::FollowUp {
            after: Interval::days(3),
            recheck: None,
            then: vec![notify("again")],
        })
}

#[sqlx::test]
async fn an_archived_rule_is_inactive_runs_nothing_and_frees_its_name(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Block", block_after_approval()).await;
    let keys = vec![vec![Value::Int(1)], vec![Value::Int(2)]];
    shop.engine.run(rule.id, keys, "r", None).await.unwrap();
    shop.work().await;
    assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await.len(), 2);
    assert_eq!(kinds(&shop, rule.id, JobState::Pending).await.len(), 2);

    let archived = archive(&shop, rule.id).await.unwrap();
    assert!(archived.is_archived());
    assert!(!archived.active);
    assert_eq!(archived.archived_by.as_deref(), Some("ann"));
    assert!(kinds(&shop, rule.id, JobState::Waiting).await.is_empty());
    assert!(kinds(&shop, rule.id, JobState::Pending).await.is_empty());
    assert_eq!(
        cancellations(&shop, rule.id).await,
        vec![(CancelCause::Archived, None); 4]
    );
    let json = serde_json::to_value(&archived).unwrap();
    assert!(json["archived_at"].is_string(), "{json}");

    // Nothing runs it, nothing changes it, and it is archived once.
    let approval = shop.notices.0.lock().unwrap()[0].approval.unwrap();
    assert!(matches!(
        shop.engine.approve(approval, "carol").await,
        Err(Error::Job(_, "answered"))
    ));
    let one = vec![vec![Value::Int(1)]];
    assert!(matches!(
        shop.engine.run(rule.id, one, "again", None).await,
        Err(Error::Archived(id)) if id == rule.id
    ));
    assert!(matches!(
        shop.engine.activate(rule.id, Existing::Include).await,
        Err(Error::Archived(_))
    ));
    assert!(matches!(
        shop.engine
            .edit(rule.id, block_after_approval(), None)
            .await,
        Err(Error::Archived(_))
    ));
    assert!(matches!(
        archive(&shop, rule.id).await,
        Err(Error::Archived(_))
    ));
    shop.work().await;
    assert!(shop.writes.0.lock().unwrap().is_empty());

    // Listed apart.
    let live = |rules: Vec<engine::Rule>| rules.into_iter().map(|r| r.id).collect::<Vec<_>>();
    assert!(live(shop.engine.rules("acme", RuleStatus::Live).await.unwrap()).is_empty());
    assert_eq!(
        live(
            shop.engine
                .rules("acme", RuleStatus::Archived)
                .await
                .unwrap()
        ),
        [rule.id]
    );

    // Its name is free, and taken back only while no live rule has it.
    let again = shop
        .engine
        .create("acme", "Block", block_after_approval(), None)
        .await
        .unwrap();
    assert!(matches!(
        restore(&shop, rule.id).await,
        Err(Error::NameTaken { name, .. }) if name == "Block"
    ));
    assert!(restore(&shop, again.id)
        .await
        .is_err_and(|e| matches!(e, Error::NotArchived(id) if id == again.id)));
    archive(&shop, again.id).await.unwrap();
    assert_eq!(
        shop.engine
            .rules("acme", RuleStatus::Archived)
            .await
            .unwrap()
            .len(),
        2,
        "two archived rules of one name"
    );
    let restored = restore(&shop, rule.id).await.unwrap();
    assert!(!restored.is_archived() && !restored.active);
    assert_eq!(restored.archived_by, None);
    assert_eq!(
        live(shop.engine.rules("acme", RuleStatus::Live).await.unwrap()),
        [rule.id]
    );
    assert!(matches!(
        restore(&shop, again.id).await,
        Err(Error::NameTaken { .. })
    ));
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    shop.engine
        .run(rule.id, vec![vec![Value::Int(3)]], "after", None)
        .await
        .unwrap();
    shop.work().await;
    assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await.len(), 1);
}

#[sqlx::test]
async fn no_event_or_sweep_runs_an_archived_rule(pool: PgPool) {
    let shop = shop(pool).await;
    let swept = active(&shop, "Overdue", overdue()).await;
    let paid = active(&shop, "Paid", paid()).await;
    shop.owes("Ann", 1).await;
    archive(&shop, swept.id).await.unwrap();
    archive(&shop, paid.id).await.unwrap();
    assert!(matches!(
        shop.engine.sweep(swept.id).await,
        Err(Error::Archived(_))
    ));
    shop.clock.set(noon() + Days::days(1));
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    let event = Event::new("acme", "e", "customer.paid.v1", json!({"id": 2}));
    assert!(shop.engine.handle(&event).await.unwrap().is_empty());
    shop.work().await;
    assert!(shop.notices.titles().is_empty());
}

/// A sweep that holds its rule as the rule is archived applies and fires
/// nothing more: archiving takes its lease.
#[sqlx::test]
async fn a_sweep_under_way_fires_nothing_once_its_rule_is_archived(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .session(Slow(Arc::clone(&release)))
    .build();
    shop.owes("Ann", 1).await;
    let behind = tokio::spawn({
        let slow = slow.clone();
        async move { slow.sweep(rule.id).await }
    });
    swept(&shop.pool, rule.id).await;
    // Bob held at the sweep before, and no longer does: applied, the read
    // would forget him.
    sqlx::query("INSERT INTO magic_automations.holding (rule_id, subject) VALUES ($1, '[2]')")
        .bind(rule.id.0)
        .execute(&shop.pool)
        .await
        .unwrap();
    archive(&shop, rule.id).await.unwrap();
    release.notify_one();
    let run = behind.await.unwrap().unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()),
        (0, 0, RunOutcome::Archived)
    );
    let held: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.holding")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(held, 1, "it applied nothing of its read");

    // One that asks the AI as the rule is archived fires nothing either.
    let asks = active(
        &shop,
        "Asks",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    *shop.oracle.delay.lock().unwrap() = Duration::from_millis(500);
    let asking = tokio::spawn({
        let engine = shop.engine.clone();
        async move { engine.sweep(asks.id).await }
    });
    for _ in 0..500 {
        if shop.oracle.asked() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    archive(&shop, asks.id).await.unwrap();
    let run = asking.await.unwrap().unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()),
        (1, 0, RunOutcome::Archived)
    );
    assert!(shop
        .engine
        .jobs(asks.id, None, 10)
        .await
        .unwrap()
        .is_empty());
}

/// An approval answered as its rule is archived: whichever commits first,
/// what it approves never runs, and neither waits for the other forever.
#[sqlx::test]
async fn an_approval_answered_as_its_rule_is_archived_runs_nothing(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Block", block_after_approval()).await;
    let keys = vec![vec![Value::Int(1)], vec![Value::Int(2)]];
    shop.engine.run(rule.id, keys, "r", None).await.unwrap();
    shop.work().await;
    let approvals: Vec<_> = shop
        .notices
        .0
        .lock()
        .unwrap()
        .iter()
        .filter_map(|n| n.approval)
        .collect();
    assert_eq!(approvals.len(), 2);

    // Answered first: what it approves is a job the archive cancels.
    shop.engine.approve(approvals[0], "carol").await.unwrap();

    // Archived first: the answer waits for it, and finds nothing to answer.
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine
        .archive_in(&mut tx, rule.id, Some("ann"))
        .await
        .unwrap();
    let answering = tokio::spawn({
        let engine = shop.engine.clone();
        let approval = approvals[1];
        async move { engine.approve(approval, "carol").await }
    });
    waiting(&shop.pool).await;
    tx.commit().await.unwrap();
    assert!(matches!(
        answering.await.unwrap(),
        Err(Error::Job(_, "answered"))
    ));
    shop.work().await;
    assert!(shop.writes.0.lock().unwrap().is_empty());
    assert!(kinds(&shop, rule.id, JobState::Pending).await.is_empty());
    let causes = cancellations(&shop, rule.id).await;
    assert_eq!(causes.len(), 4, "the execute, an approval, two follow-ups");
    assert!(causes.iter().all(|(c, _)| *c == CancelCause::Archived));
}

/// A shared fact renamed renames it in the owner's archived rules too,
/// unchecked — what else they name may be archived with them — and an
/// archived rule never keeps a live rename from happening.
#[sqlx::test]
async fn renaming_a_shared_fact_renames_it_in_archived_rules(pool: PgPool) {
    let shop = shop(pool).await;
    let fortnight = Aggregation::sum("orders_by_customer", "total")
        .within(Window::Days(14))
        .by("placed_at");
    let spent_14d = SharedFact::new("customers", "spent_14d", fortnight.into());
    shop.shared.keep("acme", vec![spent_7d(), spent_14d]);
    let both = Definition::new("customers", Trigger::Manual)
        .condition("spent_7d > 0.0 && spent_14d > 0.0")
        .action(notify("{{name}}"));
    let archived = shop
        .engine
        .create("acme", "Both", both, None)
        .await
        .unwrap();
    let count = Aggregation::count("orders_by_customer")
        .within(Window::Days(7))
        .by("placed_at");
    let own = Definition::new("customers", Trigger::Manual)
        .fact(CalculatedFact::new("spent_week", count.into()))
        .condition("spent_7d > 0.0 && spent_week > 0")
        .action(notify("{{name}}"));
    let keeps = shop.engine.create("acme", "Own", own, None).await.unwrap();
    archive(&shop, archived.id).await.unwrap();
    archive(&shop, keeps.id).await.unwrap();
    // `spent_14d` is archived by the application: no longer shared.
    shop.shared.keep("acme", vec![spent_7d()]);

    let mut tx = shop.pool.begin().await.unwrap();
    let renamed = shop
        .engine
        .rename_shared_in(
            &mut tx,
            "acme",
            &[spent_7d()],
            "spent_7d",
            "spent_week",
            None,
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(renamed, [archived.id]);
    let now = shop.engine.rule(archived.id).await.unwrap();
    assert!(now.is_archived());
    assert_eq!(now.version, 1);
    assert_eq!(
        now.definition.condition.as_deref(),
        Some("spent_week > 0.0 && spent_14d > 0.0")
    );
    assert_eq!(shop.engine.rule(keeps.id).await.unwrap().version, 1);
}

/// The switches in the application's transaction: rolled back, nothing
/// changed — not the rule, not its jobs.
#[sqlx::test]
async fn a_switch_rolled_back_with_its_transaction_changes_nothing(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Block", block_after_approval()).await;
    shop.engine
        .run(rule.id, vec![vec![Value::Int(1)]], "r", None)
        .await
        .unwrap();
    shop.work().await;
    for switch in ["deactivate", "archive"] {
        let mut tx = shop.pool.begin().await.unwrap();
        match switch {
            "deactivate" => shop.engine.deactivate_in(&mut tx, rule.id).await.unwrap(),
            _ => drop(
                shop.engine
                    .archive_in(&mut tx, rule.id, None)
                    .await
                    .unwrap(),
            ),
        }
        tx.rollback().await.unwrap();
        let now = shop.engine.rule(rule.id).await.unwrap();
        assert!(now.active && !now.is_archived(), "{switch}");
        assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await.len(), 1);
        assert!(cancellations(&shop, rule.id).await.is_empty());
    }
    shop.engine.deactivate(rule.id).await.unwrap();
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine
        .activate_in(&mut tx, rule.id, Existing::Include)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(!shop.engine.rule(rule.id).await.unwrap().active);
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine
        .activate_in(&mut tx, rule.id, Existing::Include)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(shop.engine.rule(rule.id).await.unwrap().active);
}

/// A cancellation an earlier version logged in words reads with its cause.
#[sqlx::test]
async fn a_cancellation_logged_by_0_9_reads_with_its_cause(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Block", block_after_approval()).await;
    sqlx::query(
        "INSERT INTO magic_automations.log (at, run, rule_id, version, subject, entry) \
         VALUES (now(), 1, $1, 1, '[1]', $2), (now(), 1, $1, 1, '[1]', $3)",
    )
    .bind(rule.id.0)
    .bind(
        json!({"kind": "action", "job": 1, "step": "0", "action": "approval",
                 "outcome": {"outcome": "cancelled", "reason": "the rule was deactivated"}}),
    )
    .bind(
        json!({"kind": "action", "job": 2, "step": "1", "action": "follow_up",
                 "outcome": {"outcome": "cancelled", "reason": "a new version of the rule"}}),
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    let mut causes = cancellations(&shop, rule.id).await;
    causes.sort_by_key(|(c, _)| *c == CancelCause::Deactivated);
    assert_eq!(
        causes,
        [
            (CancelCause::NewVersion, None),
            (CancelCause::Deactivated, None)
        ]
    );
    assert_eq!(shop.engine.log(engine::RunId(1)).await.unwrap().len(), 2);
}

/// A restore whose transaction's snapshot predates a create of its name —
/// REPEATABLE READ — is refused as taken all the same, by the index.
#[sqlx::test]
async fn a_restore_from_an_older_snapshot_finds_its_name_taken(pool: PgPool) {
    let shop = shop(pool).await;
    let first = active(&shop, "Overdue", overdue()).await;
    archive(&shop, first.id).await.unwrap();
    let mut tx = shop.pool.begin().await.unwrap();
    sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ; SELECT 1")
        .execute(&mut *tx)
        .await
        .unwrap();
    shop.engine
        .create("acme", "Overdue", overdue(), None)
        .await
        .unwrap();
    assert!(matches!(
        shop.engine.restore_in(&mut tx, first.id).await,
        Err(Error::NameTaken { name, .. }) if name == "Overdue"
    ));
    tx.rollback().await.unwrap();
    assert!(shop.engine.rule(first.id).await.unwrap().is_archived());
}

/// A restore and a create of its name, at once: one waits for the other,
/// and the second is refused.
#[sqlx::test]
async fn a_restore_and_a_create_of_one_name_at_once_keep_it_one_rules(pool: PgPool) {
    let shop = shop(pool).await;
    let first = active(&shop, "Overdue", overdue()).await;
    archive(&shop, first.id).await.unwrap();

    // Created first.
    let mut tx = shop.pool.begin().await.unwrap();
    let shared = Vec::new();
    let created = shop
        .engine
        .create_in(&mut tx, "acme", "Overdue", overdue(), &shared, None)
        .await
        .unwrap();
    let restoring = tokio::spawn({
        let shop_pool = shop.pool.clone();
        let engine = shop.engine.clone();
        async move {
            let mut tx = shop_pool.begin().await.unwrap();
            engine.restore_in(&mut tx, first.id).await
        }
    });
    waiting(&shop.pool).await;
    tx.commit().await.unwrap();
    assert!(matches!(
        restoring.await.unwrap(),
        Err(Error::NameTaken { .. })
    ));

    // Restored first.
    archive(&shop, created).await.unwrap();
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine.restore_in(&mut tx, first.id).await.unwrap();
    let creating = tokio::spawn({
        let engine = shop.engine.clone();
        async move { engine.create("acme", "Overdue", overdue(), None).await }
    });
    waiting(&shop.pool).await;
    tx.commit().await.unwrap();
    assert!(matches!(
        creating.await.unwrap(),
        Err(Error::NameTaken { .. })
    ));
    let live = shop.engine.rules("acme", RuleStatus::Live).await.unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].id, first.id);
}

// Renaming.

/// Renames `rule` to `name` in a transaction of the application's.
async fn rename(shop: &Shop, rule: engine::RuleId, name: &str) -> Result<engine::Rule, Error> {
    let mut tx = shop.pool.begin().await.unwrap();
    let renamed = shop.engine.rename_in(&mut tx, rule, name).await?;
    tx.commit().await.unwrap();
    Ok(renamed)
}

/// A rename changes the name alone: no version is saved, the rule stays
/// active, and what waits of it still waits.
#[sqlx::test]
async fn a_rename_saves_no_version_and_cancels_nothing(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Block", block_after_approval()).await;
    shop.engine
        .run(rule.id, vec![vec![Value::Int(1)]], "r", None)
        .await
        .unwrap();
    shop.work().await;
    assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await.len(), 1);
    assert_eq!(kinds(&shop, rule.id, JobState::Pending).await.len(), 1);

    let renamed = rename(&shop, rule.id, "Block the late").await.unwrap();
    assert_eq!(renamed.name, "Block the late");
    assert_eq!(renamed.version, 1);
    assert!(renamed.active);
    assert_eq!(renamed.definition, rule.definition);
    assert_eq!(shop.engine.rule(rule.id).await.unwrap(), renamed);
    assert_eq!(shop.engine.versions(rule.id).await.unwrap().len(), 1);
    assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await.len(), 1);
    assert_eq!(kinds(&shop, rule.id, JobState::Pending).await.len(), 1);
    assert!(cancellations(&shop, rule.id).await.is_empty());
    let live = shop.engine.rules("acme", RuleStatus::Live).await.unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].name, "Block the late");

    // Its old name is free; to its own name, it stays as it is.
    shop.engine
        .create("acme", "Block", overdue(), None)
        .await
        .unwrap();
    assert_eq!(
        rename(&shop, rule.id, "Block the late").await.unwrap(),
        renamed
    );
}

/// A rename is refused an empty name, a name another live rule of the
/// owner has, and an archived rule; an archived rule's name, or another
/// owner's, is free.
#[sqlx::test]
async fn a_rename_is_refused_a_taken_name_and_an_archived_rule(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    let other = active(&shop, "Paid", paid()).await;

    assert!(matches!(
        rename(&shop, rule.id, " ").await,
        Err(Error::Invalid(invalid))
            if invalid.part() == "name" && invalid.code() == engine::InvalidCode::Empty
    ));
    assert!(matches!(
        rename(&shop, rule.id, "Paid").await,
        Err(Error::NameTaken { owner, name }) if owner == "acme" && name == "Paid"
    ));
    let long = "x".repeat(engine::LONGEST_NAME + 1);
    assert!(matches!(
        rename(&shop, rule.id, &long).await,
        Err(Error::Invalid(invalid)) if invalid.code() == engine::InvalidCode::TooLong
    ));
    assert!(matches!(
        shop.engine.create("acme", &long, overdue(), None).await,
        Err(Error::Invalid(invalid)) if invalid.part() == "name"
    ));
    let longest = "x".repeat(engine::LONGEST_NAME);
    assert_eq!(
        rename(&shop, rule.id, &longest).await.unwrap().name,
        longest
    );
    assert!(matches!(
        rename(&shop, engine::RuleId(999), "Gone").await,
        Err(Error::UnknownRule(_))
    ));
    shop.engine
        .create("globex", "Late", overdue(), None)
        .await
        .unwrap();
    assert_eq!(rename(&shop, rule.id, "Late").await.unwrap().name, "Late");

    archive(&shop, other.id).await.unwrap();
    assert!(matches!(
        rename(&shop, other.id, "Paid again").await,
        Err(Error::Archived(id)) if id == other.id
    ));
    assert_eq!(rename(&shop, rule.id, "Paid").await.unwrap().name, "Paid");
    assert_eq!(shop.engine.rule(other.id).await.unwrap().name, "Paid");
}

/// A rename and a create of one name at once: one waits for the other,
/// and the second is refused, whichever comes first.
#[sqlx::test]
async fn a_rename_and_a_create_of_one_name_at_once_keep_it_one_rules(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;

    // Renamed first.
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine
        .rename_in(&mut tx, rule.id, "Late")
        .await
        .unwrap();
    let creating = tokio::spawn({
        let engine = shop.engine.clone();
        async move { engine.create("acme", "Late", overdue(), None).await }
    });
    waiting(&shop.pool).await;
    tx.commit().await.unwrap();
    assert!(matches!(
        creating.await.unwrap(),
        Err(Error::NameTaken { name, .. }) if name == "Late"
    ));

    // Created first.
    let mut tx = shop.pool.begin().await.unwrap();
    let shared = Vec::new();
    let created = shop
        .engine
        .create_in(&mut tx, "acme", "Behind", overdue(), &shared, None)
        .await
        .unwrap();
    let renaming = tokio::spawn({
        let pool = shop.pool.clone();
        let engine = shop.engine.clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            engine.rename_in(&mut tx, rule.id, "Behind").await
        }
    });
    waiting(&shop.pool).await;
    tx.commit().await.unwrap();
    assert!(matches!(
        renaming.await.unwrap(),
        Err(Error::NameTaken { name, .. }) if name == "Behind"
    ));
    let mut names: Vec<String> = shop
        .engine
        .rules("acme", RuleStatus::Live)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.name)
        .collect();
    names.sort();
    assert_eq!(names, ["Behind", "Late"]);
    assert_eq!(shop.engine.rule(created).await.unwrap().name, "Behind");
}

/// A rename whose transaction's snapshot predates a create of the name —
/// REPEATABLE READ — is refused as taken all the same, by the index.
#[sqlx::test]
async fn a_rename_from_an_older_snapshot_finds_its_name_taken(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    let mut tx = shop.pool.begin().await.unwrap();
    sqlx::raw_sql("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ; SELECT 1")
        .execute(&mut *tx)
        .await
        .unwrap();
    shop.engine
        .create("acme", "Late", overdue(), None)
        .await
        .unwrap();
    assert!(matches!(
        shop.engine.rename_in(&mut tx, rule.id, "Late").await,
        Err(Error::NameTaken { name, .. }) if name == "Late"
    ));
    tx.rollback().await.unwrap();
    assert_eq!(shop.engine.rule(rule.id).await.unwrap().name, "Overdue");
}

/// A document whose generation fails for a while as its rule is archived,
/// or deactivated, is not retried, and what runs after one generated is
/// cancelled: the log says why, and what failed.
struct Archiving {
    pool: PgPool,
    engine: Arc<Mutex<Option<Engine>>>,
    answer: Result<Document, Failure>,
    cause: CancelCause,
}

#[async_trait]
impl Documents for Archiving {
    async fn generate(&self, request: &DocumentRequest) -> Result<Document, Failure> {
        let engine = self.engine.lock().unwrap().clone().unwrap();
        let mut tx = self.pool.begin().await.unwrap();
        let rule = request.origin.rule;
        match self.cause {
            CancelCause::Deactivated => engine.deactivate_in(&mut tx, rule).await.unwrap(),
            _ => drop(engine.archive_in(&mut tx, rule, None).await.unwrap()),
        }
        tx.commit().await.unwrap();
        self.answer.clone()
    }
}

fn answer_failed(name: &str) -> bool {
    name.starts_with("Fails")
}

#[sqlx::test]
async fn a_job_running_as_its_rule_is_archived_leaves_nothing_to_run(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let statement = Document::new("Statement", "https://docs.example/1.pdf");
    for (name, answer, cause) in [
        (
            "Fails",
            Err(Failure::transient("503")),
            CancelCause::Archived,
        ),
        ("Runs", Ok(statement.clone()), CancelCause::Archived),
        (
            "Fails off",
            Err(Failure::transient("503")),
            CancelCause::Deactivated,
        ),
        ("Runs off", Ok(statement), CancelCause::Deactivated),
    ] {
        let slot = Arc::new(Mutex::new(None));
        let engine = Engine::builder(
            pool.clone(),
            Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
        )
        .clock({
            let clock = shop.clock.clone();
            move || clock.now()
        })
        .notifier(shop.notices.clone())
        .documents(Archiving {
            pool: pool.clone(),
            engine: Arc::clone(&slot),
            answer,
            cause,
        })
        .build();
        *slot.lock().unwrap() = Some(engine.clone());
        let definition = Definition::new("customers", Trigger::Manual).action(Action::Document {
            kind: "statement".into(),
            then: vec![notify("{{document.url}}")],
        });
        let rule = engine.create("acme", name, definition, None).await.unwrap();
        engine.activate(rule.id, Existing::Include).await.unwrap();
        engine
            .run(rule.id, vec![vec![Value::Int(1)]], "r", None)
            .await
            .unwrap();
        while engine.work().await.unwrap() > 0 {}
        assert!(engine
            .jobs(rule.id, Some(JobState::Pending), 10)
            .await
            .unwrap()
            .is_empty());
        let expected = match answer_failed(name) {
            true => (cause, Some("503".to_owned())),
            false => (cause, None),
        };
        assert_eq!(cancellations(&shop, rule.id).await, [expected], "{name}");
    }
    assert!(shop.notices.titles().is_empty());
}

// The AI.

#[sqlx::test]
async fn the_ai_is_asked_only_of_the_rows_the_condition_holds_of(pool: PgPool) {
    let shop = shop(pool).await;
    let ask =
        AiCondition::new("Does {{name}} promise to pay?", ["name", "notes"], 0.8).extract(["date"]);
    let rule = active(
        &shop,
        "Promise",
        Definition::new(
            "customers",
            Trigger::Event {
                types: vec!["customer.paid.v1".into()],
                key: EventKey::Body("/id".into()),
            },
        )
        .condition("overdue_days > 0")
        .ask(ask)
        .action(notify("{{name}} pays on {{ai.date}}")),
    )
    .await;
    shop.owes("Ann", 3).await;
    shop.owes("Bob", 3).await;
    shop.oracle.answers(Ok(
        Decision::new(true, 0.93, Cost::new(1500, 40, 0.0002)).field("date", "2026-12-05")
    ));
    let event = |id: &str, row: i64| Event::new("acme", id, "customer.paid.v1", json!({"id": row}));
    let run = shop.engine.handle(&event("a", 1)).await.unwrap()[0];
    shop.engine.handle(&event("b", 3)).await.unwrap();
    {
        let asked = shop.oracle.asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "Cid owes nothing: the AI is not asked");
        assert_eq!(asked[0].question, "Does Ann promise to pay?");
        assert_eq!(
            asked[0].facts,
            BTreeMap::from([
                ("name".to_owned(), Value::from("Ann")),
                ("notes".to_owned(), Value::Null)
            ])
        );
        assert_eq!(asked[0].fields, ["date"]);
    }
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann pays on 2026-12-05"]);
    let log = shop.engine.log(run).await.unwrap();
    assert!(log.iter().any(|e| matches!(
        &e.entry,
        Entry::Asked { holds: true, confidence, cost, .. }
            if *confidence == 0.93 && cost.amount == 0.0002 && cost.input_tokens == 1500
    )));

    shop.oracle
        .answers(Ok(Decision::new(true, 0.5, Cost::default())));
    let unsure = shop.engine.handle(&event("c", 2)).await.unwrap()[0];
    let log = shop.engine.log(unsure).await.unwrap();
    assert_eq!(
        outcome(&log).1,
        0,
        "a yes under the threshold does not fire"
    );
    assert!(log.iter().any(|e| matches!(
        e.entry,
        Entry::Asked {
            holds: false,
            answer: true,
            ..
        }
    )));

    shop.oracle
        .answers(Err(Failure::transient("the provider is busy")));
    let failed = shop.engine.handle(&event("d", 2)).await;
    assert!(
        matches!(failed, Err(Error::Failure(_))),
        "the event comes again"
    );
    shop.oracle.answers(Ok(
        Decision::new(true, 0.9, Cost::default()).field("date", "Friday")
    ));
    shop.engine.handle(&event("d", 2)).await.unwrap();
    shop.work().await;
    assert_eq!(shop.notices.titles()[1], "Bob pays on Friday");
    assert_eq!(rule.version, 1);
}

#[sqlx::test]
async fn what_an_action_says_is_what_the_actions_after_it_use(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Statement",
        Definition::new("customers", Trigger::Manual).action(Action::Document {
            kind: "statement".into(),
            then: vec![Action::Ask {
                question: "{{name}}".into(),
                facts: vec!["name".into(), "overdue_days".into()],
                then: vec![Action::Send {
                    channel: Channel::WhatsApp,
                    to: "{{phone}}".into(),
                    content: Content::Template {
                        name: "statement".into(),
                        language: Some("es_MX".into()),
                        variables: vec![
                            Variable::new("1", "{{ai.answer}}"),
                            Variable::new("2", "{{document.url}}"),
                        ],
                    },
                }],
            }],
        }),
    )
    .await;
    let run = shop
        .engine
        .run(rule.id, vec![vec![Value::Int(3)]], "r", None)
        .await
        .unwrap();
    shop.work().await;
    let sent = shop.outbox.sent("whatsapp");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].to, "+525550003");
    assert_eq!(sent[0].variables["1"], "A kind word for Cid");
    assert_eq!(sent[0].variables["2"], "https://docs.example/3.pdf");
    let log = shop.engine.log(run).await.unwrap();
    assert!(log.iter().any(|e| matches!(
        &e.entry,
        Entry::Action { action, outcome: Outcome::Done { cost: Some(cost), .. }, .. }
            if action == "ask" && cost.output_tokens == 20
    )));
}

#[sqlx::test]
async fn the_application_narrows_the_thresholds_a_rule_is_saved_with(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let asking = |threshold| {
        Definition::new(
            "customers",
            Trigger::Event {
                types: vec!["customer.paid.v1".into()],
                key: EventKey::Body("/id".into()),
            },
        )
        .ask(AiCondition::new("Will {{name}} pay?", ["name"], threshold))
        .action(notify("{{name}} will pay"))
    };
    // Saved before the application narrowed its thresholds.
    let before = active(&shop, "Before", asking(0.3)).await;
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    let narrowed = Engine::builder(pool, facts)
        .notifier(shop.notices.clone())
        .ai(shop.oracle.clone())
        .thresholds(0.5..=0.99)
        .build();
    assert_eq!(narrowed.thresholds(), Thresholds::within(0.5..=0.99));
    assert_eq!(shop.engine.thresholds(), Thresholds::ANY);
    let listed = narrowed.listing("acme").await.unwrap().thresholds;
    assert_eq!((listed.least, listed.most), (0.5, 0.99));
    let listed = shop.engine.listing("acme").await.unwrap().thresholds;
    assert_eq!((listed.least, listed.most), (0.0, 1.0));

    for threshold in [0.3, 1.0] {
        match narrowed
            .create("acme", "Unsure", asking(threshold), None)
            .await
        {
            Err(Error::Invalid(invalid)) => {
                assert_eq!(
                    (invalid.part(), invalid.code()),
                    ("ask.threshold", InvalidCode::Threshold)
                );
                assert_eq!(invalid.reason(), "a confidence is from 0.5 to 0.99");
            }
            other => panic!("{other:?}"),
        }
    }
    let refused = narrowed
        .check_saving(&Saving::new(asking(0.3)), &[], &[], None)
        .unwrap_err();
    assert_eq!(refused.part(), "definition.ask.threshold");
    assert!(narrowed.check(&asking(0.3)).is_err());
    assert!(narrowed.check(&asking(0.5)).is_ok());
    narrowed
        .create("acme", "Sure", asking(0.99), None)
        .await
        .unwrap();

    // What was saved before still runs, as it was saved, and is refused
    // only once it is edited.
    shop.owes("Ann", 3).await;
    shop.oracle
        .answers(Ok(Decision::new(true, 0.4, Cost::default())));
    let event = Event::new("acme", "a", "customer.paid.v1", json!({"id": 1}));
    narrowed.handle(&event).await.unwrap();
    while narrowed.work().await.unwrap() > 0 {}
    assert_eq!(shop.notices.titles(), ["Ann will pay"]);
    // Saved again keeping its threshold — edited, or a shared fact it names
    // renamed — it is taken; moved, it is held to the range.
    narrowed
        .edit(before.id, asking(0.3).condition("overdue_days > 1"), None)
        .await
        .unwrap();
    match narrowed.edit(before.id, asking(0.4), None).await {
        Err(Error::Invalid(invalid)) => assert_eq!(invalid.part(), "ask.threshold"),
        other => panic!("{other:?}"),
    }
}

#[sqlx::test]
async fn a_shared_fact_is_renamed_in_a_rule_saved_before_the_thresholds_narrowed(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    shop.shared.keep("acme", vec![spent_7d()]);
    let rule = active(
        &shop,
        "Big spender",
        Definition::new("customers", Trigger::Manual)
            .condition("spent_7d > 5.0")
            .ask(AiCondition::new("Will {{name}} buy again?", ["name"], 0.3))
            .action(notify("{{name}} spent {{spent_7d}}")),
    )
    .await;
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    let narrowed = Engine::builder(pool, facts)
        .shared_facts(shop.shared.clone())
        .thresholds(0.5..=0.99)
        .build();
    let mut tx = shop.pool.begin().await.unwrap();
    let renamed = narrowed
        .rename_shared_in(
            &mut tx,
            "acme",
            &shop.shared.of("acme"),
            "spent_7d",
            "spent_week",
            None,
        )
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(renamed, [rule.id]);
    let now = narrowed.rule(rule.id).await.unwrap();
    assert_eq!(
        now.definition.condition.as_deref(),
        Some("spent_week > 5.0")
    );
    assert_eq!(now.definition.ask.map(|a| a.threshold), Some(0.3));
}

#[sqlx::test]
async fn a_question_to_the_ai_quotes_only_the_facts_it_tells(pool: PgPool) {
    let shop = shop(pool).await;
    let refused = |definition: Definition| {
        let engine = shop.engine.clone();
        async move {
            match engine.create("acme", "Quotes", definition, None).await {
                Err(Error::Invalid(invalid)) => (invalid.part().to_owned(), invalid.to_string()),
                other => panic!("{other:?}"),
            }
        }
    };
    let (part, reason) = refused(
        overdue()
            .ask(AiCondition::new(
                "Will {{name}} at {{phone}} pay?",
                ["name"],
                0.5,
            ))
            .action(notify("x")),
    )
    .await;
    assert_eq!(part, "ask.question");
    assert!(reason.contains("`phone`"), "{reason}");
    let (part, _) = refused(overdue().action(Action::Ask {
        question: "Write to {{name}}".into(),
        facts: vec!["phone".into()],
        then: vec![notify("{{ai.answer}}")],
    }))
    .await;
    assert_eq!(part, "actions[1].question");
}

#[sqlx::test]
async fn a_description_is_drafted_from_the_schema_and_checked(pool: PgPool) {
    let shop = shop(pool).await;
    *shop.oracle.draft.lock().unwrap() = json!({
        "definition": {
            "subject": "customers",
            "trigger": {"on": "sweep", "schedule": "daily 09:00"},
            "condition": "overdue_days >= 3",
            "ask": {
                "question": "Has {{name}} promised to pay? {{secret}}",
                "facts": ["name"], "fields": [], "threshold": 0.8,
            },
            "actions": [
                {"do": "send", "channel": "whatsapp", "to": "{{phone}}",
                 "content": {"text": {"text": "{{name}}, you owe {{overdue_days}} days"}}},
                {"do": "notify", "audience": "", "content": {"text": {"subject": "{{name}} owes", "text": "-"}}},
            ],
        },
        "unresolved": [{"part": "actions[1].audience", "question": "Who should be told?"}],
    });
    let vocabulary = Vocabulary::default()
        .event(EventType::new("customer.paid.v1", Some("customers")))
        .audience(Named::new("collections"));
    let words = "Remind customers 3 days overdue on WhatsApp, then tell someone";
    let drafted = shop
        .engine
        .describe("acme", words, &vocabulary)
        .await
        .unwrap();

    let request = shop.oracle.drafts.lock().unwrap()[0].clone();
    assert_eq!(request.description, words);
    for told in [
        "Someone who buys.",
        "overdue_days",
        "customer.paid.v1",
        "collections",
    ] {
        assert!(request.instruction.contains(told), "{told}");
    }
    for row in ["Ann", "+525550001", "ann@example.com"] {
        assert!(!request.instruction.contains(row), "a row's {row} is told");
    }
    assert_eq!(request.schema["properties"]["definition"]["type"], "object");

    let missing: Vec<_> = drafted
        .missing
        .iter()
        .map(|m| (m.part.as_str(), m.kind))
        .collect();
    assert_eq!(
        missing,
        [
            ("ask.question", MissingKind::Refused),
            ("actions[1].audience", MissingKind::Unresolved),
        ]
    );
    let definition = &drafted.definition;
    assert_eq!(definition.condition.as_deref(), Some("overdue_days >= 3"));
    assert_eq!(definition.ask.as_ref().unwrap().question, "");
    assert_eq!(definition.actions.len(), 2);
    assert_eq!(drafted.cost, Cost::new(2400, 380, 0.012));
    let json = serde_json::to_value(&drafted).unwrap();
    assert_eq!(json["missing"][1]["kind"], "unresolved");
    assert_eq!(json["missing"][1]["detail"], "Who should be told?");
    assert_eq!(json["missing"][0]["code"], "placeholder");
    assert_eq!(
        json["missing"][0]["unlisted"],
        json!({"kind": "fact", "name": "secret"})
    );
    // The description states no limit and no time zone.
    assert!(json["definition"].get("guards").is_none());
    assert!(json["definition"].get("time_zone").is_none());
    assert!(shop
        .engine
        .rules("acme", RuleStatus::Live)
        .await
        .unwrap()
        .is_empty());

    *shop.oracle.draft.lock().unwrap() = json!("I would rather not");
    let answered = shop.engine.describe("acme", words, &vocabulary).await;
    assert!(matches!(answered, Err(Error::Failure(f)) if !f.is_transient()));
}

// The log.

#[sqlx::test]
async fn the_log_says_what_set_a_run_off_what_it_read_decided_and_did(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Paid", paid().action(email("Thanks, {{name}}"))).await;
    let run = shop
        .engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 2}),
        ))
        .await
        .unwrap()[0];
    shop.work().await;
    let log = shop.engine.log(run).await.unwrap();
    let kinds: Vec<&str> = log
        .iter()
        .map(|e| match &e.entry {
            Entry::Triggered { .. } => "triggered",
            Entry::Evaluated { .. } => "evaluated",
            Entry::Fired { .. } => "fired",
            Entry::Finished { .. } => "finished",
            Entry::Action { .. } => "action",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "triggered",
            "evaluated",
            "fired",
            "finished",
            "action",
            "action"
        ]
    );
    assert_eq!(
        log[0].entry,
        Entry::Triggered {
            by: Cause::Event {
                id: "a".into(),
                ty: "customer.paid.v1".into()
            }
        }
    );
    let Entry::Evaluated { holds, facts, .. } = &log[1].entry else {
        panic!("{:?}", log[1]);
    };
    assert!(holds);
    assert_eq!(facts["name"], json!("Bob"));
    assert_eq!(facts["overdue_days"], json!(0));
    assert_eq!(facts["email"], json!("bob@example.com"));
    assert_eq!(log[1].key, Some(vec![Value::Int(2)]));
    let Entry::Fired { window, jobs } = &log[2].entry else {
        panic!("{:?}", log[2]);
    };
    assert_eq!((window.as_str(), jobs.len()), ("event:a", 2));
    assert!(log[4..].iter().all(|e| matches!(
        e.entry,
        Entry::Action {
            outcome: Outcome::Done { .. },
            ..
        }
    )));
    let latest = shop.engine.rule_log(rule.id, None, 2).await.unwrap();
    assert_eq!(latest.len(), 2);
    assert!(latest.iter().all(|e| e.run == run));
    // Paged, every entry once, though many share their moment.
    let mut paged = Vec::new();
    let mut after = None;
    loop {
        let page = shop.engine.rule_log(rule.id, after, 2).await.unwrap();
        let Some(last) = page.last() else { break };
        after = Some(last.cursor());
        paged.extend(page);
    }
    paged.reverse();
    assert_eq!(paged, log);
}

// The backtest.

#[sqlx::test]
async fn a_backtest_says_what_would_have_fired_as_the_rows_were_and_does_nothing(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    // In November, Bob owed from the 5th to the 9th, and again from the
    // 20th; he owes nothing now.
    sqlx::raw_sql(
        "INSERT INTO customers_history (id, district_id, name, created_at, tags, overdue_days, valid_from)
         SELECT id, district_id, name, created_at, tags, 0, '2026-10-01Z' FROM customers;
         INSERT INTO customers_history (id, district_id, name, created_at, tags, overdue_days, valid_from)
         SELECT id, district_id, name, created_at, tags, d, v FROM customers,
             (VALUES (1, timestamptz '2026-11-05 10:00Z'), (0, '2026-11-09 10:00Z'),
                     (3, '2026-11-20 10:00Z')) AS c (d, v)
         WHERE name = 'Bob';",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap().into();
    let test = shop.engine.backtest(rule.id, from, to).await.unwrap();
    assert_eq!(test.moments, 30);
    let at: Vec<DateTime<Utc>> = test.firings.iter().map(|f| f.at.into()).collect();
    assert_eq!(
        at,
        [
            Utc.with_ymd_and_hms(2026, 11, 6, 9, 0, 0).unwrap(),
            Utc.with_ymd_and_hms(2026, 11, 21, 9, 0, 0).unwrap(),
        ]
    );
    assert!(test.firings.iter().all(|f| f.key == [Value::Int(2)]));
    assert_eq!(test.firings[1].facts["overdue_days"], Value::Int(3));
    assert!(!test.asks_ai);

    let nothing: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM magic_automations.jobs) \
              + (SELECT count(*) FROM magic_automations.log) \
              + (SELECT count(*) FROM magic_automations.fired)",
    )
    .fetch_one(&shop.pool)
    .await
    .unwrap();
    assert_eq!(nothing, 0);
    assert!(shop.notices.titles().is_empty());

    let with_cooldown = shop
        .engine
        .edit(
            rule.id,
            overdue().guards(Guards::default().cooldown(Interval::days(30))),
            None,
        )
        .await
        .unwrap();
    let test = shop
        .engine
        .backtest(with_cooldown.id, from, to)
        .await
        .unwrap();
    assert_eq!((test.version, test.firings.len()), (2, 1));

    let paid = active(&shop, "Paid", paid()).await;
    let events = shop.engine.backtest(paid.id, from, to).await.unwrap();
    assert_eq!(events.moments, 30);
    // Bob owed nothing up to the 5th, and from the 9th to the 20th.
    assert_eq!(events.firings.len(), 15);

    // At every run, he fires each morning he owes, from the 6th to the 9th
    // and from the 21st; a cooldown of three days holds him between.
    let every_run = || {
        on(
            overdue(),
            Trigger::sweep_every_run("daily 09:00".parse().unwrap()),
        )
    };
    let daily = active(&shop, "Daily", every_run()).await;
    let test = shop.engine.backtest(daily.id, from, to).await.unwrap();
    let days = |test: &engine::Backtest| -> Vec<u32> {
        test.firings
            .iter()
            .map(|f| DateTime::<Utc>::from(f.at).day())
            .collect()
    };
    assert_eq!(
        days(&test),
        [6, 7, 8, 9, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30]
    );
    let cooled = active(
        &shop,
        "Cooled",
        every_run().guards(Guards::default().cooldown(Interval::days(3))),
    )
    .await;
    let test = shop.engine.backtest(cooled.id, from, to).await.unwrap();
    assert_eq!(days(&test), [6, 9, 21, 24, 27, 30]);

    for (from, to) in [
        (to, from),
        (from, shop.clock.now() + Duration::from_secs(1)),
    ] {
        assert!(matches!(
            shop.engine.backtest(rule.id, from, to).await,
            Err(Error::Period(_))
        ));
    }
}

/// Each owner's events, as an application that hosts many keeps them.
struct Ledger(BTreeMap<String, Vec<Event>>);

#[async_trait]
impl History for Ledger {
    fn table_at(&self, _: &Subject) -> Option<String> {
        None
    }

    async fn events(
        &self,
        owner: &str,
        _: &[String],
        _: SystemTime,
        _: SystemTime,
    ) -> Result<Vec<Event>, Failure> {
        Ok(self.0.get(owner).cloned().unwrap_or_default())
    }
}

/// A backtest is given its rule's owner's events and no other's: another
/// owner's activity is neither counted among its moments nor holds it to
/// the most it evaluates. Another owner's event the history gives all the
/// same is dropped.
#[sqlx::test]
async fn a_backtest_reads_only_its_owners_events(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let from: SystemTime = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to: SystemTime = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap().into();
    let paid_every = |hours: u64, owner: &str| -> Vec<Event> {
        let mut at = from;
        let mut events = Vec::new();
        while at + Duration::from_secs(hours * 60 * 60) < to {
            at += Duration::from_secs(hours * 60 * 60);
            events.push(
                Event::new(
                    owner,
                    format!("{owner}-{at:?}"),
                    "customer.paid.v1",
                    json!({"id": 2}),
                )
                .time(at),
            );
        }
        events
    };
    // acme: a payment a day, 29 in November, and one of globex's filed
    // among them; globex: one an hour, 719.
    let mut acme = paid_every(24, "acme");
    acme.push(paid_every(1, "globex").remove(0));
    let ledger = Ledger(BTreeMap::from([
        ("acme".to_owned(), acme),
        ("globex".to_owned(), paid_every(1, "globex")),
    ]));
    let clock = shop.clock.clone();
    let engine = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .clock(move || clock.now())
    .history(ledger)
    .most_moments(100)
    .build();
    let mut rules = BTreeMap::new();
    for owner in ["acme", "globex"] {
        let rule = engine.create(owner, "Paid", paid(), None).await.unwrap();
        engine.activate(rule.id, Existing::Include).await.unwrap();
        rules.insert(owner, rule.id);
    }

    let acme = engine.backtest(rules["acme"], from, to).await.unwrap();
    assert_eq!(acme.moments, 29, "acme's payments, and none of globex's");
    assert!(matches!(
        engine.backtest(rules["globex"], from, to).await,
        Err(Error::Period(_))
    ));
}

// A rule's own calculated facts.

/// Customers with two open orders or more placed in the last 30 days: a
/// calculated fact of the rule's own.
fn open_orders() -> Definition {
    let open = Aggregation::count("orders_by_customer")
        .filter("status == 'open'")
        .within(Window::Days(30))
        .by("placed_at");
    Definition::new("customers", Trigger::Manual)
        .fact(CalculatedFact::new("open_30d", open.into()))
        .condition("open_30d >= 2")
        .action(Action::notify(
            "sales",
            "{{name}} has {{open_30d}} open orders",
            "-",
        ))
}

#[sqlx::test]
async fn a_rules_own_calculated_fact_is_read_as_any_other_fact(pool: PgPool) {
    let shop = shop(pool).await;
    // Ann: two open in November, one paid. Bob: one open in October, out of
    // the window, and one at the end of November.
    sqlx::raw_sql(
        "INSERT INTO orders (id, customer_id, status, total, placed_at) VALUES
             (gen_random_uuid(), 1, 'open', 10, '2026-11-10 08:00Z'),
             (gen_random_uuid(), 1, 'open', 10, '2026-11-25 08:00Z'),
             (gen_random_uuid(), 1, 'paid', 10, '2026-11-26 08:00Z'),
             (gen_random_uuid(), 2, 'open', 10, '2026-10-01 08:00Z'),
             (gen_random_uuid(), 2, 'open', 10, '2026-11-28 08:00Z');
         INSERT INTO customers_history (id, district_id, name, created_at, tags, overdue_days, valid_from)
         SELECT id, district_id, name, created_at, tags, 0, '2026-10-01Z' FROM customers;",
    )
    .execute(&shop.pool)
    .await
    .unwrap();

    let rule = active(&shop, "Open orders", open_orders()).await;
    let keys = (1..=3).map(|id| vec![Value::Int(id)]).collect();
    let run = shop.engine.run(rule.id, keys, "r-1", None).await.unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (3, 1, RunOutcome::Completed));
    let read = log.iter().find_map(|e| match &e.entry {
        Entry::Evaluated {
            holds: true, facts, ..
        } => Some(facts.clone()),
        _ => None,
    });
    assert_eq!(read.unwrap()["open_30d"], json!(2));
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann has 2 open orders"]);

    // Swept every morning of November, Ann enters on the 25th; Bob never
    // has two in the window.
    let mut sweep = open_orders();
    sweep.trigger = Trigger::sweep("daily 09:00".parse().unwrap());
    let swept = shop.engine.edit(rule.id, sweep, None).await.unwrap();
    let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap().into();
    let test = shop.engine.backtest(swept.id, from, to).await.unwrap();
    let firings: Vec<(DateTime<Utc>, Vec<Value>)> = test
        .firings
        .iter()
        .map(|f| (f.at.into(), f.key.clone()))
        .collect();
    assert_eq!(
        firings,
        [(
            Utc.with_ymd_and_hms(2026, 11, 25, 9, 0, 0).unwrap(),
            vec![Value::Int(1)]
        )]
    );

    // The application's facts do not have it, and a fact that does not
    // check is refused where it is.
    assert!(shop
        .engine
        .facts()
        .defined("customers", "open_30d")
        .is_none());
    let mut wrong = open_orders();
    wrong.facts[0] = CalculatedFact::new(
        "open_30d",
        Aggregation::sum("orders_by_customer", "status").into(),
    );
    match shop.engine.edit(rule.id, wrong, None).await {
        Err(Error::Invalid(invalid)) => {
            assert_eq!(invalid.part(), "facts[0].formula.aggregate.field")
        }
        other => panic!("{other:?}"),
    }
}

/// What a customer spent in the last 7 days, as an owner shares it.
fn spent_7d() -> SharedFact {
    let week = Aggregation::sum("orders_by_customer", "total")
        .within(Window::Days(7))
        .by("placed_at");
    SharedFact::new("customers", "spent_7d", week.into())
}

/// Ann's orders: one of 10 two days ago and one of 5 three weeks ago.
async fn anns_orders(shop: &Shop) {
    sqlx::raw_sql(
        "INSERT INTO orders (id, customer_id, status, total, placed_at) VALUES
             (gen_random_uuid(), 1, 'paid', 10, '2026-11-30 08:00Z'),
             (gen_random_uuid(), 1, 'paid', 5, '2026-11-10 08:00Z');",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
}

/// The facts read when a rule ran for Ann, and whether it fired.
async fn ran_for_ann(
    shop: &Shop,
    rule: engine::RuleId,
    request: &str,
) -> (bool, serde_json::Value) {
    let run = shop
        .engine
        .run(rule, vec![vec![Value::Int(1)]], request, None)
        .await
        .unwrap();
    let log = shop.engine.log(run).await.unwrap();
    let read = log
        .iter()
        .find_map(|e| match &e.entry {
            Entry::Evaluated { facts, .. } => Some(facts.clone()),
            _ => None,
        })
        .expect("Ann evaluated");
    let fact = read
        .iter()
        .find(|(k, _)| k.ends_with("_7d"))
        .map(|(_, v)| v.clone())
        .unwrap_or(json!(null));
    (fired(&log) == 1, fact)
}

/// Renames `owner`'s shared fact `from` to `to` where the shop keeps them
/// and in its rules, in one transaction, by Ann.
async fn rename_shared(shop: &Shop, from: &str, to: &str) -> Vec<engine::RuleId> {
    let before = shop.shared.of("acme");
    let mut tx = shop.pool.begin().await.unwrap();
    let renamed = shop
        .engine
        .rename_shared_in(&mut tx, "acme", &before, from, to, Some("ann"))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let after = before
        .into_iter()
        .map(|mut f| {
            if f.name == from {
                f.name = to.to_owned();
            }
            f
        })
        .collect();
    shop.shared.keep("acme", after);
    renamed
}

#[sqlx::test]
async fn a_shared_fact_renamed_changes_nothing_that_runs_of_the_rules_that_name_it(pool: PgPool) {
    let shop = shop(pool).await;
    anns_orders(&shop).await;
    shop.shared.keep("acme", vec![spent_7d()]);
    let definition = Definition::new("customers", Trigger::Manual)
        .condition("spent_7d > 5.0")
        .action(Action::FollowUp {
            after: Interval::days(3),
            recheck: Some("spent_7d >= 10.0".into()),
            then: vec![notify("{{name}} still spent {{spent_7d}}")],
        })
        .action(Action::Approval {
            audience: "managers".into(),
            title: "Thank {{name}} for {{spent_7d | money}}?".into(),
            message: "-".into(),
            expires: Interval::days(7),
            then: vec![notify("{{name}} thanked for {{spent_7d}}")],
        });
    let rule = active(&shop, "Thanks", definition).await;
    let (fired, read) = ran_for_ann(&shop, rule.id, "before").await;
    assert!(fired);
    assert_eq!(read, json!(10.0));
    shop.work().await;
    assert_eq!(
        kinds(&shop, rule.id, JobState::Pending).await,
        ["follow_up"]
    );
    assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await, ["approval"]);
    let approval = approvals_of(&shop)["Thank Ann for 10.00?"];

    assert_eq!(
        rename_shared(&shop, "spent_7d", "spent_week").await,
        [rule.id]
    );

    // The same version, its jobs waiting as they were, nothing cancelled.
    let now = shop.engine.rule(rule.id).await.unwrap();
    assert_eq!(now.version, 1);
    assert_eq!(
        now.definition.condition.as_deref(),
        Some("spent_week > 5.0")
    );
    assert_eq!(
        kinds(&shop, rule.id, JobState::Pending).await,
        ["follow_up"]
    );
    assert_eq!(kinds(&shop, rule.id, JobState::Waiting).await, ["approval"]);
    assert!(cancellations(&shop, rule.id).await.is_empty());
    let versions = shop.engine.versions(rule.id).await.unwrap();
    assert_eq!(versions.len(), 1);
    let renamed = &versions[0].renamed;
    assert_eq!(renamed.len(), 1);
    assert_eq!(
        (
            renamed[0].subject.as_str(),
            renamed[0].from.as_str(),
            renamed[0].to.as_str(),
            renamed[0].by.as_deref(),
            renamed[0].at
        ),
        (
            "customers",
            "spent_7d",
            "spent_week",
            Some("ann"),
            SystemTime::from(noon())
        )
    );
    let follow_up = shop
        .engine
        .jobs(rule.id, Some(JobState::Pending), 10)
        .await
        .unwrap()
        .remove(0);
    let Action::FollowUp { recheck, then, .. } = &follow_up.action else {
        panic!("{follow_up:?}")
    };
    assert_eq!(recheck.as_deref(), Some("spent_week >= 10.0"));
    assert_eq!(then[0], notify("{{name}} still spent {{spent_week}}"));

    // It evaluates as it did, under the new name.
    let (fired, read) = ran_for_ann(&shop, rule.id, "after").await;
    assert!(fired);
    let evaluated = shop
        .engine
        .rule_log(rule.id, None, 100)
        .await
        .unwrap()
        .into_iter()
        .find_map(|e| match e.entry {
            Entry::Evaluated { facts, .. } => Some(facts),
            _ => None,
        })
        .unwrap();
    assert_eq!(evaluated.get("spent_week"), Some(&json!(10.0)));
    assert_eq!(read, json!(null), "no fact is named spent_7d now");

    // What the approval approves, filled as it was asked, and the
    // follow-up, rechecked under the new name.
    shop.engine.approve(approval, "carol").await.unwrap();
    shop.clock.advance(Duration::from_secs(3 * 24 * 60 * 60));
    shop.work().await;
    let titles = shop.notices.titles();
    assert!(
        titles.contains(&"Ann thanked for 10.0".to_owned()),
        "{titles:?}"
    );
    assert!(
        titles.contains(&"Ann still spent 10.0".to_owned()),
        "{titles:?}"
    );
    assert!(shop
        .engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap()
        .is_empty());
}

/// A run that read a rule before a shared fact it names was renamed fires
/// nothing more, as one that read a version since replaced.
#[sqlx::test]
async fn a_run_under_way_as_a_shared_fact_is_renamed_fires_nothing_more(pool: PgPool) {
    let shop = shop(pool).await;
    anns_orders(&shop).await;
    shop.shared.keep("acme", vec![spent_7d()]);
    let definition = Definition::new("customers", Trigger::Manual)
        .condition("spent_7d > 5.0")
        .ask(AiCondition::new("Thank {{name}}?", ["name"], 0.5))
        .action(notify("{{name}} spent {{spent_7d}}"));
    let rule = active(&shop, "Thanks", definition).await;
    // As the AI is asked, a shared fact it names is renamed in it.
    *shop.oracle.meanwhile.lock().unwrap() = Some((
        shop.pool.clone(),
        format!(
            "UPDATE magic_automations.rules SET renames = renames + 1 WHERE id = {}",
            rule.id
        ),
    ));
    let run = shop
        .engine
        .run(rule.id, vec![vec![Value::Int(1)]], "r", None)
        .await
        .unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (1, 0, RunOutcome::Superseded));
    *shop.oracle.meanwhile.lock().unwrap() = None;
    let run = shop
        .engine
        .run(rule.id, vec![vec![Value::Int(1)]], "again", None)
        .await
        .unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()),
        (1, 1, RunOutcome::Completed)
    );
}

/// A run that fires while a rename of a shared fact its rule names is
/// open waits for it, and once it commits fires nothing of what it read.
#[sqlx::test]
async fn a_run_that_fires_as_a_rename_commits_fires_nothing(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    anns_orders(&shop).await;
    shop.shared.keep("acme", vec![spent_7d()]);
    let definition = Definition::new("customers", Trigger::Manual)
        .condition("spent_7d > 5.0")
        .action(notify("{{name}} spent {{spent_7d}}"));
    let rule = active(&shop, "Thanks", definition).await;
    let mut renaming = pool.begin().await.unwrap();
    let renamed = shop
        .engine
        .rename_shared_in(
            &mut renaming,
            "acme",
            &[spent_7d()],
            "spent_7d",
            "spent_week",
            None,
        )
        .await
        .unwrap();
    assert_eq!(renamed, [rule.id]);
    let engine = shop.engine.clone();
    let running = tokio::spawn(async move {
        engine
            .run(rule.id, vec![vec![Value::Int(1)]], "r", None)
            .await
            .unwrap()
    });
    waiting(&pool).await;
    assert!(!running.is_finished(), "the firing waits for the rename");
    renaming.commit().await.unwrap();
    let run = running.await.unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (1, 0, RunOutcome::Superseded));
    assert!(shop.notices.titles().is_empty());
}

#[sqlx::test]
async fn a_shared_fact_is_read_as_its_owner_shares_it_at_each_run(pool: PgPool) {
    let shop = shop(pool).await;
    anns_orders(&shop).await;
    let rule = Definition::new("orders", Trigger::Manual)
        .condition("customer.spent_7d > 5.0")
        .action(Action::notify(
            "sales",
            "{{customer.name}} spent {{customer.spent_7d}}",
            "-",
        ));
    let on_customers = Definition::new("customers", Trigger::Manual)
        .condition("spent_7d > 5.0")
        .action(notify("{{name}} spent {{spent_7d}}"));

    // Not shared yet, it is no fact.
    match shop
        .engine
        .create("acme", "Big week", on_customers.clone(), None)
        .await
    {
        Err(Error::Invalid(invalid)) => assert_eq!(invalid.part(), "condition"),
        other => panic!("{other:?}"),
    }
    // Made from inside the rule and stored by the application, then the
    // rule saved.
    let saving = Saving::new(on_customers.clone()).create(spent_7d());
    let after = shop.engine.check_saving(&saving, &[], &[], None).unwrap();
    shop.shared.keep("acme", after);
    let big = active(&shop, "Big week", on_customers.clone()).await;
    assert!(shop
        .engine
        .check_saving(
            &Saving::new(rule.clone()),
            &shop.shared.of("acme"),
            &[],
            None
        )
        .is_ok());
    assert_eq!(
        on_customers.shared_uses(&shop.engine.facts(), &shop.shared.of("acme")),
        ["spent_7d"]
    );
    assert_eq!(ran_for_ann(&shop, big.id, "r-1").await, (true, json!(10.0)));
    // A change to the shared fact is checked against each other rule that
    // names it: a text no number compares with.
    let mut text = spent_7d();
    text.formula = Aggregation::last("orders_by_customer", "status")
        .by("placed_at")
        .into();
    let refused = shop
        .engine
        .check_with(&rule, &[text], &[], None)
        .unwrap_err();
    assert_eq!(refused.part(), "condition");
    assert!(shop
        .engine
        .check_with(&rule, &shop.shared.of("acme"), &[], Some(&rule))
        .is_ok());
    // Another owner shares nothing of that name.
    match shop
        .engine
        .create("other", "Big week", on_customers.clone(), None)
        .await
    {
        Err(Error::Invalid(invalid)) => assert_eq!(invalid.part(), "condition"),
        other => panic!("{other:?}"),
    }

    // Changed, it changes every rule that names it from its next run: a
    // month, Ann's 15.
    let mut month = spent_7d();
    month.formula = Aggregation::sum("orders_by_customer", "total")
        .within(Window::Days(30))
        .by("placed_at")
        .into();
    let after = shop
        .engine
        .check_saving(
            &Saving::new(on_customers.clone()).update(month),
            &shop.shared.of("acme"),
            &[],
            Some(&on_customers),
        )
        .unwrap();
    shop.shared.keep("acme", after);
    assert_eq!(ran_for_ann(&shop, big.id, "r-2").await, (true, json!(15.0)));
    assert_eq!(shop.engine.rule(big.id).await.unwrap().version, 1);

    // Renamed, the application rewrites each rule that names it.
    let shared = shop.shared.of("acme");
    let renamed =
        big.definition
            .rename_shared(&shop.engine.facts(), &shared, "spent_7d", "spent_month");
    assert_eq!(renamed.condition.as_deref(), Some("spent_month > 5.0"));
    let mut fact = shared[0].clone();
    fact.name = "spent_month".into();
    shop.engine.check_shared(&fact, &[], &[]).unwrap();
    shop.shared.keep("acme", vec![fact]);
    // Until it is, the rule names what is not there, and its run says so.
    let run = shop
        .engine
        .run(big.id, vec![vec![Value::Int(1)]], "r-3", None)
        .await
        .unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert!(matches!(outcome(&log).2, RunOutcome::Failed { .. }));
    shop.engine.edit(big.id, renamed, None).await.unwrap();
    let (fires, _) = ran_for_ann(&shop, big.id, "r-4").await;
    assert!(fires);
}

#[sqlx::test]
async fn a_rules_own_fact_takes_the_place_of_a_shared_fact_of_its_name(pool: PgPool) {
    let shop = shop(pool).await;
    anns_orders(&shop).await;
    // The rule's own: how many orders in 7 days. Ann has 1.
    let count = Aggregation::count("orders_by_customer")
        .within(Window::Days(7))
        .by("placed_at");
    let own = Definition::new("customers", Trigger::Manual)
        .fact(CalculatedFact::new("spent_7d", count.into()))
        .condition("spent_7d == 1")
        .action(notify("{{name}}"));
    let rule = active(&shop, "One order", own.clone()).await;
    // Shared later, under the same name: what another rule's own fact is
    // called does not hold a shared fact back.
    let after = shop
        .engine
        .check_saving(&Saving::new(on_spent()).create(spent_7d()), &[], &[], None)
        .unwrap();
    shop.shared.keep("acme", after);
    assert_eq!(ran_for_ann(&shop, rule.id, "r-1").await, (true, json!(1)));
    assert!(own
        .shared_uses(&shop.engine.facts(), &shop.shared.of("acme"))
        .is_empty());
    // Edited, it keeps it, as its version had it before the shared one came.
    shop.engine.edit(rule.id, own.clone(), None).await.unwrap();
    // A new rule may not name a fact of its own as a shared one is named.
    match shop.engine.create("acme", "Another", own, None).await {
        Err(Error::Invalid(invalid)) => assert_eq!(invalid.part(), "facts[0].name"),
        other => panic!("{other:?}"),
    }
}

/// The owners' shared facts kept in the application's own table.
struct Kept;

#[async_trait]
impl SharedFacts for Kept {
    async fn shared(
        &self,
        conn: &mut PgConnection,
        owner: &str,
    ) -> Result<Vec<SharedFact>, Failure> {
        let rows: Vec<(
            String,
            String,
            sqlx::types::Json<magic_automations::Formula>,
        )> = sqlx::query_as("SELECT subject, name, formula FROM shared_facts WHERE owner = $1")
            .bind(owner)
            .fetch_all(conn)
            .await
            .map_err(|e| Failure::transient(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(subject, name, formula)| SharedFact::new(subject, name, formula.0))
            .collect())
    }
}

async fn keep(conn: &mut PgConnection, owner: &str, fact: &SharedFact) {
    sqlx::query(
        "INSERT INTO shared_facts (owner, subject, name, formula) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (owner, name) DO UPDATE SET formula = EXCLUDED.formula",
    )
    .bind(owner)
    .bind(&fact.subject)
    .bind(&fact.name)
    .bind(sqlx::types::Json(&fact.formula))
    .execute(conn)
    .await
    .unwrap();
}

#[sqlx::test]
async fn a_rule_and_the_shared_facts_it_makes_are_saved_together_or_not_at_all(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    anns_orders(&shop).await;
    sqlx::raw_sql(
        "CREATE TABLE shared_facts (owner text, name text, subject text NOT NULL, \
         formula jsonb NOT NULL, PRIMARY KEY (owner, name))",
    )
    .execute(&pool)
    .await
    .unwrap();
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    let clock = shop.clock.clone();
    // Ann's orders are read at the shop's noon, whatever the day the test runs.
    let engine = Engine::builder(pool.clone(), facts)
        .shared_facts(Kept)
        .notifier(shop.notices.clone())
        .clock(move || clock.now())
        .build();
    let stored = |owner: &'static str| {
        let pool = pool.clone();
        async move {
            Kept.shared(&mut pool.acquire().await.unwrap(), owner)
                .await
                .unwrap()
        }
    };
    let rule = Definition::new("customers", Trigger::Manual)
        .condition("spent_7d > 5.0")
        .action(notify("{{name}}"));
    let save = |name: &'static str| {
        let (engine, pool, rule) = (engine.clone(), pool.clone(), rule.clone());
        async move {
            let saving = Saving::new(rule).create(spent_7d());
            let after = engine.check_saving(&saving, &[], &[], None)?;
            let mut tx = pool.begin().await?;
            for fact in &saving.create {
                keep(&mut tx, "acme", fact).await;
            }
            let id = engine
                .create_in(&mut tx, "acme", name, saving.definition, &after, None)
                .await?;
            tx.commit().await?;
            Ok::<_, Error>(id)
        }
    };
    let taken = engine.create("acme", "Taken", on_spent(), None).await;
    assert!(matches!(taken, Err(Error::Invalid(_))), "not shared yet");
    engine
        .create(
            "acme",
            "Taken",
            Definition::new("customers", Trigger::Manual).action(notify("x")),
            None,
        )
        .await
        .unwrap();
    // Refused for its name: the shared fact it made is not stored either.
    assert!(matches!(save("Taken").await, Err(Error::NameTaken { .. })));
    assert!(stored("acme").await.is_empty());
    let id = save("Big week").await.unwrap();
    assert_eq!(stored("acme").await, [spent_7d()]);
    engine.activate(id, Existing::Include).await.unwrap();

    // Renamed: the shared fact and every rule that names it, in one go.
    let other = engine
        .create("acme", "Also", on_spent(), None)
        .await
        .unwrap();
    let shared = stored("acme").await;
    let rename = |to: &'static str| {
        let (engine, pool) = (engine.clone(), pool.clone());
        async move {
            let mut tx = pool.begin().await.unwrap();
            engine.lock_owner(&mut tx, "acme").await?;
            let shared = Kept.shared(&mut tx, "acme").await.unwrap();
            sqlx::query(
                "UPDATE shared_facts SET name = $1 WHERE owner = 'acme' AND name = 'spent_7d'",
            )
            .bind(to)
            .execute(&mut *tx)
            .await
            .unwrap();
            let renamed = engine
                .rename_shared_in(&mut tx, "acme", &shared, "spent_7d", to, None)
                .await?;
            tx.commit().await.unwrap();
            Ok::<_, Error>(renamed)
        }
    };
    // Not to a name a fact of a rule that names it has: that rule would read
    // its own fact where it read the shared one.
    let week = Aggregation::count("orders_by_customer")
        .within(Window::Days(7))
        .by("placed_at");
    let own = Definition::new("customers", Trigger::Manual)
        .fact(CalculatedFact::new("orders_week", week.into()))
        .condition("spent_7d > 5.0 && orders_week > 0")
        .action(notify("{{name}}"));
    let blocking = engine.create("acme", "Own", own, None).await.unwrap();
    match rename("orders_week").await {
        Err(Error::Renaming { rule, invalid }) => {
            assert_eq!((rule, invalid.part()), (blocking.id, "facts[0].name"))
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(stored("acme").await, [spent_7d()]);
    // Nor to a name that is no name.
    assert!(matches!(rename("spent week").await, Err(Error::Invalid(i)) if i.part() == "name"));
    // A rule that no longer checks, for another reason, keeps it from being
    // renamed, and says so.
    sqlx::raw_sql(
        "ALTER TABLE customers ADD COLUMN nickname text; \
         GRANT SELECT ON customers TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let reread = || async { Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()) };
    engine.set_facts(reread().await);
    let mut nicknamed = on_spent();
    nicknamed.condition = Some("spent_7d > 0.0 && nickname != null".into());
    let broken = engine
        .create("acme", "Nicknamed", nicknamed, None)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE customers DROP COLUMN nickname")
        .execute(&pool)
        .await
        .unwrap();
    engine.set_facts(reread().await);
    match rename("spent_week").await {
        Err(Error::Renaming { rule, invalid }) => {
            assert_eq!((rule, invalid.part()), (broken.id, "condition"))
        }
        other => panic!("{other:?}"),
    }
    let mut fixed = on_spent();
    fixed.condition = Some("spent_7d > 0.0".into());
    engine.edit(broken.id, fixed, None).await.unwrap();
    // A rule edited while the rename waits for it is renamed as it is then.
    let mut edited = on_spent();
    edited.condition = Some("spent_7d > 1.0".into());
    let mut editing = pool.begin().await.unwrap();
    engine
        .edit_in(&mut editing, other.id, edited, &shared, None)
        .await
        .unwrap();
    let renaming = tokio::spawn(rename("spent_week"));
    waiting(&pool).await;
    assert!(!renaming.is_finished(), "the rename waits for the edit");
    editing.commit().await.unwrap();
    let renamed = renaming.await.unwrap().unwrap();
    assert_eq!(renamed, [id, other.id, blocking.id, broken.id]);
    assert_eq!(
        engine
            .rule(other.id)
            .await
            .unwrap()
            .definition
            .condition
            .as_deref(),
        Some("spent_week > 1.0")
    );
    let first = engine.rule(id).await.unwrap();
    assert_eq!(
        first.definition.condition.as_deref(),
        Some("spent_week > 5.0")
    );
    assert_eq!(first.version, 1);
    assert_eq!(engine.rule(other.id).await.unwrap().version, 2);
    // To the name it has, it renames nothing.
    let shared = stored("acme").await;
    let mut tx = pool.begin().await.unwrap();
    let same = engine
        .rename_shared_in(&mut tx, "acme", &shared, "spent_week", "spent_week", None)
        .await
        .unwrap();
    assert!(same.is_empty());
    tx.commit().await.unwrap();
    assert_eq!(engine.versions(id).await.unwrap()[0].renamed.len(), 1);

    // A save that comes while a rename is under way reads the shared facts
    // once the rename is done: an editor still naming the old name is
    // refused, not saved over the rename.
    let mut renaming = pool.begin().await.unwrap();
    engine.lock_owner(&mut renaming, "acme").await.unwrap();
    sqlx::query("UPDATE shared_facts SET name = 'spent_month' WHERE owner = 'acme'")
        .execute(&mut *renaming)
        .await
        .unwrap();
    engine
        .rename_shared_in(
            &mut renaming,
            "acme",
            &shared,
            "spent_week",
            "spent_month",
            None,
        )
        .await
        .unwrap();
    let previous = engine.rule(id).await.unwrap().definition;
    let saving = {
        let (engine, pool) = (engine.clone(), pool.clone());
        let mut stale = previous.clone();
        stale.condition = Some("spent_week > 2.0".into());
        tokio::spawn(async move {
            let mut tx = pool.begin().await?;
            engine.lock_owner(&mut tx, "acme").await?;
            let stored = Kept.shared(&mut tx, "acme").await.unwrap();
            let after =
                engine.check_saving(&Saving::new(stale.clone()), &stored, &[], Some(&previous))?;
            engine.edit_in(&mut tx, id, stale, &after, None).await?;
            tx.commit().await?;
            Ok::<_, Error>(())
        })
    };
    waiting(&pool).await;
    renaming.commit().await.unwrap();
    match saving.await.unwrap() {
        Err(Error::Invalid(invalid)) => assert_eq!(invalid.part(), "definition.condition"),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        engine
            .rule(id)
            .await
            .unwrap()
            .definition
            .condition
            .as_deref(),
        Some("spent_month > 5.0")
    );
    // The shared facts are read through the save's own connection: one is
    // enough.
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(pool.connect_options().as_ref().clone())
        .await
        .unwrap();
    let lone = Engine::builder(one, engine.facts().as_ref().clone())
        .shared_facts(Kept)
        .build();
    let mut month = on_spent();
    month.condition = Some("spent_month > 0.0".into());
    lone.create("acme", "Alone", month, None).await.unwrap();
    let run = engine
        .run(id, vec![vec![Value::Int(1)]], "r-1", None)
        .await
        .unwrap();
    assert_eq!(outcome(&engine.log(run).await.unwrap()).1, 1);
}

/// Until another transaction of the database waits for a lock.
async fn waiting(pool: &PgPool) {
    loop {
        let waits: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
             WHERE datname = current_database() AND wait_event_type = 'Lock')",
        )
        .fetch_one(pool)
        .await
        .unwrap();
        if waits {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn on_spent() -> Definition {
    Definition::new("customers", Trigger::Manual)
        .condition("spent_7d > 0.0")
        .action(notify("{{name}}"))
}

// The schema.

#[sqlx::test(migrations = false)]
async fn the_schema_installs_once_and_refuses_another(pool: PgPool) {
    engine::install(&pool).await.unwrap();
    engine::install(&pool).await.unwrap();
    let version: i32 = sqlx::query_scalar("SELECT version FROM magic_automations.version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(version, engine::SCHEMA_VERSION);
    sqlx::query("UPDATE magic_automations.version SET version = version + 1")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        matches!(engine::install(&pool).await, Err(Error::Schema(why)) if why.contains("later build"))
    );
}

#[sqlx::test(migrations = false)]
async fn a_schema_of_that_name_that_is_not_the_engines_is_refused(pool: PgPool) {
    sqlx::raw_sql("CREATE SCHEMA magic_automations; CREATE TABLE magic_automations.mine (id int)")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        matches!(engine::install(&pool).await, Err(Error::Schema(why)) if why.contains("not this crate's"))
    );
}

/// What `install` makes is what each step makes, run by a host's
/// migrations; and an engine refuses a database without it.
#[sqlx::test(migrations = false)]
async fn a_host_runs_each_step_in_a_migration_of_its_own(pool: PgPool) {
    role(&pool, ROLE, "").await;
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    let engine = Engine::builder(pool.clone(), facts).build();
    assert!(
        matches!(engine.start().await, Err(Error::Schema(why)) if why.contains("not installed"))
    );
    let mut tx = pool.begin().await.unwrap();
    for step in 1..=engine::SCHEMA_VERSION {
        sqlx::raw_sql(&engine::migration(step).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    engine.start().await.unwrap().stop().await;
}

/// A database of an earlier version is brought to this one by the steps
/// it lacks, its rules kept: live, and of one name among the live ones.
#[sqlx::test(migrations = false)]
async fn a_database_of_version_1_is_upgraded_with_its_rules(pool: PgPool) {
    sqlx::raw_sql(&engine::migration(1).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO magic_automations.rules (owner, name, version, active, created_at) \
         VALUES ('acme', 'Overdue', 1, true, now()); \
         INSERT INTO magic_automations.versions (rule_id, version, definition, trigger, created_at) \
         VALUES (1, 1, '{}', 'manual', now())",
    )
    .execute(&pool)
    .await
    .unwrap();
    engine::install(&pool).await.unwrap();
    let (version, archived, renamed): (i32, Option<DateTime<Utc>>, serde_json::Value) =
        sqlx::query_as(
            "SELECT (SELECT version FROM magic_automations.version), \
                    (SELECT archived_at FROM magic_automations.rules), \
                    (SELECT renamed FROM magic_automations.versions)",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        (version, archived, renamed),
        (engine::SCHEMA_VERSION, None, json!([]))
    );
    let again = "INSERT INTO magic_automations.rules (owner, name, version, created_at) \
                 VALUES ('acme', 'Overdue', 1, now())";
    assert!(sqlx::raw_sql(again).execute(&pool).await.is_err());
    sqlx::raw_sql(
        "UPDATE magic_automations.rules SET active = false, archived_at = now(), \
             archived_by = 'ann'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(again).execute(&pool).await.unwrap();
    // Archived, a rule is inactive.
    assert!(sqlx::raw_sql(
        "UPDATE magic_automations.rules SET active = true WHERE archived_at IS NOT NULL"
    )
    .execute(&pool)
    .await
    .is_err());
}

/// A database of version 5 lists, among the runs that could not read a
/// row, those its log already says so of — finished or not, at their first
/// row not read — and no other. Its rows are of a time to come: TimescaleDB
/// compresses those a week old by itself, and that and the steps' indexes
/// deadlock.
#[sqlx::test(migrations = false)]
async fn a_database_of_version_5_finds_its_unread_runs_in_its_log(pool: PgPool) {
    let mut tx = pool.begin().await.unwrap();
    for step in 1..=5 {
        sqlx::raw_sql(&engine::migration(step).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    sqlx::raw_sql(
        r#"INSERT INTO magic_automations.rules (owner, name, version, active, created_at)
           VALUES ('acme', 'Paid', 2, true, now());
           INSERT INTO magic_automations.log (at, run, rule_id, version, subject, entry) VALUES
               ('2126-12-01Z', 7, 1, 2, '98', '{"kind": "not_readable"}'),
               ('2126-12-01T01:00Z', 7, 1, 2, '99', '{"kind": "not_readable"}'),
               ('2126-12-01T02:00Z', 7, 1, 2, NULL,
                '{"kind": "finished", "evaluated": 0, "not_readable": 2, "fired": 0, "outcome": {"kind": "completed"}}'),
               ('2126-12-04Z', 10, 1, 2, '97', '{"kind": "not_readable"}'),
               ('2126-12-02Z', 8, 1, 2, NULL,
                '{"kind": "finished", "evaluated": 1, "fired": 0, "outcome": {"kind": "completed"}}'),
               ('2126-12-03Z', 9, 1, 2, NULL,
                '{"kind": "finished", "evaluated": 1, "not_readable": 0, "fired": 1, "outcome": {"kind": "completed"}}')"#,
    )
    .execute(&pool)
    .await
    .unwrap();
    engine::install(&pool).await.unwrap();
    let unread: Vec<(i64, i32, i64, DateTime<Utc>)> = sqlx::query_as(
        "SELECT rule_id, version, run, at FROM magic_automations.listed ORDER BY run",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        unread,
        [
            (1, 2, 7, Utc.with_ymd_and_hms(2126, 12, 1, 0, 0, 0).unwrap()),
            (
                1,
                2,
                10,
                Utc.with_ymd_and_hms(2126, 12, 4, 0, 0, 0).unwrap()
            ),
        ]
    );
}

/// Without TimescaleDB the log is a plain table; the idempotency keys are a
/// plain table with a unique key, whatever the database.
#[sqlx::test(migrations = false)]
async fn the_log_is_a_plain_table_without_timescaledb(pool: PgPool) {
    // A server's template may hold it.
    sqlx::raw_sql("DROP EXTENSION IF EXISTS timescaledb")
        .execute(&pool)
        .await
        .unwrap();
    engine::install(&pool).await.unwrap();
    let unique: Vec<String> = sqlx::query_scalar(
        "SELECT pg_get_indexdef(indexrelid) FROM pg_index \
         WHERE indrelid = 'magic_automations.fired'::regclass AND indisunique",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        unique[0].ends_with("(rule_id, version, subject, window_key)"),
        "{unique:?}"
    );
    let plain: bool = sqlx::query_scalar(
        "SELECT relkind = 'r' FROM pg_class WHERE oid = 'magic_automations.log'::regclass",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(plain);
}

/// With TimescaleDB installed, the log is a hypertable kept 12 months and
/// compressed. `MAGIC_AUTOMATIONS_TIMESCALEDB=1` requires the server to have
/// it; without, a server that lacks it passes.
#[sqlx::test(migrations = false)]
async fn the_log_is_a_hypertable_where_timescaledb_is(pool: PgPool) {
    // TimescaleDB is created as the first command of its session.
    let mut fresh = pool.acquire().await.unwrap();
    let mut other = PgConnection::connect_with(&pool.connect_options())
        .await
        .unwrap();
    let available: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_available_extensions WHERE name = 'timescaledb')",
    )
    .fetch_one(&mut other)
    .await
    .unwrap();
    let required = std::env::var("MAGIC_AUTOMATIONS_TIMESCALEDB").is_ok_and(|v| v == "1");
    assert!(
        available || !required,
        "TimescaleDB is required, and not installed"
    );
    if !available {
        return;
    }
    sqlx::raw_sql("CREATE EXTENSION IF NOT EXISTS timescaledb")
        .execute(&mut *fresh)
        .await
        .unwrap();
    drop(fresh);
    engine::install(&pool).await.unwrap();
    let hypertable: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM timescaledb_information.hypertables \
         WHERE hypertable_schema = 'magic_automations' AND hypertable_name = 'log')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(hypertable);
    let jobs: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT proc_name::text, config FROM timescaledb_information.jobs \
         WHERE hypertable_schema = 'magic_automations' AND hypertable_name = 'log' ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let names: Vec<&str> = jobs.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        ["policy_compression", "policy_retention"],
        "{jobs:?}"
    );
    assert_eq!(jobs[1].1["drop_after"], "1 year");
}

// Round-trips the review asked for.

/// Two sweeps of one rule at once — two processes, a slow AI — decide each
/// row under the rule's lock: a row that entered fires in one of them.
#[sqlx::test]
async fn two_sweeps_at_once_fire_an_entry_once(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    shop.owes("Ann", 1).await;
    *shop.oracle.delay.lock().unwrap() = Duration::from_millis(300);
    let later = Clock(Arc::new(Mutex::new(
        shop.clock.now() + Duration::from_secs(15 * 60),
    )));
    let other = shop.another(pool, later).await;
    let (a, b) = tokio::join!(shop.engine.sweep(rule.id), other.sweep(rule.id));
    let mut fired = 0;
    let mut refused = 0;
    for swept in [a, b] {
        match swept {
            Ok(run) => fired += outcome(&shop.engine.log(run).await.unwrap()).1,
            Err(Error::Sweeping(_)) => refused += 1,
            Err(e) => panic!("{e}"),
        }
    }
    // Overlapping, one is refused; one after the other, the second finds
    // Ann in the state. Either way her entry fires once.
    assert_eq!(fired, 1);
    assert!(refused <= 1);
    // Whichever fired, its job is due by the later clock.
    shop.clock.advance(Duration::from_secs(15 * 60));
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Ann is overdue"]);
}

/// A row the most per hour holds back enters again at the next sweep, as
/// one past the most per run does; one the cooldown holds back waits until
/// it enters again.
#[sqlx::test]
async fn a_row_past_the_most_per_hour_fires_at_the_next_sweep(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().guards(Guards::default().max_per_hour(1)),
    )
    .await;
    shop.owes("Ann", 1).await;
    shop.owes("Bob", 1).await;
    let first = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(first).await.unwrap()).1, 1);
    shop.clock.advance(Duration::from_secs(60 * 60));
    let second = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(second).await.unwrap()),
        (1, 1, RunOutcome::Completed)
    );
    shop.work().await;
    assert_eq!(shop.notices.sorted(), ["Ann is overdue", "Bob is overdue"]);
}

/// What the AI answered of a row in a window stands: an event handed again
/// asks it no more, and a later yes does not fire what a no did not.
#[sqlx::test]
async fn the_ai_is_asked_once_of_a_row_in_a_window(pool: PgPool) {
    let shop = shop(pool).await;
    active(
        &shop,
        "Paid",
        paid().ask(AiCondition::new("Is {{name}} happy?", ["name"], 0.5)),
    )
    .await;
    shop.oracle
        .answers(Ok(Decision::new(false, 0.9, Cost::new(10, 1, 0.01))));
    let event = Event::new("acme", "a", "customer.paid.v1", json!({"id": 1}));
    shop.engine.handle(&event).await.unwrap();
    shop.oracle
        .answers(Ok(Decision::new(true, 0.9, Cost::new(10, 1, 0.01))));
    let again = shop.engine.handle(&event).await.unwrap()[0];
    assert_eq!(shop.oracle.asked(), 1);
    let log = shop.engine.log(again).await.unwrap();
    assert!(log
        .iter()
        .any(|e| e.entry == Entry::AskedBefore { holds: false }));
    assert_eq!(outcome(&log).1, 0);

    // A row that fired in its window is not asked of again.
    let other = Event::new("acme", "b", "customer.paid.v1", json!({"id": 2}));
    shop.engine.handle(&other).await.unwrap();
    shop.engine.handle(&other).await.unwrap();
    assert_eq!(shop.oracle.asked(), 2);

    // Pruned — two decisions and a firing; its notice has not run — a
    // decision is forgotten.
    shop.clock.advance(Duration::from_secs(60));
    assert_eq!(shop.engine.prune(shop.clock.now()).await.unwrap(), 3);
    shop.engine.handle(&event).await.unwrap();
    assert_eq!(shop.oracle.asked(), 3);
}

/// A run that is deciding when its rule is deactivated, or edited, fires
/// no more.
#[sqlx::test]
async fn a_run_stops_firing_once_its_rule_is_deactivated(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    for name in ["Ann", "Bob"] {
        shop.owes(name, 1).await;
    }
    *shop.oracle.meanwhile.lock().unwrap() = Some((
        pool,
        "UPDATE magic_automations.rules SET active = false".to_owned(),
    ));
    let run = shop.engine.sweep(rule.id).await.unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log), (1, 0, RunOutcome::Deactivated));
    assert!(shop
        .engine
        .jobs(rule.id, None, 10)
        .await
        .unwrap()
        .is_empty());
}

/// The backtest defers the rows past the most per run to the next tick,
/// as a sweep does.
#[sqlx::test]
async fn a_backtest_fires_what_the_most_per_run_defers_at_the_next_tick(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().guards(Guards::default().max_per_run(1)),
    )
    .await;
    sqlx::raw_sql(
        "INSERT INTO customers_history (id, district_id, name, created_at, tags, overdue_days, valid_from)
         SELECT id, district_id, name, created_at, tags, CASE WHEN name = 'Cid' THEN 0 ELSE 2 END,
                '2026-11-05 10:00Z'
         FROM customers;",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to = Utc.with_ymd_and_hms(2026, 11, 10, 0, 0, 0).unwrap().into();
    let test = shop.engine.backtest(rule.id, from, to).await.unwrap();
    assert!(test.as_of);
    let fired: Vec<(DateTime<Utc>, Vec<Value>)> = test
        .firings
        .iter()
        .map(|f| (f.at.into(), f.key.clone()))
        .collect();
    assert_eq!(
        fired,
        [
            (
                Utc.with_ymd_and_hms(2026, 11, 6, 9, 0, 0).unwrap(),
                vec![Value::Int(1)]
            ),
            (
                Utc.with_ymd_and_hms(2026, 11, 7, 9, 0, 0).unwrap(),
                vec![Value::Int(2)]
            ),
        ]
    );
}

/// Pruning drops the firings and the finished jobs before a moment, and
/// nothing else.
#[sqlx::test]
async fn pruning_drops_what_fired_and_finished_before_a_moment(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Paid",
        paid().action(Action::FollowUp {
            after: Interval::days(30),
            recheck: None,
            then: vec![notify("again")],
        }),
    )
    .await;
    shop.outbox
        .fail("whatsapp", Some(SendError::Refused(Refusal::other("no"))));
    let rule2 = active(&shop, "Thanks", paid().action(whatsapp("Thanks"))).await;
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    shop.work().await;
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    shop.engine
        .handle(&Event::new(
            "acme",
            "b",
            "customer.paid.v1",
            json!({"id": 2}),
        ))
        .await
        .unwrap();
    let counts = || async {
        sqlx::query_as::<_, (i64, i64)>(
            "SELECT (SELECT count(*) FROM magic_automations.fired), \
                    (SELECT count(*) FROM magic_automations.jobs)",
        )
        .fetch_one(&shop.pool)
        .await
        .unwrap()
    };
    // Each event fired both rules: 4 firings; jobs: 2 notices, 2 sends,
    // 1 follow-up and 1 notice per event of the first rule.
    assert_eq!(counts().await, (4, 8));
    let pruned = shop
        .engine
        .prune(shop.clock.now() - Duration::from_secs(60))
        .await
        .unwrap();
    // The first event's firings, and its notices that ran; not its dead
    // send, nor its follow-up that waits, nor anything of the second.
    assert_eq!(pruned, 2 + 2);
    assert_eq!(counts().await, (2, 6));
    let dead = shop
        .engine
        .jobs(rule2.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    assert_eq!(dead.len(), 1);
    assert_eq!(
        kinds(&shop, rule.id, JobState::Pending).await,
        ["follow_up", "notify", "follow_up"],
        "both follow-ups wait"
    );
}

/// A batch of jobs that run after one another finishes on a pool of two
/// connections: a job holds one at a time.
#[sqlx::test]
async fn a_batch_of_jobs_runs_on_a_small_pool(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let small = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let engine = shop.another(small, shop.clock.clone()).await;
    let rule = active(
        &shop,
        "Statement",
        Definition::new("customers", Trigger::Manual).action(Action::Document {
            kind: "statement".into(),
            then: vec![notify("{{document.url}}")],
        }),
    )
    .await;
    let keys = vec![
        vec![Value::Int(1)],
        vec![Value::Int(2)],
        vec![Value::Int(3)],
    ];
    engine.run(rule.id, keys, "r", None).await.unwrap();
    while engine.work().await.unwrap() > 0 {}
    assert_eq!(
        shop.notices.sorted(),
        [
            "https://docs.example/1.pdf",
            "https://docs.example/2.pdf",
            "https://docs.example/3.pdf"
        ]
    );
}

/// Reads in a snapshot taken before it waits: a read statement that takes
/// its time.
struct Slow(Arc<tokio::sync::Notify>);

#[async_trait]
impl engine::Session for Slow {
    async fn begin(
        &self,
        conn: &mut sqlx::PgConnection,
        _: &engine::Rule,
    ) -> Result<(), sqlx::Error> {
        for statement in [
            "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
            "SELECT 1",
            "SET LOCAL ROLE automations_reader",
        ] {
            sqlx::query(statement).execute(&mut *conn).await?;
        }
        self.0.notified().await;
        Ok(())
    }
}

/// Waits until a sweep holds `rule`.
async fn swept(pool: &PgPool, rule: engine::RuleId) {
    for _ in 0..250 {
        let held: bool = sqlx::query_scalar(
            "SELECT sweep_run IS NOT NULL FROM magic_automations.rules WHERE id = $1",
        )
        .bind(rule.0)
        .fetch_one(pool)
        .await
        .unwrap();
        if held {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no sweep took the rule");
}

/// A sweep holds its rule from its read to its end: another, started
/// meanwhile, is refused, and the row fires once for its entry.
#[sqlx::test]
async fn a_sweep_does_not_forget_a_row_another_sweep_recorded_after_its_read(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let rule = active(&shop, "Overdue", overdue()).await;
    let slow = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .session(Slow(Arc::clone(&release)))
    .build();
    let later = |minutes: u64| {
        Clock(Arc::new(Mutex::new(
            shop.clock.now() + Duration::from_secs(minutes * 60),
        )))
    };
    let ahead = shop.another(pool.clone(), later(15)).await;
    let behind = tokio::spawn({
        let slow = slow.clone();
        async move { slow.sweep(rule.id).await }
    });
    swept(&shop.pool, rule.id).await;
    shop.owes("Ann", 1).await;
    assert!(matches!(
        ahead.sweep(rule.id).await,
        Err(Error::Sweeping(_))
    ));
    release.notify_one();
    behind.await.unwrap().unwrap();
    let next = shop.another(pool, later(30)).await;
    next.sweep(rule.id).await.unwrap();
    let fired: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.fired")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(fired, 1, "one entry into the state fires once");
}

/// An inactive rule is swept by nobody, and an event rule is tested only
/// against a history's events.
#[sqlx::test]
async fn an_inactive_rule_is_not_swept_and_an_event_rule_needs_a_history(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = shop
        .engine
        .create("acme", "Overdue", overdue(), None)
        .await
        .unwrap();
    assert!(matches!(
        shop.engine.sweep(rule.id).await,
        Err(Error::Inactive(_))
    ));
    let event = active(&shop, "Paid", paid()).await;
    let bare = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .build();
    let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to = Utc.with_ymd_and_hms(2026, 11, 2, 0, 0, 0).unwrap().into();
    assert!(matches!(
        bare.backtest(event.id, from, to).await,
        Err(Error::NoHistory)
    ));
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    let test = bare.backtest(rule.id, from, to).await.unwrap();
    assert!(
        !test.as_of,
        "the shop's own engine has a past; this one has none"
    );
}

/// The mirror: a sweep under way when a row leaves the state holds its
/// rule until it ends; the row's one stay fires once.
#[sqlx::test]
async fn a_sweep_reads_what_the_sweep_before_it_applied(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let rule = active(&shop, "Overdue", overdue()).await;
    shop.owes("Ann", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    let slow = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .session(Slow(Arc::clone(&release)))
    .build();
    let later = Clock(Arc::new(Mutex::new(
        shop.clock.now() + Duration::from_secs(15 * 60),
    )));
    let ahead = shop.another(pool, later).await;
    let behind = tokio::spawn({
        let slow = slow.clone();
        async move { slow.sweep(rule.id).await }
    });
    swept(&shop.pool, rule.id).await;
    shop.owes("Ann", 0).await;
    assert!(matches!(
        ahead.sweep(rule.id).await,
        Err(Error::Sweeping(_))
    ));
    release.notify_one();
    let run = behind.await.unwrap().unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()),
        (0, 0, RunOutcome::Completed)
    );
    let fired: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.fired")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(fired, 1, "Ann's one stay fired once");
}

/// A running engine stopped in a sweep ends it between rows, with its last
/// entry; the rows it had not decided enter at the next tick.
#[sqlx::test]
async fn a_sweep_stops_between_rows(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    for name in ["Ann", "Bob", "Cid"] {
        shop.owes(name, 1).await;
    }
    *shop.oracle.delay.lock().unwrap() = Duration::from_millis(300);
    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap());
    let running = shop.engine.start().await.unwrap();
    // Stopped while the AI answers the first row.
    for _ in 0..250 {
        if shop.oracle.asked() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    running.stop().await;
    let log = shop.engine.rule_log(rule.id, None, 100).await.unwrap();
    let (evaluated, fired, stopped) = outcome(&log);
    assert_eq!(stopped, RunOutcome::Stopped);
    assert_eq!((evaluated, fired), (1, 1));
    assert_eq!(shop.oracle.asked(), 1);
    let costs = log
        .iter()
        .filter(|e| matches!(e.entry, Entry::Asked { .. }))
        .count();
    assert_eq!(costs, 1, "the answer under way is logged");

    shop.clock
        .set(Utc.with_ymd_and_hms(2026, 12, 4, 9, 0, 0).unwrap());
    *shop.oracle.delay.lock().unwrap() = Duration::ZERO;
    assert_eq!(shop.engine.sweep_due().await.unwrap().len(), 1);
    let fired: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.fired")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(fired, 3, "the two left enter at the next tick");
}

/// Reads as the shop's role, except once, when it panics.
struct Panics(Arc<std::sync::atomic::AtomicBool>);

#[async_trait]
impl engine::Session for Panics {
    async fn begin(
        &self,
        conn: &mut sqlx::PgConnection,
        _: &engine::Rule,
    ) -> Result<(), sqlx::Error> {
        assert!(
            !self.0.swap(false, std::sync::atomic::Ordering::SeqCst),
            "a session that panics once"
        );
        sqlx::query("SET LOCAL ROLE automations_reader")
            .execute(conn)
            .await
            .map(drop)
    }
}

/// A sweep that panics is logged, and the next tick is swept.
#[sqlx::test]
async fn the_engine_sweeps_on_after_a_sweep_panics(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let mut every = overdue();
    every.trigger = Trigger::sweep("every 1m".parse().unwrap());
    active(&shop, "Overdue", every).await;
    shop.owes("Ann", 1).await;
    let clock = Clock(Arc::new(Mutex::new(
        shop.clock.now() + Duration::from_secs(60),
    )));
    let panicking = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .session(Panics(Arc::new(std::sync::atomic::AtomicBool::new(true))))
    .notifier(shop.notices.clone())
    .clock({
        let clock = clock.clone();
        move || clock.now()
    })
    .poll(Duration::from_millis(20))
    .build();
    let running = panicking.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    clock.advance(Duration::from_secs(60));
    for _ in 0..100 {
        if !shop.notices.titles().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    running.stop().await;
    assert_eq!(shop.notices.titles(), ["Ann is overdue"]);
}

/// A message retried by hand in quiet hours waits for them to end.
#[sqlx::test]
async fn a_message_retried_by_hand_keeps_the_quiet_hours(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Thanks",
        paid()
            .action(whatsapp("Thanks"))
            .guards(Guards::default().quiet_hours(QuietHours {
                from: "13:00".parse().unwrap(),
                to: "14:00".parse().unwrap(),
            })),
    )
    .await;
    shop.outbox
        .fail("whatsapp", Some(SendError::Refused(Refusal::other("no"))));
    shop.engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap();
    shop.work().await;
    let dead = shop
        .engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    shop.clock.advance(Duration::from_secs(60 * 60));
    shop.engine.retry(dead[0].id).await.unwrap();
    let pending = shop
        .engine
        .jobs(rule.id, Some(JobState::Pending), 10)
        .await
        .unwrap();
    let two: SystemTime = Utc.with_ymd_and_hms(2026, 12, 2, 14, 0, 0).unwrap().into();
    assert_eq!((pending[0].run_at, pending[0].attempts), (two, 0));
}

/// Two runs of one window that both ask: the first answer stored decides
/// for the second, and its log says so.
#[sqlx::test]
async fn the_first_answer_stored_decides_a_window(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Paid",
        paid().ask(AiCondition::new("Is {{name}} happy?", ["name"], 0.5)),
    )
    .await;
    // Another run stores its no while this one asks.
    *shop.oracle.meanwhile.lock().unwrap() = Some((
        pool,
        format!(
            "INSERT INTO magic_automations.decisions \
                 (rule_id, version, subject, window_key, holds, fields, at) \
             VALUES ({}, 1, '[1]', 'event:a', false, '{{}}', now())",
            rule.id
        ),
    ));
    let run = shop
        .engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 1}),
        ))
        .await
        .unwrap()[0];
    let log = shop.engine.log(run).await.unwrap();
    assert!(log
        .iter()
        .any(|e| matches!(e.entry, Entry::Asked { holds: true, .. })));
    assert!(log
        .iter()
        .any(|e| e.entry == Entry::AskedBefore { holds: false }));
    assert_eq!(outcome(&log).1, 0);
}

/// Waits before its first statement: a read that starts late.
struct Late(Arc<tokio::sync::Notify>);

#[async_trait]
impl engine::Session for Late {
    async fn begin(
        &self,
        conn: &mut sqlx::PgConnection,
        _: &engine::Rule,
    ) -> Result<(), sqlx::Error> {
        self.0.notified().await;
        sqlx::query("SET LOCAL ROLE automations_reader")
            .execute(conn)
            .await
            .map(drop)
    }
}

/// The sweep that started first and reads last, and one started second
/// that would read first: the second is refused, and one stay fires once.
#[sqlx::test]
async fn sweeps_that_overlap_in_any_order_fire_a_stay_once(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    shop.owes("Ann", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    let (first_go, second_go) = (
        Arc::new(tokio::sync::Notify::new()),
        Arc::new(tokio::sync::Notify::new()),
    );
    let engine = |session: bool| {
        let pool = pool.clone();
        let (first_go, second_go) = (Arc::clone(&first_go), Arc::clone(&second_go));
        async move {
            let builder = Engine::builder(
                pool.clone(),
                Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
            );
            if session {
                builder.session(Late(first_go)).build()
            } else {
                builder.session(Slow(second_go)).build()
            }
        }
    };
    let (late, slow) = (engine(true).await, engine(false).await);
    let first = tokio::spawn({
        let late = late.clone();
        async move { late.sweep(rule.id).await }
    });
    swept(&shop.pool, rule.id).await;
    assert!(matches!(slow.sweep(rule.id).await, Err(Error::Sweeping(_))));
    shop.owes("Ann", 0).await;
    first_go.notify_one();
    second_go.notify_one();
    first.await.unwrap().unwrap();
    let fired: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.fired")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(fired, 1);
}

/// A sweep holds its rule start to end — while it asks the AI of every row
/// that entered — and frees it as it ends, or when its process stopped and
/// its lease ran out. A due tick whose rule is held stays due.
#[sqlx::test]
async fn a_sweep_holds_its_rule_until_it_ends(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    for name in ["Ann", "Bob"] {
        shop.owes(name, 1).await;
    }
    let later = Clock(Arc::new(Mutex::new(
        Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap().into(),
    )));
    let other = shop.another(pool, later.clone()).await;
    *shop.oracle.delay.lock().unwrap() = Duration::from_millis(1000);
    let first = tokio::spawn({
        let engine = shop.engine.clone();
        async move { engine.sweep(rule.id).await }
    });
    // Its read done, it asks the AI of the first row.
    for _ in 0..500 {
        if shop.oracle.asked() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    shop.owes("Ann", 0).await;
    assert!(matches!(
        other.sweep(rule.id).await,
        Err(Error::Sweeping(_))
    ));
    assert!(
        other.sweep_due().await.unwrap().is_empty(),
        "the tick stays due"
    );
    shop.owes("Bob", 0).await;
    let run = first.await.unwrap().unwrap();
    assert_eq!(outcome(&shop.engine.log(run).await.unwrap()).1, 2);
    *shop.oracle.delay.lock().unwrap() = Duration::ZERO;
    assert_eq!(
        other.sweep_due().await.unwrap().len(),
        1,
        "the tick, once freed"
    );
    let fired: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.fired")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(fired, 2, "each stay once");

    // A sweep whose process stopped holds its rule until its lease runs out.
    sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_run = 0, sweep_until = clock_timestamp() + interval '1 minute'",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    assert!(matches!(
        other.sweep(rule.id).await,
        Err(Error::Sweeping(_))
    ));
    sqlx::query(
        "UPDATE magic_automations.rules SET sweep_until = clock_timestamp() - interval '1 second'",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    other.sweep(rule.id).await.unwrap();
}

/// A sweep, an event and the jobs they make hold one connection at a time.
#[sqlx::test]
async fn an_engine_runs_on_a_pool_of_one(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let engine = shop.another(one, shop.clock.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    active(&shop, "Paid", paid()).await;
    shop.owes("Ann", 1).await;
    engine.sweep(rule.id).await.unwrap();
    engine
        .handle(&Event::new(
            "acme",
            "a",
            "customer.paid.v1",
            json!({"id": 2}),
        ))
        .await
        .unwrap();
    while engine.work().await.unwrap() > 0 {}
    assert_eq!(shop.notices.sorted(), ["Ann is overdue", "Bob paid"]);
}

/// A sweep whose lease ran out while it read applies nothing of its read:
/// the sweep that took the rule meanwhile decides.
#[sqlx::test]
async fn a_sweep_that_lost_its_lease_applies_nothing(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .session(Slow(Arc::clone(&release)))
    .build();
    let behind = tokio::spawn({
        let slow = slow.clone();
        async move { slow.sweep(rule.id).await }
    });
    swept(&shop.pool, rule.id).await;
    shop.owes("Ann", 1).await;
    // Its lease runs out; another sweep takes the rule and fires Ann.
    sqlx::query(
        "UPDATE magic_automations.rules SET sweep_until = clock_timestamp() - interval '1 second'",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(outcome(&shop.engine.log(run).await.unwrap()).1, 1);
    release.notify_one();
    let stale = behind.await.unwrap().unwrap();
    assert_eq!(
        outcome(&shop.engine.log(stale).await.unwrap()),
        (0, 0, RunOutcome::LeaseLost)
    );
    shop.clock.advance(Duration::from_secs(60));
    shop.engine.sweep(rule.id).await.unwrap();
    let fired: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.fired")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(fired, 1, "Ann's one stay fires once");
}

/// A sweep whose rule another sweep took while it asked the AI fires no
/// more.
#[sqlx::test]
async fn a_sweep_fires_only_while_it_holds_its_rule(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    shop.owes("Ann", 1).await;
    *shop.oracle.meanwhile.lock().unwrap() = Some((
        pool,
        "UPDATE magic_automations.rules SET sweep_run = 0".to_owned(),
    ));
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()),
        (1, 0, RunOutcome::LeaseLost)
    );
}

/// A run that panics is handed back as worth running again, says what it
/// decided, and frees what it held.
#[sqlx::test]
async fn a_run_that_panics_is_worth_handing_again(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(&shop, "Paid", paid()).await;
    let panicking = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .session(Panics(Arc::new(std::sync::atomic::AtomicBool::new(true))))
    .build();
    let event = Event::new("acme", "a", "customer.paid.v1", json!({"id": 1}));
    match panicking.handle(&event).await {
        Err(Error::Failure(failure)) => assert!(failure.is_transient()),
        other => panic!("{other:?}"),
    }
    let log = shop.engine.rule_log(rule.id, None, 10).await.unwrap();
    assert!(matches!(
        outcome(&log).2,
        RunOutcome::Failed { reason } if reason == "it panicked"
    ));
    let run = panicking.handle(&event).await.unwrap()[0];
    assert_eq!(outcome(&shop.engine.log(run).await.unwrap()).1, 1);
}

/// A sweep whose rule another sweep took while the AI answered no records
/// nothing: the row's next stay is not hidden.
#[sqlx::test]
async fn a_sweep_that_lost_its_rule_holds_no_row(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    shop.owes("Ann", 1).await;
    shop.oracle
        .answers(Ok(Decision::new(false, 0.9, Cost::default())));
    *shop.oracle.meanwhile.lock().unwrap() = Some((
        pool,
        "UPDATE magic_automations.rules SET sweep_run = 0".to_owned(),
    ));
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()),
        (1, 0, RunOutcome::LeaseLost)
    );
    let holding: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.holding")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(holding, 0);
}

/// A caller that stops waiting for a sweep does not cut it short: it ends,
/// says so, and frees its rule.
#[sqlx::test]
async fn a_sweep_its_caller_stops_waiting_for_ends_all_the_same(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    shop.owes("Ann", 1).await;
    *shop.oracle.delay.lock().unwrap() = Duration::from_millis(500);
    // The caller stops waiting once the run has started, while the AI
    // answers: however long the run took to start.
    let sweep = shop.engine.sweep(rule.id);
    let started = async {
        while shop
            .engine
            .rule_log(rule.id, None, 1)
            .await
            .unwrap()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::select! {
        _ = sweep => panic!("the sweep ended before the AI answered"),
        () = started => {}
    }
    let mut log = Vec::new();
    for _ in 0..500 {
        log = shop.engine.rule_log(rule.id, None, 20).await.unwrap();
        if log
            .iter()
            .any(|e| matches!(e.entry, Entry::Finished { .. }))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let free: bool =
        sqlx::query_scalar("SELECT sweep_run IS NULL FROM magic_automations.rules WHERE id = $1")
            .bind(rule.id.0)
            .fetch_one(&shop.pool)
            .await
            .unwrap();
    assert!(free, "the rule is freed");
    assert_eq!(outcome(&log), (1, 1, RunOutcome::Completed));
    shop.clock.advance(Duration::from_secs(60));
    shop.engine.sweep(rule.id).await.unwrap();
}

/// A sweep whose rule another sweep took while the AI failed on a row does
/// not hold the next row a guard holds back.
#[sqlx::test]
async fn a_sweep_that_lost_its_rule_holds_no_guarded_row(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue()
            .ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5))
            .guards(Guards::default().cooldown(Interval::days(7))),
    )
    .await;
    // Bob fired, and left the state.
    shop.owes("Bob", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    shop.owes("Bob", 0).await;
    shop.clock.advance(Duration::from_secs(60));
    shop.engine.sweep(rule.id).await.unwrap();
    // Ann and Bob enter; Bob is within his cooldown.
    shop.owes("Ann", 1).await;
    shop.owes("Bob", 1).await;
    shop.oracle
        .answers(Err(Failure::transient("the provider is busy")));
    *shop.oracle.meanwhile.lock().unwrap() = Some((
        pool,
        "UPDATE magic_automations.rules SET sweep_run = 0".to_owned(),
    ));
    shop.clock.advance(Duration::from_secs(60));
    // The AI's failure is worth sweeping again for.
    assert!(matches!(
        shop.engine.sweep(rule.id).await,
        Err(Error::Failure(_))
    ));
    let log = shop.engine.rule_log(rule.id, None, 20).await.unwrap();
    assert_eq!(outcome(&log).2, RunOutcome::LeaseLost);
    let holding: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.holding")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    assert_eq!(holding, 0);
}

/// The application's money and dates: what the neutral formatter writes,
/// in angle brackets; and what it was asked.
#[derive(Clone, Default)]
struct Bracketed(Arc<Mutex<Vec<Formatting>>>);

#[async_trait]
impl Formatter for Bracketed {
    async fn format(&self, formatting: &Formatting) -> Result<String, Failure> {
        self.0.lock().unwrap().push(formatting.clone());
        Ok(format!("<{}>", Neutral.format(formatting).await?))
    }
}

/// Ann, three days overdue, signed up late on 1 December in Mexico City —
/// the 2nd in UTC — born on 1 May 1990, with an order of 1234.5; Bob with
/// no birthday and no order. What runs after a document and a follow-up
/// writes to `later`.
fn formatted() -> Definition {
    let later = |title: &str, body: &str| Action::notify("later", title, body);
    Definition::new("customers", Trigger::Manual)
        .time_zone("America/Mexico_City")
        .fact(CalculatedFact::new(
            "spent",
            Aggregation::sum("orders_by_customer", "total").into(),
        ))
        .ask(AiCondition::new(
            "Is {{overdue_days | number}} days late?",
            ["overdue_days"],
            0.5,
        ))
        .action(Action::notify(
            "collections",
            "{{name}} owes {{ overdue_days | money }}",
            "since {{created_at | datetime}}, on {{created_at|date}}, born \
             {{birthday | date}} ({{birthday | datetime}}), {{overdue_days}} days",
        ))
        .action(whatsapp(
            "{{overdue_days | percent}} {{overdue_days|percent}}",
        ))
        .action(Action::Execute {
            operation: "block_customer".into(),
            input: json!({"note": ["{{overdue_days | money}}"], "days": 3}),
        })
        .action(Action::Document {
            kind: "statement".into(),
            then: vec![later(
                "{{name}}: {{birthday | date}}, {{spent | money}}",
                "{{document.name}}",
            )],
        })
        .action(Action::FollowUp {
            after: Interval::days(1),
            recheck: Some("overdue_days > 0".into()),
            then: vec![later(
                "{{name}} again: {{birthday | date}}, {{created_at | date}}",
                "-",
            )],
        })
}

/// The titles and bodies of the notices to `audience`, in order.
fn notices_to(shop: &Shop, audience: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = shop
        .notices
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|n| n.audience == audience)
        .map(|n| (n.title.clone(), n.body.clone()))
        .collect();
    found.sort();
    found
}

#[sqlx::test]
async fn a_placeholder_writes_its_fact_as_its_format_asks(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    sqlx::raw_sql(
        "UPDATE customers SET overdue_days = 3, created_at = '2026-12-02T03:30:00Z';
         UPDATE customers SET birthday = '1990-05-01' WHERE name = 'Ann';
         INSERT INTO orders (id, customer_id, total)
             VALUES ('6f1d6a52-0000-4000-8000-000000000001', 1, 1234.5);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let rule = active(&shop, "Formatted", formatted()).await;
    shop.engine
        .run(
            rule.id,
            vec![vec![Value::Int(1)], vec![Value::Int(2)]],
            "r-1",
            None,
        )
        .await
        .unwrap();
    shop.work().await;
    assert_eq!(
        notices_to(&shop, "collections"),
        [
            (
                "Ann owes 3.00".to_owned(),
                "since 2026-12-01T21:30:00-06:00, on 2026-12-01, born 1990-05-01 \
                 (1990-05-01T00:00:00+00:00), 3 days"
                    .to_owned()
            ),
            (
                "Bob owes 3.00".to_owned(),
                "since 2026-12-01T21:30:00-06:00, on 2026-12-01, born  (), 3 days".to_owned()
            ),
        ],
        "a moment in the rule's time zone, a date its own day, a null nothing"
    );
    let texts: Vec<String> = shop
        .outbox
        .sent("whatsapp")
        .iter()
        .map(|m| match &m.content {
            magic_channels::Content::Body(body) => body.text.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, ["300% 300%", "300% 300%"]);
    let inputs: Vec<serde_json::Value> = shop
        .writes
        .0
        .lock()
        .unwrap()
        .iter()
        .map(|e| e.input.clone())
        .collect();
    assert_eq!(inputs, vec![json!({"note": ["3.00"], "days": 3}); 2]);
    let questions: Vec<String> = shop
        .oracle
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|q| q.question.clone())
        .collect();
    assert_eq!(questions, ["Is 3 days late?"; 2]);
    // After a document, the bindings it ran with: the birthday still a
    // day, a calculated fact of the rule's own as money.
    assert_eq!(
        notices_to(&shop, "later"),
        [
            (
                "Ann: 1990-05-01, 1234.50".to_owned(),
                "Statement 1".to_owned()
            ),
            ("Bob: , 0.00".to_owned(), "Statement 2".to_owned()),
        ]
    );
    // A follow-up reads the row again, and the birthday is a day still.
    shop.clock.advance(Duration::from_secs(25 * 60 * 60));
    shop.work().await;
    let again: Vec<String> = notices_to(&shop, "later")
        .into_iter()
        .map(|(title, _)| title)
        .filter(|t| t.contains("again"))
        .collect();
    assert_eq!(
        again,
        [
            "Ann again: 1990-05-01, 2026-12-01",
            "Bob again: , 2026-12-01"
        ]
    );

    // The application's formatter, asked for the rule's owner, each moment
    // with the offset of the rule's zone then, and a date field with none.
    let bracketed = Bracketed::default();
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    let engine = Engine::builder(pool, facts)
        .notifier(shop.notices.clone())
        .channels(shop.outbox.clone())
        .ai(shop.oracle.clone())
        .executor(shop.writes.clone())
        .documents(Statements)
        .formatter(bracketed.clone())
        .build();
    shop.notices.0.lock().unwrap().clear();
    shop.oracle.asked.lock().unwrap().clear();
    engine
        .run(rule.id, vec![vec![Value::Int(1)]], "r-2", None)
        .await
        .unwrap();
    while engine.work().await.unwrap() > 0 {}
    assert_eq!(
        notices_to(&shop, "collections"),
        [(
            "Ann owes <3.00>".to_owned(),
            "since <2026-12-01T21:30:00-06:00>, on <2026-12-01>, born <1990-05-01> \
             (<1990-05-01T00:00:00+00:00>), 3 days"
                .to_owned()
        )]
    );
    assert_eq!(
        notices_to(&shop, "later"),
        [(
            "Ann: <1990-05-01>, <1234.50>".to_owned(),
            "Statement 1".to_owned()
        )]
    );
    assert_eq!(
        shop.oracle.asked.lock().unwrap()[0].question,
        "Is <3> days late?"
    );
    let asked = bracketed.0.lock().unwrap().clone();
    assert!(asked.iter().all(|f| f.owner == "acme"));
    let birthday: SystemTime = Utc.with_ymd_and_hms(1990, 5, 1, 0, 0, 0).unwrap().into();
    for formatting in &asked {
        let offset = match (&formatting.format, &formatting.value) {
            (Format::Date | Format::DateTime, Value::Timestamp(t)) if *t == birthday => 0,
            (Format::Date | Format::DateTime, _) => -21_600,
            _ => 0,
        };
        assert_eq!(formatting.utc_offset, offset, "{formatting:?}");
    }
    // Once per placeholder of each text it fills: the question once, as
    // the AI is asked it, however the texts write the same placeholder.
    let count = |format: Format| asked.iter().filter(|f| f.format == format).count();
    assert_eq!(
        (
            count(Format::Number),
            count(Format::Money),
            count(Format::Percent),
            count(Format::Date),
            count(Format::DateTime)
        ),
        (1, 3, 1, 3, 2)
    );
}

#[sqlx::test]
async fn a_format_that_does_not_write_its_fact_is_refused_when_saved(pool: PgPool) {
    let shop = shop(pool).await;
    let refused = |e: Error| match e {
        Error::Invalid(invalid) => (invalid.part().to_owned(), invalid.code()),
        other => panic!("{other:?}"),
    };
    for (text, code) in [
        ("{{overdue_days | euros}}", InvalidCode::UnknownFormat),
        ("{{name | money}}", InvalidCode::FormatType),
        ("{{overdue_days | date}}", InvalidCode::FormatType),
    ] {
        let err = shop
            .engine
            .create("acme", "R", overdue().action(notify(text)), None)
            .await
            .unwrap_err();
        assert_eq!(
            refused(err),
            ("actions[1].content.subject".to_owned(), code),
            "{text}"
        );
    }
}

#[sqlx::test]
async fn an_email_with_html_delivers_escaped_facts_in_body_html(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    sqlx::query(
        "UPDATE customers SET name = 'Ann & <script>alert(1)</script>', overdue_days = 3 WHERE id = 1",
    )
    .execute(&pool)
    .await
    .unwrap();
    let rule = shop
        .engine
        .create(
            "acme",
            "HTML reminder",
            Definition::new("customers", Trigger::Manual).action(Action::Send {
                channel: Channel::Email,
                to: "{{email}}".into(),
                content: Content::Text {
                    subject: Some("Hello {{name}}".into()),
                    text: "Hi {{name}}, overdue {{overdue_days}}d".into(),
                    html: Some(
                        "<p>Hi <strong>{{name}}</strong>, overdue {{overdue_days}}d</p>".into(),
                    ),
                },
            }),
            None,
        )
        .await
        .unwrap();
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    shop.engine
        .run(rule.id, vec![vec![Value::Int(1)]], "html-1", None)
        .await
        .unwrap();
    while shop.engine.work().await.unwrap() > 0 {}
    let sent = shop.outbox.sent("email");
    assert_eq!(sent.len(), 1);
    let magic_channels::Content::Body(body) = &sent[0].content else {
        panic!("expected Body content, got {:?}", sent[0].content);
    };
    assert_eq!(
        body.subject.as_deref(),
        Some("Hello Ann & <script>alert(1)</script>")
    );
    assert_eq!(body.text, "Hi Ann & <script>alert(1)</script>, overdue 3d");
    assert_eq!(
        body.html.as_deref(),
        Some("<p>Hi <strong>Ann &amp; &lt;script&gt;alert(1)&lt;/script&gt;</strong>, overdue 3d</p>")
    );
}

#[sqlx::test]
async fn blocks_go_as_html_by_email_as_text_by_whatsapp_and_with_a_notice(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    sqlx::query("UPDATE customers SET name = 'Ann & <b>Bo</b>', overdue_days = 3 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    let body = vec![
        Block::Heading {
            text: "Hello {{name}}".into(),
        },
        Block::Table {
            rows: vec![Row::new("Days", "{{overdue_days}}")],
        },
        Block::Button {
            label: "Pay".into(),
            url: "https://example.com/pay/{{id}}".into(),
        },
    ];
    let content = Content::Blocks {
        subject: Some("{{name}} owes".into()),
        body: body.clone(),
    };
    let rule = shop
        .engine
        .create(
            "acme",
            "Blocks",
            Definition::new("customers", Trigger::Manual)
                .action(Action::Send {
                    channel: Channel::Email,
                    to: "{{email}}".into(),
                    content: content.clone(),
                })
                .action(Action::Send {
                    channel: Channel::WhatsApp,
                    to: "+5215555555555".into(),
                    content: content.clone(),
                })
                .action(Action::Notify {
                    audience: "collections".into(),
                    content: NoticeContent::Blocks {
                        subject: "{{name}} owes".into(),
                        body,
                    },
                }),
            None,
        )
        .await
        .unwrap();
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    shop.engine
        .run(rule.id, vec![vec![Value::Int(1)]], "blocks-1", None)
        .await
        .unwrap();
    while shop.engine.work().await.unwrap() > 0 {}
    let text = "Hello Ann & <b>Bo</b>\n\nDays: 3\n\nPay: https://example.com/pay/1";
    let email = shop.outbox.sent("email");
    let magic_channels::Content::Body(body) = &email[0].content else {
        panic!("{:?}", email[0].content);
    };
    assert_eq!(body.subject.as_deref(), Some("Ann & <b>Bo</b> owes"));
    assert_eq!(body.text, text);
    let html = body.html.as_deref().unwrap();
    assert!(
        html.contains("Hello Ann &amp; &lt;b&gt;Bo&lt;/b&gt;</h2>"),
        "{html}"
    );
    assert!(
        html.contains(r#"href="https://example.com/pay/1""#),
        "{html}"
    );
    let whatsapp = shop.outbox.sent("whatsapp");
    let magic_channels::Content::Body(body) = &whatsapp[0].content else {
        panic!("{:?}", whatsapp[0].content);
    };
    assert_eq!(body.text, text);
    let notices = shop.notices.0.lock().unwrap().clone();
    assert_eq!(notices[0].title, "Ann & <b>Bo</b> owes");
    assert_eq!(notices[0].body, text);
    assert_eq!(notices[0].html.as_deref(), Some(html));
}

#[sqlx::test]
async fn a_button_filled_with_a_link_that_is_none_fails_its_job_for_good(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    sqlx::query("UPDATE customers SET name = 'javascript:alert(1)' WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    let rule = shop
        .engine
        .create(
            "acme",
            "Bad link",
            Definition::new("customers", Trigger::Manual).action(Action::Send {
                channel: Channel::Email,
                to: "{{email}}".into(),
                content: Content::Blocks {
                    subject: None,
                    body: vec![Block::Button {
                        label: "Go".into(),
                        url: "{{name}}".into(),
                    }],
                },
            }),
            None,
        )
        .await
        .unwrap();
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    shop.engine
        .run(rule.id, vec![vec![Value::Int(1)]], "link-1", None)
        .await
        .unwrap();
    while shop.engine.work().await.unwrap() > 0 {}
    assert!(shop.outbox.sent("email").is_empty());
    let dead = shop
        .engine
        .jobs(rule.id, Some(JobState::Dead), 10)
        .await
        .unwrap();
    assert_eq!(dead.len(), 1);
}

#[sqlx::test]
async fn describe_with_refines_an_existing_rule(pool: PgPool) {
    let shop = shop(pool).await;
    *shop.oracle.draft.lock().unwrap() = json!({
        "definition": {
            "subject": "customers",
            "trigger": {"on": "sweep", "schedule": "daily 09:00"},
            "condition": "overdue_days > 0 || name == 'Ann'",
            "actions": [{"do": "notify", "audience": "sales", "content": {"text": {"subject": "{{name}}", "text": "Overdue"}}}],
        },
        "unresolved": [],
    });
    let current = overdue();
    let drafted = shop
        .engine
        .describe_with(
            "acme",
            "Also fire if the customer is named Ann",
            &Vocabulary::default(),
            Some(&current),
        )
        .await
        .unwrap();
    assert!(drafted.missing.is_empty(), "{:?}", drafted.missing);
    assert_eq!(
        drafted.definition.condition.as_deref(),
        Some("overdue_days > 0 || name == 'Ann'")
    );
    let asked = shop.oracle.drafts.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].current.as_ref(), Some(&current));
    assert!(asked[0].description.contains("overdue_days > 0"));
    assert!(asked[0].instruction.contains("Refine the current rule"));
}

#[sqlx::test]
async fn engine_explain_returns_plan_buffers_and_in_memory_conjuncts(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    // A rule with one SQL-pushdown conjunct and one in-memory conjunct (arithmetic).
    let rule = shop
        .engine
        .create(
            "acme",
            "Mixed cost rule",
            Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
                .condition("overdue_days > 0 && overdue_days * 2 > 4")
                .action(notify("{{name}}")),
            None,
        )
        .await
        .unwrap();

    let explained = shop
        .engine
        .explain(rule.id, noon().into(), Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(explained.rule, rule.id);
    assert_eq!(explained.version, 1);
    assert!(!explained.timed_out);
    assert_eq!(explained.in_memory, vec!["overdue_days * 2 > 4"]);
    let plan = explained.plan.expect("EXPLAIN JSON plan");
    let root = plan.as_array().and_then(|a| a.first()).expect("plan entry");
    assert!(root.get("Plan").is_some(), "{plan}");
    assert!(root.get("Execution Time").is_some(), "{plan}");
    assert!(
        root["Plan"].get("Shared Hit Blocks").is_some()
            || root["Plan"].get("Shared Read Blocks").is_some(),
        "expected BUFFERS output in plan: {plan}"
    );
}

#[sqlx::test]
async fn engine_explain_handles_statement_timeout_cleanly(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let rule = shop
        .engine
        .create("acme", "Locked rule", overdue(), None)
        .await
        .unwrap();

    // Hold an ACCESS EXCLUSIVE lock on customers so EXPLAIN ANALYZE blocks until
    // statement_timeout cancels it with SQLSTATE 57014.
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE customers IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *blocker)
        .await
        .unwrap();

    let explained = shop
        .engine
        .explain(rule.id, noon().into(), Duration::from_millis(50))
        .await
        .unwrap();
    blocker.rollback().await.unwrap();

    assert_eq!(explained.rule, rule.id);
    assert_eq!(explained.version, 1);
    assert!(explained.timed_out);
    assert!(explained.plan.is_none());
    assert!(explained.in_memory.is_empty());
}

#[sqlx::test]
async fn engine_explain_refuses_role_that_bypasses_rls(pool: PgPool) {
    struct StaySuperuser;
    #[async_trait]
    impl magic_automations::engine::Session for StaySuperuser {
        async fn begin(
            &self,
            _conn: &mut PgConnection,
            _rule: &magic_automations::engine::Rule,
        ) -> Result<(), sqlx::Error> {
            Ok(())
        }
    }

    let shop = shop(pool.clone()).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let engine = Engine::builder(pool, Facts::new(catalog))
        .session(StaySuperuser)
        .build();
    let rule = engine
        .create("acme", "Superuser", overdue(), None)
        .await
        .unwrap();
    let err = engine
        .explain(rule.id, noon().into(), Duration::from_secs(5))
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::Facts(magic_automations::Error::BypassesRowSecurity {
                reason: RlsBypass::Superuser,
                ..
            })
        ),
        "expected BypassesRowSecurity, got {err:?}"
    );
    drop(shop);
}

#[sqlx::test]
async fn query_explain_executes_parameterized_statement(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    let facts = shop.engine.facts();
    let query = facts
        .query("customers")
        .unwrap()
        .select("name")
        .unwrap()
        .filter("overdue_days > 1 && name == 'Ann'")
        .unwrap();
    assert!(query.in_memory().is_empty());
    let at = magic_automations::At::new(noon().into());
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET TRANSACTION READ ONLY")
        .execute(&mut *tx)
        .await
        .unwrap();
    let plan = query
        .explain(&mut *tx, &magic_automations::Scope::All, &at)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    let root = plan.as_array().and_then(|a| a.first()).expect("plan entry");
    assert!(root.get("Plan").is_some(), "{plan}");
    assert!(root.get("Execution Time").is_some(), "{plan}");
}

#[sqlx::test]
async fn engine_explain_enforces_rls_policy_with_set_config_session(pool: PgPool) {
    struct DistrictSession;
    #[async_trait]
    impl magic_automations::engine::Session for DistrictSession {
        async fn begin(
            &self,
            conn: &mut PgConnection,
            rule: &magic_automations::engine::Rule,
        ) -> Result<(), sqlx::Error> {
            let district = match rule.owner.as_str() {
                "north" => "1",
                "south" => "2",
                other => panic!("unexpected owner: {other}"),
            };
            sqlx::query("SET LOCAL ROLE automations_reader")
                .execute(&mut *conn)
                .await?;
            sqlx::query("SELECT set_config('app.district_id', $1, true)")
                .bind(district)
                .execute(&mut *conn)
                .await?;
            Ok(())
        }
    }

    let shop = shop(pool.clone()).await;
    sqlx::raw_sql(
        "ALTER TABLE customers ENABLE ROW LEVEL SECURITY;
         CREATE POLICY district_scoped ON customers FOR SELECT TO automations_reader
             USING (district_id = current_setting('app.district_id', true)::int);",
    )
    .execute(&pool)
    .await
    .unwrap();

    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let engine = Engine::builder(pool, Facts::new(catalog))
        .session(DistrictSession)
        .build();

    let all_customers =
        Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
            .action(notify("{{name}}"));

    let north = engine
        .create("north", "North customers", all_customers.clone(), None)
        .await
        .unwrap();
    let south = engine
        .create("south", "South customers", all_customers, None)
        .await
        .unwrap();

    let north_explain = engine
        .explain(north.id, noon().into(), Duration::from_secs(5))
        .await
        .unwrap();
    assert!(!north_explain.timed_out);
    let north_rows = north_explain
        .plan
        .as_ref()
        .and_then(|p| p.as_array())
        .and_then(|a| a.first())
        .and_then(|root| root["Plan"]["Actual Rows"].as_f64());
    assert_eq!(north_rows, Some(2.0), "Ann and Bob belong to district 1");

    let south_explain = engine
        .explain(south.id, noon().into(), Duration::from_secs(5))
        .await
        .unwrap();
    assert!(!south_explain.timed_out);
    let south_rows = south_explain
        .plan
        .as_ref()
        .and_then(|p| p.as_array())
        .and_then(|a| a.first())
        .and_then(|root| root["Plan"]["Actual Rows"].as_f64());
    assert_eq!(south_rows, Some(1.0), "only Cid belongs to district 2");

    drop(shop);
}

// What a host reads of many rules and runs at once.

/// What `RunSummary::of` makes of `run`'s whole log and its jobs not ended:
/// what `Engine::run_summaries` reads without the log.
async fn summary_of_log(
    shop: &Shop,
    rule: engine::RuleId,
    run: engine::RunId,
) -> engine::RunSummary {
    let log = shop.engine.log(run).await.unwrap();
    let unfinished: Vec<_> = shop
        .engine
        .run_jobs(rule, &[run], 100)
        .await
        .unwrap()
        .remove(0)
        .jobs
        .into_iter()
        .filter(|j| {
            matches!(
                j.state,
                JobState::Pending | JobState::Running | JobState::Waiting
            )
        })
        .map(|j| j.id)
        .collect();
    engine::RunSummary::of(&log, &unfinished).unwrap()
}

#[sqlx::test]
async fn many_runs_are_read_at_once_as_each_is_read_alone(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    shop.owes("Ann", 1).await;
    shop.owes("Bob", 2).await;
    let first = shop.engine.sweep(rule.id).await.unwrap();
    shop.clock.advance(Duration::from_secs(60));
    shop.owes("Cid", 3).await;
    let second = shop.engine.sweep(rule.id).await.unwrap();
    let unworked = shop.engine.run_summaries(rule.id, &[second]).await.unwrap();
    assert_eq!(unworked[0].unfinished, 1, "Cid's notice waits");
    assert!(unworked[0].ended.is_empty(), "nothing ran of it yet");
    assert_eq!(unworked, [summary_of_log(&shop, rule.id, second).await]);
    shop.work().await;

    let summaries = shop
        .engine
        .run_summaries(rule.id, &[second, engine::RunId(i64::MAX), first])
        .await
        .unwrap();
    assert_eq!(
        summaries.iter().map(|s| s.run).collect::<Vec<_>>(),
        [second, first],
        "in the order asked, a run with no log left out"
    );
    for summary in &summaries {
        assert_eq!(summary, &summary_of_log(&shop, rule.id, summary.run).await);
        let view = engine::RunView::of(&shop.engine.log(summary.run).await.unwrap()).unwrap();
        assert_eq!(
            (summary.started, summary.finished, &summary.outcome),
            (view.started, view.finished, &view.outcome)
        );
        assert_eq!(summary.unfinished, 0);
        assert_eq!(summary.failed, None);
    }
    assert_eq!(
        summaries[1].ended,
        BTreeMap::from([(engine::OutcomeKind::Done, 2)])
    );
    assert_eq!(summaries[1].fired, Some(2));

    let jobs = shop
        .engine
        .run_jobs(
            rule.id,
            &[second, first, second, engine::RunId(i64::MAX)],
            10,
        )
        .await
        .unwrap();
    assert_eq!(
        jobs.iter()
            .map(|r| (r.run, r.jobs.len(), r.more))
            .collect::<Vec<_>>(),
        [
            (second, 1, false),
            (first, 2, false),
            (engine::RunId(i64::MAX), 0, false)
        ],
        "each run asked once, in the order asked, the newest first"
    );
    assert!(jobs
        .iter()
        .flat_map(|r| &r.jobs)
        .all(|j| j.state == JobState::Done));
    assert!(jobs[1].jobs[0].id < jobs[1].jobs[1].id, "by id");
    let cut = shop
        .engine
        .run_jobs(rule.id, &[second, first], 1)
        .await
        .unwrap();
    assert_eq!(
        cut.iter()
            .map(|r| (r.run, r.jobs.len(), r.more))
            .collect::<Vec<_>>(),
        [(second, 1, false), (first, 1, true)],
        "a limit per run, and a run cut says so"
    );
    assert_eq!(cut[1].jobs[0], jobs[1].jobs[0]);

    let other = active(&shop, "Paid", paid()).await;
    assert_eq!(
        shop.engine
            .fired_since(
                &[other.id, rule.id, engine::RuleId(i64::MAX)],
                SystemTime::from(noon()) - Duration::from_secs(1),
            )
            .await
            .unwrap(),
        [(other.id, 0), (rule.id, 3), (engine::RuleId(i64::MAX), 0)]
    );
    assert_eq!(
        shop.engine
            .fired_since(&[rule.id], SystemTime::from(noon()))
            .await
            .unwrap(),
        [(rule.id, 1)],
        "only what fired after"
    );

    let mut conn = shop.pool.acquire().await.unwrap();
    let rules = shop
        .engine
        .rules_in(&mut conn, &[other.id, engine::RuleId(i64::MAX), rule.id])
        .await
        .unwrap();
    assert_eq!(
        rules.iter().map(|r| r.id).collect::<Vec<_>>(),
        [other.id, rule.id]
    );
    assert_eq!(
        rules[1],
        shop.engine.rule_in(&mut conn, rule.id).await.unwrap()
    );
}

#[sqlx::test]
async fn a_rule_says_how_many_follow_ups_and_approvals_wait(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        overdue()
            .action(Action::FollowUp {
                after: Interval::hours(1),
                recheck: None,
                then: vec![notify("{{name}} still owes")],
            })
            .action(Action::Approval {
                audience: "managers".into(),
                title: "Write {{name}} off?".into(),
                message: "{{name}} owes for {{overdue_days}} days.".into(),
                expires: Interval::hours(72),
                then: vec![notify("Written off")],
            }),
    )
    .await;
    assert_eq!(
        shop.engine.waiting(rule.id).await.unwrap(),
        engine::Waiting::default()
    );
    shop.owes("Ann", 1).await;
    shop.owes("Bob", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    shop.work().await;
    let waiting = shop.engine.waiting(rule.id).await.unwrap();
    assert_eq!((waiting.follow_ups, waiting.approvals), (2, 2));
}

// The testkit.

#[cfg(feature = "testkit")]
#[sqlx::test]
async fn a_planted_run_is_read_as_one_the_engine_ran(pool: PgPool) {
    use magic_automations::testkit;
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    let mut conn = shop.pool.acquire().await.unwrap();
    let run = testkit::run(&mut conn).await.unwrap();
    let ann = [Value::Int(1)];
    let at = SystemTime::from(noon());
    for (key, entry) in [
        (
            None,
            Entry::Triggered {
                by: Cause::Manual {
                    request: "r1".into(),
                    by: Some("ann".into()),
                },
            },
        ),
        (Some(&ann[..]), Entry::NotReadable),
        (
            None,
            Entry::Finished {
                evaluated: 1,
                not_readable: 1,
                fired: 0,
                outcome: RunOutcome::Completed,
            },
        ),
    ] {
        testkit::log(&mut conn, rule.id, 1, run, key, at, &entry)
            .await
            .unwrap();
    }
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(not_readable(&log), (vec![ann.to_vec()], 1));
    let summary = &shop.engine.run_summaries(rule.id, &[run]).await.unwrap()[0];
    assert_eq!(summary.outcome, Some(RunOutcome::Completed));

    // A run whose start the log no longer keeps, two jobs failed and one
    // done, the job that failed first acted first.
    let gone = testkit::run(&mut conn).await.unwrap();
    let act = |job: i64, outcome: Outcome| Entry::Action {
        job: engine::JobId(job),
        step: "0".into(),
        action: "notify".into(),
        outcome,
    };
    let dead = |reason: &str| Outcome::Dead {
        reason: reason.into(),
    };
    let done = Outcome::Done {
        result: None,
        cost: None,
    };
    for (seconds, entry) in [
        (
            10,
            act(
                2,
                Outcome::Retrying {
                    attempt: 1,
                    at,
                    reason: "busy".into(),
                },
            ),
        ),
        (20, act(1, dead("first"))),
        (30, act(3, done.clone())),
        (40, act(2, dead("second"))),
    ] {
        testkit::log(
            &mut conn,
            rule.id,
            1,
            gone,
            Some(&ann),
            at + Duration::from_secs(seconds),
            &entry,
        )
        .await
        .unwrap();
    }
    let summary = &shop.engine.run_summaries(rule.id, &[gone]).await.unwrap()[0];
    assert_eq!(
        (summary.first, summary.started, summary.finished),
        (at + Duration::from_secs(10), None, None),
        "its first entry kept, not its first job's last"
    );
    assert_eq!(
        summary.ended,
        BTreeMap::from([
            (engine::OutcomeKind::Dead, 2),
            (engine::OutcomeKind::Done, 1)
        ])
    );
    let failed = summary.failed.as_ref().unwrap();
    assert_eq!(
        (failed.job, &failed.outcome),
        (engine::JobId(2), &dead("second")),
        "the first to have had an outcome"
    );
    assert_eq!(summary, &summary_of_log(&shop, rule.id, gone).await);

    testkit::fired(&mut conn, rule.id, 1, &ann, "", run, at)
        .await
        .unwrap();
    assert_eq!(
        shop.engine
            .fired_since(&[rule.id], at - Duration::from_secs(1))
            .await
            .unwrap(),
        [(rule.id, 1)]
    );
}

#[cfg(feature = "testkit")]
#[sqlx::test]
async fn a_held_row_does_not_fire_until_it_is_let_go(pool: PgPool) {
    use magic_automations::testkit;
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    let mut conn = shop.pool.acquire().await.unwrap();
    let ann = [Value::Int(1)];
    testkit::hold(&mut conn, rule.id, &ann).await.unwrap();
    assert!(testkit::holds(&mut conn, rule.id, &ann).await.unwrap());
    shop.owes("Ann", 1).await;
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(fired(&shop.engine.log(run).await.unwrap()), 0, "held");

    testkit::release(&mut conn, rule.id, &ann).await.unwrap();
    shop.clock.advance(Duration::from_secs(60));
    let run = shop.engine.sweep(rule.id).await.unwrap();
    assert_eq!(fired(&shop.engine.log(run).await.unwrap()), 1, "let go");
    let jobs = testkit::jobs_about(&mut conn, &ann).await.unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!((jobs[0].rule, jobs[0].run), (rule.id, run));
    assert!(testkit::jobs_about(&mut conn, &[Value::Int(2)])
        .await
        .unwrap()
        .is_empty());
}

#[cfg(feature = "testkit")]
#[sqlx::test]
async fn aged_jobs_are_due_that_much_sooner_and_a_snapshot_sees_it(pool: PgPool) {
    use magic_automations::testkit;
    let shop = shop(pool).await;
    let rule = active(
        &shop,
        "Overdue",
        Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
            .condition("overdue_days > 0")
            .action(Action::FollowUp {
                after: Interval::hours(2),
                recheck: None,
                then: vec![notify("{{name}} still owes")],
            }),
    )
    .await;
    let mut conn = shop.pool.acquire().await.unwrap();
    assert!(testkit::next_tick(&mut conn, rule.id)
        .await
        .unwrap()
        .is_some());
    assert!(matches!(
        testkit::next_tick(&mut conn, engine::RuleId(i64::MAX)).await,
        Err(Error::UnknownRule(_))
    ));
    shop.owes("Ann", 1).await;
    shop.engine.sweep(rule.id).await.unwrap();
    shop.work().await;
    let before = testkit::snapshot(&mut conn).await.unwrap();
    assert_eq!(before["rules"].as_array().unwrap().len(), 1);
    assert_eq!(before["versions"][0]["version"], 1);
    let ann = [Value::Int(1)];
    let due = testkit::jobs_about(&mut conn, &ann).await.unwrap()[0].run_at;

    testkit::age_jobs(&mut conn, rule.id, Duration::from_secs(3_600))
        .await
        .unwrap();
    let aged = testkit::jobs_about(&mut conn, &ann).await.unwrap()[0].run_at;
    assert_eq!(
        due.duration_since(aged).unwrap(),
        Duration::from_secs(3_600)
    );
    assert_ne!(testkit::snapshot(&mut conn).await.unwrap(), before);
    shop.clock.advance(Duration::from_secs(3_600));
    shop.work().await;
    assert_eq!(
        shop.notices.sorted(),
        ["Ann still owes"],
        "an hour aged and an hour passed: the two hours are up"
    );
}

// A sweep's baseline.

/// The rule `name`, active as it is unless whoever activates it says
/// otherwise: the rows its condition holds of already wait to be recorded.
async fn activated(shop: &Shop, name: &str, definition: Definition) -> engine::Rule {
    let rule = shop
        .engine
        .create("acme", name, definition, Some("ann"))
        .await
        .unwrap();
    shop.engine
        .activate(rule.id, Existing::default())
        .await
        .unwrap();
    rule
}

/// `overdue`, of customers who owe for more than `days`.
fn over(days: i32) -> Definition {
    overdue().condition(format!("overdue_days > {days}"))
}

/// The customers a sweep of `rule`, a minute on, fires for, by their ids.
async fn sweep(shop: &Shop, rule: engine::RuleId) -> Vec<i64> {
    shop.clock.advance(Duration::from_secs(60));
    let run = shop.engine.sweep(rule).await.unwrap();
    let mut fired: Vec<i64> = shop
        .engine
        .log(run)
        .await
        .unwrap()
        .iter()
        .filter(|e| matches!(e.entry, Entry::Fired { .. }))
        .map(|e| match e.key.as_deref() {
            Some([Value::Int(id)]) => *id,
            other => panic!("{other:?}"),
        })
        .collect();
    fired.sort_unstable();
    fired
}

/// What the baseline `run` says it is and recorded: the version it is
/// compared with, how many rows its condition held of, and how it ended.
async fn recorded(shop: &Shop, run: engine::RunId) -> (Option<i32>, u64, RunOutcome) {
    let log = shop.engine.log(run).await.unwrap();
    match &log[..] {
        [engine::LogEntry {
            entry: Entry::Triggered {
                by: Cause::Baseline { since },
            },
            key: None,
            ..
        }, engine::LogEntry {
            entry:
                Entry::Finished {
                    evaluated,
                    not_readable: 0,
                    fired: 0,
                    outcome,
                },
            key: None,
            ..
        }] => (*since, *evaluated, outcome.clone()),
        other => panic!("{other:?}"),
    }
}

/// The one baseline due, recorded: what `recorded` says of it.
async fn baseline(shop: &Shop) -> (Option<i32>, u64, RunOutcome) {
    let runs = shop.engine.take_baselines().await.unwrap();
    assert_eq!(runs.len(), 1, "{runs:?}");
    recorded(shop, runs[0]).await
}

fn rows(rows: u64) -> RunOutcome {
    RunOutcome::Recorded { rows, unread: None }
}

/// The keys held of `rule`.
async fn held_of(pool: &PgPool, rule: engine::RuleId) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT subject FROM magic_automations.holding WHERE rule_id = $1 ORDER BY subject",
    )
    .bind(rule.0)
    .fetch_all(pool)
    .await
    .unwrap()
}

/// What the engine keeps of what `rule` did: its firings, its jobs and the
/// AI's decisions.
async fn did(pool: &PgPool, rule: engine::RuleId) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM magic_automations.fired WHERE rule_id = $1) \
              + (SELECT count(*) FROM magic_automations.jobs WHERE rule_id = $1) \
              + (SELECT count(*) FROM magic_automations.decisions WHERE rule_id = $1)",
    )
    .bind(rule.0)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Reads that wait, once they began, until it opens: those of the rule of
/// its name, or of every rule when it has none.
#[derive(Clone)]
struct Gate {
    only: &'static str,
    began: Arc<AtomicUsize>,
    opened: Arc<tokio::sync::Semaphore>,
}

impl Gate {
    fn of(only: &'static str) -> Gate {
        Gate {
            only,
            began: Arc::default(),
            opened: Arc::new(tokio::sync::Semaphore::new(0)),
        }
    }

    fn count(&self) -> usize {
        self.began.load(Ordering::SeqCst)
    }

    /// Waits until `reads` began.
    async fn began(&self, reads: usize) {
        for _ in 0..250 {
            if self.count() >= reads {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{} of {reads} reads began", self.count());
    }

    fn open(&self) {
        self.opened.add_permits(1_000);
    }
}

#[async_trait]
impl engine::Session for Gate {
    async fn begin(
        &self,
        conn: &mut sqlx::PgConnection,
        rule: &engine::Rule,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("SET LOCAL ROLE automations_reader")
            .execute(conn)
            .await?;
        if self.only.is_empty() || self.only == rule.name {
            self.began.fetch_add(1, Ordering::SeqCst);
            self.opened.acquire().await.unwrap().forget();
        }
        Ok(())
    }
}

/// An engine of the shop whose reads wait for `gate`, and that looks at what
/// is due every `poll` milliseconds.
async fn gated(shop: &Shop, gate: &Gate, poll: u64) -> Engine {
    let clock = shop.clock.clone();
    Engine::builder(
        shop.pool.clone(),
        Facts::new(Catalog::introspect(&shop.pool, ROLE).await.unwrap()),
    )
    .session(gate.clone())
    .clock(move || clock.now())
    .poll(Duration::from_millis(poll))
    .build()
}

/// Waits until the baseline of `rule` is recorded.
async fn settled(shop: &Shop, rule: engine::RuleId) {
    for _ in 0..250 {
        if !shop.engine.rule(rule).await.unwrap().awaits_baseline() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("its baseline was not recorded");
}

/// An engine of the shop whose reads wait for `release`, once they began.
async fn slow(shop: &Shop, release: &Arc<tokio::sync::Notify>) -> Engine {
    let clock = shop.clock.clone();
    Engine::builder(
        shop.pool.clone(),
        Facts::new(Catalog::introspect(&shop.pool, ROLE).await.unwrap()),
    )
    .session(Slow(Arc::clone(release)))
    .shared_facts(shop.shared.clone())
    .clock(move || clock.now())
    .build()
}

/// What a rule's condition holds of as it is activated is recorded, and
/// fires nothing; what enters the state from then on fires, before the first
/// tick too, as does what left it and enters it again.
#[sqlx::test]
async fn a_rule_activated_fires_nothing_for_the_rows_its_condition_held_of_already(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    shop.owes("Bob", 9).await;
    let asking = overdue()
        .ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5))
        .guards(Guards::default().max_per_hour(1));
    let rule = activated(&shop, "Overdue", asking).await;
    assert!(shop.engine.rule(rule.id).await.unwrap().awaits_baseline());
    assert_eq!(baseline(&shop).await, (None, 2, rows(2)));
    assert!(!shop.engine.rule(rule.id).await.unwrap().awaits_baseline());
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[1]", "[2]"]);
    assert_eq!(did(&shop.pool, rule.id).await, 0);
    assert_eq!(shop.oracle.asked(), 0);
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    assert_eq!(shop.engine.take_baseline(rule.id).await.unwrap(), None);

    // The most per hour is still whole: Cid takes it.
    shop.owes("Cid", 1).await;
    assert_eq!(sweep(&shop, rule.id).await, [3], "before the first tick");
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["Cid is overdue"]);

    shop.clock.advance(Duration::from_secs(60 * 60));
    shop.owes("Ann", 0).await;
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
    shop.owes("Ann", 1).await;
    assert_eq!(sweep(&shop, rule.id).await, [1], "she owes again");
}

/// A row is in the state already or not by when the engine reads it, never by
/// a date of its own: what happened a month ago and is told only now fires,
/// and a year of history does not.
#[sqlx::test]
async fn a_row_of_long_ago_that_arrives_late_fires(pool: PgPool) {
    let shop = shop(pool).await;
    sqlx::query(
        "INSERT INTO orders (id, customer_id, total, placed_at) \
         SELECT gen_random_uuid(), 1, 10, timestamptz '2026-12-01Z' - make_interval(days => n) \
           FROM generate_series(1, 365) n",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    let every_minute = Trigger::sweep("every 1m".parse().unwrap());
    let placed = Definition::new("orders", every_minute).action(Action::notify(
        "sales",
        "An order of {{total}}",
        "-",
    ));
    let rule = activated(&shop, "Orders", placed).await;
    assert_eq!(baseline(&shop).await, (None, 365, rows(365)));
    sqlx::query(
        "INSERT INTO orders (id, customer_id, total, placed_at) \
         VALUES (gen_random_uuid(), 1, 77, '2026-11-01Z')",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    shop.clock.advance(Duration::from_secs(60));
    let runs = shop.engine.sweep_due().await.unwrap();
    assert_eq!(runs.len(), 1);
    shop.work().await;
    assert_eq!(shop.notices.titles(), ["An order of 77.0"]);
    assert_eq!(did(&shop.pool, rule.id).await, 2, "a firing and its job");
}

/// No sweep of a rule runs, on its schedule or asked for, until its baseline
/// is recorded; the tick due meanwhile is swept once it is.
#[sqlx::test]
async fn a_rule_is_not_swept_until_its_baseline_is_recorded(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    assert!(matches!(
        shop.engine.sweep(rule.id).await,
        Err(Error::BaselinePending(id)) if id == rule.id
    ));
    assert_eq!(did(&shop.pool, rule.id).await, 0);
    assert!(shop
        .engine
        .rule_runs(rule.id, None, 10)
        .await
        .unwrap()
        .is_empty());

    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    shop.owes("Bob", 1).await;
    let runs = shop.engine.sweep_due().await.unwrap();
    assert_eq!(runs.len(), 1, "the tick missed");
    let log = shop.engine.log(runs[0]).await.unwrap();
    assert_eq!(outcome(&log), (1, 1, RunOutcome::Completed), "Bob alone");
}

/// Whoever activates a rule may ask for what its condition holds of
/// already: it fires, what an earlier activation held included, within its
/// cooldown and its other limits, and nothing is recorded first.
#[sqlx::test]
async fn a_rule_activated_for_what_exists_fires_for_it_within_its_limits(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let limited = overdue().guards(Guards::default().cooldown(Interval::days(7)).max_per_run(1));
    let rule = activated(&shop, "Overdue", limited).await;
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    shop.owes("Cid", 5).await;
    assert_eq!(sweep(&shop, rule.id).await, [3]);

    shop.engine.deactivate(rule.id).await.unwrap();
    shop.owes("Bob", 5).await;
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    assert!(!shop.engine.rule(rule.id).await.unwrap().awaits_baseline());
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    let mut fired = Vec::new();
    for _ in 0..4 {
        let one = sweep(&shop, rule.id).await;
        assert!(one.len() <= 1, "its most per run: {one:?}");
        fired.extend(one);
    }
    fired.sort_unstable();
    assert_eq!(fired, [1, 2], "Cid is within his cooldown");
}

/// Activated again, a rule records what its condition holds of then: what
/// entered the state while it was stopped fires nothing, and what left it
/// is let go. An active one activated again stays as it is.
#[sqlx::test]
async fn a_rule_activated_again_records_what_entered_while_it_was_stopped(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
    shop.engine.deactivate(rule.id).await.unwrap();
    shop.owes("Ann", 0).await;
    shop.owes("Bob", 5).await;
    let activate = |existing| shop.engine.activate(rule.id, existing);
    activate(Existing::Skip).await.unwrap();
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[2]"]);
    shop.owes("Ann", 1).await;
    assert_eq!(sweep(&shop, rule.id).await, [1], "she owes again");

    for existing in [Existing::Skip, Existing::Include] {
        activate(existing).await.unwrap();
        assert!(!shop.engine.rule(rule.id).await.unwrap().awaits_baseline());
        assert_eq!(held_of(&shop.pool, rule.id).await, ["[1]", "[2]"]);
    }
}

/// A sweep that began before its rule was stopped fires nothing more once
/// it is activated again: what it read is not what was recorded.
#[sqlx::test]
async fn a_sweep_from_before_a_pause_fires_nothing_after_it(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    shop.owes("Ann", 5).await;
    let gate = Gate::of("");
    let slow = gated(&shop, &gate, 1_000).await;
    let behind = tokio::spawn(async move { slow.sweep(rule.id).await });
    gate.began(1).await;
    shop.engine.deactivate(rule.id).await.unwrap();
    shop.engine.activate(rule.id, Existing::Skip).await.unwrap();
    assert_eq!(
        baseline(&shop).await,
        (None, 1, rows(1)),
        "it does not wait"
    );
    gate.open();
    let run = behind.await.unwrap().unwrap();
    assert_eq!(
        outcome(&shop.engine.log(run).await.unwrap()),
        (0, 0, RunOutcome::LeaseLost)
    );
    assert_eq!(did(&shop.pool, rule.id).await, 0);
}

/// An active sweep whose condition is widened records the rows only the new
/// one holds of, and fires for those the one before held of already and
/// that waited for the next sweep.
#[sqlx::test]
async fn a_widened_condition_fires_nothing_for_the_rows_only_it_holds_of(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", over(10)).await;
    shop.owes("Cid", 30).await;
    assert_eq!(sweep(&shop, rule.id).await, [3]);
    shop.owes("Ann", 5).await;
    shop.owes("Bob", 20).await;
    shop.engine.edit(rule.id, over(0), None).await.unwrap();
    assert!(matches!(
        shop.engine.sweep(rule.id).await,
        Err(Error::BaselinePending(_))
    ));
    assert_eq!(baseline(&shop).await, (Some(1), 3, rows(1)), "Ann");
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[1]", "[3]"]);
    assert_eq!(sweep(&shop, rule.id).await, [2], "Bob waited for it");

    // Narrowed, it lets go of what it no longer holds of, which fires as it
    // enters the state again.
    shop.engine.edit(rule.id, over(10), None).await.unwrap();
    assert_eq!(baseline(&shop).await, (Some(2), 2, rows(0)));
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[2]", "[3]"]);
    shop.owes("Ann", 11).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
}

/// An edit of anything but the condition records nothing, and what waited
/// for the next sweep fires at it.
#[sqlx::test]
async fn an_edit_that_keeps_the_condition_records_nothing(pool: PgPool) {
    let shop = shop(pool).await;
    let fact = |name: &str, filter: &str| {
        let count = Aggregation::count("orders_by_customer").filter(filter);
        CalculatedFact::new(name, count.into())
    };
    let first = overdue().fact(fact("open", "status == 'open'"));
    let rule = active(&shop, "Overdue", first.clone()).await;
    let mut edits = 0;
    let texts = overdue()
        .fact(fact("open", "status == 'paid'"))
        .action(notify("{{open}}"));
    let mut hourly = on(first.clone(), Trigger::sweep("every 1h".parse().unwrap()));
    hourly.guards = Guards::default().max_per_run(5);
    for definition in [texts, hourly, first] {
        shop.owes("Ann", 0).await;
        assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
        shop.owes("Ann", 5).await;
        shop.engine.edit(rule.id, definition, None).await.unwrap();
        edits += 1;
        let edited = shop.engine.rule(rule.id).await.unwrap();
        assert_eq!(
            (edited.version, edited.awaits_baseline()),
            (1 + edits, false)
        );
        assert!(shop.engine.take_baselines().await.unwrap().is_empty());
        assert_eq!(
            sweep(&shop, rule.id).await,
            [1],
            "version {}",
            edited.version
        );
    }
}

/// Edited again before its baseline is recorded, a condition is compared
/// with the last whose rows are held: back to it, there is none to record.
#[sqlx::test]
async fn an_edit_after_another_is_compared_with_the_condition_what_is_held_is_of(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", over(10)).await;
    let edit = |definition| shop.engine.edit(rule.id, definition, None);
    shop.owes("Ann", 5).await;
    shop.owes("Bob", 15).await;
    edit(over(20)).await.unwrap();
    edit(over(0)).await.unwrap();
    assert_eq!(baseline(&shop).await, (Some(1), 2, rows(1)), "Ann");
    assert_eq!(sweep(&shop, rule.id).await, [2]);

    shop.owes("Cid", 15).await;
    edit(over(10)).await.unwrap();
    edit(over(0)).await.unwrap();
    assert!(!shop.engine.rule(rule.id).await.unwrap().awaits_baseline());
    assert_eq!(sweep(&shop, rule.id).await, [3]);

    // Activated and edited before its baseline is recorded, it records all
    // the condition it has holds of.
    shop.engine.deactivate(rule.id).await.unwrap();
    shop.engine.activate(rule.id, Existing::Skip).await.unwrap();
    edit(over(10)).await.unwrap();
    assert_eq!(baseline(&shop).await, (None, 2, rows(2)));
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[2]", "[3]"]);
}

/// A rule edited to sweep another subject, or to a sweep from another
/// trigger, records every row its condition holds of.
#[sqlx::test]
async fn an_edit_to_a_sweep_or_of_its_subject_records_every_row(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", on(overdue(), Trigger::Manual)).await;
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));

    let districts = Definition::new("districts", Trigger::sweep("daily 09:00".parse().unwrap()))
        .action(Action::notify("sales", "{{name}}", "-"));
    shop.engine.edit(rule.id, districts, None).await.unwrap();
    assert_eq!(
        baseline(&shop).await,
        (None, 2, rows(2)),
        "it has no condition"
    );
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
}

/// A rule of any other trigger, and a sweep that fires at every run, fire
/// for what their condition holds of already, however they are activated,
/// and record nothing.
#[sqlx::test]
async fn only_a_sweep_that_fires_on_entering_has_a_baseline(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    for existing in [Existing::Skip, Existing::Include] {
        let every = Trigger::sweep_every_run("daily 09:00".parse().unwrap());
        let mut rules = Vec::new();
        for (name, definition) in [
            ("Daily", on(overdue(), every)),
            ("Asked", on(overdue(), Trigger::Manual)),
            ("Paid", paid()),
        ] {
            let name = format!("{name} {existing:?}");
            let rule = shop
                .engine
                .create("acme", &name, definition, None)
                .await
                .unwrap();
            shop.engine.activate(rule.id, existing).await.unwrap();
            assert!(!shop.engine.rule(rule.id).await.unwrap().awaits_baseline());
            rules.push(rule.id);
        }
        assert!(shop.engine.take_baselines().await.unwrap().is_empty());
        assert_eq!(sweep(&shop, rules[0]).await, [1]);
        assert_eq!(sweep(&shop, rules[0]).await, [0; 0], "its job has not run");
        shop.work().await;
        assert_eq!(sweep(&shop, rules[0]).await, [1], "at every run");
        shop.work().await;
        let run = shop
            .engine
            .run(rules[1], vec![vec![Value::Int(1)]], "r", None)
            .await
            .unwrap();
        assert_eq!(fired(&shop.engine.log(run).await.unwrap()), 1);
        for rule in rules {
            shop.engine.deactivate(rule).await.unwrap();
        }
    }
}

/// A sweep that fired at every run, edited to fire on entering, fires
/// nothing for what it fired for already — or, never swept since it was
/// activated, for what its condition holds of.
#[sqlx::test]
async fn a_sweep_edited_to_fire_on_entering_knows_what_is_in_the_state(pool: PgPool) {
    let shop = shop(pool).await;
    let every = || {
        on(
            overdue(),
            Trigger::sweep_every_run("daily 09:00".parse().unwrap()),
        )
    };
    shop.owes("Ann", 5).await;
    let included = active(&shop, "Included", every()).await;
    shop.engine
        .edit(included.id, overdue(), None)
        .await
        .unwrap();
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)), "never swept");
    let rule = activated(&shop, "Overdue", every()).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)), "never swept");
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);

    shop.engine.edit(rule.id, every(), None).await.unwrap();
    assert_eq!(sweep(&shop, rule.id).await, [1]);
    shop.work().await;
    shop.owes("Bob", 5).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    assert_eq!(
        sweep(&shop, rule.id).await,
        [2],
        "the same condition: he waited"
    );

    // Its condition edited while it fired at every run, a sweep of it
    // settles what is held.
    let wide = |definition: Definition| definition.condition("overdue_days >= 0");
    shop.work().await;
    shop.engine
        .edit(rule.id, wide(every()), None)
        .await
        .unwrap();
    assert!(!shop.engine.rule(rule.id).await.unwrap().awaits_baseline());
    assert_eq!(sweep(&shop, rule.id).await, [1, 2, 3]);
    shop.engine
        .edit(rule.id, wide(overdue()), None)
        .await
        .unwrap();
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
}

/// A baseline that cannot be read fires nothing and keeps the rule from
/// being swept: tried again later, its reason logged once, until it is
/// recorded.
#[sqlx::test]
async fn a_baseline_that_fails_is_tried_again_and_never_fires(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let sql = |statement: &'static str| sqlx::raw_sql(statement).execute(&shop.pool);
    sql("REVOKE SELECT ON customers FROM automations_reader")
        .await
        .unwrap();
    assert!(shop.engine.take_baselines().await.is_err());
    let runs = shop.engine.rule_runs(rule.id, None, 10).await.unwrap();
    let (since, evaluated, failed) = recorded(&shop, runs[0]).await;
    let RunOutcome::Failed { reason } = &failed else {
        panic!("{failed:?}");
    };
    assert_eq!((since, evaluated), (None, 0));
    assert!(reason.contains("permission denied"), "{reason}");

    // Half a minute on, not before; and the same failure is said once.
    shop.clock.advance(Duration::from_secs(29));
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    shop.clock.advance(Duration::from_secs(1));
    assert!(shop.engine.take_baselines().await.is_err());
    assert_eq!(
        shop.engine.rule_runs(rule.id, None, 10).await.unwrap(),
        runs
    );
    // The next waits twice as long, up to the longest wait of a retry.
    let next: DateTime<Utc> =
        sqlx::query_scalar("SELECT baseline_at FROM magic_automations.rules WHERE id = $1")
            .bind(rule.id.0)
            .fetch_one(&shop.pool)
            .await
            .unwrap();
    let ahead = next - DateTime::<Utc>::from(shop.clock.now());
    assert_eq!(ahead.num_seconds(), 60);
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    assert!(matches!(
        shop.engine.sweep(rule.id).await,
        Err(Error::BaselinePending(_))
    ));

    // Another failure is said too.
    sql("GRANT SELECT ON customers TO automations_reader; \
         ALTER TABLE customers RENAME overdue_days TO days")
    .await
    .unwrap();
    assert!(shop.engine.take_baselines().await.is_err());
    assert_eq!(
        shop.engine
            .rule_runs(rule.id, None, 10)
            .await
            .unwrap()
            .len(),
        2
    );
    sql("ALTER TABLE customers RENAME days TO overdue_days")
        .await
        .unwrap();
    shop.clock.advance(Duration::from_secs(60));
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    assert_eq!(did(&shop.pool, rule.id).await, 0);
    assert_eq!(shop.engine.sweep_due().await.unwrap().len(), 1);
    assert_eq!(did(&shop.pool, rule.id).await, 0, "Ann owed before it");
}

/// Two processes record a baseline once: the one that finds another's under
/// way leaves it, and no sweep runs until it ends.
#[sqlx::test]
async fn two_processes_record_a_baseline_once(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    let first = tokio::spawn(async move { slow.take_baselines().await });
    swept(&shop.pool, rule.id).await;
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    assert_eq!(shop.engine.take_baseline(rule.id).await.unwrap(), None);
    assert!(matches!(
        shop.engine.sweep(rule.id).await,
        Err(Error::BaselinePending(_))
    ));
    release.notify_one();
    let runs = first.await.unwrap().unwrap();
    assert_eq!(recorded(&shop, runs[0]).await, (None, 1, rows(1)));

    // At once, many times over.
    let other = shop.another(shop.pool.clone(), shop.clock.clone()).await;
    for i in 0..10 {
        shop.engine.deactivate(rule.id).await.unwrap();
        shop.engine.activate(rule.id, Existing::Skip).await.unwrap();
        let (one, two) = tokio::join!(shop.engine.take_baselines(), other.take_baselines());
        let runs = [one.unwrap(), two.unwrap()].concat();
        assert_eq!(runs.len(), 1, "round {i}");
    }
    let runs = shop.engine.rule_runs(rule.id, None, 100).await.unwrap();
    assert_eq!(runs.len(), 11, "each logged once");
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
}

/// A process that stops as it records a baseline leaves the rule waiting
/// until its lease runs out: another records it then, and what the first
/// read, should it end after all, is applied by nobody.
#[sqlx::test]
async fn a_baseline_cut_short_is_recorded_once_its_lease_runs_out(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    let first = tokio::spawn(async move { slow.take_baseline(rule.id).await });
    swept(&shop.pool, rule.id).await;
    shop.owes("Ann", 0).await;
    shop.owes("Bob", 5).await;
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
    sqlx::query(
        "UPDATE magic_automations.rules SET sweep_until = clock_timestamp() - interval '1 second'",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    release.notify_one();
    assert_eq!(first.await.unwrap().unwrap(), None);
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[2]"], "not Ann");
    assert_eq!(
        shop.engine
            .rule_runs(rule.id, None, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    shop.owes("Ann", 1).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
}

/// A rule edited, stopped, archived or activated anew as its baseline is
/// read keeps nothing of what was read, and is what the change made it.
#[sqlx::test]
async fn a_baseline_is_not_applied_to_a_rule_that_changed_as_it_was_read(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    shop.owes("Bob", 15).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    for change in ["edit", "deactivate", "archive", "again", "include"] {
        let rule = activated(&shop, change, overdue()).await;
        let reading = tokio::spawn({
            let slow = slow.clone();
            async move { slow.take_baseline(rule.id).await }
        });
        swept(&shop.pool, rule.id).await;
        match change {
            "edit" => drop(shop.engine.edit(rule.id, over(10), None).await.unwrap()),
            "archive" => drop(archive(&shop, rule.id).await.unwrap()),
            "deactivate" => shop.engine.deactivate(rule.id).await.unwrap(),
            again => {
                shop.engine.deactivate(rule.id).await.unwrap();
                let existing = match again {
                    "again" => Existing::Skip,
                    _ => Existing::Include,
                };
                shop.engine.activate(rule.id, existing).await.unwrap();
            }
        }
        release.notify_one();
        assert_eq!(reading.await.unwrap().unwrap(), None, "{change}");
        // One that saw the change before its read did not wait to be released:
        // the next is not to find itself so.
        let _ = tokio::time::timeout(Duration::ZERO, release.notified()).await;
        assert_eq!(held_of(&shop.pool, rule.id).await, [""; 0], "{change}");
        assert!(shop
            .engine
            .rule_log(rule.id, None, 10)
            .await
            .unwrap()
            .is_empty());
        let waits = shop.engine.rule(rule.id).await.unwrap().awaits_baseline();
        assert_eq!(waits, ["edit", "again"].contains(&change), "{change}");
        match change {
            "edit" => assert_eq!(baseline(&shop).await, (None, 1, rows(1)), "Bob"),
            "again" => assert_eq!(baseline(&shop).await, (None, 2, rows(2))),
            "include" => assert_eq!(sweep(&shop, rule.id).await, [1, 2]),
            _ => assert!(shop.engine.take_baselines().await.unwrap().is_empty()),
        }
    }
}

/// A shared fact renamed as a baseline that names it is read is no failure:
/// it is read again as the rule now says.
#[sqlx::test]
async fn a_baseline_read_as_a_shared_fact_is_renamed_is_read_again(pool: PgPool) {
    let shop = shop(pool).await;
    anns_orders(&shop).await;
    shop.shared.keep("acme", vec![spent_7d()]);
    let rule = activated(
        &shop,
        "Spenders",
        on(on_spent(), Trigger::sweep("daily 09:00".parse().unwrap())),
    )
    .await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    let reading = tokio::spawn(async move { slow.take_baseline(rule.id).await });
    swept(&shop.pool, rule.id).await;
    assert_eq!(
        rename_shared(&shop, "spent_7d", "spent_week").await,
        [rule.id]
    );
    release.notify_one();
    assert_eq!(reading.await.unwrap().unwrap(), None);
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
}

/// The rows a condition that no longer reads held of cannot be known: every
/// row the one after it holds of is recorded, and none fires.
#[sqlx::test]
async fn a_condition_whose_last_one_no_longer_reads_records_every_row(pool: PgPool) {
    let shop = shop(pool).await;
    let last = overdue().condition("overdue_days > 0 && email != ''");
    let rule = active(&shop, "Overdue", last).await;
    shop.owes("Ann", 5).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    sqlx::query("ALTER TABLE customers DROP COLUMN email")
        .execute(&shop.pool)
        .await
        .unwrap();
    // Refused by the database, then by the facts there are.
    for _ in 0..2 {
        assert!(shop.engine.take_baseline(rule.id).await.is_err());
        let facts = Facts::new(Catalog::introspect(&shop.pool, ROLE).await.unwrap());
        shop.engine.set_facts(facts);
    }
    let run = shop.engine.take_baseline(rule.id).await.unwrap().unwrap();
    assert_eq!(unread(&shop, run, "email").await, (1, 1));
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
}

/// A rule whose owner is held back waits for its baseline until it runs,
/// nothing of it read; a kill switch keeps none waiting.
#[sqlx::test]
async fn a_held_owners_baseline_waits_and_a_halted_rules_does_not(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    shop.held.hold("acme", true);
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    shop.held.hold("acme", false);
    shop.held.fail("acme", true);
    assert!(shop.engine.take_baselines().await.is_err());
    shop.held.fail("acme", false);
    assert!(shop
        .engine
        .rule_log(rule.id, None, 10)
        .await
        .unwrap()
        .is_empty());

    shop.engine.halt(rule.id).await.unwrap();
    shop.engine.halt_all(true).await.unwrap();
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    shop.engine.halt_all(false).await.unwrap();
    shop.engine.resume(rule.id).await.unwrap();
    shop.owes("Bob", 1).await;
    assert_eq!(sweep(&shop, rule.id).await, [2]);

    // Asked for, as a sweep is, it is recorded whatever the owner's rules do.
    shop.engine.deactivate(rule.id).await.unwrap();
    shop.engine.activate(rule.id, Existing::Skip).await.unwrap();
    shop.held.hold("acme", true);
    let run = shop.engine.take_baseline(rule.id).await.unwrap().unwrap();
    assert_eq!(recorded(&shop, run).await, (None, 2, rows(2)));
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
}

/// A baseline that takes its time does not delay that of a rule activated
/// after it.
#[sqlx::test]
async fn a_slow_baseline_delays_no_other(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let gate = Gate::of("Slow");
    let engine = gated(&shop, &gate, 20).await;
    let slow = activated(&shop, "Slow", overdue()).await;
    let running = engine.start().await.unwrap();
    gate.began(1).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    settled(&shop, rule.id).await;
    let waits = |rule: engine::Rule| rule.awaits_baseline();
    assert!(waits(shop.engine.rule(slow.id).await.unwrap()));
    gate.open();
    settled(&shop, slow.id).await;
    running.stop().await;
}

/// Four baselines are read at once at most, and they leave the application
/// half its pool, however small it is.
#[sqlx::test]
async fn few_baselines_are_read_at_once(pool: PgPool) {
    let mut shop = shop(pool).await;
    let of = shop.pool.connect_options().as_ref().clone();
    for (connections, at_once) in [(20, 4), (4, 2)] {
        for i in 0..5 {
            let name = format!("Rule {i} of {connections}");
            activated(&shop, &name, overdue()).await;
        }
        let pool = sqlx::postgres::PgPoolOptions::new().max_connections(connections);
        shop.pool = pool.connect_with(of.clone()).await.unwrap();
        let gate = Gate::of("");
        let engine = gated(&shop, &gate, 20).await;
        let recording = tokio::spawn(async move { engine.take_baselines().await });
        gate.began(at_once).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(gate.count(), at_once, "of {connections} connections");
        gate.open();
        assert_eq!(recording.await.unwrap().unwrap().len(), 5);
        shop.pool.close().await;
    }
}

/// A baseline that takes longer to read than its lease keeps it: no other
/// process takes the rule from it.
#[sqlx::test]
async fn a_baseline_keeps_its_lease_while_it_is_read(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let gate = Gate::of("Overdue");
    let engine = gated(&shop, &gate, 20).await;
    let reading = tokio::spawn(async move { engine.take_baseline(rule.id).await });
    gate.began(1).await;
    let left = "UPDATE magic_automations.rules \
                SET sweep_until = clock_timestamp() + interval '1 second'";
    sqlx::query(left).execute(&shop.pool).await.unwrap();
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(5 * 60)).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    gate.open();
    let run = reading.await.unwrap().unwrap().expect("it kept the rule");
    assert_eq!(recorded(&shop, run).await, (None, 1, rows(1)));
}

/// A sweep that read its rule before an edit, and takes it only once the
/// edit's baseline was recorded, sweeps it as it is now.
#[sqlx::test]
async fn a_sweep_read_before_an_edit_undoes_nothing_of_its_baseline(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = active(&shop, "Overdue", over(10)).await;
    // Edited, and its baseline recorded, while the sweep waits for its lease.
    let mut tx = shop.pool.begin().await.unwrap();
    shop.engine
        .edit_in(&mut tx, rule.id, overdue(), &[], None)
        .await
        .unwrap();
    sqlx::raw_sql(
        "UPDATE magic_automations.rules SET baseline_at = NULL, holding_of = NULL; \
         INSERT INTO magic_automations.holding (rule_id, subject) SELECT id, '[1]' \
         FROM magic_automations.rules",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    let engine = shop.engine.clone();
    let sweeping = tokio::spawn(async move { engine.sweep(rule.id).await });
    locked(&shop).await;
    tx.commit().await.unwrap();
    let run = sweeping.await.unwrap().unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(
        (log[0].version, outcome(&log).2),
        (2, RunOutcome::Completed)
    );
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[1]"]);
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
}

/// An edit of a text as a sweep reads keeps what the sweep read of who left
/// the state: they fire once they enter it again.
#[sqlx::test]
async fn who_left_the_state_as_a_text_is_edited_fires_once_back(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = active(&shop, "Overdue", overdue()).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
    shop.owes("Ann", 0).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    let sweeping = tokio::spawn(async move { slow.sweep(rule.id).await });
    swept(&shop.pool, rule.id).await;
    let mut told = overdue();
    told.actions = vec![notify("{{name}} owes")];
    shop.engine.edit(rule.id, told, None).await.unwrap();
    release.notify_one();
    sweeping.await.unwrap().unwrap();
    assert_eq!(held_of(&shop.pool, rule.id).await, [""; 0]);
    shop.owes("Ann", 1).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
}

/// A sweep at every run, under way as its rule is edited back to the
/// condition what is held is of, undoes nothing of it.
#[sqlx::test]
async fn a_sweep_of_a_condition_edited_back_undoes_nothing_of_it(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    let every = Trigger::sweep_every_run("daily 09:00".parse().unwrap());
    let narrow = on(over(10), every);
    shop.engine.edit(rule.id, narrow, None).await.unwrap();
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    let sweeping = tokio::spawn(async move { slow.sweep(rule.id).await });
    swept(&shop.pool, rule.id).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    release.notify_one();
    let run = sweeping.await.unwrap().unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log).2, RunOutcome::Superseded);
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    assert_eq!(sweep(&shop, rule.id).await, [0; 0], "Ann owed all along");
}

/// A sweep at every run, under way as a text of its rule is edited, settles
/// what is held for the version after it too.
#[sqlx::test]
async fn a_sweep_under_a_text_edited_settles_what_is_held(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    let every = Trigger::sweep_every_run("daily 09:00".parse().unwrap());
    let narrow = on(over(10), every);
    shop.engine
        .edit(rule.id, narrow.clone(), None)
        .await
        .unwrap();
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    let sweeping = tokio::spawn(async move { slow.sweep(rule.id).await });
    swept(&shop.pool, rule.id).await;
    let told = narrow.action(notify("{{name}} owes"));
    shop.engine.edit(rule.id, told, None).await.unwrap();
    release.notify_one();
    sweeping.await.unwrap().unwrap();
    assert_eq!(held_of(&shop.pool, rule.id).await, [""; 0]);
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    assert_eq!(baseline(&shop).await, (Some(3), 1, rows(1)));
    assert_eq!(sweep(&shop, rule.id).await, [0; 0], "Ann owed all along");
}

/// Who entered the state as a sweep at every run was under way fires, when
/// its rule is edited to fire on entering before that sweep told of them.
#[sqlx::test]
async fn who_entered_as_a_sweep_is_edited_to_fire_on_entering_fires(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let every = Trigger::sweep_every_run("daily 09:00".parse().unwrap());
    let rule = activated(&shop, "Overdue", on(overdue(), every)).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
    shop.work().await;
    shop.owes("Bob", 5).await;
    let release = Arc::new(tokio::sync::Notify::new());
    let slow = slow(&shop, &release).await;
    let sweeping = tokio::spawn(async move { slow.sweep(rule.id).await });
    swept(&shop.pool, rule.id).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    release.notify_one();
    let run = sweeping.await.unwrap().unwrap();
    let log = shop.engine.log(run).await.unwrap();
    assert_eq!(outcome(&log).2, RunOutcome::Superseded);
    assert_eq!(sweep(&shop, rule.id).await, [2]);
}

/// A tick that came due as its rule waited for its baseline runs once it is
/// recorded, though the rule is edited meanwhile.
#[sqlx::test]
async fn a_tick_that_waits_for_a_baseline_outlives_an_edit(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", over(10)).await;
    shop.owes("Bob", 15).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    let capped = overdue().guards(Guards::default().max_per_run(5));
    shop.engine
        .edit(rule.id, capped.clone(), None)
        .await
        .unwrap();
    assert_eq!(baseline(&shop).await, (Some(1), 1, rows(0)));
    let runs = shop.engine.sweep_due().await.unwrap();
    assert_eq!(runs.len(), 1, "yesterday's tick");
    assert_eq!(fired(&shop.engine.log(runs[0]).await.unwrap()), 1);

    // Another schedule has no tick of the one before.
    shop.engine.edit(rule.id, over(1), None).await.unwrap();
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    let later = on(over(1), Trigger::sweep("daily 23:59".parse().unwrap()));
    shop.engine.edit(rule.id, later, None).await.unwrap();
    shop.engine.take_baselines().await.unwrap();
    assert!(shop.engine.sweep_due().await.unwrap().is_empty());
}

/// A session whose statements wait for a lock only as long as it says: the
/// one that sets it.
struct Hurried(&'static str);

#[async_trait]
impl engine::Session for Hurried {
    async fn begin(
        &self,
        conn: &mut sqlx::PgConnection,
        _: &engine::Rule,
    ) -> Result<(), sqlx::Error> {
        for statement in [self.0, "SET LOCAL ROLE automations_reader"] {
            sqlx::query(statement).execute(&mut *conn).await?;
        }
        Ok(())
    }
}

/// [`Hurried`] sessions: a statement of the first fails as too slow, and one
/// of the other for the lock it waits for.
const SLOW: Hurried = Hurried("SET LOCAL statement_timeout = 100");
const LOCKED: Hurried = Hurried("SET LOCAL lock_timeout = 100");

/// A condition that reads the orders, as [`over`] does not: of the customers
/// over `days` overdue who placed none.
fn over_unplaced(days: i32) -> Definition {
    let orders = Aggregation::count("orders_by_customer");
    over(days)
        .fact(CalculatedFact::new("placed", orders.into()))
        .condition(format!("overdue_days > {days} && placed == 0"))
}

/// Locks `table` against every read, until the transaction it answers ends.
async fn lock(shop: &Shop, table: &str) -> sqlx::Transaction<'static, sqlx::Postgres> {
    let mut tx = shop.pool.begin().await.unwrap();
    sqlx::query(&format!("LOCK TABLE {table} IN ACCESS EXCLUSIVE MODE"))
        .execute(&mut *tx)
        .await
        .unwrap();
    tx
}

/// Waits until a statement of a client waits for a lock: the server's own
/// workers may wait for one too.
async fn locked(shop: &Shop) {
    let waits = "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock' \
                   AND backend_type = 'client backend')";
    for _ in 0..250 {
        if sqlx::query_scalar(waits)
            .fetch_one(&shop.pool)
            .await
            .unwrap()
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("no statement waits for a lock");
}

/// An edit of a condition that could not be read in time is not stopped by
/// it: after a few tries its rows are taken for unknown, and every row the
/// new one holds of is recorded.
#[sqlx::test]
async fn a_condition_too_slow_to_read_again_does_not_stop_the_one_after_it(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = active(&shop, "Overdue", over_unplaced(10)).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    let engine = read_by(&shop, shop.pool.clone(), SLOW).await;
    let orders = lock(&shop, "orders").await;
    for wait in [30, 60] {
        assert!(engine.take_baselines().await.is_err());
        assert!(engine.take_baselines().await.unwrap().is_empty());
        shop.clock.advance(Duration::from_secs(wait));
    }
    let runs = engine.take_baselines().await.unwrap();
    assert_eq!(unread(&shop, runs[0], "statement timeout").await, (1, 1));
    orders.rollback().await.unwrap();
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
}

/// The condition before an edit and the one after it are read of one moment:
/// who left the one for the other as they were read waited, and fires.
#[sqlx::test]
async fn who_changed_as_an_edited_condition_is_read_fires(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let few = over_unplaced(0).condition("overdue_days > 0 && overdue_days < 10 && placed == 0");
    let rule = active(&shop, "Overdue", few).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    let orders = lock(&shop, "orders").await;
    let engine = shop.engine.clone();
    let reading = tokio::spawn(async move { engine.take_baseline(rule.id).await });
    locked(&shop).await;
    shop.owes("Ann", 15).await;
    orders.rollback().await.unwrap();
    let run = reading.await.unwrap().unwrap().unwrap();
    assert_eq!(recorded(&shop, run).await, (Some(1), 1, rows(0)));
    assert_eq!(sweep(&shop, rule.id).await, [1]);
}

/// What `recorded` says of `run`, which could not read the condition before
/// for `reason`: the version it is of, and how many rows it recorded.
async fn unread(shop: &Shop, run: engine::RunId, reason: &str) -> (i32, u64) {
    match recorded(shop, run).await {
        (
            Some(since),
            _,
            RunOutcome::Recorded {
                rows,
                unread: Some(why),
            },
        ) if why.contains(reason) => (since, rows),
        other => panic!("{other:?}"),
    }
}

/// Failures of the baseline that are not of the condition before the edit do
/// not count for giving up on it: what waited for the next sweep still fires.
#[sqlx::test]
async fn what_waited_fires_however_often_the_database_failed(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "Overdue", over_unplaced(10)).await;
    shop.owes("Ann", 5).await;
    shop.owes("Bob", 15).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    // The new condition too slow, the one before once, and then the one
    // before behind a lock.
    for (session, table, times) in [
        (SLOW, "customers", 4),
        (SLOW, "orders", 1),
        (LOCKED, "orders", 5),
    ] {
        let engine = read_by(&shop, shop.pool.clone(), session).await;
        let held = lock(&shop, table).await;
        for _ in 0..times {
            assert!(engine.take_baseline(rule.id).await.is_err());
        }
        held.rollback().await.unwrap();
    }
    let engine = &shop.engine;
    let run = engine.take_baseline(rule.id).await.unwrap().unwrap();
    assert_eq!(recorded(&shop, run).await, (Some(1), 2, rows(1)));
    assert_eq!(sweep(&shop, rule.id).await, [2]);
}

/// A read of a rule no longer its own is cut short: it holds neither a place
/// among those read at once nor a connection.
#[sqlx::test]
async fn a_baseline_of_no_more_use_is_cut_short(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let gate = Gate::of("Overdue");
    let engine = gated(&shop, &gate, 20).await;
    let reading = tokio::spawn(async move { engine.take_baseline(rule.id).await });
    gate.began(1).await;
    shop.engine.deactivate(rule.id).await.unwrap();
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(11)).await;
    tokio::time::resume();
    let ended = tokio::time::timeout(Duration::from_secs(5), reading).await;
    assert_eq!(ended.expect("cut short").unwrap().unwrap(), None);
}

/// A session whose reads never end by themselves, in a statement of theirs.
struct Endless;

#[async_trait]
impl engine::Session for Endless {
    async fn begin(
        &self,
        conn: &mut sqlx::PgConnection,
        _: &engine::Rule,
    ) -> Result<(), sqlx::Error> {
        sqlx::query("SELECT pg_sleep(600)")
            .execute(conn)
            .await
            .map(drop)
    }
}

/// How many statements of [`Endless`] run in the database.
async fn running(pool: &PgPool) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity \
         WHERE datname = current_database() AND state = 'active' \
           AND query = 'SELECT pg_sleep(600)'",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Waits until `count` statements of [`Endless`] run in the database.
async fn endless(pool: &PgPool, count: i64) {
    for _ in 0..250 {
        if running(pool).await == count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("not {count} of them");
}

/// An engine of the shop that reads through `pool`, as `session` says.
async fn read_by(shop: &Shop, pool: PgPool, session: impl engine::Session + 'static) -> Engine {
    let clock = shop.clock.clone();
    let facts = Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap());
    Engine::builder(pool, facts)
        .session(session)
        .clock(move || clock.now())
        .build()
}

/// A count nobody waits for any more ends in the database too, though it
/// holds the pool's last connection.
#[sqlx::test]
async fn a_count_nobody_waits_for_leaves_no_statement_running(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = shop.engine.create("acme", "Draft", overdue(), None).await;
    let rule = rule.unwrap().id;
    let of = shop.pool.connect_options().as_ref().clone();
    let one = sqlx::postgres::PgPoolOptions::new().max_connections(1);
    let one = one.connect_with(of).await.unwrap();
    let engine = read_by(&shop, one.clone(), Endless).await;
    let counting = tokio::spawn(async move { engine.count_holding(rule).await });
    endless(&shop.pool, 1).await;
    counting.abort();
    endless(&shop.pool, 0).await;

    // One that ends keeps the pool's connection.
    let backend = "SELECT pg_backend_pid()";
    let before: i32 = sqlx::query_scalar(backend).fetch_one(&one).await.unwrap();
    let engine = read_by(&shop, one.clone(), engine::AsRole(ROLE.into())).await;
    assert_eq!(engine.count_holding(rule).await.unwrap(), 0);
    let after: i32 = sqlx::query_scalar(backend).fetch_one(&one).await.unwrap();
    assert_eq!(after, before);
    one.close().await;
}

/// An engine that stopped left no statement of a baseline running: its
/// process may end right after.
#[sqlx::test]
async fn an_engine_that_stopped_reads_nothing_any_more(pool: PgPool) {
    let shop = shop(pool).await;
    activated(&shop, "Overdue", overdue()).await;
    let engine = read_by(&shop, shop.pool.clone(), Endless).await;
    let started = engine.start().await.unwrap();
    endless(&shop.pool, 1).await;
    started.stop().await;
    assert_eq!(running(&shop.pool).await, 0);
}

/// A baseline cut short leaves no statement running in the database, whose
/// connection the application's pool would wait for; and one that takes too
/// long to read fails as any other, and is tried again.
#[sqlx::test]
async fn a_baseline_cut_short_leaves_no_statement_running(pool: PgPool) {
    let shop = shop(pool).await;
    let engine = read_by(&shop, shop.pool.clone(), Endless).await;
    let pass = |seconds| async move {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(seconds)).await;
        tokio::time::resume();
    };
    let ended = |reading| async {
        let ended = tokio::time::timeout(Duration::from_secs(5), reading).await;
        let ended: Result<_, tokio::task::JoinError> = ended.expect("cut short");
        ended.unwrap()
    };

    let rule = activated(&shop, "Overdue", overdue()).await.id;
    let reading = tokio::spawn({
        let engine = engine.clone();
        async move { engine.take_baseline(rule).await }
    });
    endless(&shop.pool, 1).await;
    shop.engine.deactivate(rule).await.unwrap();
    pass(11).await;
    assert_eq!(ended(reading).await.unwrap(), None);
    endless(&shop.pool, 0).await;

    shop.engine.activate(rule, Existing::Skip).await.unwrap();
    let reading = tokio::spawn(async move { engine.take_baseline(rule).await });
    endless(&shop.pool, 1).await;
    shop.clock.advance(Duration::from_secs(31 * 60));
    pass(31 * 60).await;
    let why = ended(reading).await.unwrap_err().to_string();
    assert!(why.contains("over 30 minutes"), "{why}");
    endless(&shop.pool, 0).await;
    let run = shop.engine.rule_runs(rule, None, 1).await.unwrap()[0];
    let log = shop.engine.log(run).await.unwrap();
    let took = log[1].at.duration_since(log[0].at).unwrap();
    assert_eq!(took, Duration::from_secs(31 * 60), "from its beginning");
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    shop.clock.advance(Duration::from_secs(30));
    assert_eq!(baseline(&shop).await, (None, 0, rows(0)));
}

/// An edit that undoes the one whose baseline is being read is swept at once.
#[sqlx::test]
async fn an_edit_undone_as_its_baseline_is_read_is_swept_at_once(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    shop.owes("Bob", 15).await;
    let rule = active(&shop, "Overdue", over(10)).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    let gate = Gate::of("Overdue");
    let engine = gated(&shop, &gate, 20).await;
    let reading = tokio::spawn(async move { engine.take_baseline(rule.id).await });
    gate.began(1).await;
    shop.engine.edit(rule.id, over(10), None).await.unwrap();
    assert_eq!(sweep(&shop, rule.id).await, [2]);
    gate.open();
    assert_eq!(reading.await.unwrap().unwrap(), None);
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[2]"]);
}

/// A baseline that fails the same way each time is said once, a panic of the
/// session it is read in among them.
#[sqlx::test]
async fn a_baseline_that_panics_each_time_is_listed_once(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let always = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let engine = read_by(&shop, shop.pool.clone(), Panics(always.clone())).await;
    for _ in 0..3 {
        always.store(true, Ordering::SeqCst);
        let failed = engine.take_baseline(rule.id).await.unwrap_err();
        assert!(failed.to_string().contains("it panicked"));
    }
    let runs = shop.engine.rule_runs(rule.id, None, 10).await.unwrap();
    assert_eq!(runs.len(), 1);
}

/// A baseline another process failed since this one listed it waits as long
/// as any that failed.
#[sqlx::test]
async fn a_baseline_failed_elsewhere_waits_its_turn(pool: PgPool) {
    let shop = shop(pool).await;
    for i in 0..2 {
        activated(&shop, &format!("Rule {i}"), overdue()).await;
    }
    let last = activated(&shop, "Last", overdue()).await;
    let gate = Gate::of("");
    let engine = gated(&shop, &gate, 60_000).await;
    let recording = tokio::spawn(async move { engine.take_baselines().await });
    gate.began(2).await;
    let sql = |statement: &'static str| sqlx::raw_sql(statement).execute(&shop.pool);
    sql("REVOKE SELECT ON customers FROM automations_reader")
        .await
        .unwrap();
    assert!(shop.engine.take_baseline(last.id).await.is_err());
    sql("GRANT SELECT ON customers TO automations_reader")
        .await
        .unwrap();
    gate.open();
    assert_eq!(recording.await.unwrap().unwrap().len(), 2);
    assert!(shop.engine.rule(last.id).await.unwrap().awaits_baseline());
    shop.clock.advance(Duration::from_secs(30));
    assert_eq!(baseline(&shop).await, (None, 0, rows(0)));
}

/// An engine that stops does not wait for the rows a baseline reads, and
/// leaves it to the next.
#[sqlx::test]
async fn an_engine_that_stops_leaves_its_baselines_to_the_next(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let gate = Gate::of("Overdue");
    let running = gated(&shop, &gate, 20).await.start().await.unwrap();
    gate.began(1).await;
    tokio::time::timeout(Duration::from_secs(5), running.stop())
        .await
        .expect("it stops");
    assert_eq!(baseline(&shop).await, (None, 1, rows(1)));
    let runs = shop.engine.rule_runs(rule.id, None, 10).await.unwrap();
    assert_eq!(runs.len(), 1, "no failure of it");
}

/// A read that fails for a rule archived meanwhile is no failure of it.
#[sqlx::test]
async fn a_baseline_that_fails_as_its_rule_is_archived_is_none(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let gate = Gate::of("Overdue");
    let engine = gated(&shop, &gate, 20).await;
    let reading = tokio::spawn(async move { engine.take_baseline(rule.id).await });
    gate.began(1).await;
    archive(&shop, rule.id).await.unwrap();
    sqlx::query("REVOKE SELECT ON customers FROM automations_reader")
        .execute(&shop.pool)
        .await
        .unwrap();
    gate.open();
    assert_eq!(reading.await.unwrap().unwrap(), None);
    let runs = shop.engine.rule_runs(rule.id, None, 10).await.unwrap();
    assert!(runs.is_empty());
}

/// A running engine records a baseline by itself, whatever its schedule and
/// however long another rule's sweep takes.
#[sqlx::test]
async fn a_running_engine_records_a_baseline_without_waiting_for_a_tick_or_a_sweep(pool: PgPool) {
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    let slow = active(
        &shop,
        "Slow",
        overdue().ask(AiCondition::new("Will {{name}} pay?", ["name"], 0.5)),
    )
    .await;
    shop.clock.advance(Duration::from_secs(24 * 60 * 60));
    *shop.oracle.delay.lock().unwrap() = Duration::from_secs(6);
    let running = shop.engine.start().await.unwrap();
    swept(&shop.pool, slow.id).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let mut waits = true;
    for _ in 0..200 {
        waits = shop.engine.rule(rule.id).await.unwrap().awaits_baseline();
        if !waits {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!waits, "recorded within its next pass");
    let still: bool = sqlx::query_scalar(
        "SELECT sweep_run IS NOT NULL FROM magic_automations.rules WHERE id = $1",
    )
    .bind(slow.id.0)
    .fetch_one(&shop.pool)
    .await
    .unwrap();
    assert!(still, "the other rule's sweep still runs");
    running.stop().await;
    assert_eq!(held_of(&shop.pool, rule.id).await, ["[1]"]);
}

/// A baseline is among its rule's runs, read as any other, and pruned with
/// them.
#[sqlx::test]
async fn a_baseline_is_listed_among_its_rules_runs(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    let recorded = shop
        .engine
        .take_baseline(rule.id)
        .await
        .unwrap()
        .expect("a baseline");
    shop.owes("Ann", 5).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
    assert_eq!(sweep(&shop, rule.id).await, [0; 0]);
    let runs = shop.engine.rule_runs(rule.id, None, 10).await.unwrap();
    assert_eq!((runs.len(), runs[1]), (2, recorded), "of no row too");
    let first = shop.engine.rule_runs(rule.id, None, 1).await.unwrap();
    let next = shop.engine.rule_runs(rule.id, Some(first[0]), 1).await;
    assert_eq!(next.unwrap(), [recorded]);

    let summary = &shop
        .engine
        .run_summaries(rule.id, &[recorded])
        .await
        .unwrap()[0];
    assert_eq!(summary.cause, Some(Cause::Baseline { since: None }));
    assert_eq!(summary.outcome, Some(rows(0)));
    assert_eq!(summary, &summary_of_log(&shop, rule.id, recorded).await);
    let view = engine::RunView::of(&shop.engine.log(recorded).await.unwrap()).unwrap();
    assert_eq!((view.cause, view.rows.len()), (summary.cause.clone(), 0));

    let now = shop.clock.now();
    shop.engine
        .prune(now + Duration::from_secs(1))
        .await
        .unwrap();
    assert!(shop
        .engine
        .rule_runs(rule.id, None, 10)
        .await
        .unwrap()
        .is_empty());
}

/// Why a rule waits for its baseline stays listed for as long as it does,
/// whatever is pruned.
#[sqlx::test]
async fn why_a_baseline_waits_is_listed_again_once_pruned(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = activated(&shop, "Overdue", overdue()).await;
    sqlx::query("REVOKE SELECT ON customers FROM automations_reader")
        .execute(&shop.pool)
        .await
        .unwrap();
    let listed = || async {
        assert!(shop.engine.take_baseline(rule.id).await.is_err());
        let runs = shop.engine.rule_runs(rule.id, None, 10).await;
        runs.unwrap().len()
    };
    assert_eq!((listed().await, listed().await), (1, 1), "once");
    let later = shop.clock.now() + Duration::from_secs(1);
    shop.engine.prune(later).await.unwrap();
    assert_eq!((listed().await, listed().await), (1, 1), "said again");
}

/// How many rows a condition holds of now, before its rule is activated: as
/// many as its first sweep would fire for, read as its session reads.
#[sqlx::test]
async fn the_rows_a_condition_holds_of_are_counted_as_a_sweep_reads_them(pool: PgPool) {
    let shop = shop(pool).await;
    sqlx::raw_sql(
        "ALTER TABLE customers ENABLE ROW LEVEL SECURITY; \
         CREATE POLICY north ON customers TO automations_reader USING (district_id = 1);",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    for name in ["Ann", "Bob", "Cid"] {
        shop.owes(name, 5).await;
    }
    let orders = Aggregation::count("orders_by_customer");
    let definition = overdue()
        .fact(CalculatedFact::new("placed", orders.into()))
        .condition("overdue_days > 0 && placed == 0 && name.startsWith('A')");
    let rule = shop
        .engine
        .create("acme", "Overdue", definition.clone(), None)
        .await
        .unwrap();
    assert_eq!(shop.engine.count_holding(rule.id).await.unwrap(), 1);
    let north = definition.condition("overdue_days > 0 && placed == 0");
    shop.engine.edit(rule.id, north, None).await.unwrap();
    assert_eq!(shop.engine.count_holding(rule.id).await.unwrap(), 2);
    assert_eq!(held_of(&shop.pool, rule.id).await, [""; 0]);
    shop.engine
        .activate(rule.id, Existing::Include)
        .await
        .unwrap();
    assert_eq!(sweep(&shop, rule.id).await, [1, 2], "not Cid, of the South");
    let mut every = on(overdue(), Trigger::Manual);
    every.condition = None;
    shop.engine.edit(rule.id, every, None).await.unwrap();
    assert_eq!(shop.engine.count_holding(rule.id).await.unwrap(), 2);
    assert!(matches!(
        shop.engine.count_holding(engine::RuleId(99)).await,
        Err(Error::UnknownRule(_))
    ));
}

/// A backtest of a sweep that fires on entering is of one activated as its
/// period starts: where the past is known, what its condition held of then
/// fires nothing until it enters the state again; where it is not, the
/// first moment fires for all of it, and the test says it was read as now.
#[sqlx::test]
async fn a_backtest_begins_with_what_its_condition_held_of_already(pool: PgPool) {
    let shop = shop(pool.clone()).await;
    sqlx::raw_sql(
        "INSERT INTO customers_history (id, district_id, name, created_at, tags, overdue_days, valid_from)
         SELECT id, district_id, name, created_at, tags, d, v FROM customers,
             (VALUES (4, timestamptz '2026-10-01 10:00Z'), (0, '2026-11-09 10:00Z'),
                     (3, '2026-11-20 10:00Z')) AS c (d, v)
         WHERE name = 'Bob';",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    shop.owes("Bob", 3).await;
    let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap().into();
    let days = |test: &engine::Backtest| -> Vec<u32> {
        let at = test.firings.iter();
        at.map(|f| DateTime::<Utc>::from(f.at).day()).collect()
    };
    let rule = activated(&shop, "Overdue", overdue()).await;
    let test = shop.engine.backtest(rule.id, from, to).await.unwrap();
    assert_eq!((test.as_of, test.moments), (true, 30));
    assert_eq!(days(&test), [21], "he owed as it began");

    let bare = Engine::builder(
        pool.clone(),
        Facts::new(Catalog::introspect(&pool, ROLE).await.unwrap()),
    )
    .build();
    let test = bare.backtest(rule.id, from, to).await.unwrap();
    assert_eq!((test.as_of, days(&test)), (false, vec![1]));
}

/// A sweep that fires at every run knows every row in the state, those its
/// limits kept it from firing for too: edited to fire on entering, it fires
/// for none of them.
#[sqlx::test]
async fn a_sweep_of_every_run_cut_by_its_limits_knows_what_is_in_the_state(pool: PgPool) {
    let shop = shop(pool).await;
    for name in ["Ann", "Bob"] {
        shop.owes(name, 5).await;
    }
    let every = Trigger::sweep_every_run("daily 09:00".parse().unwrap());
    let one = Guards::default().max_per_run(1);
    let rule = activated(&shop, "Overdue", on(overdue(), every).guards(one)).await;
    assert_eq!(sweep(&shop, rule.id).await, [1]);
    shop.owes("Cid", 5).await;
    shop.engine.edit(rule.id, overdue(), None).await.unwrap();
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    assert_eq!(sweep(&shop, rule.id).await, [3], "he alone entered it");
}

/// A rule active before the schema's version 8 goes on as it was: nothing
/// of it is recorded, what it held fires nothing, and what waited fires.
#[sqlx::test(migrations = false)]
async fn a_rule_active_before_version_8_goes_on_as_it_was(pool: PgPool) {
    let mut tx = pool.begin().await.unwrap();
    for step in 1..=7 {
        sqlx::raw_sql(&engine::migration(step).unwrap())
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let insert = "WITH r AS (INSERT INTO magic_automations.rules \
                      (owner, name, version, active, activated_at, next_tick, created_at) \
                      VALUES ('acme', $1, 1, true, now(), '2026-12-01 09:00Z', now()) \
                      RETURNING id) \
                  INSERT INTO magic_automations.versions \
                      (rule_id, version, definition, trigger, created_at) \
                  SELECT id, 1, $2, 'sweep', now() FROM r";
    let every = Trigger::sweep_every_run("daily 09:00".parse().unwrap());
    let every = on(overdue(), every);
    for (name, definition) in [
        ("Overdue", overdue()),
        ("Daily", every.clone()),
        ("Edited", every),
    ] {
        sqlx::query(insert)
            .bind(name)
            .bind(json!(definition))
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO magic_automations.holding (rule_id, subject) VALUES (1, '[1]'); \
         INSERT INTO magic_automations.unread (rule_id, version, run, at) \
         VALUES (1, 1, 5, '2026-12-01Z')",
    )
    .execute(&pool)
    .await
    .unwrap();
    // The shop installs the engine, which brings the schema to this build's.
    let shop = shop(pool).await;
    shop.owes("Ann", 5).await;
    shop.owes("Bob", 5).await;
    let rule = shop.engine.rule(engine::RuleId(1)).await.unwrap();
    assert!(rule.active && !rule.awaits_baseline());
    assert!(shop.engine.take_baselines().await.unwrap().is_empty());
    // What a rule that fires at every run held was not every row in the
    // state: edited to fire on entering before it is swept, it fires for
    // none of them.
    let edited = engine::RuleId(3);
    shop.engine.edit(edited, overdue(), None).await.unwrap();
    assert_eq!(baseline(&shop).await, (None, 2, rows(2)));
    assert_eq!(sweep(&shop, edited).await, [0; 0]);
    let runs = shop.engine.sweep_due().await.unwrap();
    assert_eq!(runs.len(), 2);
    let mut told = Vec::new();
    for run in &runs {
        told.push(outcome(&shop.engine.log(*run).await.unwrap()).1);
    }
    told.sort_unstable();
    assert_eq!(told, [1, 2], "Bob alone, and both at every run");
    let listed = shop.engine.rule_runs(rule.id, None, 10).await.unwrap();
    assert!(listed.contains(&engine::RunId(5)), "still listed");

    // Edited, its condition is compared with the one it had.
    shop.owes("Cid", 5).await;
    let wide = overdue().condition("overdue_days >= 5");
    shop.engine.edit(rule.id, wide, None).await.unwrap();
    assert_eq!(baseline(&shop).await, (Some(1), 3, rows(0)));
    assert_eq!(sweep(&shop, rule.id).await, [3]);
}
