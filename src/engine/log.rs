//! The run log: what each run read, decided and did, entry by entry,
//! appended to `magic_automations.log` and never updated; and a rule's
//! runs that fired, could not read a row or recorded a baseline, listed
//! from `fired` and `listed` without reading the log.

use super::{Cost, Delivery, Engine, Error, JobId, RuleId, RunId};
use crate::value::rfc3339 as moment;
use crate::Value;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::BTreeMap;
use std::time::SystemTime;

/// One entry of the log. Serialized for a front end, its moment in RFC
/// 3339 and the row's key as the JSON of its values; read back from that
/// JSON — what a test of an application's own view of a run builds its
/// entries from — each value of the key as the log stores it (a whole
/// number, a number, a text, a boolean).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct LogEntry {
    /// Its id: a run's entries are in the order of their ids.
    pub id: i64,
    /// When.
    #[serde(with = "moment")]
    #[cfg_attr(test, ts(type = "string"))]
    pub at: SystemTime,
    /// The run it belongs to: a job's entries belong to the run that fired it.
    pub run: RunId,
    /// The rule.
    pub rule: RuleId,
    /// The version that ran.
    pub version: i32,
    /// The row it is about, by its primary key; none for what is about the
    /// whole run, nor for a row that took a sweep too long to read and that
    /// this version of the rule never fired for, which the rule may not see.
    #[serde(
        serialize_with = "plain::optional_key",
        deserialize_with = "plain::read_optional_key"
    )]
    #[cfg_attr(test, ts(type = "Array<unknown> | null"))]
    pub key: Option<Vec<Value>>,
    /// What happened.
    pub entry: Entry,
}

impl LogEntry {
    /// Where the page of [`Engine::rule_log`] that ends with it ends: the
    /// next page starts after it.
    pub fn cursor(&self) -> LogCursor {
        LogCursor {
            at: self.at,
            id: self.id,
        }
    }
}

/// A place in a rule's log, the latest first: what [`Engine::rule_log`]
/// reads from. Written as text (`Display`) and read back (`FromStr`), for a
/// caller that pages across requests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogCursor {
    at: SystemTime,
    id: i64,
}

/// Text that is no [`LogCursor`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no place in a log")]
pub struct LogCursorError(String);

impl std::fmt::Display for LogCursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", crate::value::micros(self.at), self.id)
    }
}

impl std::str::FromStr for LogCursor {
    type Err = LogCursorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || LogCursorError(text.to_owned());
        let (at, id) = text.split_once(':').ok_or_else(error)?;
        Ok(LogCursor {
            at: crate::value::from_micros(at.parse().map_err(|_| error())?),
            id: id.parse().map_err(|_| error())?,
        })
    }
}

