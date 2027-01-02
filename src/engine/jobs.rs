//! The jobs of a rule's actions: durable, retried with a growing wait when
//! they fail for a while, dead when they fail for good, and never run twice
//! — a job whose run was interrupted is given up rather than run again.

use super::log::{self, key_of, plain, Place};
use super::run::sends;
use super::template::{self, Bindings};
use super::walk::code_of;
use super::{
    time, Action, CancelCause, Channel, Content, Definition, Delivery, Document, DocumentRequest,
    Engine, Entry, Error, Execution, Failure, JobId, Notice, Origin, Outcome, Question, RuleId,
    RunId,
};
use crate::value::clamped;
use crate::value::rfc3339 as moment;
use crate::Value;
use chrono::{DateTime, Utc};
use magic_channels::{Body, Message, Template};
use serde::Serialize;
use sqlx::types::Json;
use sqlx::PgConnection;
use std::time::{Duration, SystemTime};

/// How many rows of what is kept for the sweeps one transaction takes away.
const BATCH: i64 = 10_000;

/// The rules `r` nothing is swept for: inactive, or with no schedule.
const IDLE: &str = "(NOT r.active OR r.next_tick IS NULL)";

/// Where a job is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum JobState {
    /// It runs once its time comes.
    Pending,
    /// It is running.
    Running,
    /// It asked for an approval, and waits for the answer.
    Waiting,
    /// It ran, or its approval was answered or expired.
    Done,
    /// It failed for good, or as often as it may: it runs again only when
    /// retried by hand ([`Engine::retry`]).
    Dead,
    /// It will not run: its rule was deactivated or archived, or a new
    /// version came.
    Cancelled,
}

impl JobState {
    fn as_str(self) -> &'static str {
        match self {
            JobState::Pending => "pending",
            JobState::Running => "running",
            JobState::Waiting => "waiting",
            JobState::Done => "done",
            JobState::Dead => "dead",
            JobState::Cancelled => "cancelled",
        }
    }

    fn of(text: &str) -> Option<JobState> {
        Some(match text {
            "pending" => JobState::Pending,
            "running" => JobState::Running,
            "waiting" => JobState::Waiting,
            "done" => JobState::Done,
            "dead" => JobState::Dead,
            "cancelled" => JobState::Cancelled,
            _ => return None,
        })
    }
}

/// One action of one firing.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Job {
    /// Its id.
    pub id: JobId,
    /// The rule.
    pub rule: RuleId,
    /// The version that fired it.
    pub version: i32,
    /// The run that fired it.
    pub run: RunId,
    /// The row, by its primary key.
    pub key: Vec<Value>,
    /// The firing's window: with the rule, the version, the row and the
    /// step, what makes it run once.
    pub window: String,
    /// Its place in the rule: `0`, and `0.1` for the second action of what
    /// the first runs after.
    pub step: String,
    /// The action.
    pub action: Action,
    /// Where it is in its life.
    pub state: JobState,
    /// How many times it ran.
    pub attempts: i32,
    /// When it runs, or when its approval expires.
    pub run_at: SystemTime,
    /// Why it failed last, if it did.
    pub error: Option<String>,
    /// How far the message it sent has got, as its provider told
    /// ([`Engine::record_delivery`]); `None` until a status is recorded.
    pub delivery: Option<Delivery>,
}

/// An approval that waits for an answer ([`Engine::waiting_approvals`]):
/// what an application lists for whoever answers it. Serialized for a
/// front end, its moment in RFC 3339 and the row's key as the JSON of its
/// values.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct WaitingApproval {
    /// Its job: what [`Engine::approve_in`] and [`Engine::reject_in`] answer.
    pub job: JobId,
    /// The rule that asked it.
    pub rule: RuleId,
    /// The rule's name.
    pub rule_name: String,
    /// The version of the rule that asked it.
    pub version: i32,
    /// The row it is about, by its primary key.
    #[serde(serialize_with = "plain::key")]
    #[cfg_attr(test, ts(type = "Array<unknown>"))]
    pub key: Vec<Value>,
    /// Who answers it, as its notice said.
    pub audience: String,
    /// Its notice's title.
    pub title: String,
    /// Its notice's message.
    pub message: String,
    /// When it expires, unanswered.
    #[serde(with = "moment")]
    #[cfg_attr(test, ts(type = "string"))]
    pub expires_at: SystemTime,
}

/// One firing, whose actions become jobs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Firing<'a> {
    pub(crate) rule: RuleId,
    pub(crate) version: i32,
    pub(crate) subject: &'a str,
    pub(crate) window: &'a str,
    pub(crate) run: RunId,
}

/// Which jobs of a rule a cancellation takes.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Cancel {
    /// The follow-ups and approvals that wait.
    Waiting,
    /// Every job that has not run.
    All,
}

/// Where the jobs of some actions go: their firing, the action they run
/// after if any, what their text is filled with, and whether they are made
/// cancelled, and why.
#[derive(Clone, Copy)]
pub(crate) struct Enqueue<'a> {
    pub(crate) definition: &'a Definition,
    pub(crate) firing: Firing<'a>,
    pub(crate) parent: Option<&'a str>,
    pub(crate) bindings: &'a Bindings,
    pub(crate) now: SystemTime,
    pub(crate) cancelled: Option<CancelCause>,
}

