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
    Cause, Cost, Delivery, Engine, Entry, Error, Guard, Job, JobId, LogEntry, Outcome, RuleId,
    RunId, RunOutcome,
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
/// JSON, a whole double without its decimals, as JavaScript writes one.
fn key_id(key: &[Value]) -> String {
    let values = key.iter().map(|value| match value {
        Value::Double(d) if d.fract() == 0.0 && d.abs() < 1e15 => {
            serde_json::Value::from(*d as i64)
        }
        other => super::log::json(other),
    });
    serde_json::Value::Array(values.collect()).to_string()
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

/// A run in a list ([`Engine::run_summaries`]): how it started and ended
/// and what became of each of its jobs last, without the rows it decided.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct RunSummary {
    /// The run.
    pub run: RunId,
    /// Its rule.
    pub rule: RuleId,
    /// The version that ran.
    pub version: i32,
    /// When its first entry read was logged: its start, but for a run whose
    /// start is no longer in the log.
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
    /// What became of each of its jobs last, in the order each first had
    /// an outcome; a job with none yet is not among them.
    pub jobs: Vec<JobSummary>,
    /// Its jobs that have not ended yet: they wait to run, run, or wait for
    /// an answer or a moment — those with no outcome yet among them.
    pub unfinished: Vec<JobId>,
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
    /// The summary of `entries`, one run's start and end and each job's
    /// last outcome, each job where it first acted.
    fn of(entries: &[LogEntry], unfinished: Vec<JobId>) -> Option<RunSummary> {
        let first = entries.first()?;
        let mut summary = RunSummary {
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
            jobs: Vec::new(),
            unfinished,
        };
        for entry in entries {
            match &entry.entry {
                Entry::Triggered { by } => {
                    summary.cause = Some(by.clone());
                    summary.started = Some(entry.at);
                }
                Entry::Finished {
                    evaluated,
                    not_readable,
                    fired,
                    outcome,
                } => {
                    summary.finished = Some(entry.at);
                    summary.outcome = Some(outcome.clone());
                    summary.evaluated = Some(*evaluated);
                    summary.not_readable = Some(*not_readable);
                    summary.fired = Some(*fired);
                }
                Entry::Action {
                    job,
                    step,
                    action,
                    outcome,
                } => {
                    let last = JobSummary {
                        job: *job,
                        step: step.clone(),
                        action: action.clone(),
                        outcome: outcome.clone(),
                        at: entry.at,
                    };
                    match summary.jobs.iter_mut().find(|j| j.job == *job) {
                        Some(known) => *known = last,
                        None => summary.jobs.push(last),
                    }
                }
                _ => {}
            }
        }
        Some(summary)
    }
}

impl Engine {
    /// Each of `runs` of `rule` as a list shows it ([`RunSummary`]), in
    /// the order of `runs`; a run of another rule, or with nothing logged,
    /// is left out. Two statements for the whole page: the starts, ends
    /// and each job's last outcome, and the jobs not ended.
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
        // A run's start and end, and each of its jobs' last outcome, where
        // the job first had one.
        let rows: Vec<Read> = sqlx::query_as(&format!(
            "SELECT {COLUMNS} FROM ( \
                 SELECT {COLUMNS}, id AS first FROM magic_automations.log \
                  WHERE rule_id = $1 AND run = ANY($2) \
                    AND entry->>'kind' IN ('triggered', 'finished') \
                 UNION ALL \
                 (SELECT DISTINCT ON (run, entry->>'job') {COLUMNS}, \
                         min(id) OVER (PARTITION BY run, entry->>'job') AS first \
                    FROM magic_automations.log \
                   WHERE rule_id = $1 AND run = ANY($2) AND entry->>'kind' = 'action' \
                   ORDER BY run, entry->>'job', id DESC) \
             ) entries ORDER BY run, first"
        ))
        .bind(rule.0)
        .bind(&ids)
        .fetch_all(self.pool())
        .await?;
        let unfinished: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT run, id FROM magic_automations.jobs \
              WHERE rule_id = $1 AND run = ANY($2) \
                AND state IN ('pending', 'running', 'waiting') \
              ORDER BY run, id",
        )
        .bind(rule.0)
        .bind(&ids)
        .fetch_all(self.pool())
        .await?;
        let mut by_run: HashMap<RunId, Vec<LogEntry>> = HashMap::new();
        for entry in super::log::entries(rows)? {
            by_run.entry(entry.run).or_default().push(entry);
        }
        let mut waiting: HashMap<RunId, Vec<JobId>> = HashMap::new();
        for (run, job) in unfinished {
            waiting.entry(RunId(run)).or_default().push(JobId(job));
        }
        Ok(runs
            .iter()
            .filter_map(|run| {
                let entries = by_run.remove(run)?;
                RunSummary::of(&entries, waiting.remove(run).unwrap_or_default())
            })
            .collect())
    }

    /// The jobs `runs` of `rule` made, whatever became of them, by run and
    /// then by id: where each sits in the rule, and whether it has ended.
    /// A job the engine pruned ([`Engine::prune`]) is not among them.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn run_jobs(&self, rule: RuleId, runs: &[RunId]) -> Result<Vec<Job>, Error> {
        let ids: Vec<i64> = runs.iter().map(|r| r.0).collect();
        super::jobs::of_runs(self.pool(), rule, &ids).await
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
    }

    #[test]
    fn a_moment_in_milliseconds_is_truncated_as_javascript_reads_it() {
        let moment = SystemTime::UNIX_EPOCH + Duration::from_micros(1_500);
        assert_eq!(millis::of(moment), 1);
    }

    #[test]
    fn a_summary_says_each_jobs_last_outcome_where_it_first_had_one() {
        let failed = Outcome::Dead {
            reason: "no".into(),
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
            entry(3, 41, Some(2), action(8, failed.clone())),
            entry(4, 41, Some(1), action(7, done())),
            entry(
                5,
                41,
                None,
                Entry::Finished {
                    evaluated: 2,
                    not_readable: 0,
                    fired: 2,
                    outcome: RunOutcome::Completed,
                },
            ),
        ];
        let summary = RunSummary::of(&entries, vec![JobId(9)]).unwrap();
        assert_eq!(summary.started, Some(at(1)));
        assert_eq!(summary.finished, Some(at(5)));
        assert_eq!(summary.fired, Some(2));
        assert_eq!(
            summary
                .jobs
                .iter()
                .map(|j| (j.job, j.outcome.clone(), j.at))
                .collect::<Vec<_>>(),
            [(JobId(7), done(), at(4)), (JobId(8), failed, at(3))]
        );
        assert_eq!(summary.unfinished, [JobId(9)]);
        assert_eq!(RunSummary::of(&[], Vec::new()), None);
    }
}
