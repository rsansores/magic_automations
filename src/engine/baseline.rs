//! A sweep's baseline: the rows its condition holds of already when its
//! rule is activated, or only its edited condition holds of, recorded as in
//! the state before the rule is swept, so that a sweep that fires on
//! entering fires for what enters from then on. An activation and an edit
//! say it is to be recorded, in their transaction; the engine reads the rows
//! in a pass of its own, holding the rule's sweep lease, and fires nothing
//! whatever happens.

use super::log::{self, key_text};
use super::reading::{self, Reading};
use super::run::{hold_all, list, next_run, place_of, Around, Stop};
use super::{
    lease, Cause, Definition, Engine, Entry, Error, Failure, Rule, RuleId, RunId, RunOutcome,
    Trigger,
};
use crate::value::clamped;
use crate::Scope;
use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::PgConnection;
use std::collections::{BTreeSet, VecDeque};
use std::future::Future;
use std::time::{Duration, SystemTime};
use tokio::task::{JoinError, JoinSet};
use tokio::time::timeout;

/// What activating a sweep that fires on entering does with the rows its
/// condition holds of already ([`Engine::activate`]). It says nothing to a
/// rule of another trigger, nor to a sweep that fires at every run.
/// [`Engine::count_holding`] says how many they are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Existing {
    /// They are recorded, and fire nothing until they leave the state and
    /// enter it again.
    #[default]
    Skip,
    /// They fire at the first sweep, as rows that entered the state do:
    /// those the rule fired for before it was deactivated too, within its
    /// cooldown and its other limits.
    Include,
}

/// The version a rule's `holding_of` says when what is held is no
/// version's: the rule was just activated, or its sweep is of another
/// subject.
pub(crate) const NONE: i32 = 0;

/// How many baselines are read at once, at most: each holds a connection of
/// the application's pool while it reads, and they leave it half of a
/// smaller one.
const AT_ONCE: u32 = 4;

/// How often the condition before an edit fails to be read before it is
/// given up on.
const MOST_UNREAD: i32 = 3;

/// How long a baseline that failed waits to be tried again, at most: what
/// enters the state meanwhile is recorded with the rest, and does not fire.
const LONGEST_WAIT: Duration = Duration::from_secs(5 * 60);

/// How often a baseline being read renews its lease, and looks whether the
/// rule is still its own.
const LOOK: Duration = Duration::from_secs(10);

/// How long the rows of a condition may take to read before the read is cut
/// short, as one that failed, its connection taken for lost: twice as long
/// each time its baseline failed, so that one long to read is read at last.
const LONGEST: Duration = Duration::from_secs(30 * 60);

/// Why a read cut short for its length failed.
const TOO_LONG: &str = "the rows its condition holds of took too long to read";

/// A read of a baseline, or of a count: the run it is of, the moment it is
/// of, and how long it may take.
#[derive(Clone, Copy)]
struct Attempt {
    run: RunId,
    now: SystemTime,
    limit: Duration,
}

/// What sets a rule's baseline as one that never failed.
pub(crate) const UNTRIED: &str = "baseline_error = NULL, baseline_tries = 0, baseline_unread = 0";

/// The rows a baseline read: every one the condition holds of, those of them
/// to record, and why the condition before could not be read, if it could
/// not.
struct Found {
    holds: BTreeSet<String>,
    entered: BTreeSet<String>,
    unread: Option<String>,
}

impl Engine {
    /// Records the baseline of every rule that waits for it — activated, or
    /// its condition edited, since the last pass — each once in however many
    /// processes, as [`Engine::take_baseline`] does, a few at a time: what
    /// [`Engine::start`] does every poll, beside its sweeps. An application
    /// that calls it itself does so in a task of its own too: it ends once
    /// every rule that waited as it began was tried, however long one takes
    /// to read. One that failed is tried again half a minute later, and
    /// waits twice as long each time it fails, up to five minutes
    /// ([`Builder::retries`](super::Builder::retries)' waits). A rule whose
    /// owner [`Owners`](super::Owners) holds back waits until its rules run;
    /// a kill switch keeps no baseline waiting, as it fires nothing.
    ///
    /// # Errors
    ///
    /// The first error of a baseline, once every one due was tried: those
    /// that did not fail are recorded.
    pub async fn take_baselines(&self) -> Result<Vec<RunId>, Error> {
        self.baselines(&Stop::default(), false).await
    }

