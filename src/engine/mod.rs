//! The engine: rules kept as data, run when an event comes, when a sweep
//! finds their condition become true, or when asked; their conditions
//! checked against the [`Facts`], the AI asked only of the rows the
//! condition holds of, guards applied, and their actions run as durable
//! jobs — retried, set aside when they fail for good, never run twice for
//! one firing — every run written to a log.
//!
//! The engine's tables are in the schema `magic_automations`: [`install`]
//! makes them, or a migration of the application runs [`migration`].
//! Everything the engine cannot know comes from the application through a
//! trait: how a rule reads ([`Session`]), the AI ([`Ai`]), its writes
//! ([`ActionExecutor`]), its notices ([`Notifier`]), its documents
//! ([`Documents`]), its owners' channels ([`Channels`], over
//! [`magic_channels`]), how a text writes a number or a moment for them
//! ([`Formatter`]), the facts its owners share among their rules
//! ([`SharedFacts`]), the facts each owner declares of its own
//! ([`OwnerFacts`]), which owners' rules run now ([`Owners`]) and its past
//! ([`History`]).
//!
//! ```no_run
//! use magic_automations::engine::{self, Action, Definition, Engine, Existing, Trigger};
//! use magic_automations::{Catalog, Facts};
//!
//! # async fn run(pool: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
//! engine::install(&pool).await?;
//! let facts = Facts::new(Catalog::introspect(&pool, "automations_reader").await?);
//! let engine = Engine::builder(pool, facts).build();
//!
//! let rule = engine
//!     .create(
//!         "acme",
//!         "Big orders",
//!         Definition::new("orders", Trigger::Event { types: vec!["order.placed.v1".into()], key: Default::default() })
//!             .condition("total > 1000.0")
//!             .action(Action::notify("sales", "A big order", "Order {{id}}: {{total}}")),
//!         Some("ann"),
//!     )
//!     .await?;
//! engine.activate(rule.id, Existing::Skip).await?;
//!
//! let running = engine.start().await?;
//! // … events handed to `engine.handle`, or the `jetstream` feature's listener …
//! running.stop().await;
//! # Ok(())
//! # }
//! ```

mod backtest;
mod baseline;
pub(crate) mod check;
mod definition;
mod delivery;
pub(crate) mod describe;
mod hooks;
pub(crate) mod interval;
#[cfg(feature = "jetstream")]
pub mod jetstream;
pub(crate) mod jobs;
mod lease;
pub(crate) mod log;
mod notes;
mod plan;
mod reading;
mod rules;
mod run;
mod schema;
mod template;
mod time;
mod turns;
mod uses;
mod view;
mod walk;

#[cfg(test)]
pub(crate) mod contract_tests;

pub use backtest::{Backtest, Explain, Firing, PlanSummary};
pub use baseline::Existing;
pub use check::{Invalid, InvalidCode, Unlisted, UnlistedKind, LONGEST_NAME};
pub use definition::{
    Action, AiCondition, Block, CalculatedFact, Channel, Content, Definition, EventKey, Guards,
    NoticeContent, OwnerFact, QuietHours, Row, Saving, Schedule, ScheduleError, SharedFact,
    SweepFires, TimeOfDay, TimeOfDayError, Trigger, Variable, Weekday, Weekdays,
};
pub use delivery::Delivery;
pub use describe::{
    DraftDefinition, Drafted, EventType, MessageTemplate, Method, Missing, MissingKind, Named,
    Operation, OwnerAt, Vocabulary,
};
pub use hooks::{
    ActionExecutor, Ai, AsRole, Channels, Cost, Decision, Document, DocumentRequest, Documents,
    DraftReply, DraftRequest, Execution, Failure, Formatter, Formatting, Grouped, History, Neutral,
    Notice, Notifier, Origin, OwnerFacts, Owners, PatternError, Question, Reply, Session,
    SharedFacts,
};
pub use interval::{Interval, IntervalError};
pub use jobs::{Job, JobState, Waiting, WaitingApproval};
pub use log::{
    CancelCause, Cause, Entry, Guard, LogCursor, LogCursorError, LogEntry, Outcome, OutcomeKind,
    RunOutcome,
};
pub use schema::{install, migration, SCHEMA_VERSION};
pub use template::Format;
pub use view::{
    AiView, DeliveryView, FiredView, JobMoment, JobSummary, JobView, RowView, RunJobs, RunSummary,
    RunView,
};

use crate::value::rfc3339 as moment;
use crate::{Facts, Listing, Thresholds};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::fmt;
use std::ops::RangeInclusive;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// A rule's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(transparent)]
pub struct RuleId(pub i64);

/// A job's id: one action of one firing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(transparent)]
pub struct JobId(pub i64);

/// A run's id: one trigger of one rule, and the log of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(transparent)]
pub struct RunId(pub i64);

