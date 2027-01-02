//! What an application's tests do to the engine's tables that the engine
//! itself never would: plant a run, a log entry or a firing as if a past
//! run had made it, hold a row or let it go, move a rule's jobs back in
//! time, and read the state of every rule, version and job as one JSON
//! value to compare before and after.
//!
//! And what keeps a sweep from costing what its table holds: [`plans`] says
//! how the database runs each statement a changed row has a sweep run, and
//! [`blocks`] what one of them read. Ask it of a small table and of a large
//! one: what grows with the table is short of an index.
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
//! magic_automations = { version = "0.28", features = ["testkit"] }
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

use crate::engine::check::expression;
use crate::engine::log::{key_text, write, Place};
use crate::engine::{jobs, Entry, Error, Invalid, InvalidCode, Job, RuleId, RunId};
use crate::query::source;
use crate::sources::Sources;
use crate::sql::ident;
use crate::until::Timing;
use crate::{At, Facts, Query, Scope, Statement, Value};
use sqlx::PgConnection;
use std::time::{Duration, SystemTime};

/// How many keys a walk lists at a time: a page of the engine's, and the one
/// more that says there is another.
const PAGE: u32 = 501;

/// How many rows one change may lead a sweep to, as the engine has it: past
/// it, the rule is read whole.
const MOST: u32 = 50_000;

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
/// leaves. The next sweep reads the row, whatever it read since: one the
/// condition does not hold of is found out of it, as ever.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn hold(conn: &mut PgConnection, rule: RuleId, key: &[Value]) -> Result<(), Error> {
    sqlx::query(
        "WITH held AS ( \
             INSERT INTO magic_automations.holding (rule_id, subject) VALUES ($1, $2) \
             ON CONFLICT DO NOTHING) \
         INSERT INTO magic_automations.due (rule_id, subject, at) \
         VALUES ($1, $2, '-infinity') \
         ON CONFLICT (rule_id, subject) DO UPDATE \
         SET at = excluded.at, owed = false, tries = 0",
    )
    .bind(rule.0)
    .bind(key_text(key))
    .execute(conn)
    .await?;
    Ok(())
}