/// What happened, in a run or to a job of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Entry {
    /// What set the run off: the first entry of every run.
    Triggered {
        /// What it was.
        by: Cause,
    },
    /// The rule's condition, for a row: the facts it read and whether it
    /// held.
    Evaluated {
        /// Whether it held.
        holds: bool,
        /// The facts read, by path: those the condition reads and those
        /// the actions use.
        #[cfg_attr(test, ts(type = "Record<string, unknown>"))]
        facts: BTreeMap<String, serde_json::Value>,
        /// Why it could not be evaluated, when it could not: it did not
        /// hold.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// The row an event or a request names could not be read: the rule's
    /// reader may not see it, or it is gone. Its condition was not
    /// evaluated, and it does not fire.
    NotReadable,
    /// The AI condition, for a row the condition held of.
    Asked {
        /// Whether it held: a yes of at least the threshold.
        holds: bool,
        /// The AI's yes or no.
        answer: bool,
        /// How sure it said it was.
        confidence: f64,
        /// The least confidence of a yes that fires.
        threshold: f64,
        /// What it extracted.
        fields: BTreeMap<String, String>,
        /// What it cost.
        cost: Cost,
    },
    /// What the AI answered of the row in this window to another run
    /// stands: this run asked nothing, or what it was answered — logged
    /// before — came second and does not count.
    AskedBefore {
        /// Whether it held.
        holds: bool,
    },
    /// The AI could not be asked: the row does not fire this time.
    AskFailed {
        /// Why.
        reason: String,
    },
    /// A guard held the row back: it does not fire.
    Held {
        /// Which.
        guard: Guard,
    },
    /// The row fired: its actions are jobs.
    Fired {
        /// The firing's window, in its idempotency key.
        window: String,
        /// The jobs, one per action.
        jobs: Vec<JobId>,
    },
    /// Another sweep, at the same time, found the row entered the state: it
    /// fires there, not here.
    Entered,
    /// The row fired already in this window, or — a sweep that fires at
    /// every run — what an earlier firing queued has not finished yet (a
    /// message in quiet hours, a retry, a wait, an approval): nothing runs
    /// again.
    Repeated {
        /// The window that fired: this one, or the earlier firing's.
        window: String,
    },
    /// A message waits for the rule's quiet hours to end.
    Quiet {
        /// Its job.
        job: JobId,
        /// The action's place in the rule; empty in an entry logged before
        /// 0.26, which named the job alone.
        #[serde(default)]
        step: String,
        /// Its kind (`send`); empty in an entry logged before 0.26.
        #[serde(default)]
        action: String,
        /// When it goes.
        #[serde(with = "moment")]
        #[cfg_attr(test, ts(type = "string"))]
        until: SystemTime,
    },
    /// What became of a job.
    Action {
        /// The job.
        job: JobId,
        /// The action's place in the rule.
        step: String,
        /// Its kind (`send`, `notify`…).
        action: String,
        /// What became of it.
        outcome: Outcome,
    },
    /// How far the message a job sent has got, as its provider told
    /// ([`Engine::record_delivery`]): each a status after the job's last,
    /// so a job's are in the order a message goes through them. Logged as
    /// the status is told, after the run is over.
    Delivery {
        /// The job.
        job: JobId,
        /// The action's place in the rule.
        step: String,
        /// How far it got.
        status: Delivery,
        /// The provider's id of the message.
        message_id: String,
        /// When it got there, as the provider says, where it does: the
        /// entry's own moment is when the status was told.
        #[serde(
            default,
            serialize_with = "moment::optional",
            deserialize_with = "moment::read_optional",
            skip_serializing_if = "Option::is_none"
        )]
        #[cfg_attr(test, ts(type = "string | null", optional))]
        at: Option<SystemTime>,
        /// Why it failed, in the provider's words, when it did.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// The run is over: the last entry of its own, though what became of
    /// its jobs, and of their messages, is logged after it.
    Finished {
        /// How many rows its condition was evaluated for.
        evaluated: u64,
        /// How many rows it names it could not read
        /// ([`Entry::NotReadable`]); 0 in a run logged before 0.22.
        #[serde(default)]
        not_readable: u64,
        /// How many fired.
        fired: u64,
        /// How it ended.
        outcome: RunOutcome,
    },
}

/// What set a run off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "trigger", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Cause {
    /// An event.
    Event {
        /// Its id.
        id: String,
        /// Its type.
        #[serde(rename = "type")]
        ty: String,
    },
    /// A sweep, at its scheduled moment.
    Sweep {
        /// The moment.
        #[serde(with = "moment")]
        #[cfg_attr(test, ts(type = "string"))]
        tick: SystemTime,
    },
    /// A request.
    Manual {
        /// The request's id: one request runs once.
        request: String,
        /// Who asked, if the application said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
    },
    /// The rule activated, or edited: the rows its condition held of already
    /// were recorded before the rule is swept, and nothing fired
    /// ([`Engine::take_baseline`]).
    Baseline {
        /// The version whose condition the edited one was compared with.
        /// None when there was none to compare it with, and every row the
        /// condition holds of is recorded: the rule was activated, or an
        /// edit gave it another subject or made a sweep of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<i32>,
    },
}

/// A guard that held a row back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "name", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Guard {
    /// The rule fired for the row within its cooldown.
    Cooldown {
        /// When the row may fire again.
        #[serde(with = "moment")]
        #[cfg_attr(test, ts(type = "string"))]
        until: SystemTime,
    },
    /// The rule fired its most in the last hour: a row a sweep holds back
    /// so enters again at the next sweep.
    MaxPerHour {
        /// The most.
        most: u32,
    },
}

impl Guard {
    /// Whether a row a sweep found entered stays in the state when the
    /// guard holds it back: once the cooldown is over, it fires only when
    /// it enters again; past the most per hour, at the next sweep.
    pub(crate) fn keeps_state(&self) -> bool {
        matches!(self, Guard::Cooldown { .. })
    }
}

