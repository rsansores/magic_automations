//! A run as its log tells it, folded from its entries the way the Vue
//! package's `runsOf` folds them (`vue/src/core/log.ts`): what set it off,
//! each row it decided, what became of each job, and how it ended. The
//! fold is the package's, and its JSON is the package's `RunView`, field
//! for field: the contract test holds the two to one fixture.
//!
//! And a run in a list, read with no more than a page of runs' worth of
//! statements: how it started and ended, and what became of each of its
//! jobs last ([`Engine::run_summaries`]).

use super::log::{plain, Read, COLUMNS};
use super::{
    Cause, Cost, Delivery, Engine, Entry, Error, Guard, Job, JobId, LogEntry, Outcome, OutcomeKind,
    RuleId, RunId, RunOutcome,
};
use crate::value::rfc3339 as moment;
use crate::Value;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::time::SystemTime;

/// A run, as its log tells it ([`RunView::of`]). Serialized as the Vue
/// package's `RunView`, its names in camelCase: `started` and `finished`
/// in milliseconds since the epoch, every other moment in RFC 3339.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RunView {
    /// The run.
    pub run: RunId,
    /// Its rule.
    pub rule: RuleId,
    /// The version that ran.
    pub version: i32,
    /// What set it off; none when its entries do not hold its start.
    pub cause: Option<Cause>,
    /// When it started; none when its entries do not hold its start.
    #[serde(serialize_with = "millis::optional")]
    pub started: Option<SystemTime>,
    /// When it ended; none while it runs, or when its entries do not hold
    /// its end.
    #[serde(serialize_with = "millis::optional")]
    pub finished: Option<SystemTime>,
    /// How it ended; none while it runs.
    pub outcome: Option<RunOutcome>,
    /// How many rows its condition was evaluated for, once it ended.
    pub evaluated: Option<u64>,
    /// How many rows it names it could not read, once it ended.
    pub not_readable: Option<u64>,
    /// How many rows fired, once it ended.
    pub fired: Option<u64>,
    /// Each row it decided, in the order its first entry came.
    pub rows: Vec<RowView>,
    /// What the AI cost, its condition and its answers together.
    pub cost: Cost,
    /// The entries that are about no row and are no start or end.
    pub other: Vec<LogEntry>,
    /// Whether the entries hold only what was logged after its start —
    /// what became of its jobs, a page of a rule's log later than the run:
    /// it is not known to be running.
    pub partial: bool,
}

/// One row of a run, decided.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct RowView {
    /// The row, by its primary key.
    #[serde(serialize_with = "plain::key")]
    pub key: Vec<Value>,
    /// The key as one text: the JSON of its values, as the package's
    /// `keyId` writes it.
    pub id: String,
    /// The facts read, by path, as the log keeps them.
    pub facts: BTreeMap<String, serde_json::Value>,
    /// Whether the condition held; none before it was evaluated.
    pub holds: Option<bool>,
    /// Why it could not be evaluated.
    pub error: Option<String>,
    /// That it could not be read: the rule's reader may not see it, or it
    /// is gone. Its condition was not evaluated.
    pub not_readable: bool,
    /// What the AI said of it.
    pub ai: Option<AiView>,
    /// That what the AI said of it in this window to another run stands,
    /// and whether it held.
    pub asked_before: Option<bool>,
    /// Why the AI could not be asked.
    pub ask_failed: Option<String>,
    /// The guard that held it back.
    pub held: Option<Guard>,
    /// The firing: its window and jobs.
    pub fired: Option<FiredView>,
    /// That another sweep found it entered the state first.
    pub entered: bool,
    /// That it fired in this window already: the window that did.
    pub repeated: Option<String>,
    /// What became of each of its jobs, in the order each was first named.
    pub jobs: Vec<JobView>,
}

/// What the AI said of a row.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct AiView {
    /// Whether it held: a yes of at least the threshold.
    pub holds: bool,
    /// The AI's yes or no.
    pub answer: bool,
    /// How sure it said it was.
    pub confidence: f64,
    /// The least confidence of a yes that fires.
    pub threshold: f64,
    /// What it extracted.
    pub fields: BTreeMap<String, String>,
    /// What it cost.
    pub cost: Cost,
}

/// A row's firing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FiredView {
    /// Its window, in its idempotency key.
    pub window: String,
    /// Its jobs, one per action.
    pub jobs: Vec<JobId>,
}

