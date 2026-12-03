//! A rule's sweep lease: one sweep of a rule runs at a time, start to end.
//! The run that holds it is its fence: whatever a sweep writes, it writes
//! only while the rule still names it, checked in the writing transaction.
//! Times are the database's clock, which every process shares.

use super::{RuleId, RunId};
use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use std::time::Duration;

/// How long a sweep holds its rule once it took it, or renewed it: a sweep
/// whose process stopped frees its rule after it.
pub(crate) const LEASE: Duration = Duration::from_secs(10 * 60);

/// Takes `rule` for the sweep `run`, unless another sweep holds it: whether
/// it took it.
pub(crate) async fn take(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
) -> Result<bool, sqlx::Error> {
    let taken = sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_run = $2, sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND (sweep_until IS NULL OR sweep_until < clock_timestamp())",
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
/// `next`, unless another sweep holds it or the tick was taken: whether it
/// took both.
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

/// Renews `run`'s lease of `rule`: whether it still held it.
pub(crate) async fn renew(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
) -> Result<bool, sqlx::Error> {
    let renewed = sqlx::query(
        "UPDATE magic_automations.rules \
         SET sweep_until = clock_timestamp() + make_interval(secs => $3) \
         WHERE id = $1 AND sweep_run = $2",
    )
    .bind(rule.0)
    .bind(run.0)
    .bind(LEASE.as_secs_f64())
    .execute(conn)
    .await?
    .rows_affected();
    Ok(renewed > 0)
}

/// Whether `run` still holds `rule`, locking the rule row until the
/// transaction `conn` is in ends, so that no other sweep takes it meanwhile.
pub(crate) async fn fence(
    conn: &mut PgConnection,
    rule: RuleId,
    run: RunId,
) -> Result<bool, sqlx::Error> {
    let held: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM magic_automations.rules WHERE id = $1 AND sweep_run = $2 FOR UPDATE",
    )
    .bind(rule.0)
    .bind(run.0)
    .fetch_optional(conn)
    .await?;
    Ok(held.is_some())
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