/// Makes `actions` jobs, each once: a follow-up runs when its wait is over
/// and a message when the rule's quiet hours are; a job made cancelled is
/// logged so. The jobs made, in order; none for an action that was a job
/// already.
pub(crate) async fn enqueue(
    conn: &mut PgConnection,
    to: Enqueue<'_>,
    actions: &[Action],
) -> Result<Vec<JobId>, sqlx::Error> {
    let Enqueue {
        definition,
        firing,
        parent,
        bindings,
        now,
        cancelled,
    } = to;
    let quiet = match &definition.guards.quiet_hours {
        Some(quiet) if cancelled.is_none() && sends(actions) => {
            time::quiet_until(conn, quiet, &definition.time_zone, now).await?
        }
        _ => None,
    };
    let place = Place {
        run: firing.run,
        rule: firing.rule,
        version: firing.version,
        subject: Some(firing.subject),
    };
    let mut jobs = Vec::new();
    for (i, action) in actions.iter().enumerate() {
        let step = parent.map_or_else(|| i.to_string(), |p| format!("{p}.{i}"));
        let run_at = match action {
            Action::FollowUp { after, .. } => now + after.duration(),
            Action::Send { .. } => quiet.unwrap_or(now),
            _ => now,
        };
        let id: Option<i64> = sqlx::query_scalar(
            "INSERT INTO magic_automations.jobs \
                 (rule_id, version, subject, window_key, step, run, kind, action, variables, \
                  state, run_at, created_at, finished_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, \
                     CASE WHEN $12 THEN 'cancelled' ELSE 'pending' END, $10, $11, \
                     CASE WHEN $12 THEN $11 END) \
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(firing.rule.0)
        .bind(firing.version)
        .bind(firing.subject)
        .bind(firing.window)
        .bind(&step)
        .bind(firing.run.0)
        .bind(action.kind())
        .bind(Json(action))
        .bind(Json(bindings))
        .bind(clamped(run_at))
        .bind(clamped(now))
        .bind(cancelled.is_some())
        .fetch_optional(&mut *conn)
        .await?;
        let Some(id) = id.map(JobId) else { continue };
        if let Some(cause) = cancelled {
            let entry = Entry::Action {
                job: id,
                step,
                action: action.kind().to_owned(),
                outcome: Outcome::Cancelled {
                    cause,
                    detail: None,
                },
            };
            log::write(conn, now, place, &entry).await?;
        } else if let (Action::Send { .. }, Some(until)) = (action, quiet) {
            let entry = Entry::Quiet {
                job: id,
                step,
                action: action.kind().to_owned(),
                until,
            };
            log::write(conn, now, place, &entry).await?;
        }
        jobs.push(id);
    }
    Ok(jobs)
}

/// Why the jobs of `rule` that have not run are cancelled now, if they
/// are: it is archived, or inactive. The rule is held until the
/// transaction `conn` is in ends, so that an archive or a deactivation
/// waits for what is written under it, and cancels it too.
pub(crate) async fn stopped(
    conn: &mut PgConnection,
    rule: RuleId,
) -> Result<Option<CancelCause>, sqlx::Error> {
    let state: Option<(bool, bool)> = sqlx::query_as(
        "SELECT active, archived_at IS NOT NULL FROM magic_automations.rules \
         WHERE id = $1 FOR SHARE",
    )
    .bind(rule.0)
    .fetch_optional(conn)
    .await?;
    Ok(match state {
        Some((_, true)) => Some(CancelCause::Archived),
        Some((true, false)) => None,
        Some((false, false)) | None => Some(CancelCause::Deactivated),
    })
}

/// Makes what runs after `job` jobs: cancelled, for `stopped`, when the
/// rule stopped meanwhile, as every job of it that had not run was.
async fn then_runs(
    conn: &mut PgConnection,
    job: &Claimed,
    (then, bindings): (&[Action], &Bindings),
    now: SystemTime,
    stopped: Option<CancelCause>,
) -> Result<(), sqlx::Error> {
    let to = Enqueue {
        definition: &job.definition,
        firing: job.firing(),
        parent: Some(&job.step),
        bindings,
        now,
        cancelled: stopped,
    };
    enqueue(conn, to, then).await.map(drop)
}

/// The columns of a job as [`Claimed`] reads them, of `j`, its rule `r` and
/// its version `v`.
const CLAIMED: &str = "j.id, j.rule_id, j.version, j.run, j.subject, j.window_key, j.step, \
     j.action, j.variables, j.attempts, r.owner, v.definition";

type ClaimedRow = (
    i64,
    i64,
    i32,
    i64,
    String,
    String,
    String,
    Json<Action>,
    Json<Bindings>,
    i32,
    String,
    Json<Definition>,
);

/// A job, taken to run.
#[derive(Debug, Clone)]
struct Claimed {
    id: JobId,
    rule: RuleId,
    version: i32,
    run: RunId,
    subject: String,
    window: String,
    step: String,
    action: Action,
    bindings: Bindings,
    attempts: i32,
    owner: String,
    /// The version that fired it.
    definition: Definition,
}

impl From<ClaimedRow> for Claimed {
    fn from(row: ClaimedRow) -> Self {
        let (
            id,
            rule,
            version,
            run,
            subject,
            window,
            step,
            action,
            bindings,
            attempts,
            owner,
            definition,
        ) = row;
        Claimed {
            id: JobId(id),
            rule: RuleId(rule),
            version,
            run: RunId(run),
            subject,
            window,
            step,
            action: action.0,
            bindings: bindings.0,
            attempts,
            owner,
            definition: definition.0,
        }
    }
}

impl Claimed {
    fn place(&self) -> Place<'_> {
        Place {
            run: self.run,
            rule: self.rule,
            version: self.version,
            subject: Some(&self.subject),
        }
    }

    fn firing(&self) -> Firing<'_> {
        Firing {
            rule: self.rule,
            version: self.version,
            subject: &self.subject,
            window: &self.window,
            run: self.run,
        }
    }

    fn origin(&self, subject: &str) -> Origin {
        Origin {
            rule: self.rule,
            version: self.version,
            owner: self.owner.clone(),
            subject: subject.to_owned(),
            key: key_of(&self.subject),
            idempotency_key: format!(
                "{}:{}:{}:{}:{}",
                self.rule, self.version, self.subject, self.window, self.step
            ),
            reference: Some(self.id.reference()),
        }
    }

    fn entry(&self, outcome: Outcome) -> Entry {
        Entry::Action {
            job: self.id,
            step: self.step.clone(),
            action: self.action.kind().to_owned(),
            outcome,
        }
    }
}