/// What became of one job.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobView {
    /// The job.
    pub job: JobId,
    /// The action's place in the rule; empty until an entry says it.
    pub step: String,
    /// Its kind (`send`, `notify`…); empty until an entry says it.
    pub action: String,
    /// Each outcome logged, in order.
    pub outcomes: Vec<Outcome>,
    /// The last of them: where the job stands.
    pub outcome: Option<Outcome>,
    /// When a message of it waits for the quiet hours to end.
    #[serde(serialize_with = "moment::optional")]
    pub quiet_until: Option<SystemTime>,
    /// How far the message it sent has got, as its provider told: the
    /// furthest status logged, which never goes back — but for a job
    /// retried by hand, whose new message starts afresh.
    pub delivery: Option<DeliveryView>,
    /// Each entry of the log about it that is no delivery, in order: when
    /// it waited for the quiet hours and each outcome, with the moment of
    /// each, for a view that lays a row's jobs out on one line of time.
    pub history: Vec<JobMoment>,
}

/// An entry of the log about a job: a wait for the quiet hours, or an
/// outcome.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobMoment {
    /// The entry's id: the entries of a run are in its order.
    pub id: i64,
    /// When it was logged.
    #[serde(with = "moment")]
    pub at: SystemTime,
    /// The outcome; none for a wait for the quiet hours.
    pub outcome: Option<Outcome>,
    /// Until when its message waits for the quiet hours; none for an
    /// outcome.
    #[serde(serialize_with = "moment::optional")]
    pub quiet_until: Option<SystemTime>,
}

/// How far a job's message has got.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct DeliveryView {
    /// Its status.
    pub status: Delivery,
    /// The provider's id of the message.
    pub message_id: String,
    /// When it got there, as the provider says, where it does.
    #[serde(serialize_with = "moment::optional")]
    pub at: Option<SystemTime>,
    /// Why it failed, in the provider's words.
    pub reason: Option<String>,
}

impl RunView {
    /// Each run of `entries`, in the order its first entry comes — a page
    /// of a rule's log ([`Engine::rule_log`]) holds several, the latest
    /// first — each run's entries read in the order of their ids.
    pub fn runs_of(entries: &[LogEntry]) -> Vec<RunView> {
        let mut sorted: Vec<&LogEntry> = entries.iter().collect();
        sorted.sort_by_key(|e| e.id);
        let mut runs: Vec<(RunView, HashMap<String, usize>)> = Vec::new();
        let mut at: HashMap<RunId, usize> = HashMap::new();
        for entry in sorted {
            let i = *at.entry(entry.run).or_insert_with(|| {
                runs.push((RunView::new(entry), HashMap::new()));
                runs.len() - 1
            });
            let (view, rows) = &mut runs[i];
            view.apply(rows, entry);
        }
        for (view, _) in &mut runs {
            view.partial = view.started.is_none() && view.outcome.is_none();
        }
        let mut order: HashMap<RunId, usize> = HashMap::new();
        for (i, entry) in entries.iter().enumerate() {
            order.entry(entry.run).or_insert(i);
        }
        let mut views: Vec<RunView> = runs.into_iter().map(|(view, _)| view).collect();
        views.sort_by_key(|view| order[&view.run]);
        views
    }

    /// The first run of `entries` ([`RunView::runs_of`]): the log of one
    /// run ([`Engine::log`]) is one.
    pub fn of(entries: &[LogEntry]) -> Option<RunView> {
        RunView::runs_of(entries).into_iter().next()
    }

    fn new(entry: &LogEntry) -> RunView {
        RunView {
            run: entry.run,
            rule: entry.rule,
            version: entry.version,
            cause: None,
            started: None,
            finished: None,
            outcome: None,
            evaluated: None,
            not_readable: None,
            fired: None,
            rows: Vec::new(),
            cost: Cost::default(),
            other: Vec::new(),
            partial: false,
        }
    }