impl fmt::Display for RuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for RunId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// A rule as it is now: its current version's definition, and its
/// switches. Serialized for a front end, its moment in RFC 3339.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Rule {
    /// Its id.
    pub id: RuleId,
    /// Whose it is, as the application names them: a tenant, an account.
    /// No two live rules of one owner have one name: an archived rule's
    /// name is free.
    pub owner: String,
    /// Its name.
    pub name: String,
    /// Its current version, from 1.
    pub version: i32,
    /// What the current version says.
    pub definition: Definition,
    /// Whether its triggers run it.
    pub active: bool,
    /// Whether its kill switch is on: nothing fires and none of its jobs
    /// runs until it is off.
    pub halted: bool,
    /// When it was created.
    #[serde(with = "moment")]
    #[cfg_attr(test, ts(type = "string"))]
    pub created_at: SystemTime,
    /// When it was archived ([`Engine::archive_in`]); none for a live rule.
    /// An archived rule is inactive, and nothing runs it until it is
    /// restored and activated again.
    #[serde(serialize_with = "moment::optional")]
    #[cfg_attr(test, ts(type = "string | null"))]
    pub archived_at: Option<SystemTime>,
    /// Who archived it, if the application said.
    pub archived_by: Option<String>,
    /// How many times a shared fact it names was renamed: a run that read
    /// the definition before one fires nothing more.
    #[serde(skip)]
    #[cfg_attr(test, ts(skip))]
    pub(crate) renames: i32,
    /// The version whose condition what is kept as held holds of, when it
    /// is not this one's; 0 for none.
    #[serde(skip)]
    #[cfg_attr(test, ts(skip))]
    pub(crate) holding_of: Option<i32>,
    /// Whether its baseline is to be recorded.
    #[serde(skip)]
    #[cfg_attr(test, ts(skip))]
    pub(crate) baseline: bool,
}

impl Rule {
    /// Whether it is archived.
    pub fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }

    /// Whether the rows its condition held of already, when it was
    /// activated or its condition edited, are not recorded yet: no sweep of
    /// it runs until they are ([`Engine::take_baseline`]).
    pub fn awaits_baseline(&self) -> bool {
        self.baseline
    }
}

/// Which of an owner's rules [`Engine::rules`] reads.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RuleStatus {
    /// Those not archived, active or not.
    #[default]
    Live,
    /// The archived.
    Archived,
}

/// One version of a rule, as it was saved, with the shared facts renamed
/// in it since ([`Version::renamed`]). Serialized for a front end, its
/// moment in RFC 3339.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Version {
    /// The rule.
    pub rule: RuleId,
    /// The version, from 1.
    pub version: i32,
    /// What it says.
    pub definition: Definition,
    /// Who saved it, if the application said.
    pub created_by: Option<String>,
    /// When.
    #[serde(with = "moment")]
    #[cfg_attr(test, ts(type = "string"))]
    pub created_at: SystemTime,
    /// The shared facts renamed in it since it was saved
    /// ([`Engine::rename_shared_in`]), in order: what it says names them so.
    pub renamed: Vec<Renamed>,
}

/// A shared fact renamed in a version of a rule
/// ([`Engine::rename_shared_in`]): the version keeps its number, its jobs
/// and all that is tied to it, and what it says names the fact anew.
/// Serialized for a front end, its moment in RFC 3339.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Renamed {
    /// The subject the shared fact is of.
    pub subject: String,
    /// Its name before.
    pub from: String,
    /// Its name since.
    pub to: String,
    /// Who renamed it, if the application said.
    pub by: Option<String>,
    /// When.
    #[serde(with = "moment")]
    #[cfg_attr(test, ts(type = "string"))]
    pub at: SystemTime,
}

/// An event, as an [event rule](Trigger::Event) takes it: whose it is, a
/// CloudEvent's id, type, subject and time, and its body.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Event {
    /// Whose it is, as [`Rule::owner`] names them: only that owner's rules
    /// take it ([`Engine::handle`], [`Engine::backtest`]). An event has an
    /// owner, so none is handed to every owner's rules; one whose owner has
    /// no rule of its type runs nothing.
    pub owner: String,
    /// Its id: the same however often it is delivered, so a rule fires once
    /// for it.
    pub id: String,
    /// Its type, as `order.placed.v1`.
    pub ty: String,
    /// Its subject, if it has one.
    pub subject: Option<String>,
    /// When it happened, if it says.
    pub time: Option<SystemTime>,
    /// Its body.
    pub body: serde_json::Value,
}

impl Event {
    /// `owner`'s event `id` of type `ty`, saying `body`.
    pub fn new(
        owner: impl Into<String>,
        id: impl Into<String>,
        ty: impl Into<String>,
        body: serde_json::Value,
    ) -> Self {
        Event {
            owner: owner.into(),
            id: id.into(),
            ty: ty.into(),
            subject: None,
            time: None,
            body,
        }
    }

    /// With its subject.
    #[must_use]
    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// With its time.
    #[must_use]
    pub fn time(mut self, time: SystemTime) -> Self {
        self.time = Some(time);
        self
    }
}