/// A job as its id, rule, version, run, subject, step and kind name it.
type Named = (i64, i64, i32, i64, String, String, String);

/// What a job that ran did.
struct Ran {
    outcome: Outcome,
    /// What runs after it, and with what.
    then: Option<(Vec<Action>, Bindings)>,
    /// When it waits until, for an answer.
    waits: Option<SystemTime>,
}

impl Ran {
    fn done(result: Option<serde_json::Value>) -> Self {
        Ran {
            outcome: Outcome::Done { result, cost: None },
            then: None,
            waits: None,
        }
    }
}

/// Cancels the jobs of `rule` that `which` takes, for `cause`, logging
/// each.
pub(crate) async fn cancel(
    conn: &mut PgConnection,
    rule: RuleId,
    which: Cancel,
    cause: CancelCause,
    now: SystemTime,
) -> Result<(), sqlx::Error> {
    let kinds = match which {
        Cancel::Waiting => "AND kind IN ('follow_up', 'approval')",
        Cancel::All => "",
    };
    let cancelled: Vec<(i64, i64, i32, String, String, String)> = sqlx::query_as(&format!(
        "UPDATE magic_automations.jobs SET state = 'cancelled', finished_at = $2 \
         WHERE rule_id = $1 AND state IN ('pending', 'waiting') {kinds} \
         RETURNING id, run, version, subject, step, kind"
    ))
    .bind(rule.0)
    .bind(clamped(now))
    .fetch_all(&mut *conn)
    .await?;
    for (id, run, version, subject, step, kind) in cancelled {
        let place = Place {
            run: RunId(run),
            rule,
            version,
            subject: Some(&subject),
        };
        let entry = Entry::Action {
            job: JobId(id),
            step,
            action: kind,
            outcome: Outcome::Cancelled {
                cause,
                detail: None,
            },
        };
        log::write(conn, now, place, &entry).await?;
    }
    Ok(())
}