    /// Folds `entry` in; `rows` says where each row is in `self.rows`.
    fn apply(&mut self, rows: &mut HashMap<String, usize>, entry: &LogEntry) {
        match &entry.entry {
            Entry::Triggered { by } => {
                self.cause = Some(by.clone());
                self.started = Some(entry.at);
                return;
            }
            Entry::Finished {
                evaluated,
                not_readable,
                fired,
                outcome,
            } => {
                self.finished = Some(entry.at);
                self.outcome = Some(outcome.clone());
                self.evaluated = Some(*evaluated);
                self.not_readable = Some(*not_readable);
                self.fired = Some(*fired);
                return;
            }
            _ => {}
        }
        let Some(key) = &entry.key else {
            self.other.push(entry.clone());
            return;
        };
        let id = key_id(key);
        let i = *rows.entry(id.clone()).or_insert_with(|| {
            self.rows.push(RowView::new(key.clone(), id));
            self.rows.len() - 1
        });
        let row = &mut self.rows[i];
        match &entry.entry {
            Entry::Evaluated {
                holds,
                facts,
                error,
            } => {
                row.holds = Some(*holds);
                row.facts = facts.clone();
                row.error = error.clone();
            }
            Entry::NotReadable => row.not_readable = true,
            Entry::Asked {
                holds,
                answer,
                confidence,
                threshold,
                fields,
                cost,
            } => {
                row.ai = Some(AiView {
                    holds: *holds,
                    answer: *answer,
                    confidence: *confidence,
                    threshold: *threshold,
                    fields: fields.clone(),
                    cost: *cost,
                });
                self.cost = added(self.cost, *cost);
            }
            Entry::AskedBefore { holds } => row.asked_before = Some(*holds),
            Entry::AskFailed { reason } => row.ask_failed = Some(reason.clone()),
            Entry::Held { guard } => row.held = Some(guard.clone()),
            Entry::Fired { window, jobs } => {
                row.fired = Some(FiredView {
                    window: window.clone(),
                    jobs: jobs.clone(),
                });
                for job in jobs {
                    row.job(*job);
                }
            }
            Entry::Entered => row.entered = true,
            Entry::Repeated { window } => row.repeated = Some(window.clone()),
            Entry::Quiet {
                job,
                step,
                action,
                until,
            } => {
                let job = row.job(*job);
                job.quiet_until = Some(*until);
                if job.step.is_empty() {
                    job.step.clone_from(step);
                }
                if job.action.is_empty() {
                    job.action.clone_from(action);
                }
                job.history.push(JobMoment {
                    id: entry.id,
                    at: entry.at,
                    outcome: None,
                    quiet_until: Some(*until),
                });
            }
            Entry::Delivery {
                job,
                step,
                status,
                message_id,
                at,
                reason,
            } => {
                let job = row.job(*job);
                if job.step.is_empty() {
                    job.step.clone_from(step);
                }
                let now = job.delivery.as_ref().map(|d| rank(d.status));
                if now.is_none_or(|now| rank(*status) > now) {
                    job.delivery = Some(DeliveryView {
                        status: *status,
                        message_id: message_id.clone(),
                        at: *at,
                        reason: reason.clone(),
                    });
                }
            }
            Entry::Action {
                job,
                step,
                action,
                outcome,
            } => {
                let job = row.job(*job);
                job.step.clone_from(step);
                job.action.clone_from(action);
                job.outcomes.push(outcome.clone());
                job.outcome = Some(outcome.clone());
                job.history.push(JobMoment {
                    id: entry.id,
                    at: entry.at,
                    outcome: Some(outcome.clone()),
                    quiet_until: None,
                });
                // Retried by hand (attempt 0): it sends a new message, whose
                // status starts afresh.
                if let Outcome::Retrying { attempt: 0, .. } = outcome {
                    job.delivery = None;
                }
                if let Outcome::Done {
                    cost: Some(cost), ..
                } = outcome
                {
                    self.cost = added(self.cost, *cost);
                }
            }
            Entry::Triggered { .. } | Entry::Finished { .. } => {}
        }
    }
}

impl RowView {
    fn new(key: Vec<Value>, id: String) -> RowView {
        RowView {
            key,
            id,
            facts: BTreeMap::new(),
            holds: None,
            error: None,
            not_readable: false,
            ai: None,
            asked_before: None,
            ask_failed: None,
            held: None,
            fired: None,
            entered: false,
            repeated: None,
            jobs: Vec::new(),
        }
    }

    /// Its job `id`, added when it is not there yet.
    fn job(&mut self, id: JobId) -> &mut JobView {
        let i = match self.jobs.iter().position(|j| j.job == id) {
            Some(i) => i,
            None => {
                self.jobs.push(JobView {
                    job: id,
                    step: String::new(),
                    action: String::new(),
                    outcomes: Vec::new(),
                    outcome: None,
                    quiet_until: None,
                    delivery: None,
                    history: Vec::new(),
                });
                self.jobs.len() - 1
            }
        };
        &mut self.jobs[i]
    }
}