    /// The same, until `stop` is asked: those not recorded by then, those
    /// being read among them, wait for the next pass. A rule activated while
    /// others are read is recorded beside them.
    pub(crate) async fn take_baselines_until(&self, stop: &Stop) -> Result<Vec<RunId>, Error> {
        self.baselines(stop, true).await
    }

    /// Records the baselines due, those that come due meanwhile too when
    /// `looks` says so.
    async fn baselines(&self, stop: &Stop, looks: bool) -> Result<Vec<RunId>, Error> {
        let mut failed = None;
        let mut runs = Vec::new();
        let mut recording = JoinSet::new();
        let half = self.pool().options().get_max_connections() / 2;
        let at_once = half.clamp(1, AT_ONCE) as usize;
        let mut due = self.baselines_due(stop, &mut failed).await?;
        loop {
            // The engine's own pass may last: what failed is said as it does.
            if let Some(e) = failed.take_if(|_| looks) {
                tracing::warn!("automations: the baselines due could not all be told: {e}");
            }
            while recording.len() < at_once && !stop.requested() {
                let Some(rule) = due.pop_front() else { break };
                let (engine, stop, now) = (self.clone(), stop.clone(), self.now());
                recording.spawn(async move {
                    let recorded = engine.record(rule, Some(now), &stop).await;
                    recorded.map_err(|e| (rule, e))
                });
            }
            // What became due while these are read is not left for a pass
            // after the slowest of them.
            let recorded = tokio::select! {
                recorded = recording.join_next() => recorded,
                () = tokio::time::sleep(self.0.settings.poll), if looks => {
                    match self.baselines_due(stop, &mut failed).await {
                        Ok(now) => due = now,
                        Err(e) => drop(failed.get_or_insert(e)),
                    }
                    continue;
                }
            };
            match recorded {
                None => break,
                Some(Ok(Ok(run))) => runs.extend(run),
                Some(Ok(Err((rule, e)))) => {
                    tracing::warn!(%rule, "automations: a rule's baseline could not be recorded, and is tried again: {e}");
                    if !looks {
                        failed.get_or_insert(e);
                    }
                }
                Some(Err(e)) => tracing::error!("automations: a baseline's task failed: {e}"),
            }
        }
        failed.map_or(Ok(runs), Err)
    }

    /// The rules whose baseline is due and no run records, of the owners
    /// whose rules run now, the longest due first.
    async fn baselines_due(
        &self,
        stop: &Stop,
        failed: &mut Option<Error>,
    ) -> Result<VecDeque<RuleId>, Error> {
        let due: Vec<(i64, String)> = sqlx::query_as(
            "SELECT id, owner FROM magic_automations.rules \
             WHERE baseline_at <= $1 \
               AND (sweep_until IS NULL OR sweep_until < clock_timestamp()) \
             ORDER BY baseline_at, id",
        )
        .bind(clamped(self.now()))
        .fetch_all(self.pool())
        .await?;
        let owners = self.owners_running(&due, stop, failed).await;
        let running = due
            .iter()
            .filter(|(_, owner)| owners.get(owner.as_str()) == Some(&true));
        Ok(running.map(|(id, _)| RuleId(*id)).collect())
    }