/// Why the engine could not do what it was asked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The database refused, or could not be reached.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// A rule's facts could not be read.
    #[error("facts: {0}")]
    Facts(#[from] crate::Error),
    /// A rule is not one the engine can run.
    #[error("invalid rule: {0}")]
    Invalid(#[from] Invalid),
    /// The engine's schema is missing, or not this build's.
    #[error("{0}")]
    Schema(String),
    /// No rule has this id.
    #[error("no rule has the id {0}")]
    UnknownRule(RuleId),
    /// The rule is not active: it runs only once activated.
    #[error("rule {0} is not active")]
    Inactive(RuleId),
    /// The rule is archived: it is restored ([`Engine::restore_in`]) before
    /// it is activated, run, edited or archived again.
    #[error("rule {0} is archived")]
    Archived(RuleId),
    /// The rule is not archived: only an archived rule is restored.
    #[error("rule {0} is not archived")]
    NotArchived(RuleId),
    /// Another sweep of the rule runs: one sweep of a rule runs at a time.
    #[error("a sweep of rule {0} runs already")]
    Sweeping(RuleId),
    /// The rows the rule's condition held of already, when it was
    /// activated or its condition edited, are not recorded yet
    /// ([`Engine::take_baseline`]): it is swept once they are.
    #[error("rule {0} is not swept until the rows its condition held of already are recorded")]
    BaselinePending(RuleId),
    /// The owner has a live rule of that name already.
    #[error("`{owner}` has a rule named `{name}` already")]
    NameTaken {
        /// The owner.
        owner: String,
        /// The name.
        name: String,
    },
    /// No job has this id, or it is not in the state the request needs —
    /// an approval answered already, a retry of a job that is not dead.
    #[error("job {0} is not one that can be {1}")]
    Job(JobId, &'static str),
    /// Something the application does for the engine failed while a run
    /// read: the AI, say. What a run that failed so is handed again for
    /// does not fire twice.
    #[error("{0}")]
    Failure(Failure),
    /// A backtest's period cannot be tested.
    #[error("{0}")]
    Period(String),
    /// An event rule is tested against the events a [`History`] has, and
    /// the engine was built without one.
    #[error(
        "an event rule is tested against the past events of a history, and the engine has none"
    )]
    NoHistory,
    /// The message broker refused, or could not be reached.
    #[error("broker: {0}")]
    Broker(String),
    /// A description cannot be drafted from: empty, or too long.
    #[error("description: {0}")]
    Description(String),
    /// A shared fact cannot be renamed: a rule that names it would not
    /// check renamed — its own fact has the new name, or it no longer
    /// checks for another reason, which `invalid` says.
    #[error("rule {rule} keeps the shared fact from being renamed: {invalid}")]
    Renaming {
        /// The rule.
        rule: RuleId,
        /// What is wrong with it, renamed.
        invalid: Invalid,
    },
}

/// The engine. Cheap to clone: every clone is the same engine.
#[derive(Clone)]
pub struct Engine(Arc<Inner>);

impl fmt::Debug for Engine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Engine").finish_non_exhaustive()
    }
}

/// The clock the engine reads every moment from.
type Clock = dyn Fn() -> SystemTime + Send + Sync;

struct Inner {
    pool: PgPool,
    facts: RwLock<Arc<Facts>>,
    session: Arc<dyn Session>,
    ai: Option<Arc<dyn Ai>>,
    executor: Option<Arc<dyn ActionExecutor>>,
    notifier: Option<Arc<dyn Notifier>>,
    documents: Option<Arc<dyn Documents>>,
    channels: Arc<dyn Channels>,
    formatter: Arc<dyn Formatter>,
    history: Option<Arc<dyn History>>,
    shared: Option<Arc<dyn SharedFacts>>,
    owned: Option<Arc<dyn OwnerFacts>>,
    owners: Option<Arc<dyn Owners>>,
    clock: Arc<Clock>,
    events: Vec<EventType>,
    settings: Settings,
    /// Whose page its sweeps and baselines read next.
    turns: turns::Turns,
    /// Whose rows are read next of those an event, a request or a job names.
    named: turns::Turns,
    /// When it last did what it does now and then.
    beats: notes::Beats,
}

/// How the engine runs.
#[derive(Debug, Clone)]
struct Settings {
    poll: Duration,
    batch: i64,
    lease: Duration,
    attempts: i32,
    first_retry: Duration,
    longest_retry: Duration,
    most_moments: usize,
    most_backtest_rows: u64,
    thresholds: Thresholds,
    review_every: Option<Duration>,
    revision: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            poll: Duration::from_secs(1),
            batch: 16,
            lease: Duration::from_secs(10 * 60),
            attempts: 5,
            first_retry: Duration::from_secs(30),
            longest_retry: Duration::from_secs(60 * 60),
            most_moments: 10_000,
            most_backtest_rows: 500_000,
            thresholds: Thresholds::ANY,
            review_every: None,
            revision: None,
        }
    }
}

/// No owner has a channel: every message fails for good, saying so.
struct NoChannels;

impl Channels for NoChannels {}

/// What an [`Engine`] is built with: its pool and facts, and whatever of
/// the application it needs.
pub struct Builder {
    pool: PgPool,
    facts: Facts,
    session: Option<Arc<dyn Session>>,
    ai: Option<Arc<dyn Ai>>,
    executor: Option<Arc<dyn ActionExecutor>>,
    notifier: Option<Arc<dyn Notifier>>,
    documents: Option<Arc<dyn Documents>>,
    channels: Option<Arc<dyn Channels>>,
    formatter: Option<Arc<dyn Formatter>>,
    history: Option<Arc<dyn History>>,
    shared: Option<Arc<dyn SharedFacts>>,
    owned: Option<Arc<dyn OwnerFacts>>,
    owners: Option<Arc<dyn Owners>>,
    clock: Option<Arc<Clock>>,
    events: Vec<EventType>,
    settings: Settings,
}