/// Where a status is in the order a message goes through them, as the
/// package ranks them: one the package does not know of ranks lowest.
fn rank(status: Delivery) -> i8 {
    match status {
        Delivery::Sent => 0,
        Delivery::Failed => 1,
        Delivery::Delivered => 2,
        Delivery::Read => 3,
    }
}

fn added(cost: Cost, more: Cost) -> Cost {
    Cost {
        input_tokens: cost.input_tokens + more.input_tokens,
        output_tokens: cost.output_tokens + more.output_tokens,
        amount: cost.amount + more.amount,
    }
}

/// A key as one text, as the package's `keyId` writes it: its values as
/// JSON, as JavaScript's `JSON.stringify` writes what `JSON.parse` read of
/// them — every number a double, written as JavaScript writes one. An
/// integer past 2^53 is the double nearest it, in both folds: two such
/// keys a double does not tell apart are one row.
fn key_id(key: &[Value]) -> String {
    let values: Vec<String> = key
        .iter()
        .map(|value| match value {
            Value::Int(i) => js_number(*i as f64),
            Value::Double(d) => js_number(*d),
            other => super::log::json(other).to_string(),
        })
        .collect();
    format!("[{}]", values.join(","))
}

/// `n` as JavaScript writes a number: its shortest digits, with no
/// exponent from 10^-6 up to 10^21, and `null` for what is no number, as
/// `JSON.stringify` writes it.
fn js_number(n: f64) -> String {
    if !n.is_finite() {
        return "null".to_owned();
    }
    if n == 0.0 {
        return "0".to_owned();
    }
    let scientific = format!("{:e}", n.abs());
    let (mantissa, exponent) = scientific
        .split_once('e')
        .expect("`{:e}` writes an exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let point = exponent.parse::<i32>().expect("an exponent") + 1;
    let written = if k <= point && point <= 21 {
        format!("{digits}{}", "0".repeat((point - k) as usize))
    } else if 0 < point && point <= 21 {
        let (whole, fraction) = digits.split_at(point as usize);
        format!("{whole}.{fraction}")
    } else if -6 < point && point <= 0 {
        format!("0.{}{digits}", "0".repeat(-point as usize))
    } else {
        let (first, rest) = digits.split_at(1);
        let e = point - 1;
        let sign = if e < 0 { '-' } else { '+' };
        if rest.is_empty() {
            format!("{first}e{sign}{}", e.abs())
        } else {
            format!("{first}.{rest}e{sign}{}", e.abs())
        }
    };
    if n < 0.0 {
        format!("-{written}")
    } else {
        written
    }
}

/// A moment in milliseconds since the epoch, as JavaScript's `Date.parse`
/// reads its RFC 3339: `#[serde(serialize_with = …)]`.
mod millis {
    use serde::Serializer;
    use std::time::SystemTime;

    pub(super) fn optional<S: Serializer>(
        time: &Option<SystemTime>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match time {
            Some(time) => s.serialize_some(&of(*time)),
            None => s.serialize_none(),
        }
    }

    pub(super) fn of(time: SystemTime) -> i64 {
        crate::value::micros(time).div_euclid(1000)
    }
}

/// A run in a list ([`Engine::run_summaries`]): how it started and ended,
/// and how many of its jobs ended how — of a size that does not grow with
/// the rows the run decided nor with the jobs it made.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct RunSummary {
    /// The run.
    pub run: RunId,
    /// Its rule.
    pub rule: RuleId,
    /// The version that ran.
    pub version: i32,
    /// When the first of its entries the log still keeps was logged: its
    /// start, unless the log no longer has it.
    #[serde(with = "moment")]
    pub first: SystemTime,
    /// What set it off; none when its start is no longer in the log.
    pub cause: Option<Cause>,
    /// When it started; none when its start is no longer in the log.
    #[serde(serialize_with = "moment::optional")]
    pub started: Option<SystemTime>,
    /// When it ended; none while it runs.
    #[serde(serialize_with = "moment::optional")]
    pub finished: Option<SystemTime>,
    /// How it ended; none while it runs.
    pub outcome: Option<RunOutcome>,
    /// How many rows its condition was evaluated for, once it ended.
    pub evaluated: Option<u64>,
    /// How many rows it names it could not read, once it ended.
    pub not_readable: Option<u64>,
    /// How many rows fired, once it ended.
    pub fired: Option<u64>,
    /// How many of its jobs that have ended ended each way, by the kind of
    /// their last outcome (in JSON its name: `done`, `dead`…); a job not
    /// ended yet is counted in `unfinished` alone, and a job with no
    /// outcome logged in neither.
    pub ended: BTreeMap<OutcomeKind, u64>,
    /// How many of its jobs have not ended yet: they wait to run, run, or
    /// wait for an answer or a moment.
    pub unfinished: u64,
    /// The first of its ended jobs, in the order each first had an outcome,
    /// whose last outcome is `dead`: what failed for good.
    pub failed: Option<JobSummary>,
}

