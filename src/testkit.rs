//! What an application's tests do to the engine's tables that the engine
//! itself never would: plant a run, a log entry or a firing as if a past
//! run had made it, hold a row or let it go, move a rule's jobs back in
//! time, and read the state of every rule, version and job as one JSON
//! value to compare before and after.
//!
//! Only for tests (feature `testkit`): nothing here checks a rule or keeps
//! the engine's invariants — a planted entry is stored as given. With it an
//! application's tests stop reading and writing the schema
//! `magic_automations` by hand, and keep working when a release changes it.
//!
//! **Enable it under `[dev-dependencies]` only**, never under
//! `[dependencies]` — nor in a crate a production build depends on, where
//! a workspace's feature unification would turn it on there too. Each
//! function here writes the engine's tables with no check: it moves every
//! job of a rule, decides whether a row fires, plants history, and
//! `snapshot` reads every owner's rules and jobs.
//!
//! A sweep just activated, or its condition edited, waits for its baseline,
//! which records what holds and overwrites what [`hold`] and [`release`]
//! said: call [`Engine::take_baseline`](crate::engine::Engine::take_baseline)
//! before them, and before the sweep.
//!
//! ```toml
//! [dev-dependencies]
//! magic_automations = { version = "0.27", features = ["testkit"] }
//! ```
//!
//! ```no_run
//! # async fn example(pool: sqlx::PgPool, rule: magic_automations::engine::RuleId) {
//! use magic_automations::{engine::Entry, testkit, Value};
//! use std::time::{Duration, SystemTime};
//!
//! let mut conn = pool.acquire().await.unwrap();
//! let key = [Value::Int(7)];
//! let run = testkit::run(&mut conn).await.unwrap();
//! testkit::log(&mut conn, rule, 1, run, Some(&key), SystemTime::now(), &Entry::NotReadable)
//!     .await
//!     .unwrap();
//! testkit::hold(&mut conn, rule, &key).await.unwrap();
//! testkit::age_jobs(&mut conn, rule, Duration::from_secs(3_600)).await.unwrap();
//! # }
//! ```

use crate::engine::log::{key_text, write, Place};
use crate::engine::{jobs, Entry, Error, Job, RuleId, RunId};
use crate::Value;
use sqlx::PgConnection;
use std::time::{Duration, SystemTime};

/// A new run's id, as the engine numbers its runs: for the entries and
/// firings planted under it.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn run(conn: &mut PgConnection) -> Result<RunId, Error> {
    let id: i64 = sqlx::query_scalar("SELECT nextval('magic_automations.runs')")
        .fetch_one(conn)
        .await?;
    Ok(RunId(id))
}

/// Plants `entry` in the run log of `run`, of `version` of `rule`, about the
/// row `key` (`None` for an entry about the run), logged at `at`: read back
/// by [`Engine::log`](crate::engine::Engine::log) and every read of runs as
/// if the run had logged it.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn log(
    conn: &mut PgConnection,
    rule: RuleId,
    version: i32,
    run: RunId,
    key: Option<&[Value]>,
    at: SystemTime,
    entry: &Entry,
) -> Result<(), Error> {
    let subject = key.map(key_text);
    let place = Place {
        run,
        rule,
        version,
        subject: subject.as_deref(),
    };
    write(conn, at, place, entry).await?;
    Ok(())
}

/// Plants a firing of `version` of `rule` for the row `key` in `window`, by
/// `run` at `at`: the row then counts as fired in that window (a firing
/// already there is left as it was), and in
/// [`Engine::fired_since`](crate::engine::Engine::fired_since).
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn fired(
    conn: &mut PgConnection,
    rule: RuleId,
    version: i32,
    key: &[Value],
    window: &str,
    run: RunId,
    at: SystemTime,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO magic_automations.fired (rule_id, version, subject, window_key, run, at) \
         VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
    )
    .bind(rule.0)
    .bind(version)
    .bind(key_text(key))
    .bind(window)
    .bind(run.0)
    .bind(crate::value::clamped(at))
    .execute(conn)
    .await?;
    Ok(())
}