    /// Records now, off the engine's passes, the rows `rule`'s condition
    /// holds of already, if it waits for it ([`Rule::awaits_baseline`]): each
    /// is in the state from here on, and fires once it left it and entered
    /// it again. A rule just activated records every row its condition holds
    /// of; one whose condition was edited, those the condition before did
    /// not hold of. They are read as a sweep reads them — in the rule's
    /// session, with what it sees — and nothing fires, no job is made, no
    /// limit is counted and no AI asked.
    ///
    /// The run it answers is logged ([`Cause::Baseline`],
    /// [`RunOutcome::Recorded`]) and listed among the rule's
    /// ([`Engine::rule_runs`]). None when there was nothing to record, when
    /// another process records it, or when the rule was edited, deactivated
    /// or archived meanwhile, or a shared fact it names renamed: nothing of
    /// what was read is kept then, and [`Rule::awaits_baseline`] says
    /// whether it still waits. As a sweep asked for, it is not held back by
    /// [`Owners`](super::Owners).
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`]; and why the rows could not be read, or
    /// recorded: the rule still waits, no sweep of it runs, and the engine
    /// tries again. Its log says why, once for the same reason.
    pub async fn take_baseline(&self, rule: RuleId) -> Result<Option<RunId>, Error> {
        if self.rule(rule).await?.awaits_baseline() {
            self.record(rule, None, &Stop::default()).await
        } else {
            Ok(None)
        }
    }

    /// How many rows `rule`'s condition holds of now, read as a sweep reads
    /// them — in the rule's session, with what it sees — whatever its
    /// trigger, active or not: what an application says before the rule is
    /// activated, of the rows [`Existing`] is about. It reads them all, as a
    /// sweep does, and writes nothing. A caller that no longer waits drops
    /// it, and the database stops reading.
    ///
    /// ```no_run
    /// # use magic_automations::engine::{Engine, Error, Existing, RuleId};
    /// # async fn activate(engine: &Engine, rule: RuleId, tell_of_them: bool) -> Result<(), Error> {
    /// // "12 customers owe already. Tell me of them too?"
    /// let already = engine.count_holding(rule).await?;
    /// # let _ = already;
    /// let existing = if tell_of_them { Existing::Include } else { Existing::Skip };
    /// engine.activate(rule, existing).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::UnknownRule`]; [`Error::Invalid`] when the condition no
    /// longer checks; [`Error::Facts`] and [`Error::Failure`] when the rows,
    /// or the facts of the owner's, cannot be read, or not in 30 minutes.
    pub async fn count_holding(&self, rule: RuleId) -> Result<u64, Error> {
        let rule = self.rule(rule).await?;
        let run = next_run(&mut *self.pool().acquire().await?).await?;
        let attempt = Attempt {
            run,
            now: self.now(),
            limit: LONGEST,
        };
        let (rows, _) = self.rows_held(&rule, None, attempt).await?;
        Ok(count(&rows))
    }

    /// Records the baseline of `rule`, if it waits for it: a task of its own
    /// from the lease to its release, so that a caller that stops waiting
    /// does not cut it short.
    /// Only if it is due by `due`, when that is given.
    async fn record(
        &self,
        rule: RuleId,
        due: Option<SystemTime>,
        stop: &Stop,
    ) -> Result<Option<RunId>, Error> {
        let (engine, stop) = (self.clone(), stop.clone());
        tokio::spawn(async move { engine.recorded(rule, due, &stop).await })
            .await
            .unwrap_or_else(|e| Err(cut_short(&e)))
    }

    /// The run `record` spawns: the rule's lease taken first, and freed on
    /// every path.
    async fn recorded(
        &self,
        rule: RuleId,
        due: Option<SystemTime>,
        stop: &Stop,
    ) -> Result<Option<RunId>, Error> {
        let mut conn = self.pool().acquire().await?;
        let run = next_run(&mut conn).await?;
        let taken = lease::take_baseline(&mut conn, rule, run, due.map(clamped)).await?;
        let Some(tries) = taken else {
            return Ok(None);
        };
        drop(conn);
        let now = self.now();
        let limit = LONGEST * 2_u32.pow(tries.clamp(0, 10).unsigned_abs());
        let attempt = Attempt { run, now, limit };
        // Read apart, so that a read that panics still frees its rule and
        // says how it ended, and one of no more use is cut short.
        let engine = self.clone();
        let mut reading = tokio::spawn(async move { engine.reads(rule, attempt).await });
        let read = loop {
            let useless = tokio::select! {
                read = &mut reading => break ended(read),
                () = stop.asked() => true,
                kept = self.keep(rule, run) => !kept,
            };
            if useless {
                reading.abort();
                let read = ended((&mut reading).await);
                // Waited for: the process of an engine that stops may end
                // right after.
                reading::cancel(self.pool(), run).await;
                break read;
            }
        };
        let applied = match read {
            Ok(Some((rule, found))) => self.apply(&rule, run, found, now).await,
            Ok(None) => Ok(false),
            Err(e) => Err(e),
        };
        match applied {
            Ok(true) => return Ok(Some(run)),
            Ok(false) => {}
            Err(e) => match self.not_recorded(rule, run, now, &e).await {
                Ok(true) => return Err(e),
                // The rule is no longer this run's to fail.
                Ok(false) => {}
                Err(unsaid) => {
                    tracing::warn!(%rule, %run, "automations: a baseline's failure could not be recorded — its lease runs out by itself: {unsaid}");
                    return Err(e);
                }
            },
        }
        lease::release(&mut *self.pool().acquire().await?, rule, run).await?;
        Ok(None)
    }