/// The jobs a run made, as [`Engine::run_jobs`] reads them: its first
/// jobs by id, as many as asked.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct RunJobs {
    /// The run.
    pub run: RunId,
    /// Its jobs, by id: the first, as many as asked.
    pub jobs: Vec<Job>,
    /// Whether it made more than those: they are read by asking it alone
    /// with a larger limit.
    pub more: bool,
}

/// What became of a job last, as a run in a list says it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct JobSummary {
    /// The job.
    pub job: JobId,
    /// The action's place in the rule.
    pub step: String,
    /// Its kind (`send`, `notify`…).
    pub action: String,
    /// Its last outcome.
    pub outcome: Outcome,
    /// When that was logged.
    #[serde(with = "moment")]
    pub at: SystemTime,
}

impl RunSummary {
    /// The summary of a run's log — `entries`, of one run, as
    /// [`Engine::log`] reads them — with `unfinished` its jobs that have
    /// not ended yet: what [`Engine::run_summaries`] reads of the database
    /// without the log. None for no entry.
    #[must_use]
    pub fn of(entries: &[LogEntry], unfinished: &[JobId]) -> Option<RunSummary> {
        let mut entries: Vec<&LogEntry> = entries.iter().collect();
        entries.sort_by_key(|e| e.id);
        let mut summary = RunSummary::opened(entries.first()?);
        summary.unfinished = unfinished.len() as u64;
        // Each job's last outcome, in the order each first had one.
        let mut last: Vec<(JobId, &LogEntry)> = Vec::new();
        for entry in entries {
            summary.read(entry);
            if let Entry::Action { job, .. } = &entry.entry {
                match last.iter_mut().find(|(known, _)| known == job) {
                    Some(known) => known.1 = entry,
                    None => last.push((*job, entry)),
                }
            }
        }
        for (job, entry) in last {
            if unfinished.contains(&job) {
                continue;
            }
            let Some(ended) = JobSummary::of(entry) else {
                continue;
            };
            *summary.ended.entry(ended.outcome.kind()).or_default() += 1;
            if summary.failed.is_none() && matches!(ended.outcome, Outcome::Dead { .. }) {
                summary.failed = Some(ended);
            }
        }
        Some(summary)
    }

    /// A summary of the run `first` is the first entry of, with nothing
    /// else read yet.
    fn opened(first: &LogEntry) -> RunSummary {
        RunSummary {
            run: first.run,
            rule: first.rule,
            version: first.version,
            first: first.at,
            cause: None,
            started: None,
            finished: None,
            outcome: None,
            evaluated: None,
            not_readable: None,
            fired: None,
            ended: BTreeMap::new(),
            unfinished: 0,
            failed: None,
        }
    }

    /// What `entry` says of the run's start or end.
    fn read(&mut self, entry: &LogEntry) {
        match &entry.entry {
            Entry::Triggered { by } => {
                self.cause = Some(by.clone());
                self.started = Some(entry.at);
            }
            Entry::Finished {
                evaluated,
                not_readable,
                fired,
                outcome,
            } => {
                self.finished = Some(entry.at);
                self.outcome = Some(outcome.clone());
                self.evaluated = Some(*evaluated);
                self.not_readable = Some(*not_readable);
                self.fired = Some(*fired);
            }
            _ => {}
        }
    }
}

impl JobSummary {
    /// The job an action's `entry` says the outcome of.
    fn of(entry: &LogEntry) -> Option<JobSummary> {
        let Entry::Action {
            job,
            step,
            action,
            outcome,
        } = &entry.entry
        else {
            return None;
        };
        Some(JobSummary {
            job: *job,
            step: step.clone(),
            action: action.clone(),
            outcome: outcome.clone(),
            at: entry.at,
        })
    }
}