/// Forgets that the row `key` holds the condition of `rule`: the rule fires
/// for it the next time it does, which the next sweep looks at, whether the
/// row changed or not.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn release(conn: &mut PgConnection, rule: RuleId, key: &[Value]) -> Result<(), Error> {
    sqlx::query(
        "WITH freed AS ( \
             DELETE FROM magic_automations.holding WHERE rule_id = $1 AND subject = $2) \
         INSERT INTO magic_automations.due (rule_id, subject, at, owed) \
         VALUES ($1, $2, now(), true) \
         ON CONFLICT (rule_id, subject) DO UPDATE \
         SET at = excluded.at, owed = true, tries = 0",
    )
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
/// something that must change none of them. What the engine keeps of how it
/// finds a rule's rows is left out: its sweeps and its heartbeat change it.
///
/// # Errors
///
/// [`Error::Database`] when the database fails.
pub async fn snapshot(conn: &mut PgConnection) -> Result<serde_json::Value, Error> {
    let state: sqlx::types::Json<serde_json::Value> = sqlx::query_scalar(
        "SELECT jsonb_build_object( \
           'rules', (SELECT COALESCE(jsonb_agg(to_jsonb(r) \
                                - ARRAY['plan', 'watch_since', 'watch_on', 'noted', \
                                        'walked_at', 'walk'] ORDER BY r.id), '[]'::jsonb) \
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

/// Whether a sweep of `rule` reads only what changes: its tables are watched
/// for certain, it was walked since, and nothing asked for another walk.
/// `false` for no rule.
///
/// A rule just activated takes a sweep or two, and more while a transaction
/// older than its watch is open anywhere in the database cluster — another
/// test's, in a database of its own: a test that needs it sweeps until this
/// says so.
///
/// # Errors
///
/// [`sqlx::Error`] when the database fails.
pub async fn noted(conn: &mut PgConnection, rule: RuleId) -> Result<bool, sqlx::Error> {
    let noted: Option<bool> = sqlx::query_scalar(
        "SELECT noted AND NOT EXISTS (SELECT 1 FROM magic_automations.spread s \
                                      WHERE s.rule_id = r.id AND s.place = 0) \
         FROM magic_automations.rules r WHERE id = $1",
    )
    .bind(rule.0)
    .fetch_optional(conn)
    .await?;
    Ok(noted.unwrap_or(false))
}

/// The plans, as `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` tells them, of
/// every statement the engine reads a rule of `subject` and `condition` with
/// when one row, of `key`, changes, and of a page of a walk, each with its
/// name:
///
/// - `row`: the row, read by its key, its condition decided whatever it
///   comes to;
/// - `row and its next date`: the same, saying until when that stands, for a
///   condition that changes with time;
/// - `lift <table> to <table>`: the rows of the second a change of the first
///   leads to, for each relation the condition is read through, from a row
///   the one of `key` has. None is there for a relation it has no row of:
///   plan for a row with all of them;
/// - `page`: the first page of keys a walk reads, of `owner`'s rows when
///   `owner` is given and the subject's changes are noted with their owner,
///   and of every row `conn` sees otherwise.
///
/// Every statement is run, on `conn` as it is: give it a read-only
/// transaction in which it reads as the automations' role, with what the
/// policies ask of the session — what [`Session::begin`] does.
///
/// [`Session::begin`]: crate::engine::Session::begin
///
/// # Errors
///
/// [`Error::Invalid`] for a subject that is not there, or a condition that
/// does not check; [`Error::Facts`] for a subject with no primary key, or a
/// key of another length than it; [`Error::Database`] when the database
/// refuses.
pub async fn plans(
    conn: &mut PgConnection,
    facts: &Facts,
    subject: &str,
    condition: &str,
    owner: Option<&str>,
    key: &[Value],
    at: &At,
) -> Result<Vec<(String, serde_json::Value)>, Error> {
    let query = facts
        .query(subject)
        .map_err(|e| Invalid::new(InvalidCode::UnknownSubject, "subject", e.to_string()))?
        .filter(condition)
        .map_err(|e| expression("condition", &e))?;
    let mut plans = Vec::new();

    let scope = Scope::Keys(vec![key.to_vec()]);
    // Unfiltered, as a row the condition does not hold of is read too: one
    // the database left out would have none of its facts computed.
    let whole = query.clone().unfiltered();
    let row = whole.statement(&scope, at)?;
    plans.push(("row".to_owned(), explained(conn, &row).await?));
    if let Timing::Dated = query.timing(at.time_zone()) {
        let dated = whole.dated().statement(&scope, at)?;
        let plan = explained(conn, &dated).await?;
        plans.push(("row and its next date".to_owned(), plan));
    }

    let sources = query.sources();
    let links = links_of(conn, &query, &sources, key).await?;
    for (node, source) in sources.nodes.iter().enumerate() {
        let (Some(parent), Some(link)) = (source.parent, &links[node]) else {
            continue;
        };
        let lift = query.lift(&sources, node, std::slice::from_ref(link), MOST)?;
        let name = format!(
            "lift {} to {}",
            source.subject, sources.nodes[parent].subject
        );
        plans.push((name, explained(conn, &lift).await?));
    }

    // Only a table that says whose each row is lists one owner's.
    let watch = query.root().watch.as_ref();
    let owner = owner.filter(|_| watch.is_some_and(|watch| watch.owner.is_some()));
    let page = query.keys_after(owner, None, PAGE)?;
    plans.push(("page".to_owned(), explained(conn, &page).await?));
    Ok(plans)
}

/// The shared blocks, hit and read, of a plan as [`plans`] and
/// [`Query::explain`](crate::Query::explain) answer it: what the statement
/// read, whatever the machine and its cache.
///
/// # Panics
///
/// When `plan` is none that `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` tells:
/// one that read nothing would pass for a cheap one.
pub fn blocks(plan: &serde_json::Value) -> u64 {
    // Those of its top node are those of all below it.
    let top = &plan[0]["Plan"];
    let read = |which: &str| {
        top[which]
            .as_u64()
            .unwrap_or_else(|| panic!("`{which}` is in no plan of EXPLAIN (ANALYZE, BUFFERS)"))
    };
    read("Shared Hit Blocks") + read("Shared Read Blocks")
}

/// How the database runs `statement`, which it does.
async fn explained(
    conn: &mut PgConnection,
    statement: &Statement,
) -> Result<serde_json::Value, Error> {
    let sql = format!(
        "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {}",
        statement.sql()
    );
    let plan: serde_json::Value = sqlx::query_scalar_with(&sql, statement.arguments()?)
        .persistent(false)
        .fetch_one(conn)
        .await?;
    Ok(plan)
}

/// Of each of `sources`, what a change of a row the row `key` has would be
/// noted by; none where it has no such row, nor any further from it.
async fn links_of(
    conn: &mut PgConnection,
    query: &Query<'_>,
    sources: &Sources,
    key: &[Value],
) -> Result<Vec<Option<Vec<String>>>, Error> {
    let mut links: Vec<Option<Vec<String>>> = Vec::with_capacity(sources.nodes.len());
    for node in &sources.nodes {
        let Some(parent) = node.parent else {
            links.push(key.iter().map(Value::key_text).collect());
            continue;
        };
        let Some(link) = &links[parent] else {
            links.push(None);
            continue;
        };
        let parent = &sources.nodes[parent];
        let subject = query
            .facts
            .catalog()
            .subject(&parent.subject)
            .expect("a subject of the catalogue");
        let mut conditions = Vec::new();
        for (i, name) in parent.link.iter().enumerate() {
            let column = format!("p.{}", ident(name));
            let declared = subject.field(name).and_then(|f| f.declared.as_deref());
            conditions.push(match declared {
                Some(ty) => format!("{column} = ${}::text::{ty}", i + 1),
                None => format!("{column}::text = ${}::text", i + 1),
            });
        }
        let columns = node.parent_columns.iter();
        let columns: Vec<String> = columns.map(|name| format!("p.{}", ident(name))).collect();
        conditions.extend(columns.iter().map(|c| format!("{c} IS NOT NULL")));
        let texts: Vec<String> = columns.iter().map(|c| format!("{c}::text")).collect();
        let sql = format!(
            "SELECT ARRAY[{}] FROM {} p WHERE {} LIMIT 1",
            texts.join(", "),
            source(&query.tables, subject),
            conditions.join(" AND "),
        );
        let mut found = sqlx::query_scalar(&sql).persistent(false);
        for value in link {
            found = found.bind(value);
        }
        let found = found.fetch_optional(&mut *conn).await?;
        links.push(found);
    }
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_blocks_of_a_plan_are_those_of_its_top_node() {
        let plan = json!([{
            "Plan": {
                "Node Type": "Sort",
                "Shared Hit Blocks": 7,
                "Shared Read Blocks": 2,
                "Plans": [{"Shared Hit Blocks": 6, "Shared Read Blocks": 2}],
            },
            "Execution Time": 0.1,
        }]);
        assert_eq!(blocks(&plan), 9);
    }

    #[test]
    #[should_panic(expected = "is in no plan")]
    fn what_is_no_plan_with_its_buffers_has_no_blocks() {
        blocks(&json!([{"Plan": {"Node Type": "Result"}}]));
    }
}