/// What became of a job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Outcome {
    /// It ran.
    Done {
        /// What the application answered, if anything.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(type = "unknown"))]
        result: Option<serde_json::Value>,
        /// What the AI cost, for an `ask`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost: Option<Cost>,
    },
    /// It failed for a while: it runs again later.
    Retrying {
        /// Which attempt failed, from 1; `0` for a dead job retried by hand
        /// ([`Engine::retry`]), whose message's status starts afresh.
        attempt: i32,
        /// When it runs again.
        #[serde(with = "moment")]
        #[cfg_attr(test, ts(type = "string"))]
        at: SystemTime,
        /// Why it failed.
        reason: String,
    },
    /// It failed for good, or as often as it may: it is dead, and runs
    /// again only when retried by hand.
    Dead {
        /// Why.
        reason: String,
    },
    /// It will not run.
    Cancelled {
        /// Why: what a front end words in its language.
        cause: CancelCause,
        /// What else there is to say, as the engine words it: the failure
        /// a retry cancelled would have run again for.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
    },
    /// An approval was asked for, and waits for an answer.
    Asked {
        /// Until when.
        #[serde(with = "moment")]
        #[cfg_attr(test, ts(type = "string"))]
        until: SystemTime,
    },
    /// The approval was given: what it approves runs.
    Approved {
        /// By whom, as the application names them.
        by: String,
    },
    /// The approval was refused: what it approves does not run.
    Rejected {
        /// By whom.
        by: String,
    },
    /// Nobody answered the approval in time.
    Expired,
    /// The follow-up's condition held again: what it runs after runs.
    StillHolds,
    /// The follow-up's condition no longer held: nothing more runs.
    NoLongerHolds,
    /// The follow-up could not read its row again: the rule's reader may no
    /// longer see it, or it is gone. Nothing more runs.
    NotReadable,
}

impl Outcome {
    /// Which outcome it is, without what it says: its JSON's `outcome`.
    #[must_use]
    pub fn kind(&self) -> OutcomeKind {
        match self {
            Outcome::Done { .. } => OutcomeKind::Done,
            Outcome::Retrying { .. } => OutcomeKind::Retrying,
            Outcome::Dead { .. } => OutcomeKind::Dead,
            Outcome::Cancelled { .. } => OutcomeKind::Cancelled,
            Outcome::Asked { .. } => OutcomeKind::Asked,
            Outcome::Approved { .. } => OutcomeKind::Approved,
            Outcome::Rejected { .. } => OutcomeKind::Rejected,
            Outcome::Expired => OutcomeKind::Expired,
            Outcome::StillHolds => OutcomeKind::StillHolds,
            Outcome::NoLongerHolds => OutcomeKind::NoLongerHolds,
            Outcome::NotReadable => OutcomeKind::NotReadable,
        }
    }
}

/// Which [`Outcome`] a job had, without what it says: written as its
/// JSON's `outcome` (`done`, `dead`…).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum OutcomeKind {
    /// [`Outcome::Done`].
    Done,
    /// [`Outcome::Retrying`].
    Retrying,
    /// [`Outcome::Dead`].
    Dead,
    /// [`Outcome::Cancelled`].
    Cancelled,
    /// [`Outcome::Asked`].
    Asked,
    /// [`Outcome::Approved`].
    Approved,
    /// [`Outcome::Rejected`].
    Rejected,
    /// [`Outcome::Expired`].
    Expired,
    /// [`Outcome::StillHolds`].
    StillHolds,
    /// [`Outcome::NoLongerHolds`].
    NoLongerHolds,
    /// [`Outcome::NotReadable`].
    NotReadable,
}