/// Marks the row `key` as holding the condition of `rule` already, so a rule
/// that fires when a row enters its condition does not fire for it until it
/// leaves.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn hold(conn: &mut PgConnection, rule: RuleId, key: &[Value]) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO magic_automations.holding (rule_id, subject) VALUES ($1, $2) \
         ON CONFLICT DO NOTHING",
    )
    .bind(rule.0)
    .bind(key_text(key))
    .execute(conn)
    .await?;
    Ok(())
}

/// Forgets that the row `key` holds the condition of `rule`: the rule fires
/// for it the next time it does.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn release(conn: &mut PgConnection, rule: RuleId, key: &[Value]) -> Result<(), Error> {
    sqlx::query("DELETE FROM magic_automations.holding WHERE rule_id = $1 AND subject = $2")
        .bind(rule.0)
        .bind(key_text(key))
        .execute(conn)
        .await?;
    Ok(())
}

/// Whether the row `key` holds the condition of `rule`, as the engine
/// remembers it.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn holds(conn: &mut PgConnection, rule: RuleId, key: &[Value]) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM magic_automations.holding \
         WHERE rule_id = $1 AND subject = $2)",
    )
    .bind(rule.0)
    .bind(key_text(key))
    .fetch_one(conn)
    .await?)
}

/// Moves every job of `rule` back by `by`: when it was made and when it
/// runs (or its approval expires), as if that much time had passed since.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn age_jobs(conn: &mut PgConnection, rule: RuleId, by: Duration) -> Result<(), Error> {
    let micros = i64::try_from(by.as_micros()).unwrap_or(i64::MAX);
    sqlx::query(
        "UPDATE magic_automations.jobs \
         SET created_at = created_at - make_interval(secs => $2::float8 / 1e6), \
             run_at = run_at - make_interval(secs => $2::float8 / 1e6) \
         WHERE rule_id = $1",
    )
    .bind(rule.0)
    .bind(micros)
    .execute(conn)
    .await?;
    Ok(())
}

/// When `rule`'s schedule next sweeps it: `None` for a rule that is not
/// active or has no schedule.
///
/// # Errors
///
/// [`Error::Database`] when the database fails; [`Error::UnknownRule`] for
/// no rule.
pub async fn next_tick(conn: &mut PgConnection, rule: RuleId) -> Result<Option<SystemTime>, Error> {
    let tick: Option<Option<chrono::DateTime<chrono::Utc>>> =
        sqlx::query_scalar("SELECT next_tick FROM magic_automations.rules WHERE id = $1")
            .bind(rule.0)
            .fetch_optional(conn)
            .await?;
    Ok(tick.ok_or(Error::UnknownRule(rule))?.map(SystemTime::from))
}

/// Every job about the row `key`, of any rule, by id.
///
/// # Errors
///
/// [`Error::Database`] when the database fails; [`Error::Schema`] for a
/// job in a state this build does not know.
pub async fn jobs_about(conn: &mut PgConnection, key: &[Value]) -> Result<Vec<Job>, Error> {
    let rows: Vec<jobs::JobRow> = sqlx::query_as(&format!(
        "SELECT {} FROM magic_automations.jobs j WHERE j.subject = $1 ORDER BY j.id",
        jobs::JOB
    ))
    .bind(key_text(key))
    .fetch_all(conn)
    .await?;
    rows.into_iter().map(jobs::job_of).collect()
}

/// Every rule, version and job, as one JSON object of three arrays
/// (`rules` by id, `versions` by rule and version, `jobs` by id), each row
/// with its columns by name: what a test compares before and after
/// something that must change none of them.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn snapshot(conn: &mut PgConnection) -> Result<serde_json::Value, Error> {
    let state: sqlx::types::Json<serde_json::Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object( \
           'rules', (SELECT COALESCE(jsonb_agg(to_jsonb(r) ORDER BY r.id), '[]'::jsonb) \
                       FROM magic_automations.rules r), \
           'versions', (SELECT COALESCE(jsonb_agg(to_jsonb(v) ORDER BY v.rule_id, v.version), \
                                        '[]'::jsonb) \
                          FROM magic_automations.versions v), \
           'jobs', (SELECT COALESCE(jsonb_agg(to_jsonb(j) ORDER BY j.id), '[]'::jsonb) \
                      FROM magic_automations.jobs j))",
    )
    .fetch_one(conn)
    .await?;
    Ok(state.0)
}