impl fmt::Debug for Builder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Builder").finish_non_exhaustive()
    }
}

impl Engine {
    /// An engine writing its tables through `pool` and checking rules
    /// against `facts`. Every rule reads as the catalogue's role unless
    /// [`Builder::session`] says otherwise; an action whose collaborator is
    /// not given fails for good, saying so.
    pub fn builder(pool: PgPool, facts: Facts) -> Builder {
        Builder {
            pool,
            facts,
            session: None,
            ai: None,
            executor: None,
            notifier: None,
            documents: None,
            channels: None,
            formatter: None,
            history: None,
            shared: None,
            owned: None,
            owners: None,
            clock: None,
            events: Vec::new(),
            settings: Settings::default(),
        }
    }

    /// The event types the application registered ([`Builder::event`]).
    pub fn events(&self) -> &[EventType] {
        &self.0.events
    }

    /// The registered event type `ty`, if the application registered it.
    pub fn event_type(&self, ty: &str) -> Option<&EventType> {
        self.0.events.iter().find(|e| e.ty == ty)
    }

    /// The confidences an AI condition's threshold may be when a rule is
    /// saved ([`Builder::thresholds`]): from 0 to 1 by default. What an
    /// application gives `openapi::AiThresholds` (feature `utoipa`) for
    /// the schema it publishes.
    pub fn thresholds(&self) -> Thresholds {
        self.0.settings.thresholds
    }

    /// `facts` as an editor lists them, with the engine's thresholds.
    pub(crate) fn listing_of(&self, facts: &Facts) -> Listing {
        let mut listing = facts.listing();
        listing.thresholds = self.0.settings.thresholds;
        listing
    }