/// Why a job was cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CancelCause {
    /// A new version of its rule was saved: the follow-ups and approvals of
    /// the versions before are cancelled.
    NewVersion,
    /// Its rule was deactivated.
    Deactivated,
    /// Its rule was archived.
    Archived,
}

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "outcome", rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunOutcome {
    /// Every row it found was decided.
    Completed,
    /// The rows the rule's condition held of already are recorded
    /// ([`Cause::Baseline`]): none fired, and each fires once it left the
    /// state and entered it again.
    Recorded {
        /// How many it recorded: every row the condition held of or, when
        /// it was compared with the one before, those that one did not.
        rows: u64,
        /// Why the condition before the edit could not be read, when it
        /// could not: which rows it held of is not known then, and every row
        /// is recorded, those that waited for the next sweep among them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unread: Option<String>,
    },
    /// It fired its most per run, and stopped: the rest wait for the next.
    LimitReached,
    /// The rule, or every rule, is halted: nothing more fires.
    Halted,
    /// The rule was deactivated while it ran: nothing more fires.
    Deactivated,
    /// The rule was archived while it ran: nothing more fires.
    Archived,
    /// A new version of the rule was saved while it ran, or a shared fact
    /// it names renamed in its version ([`Engine::rename_shared_in`]):
    /// nothing more fires of what this run read.
    Superseded,
    /// The engine stopped while it ran: the rows it had not decided are
    /// decided by the next run.
    Stopped,
    /// A sweep's lease of its rule ran out and another sweep took the rule,
    /// or the rule was deactivated and activated again while it ran:
    /// nothing more of this one is applied or fires.
    LeaseLost,
    /// It could not finish.
    Failed {
        /// Why.
        reason: String,
    },
}

/// Values written as the log keeps them, for a front end: `#[serde(serialize_with = …)]`.
pub(crate) mod plain {
    use crate::Value;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::collections::BTreeMap;

    pub(crate) fn key<S: Serializer>(key: &[Value], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(key.iter().map(super::json))
    }

    pub(crate) fn optional_key<S: Serializer>(
        key: &Option<Vec<Value>>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match key {
            Some(key) => s.serialize_some(&key.iter().map(super::json).collect::<Vec<_>>()),
            None => s.serialize_none(),
        }
    }

    /// [`optional_key`] read back: each value as [`super::key_of`] reads
    /// a stored key's.
    pub(crate) fn read_optional_key<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Vec<Value>>, D::Error> {
        let key = Option::<Vec<serde_json::Value>>::deserialize(d)?;
        Ok(key.map(super::values_of))
    }

    pub(crate) fn facts<S: Serializer>(
        facts: &BTreeMap<String, Value>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_map(facts.iter().map(|(path, value)| (path, super::json(value))))
    }
}

/// A fact as the log keeps it: JSON, a moment in RFC 3339.
pub(crate) fn json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Int(i) => (*i).into(),
        Value::Double(d) => {
            serde_json::Number::from_f64(*d).map_or(serde_json::Value::Null, Into::into)
        }
        Value::String(s) => s.clone().into(),
        Value::Timestamp(t) => crate::value::rfc3339(*t).into(),
    }
}

/// A row's primary key as stored: a JSON array of its values.
pub(crate) fn key_text(key: &[Value]) -> String {
    serde_json::Value::Array(key.iter().map(json).collect()).to_string()
}

/// A stored key's values: a number or a string each, read back as the key
/// a query takes, each value cast to its column's type.
pub(crate) fn key_of(text: &str) -> Vec<Value> {
    let Ok(serde_json::Value::Array(values)) = serde_json::from_str(text) else {
        return Vec::new();
    };
    values_of(values)
}

/// The values of a key as JSON: each as [`key_of`] reads it.
fn values_of(values: Vec<serde_json::Value>) -> Vec<Value> {
    values
        .into_iter()
        .map(|v| match v {
            serde_json::Value::Bool(b) => Value::Bool(b),
            serde_json::Value::Number(n) => n
                .as_i64()
                .map(Value::Int)
                .or_else(|| n.as_f64().map(Value::Double))
                .unwrap_or(Value::Null),
            serde_json::Value::String(s) => Value::String(s),
            _ => Value::Null,
        })
        .collect()
}

/// Where an entry goes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place<'a> {
    pub(crate) run: RunId,
    pub(crate) rule: RuleId,
    pub(crate) version: i32,
    pub(crate) subject: Option<&'a str>,
}

/// Appends `entry`.
pub(crate) async fn write(
    conn: &mut PgConnection,
    at: SystemTime,
    place: Place<'_>,
    entry: &Entry,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO magic_automations.log (at, run, rule_id, version, subject, entry) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(crate::value::clamped(at))
    .bind(place.run.0)
    .bind(place.rule.0)
    .bind(place.version)
    .bind(place.subject)
    .bind(sqlx::types::Json(entry))
    .execute(conn)
    .await
    .map(drop)
}

