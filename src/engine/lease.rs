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
/// is none to record or another run holds the rule: whether it took it.
pub(crate) async fn take_baseline(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
) -> Result<bool, sqlx::Error> {
    let taken = sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_run = $2, sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND active AND archived_at IS NULL \
           AND baseline_at IS NOT NULL \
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

/// Renews `run`'s lease of `rule`, read at `version`: why the sweep ends, if
/// it no longer holds it.
pub(crate) async fn renew(
    conn: &mut PgConnection,
    (rule, version): (RuleId, i32),
    run: RunId,
) -> Result<Option<RunOutcome>, sqlx::Error> {
    let renewed = sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND sweep_run = $2 AND active AND archived_at IS NULL",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(LEASE.as_secs_f64())
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if renewed > 0 {
        return Ok(None);
    }
    fence(conn, (rule, version), run).await
}

/// Why the sweep `run` ends, if it no longer holds `rule`, read at
/// `version` — the rule was archived, or its condition edited (which take
/// its lease), or deactivated, or another run took it — locking the rule row
/// against a takeover, an archive and a deactivation until the transaction
/// `conn` is in ends.
pub(crate) async fn fence(
    conn: &mut PgConnection,
    (rule, version): (RuleId, i32),
    run: RunId,
) -> Result<Option<RunOutcome>, sqlx::Error> {
    let state: Option<(bool, bool, bool, bool)> = sqlx::query_as(
        "SELECT archived_at IS NOT NULL, sweep_run IS NOT DISTINCT FROM $2, active, \
                version = $3 \
         FROM magic_automations.rules WHERE id = $1 FOR SHARE",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(version)
    .fetch_optional(conn)
    .await?;
    Ok(match state {
        Some((true, ..)) => Some(RunOutcome::Archived),
        Some((false, false, _, false)) => Some(RunOutcome::Superseded),
        Some((false, false, _, true)) => Some(RunOutcome::LeaseLost),
        Some((false, true, false, _)) | None => Some(RunOutcome::Deactivated),
        Some((false, true, true, _)) => None,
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
