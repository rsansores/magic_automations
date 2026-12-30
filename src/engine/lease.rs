//! A rule's sweep lease: one sweep of a rule runs at a time, start to end,
//! and none while its baseline is recorded, which holds the same lease.
//! The run that holds it is its fence: whatever a sweep writes, it writes
//! only while the rule still names it, checked in the writing transaction.
//! Times are the database's clock, which every process shares.

use super::{RuleId, RunId, RunOutcome};
use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use std::time::Duration;

/// How long a sweep holds its rule once it took it, or renewed it: a sweep
/// whose process stopped frees its rule after it.
pub(crate) const LEASE: Duration = Duration::from_secs(10 * 60);

/// How long a run that records a baseline holds its rule once it took it, or
/// renewed it, which it does all the while it reads: no sweep of the rule
/// runs until the baseline is recorded, so one whose process stopped is not
/// waited for as long.
const BASELINE: Duration = Duration::from_secs(2 * 60);

/// Takes `rule` for the sweep `run`, unless another sweep holds it, it is
/// inactive or archived, or its baseline is not recorded yet: whether it
/// took it.
pub(crate) async fn take(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
) -> Result<bool, sqlx::Error> {
    let taken = sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_run = $2, sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND active AND archived_at IS NULL AND baseline_at IS NULL \
           AND (sweep_until IS NULL OR sweep_until < clock_timestamp())",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(LEASE.as_secs_f64())
    .execute(conn)
    .await?
    .rows_affected();
    Ok(taken > 0)
}

/// Takes `rule` for the sweep `run` with its due tick, moving the tick to
/// `next`, unless another sweep holds it, the tick was taken or its
/// baseline is not recorded yet: whether it took both.
pub(crate) async fn take_tick(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
    version: i32,
    next: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<bool, sqlx::Error> {
    let taken = sqlx::query(
        "UPDATE magic_automations.rules \
         SET next_tick = $4, sweep_run = $2, \
             sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND active AND version = $5 AND next_tick <= $6 \
           AND baseline_at IS NULL \
           AND (sweep_until IS NULL OR sweep_until < clock_timestamp())",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(LEASE.as_secs_f64())
    .bind(next)
    .bind(version)
    .bind(now)
    .execute(conn)
    .await?
    .rows_affected();
    Ok(taken > 0)
}

/// Takes `rule` for the run `run` that records its baseline, unless there
/// is none to record, it is not due by `due` — when that is given — or
/// another run holds the rule: whether it took it.
pub(crate) async fn take_baseline(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
    due: Option<DateTime<Utc>>,
) -> Result<bool, sqlx::Error> {
    let taken = sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_run = $2, sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND active AND archived_at IS NULL \
           AND baseline_at IS NOT NULL \
           AND ($4::timestamptz IS NULL OR baseline_at <= $4) \
           AND (sweep_until IS NULL OR sweep_until < clock_timestamp())",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(BASELINE.as_secs_f64())
    .bind(due)
    .execute(conn)
    .await?
    .rows_affected();
    Ok(taken > 0)
}

/// Renews the lease of `rule` that `run` holds to record its baseline, if it
/// still holds it and the rule is active: whether it did.
pub(crate) async fn renew_baseline(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
) -> Result<bool, sqlx::Error> {
    extend(conn, rule, run, BASELINE).await
}

/// Renews `run`'s lease of `rule` for `lease` from now, if it still holds it
/// and the rule is active: whether it did.
async fn extend(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
    lease: Duration,
) -> Result<bool, sqlx::Error> {
    sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND sweep_run = $2 AND active AND archived_at IS NULL",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(lease.as_secs_f64())
    .execute(conn)
    .await
    .map(|renewed| renewed.rows_affected() > 0)
}

/// Renews `run`'s lease of `rule`, read at `version`: why the sweep ends, if
/// it no longer holds it.
pub(crate) async fn renew(
    conn: &mut PgConnection,
    (rule, version): (RuleId, i32),
    run: RunId,
) -> Result<Option<RunOutcome>, sqlx::Error> {
    if extend(&mut *conn, rule, run, LEASE).await? {
        // Whether it is as it was read is told before anything is written.
        return Ok(None);
    }
    fence(conn, (rule, version), run).await
}

/// Why the sweep `run` ends, if it no longer holds `rule` as it read it, at
/// `version` — the rule was archived, deactivated or edited, or another run
/// took it — locking the rule row against a takeover, an archive, a
/// deactivation and an edit until the transaction `conn` is in ends. A sweep
/// that took the rule after an edit it did not read ends too: what it would
/// record is of the condition before.
pub(crate) async fn fence(
    conn: &mut PgConnection,
    (rule, version): (RuleId, i32),
    run: RunId,
) -> Result<Option<RunOutcome>, sqlx::Error> {
    let state: Option<(bool, bool, bool, bool)> = sqlx::query_as(
        "SELECT archived_at IS NOT NULL, active, version = $3, \
                sweep_run IS NOT DISTINCT FROM $2 \
         FROM magic_automations.rules WHERE id = $1 FOR SHARE",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(version)
    .fetch_optional(conn)
    .await?;
    Ok(match state {
        Some((true, ..)) => Some(RunOutcome::Archived),
        Some((_, false, ..)) | None => Some(RunOutcome::Deactivated),
        Some((_, _, false, _)) => Some(RunOutcome::Superseded),
        Some((.., false)) => Some(RunOutcome::LeaseLost),
        Some(_) => None,
    })
}

/// Frees `rule`, if `run` holds it.
pub(crate) async fn release(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE magic_automations.rules SET sweep_run = NULL, sweep_until = NULL \
         WHERE id = $1 AND sweep_run = $2",
    )
    .bind(rule.0)
    .bind(run.0)
    .execute(conn)
    .await
    .map(drop)
}