/// A row of the log as read.
pub(crate) type Read = (
    i64,
    chrono::DateTime<chrono::Utc>,
    i64,
    i64,
    i32,
    Option<String>,
    sqlx::types::Json<serde_json::Value>,
);

/// The columns a [`Read`] reads, in its order.
pub(crate) const COLUMNS: &str = "id, at, run, rule_id, version, subject, entry";

/// The entry a row of the log says.
fn entry_of(
    (id, at, run, rule, version, subject, entry): Read,
) -> Result<LogEntry, serde_json::Error> {
    Ok(LogEntry {
        id,
        at: at.into(),
        run: RunId(run),
        rule: RuleId(rule),
        version,
        key: subject.as_deref().map(key_of),
        entry: serde_json::from_value(upgraded(entry.0))?,
    })
}

/// An entry as this build reads it: a cancellation logged before 0.10
/// said its cause in words (`reason`), which were one of two.
fn upgraded(mut entry: serde_json::Value) -> serde_json::Value {
    let outcome = entry.get_mut("outcome").and_then(|o| o.as_object_mut());
    if let Some(outcome) = outcome.filter(|o| o.get("outcome").is_some_and(|o| o == "cancelled")) {
        if let Some(reason) = outcome.remove("reason") {
            let cause = if reason == "a new version of the rule" {
                CancelCause::NewVersion
            } else {
                CancelCause::Deactivated
            };
            outcome.insert("cause".to_owned(), serde_json::json!(cause));
        }
    }
    entry
}

/// The rows of the log, read.
pub(crate) fn entries(rows: Vec<Read>) -> Result<Vec<LogEntry>, Error> {
    rows.into_iter()
        .map(|row| entry_of(row).map_err(|e| Error::Database(sqlx::Error::Decode(Box::new(e)))))
        .collect()
}