/// A row of a page's job tallies: a run and the name of its jobs' last
/// outcome (none for those not ended) and how many; or, with the columns
/// of a log row, the job that failed first.
type Tally = (
    i64,
    Option<String>,
    i64,
    Option<i64>,
    Option<chrono::DateTime<chrono::Utc>>,
    Option<i64>,
    Option<i32>,
    Option<String>,
    Option<sqlx::types::Json<serde_json::Value>>,
);

impl Engine {
    /// Each of `runs` of `rule` as a list shows it ([`RunSummary`]), in
    /// the order of `runs`; a run of another rule, or with nothing logged,
    /// is left out. Two statements for the whole page, each bounded by the
    /// runs asked and read through the indexes of the schema's version 7:
    /// the runs' starts, ends and first entries, a few rows a run; and
    /// their jobs' last outcomes, counted in the database, with the first
    /// that failed — what it reads grows with the jobs a run made, never
    /// with the rows it decided, and what it answers with neither.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn run_summaries(
        &self,
        rule: RuleId,
        runs: &[RunId],
    ) -> Result<Vec<RunSummary>, Error> {
        let ids: Vec<i64> = runs.iter().map(|r| r.0).collect();
        // Each run's start and end (`log_run_ends`), and its first entry
        // the log keeps (`log_run`, one row a run).
        let rows: Vec<Read> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM magic_automations.log \
              WHERE rule_id = $1 AND run = ANY($2) \
                AND entry->>'kind' IN ('triggered', 'finished') \
             UNION ALL \
             SELECT f.* FROM unnest($2::bigint[]) AS r(run) \
              CROSS JOIN LATERAL (SELECT {COLUMNS} FROM magic_automations.log l \
                                   WHERE l.run = r.run ORDER BY l.id LIMIT 1) f \
              WHERE f.rule_id = $1"
        ))
        .bind(rule.0)
        .bind(&ids)
        .fetch_all(self.pool())
        .await?;
        // Each ended job's last outcome (`log_run_actions`) counted by its
        // name, the first that failed for good, and the jobs not ended
        // (`jobs_run`) counted.
        let tallies: Vec<Tally> = sqlx::query_as(
            "WITH open AS ( \
                 SELECT run, id FROM magic_automations.jobs \
                  WHERE rule_id = $1 AND run = ANY($2) \
                    AND state IN ('pending', 'running', 'waiting')), \
             last AS ( \
                 SELECT DISTINCT ON (l.run, l.entry->>'job') \
                        l.id, l.at, l.run, l.rule_id, l.version, l.subject, l.entry, \
                        min(l.id) OVER w AS first_id \
                   FROM magic_automations.log l \
                  WHERE l.rule_id = $1 AND l.run = ANY($2) AND l.entry->>'kind' = 'action' \
                    AND NOT EXISTS (SELECT 1 FROM open o \
                                     WHERE o.id = (l.entry->>'job')::bigint) \
                 WINDOW w AS (PARTITION BY l.run, l.entry->>'job') \
                  ORDER BY l.run, l.entry->>'job', l.id DESC) \
             SELECT run, coalesce(entry->'outcome'->>'outcome', '?'), count(*), \
                    NULL::bigint, NULL::timestamptz, NULL::bigint, NULL::int, NULL::text, \
                    NULL::jsonb \
               FROM last GROUP BY 1, 2 \
             UNION ALL \
             SELECT run, NULL, count(*), NULL, NULL, NULL, NULL, NULL, NULL \
               FROM open GROUP BY run \
             UNION ALL \
             (SELECT DISTINCT ON (run) run, NULL, 0, id, at, rule_id, version, subject, entry \
                FROM last WHERE entry->'outcome'->>'outcome' = 'dead' \
               ORDER BY run, first_id)",
        )
        .bind(rule.0)
        .bind(&ids)
        .fetch_all(self.pool())
        .await?;
        let mut by_run: HashMap<RunId, RunSummary> = HashMap::new();
        let mut entries = super::log::entries(rows)?;
        entries.sort_by_key(|e| e.id);
        entries.dedup_by_key(|e| e.id);
        for entry in &entries {
            by_run
                .entry(entry.run)
                .or_insert_with(|| RunSummary::opened(entry))
                .read(entry);
        }
        for (run, name, count, id, at, rule_id, version, subject, entry) in tallies {
            let Some(summary) = by_run.get_mut(&RunId(run)) else {
                continue;
            };
            let count = u64::try_from(count).unwrap_or_default();
            match (name, id, at, rule_id, version, entry) {
                (_, Some(id), Some(at), Some(rule_id), Some(version), Some(entry)) => {
                    let read = (id, at, run, rule_id, version, subject, entry);
                    let failed = super::log::entries(vec![read])?;
                    summary.failed = failed.first().and_then(JobSummary::of);
                }
                (Some(name), ..) => {
                    let kind = serde_json::from_value(serde_json::Value::String(name))
                        .map_err(|e| Error::Database(sqlx::Error::Decode(Box::new(e))))?;
                    summary.ended.insert(kind, count);
                }
                (None, ..) => summary.unfinished = count,
            }
        }
        Ok(runs.iter().filter_map(|run| by_run.remove(run)).collect())
    }

    /// The jobs each of `runs` of `rule` made, whatever became of them:
    /// where each sits in the rule, and whether it has ended. One
    /// [`RunJobs`] per run asked, in the order of `runs` (a run asked twice
    /// answered once), each with its first `limit` jobs by id and whether
    /// it made more — read on by asking that run alone with a larger limit.
    /// One statement, bounded by the runs asked and `limit`, through the
    /// index of the schema's version 7 by rule and run. A job the engine
    /// pruned ([`Engine::prune`]) is not among them.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn run_jobs(
        &self,
        rule: RuleId,
        runs: &[RunId],
        limit: u32,
    ) -> Result<Vec<RunJobs>, Error> {
        let mut asked: Vec<RunId> = Vec::with_capacity(runs.len());
        for run in runs {
            if !asked.contains(run) {
                asked.push(*run);
            }
        }
        let ids: Vec<i64> = asked.iter().map(|r| r.0).collect();
        let mut jobs: HashMap<RunId, Vec<Job>> = HashMap::new();
        for job in super::jobs::of_runs(self.pool(), rule, &ids, limit).await? {
            jobs.entry(job.run).or_default().push(job);
        }
        let limit = usize::try_from(limit).unwrap_or(usize::MAX);
        Ok(asked
            .into_iter()
            .map(|run| {
                let mut jobs = jobs.remove(&run).unwrap_or_default();
                let more = jobs.len() > limit;
                jobs.truncate(limit);
                RunJobs { run, jobs, more }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(seconds: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_115_600 + seconds)
    }

    fn entry(id: i64, run: i64, key: Option<i64>, entry: Entry) -> LogEntry {
        LogEntry {
            id,
            at: at(id as u64),
            run: RunId(run),
            rule: RuleId(1),
            version: 3,
            key: key.map(|k| vec![Value::Int(k)]),
            entry,
        }
    }

    fn action(job: i64, outcome: Outcome) -> Entry {
        Entry::Action {
            job: JobId(job),
            step: "0".into(),
            action: "send".into(),
            outcome,
        }
    }

    fn done() -> Outcome {
        Outcome::Done {
            result: None,
            cost: None,
        }
    }

    #[test]
    fn runs_come_in_the_order_of_their_first_entry_and_read_in_the_order_of_ids() {
        let entries = [
            entry(9, 42, Some(1), action(5, done())),
            entry(
                3,
                41,
                None,
                Entry::Triggered {
                    by: Cause::Manual {
                        request: "r".into(),
                        by: None,
                    },
                },
            ),
            entry(
                8,
                42,
                Some(1),
                Entry::Quiet {
                    job: JobId(5),
                    step: "0".into(),
                    action: "send".into(),
                    until: at(60),
                },
            ),
        ];
        let runs = RunView::runs_of(&entries);
        assert_eq!(
            runs.iter().map(|r| r.run).collect::<Vec<_>>(),
            [RunId(42), RunId(41)]
        );
        let job = &runs[0].rows[0].jobs[0];
        assert_eq!(job.quiet_until, Some(at(60)));
        assert_eq!(job.outcome, Some(done()));
        assert_eq!(job.history.iter().map(|m| m.id).collect::<Vec<_>>(), [8, 9]);
        assert!(runs[0].partial);
        assert!(!runs[1].partial);
        assert_eq!(RunView::of(&[]), None);
    }

    #[test]
    fn a_quiet_entry_logged_before_0_26_leaves_the_step_to_the_outcome() {
        let entries = [entry(
            1,
            41,
            Some(1),
            Entry::Quiet {
                job: JobId(5),
                step: String::new(),
                action: String::new(),
                until: at(60),
            },
        )];
        let job = &RunView::of(&entries).unwrap().rows[0].jobs[0];
        assert_eq!((job.step.as_str(), job.action.as_str()), ("", ""));
        let entries = [entries[0].clone(), entry(2, 41, Some(1), action(5, done()))];
        let job = &RunView::of(&entries).unwrap().rows[0].jobs[0];
        assert_eq!((job.step.as_str(), job.action.as_str()), ("0", "send"));
    }

    #[test]
    fn a_key_is_one_text_as_javascript_writes_it() {
        assert_eq!(
            key_id(&[Value::Int(1), Value::String("a".into())]),
            r#"[1,"a"]"#
        );
        assert_eq!(key_id(&[Value::Double(2.0)]), "[2]");
        assert_eq!(key_id(&[Value::Double(2.5)]), "[2.5]");
        assert_eq!(key_id(&[]), "[]");
        // What `JSON.stringify(JSON.parse(…))` answers of each, in Node.
        for (value, javascript) in [
            (Value::Int(9_007_199_254_740_993), "9007199254740992"),
            (Value::Int(i64::MAX), "9223372036854776000"),
            (Value::Int(i64::MIN), "-9223372036854776000"),
            (Value::Double(1e15), "1000000000000000"),
            (Value::Double(1e21), "1e+21"),
            (Value::Double(1.5e-7), "1.5e-7"),
            (Value::Double(0.000001), "0.000001"),
            (
                Value::Double(123_456_789_012_345_680_000.0),
                "123456789012345680000",
            ),
            (Value::Double(1e300), "1e+300"),
            (Value::Double(-0.0), "0"),
            (Value::Double(5e-324), "5e-324"),
            (Value::Double(-1.25e-9), "-1.25e-9"),
            (Value::Double(f64::NAN), "null"),
        ] {
            assert_eq!(key_id(&[value]), format!("[{javascript}]"));
        }
        assert_eq!(
            key_id(&[
                Value::String("a\"\u{1}é".into()),
                Value::Bool(true),
                Value::Null
            ]),
            r#"["a\"\u0001é",true,null]"#
        );
    }

    #[test]
    fn a_moment_in_milliseconds_is_truncated_as_javascript_reads_it() {
        let moment = SystemTime::UNIX_EPOCH + Duration::from_micros(1_500);
        assert_eq!(millis::of(moment), 1);
    }

    #[test]
    fn a_summary_counts_each_jobs_last_outcome_and_names_the_first_that_failed() {
        let dead = |reason: &str| Outcome::Dead {
            reason: reason.into(),
        };
        let entries = [
            entry(
                1,
                41,
                None,
                Entry::Triggered {
                    by: Cause::Sweep { tick: at(0) },
                },
            ),
            entry(2, 41, Some(1), action(7, Outcome::StillHolds)),
            entry(3, 41, Some(2), action(8, dead("first"))),
            entry(4, 41, Some(3), action(6, dead("second"))),
            entry(5, 41, Some(1), action(7, done())),
            entry(6, 41, Some(4), action(9, dead("not ended: retried"))),
            entry(
                7,
                41,
                None,
                Entry::Finished {
                    evaluated: 4,
                    not_readable: 0,
                    fired: 4,
                    outcome: RunOutcome::Completed,
                },
            ),
        ];
        let summary = RunSummary::of(&entries, &[JobId(9), JobId(10)]).unwrap();
        assert_eq!((summary.first, summary.started), (at(1), Some(at(1))));
        assert_eq!(summary.finished, Some(at(7)));
        assert_eq!(summary.fired, Some(4));
        assert_eq!(
            summary.ended,
            BTreeMap::from([(OutcomeKind::Done, 1), (OutcomeKind::Dead, 2)])
        );
        assert_eq!(summary.unfinished, 2);
        let failed = summary.failed.unwrap();
        assert_eq!(
            (failed.job, failed.outcome, failed.at),
            (JobId(8), dead("first"), at(3)),
            "the first to have an outcome of those that failed"
        );
        assert_eq!(RunSummary::of(&[], &[]), None);
    }

    #[test]
    fn a_run_whose_start_is_gone_is_summarized_from_its_first_entry_kept() {
        let entries = [
            entry(9, 41, Some(1), action(7, done())),
            entry(4, 41, Some(1), action(7, Outcome::StillHolds)),
        ];
        let summary = RunSummary::of(&entries, &[]).unwrap();
        assert_eq!(
            (summary.first, summary.started, summary.cause),
            (at(4), None, None),
            "the earliest entry, not its job's last"
        );
        assert_eq!(summary.ended, BTreeMap::from([(OutcomeKind::Done, 1)]));
    }
}