    /// Renews `run`'s lease of `rule`, whose rows are still being read, once
    /// [`LOOK`] passed: whether it still holds it, an edit, a deactivation or
    /// an archive having taken it otherwise. One that cannot be renewed now
    /// is tried again long before it runs out.
    async fn keep(&self, rule: RuleId, run: RunId) -> bool {
        tokio::time::sleep(LOOK).await;
        let renewed = async {
            let mut conn = self.pool().acquire().await?;
            lease::renew_baseline(&mut conn, rule, run).await
        };
        renewed.await.unwrap_or_else(|e| {
            tracing::warn!(%rule, %run, "automations: the lease of a baseline could not be renewed: {e}");
            true
        })
    }

    /// The rule `attempt`'s run holds, and the rows of its baseline; none when it was
    /// changed under the read.
    async fn reads(&self, rule: RuleId, attempt: Attempt) -> Result<Option<(Rule, Found)>, Error> {
        // Read once the lease is taken: whatever changes of the rule after
        // changes its version, its renames or its lease.
        let rule = self.rule(rule).await?;
        match self.found(&rule, attempt).await {
            Ok(found) => Ok(Some((rule, found))),
            // What a rename changed under the read is no failure: the next
            // pass reads the rule as it is. A change of any other kind takes
            // the lease.
            Err(_) if self.rule(rule.id).await?.renames != rule.renames => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Applies what `run` found of `rule`: whether it did, the rule being
    /// what it was when it was read.
    async fn apply(
        &self,
        rule: &Rule,
        run: RunId,
        found: Found,
        now: SystemTime,
    ) -> Result<bool, Error> {
        let mut tx = self.pool().begin().await?;
        // Applied only while the rule is still this run's, as it was read:
        // its row is locked against an edit, a deactivation and an archive
        // until this commits.
        let still = sqlx::query(&format!(
            "UPDATE magic_automations.rules \
             SET holding_of = NULL, baseline_at = NULL, {UNTRIED}, \
                 sweep_run = NULL, sweep_until = NULL \
             WHERE id = $1 AND sweep_run = $2 AND version = $3 AND renames = $4 \
               AND active AND archived_at IS NULL AND baseline_at IS NOT NULL"
        ))
        .bind(rule.id.0)
        .bind(run.0)
        .bind(rule.version)
        .bind(rule.renames)
        .execute(&mut *tx)
        .await?;
        if still.rows_affected() == 0 {
            return Ok(false);
        }
        // Held as a sweep leaves it: what is no longer in the state is let
        // go, what is stays.
        sqlx::query(
            "DELETE FROM magic_automations.holding h WHERE h.rule_id = $1 \
               AND NOT EXISTS (SELECT 1 FROM unnest($2::text[]) AS s (subject) \
                                WHERE s.subject = h.subject)",
        )
        .bind(rule.id.0)
        .bind(found.holds.iter().collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        hold_all(&mut tx, rule.id, found.entered.iter()).await?;
        let rows = count(&found.entered);
        let unread = found.unread;
        let how = (count(&found.holds), RunOutcome::Recorded { rows, unread });
        self.say(&mut tx, rule, run, (now, self.now()), how).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// The rows `rule`'s condition holds of, and those of them the condition
    /// what is held is of does not.
    async fn found(&self, rule: &Rule, attempt: Attempt) -> Result<Found, Error> {
        let from = compared_with(rule);
        let previous = match from {
            Some(from) => Some(version(&mut *self.pool().acquire().await?, rule.id, from).await?),
            None => None,
        };
        let (holds, before) = self.rows_held(rule, previous.as_ref(), attempt).await?;
        let unread = match before {
            None => {
                return Ok(Found {
                    entered: holds.clone(),
                    holds,
                    unread: None,
                })
            }
            Some(Ok(before)) => {
                return Ok(Found {
                    entered: holds.difference(&before).cloned().collect(),
                    holds,
                    unread: None,
                })
            }
            Some(Err(e)) => e,
        };
        if !of_its_condition(&unread) {
            return Err(unread);
        }
        if self.unread_before(rule.id, attempt.run).await? < MOST_UNREAD {
            // Not of the condition there is now, which its log would say.
            let reason = format!("the condition before the edit could not be read: {unread}");
            return Err(Error::Failure(Failure::transient(reason)));
        }
        // What it read is gone, or it is too slow to be read: which rows it
        // held of cannot be known, and none fires for not knowing it.
        tracing::warn!(rule = %rule.id, version = ?from, "automations: the condition a rule had cannot be read, and every row its new one holds of is recorded: {unread}");
        Ok(Found {
            entered: holds.clone(),
            holds,
            unread: Some(unread.to_string()),
        })
    }

    /// Counts one more failure to read the condition `rule` had, by `run`:
    /// how many since the edit.
    async fn unread_before(&self, rule: RuleId, run: RunId) -> Result<i32, Error> {
        let failures: Option<i32> = sqlx::query_scalar(
            "UPDATE magic_automations.rules SET baseline_unread = baseline_unread + 1 \
             WHERE id = $1 AND sweep_run = $2 RETURNING baseline_unread",
        )
        .bind(rule.0)
        .bind(run.0)
        .fetch_optional(self.pool())
        .await?;
        Ok(failures.unwrap_or(0))
    }

    /// The rows `rule`'s condition holds of, read as a sweep reads them, by
    /// `attempt`; and those the condition of `previous` does, if given, at
    /// the same moment: one that left it for the other between two reads
    /// would be taken for one that entered. A read that takes too long
    /// fails, and one dropped before its end is cancelled in the database
    /// too.
    async fn rows_held(
        &self,
        rule: &Rule,
        previous: Option<&Definition>,
        attempt: Attempt,
    ) -> Result<(BTreeSet<String>, Option<Result<BTreeSet<String>, Error>>), Error> {
        let owners = async {
            let shared = self.shared_now(&rule.owner).await?;
            Ok((shared, self.owned_now(&rule.owner).await?))
        };
        let (shared, owned) = in_time(attempt.limit, owners).await?;
        let around = Around {
            shared: &shared,
            owned: &owned,
            past: None,
        };
        let mut reading = Reading::by(attempt.run, self.pool()).await?;
        let read = async {
            let opened = self.opened(&mut reading.conn, rule, Some(attempt.run));
            let mut tx = in_time(attempt.limit, opened).await?;
            let holds = self.held_in(&mut tx, &rule.definition, &around, attempt);
            let holds = holds.await?;
            let before = match previous {
                Some(previous) => Some(self.held_in(&mut tx, previous, &around, attempt).await),
                None => None,
            };
            Ok((holds, before))
        }
        .await;
        // One that took too long goes on in the database, until it is
        // cancelled as this is dropped.
        if !matches!(&read, Err(e) | Ok((_, Some(Err(e)))) if took_too_long(e)) {
            reading.ended();
        }
        read
    }

    /// The rows the condition of `definition` holds of, read by `attempt` in
    /// the transaction `conn` is in.
    async fn held_in(
        &self,
        conn: &mut PgConnection,
        definition: &Definition,
        around: &Around<'_>,
        Attempt { now, limit, .. }: Attempt,
    ) -> Result<BTreeSet<String>, Error> {
        let only = condition_of(definition);
        let condition = only.condition.as_deref();
        let read = self.read_in(conn, &only, condition, &Scope::All, now, around);
        let (rows, _) = in_time(limit, read).await?;
        let holds = rows.iter().filter(|r| r.holds());
        Ok(holds.map(|r| key_text(r.key())).collect())
    }

    /// Frees `rule`, whose baseline `run` could not record for `error`, to
    /// be tried again: it is not swept until it is recorded. Whether the rule
    /// was still `run`'s to fail. Logged unless the last attempt failed for
    /// the same reason, and is still listed.
    async fn not_recorded(
        &self,
        rule: RuleId,
        run: RunId,
        began: SystemTime,
        error: &Error,
    ) -> Result<bool, Error> {
        let reason = error.to_string();
        let now = self.now();
        let mut tx = self.pool().begin().await?;
        let last: Option<(i32, Option<String>)> = sqlx::query_as(
            "SELECT baseline_tries, \
                    CASE WHEN EXISTS (SELECT 1 FROM magic_automations.listed l \
                                      WHERE l.rule_id = r.id AND l.version = r.version) \
                         THEN baseline_error END \
             FROM magic_automations.rules r \
             WHERE id = $1 AND sweep_run = $2 AND baseline_at IS NOT NULL FOR UPDATE",
        )
        .bind(rule.0)
        .bind(run.0)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((tries, said)) = last else {
            return Ok(false);
        };
        let tries = tries.saturating_add(1);
        sqlx::query(
            "UPDATE magic_automations.rules \
             SET baseline_at = $2, baseline_error = $3, baseline_tries = $4, \
                 sweep_run = NULL, sweep_until = NULL \
             WHERE id = $1",
        )
        .bind(rule.0)
        .bind(clamped(now + self.backoff(tries).min(LONGEST_WAIT)))
        .bind(&reason)
        .bind(tries)
        .execute(&mut *tx)
        .await?;
        if said.as_ref() != Some(&reason) {
            let rule = self.rule_in(&mut tx, rule).await?;
            let how = (0, RunOutcome::Failed { reason });
            self.say(&mut tx, &rule, run, (began, now), how).await?;
        }
        tx.commit().await?;
        Ok(true)
    }

    /// Logs `run`, which recorded the baseline of `rule` as it read it, or
    /// could not, and lists it: when it began and ended, how many rows the
    /// condition held of and how it ended.
    async fn say(
        &self,
        conn: &mut PgConnection,
        rule: &Rule,
        run: RunId,
        (began, ended): (SystemTime, SystemTime),
        (evaluated, outcome): (u64, RunOutcome),
    ) -> Result<(), sqlx::Error> {
        let place = place_of(run, rule, None);
        let since = compared_with(rule);
        let by = Cause::Baseline { since };
        log::write(&mut *conn, began, place, &Entry::Triggered { by }).await?;
        let finished = Entry::Finished {
            evaluated,
            not_readable: 0,
            fired: 0,
            outcome,
        };
        log::write(&mut *conn, ended, place, &finished).await?;
        list(conn, rule, run, began).await
    }
}

/// What `read` comes to, if it does within `limit`.
async fn in_time<T>(
    limit: Duration,
    read: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    timeout(limit, read)
        .await
        .unwrap_or_else(|_| Err(Error::Failure(Failure::transient(TOO_LONG))))
}

/// Whether `error` is that of a read cut short for its length.
fn took_too_long(error: &Error) -> bool {
    matches!(error, Error::Failure(failure) if failure.reason() == TOO_LONG)
}

/// Whether a read that failed so may fail for the condition it read — too
/// slow, or refused by the database — rather than for the database being
/// lost, busy or out of connections, which says nothing of it.
fn of_its_condition(error: &Error) -> bool {
    let error = match error {
        Error::Failure(_) => return took_too_long(error),
        Error::Database(error) | Error::Facts(crate::Error::Database(error)) => error,
        _ => return true,
    };
    match error {
        sqlx::Error::Database(said) => said.code().is_none_or(|code| {
            // A connection, a rollback, a shutdown, the disk or the memory
            // of the server, one connection too many, a lock, and a replica
            // its application was moved to.
            let lost = [
                "08", "40", "57P", "530", "531", "532", "533", "58", "55P03", "25006",
            ];
            !lost.iter().any(|class| code.starts_with(class))
        }),
        sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::Protocol(_)
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::PoolClosed
        | sqlx::Error::WorkerCrashed => false,
        _ => true,
    }
}

/// How many `rows` there are.
fn count(rows: &BTreeSet<String>) -> u64 {
    u64::try_from(rows.len()).unwrap_or(u64::MAX)
}

/// The version whose condition that of `rule`, which waits for its baseline,
/// is compared with.
fn compared_with(rule: &Rule) -> Option<i32> {
    rule.holding_of.filter(|from| *from != NONE)
}

/// What a read made apart came to: nothing, of one cut short on purpose.
fn ended<T>(read: Result<Result<Option<T>, Error>, JoinError>) -> Result<Option<T>, Error> {
    match read {
        Ok(read) => read,
        Err(e) if e.is_cancelled() => Ok(None),
        Err(e) => Err(cut_short(&e)),
    }
}

/// A baseline whose task ended before it could say how: the same each time,
/// for its rule's log to say it once.
fn cut_short(e: &JoinError) -> Error {
    tracing::error!("automations: a baseline's task failed: {e}");
    Error::Failure(Failure::transient("it panicked"))
}

/// What the edit of `previous` to `next` leaves of what is held: the version
/// whose condition it holds of, none when that is `next`'s — as of a rule
/// that is not active, or no longer sweeps, of which nothing is held.
pub(crate) async fn after_edit(
    conn: &mut PgConnection,
    previous: &Rule,
    next: &Definition,
) -> Result<Option<i32>, sqlx::Error> {
    if !previous.active || !next.trigger.sweeps() {
        return Ok(None);
    }
    let was = &previous.definition;
    if !was.trigger.sweeps() || was.subject != next.subject {
        return Ok(Some(NONE));
    }
    // An edit after another whose baseline was not recorded is compared with
    // the version what is held is of.
    let from = previous.holding_of.unwrap_or(previous.version);
    let same = match from {
        NONE => false,
        from if from == previous.version => same_condition(was, next),
        from => same_condition(&version(conn, previous.id, from).await?, next),
    };
    Ok((!same).then_some(from))
}

/// Whether the conditions of `a` and `b` hold of the same rows, whatever the
/// order their facts are listed in.
pub(crate) fn same_condition(a: &Definition, b: &Definition) -> bool {
    let [a, b] = [a, b].map(|definition| {
        let mut only = condition_of(definition);
        only.facts.sort_by(|a, b| a.name.cmp(&b.name));
        only
    });
    a == b
}

/// What `rule`'s version `version` says.
async fn version(
    conn: &mut PgConnection,
    rule: RuleId,
    version: i32,
) -> Result<Definition, sqlx::Error> {
    let Json(definition) = sqlx::query_scalar(
        "SELECT definition FROM magic_automations.versions WHERE rule_id = $1 AND version = $2",
    )
    .bind(rule.0)
    .bind(version)
    .fetch_one(conn)
    .await?;
    Ok(definition)
}

/// The condition of `definition` alone, as a rule of its own: its text, its
/// time zone, and the facts of the rule's own it names, or that those name.
/// Two definitions with the same hold of the same rows, whatever else they
/// say.
pub(crate) fn condition_of(definition: &Definition) -> Definition {
    let mut only = Definition::new(definition.subject.clone(), Trigger::Manual);
    only.condition.clone_from(&definition.condition);
    only.time_zone.clone_from(&definition.time_zone);
    let mut named: BTreeSet<String> = words(definition.condition.as_deref().unwrap_or_default());
    let mut kept = vec![false; definition.facts.len()];
    while let Some(i) = definition
        .facts
        .iter()
        .zip(&kept)
        .position(|(fact, kept)| !kept && named.contains(&fact.name))
    {
        kept[i] = true;
        let formula = serde_json::to_value(&definition.facts[i].formula);
        names(&formula.unwrap_or_default(), &mut named);
    }
    let facts = definition.facts.iter().zip(kept);
    only.facts = facts.filter(|(_, k)| *k).map(|(f, _)| f.clone()).collect();
    only
}

/// Adds to `named` the names every text of `json` may hold.
fn names(json: &serde_json::Value, named: &mut BTreeSet<String>) {
    match json {
        serde_json::Value::String(text) => named.extend(words(text)),
        serde_json::Value::Array(items) => items.iter().for_each(|i| names(i, named)),
        serde_json::Value::Object(fields) => fields.values().for_each(|f| names(f, named)),
        _ => {}
    }
}

/// The names `text` may hold: every run of letters, digits and `_` of it,
/// those in a quoted text among them.
fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{Action, CalculatedFact, Interval, Schedule};
    use crate::{Aggregation, Formula};

    fn fact(name: &str, filter: &str) -> CalculatedFact {
        let count = Aggregation::count("orders_by_customer").filter(filter);
        CalculatedFact::new(name, Formula::from(count))
    }

    fn rule() -> Definition {
        Definition::new(
            "customers",
            Trigger::sweep(Schedule::Every(Interval::minutes(1))),
        )
        .fact(fact("paid", "status == 'paid'"))
        .fact(fact("open", "status == 'open'"))
        .condition("paid > 3")
    }

    #[test]
    fn a_database_that_was_lost_says_nothing_of_the_condition() {
        let lost = [
            sqlx::Error::PoolTimedOut,
            sqlx::Error::Io(std::io::ErrorKind::ConnectionReset.into()),
        ];
        for error in lost {
            assert!(!of_its_condition(&Error::Database(error)));
        }
        let asleep = Error::Failure(Failure::transient("the facts' store is asleep"));
        assert!(!of_its_condition(&asleep));
        assert!(of_its_condition(&Error::Failure(Failure::transient(
            TOO_LONG
        ))));
    }

    #[test]
    fn facts_in_another_order_are_the_same_condition() {
        let both = rule().condition("paid > 3 && open > 0");
        let mut other = both.clone();
        other.facts.reverse();
        assert!(same_condition(&both, &other));
        assert!(!same_condition(&both, &rule()));
    }

    #[test]
    fn only_what_the_condition_reads_makes_it_another() {
        let is = condition_of(&rule());
        assert_eq!(is.facts, [fact("paid", "status == 'paid'")]);
        assert!(is.actions.is_empty() && !is.trigger.sweeps());

        let mut other = rule().action(Action::notify("sales", "{{open}}", "{{paid}}"));
        other.trigger = Trigger::sweep(Schedule::Every(Interval::minutes(5)));
        other.facts[1] = fact("open", "status == 'new'");
        assert_eq!(condition_of(&other), is, "its texts, its schedule");

        assert_ne!(condition_of(&rule().condition("paid > 2")), is);
        let mut fact_edited = rule();
        fact_edited.facts[0] = fact("paid", "status != 'open'");
        assert_ne!(condition_of(&fact_edited), is, "a fact it names");
        let mut elsewhere = rule();
        elsewhere.time_zone = "America/Merida".into();
        assert_ne!(condition_of(&elsewhere), is, "the days it counts");
        let mut every = rule();
        every.condition = None;
        assert_ne!(condition_of(&every), is);
        assert!(condition_of(&every).facts.is_empty());
    }

    #[test]
    fn the_facts_a_named_fact_names_are_kept_with_it() {
        let chain = rule()
            .fact(fact("late", "customer.open > 1"))
            .condition("late > 0");
        let kept: Vec<String> = condition_of(&chain)
            .facts
            .into_iter()
            .map(|f| f.name)
            .collect();
        assert_eq!(kept, ["open", "late"]);

        let lines = rule()
            .fact(fact("late", "active &&\n\topen > 1"))
            .condition("late > 0");
        assert_eq!(condition_of(&lines).facts.len(), 2, "on a line of its own");
    }

    #[test]
    fn existing_is_said_in_json_by_its_name() {
        assert_eq!(Existing::default(), Existing::Skip);
        for (existing, name) in [(Existing::Skip, "skip"), (Existing::Include, "include")] {
            let json = serde_json::json!(name);
            assert_eq!(serde_json::to_value(existing).unwrap(), json);
            assert_eq!(serde_json::from_value::<Existing>(json).unwrap(), existing);
        }
    }
}