impl Engine {
    /// The log of `run`, in order: what set it off, each row's facts and
    /// decisions, what fired, what became of each job, and how it ended.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn log(&self, run: RunId) -> Result<Vec<LogEntry>, Error> {
        let rows: Vec<Read> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM magic_automations.log WHERE run = $1 ORDER BY id"
        ))
        .bind(run.0)
        .fetch_all(self.pool())
        .await?;
        entries(rows)
    }

    /// The log of `rule`, the latest first, `limit` entries at most: after
    /// `after` — the [`LogEntry::cursor`] of the last entry of the page
    /// before — when it is given.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn rule_log(
        &self,
        rule: RuleId,
        after: Option<LogCursor>,
        limit: u32,
    ) -> Result<Vec<LogEntry>, Error> {
        // Two statements, so that each plan uses the index whatever the
        // parameters.
        let rows: Vec<Read> = match after {
            Some(after) => {
                sqlx::query_as(&format!(
                    "SELECT {COLUMNS} FROM magic_automations.log \
                     WHERE rule_id = $1 AND (at, id) < ($2, $3) \
                     ORDER BY at DESC, id DESC LIMIT $4"
                ))
                .bind(rule.0)
                .bind(crate::value::clamped(after.at))
                .bind(after.id)
                .bind(i64::from(limit))
                .fetch_all(self.pool())
                .await?
            }
            None => {
                sqlx::query_as(&format!(
                    "SELECT {COLUMNS} FROM magic_automations.log WHERE rule_id = $1 \
                     ORDER BY at DESC, id DESC LIMIT $2"
                ))
                .bind(rule.0)
                .bind(i64::from(limit))
                .fetch_all(self.pool())
                .await?
            }
        };
        entries(rows)
    }

    /// The runs of `rule` that fired, could not read a row they were set
    /// off for, or recorded a baseline ([`Cause::Baseline`]), the latest
    /// first, `limit` at most: before `before` — the last run of the page
    /// before — when it is given. A run that read its rows and fired
    /// nothing is not one of them. Each run's log is [`Engine::log`]; every
    /// kind is kept until [`Engine::prune`].
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn rule_runs(
        &self,
        rule: RuleId,
        before: Option<RunId>,
        limit: u32,
    ) -> Result<Vec<RunId>, Error> {
        // Each branch reads its table's index by the rule, the latest run
        // first, and stops at `limit`; two statements, so that each plan
        // uses the indexes whatever the parameters.
        let runs: Vec<i64> = match before {
            Some(before) => {
                sqlx::query_scalar(
                    "SELECT run FROM ( \
                         (SELECT DISTINCT run FROM magic_automations.fired \
                           WHERE rule_id = $1 AND run < $2 ORDER BY run DESC LIMIT $3) \
                         UNION \
                         (SELECT run FROM magic_automations.listed \
                           WHERE rule_id = $1 AND run < $2 ORDER BY run DESC LIMIT $3) \
                     ) runs ORDER BY run DESC LIMIT $3",
                )
                .bind(rule.0)
                .bind(before.0)
                .bind(i64::from(limit))
                .fetch_all(self.pool())
                .await?
            }
            None => {
                sqlx::query_scalar(
                    "SELECT run FROM ( \
                         (SELECT DISTINCT run FROM magic_automations.fired \
                           WHERE rule_id = $1 ORDER BY run DESC LIMIT $2) \
                         UNION \
                         (SELECT run FROM magic_automations.listed \
                           WHERE rule_id = $1 ORDER BY run DESC LIMIT $2) \
                     ) runs ORDER BY run DESC LIMIT $2",
                )
                .bind(rule.0)
                .bind(i64::from(limit))
                .fetch_all(self.pool())
                .await?
            }
        };
        Ok(runs.into_iter().map(RunId).collect())
    }

    /// How many times each of `rules` fired a row after `since`: one per
    /// row a firing fired for, kept until [`Engine::prune`]. Every rule
    /// asked is answered, in the order asked, a rule that fired nothing
    /// with 0. One statement, whatever the number of rules.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn fired_since(
        &self,
        rules: &[RuleId],
        since: SystemTime,
    ) -> Result<Vec<(RuleId, u64)>, Error> {
        let ids: Vec<i64> = rules.iter().map(|r| r.0).collect();
        let counts: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT rule_id, count(*) FROM magic_automations.fired \
              WHERE rule_id = ANY($1) AND at > $2 GROUP BY rule_id",
        )
        .bind(&ids)
        .bind(crate::value::clamped(since))
        .fetch_all(self.pool())
        .await?;
        let counts: std::collections::HashMap<i64, i64> = counts.into_iter().collect();
        Ok(rules
            .iter()
            .map(|rule| {
                let count = counts.get(&rule.0).copied().unwrap_or_default();
                (*rule, u64::try_from(count).unwrap_or_default())
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_outcomes_kind_is_the_name_its_json_says() {
        let at = SystemTime::UNIX_EPOCH;
        let outcomes = [
            Outcome::Done {
                result: Some(serde_json::json!({"id": 1})),
                cost: None,
            },
            Outcome::Retrying {
                attempt: 1,
                at,
                reason: "busy".into(),
            },
            Outcome::Dead {
                reason: "no".into(),
            },
            Outcome::Cancelled {
                cause: CancelCause::Archived,
                detail: None,
            },
            Outcome::Asked { until: at },
            Outcome::Approved { by: "ann".into() },
            Outcome::Rejected { by: "bob".into() },
            Outcome::Expired,
            Outcome::StillHolds,
            Outcome::NoLongerHolds,
            Outcome::NotReadable,
        ];
        for outcome in outcomes {
            let kind = outcome.kind();
            let name = serde_json::to_value(&outcome).unwrap()["outcome"].clone();
            assert_eq!(serde_json::to_value(kind).unwrap(), name);
            assert_eq!(serde_json::from_value::<OutcomeKind>(name).unwrap(), kind);
        }
    }

    #[test]
    fn a_key_is_stored_as_json_and_read_back() {
        let key = vec![Value::Int(42), Value::String("north".into())];
        let text = key_text(&key);
        assert_eq!(text, r#"[42,"north"]"#);
        assert_eq!(key_of(&text), key);
        assert_eq!(key_of("not json"), Vec::<Value>::new());
    }

    #[test]
    fn a_cursor_is_written_and_read_back() {
        let cursor = LogCursor {
            at: std::time::UNIX_EPOCH + std::time::Duration::from_micros(1_700_000_000_123_456),
            id: 42,
        };
        assert_eq!(cursor.to_string(), "1700000000123456:42");
        assert_eq!(cursor.to_string().parse(), Ok(cursor));
        let before = LogCursor {
            at: std::time::UNIX_EPOCH - std::time::Duration::from_micros(5),
            id: 1,
        };
        assert_eq!(before.to_string().parse(), Ok(before));
        for refused in ["", "1", "a:1", "1:b", "1:2:3"] {
            assert!(refused.parse::<LogCursor>().is_err(), "{refused}");
        }
    }

    #[test]
    fn a_cancellation_logged_in_words_is_read_as_its_cause() {
        let cancelled = |reason: &str| {
            let entry = serde_json::json!({
                "kind": "action", "job": 3, "step": "0", "action": "follow_up",
                "outcome": {"outcome": "cancelled", "reason": reason},
            });
            match serde_json::from_value(upgraded(entry)).unwrap() {
                Entry::Action {
                    outcome: Outcome::Cancelled { cause, detail },
                    ..
                } => (cause, detail),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            cancelled("a new version of the rule"),
            (CancelCause::NewVersion, None)
        );
        assert_eq!(
            cancelled("the rule was deactivated"),
            (CancelCause::Deactivated, None)
        );
        let now = Entry::Action {
            job: JobId(3),
            step: "0".into(),
            action: "send".into(),
            outcome: Outcome::Cancelled {
                cause: CancelCause::Archived,
                detail: Some("503".into()),
            },
        };
        let json = serde_json::to_value(&now).unwrap();
        assert_eq!(
            json["outcome"],
            serde_json::json!({"outcome": "cancelled", "cause": "archived", "detail": "503"})
        );
        assert_eq!(
            serde_json::from_value::<Entry>(upgraded(json)).unwrap(),
            now
        );
    }

    #[test]
    fn an_entry_is_tagged_by_its_kind() {
        let entry = Entry::Held {
            guard: Guard::MaxPerHour { most: 3 },
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"kind": "held", "guard": {"name": "max_per_hour", "most": 3}})
        );
        assert_eq!(serde_json::from_value::<Entry>(json).unwrap(), entry);
        let unread = serde_json::to_value(Entry::NotReadable).unwrap();
        assert_eq!(unread, serde_json::json!({"kind": "not_readable"}));
        let quiet = Entry::Quiet {
            job: JobId(7),
            step: "actions[0]".into(),
            action: "send".into(),
            until: std::time::UNIX_EPOCH,
        };
        let json = serde_json::to_value(&quiet).unwrap();
        assert_eq!(json["until"], "1970-01-01T00:00:00Z");
        assert_eq!(json["step"], "actions[0]");
        assert_eq!(serde_json::from_value::<Entry>(json).unwrap(), quiet);
    }

    #[test]
    fn a_quiet_entry_logged_before_0_26_names_its_job_alone() {
        let before =
            serde_json::json!({"kind": "quiet", "job": 7, "until": "1970-01-01T00:00:00Z"});
        assert_eq!(
            serde_json::from_value::<Entry>(before).unwrap(),
            Entry::Quiet {
                job: JobId(7),
                step: String::new(),
                action: String::new(),
                until: std::time::UNIX_EPOCH,
            }
        );
    }

    #[test]
    fn an_entry_is_read_back_as_it_is_written() {
        let entry = LogEntry {
            id: 3,
            at: std::time::UNIX_EPOCH + std::time::Duration::from_secs(60),
            run: RunId(41),
            rule: RuleId(1),
            version: 2,
            key: Some(vec![Value::Int(7), Value::String("north".into())]),
            entry: Entry::NotReadable,
        };
        let json = serde_json::to_value(&entry).unwrap();
        assert_eq!(serde_json::from_value::<LogEntry>(json).unwrap(), entry);
        let whole = LogEntry { key: None, ..entry };
        let json = serde_json::to_value(&whole).unwrap();
        assert_eq!(serde_json::from_value::<LogEntry>(json).unwrap(), whole);
    }

    #[test]
    fn a_run_finished_before_0_22_read_none_it_could_not_read() {
        let before = serde_json::json!({
            "kind": "finished", "evaluated": 2, "fired": 1,
            "outcome": {"outcome": "completed"},
        });
        assert_eq!(
            serde_json::from_value::<Entry>(upgraded(before)).unwrap(),
            Entry::Finished {
                evaluated: 2,
                not_readable: 0,
                fired: 1,
                outcome: RunOutcome::Completed,
            }
        );
    }
}