impl Engine {
    /// Runs the jobs that are due, a batch of them at once, and gives up the
    /// approvals nobody answered in time and the jobs whose run was
    /// interrupted. How many jobs it ran.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn work(&self) -> Result<usize, Error> {
        let now = self.now();
        self.give_up(now).await?;
        let claimed: Vec<ClaimedRow> = sqlx::query_as(&format!(
            "WITH due AS ( \
                 SELECT j.id FROM magic_automations.jobs j \
                 JOIN magic_automations.rules r ON r.id = j.rule_id \
                 WHERE j.state = 'pending' AND j.run_at <= $1 AND NOT r.halted \
                   AND NOT (SELECT halted FROM magic_automations.engine WHERE id = 1) \
                 ORDER BY j.run_at, j.id LIMIT $2 \
                 FOR UPDATE OF j SKIP LOCKED) \
             UPDATE magic_automations.jobs j \
             SET state = 'running', attempts = j.attempts + 1, locked_until = $3 \
             FROM due, magic_automations.rules r, magic_automations.versions v \
             WHERE j.id = due.id AND r.id = j.rule_id \
               AND v.rule_id = j.rule_id AND v.version = j.version \
             RETURNING {CLAIMED}"
        ))
        .bind(clamped(now))
        .bind(self.0.settings.batch)
        // A minute past the lease, so that a job given up by its own
        // timeout is not also given up as interrupted.
        .bind(clamped(
            now + self.0.settings.lease + Duration::from_secs(60),
        ))
        .fetch_all(self.pool())
        .await?;
        let count = claimed.len();
        let mut running = tokio::task::JoinSet::new();
        for job in claimed {
            let engine = self.clone();
            running.spawn(async move { engine.run_job(Claimed::from(job)).await });
        }
        let mut failed = None;
        while let Some(done) = running.join_next().await {
            match done {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    failed.get_or_insert(e);
                }
                Err(e) => tracing::error!("automations: a job's task failed: {e}"),
            }
        }
        failed.map_or(Ok(count), Err)
    }

    /// Gives up the approvals that expired and the jobs whose lease ran out
    /// while they ran: their process stopped, and whether they took effect
    /// is not known.
    async fn give_up(&self, now: SystemTime) -> Result<(), Error> {
        let mut tx = self.pool().begin().await?;
        let interrupted: Vec<Named> = sqlx::query_as(
            "UPDATE magic_automations.jobs SET state = 'dead', finished_at = $1, \
                 error = 'its run was interrupted: whether it took effect is not known' \
             WHERE state = 'running' AND locked_until < $1 \
             RETURNING id, rule_id, version, run, subject, step, kind",
        )
        .bind(clamped(now))
        .fetch_all(&mut *tx)
        .await?;
        for (id, rule, version, run, subject, step, kind) in interrupted {
            let outcome = Outcome::Dead {
                reason: "its run was interrupted: whether it took effect is not known".to_owned(),
            };
            write_outcome(
                &mut tx,
                now,
                (id, rule, version, run, subject, step, kind),
                outcome,
            )
            .await?;
        }
        let expired: Vec<Named> = sqlx::query_as(
            "UPDATE magic_automations.jobs SET state = 'done', finished_at = $1 \
             WHERE state = 'waiting' AND run_at <= $1 \
             RETURNING id, rule_id, version, run, subject, step, kind",
        )
        .bind(clamped(now))
        .fetch_all(&mut *tx)
        .await?;
        for (id, rule, version, run, subject, step, kind) in expired {
            write_outcome(
                &mut tx,
                now,
                (id, rule, version, run, subject, step, kind),
                Outcome::Expired,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Runs one job, and records what became of it.
    async fn run_job(&self, job: Claimed) -> Result<(), Error> {
        let definition = &job.definition;
        let ran = match tokio::time::timeout(self.0.settings.lease, self.execute(&job, definition))
            .await
        {
            Ok(ran) => ran,
            Err(_) => Err(Failure::permanent(
                "it ran longer than its lease: whether it took effect is not known",
            )),
        };
        let now = self.now();
        let mut tx = self.pool().begin().await?;
        // What this job leaves to run — what runs after it, an approval, a
        // retry — is cancelled if the rule stopped while it ran: the rule is
        // held first, as an archive or a deactivation holds it before it
        // cancels.
        let retries = matches!(&ran, Err(failure)
            if failure.is_transient() && job.attempts < self.0.settings.attempts);
        let leaves = match &ran {
            Ok(ran) => ran.then.is_some() || ran.waits.is_some(),
            Err(_) => retries,
        };
        let stopped = match leaves {
            true => stopped(&mut tx, job.rule).await?,
            false => None,
        };
        let (updated, outcomes) = match ran {
            Ok(ran) => {
                let (state, run_at) = match (ran.waits, stopped) {
                    (Some(_), Some(_)) => ("cancelled", now),
                    (Some(until), None) => ("waiting", until),
                    (None, _) => ("done", now),
                };
                let updated = sqlx::query(
                    "UPDATE magic_automations.jobs SET state = $2, run_at = $3, error = NULL, \
                         finished_at = CASE WHEN $2 <> 'waiting' THEN $4 END \
                     WHERE id = $1 AND state = 'running'",
                )
                .bind(job.id.0)
                .bind(state)
                .bind(clamped(run_at))
                .bind(clamped(now))
                .execute(&mut *tx)
                .await?
                .rows_affected();
                if updated > 0 {
                    if let Some((then, bindings)) = &ran.then {
                        then_runs(&mut tx, &job, (then, bindings), now, stopped).await?;
                    }
                }
                let mut outcomes = vec![ran.outcome];
                if let (Some(_), Some(cause)) = (ran.waits, stopped) {
                    // The approval was asked for: nobody's answer counts now.
                    outcomes.push(Outcome::Cancelled {
                        cause,
                        detail: None,
                    });
                }
                (updated, outcomes)
            }
            Err(failure) if retries => {
                if let Some(cause) = stopped {
                    let updated = sqlx::query(
                        "UPDATE magic_automations.jobs \
                         SET state = 'cancelled', error = $2, finished_at = $3 \
                         WHERE id = $1 AND state = 'running'",
                    )
                    .bind(job.id.0)
                    .bind(failure.reason())
                    .bind(clamped(now))
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    let outcome = Outcome::Cancelled {
                        cause,
                        detail: Some(failure.reason().to_owned()),
                    };
                    (updated, vec![outcome])
                } else {
                    let mut at = now + self.backoff(job.attempts);
                    if let (Action::Send { .. }, Some(quiet)) =
                        (&job.action, &definition.guards.quiet_hours)
                    {
                        at = time::quiet_until(&mut tx, quiet, &definition.time_zone, at)
                            .await?
                            .unwrap_or(at);
                    }
                    let updated = sqlx::query(
                        "UPDATE magic_automations.jobs \
                         SET state = 'pending', run_at = $2, error = $3 \
                         WHERE id = $1 AND state = 'running'",
                    )
                    .bind(job.id.0)
                    .bind(clamped(at))
                    .bind(failure.reason())
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
                    let outcome = Outcome::Retrying {
                        attempt: job.attempts,
                        at,
                        reason: failure.reason().to_owned(),
                    };
                    (updated, vec![outcome])
                }
            }
            Err(failure) => {
                let updated = sqlx::query(
                    "UPDATE magic_automations.jobs SET state = 'dead', error = $2, finished_at = $3 \
                     WHERE id = $1 AND state = 'running'",
                )
                .bind(job.id.0)
                .bind(failure.reason())
                .bind(clamped(now))
                .execute(&mut *tx)
                .await?
                .rows_affected();
                let outcome = Outcome::Dead {
                    reason: failure.reason().to_owned(),
                };
                (updated, vec![outcome])
            }
        };
        if updated == 0 {
            // Given up meanwhile, as interrupted: that is what the log says.
            tracing::warn!(job = %job.id, "automations: a job ended after it was given up: {outcomes:?}");
            return Ok(());
        }
        for outcome in outcomes {
            log::write(&mut tx, now, job.place(), &job.entry(outcome)).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// The wait before the retry after attempt `attempts`: the first retry's,
    /// doubling, up to the longest.
    pub(super) fn backoff(&self, attempts: i32) -> Duration {
        let settings = &self.0.settings;
        let doublings = u32::try_from(attempts.saturating_sub(1))
            .unwrap_or(0)
            .min(20);
        settings
            .first_retry
            .saturating_mul(1 << doublings)
            .min(settings.longest_retry)
    }

    /// Does what `job` says.
    async fn execute(&self, job: &Claimed, definition: &Definition) -> Result<Ran, Failure> {
        let writer = template::Writer {
            formatter: &*self.0.formatter,
            pool: self.pool(),
            owner: &job.owner,
            time_zone: &definition.time_zone,
        };
        // A question to the AI is filled below, with the facts it is told.
        let texts = match &job.action {
            Action::Ask { .. } => Vec::new(),
            action => template::texts(action),
        };
        let texts: Vec<&str> = texts.iter().map(|(_, text)| text.as_str()).collect();
        let variables = job.bindings.variables_for(&texts, &writer).await?;
        let fill = |text: &str| template::fill(text, &variables).map_err(Failure::permanent);
        let origin = job.origin(&definition.subject);
        let missing = |what: &str| Failure::permanent(format!("the engine has no {what}"));
        match &job.action {
            Action::Notify { audience, content } => {
                let notifier = self
                    .0
                    .notifier
                    .as_ref()
                    .ok_or_else(|| missing("notifier"))?;
                let written =
                    template::write_notice(content, &variables).map_err(Failure::permanent)?;
                let notice = Notice {
                    origin,
                    audience: fill(audience)?,
                    title: written.subject.unwrap_or_default(),
                    body: written.text,
                    html: written.html,
                    approval: None,
                };
                notifier.notify(&notice).await?;
                Ok(Ran::done(None))
            }
            Action::Send {
                channel,
                to,
                content,
            } => {
                let written = |written: Result<template::Written, String>| {
                    let written = written.map_err(Failure::permanent)?;
                    let mut body = Body::text(written.text);
                    if let Some(subject) = written.subject {
                        body = body.subject(subject);
                    }
                    if let Some(html) = written.html {
                        body = body.html(html);
                    }
                    Ok::<_, Failure>(Message::new(fill(to)?, body))
                };
                let message = match content {
                    Content::Template {
                        name,
                        language,
                        variables,
                    } => {
                        let mut template =
                            Template::new(name).uses(variables.iter().map(|v| v.name.clone()));
                        if let Some(language) = language {
                            template = template.language(language);
                        }
                        let mut message = Message::new(fill(to)?, template);
                        for v in variables {
                            message = message.with(v.name.clone(), fill(&v.value)?);
                        }
                        message
                    }
                    Content::Text {
                        subject,
                        text,
                        html,
                    } => written(template::write_text(
                        subject.as_deref(),
                        text,
                        html.as_deref(),
                        &variables,
                    ))?,
                    Content::Blocks { subject, body } => {
                        written(template::write_blocks(subject.as_deref(), body, &variables))?
                    }
                };
                let message = message.reference(job.id.reference());
                let channels = &self.0.channels;
                match channel {
                    Channel::Email => channels.mailer(&job.owner).await?.send(&message).await?,
                    Channel::WhatsApp => {
                        channels.whatsapp(&job.owner).await?.send(&message).await?
                    }
                    Channel::Chat => channels.chat(&job.owner).await?.post(&message).await?,
                }
                Ok(Ran::done(None))
            }
            Action::Execute { operation, input } => {
                let executor = self
                    .0
                    .executor
                    .as_ref()
                    .ok_or_else(|| missing("action executor"))?;
                let execution = Execution {
                    origin,
                    operation: operation.clone(),
                    input: template::fill_json(input, &variables).map_err(Failure::permanent)?,
                };
                let result = executor.execute(&execution).await?;
                Ok(Ran::done(Some(result)))
            }
            Action::Document { kind, then } => {
                let documents = self
                    .0
                    .documents
                    .as_ref()
                    .ok_or_else(|| missing("documents"))?;
                let request = DocumentRequest {
                    origin,
                    kind: kind.clone(),
                };
                let Document { name, url } = documents.generate(&request).await?;
                let bindings = job
                    .bindings
                    .clone()
                    .with("document.name", name.clone())
                    .with("document.url", url.clone());
                Ok(Ran {
                    outcome: Outcome::Done {
                        result: Some(serde_json::json!({"name": name, "url": url})),
                        cost: None,
                    },
                    then: Some((then.clone(), bindings)),
                    waits: None,
                })
            }
            Action::Ask {
                question,
                facts,
                then,
            } => {
                let ai = self.0.ai.as_ref().ok_or_else(|| missing("AI"))?;
                let question = Question {
                    origin,
                    question: template::fill(
                        question,
                        &job.bindings
                            .told(facts)
                            .variables_for(&[question.as_str()], &writer)
                            .await?,
                    )
                    .map_err(Failure::permanent)?,
                    facts: job.bindings.values(facts),
                    fields: Vec::new(),
                };
                let reply = ai.answer(&question).await?;
                let bindings = job.bindings.clone().with("ai.answer", reply.text.clone());
                Ok(Ran {
                    outcome: Outcome::Done {
                        result: Some(serde_json::Value::String(reply.text)),
                        cost: Some(reply.cost),
                    },
                    then: Some((then.clone(), bindings)),
                    waits: None,
                })
            }
            Action::FollowUp { recheck, then, .. } => {
                let rule = self
                    .rule(job.rule)
                    .await
                    .map_err(|e| Failure::transient(e.to_string()))?;
                let condition = recheck.as_deref().or(definition.condition.as_deref());
                let key = key_of(&job.subject);
                let (rows, days) = self
                    .read(
                        &rule,
                        definition,
                        condition,
                        &crate::Scope::Keys(vec![key]),
                        self.now(),
                    )
                    .await
                    .map_err(|e| {
                        if super::run::worth_retrying(&e) {
                            Failure::transient(e.to_string())
                        } else {
                            Failure::permanent(e.to_string())
                        }
                    })?;
                match rows.first() {
                    Some(row) if row.holds() => {
                        let mut bindings = Bindings::of(row.facts(), &days);
                        bindings.context.clone_from(&job.bindings.context);
                        Ok(Ran {
                            outcome: Outcome::StillHolds,
                            then: Some((then.clone(), bindings)),
                            waits: None,
                        })
                    }
                    Some(_) => Ok(Ran {
                        outcome: Outcome::NoLongerHolds,
                        then: None,
                        waits: None,
                    }),
                    None => Ok(Ran {
                        outcome: Outcome::NotReadable,
                        then: None,
                        waits: None,
                    }),
                }
            }
            Action::Approval {
                audience,
                title,
                message,
                expires,
                ..
            } => {
                let notifier = self
                    .0
                    .notifier
                    .as_ref()
                    .ok_or_else(|| missing("notifier"))?;
                let notice = Notice {
                    origin,
                    audience: fill(audience)?,
                    title: fill(title)?,
                    body: fill(message)?,
                    html: None,
                    approval: Some(job.id),
                };
                notifier.notify(&notice).await?;
                let until = self.now() + expires.duration();
                Ok(Ran {
                    outcome: Outcome::Asked { until },
                    then: None,
                    waits: Some(until),
                })
            }
        }
    }

    /// Approves the approval `job` waits for: what it approves runs. `by`
    /// is who approved, as the application names them.
    /// [`Engine::approve_in`], in a transaction of its own.
    ///
    /// # Errors
    ///
    /// [`Error::Job`] when the job is no approval that waits: answered,
    /// expired or cancelled.
    pub async fn approve(&self, job: JobId, by: &str) -> Result<(), Error> {
        let mut tx = self.pool().begin().await?;
        self.answer(&mut tx, job, by, true).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Approves the approval `job` waits for in the transaction `conn` is
    /// in — the application's, which records the answer in the same one:
    /// what it approves becomes jobs, and the answer is logged, as that
    /// transaction commits, or neither. An approval whose time is over is
    /// answered no more, even before the engine gives it up. Nothing is
    /// committed here.
    ///
    /// # Errors
    ///
    /// [`Error::Job`] when the job is no approval that waits: answered,
    /// expired or cancelled.
    pub async fn approve_in(
        &self,
        conn: &mut PgConnection,
        job: JobId,
        by: &str,
    ) -> Result<(), Error> {
        self.answer(conn, job, by, true).await
    }

    /// Refuses the approval `job` waits for: what it approves does not run.
    /// [`Engine::reject_in`], in a transaction of its own.
    ///
    /// # Errors
    ///
    /// [`Error::Job`] when the job is no approval that waits: answered,
    /// expired or cancelled.
    pub async fn reject(&self, job: JobId, by: &str) -> Result<(), Error> {
        let mut tx = self.pool().begin().await?;
        self.answer(&mut tx, job, by, false).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Refuses the approval `job` waits for in the transaction `conn` is
    /// in, as [`Engine::approve_in`] approves one: what it approves does not
    /// run. Nothing is committed here.
    ///
    /// # Errors
    ///
    /// [`Error::Job`] when the job is no approval that waits: answered,
    /// expired or cancelled.
    pub async fn reject_in(
        &self,
        conn: &mut PgConnection,
        job: JobId,
        by: &str,
    ) -> Result<(), Error> {
        self.answer(conn, job, by, false).await
    }

    async fn answer(
        &self,
        conn: &mut PgConnection,
        job: JobId,
        by: &str,
        approved: bool,
    ) -> Result<(), Error> {
        let now = self.now();
        let rule: Option<i64> =
            sqlx::query_scalar("SELECT rule_id FROM magic_automations.jobs WHERE id = $1")
                .bind(job.0)
                .fetch_optional(&mut *conn)
                .await?;
        let rule = RuleId(rule.ok_or(Error::Job(job, "answered"))?);
        // The rule before the job, as an archive or a deactivation takes
        // them: one waits for the other, and an approval it cancelled is
        // answered no more.
        let stopped = stopped(&mut *conn, rule).await?;
        let row: Option<ClaimedRow> = sqlx::query_as(&format!(
            "UPDATE magic_automations.jobs j SET state = 'done', finished_at = $2 \
             FROM magic_automations.rules r, magic_automations.versions v \
             WHERE j.id = $1 AND j.state = 'waiting' AND j.kind = 'approval' AND j.run_at > $2 \
               AND r.id = j.rule_id AND v.rule_id = j.rule_id AND v.version = j.version \
             RETURNING {CLAIMED}"
        ))
        .bind(job.0)
        .bind(clamped(now))
        .fetch_optional(&mut *conn)
        .await?;
        let job = Claimed::from(row.ok_or(Error::Job(job, "answered"))?);
        let by = by.to_owned();
        let outcome = if approved {
            Outcome::Approved { by }
        } else {
            Outcome::Rejected { by }
        };
        log::write(&mut *conn, now, job.place(), &job.entry(outcome)).await?;
        if approved {
            let then = (job.action.then(), &job.bindings);
            then_runs(conn, &job, then, now, stopped).await?;
        }
        Ok(())
    }

    /// The approvals of `owner`'s rules that wait for an answer — asked,
    /// neither answered, expired nor cancelled — in the order they were
    /// made, `limit` of them at most: after `after`, the last of the page
    /// before, when it is given. Each says its rule, its version and its
    /// row, and what its notice said, its texts filled as they were for it
    /// ([`Notice`]). Each is filled, with the application's
    /// [`Formatter`](super::Formatter) where a text formats a fact, as it is
    /// read: `limit` is a page a person reads — tens, a hundred — and the
    /// next is read `after` its last.
    ///
    /// # Errors
    ///
    /// [`Error::Database`]; [`Error::Failure`] when the
    /// [`Formatter`](super::Formatter) fails to write a fact of a text.
    pub async fn waiting_approvals(
        &self,
        owner: &str,
        after: Option<JobId>,
        limit: u32,
    ) -> Result<Vec<WaitingApproval>, Error> {
        type Row = (
            i64,
            i64,
            String,
            i32,
            String,
            Json<Action>,
            Json<Bindings>,
            DateTime<Utc>,
            String,
        );
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT j.id, j.rule_id, r.name, j.version, j.subject, j.action, j.variables, \
                    j.run_at, v.definition ->> 'time_zone' \
             FROM magic_automations.rules r \
             JOIN magic_automations.jobs j ON j.rule_id = r.id \
             JOIN magic_automations.versions v ON v.rule_id = j.rule_id AND v.version = j.version \
             WHERE r.owner = $1 AND j.state = 'waiting' AND j.kind = 'approval' \
               AND j.run_at > $2 AND j.id > $3 \
             ORDER BY j.id LIMIT $4",
        )
        .bind(owner)
        .bind(clamped(self.now()))
        .bind(after.map_or(0, |a| a.0))
        .bind(i64::from(limit))
        .fetch_all(self.pool())
        .await?;
        let mut waiting = Vec::with_capacity(rows.len());
        for (id, rule, name, version, subject, action, bindings, run_at, time_zone) in rows {
            let Action::Approval {
                audience,
                title,
                message,
                ..
            } = action.0
            else {
                continue;
            };
            let writer = template::Writer {
                formatter: &*self.0.formatter,
                pool: self.pool(),
                owner,
                time_zone: &time_zone,
            };
            let texts = [audience.as_str(), title.as_str(), message.as_str()];
            let variables = bindings
                .0
                .variables_for(&texts, &writer)
                .await
                .map_err(Error::Failure)?;
            let fill = |text: &str| {
                template::fill(text, &variables).map_err(|e| Error::Failure(Failure::permanent(e)))
            };
            waiting.push(WaitingApproval {
                job: JobId(id),
                rule: RuleId(rule),
                rule_name: name,
                version,
                key: key_of(&subject),
                audience: fill(&audience)?,
                title: fill(&title)?,
                message: fill(&message)?,
                expires_at: run_at.into(),
            });
        }
        Ok(waiting)
    }

    /// Runs a dead job again, now: by hand, once its cause is fixed. What
    /// it sends is a new message, so how far the last one got
    /// ([`Job::delivery`]) is forgotten.
    ///
    /// # Errors
    ///
    /// [`Error::Job`] when the job is not dead; [`Error::Archived`] when its
    /// rule is.
    pub async fn retry(&self, job: JobId) -> Result<(), Error> {
        let now = self.now();
        let mut tx = self.pool().begin().await?;
        let dead: Option<(Json<Action>, Json<Definition>, i64, bool)> = sqlx::query_as(
            "SELECT j.action, v.definition, r.id, r.archived_at IS NOT NULL \
             FROM magic_automations.jobs j \
             JOIN magic_automations.versions v ON v.rule_id = j.rule_id AND v.version = j.version \
             JOIN magic_automations.rules r ON r.id = j.rule_id \
             WHERE j.id = $1 AND j.state = 'dead' FOR UPDATE OF j FOR SHARE OF r",
        )
        .bind(job.0)
        .fetch_optional(&mut *tx)
        .await?;
        let (action, definition, rule, archived) = dead.ok_or(Error::Job(job, "retried"))?;
        if archived {
            return Err(Error::Archived(RuleId(rule)));
        }
        let at = match (action.0, &definition.0.guards.quiet_hours) {
            (Action::Send { .. }, Some(quiet)) => {
                time::quiet_until(&mut tx, quiet, &definition.0.time_zone, now)
                    .await?
                    .unwrap_or(now)
            }
            _ => now,
        };
        let row: Named = sqlx::query_as(
            "UPDATE magic_automations.jobs SET state = 'pending', run_at = $2, error = NULL, \
                 finished_at = NULL, attempts = 0, delivery = NULL \
             WHERE id = $1 \
             RETURNING id, rule_id, version, run, subject, step, kind",
        )
        .bind(job.0)
        .bind(clamped(at))
        .fetch_one(&mut *tx)
        .await?;
        let outcome = Outcome::Retrying {
            attempt: 0,
            at,
            reason: "retried by hand".to_owned(),
        };
        write_outcome(&mut tx, now, row, outcome).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Deletes what the engine keeps of the firings before `before` — of
    /// the runs that could not read a row or recorded a baseline, and of
    /// the AI's decisions — and the jobs that ran or were cancelled before
    /// it, not the dead, nor the log: how many rows. A firing kept is what
    /// stops a repetition from running its actions again, and what the
    /// cooldown and the most per hour count, so `before` is further back
    /// than the longest cooldown and than an event is kept to be delivered
    /// again.
    ///
    /// What is kept to find the rows of sweeps that no longer run goes too,
    /// whatever `before`, a batch at a time: it is not among the rows
    /// counted.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn prune(&self, before: SystemTime) -> Result<u64, Error> {
        let mut tx = self.pool().begin().await?;
        let jobs = sqlx::query(
            "DELETE FROM magic_automations.jobs \
             WHERE state IN ('done', 'cancelled') AND finished_at < $1",
        )
        .bind(clamped(before))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        let fired = sqlx::query("DELETE FROM magic_automations.fired WHERE at < $1")
            .bind(clamped(before))
            .execute(&mut *tx)
            .await?
            .rows_affected();
        let listed = sqlx::query("DELETE FROM magic_automations.listed WHERE at < $1")
            .bind(clamped(before))
            .execute(&mut *tx)
            .await?
            .rows_affected();
        let decisions = sqlx::query("DELETE FROM magic_automations.decisions WHERE at < $1")
            .bind(clamped(before))
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        self.prune_sweeps().await?;
        Ok(jobs + fired + listed + decisions)
    }

    /// Takes away what the sweeps no longer read: the links no rule watches,
    /// the changes that wait at a place there is no more, and all that waits
    /// for a rule that is not swept.
    async fn prune_sweeps(&self) -> Result<(), Error> {
        for gone in [
            "DELETE FROM magic_automations.links WHERE ctid = ANY (ARRAY( \
                 SELECT k.ctid FROM magic_automations.links k \
                  WHERE NOT EXISTS (SELECT 1 FROM magic_automations.watching w \
                                     WHERE w.link_id = k.id) LIMIT $1))",
            "DELETE FROM magic_automations.spread WHERE ctid = ANY (ARRAY( \
                 SELECT s.ctid FROM magic_automations.spread s \
                  WHERE s.place <> 0 \
                    AND NOT EXISTS (SELECT 1 FROM magic_automations.watching w \
                                     WHERE w.id = s.place) LIMIT $1))",
        ] {
            match self.take_away_all(gone, None).await {
                // A rule watched a link meanwhile, or a run was at the same
                // rows: the next time will do.
                Err(e) if matches!(code_of(&e).as_deref(), Some("23503" | "40P01")) => {}
                taken => taken?,
            }
        }
        let idle: Vec<i64> = sqlx::query_scalar(&format!(
            "SELECT r.id FROM magic_automations.rules r \
             WHERE {IDLE} \
               AND (EXISTS (SELECT 1 FROM magic_automations.spread s WHERE s.rule_id = r.id) \
                    OR EXISTS (SELECT 1 FROM magic_automations.due d WHERE d.rule_id = r.id)) \
             ORDER BY r.id"
        ))
        .fetch_all(self.pool())
        .await?;
        for rule in idle {
            for table in ["spread", "due"] {
                let gone = format!(
                    "DELETE FROM magic_automations.{table} WHERE ctid = ANY (ARRAY( \
                         SELECT ctid FROM magic_automations.{table} WHERE rule_id = $2 LIMIT $1))"
                );
                self.take_away_all(&gone, Some(rule)).await?;
            }
        }
        Ok(())
    }

    /// Runs `gone`, which deletes up to `$1` rows — of `rule`, `$2`, if one
    /// is said — until there are no more, each time in a transaction of its
    /// own; of a rule, only while nothing is swept for it, its row held
    /// against whoever activates it.
    async fn take_away_all(&self, gone: &str, rule: Option<i64>) -> Result<(), Error> {
        loop {
            let mut tx = self.keeping().await?;
            if let Some(rule) = rule {
                let idle = sqlx::query(&format!(
                    "SELECT r.id FROM magic_automations.rules r \
                     WHERE r.id = $1 AND {IDLE} FOR SHARE"
                ))
                .bind(rule)
                .fetch_optional(&mut *tx)
                .await?;
                if idle.is_none() {
                    return Ok(());
                }
            }
            let query = sqlx::query(gone).bind(BATCH);
            let query = match rule {
                Some(rule) => query.bind(rule),
                None => query,
            };
            let deleted = query.execute(&mut *tx).await?.rows_affected();
            tx.commit().await?;
            if deleted < BATCH.unsigned_abs() {
                return Ok(());
            }
        }
    }

    /// The jobs of `rule` in `state` — every state when none — the latest
    /// first, `limit` of them at most: with [`JobState::Dead`], the dead
    /// letters.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn jobs(
        &self,
        rule: RuleId,
        state: Option<JobState>,
        limit: u32,
    ) -> Result<Vec<Job>, Error> {
        let rows: Vec<JobRow> = sqlx::query_as(&format!(
            "SELECT {JOB} FROM magic_automations.jobs j \
             WHERE j.rule_id = $1 AND ($2::text IS NULL OR j.state = $2) \
             ORDER BY j.id DESC LIMIT $3"
        ))
        .bind(rule.0)
        .bind(state.map(JobState::as_str))
        .bind(i64::from(limit))
        .fetch_all(self.pool())
        .await?;
        rows.into_iter().map(job_of).collect()
    }

    /// What of `rule` waits: its follow-ups that wait for their time, and
    /// its approvals that wait for an answer — what a new version of it,
    /// or its deactivation, cancels.
    ///
    /// # Errors
    ///
    /// [`Error::Database`].
    pub async fn waiting(&self, rule: RuleId) -> Result<Waiting, Error> {
        let (follow_ups, approvals): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE kind = 'follow_up'), \
                    count(*) FILTER (WHERE kind = 'approval') \
               FROM magic_automations.jobs \
              WHERE rule_id = $1 AND state IN ('pending', 'running', 'waiting') \
                AND kind IN ('follow_up', 'approval')",
        )
        .bind(rule.0)
        .fetch_one(self.pool())
        .await?;
        Ok(Waiting {
            follow_ups: u64::try_from(follow_ups).unwrap_or_default(),
            approvals: u64::try_from(approvals).unwrap_or_default(),
        })
    }
}

/// What of a rule waits ([`Engine::waiting`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Waiting {
    /// Its follow-ups that wait for their time.
    pub follow_ups: u64,
    /// Its approvals that wait for an answer.
    pub approvals: u64,
}

/// The jobs each of `runs` of `rule` made, by id, `limit` and one more at
/// most of each run, in the order of `runs`.
pub(crate) async fn of_runs(
    pool: &sqlx::PgPool,
    rule: RuleId,
    runs: &[i64],
    limit: u32,
) -> Result<Vec<Job>, Error> {
    let rows: Vec<JobRow> = sqlx::query_as(&format!(
        "SELECT {JOB} FROM unnest($2::bigint[]) WITH ORDINALITY AS r(run, place) \
          CROSS JOIN LATERAL (SELECT * FROM magic_automations.jobs \
                               WHERE rule_id = $1 AND run = r.run \
                               ORDER BY id LIMIT $3) j \
          ORDER BY r.place, j.id"
    ))
    .bind(rule.0)
    .bind(runs)
    .bind(i64::from(limit) + 1)
    .fetch_all(pool)
    .await?;
    rows.into_iter().map(job_of).collect()
}

/// The columns of a [`Job`] as [`job_of`] reads them, of `j`.
pub(crate) const JOB: &str = "j.id, j.rule_id, j.version, j.run, j.subject, j.window_key, \
     j.step, j.action, j.state, j.attempts, j.run_at, j.error, j.delivery";

pub(crate) type JobRow = (
    i64,
    i64,
    i32,
    i64,
    String,
    String,
    String,
    Json<Action>,
    String,
    i32,
    DateTime<Utc>,
    Option<String>,
    Option<String>,
);

/// A [`Job`] of its row.
pub(crate) fn job_of(row: JobRow) -> Result<Job, Error> {
    let (
        id,
        rule,
        version,
        run,
        subject,
        window,
        step,
        action,
        state,
        attempts,
        run_at,
        error,
        delivery,
    ) = row;
    let state = JobState::of(&state).ok_or_else(|| {
        Error::Schema(format!("job {id} is in a state no build knows: `{state}`"))
    })?;
    let delivery = delivery
        .map(|d| {
            Delivery::of(&d).ok_or_else(|| {
                Error::Schema(format!("job {id} has a delivery no build knows: `{d}`"))
            })
        })
        .transpose()?;
    Ok(Job {
        id: JobId(id),
        rule: RuleId(rule),
        version,
        run: RunId(run),
        key: key_of(&subject),
        window,
        step,
        action: action.0,
        state,
        attempts,
        run_at: run_at.into(),
        error,
        delivery,
    })
}

/// Logs what became of a job named by its row.
async fn write_outcome(
    conn: &mut PgConnection,
    now: SystemTime,
    (id, rule, version, run, subject, step, kind): Named,
    outcome: Outcome,
) -> Result<(), sqlx::Error> {
    let place = Place {
        run: RunId(run),
        rule: RuleId(rule),
        version,
        subject: Some(&subject),
    };
    let entry = Entry::Action {
        job: JobId(id),
        step,
        action: kind,
        outcome,
    };
    log::write(conn, now, place, &entry).await
}