    /// The facts rules are checked and read against.
    pub fn facts(&self) -> Arc<Facts> {
        Arc::clone(&self.0.facts.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Checks and reads rules against `facts` from now on: a calculated
    /// fact defined, the catalogue read again. A saved rule that no longer
    /// checks fails its runs, saying why.
    pub fn set_facts(&self, facts: Facts) {
        *self.0.facts.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(facts);
    }

    /// Checks `definition` as a rule is checked before it is saved: its
    /// subject, trigger, conditions, guards, and every `{{…}}` of its
    /// actions. It knows no shared fact and no owner's fact: a rule that
    /// names one is checked with [`Engine::check_with`].
    ///
    /// # Errors
    ///
    /// [`Invalid`], naming the part of the rule and what is wrong.
    pub fn check(&self, definition: &Definition) -> Result<(), Invalid> {
        self.check_with(definition, &[], &[], None)
    }

    /// [`Engine::check`], with `shared`, the owner's shared facts, and
    /// `owned`, the facts it declares ([`Engine::owner_facts`]), as
    /// [`Engine::create`] and [`Engine::edit`] check a rule: a fact of its
    /// own may not have a shared fact's or an owner's fact's name, unless
    /// `previous`, the version it is saved after, had that fact already.
    /// What checks each rule that names a shared fact against that fact
    /// changed, before the change is stored.
    ///
    /// # Errors
    ///
    /// [`Invalid`], naming the part of the rule and what is wrong.
    pub fn check_with(
        &self,
        definition: &Definition,
        shared: &[SharedFact],
        owned: &[OwnerFact],
        previous: Option<&Definition>,
    ) -> Result<(), Invalid> {
        check::check(
            definition,
            &self.facts_for(owned),
            shared,
            check::Mode::Save(previous, self.0.settings.thresholds),
            self.0.executor.as_deref(),
        )?;
        self.check_registered(definition)
    }

    /// Refuses a rule that listens to a registered event type whose rows
    /// are of another subject than the rule's.
    fn check_registered(&self, definition: &Definition) -> Result<(), Invalid> {
        let Trigger::Event { types, .. } = &definition.trigger else {
            return Ok(());
        };
        for (i, ty) in types.iter().enumerate() {
            let Some(subject) = self.event_type(ty).and_then(|t| t.subject.as_ref()) else {
                continue;
            };
            if *subject != definition.subject {
                return Err(Invalid::new(
                    InvalidCode::NotListed,
                    format!("trigger.types[{i}]"),
                    format!(
                        "`{ty}` names rows of `{subject}`, and the rule is about `{}`",
                        definition.subject
                    ),
                )
                .naming(UnlistedKind::Event, ty));
            }
        }
        Ok(())
    }

    /// Checks `fact` as a shared fact of an owner whose other shared facts
    /// are `others` — one made, or one renamed, `others` without it — and
    /// who declares `owned`: its subject; its name, which no other shared
    /// fact and no field, relation or fact of its subject — an owner's
    /// fact included — has; its formula, as
    /// [`Facts::define`](crate::Facts::define) checks one; and its
    /// description.
    ///
    /// ```no_run
    /// # use magic_automations::engine::{Engine, SharedFact};
    /// # use magic_automations::Aggregation;
    /// # fn f(engine: &Engine, shared: Vec<SharedFact>) {
    /// let renamed = SharedFact::new("customers", "spent_month", Aggregation::sum("orders_by_customer", "total").into());
    /// let others: Vec<SharedFact> = shared.into_iter().filter(|s| s.name != "spent_30d").collect();
    /// if let Err(refused) = engine.check_shared(&renamed, &others, &[]) {
    ///     println!("{}: {}", refused.part(), refused.reason()); // `name`, `formula.aggregate.list`…
    /// }
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Invalid`], naming the part of the fact (`name`,
    /// `formula.aggregate.list`) and what is wrong.
    pub fn check_shared(
        &self,
        fact: &SharedFact,
        others: &[SharedFact],
        owned: &[OwnerFact],
    ) -> Result<(), Invalid> {
        check::shared_fact(&self.facts_for(owned), fact, others, false)
    }

    /// Checks `fact` as one an owner declares — what an application asks
    /// before it keeps a field an owner adds or changes — against the
    /// catalogue, `others`, the other facts the owner declares (`fact`'s
    /// earlier self left out), and `shared`, the owner's shared facts: its
    /// subject; its name, which no field, relation or defined fact of its
    /// subject, no other fact of the owner's of its subject and no shared
    /// fact of its subject has; its list, many-to-one relations then one
    /// one-to-many from the subject; its key and value columns, columns of
    /// a row of the list; its key, a value of the key column's type; and
    /// its description. An owner's fact that does not check is none
    /// wherever the engine reads it, and of two of one subject and name the
    /// engine reads the first [`OwnerFacts::facts`] gives.
    ///
    /// # Errors
    ///
    /// [`Invalid`], naming the part of the fact (`name`, `value.list`,
    /// `value.key`) and what is wrong.
    pub fn check_owner_fact(
        &self,
        fact: &OwnerFact,
        others: &[OwnerFact],
        shared: &[SharedFact],
    ) -> Result<(), Invalid> {
        check::owner_fact(&self.facts(), fact, others, shared)
    }

    /// Checks what an editor saves: each shared fact it creates or
    /// changes ([`Engine::check_shared`]), then its rule as
    /// [`Engine::check`] does, with the owner's `shared` facts as they will
    /// be once it is saved and the facts it declares, `owned`. A fact of
    /// the rule's own may not have a shared fact's or an owner's fact's
    /// name, unless `previous` — the version the rule is saved after, when
    /// it is edited — had that fact already; a shared fact created may not
    /// have an owner's fact's, and one changed takes its place. Answers the
    /// owner's shared facts once it is saved: the application stores what
    /// `saving` makes and changes, and saves the rule with them, in one
    /// transaction ([`Engine::create_in`], [`Engine::edit_in`]). A shared
    /// fact changed keeps its subject; the other rules that name it are
    /// not checked here, but each with [`Engine::check_with`].
    ///
    /// # Errors
    ///
    /// [`Invalid`], naming the part of `saving` — `definition.condition`,
    /// `create[0].name`, `update[0].formula.aggregate.window` — and what is
    /// wrong.
    pub fn check_saving(
        &self,
        saving: &Saving,
        shared: &[SharedFact],
        owned: &[OwnerFact],
        previous: Option<&Definition>,
    ) -> Result<Vec<SharedFact>, Invalid> {
        let after = check::saving(
            saving,
            &self.facts_for(owned),
            shared,
            previous,
            self.0.settings.thresholds,
            self.0.executor.as_deref(),
        )?;
        self.check_registered(&saving.definition)
            .map_err(|e| e.within("definition"))?;
        Ok(after)
    }

    /// The facts `owner` shares, as the application's [`SharedFacts`]
    /// says, read through `conn`; none without one.
    pub(crate) async fn shared_of(
        &self,
        conn: &mut sqlx::PgConnection,
        owner: &str,
    ) -> Result<Vec<SharedFact>, Error> {
        match &self.0.shared {
            Some(shared) => shared.shared(conn, owner).await.map_err(Error::Failure),
            None => Ok(Vec::new()),
        }
    }

    /// The same, through a connection of the pool.
    pub(crate) async fn shared_now(&self, owner: &str) -> Result<Vec<SharedFact>, Error> {
        match &self.0.shared {
            Some(_) => {
                self.shared_of(&mut *self.pool().acquire().await?, owner)
                    .await
            }
            None => Ok(Vec::new()),
        }
    }

    /// Whether `owner`'s rules run now, as the application's [`Owners`]
    /// says; every owner's without one.
    pub(crate) async fn runs(&self, owner: &str) -> Result<bool, Error> {
        match &self.0.owners {
            Some(owners) => owners.run(owner).await.map_err(Error::Failure),
            None => Ok(true),
        }
    }

    /// The facts `owner` declares, as the application's [`OwnerFacts`]
    /// says, read through `conn` — the transaction a rule is saved in, or
    /// a connection of the engine's pool; none without one. What an
    /// application hands [`Engine::check_saving`] and
    /// [`Engine::check_with`], read in the transaction it saves in.
    ///
    /// # Errors
    ///
    /// [`Error::Failure`] when they cannot be read.
    pub async fn owner_facts(
        &self,
        conn: &mut sqlx::PgConnection,
        owner: &str,
    ) -> Result<Vec<OwnerFact>, Error> {
        match &self.0.owned {
            Some(owned) => owned.facts(conn, owner).await.map_err(Error::Failure),
            None => Ok(Vec::new()),
        }
    }

    /// The same, through a connection of the pool.
    pub(crate) async fn owned_now(&self, owner: &str) -> Result<Vec<OwnerFact>, Error> {
        match &self.0.owned {
            Some(_) => {
                self.owner_facts(&mut *self.pool().acquire().await?, owner)
                    .await
            }
            None => Ok(Vec::new()),
        }
    }

    /// The facts rules are checked and read against, with `owned`, the
    /// facts an owner declares, each that checks: what that owner's rules
    /// are read with, and what [`Definition::shared_uses`] and
    /// [`Definition::rename_shared`] are given for them.
    pub fn facts_for(&self, owned: &[OwnerFact]) -> Facts {
        check::owned(&self.facts(), owned)
    }

    /// What an editor lists for `owner` to pick from: every subject, and
    /// the facts of each — the catalogue's, and those `owner` declares
    /// ([`OwnerFacts`]), each that checks, but one a shared fact of its
    /// subject and name takes the place of. No other owner's are in it. The
    /// owner's shared facts are the application's to list beside it, as it
    /// keeps them. Its [`thresholds`](Listing::thresholds) are the
    /// engine's.
    ///
    /// # Errors
    ///
    /// [`Error::Failure`] when the owner's facts, or its shared facts,
    /// cannot be read.
    pub async fn listing(&self, owner: &str) -> Result<Listing, Error> {
        let mut conn = self.pool().acquire().await?;
        let owned = self.owner_facts(&mut conn, owner).await?;
        let shared = self.shared_of(&mut conn, owner).await?;
        let mut facts = self.facts_for(&owned);
        check::give_way(&mut facts, &shared, None);
        Ok(self.listing_of(&facts))
    }

    fn now(&self) -> SystemTime {
        (self.0.clock)()
    }

    fn pool(&self) -> &PgPool {
        &self.0.pool
    }

    /// Records the baselines due ([`Engine::take_baselines`]), tells the
    /// rules what changed in their tables, sweeps what is due and runs the
    /// jobs that are, every poll, until stopped: in as many processes as the
    /// application runs, each baseline, each sweep and each job taken by
    /// one. The four run apart, so that a long sweep delays neither the jobs
    /// nor the baseline of a rule just activated. Sweeps run side by side, a
    /// page of each owner's at a time, on half of the pool's connections and
    /// four of them at most.
    ///
    /// # Errors
    ///
    /// [`Error::Schema`] when the database's schema is not this build's.
    pub async fn start(&self) -> Result<Running, Error> {
        schema::check(&mut *self.pool().acquire().await?).await?;
        let (stop, stopped) = watch::channel(false);
        // Each loop lets the pass under way finish: a sweep stops between
        // rows — what it had not decided enters at the next tick — and a
        // batch of jobs once its jobs are done, so that none is left running.
        let stopping = run::Stop::on(stopped.clone());
        let (until, tending) = (stopping.clone(), stopping.clone());
        let recorder = self.every_poll(stopped.clone(), move |engine| {
            let until = until.clone();
            async move {
                if let Err(e) = engine.take_baselines_until(&until).await {
                    tracing::warn!("automations: a pass over the baselines due failed: {e}");
                }
                false
            }
        });
        let sweeper = self.every_poll(stopped.clone(), move |engine| {
            let stopping = stopping.clone();
            async move {
                if let Err(e) = engine.sweep_due_until(&stopping, true).await {
                    tracing::warn!(
                        "automations: a sweep failed, and runs again at its next tick: {e}"
                    );
                }
                false
            }
        });
        let teller = self.every_poll(stopped.clone(), move |engine| {
            let tending = tending.clone();
            async move {
                if let Err(e) = engine.tend(&tending).await {
                    tracing::warn!("automations: what changed could not be told to every rule, and is again: {e}");
                }
                false
            }
        });
        let worker = self.every_poll(stopped, |engine| async move {
            match engine.work().await {
                Ok(ran) => ran > 0,
                Err(e) => {
                    tracing::warn!(
                        "automations: the jobs could not be run, and are tried again: {e}"
                    );
                    false
                }
            }
        });
        Ok(Running {
            stop,
            tasks: vec![recorder, sweeper, teller, worker],
        })
    }

    /// Runs `pass` every poll — at once again when it says there may be
    /// more — apart from the other loops, until stopped: each pass a task of
    /// its own, so that one that panics is logged and the next runs.
    fn every_poll<F, P>(&self, mut stopped: watch::Receiver<bool>, pass: P) -> JoinHandle<()>
    where
        P: Fn(Engine) -> F + Send + 'static,
        F: std::future::Future<Output = bool> + Send + 'static,
    {
        let engine = self.clone();
        tokio::spawn(async move {
            loop {
                let more = match tokio::spawn(pass(engine.clone())).await {
                    Ok(more) => more,
                    Err(e) => {
                        tracing::error!("automations: a pass of the engine panicked: {e}");
                        false
                    }
                };
                if *stopped.borrow() {
                    return;
                }
                if more {
                    continue;
                }
                tokio::select! {
                    _ = stopped.changed() => return,
                    () = tokio::time::sleep(engine.0.settings.poll) => {}
                }
            }
        })
    }
}

/// The engine's baselines, sweeps and jobs, and what tells the rules of
/// changes, running: [`Running::stop`] stops them.
#[derive(Debug)]
pub struct Running {
    stop: watch::Sender<bool>,
    tasks: Vec<JoinHandle<()>>,
}

impl Running {
    /// Stops once the row each sweep decides and the batch of jobs under way
    /// are done: what a sweep had not decided enters at the next tick, and a
    /// baseline not read yet is recorded by the next engine that runs.
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        for task in self.tasks {
            let _ = task.await;
        }
    }
}

impl Builder {
    /// Rules read through `session`.
    #[must_use]
    pub fn session(mut self, session: impl Session + 'static) -> Self {
        self.session = Some(Arc::new(session));
        self
    }

    /// The AI, for AI conditions, [`Action::Ask`] and
    /// [`Engine::describe`].
    #[must_use]
    pub fn ai(mut self, ai: impl Ai + 'static) -> Self {
        self.ai = Some(Arc::new(ai));
        self
    }

    /// The application's writes, for [`Action::Execute`]; it also checks
    /// them when a rule is saved.
    #[must_use]
    pub fn executor(mut self, executor: impl ActionExecutor + 'static) -> Self {
        self.executor = Some(Arc::new(executor));
        self
    }

    /// The application's notices, for [`Action::Notify`] and
    /// [`Action::Approval`].
    #[must_use]
    pub fn notifier(mut self, notifier: impl Notifier + 'static) -> Self {
        self.notifier = Some(Arc::new(notifier));
        self
    }

    /// The application's documents, for [`Action::Document`].
    #[must_use]
    pub fn documents(mut self, documents: impl Documents + 'static) -> Self {
        self.documents = Some(Arc::new(documents));
        self
    }

    /// The owners' channels, for [`Action::Send`].
    #[must_use]
    pub fn channels(mut self, channels: impl Channels + 'static) -> Self {
        self.channels = Some(Arc::new(channels));
        self
    }

    /// How the owners' texts write a fact a `{{path | format}}` asks
    /// formatted — `{{balance | money}}` — in their currency and
    /// language: [`Neutral`], which writes for none, by default.
    #[must_use]
    pub fn formatter(mut self, formatter: impl Formatter + 'static) -> Self {
        self.formatter = Some(Arc::new(formatter));
        self
    }

    /// The past, for [`Engine::backtest`].
    #[must_use]
    pub fn history(mut self, history: impl History + 'static) -> Self {
        self.history = Some(Arc::new(history));
        self
    }

    /// The facts each owner shares among its rules, read when a rule is
    /// saved and each time one runs.
    #[must_use]
    pub fn shared_facts(mut self, shared: impl SharedFacts + 'static) -> Self {
        self.shared = Some(Arc::new(shared));
        self
    }

    /// The facts each owner declares of its own, read wherever the engine
    /// checks, saves, runs, sweeps, backtests, describes or lists for an
    /// owner.
    #[must_use]
    pub fn owner_facts(mut self, owned: impl OwnerFacts + 'static) -> Self {
        self.owned = Some(Arc::new(owned));
        self
    }

    /// Which owners' rules run now, asked before an event or a sweep that
    /// came due runs an owner's rules: every owner's, by default.
    #[must_use]
    pub fn owners(mut self, owners: impl Owners + 'static) -> Self {
        self.owners = Some(Arc::new(owners));
        self
    }

    /// The clock every moment is read from: the system's by default.
    #[must_use]
    pub fn clock(mut self, clock: impl Fn() -> SystemTime + Send + Sync + 'static) -> Self {
        self.clock = Some(Arc::new(clock));
        self
    }

    /// How long the engine waits between two looks at what is due: a
    /// second by default.
    #[must_use]
    pub fn poll(mut self, every: Duration) -> Self {
        self.settings.poll = every;
        self
    }

    /// How often a job that fails for a while runs, at most — 5 by default
    /// — and how long it waits before each retry: `first` (30 s by
    /// default), doubling, up to `longest` (an hour). A sweep's baseline
    /// that fails ([`Engine::take_baselines`]) is tried until it is
    /// recorded, and waits as long, up to five minutes: its rule is not
    /// swept meanwhile.
    #[must_use]
    pub fn retries(mut self, attempts: u16, first: Duration, longest: Duration) -> Self {
        self.settings.attempts = i32::from(attempts.max(1));
        self.settings.first_retry = first;
        self.settings.longest_retry = longest.max(first);
        self
    }

    /// How long a job may run: 10 minutes by default. One that runs longer
    /// is given up as dead, its outcome unknown — and so is one whose
    /// process stopped while it ran: an action is never run twice.
    #[must_use]
    pub fn lease(mut self, lease: Duration) -> Self {
        self.settings.lease = lease;
        self
    }

    /// The most moments a backtest evaluates: 10 000 by default.
    #[must_use]
    pub fn most_moments(mut self, most: usize) -> Self {
        self.settings.most_moments = most;
        self
    }

    /// The most rows a backtest reads, over all its moments: 500 000 by
    /// default. A period that reads more is refused ([`Error::Period`]). Where
    /// the history has the subject's past, and for an event rule, those the
    /// database answers are counted, not those it went through.
    #[must_use]
    pub fn most_backtest_rows(mut self, rows: u64) -> Self {
        self.settings.most_backtest_rows = rows;
        self
    }

    /// Reads every row of each sweep again once `every` passed since it last
    /// did: what finds a change nothing noted. Never, unless told.
    #[must_use]
    pub fn review_every(mut self, every: Duration) -> Self {
        self.settings.review_every = Some(every);
        self
    }

    /// What the application's own code and SQL that decide a rule's rows
    /// are at: a registered fact's function, a function a policy asks.
    /// Another revision reads every row of each sweep once more. Without
    /// one, a rule that reads a registered fact
    /// ([`Facts::register_fact`](crate::Facts::register_fact)) reads every
    /// row at each tick. The same in every process of one release.
    #[must_use]
    pub fn revision(mut self, revision: impl Into<String>) -> Self {
        self.settings.revision = Some(revision.into());
        self
    }

    /// The confidences an AI condition's threshold may be, both ends
    /// included: from 0 to 1 by default. A rule saved with another is
    /// refused at `ask.threshold` ([`InvalidCode::Threshold`]); one saved
    /// before the range was narrowed still runs, and is saved again —
    /// edited, or its shared facts renamed — as long as it keeps that
    /// threshold. [`Engine::listing`] carries them to an editor, and
    /// [`Engine::describe`] tells the AI.
    ///
    /// ```no_run
    /// # use magic_automations::engine::Engine;
    /// # fn f(pool: sqlx::PgPool, facts: magic_automations::Facts) {
    /// let engine = Engine::builder(pool, facts).thresholds(0.5..=0.99).build();
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When `range` is empty, or not within 0 and 1.
    #[must_use]
    pub fn thresholds(mut self, range: RangeInclusive<f64>) -> Self {
        self.settings.thresholds = Thresholds::within(range);
        self
    }

    /// Registers the event type `event`: the subject whose rows it names,
    /// where it names them ([`EventType::key`]) and its owner
    /// ([`EventType::owner`]). A rule listening to it reads its rows there,
    /// whatever key the rule stored, and a rule about another subject than
    /// `event`'s is refused when it is saved — and, saved before, each
    /// event, logged; the `jetstream` feature's
    /// listener reads its owner there. What
    /// [`Engine::events`] answers, for an editor's catalogue.
    ///
    /// ```no_run
    /// # use magic_automations::engine::{Engine, EventKey, EventType, OwnerAt};
    /// # fn f(pool: sqlx::PgPool, facts: magic_automations::Facts) {
    /// let engine = Engine::builder(pool, facts)
    ///     .event(
    ///         EventType::new("order.delivered.v1", Some("orders"))
    ///             .label("The order was delivered")
    ///             .key(EventKey::Body("/ids".into()))
    ///             .owner(OwnerAt::Body("/tenant".into())),
    ///     )
    ///     .build();
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// When another registered type has its `ty`, when it has a key and no
    /// subject — a key names rows of its subject —, or when its key or its
    /// owner is at a JSON pointer that is neither empty nor starts with `/`.
    #[must_use]
    pub fn event(mut self, event: EventType) -> Self {
        assert!(
            self.events.iter().all(|e| e.ty != event.ty),
            "the event type `{}` is registered twice",
            event.ty
        );
        assert!(
            event.key.is_none() || event.subject.is_some(),
            "the event type `{}` has a key and no subject, whose rows it would name",
            event.ty
        );
        for pointer in [
            match &event.key {
                Some(EventKey::Body(p)) => Some(p),
                _ => None,
            },
            match &event.owner {
                Some(OwnerAt::Body(p)) => Some(p),
                _ => None,
            },
        ]
        .into_iter()
        .flatten()
        {
            assert!(
                check::is_pointer(pointer),
                "the event type `{}` reads `{pointer}`, which is no JSON pointer: one is empty or starts with /",
                event.ty
            );
        }
        self.events.push(event);
        self
    }

    /// The engine.
    pub fn build(self) -> Engine {
        let session = self
            .session
            .unwrap_or_else(|| Arc::new(AsRole(self.facts.catalog().role().to_owned())));
        Engine(Arc::new(Inner {
            pool: self.pool,
            facts: RwLock::new(Arc::new(self.facts)),
            session,
            ai: self.ai,
            executor: self.executor,
            notifier: self.notifier,
            documents: self.documents,
            channels: self.channels.unwrap_or_else(|| Arc::new(NoChannels)),
            formatter: self.formatter.unwrap_or_else(|| Arc::new(Neutral)),
            history: self.history,
            shared: self.shared,
            owned: self.owned,
            owners: self.owners,
            clock: self.clock.unwrap_or_else(|| Arc::new(SystemTime::now)),
            events: self.events,
            settings: self.settings,
            turns: turns::Turns::of_pages(),
            named: turns::Turns::of_named(),
            beats: notes::Beats::default(),
        }))
    }
}
