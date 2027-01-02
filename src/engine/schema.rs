//! The engine's tables, in the schema `magic_automations`: a list of steps,
//! each as released and never edited, one per [`SCHEMA_VERSION`].

use super::Error;
use sqlx::{PgConnection, PgPool};

/// The version of the engine's tables, in the schema `magic_automations`:
/// the engine refuses a database that installed another.
pub const SCHEMA_VERSION: i32 = 9;

/// The steps, in order: the `n`th (from 1) brings the tables from version
/// `n - 1` to `n`.
const MIGRATIONS: [&str; SCHEMA_VERSION as usize] = [
    include_str!("../../sql/postgres/1.sql"),
    include_str!("../../sql/postgres/2.sql"),
    include_str!("../../sql/postgres/3.sql"),
    include_str!("../../sql/postgres/4.sql"),
    include_str!("../../sql/postgres/5.sql"),
    include_str!("../../sql/postgres/6.sql"),
    include_str!("../../sql/postgres/7.sql"),
    include_str!("../../sql/postgres/8.sql"),
    include_str!("../../sql/postgres/9.sql"),
];

/// Installs and upgrades one process at a time ("AUTOINST").
const INSTALL_LOCK: i64 = 0x4155_544f_494e_5354;

/// The step to `version` of the engine's schema, as one SQL script that
/// also records the version it brings the database to — `None` for a
/// version no build of the crate has had. [`install`] runs every step a
/// database lacks; an application with migrations of its own runs each in
/// one of its own, in order, every step up to [`SCHEMA_VERSION`], and each
/// later one when a release brings it (its changelog says). A step is never
/// edited once released.
///
/// The step makes the run log a hypertable, kept 12 months and compressed,
/// when TimescaleDB is installed in the database as it runs; a plain table
/// otherwise.
#[must_use]
pub fn migration(version: i32) -> Option<String> {
    let step = MIGRATIONS.get(usize::try_from(version.checked_sub(1)?).ok()?)?;
    Some(format!(
        "{step}\nINSERT INTO magic_automations.version (id, version) VALUES (1, {version}) \
         ON CONFLICT (id) DO UPDATE SET version = excluded.version;\n"
    ))
}

/// Brings the schema `magic_automations` to this build's version, in one
/// transaction: one process at a time, every missing step or none.
///
/// # Errors
///
/// [`Error::Schema`] for a schema of a later build, or one of that name
/// that is not the crate's; [`Error::Database`] when a step fails.
pub async fn install(pool: &PgPool) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(INSTALL_LOCK)
        .execute(&mut *tx)
        .await?;
    let installed = version(&mut tx).await?.unwrap_or(0);
    if installed > SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "the schema magic_automations is version {installed}, from a later build than this \
             one ({SCHEMA_VERSION})"
        )));
    }
    for step in (installed + 1)..=SCHEMA_VERSION {
        let script = migration(step).expect("a step of this build");
        sqlx::raw_sql(&script).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Refuses a database whose schema is not at this build's version.
pub(crate) async fn check(conn: &mut PgConnection) -> Result<(), Error> {
    match version(conn).await? {
        Some(v) if v == SCHEMA_VERSION => Ok(()),
        Some(v) if v > SCHEMA_VERSION => Err(Error::Schema(format!(
            "the schema magic_automations is version {v}, from a later build than this one \
             ({SCHEMA_VERSION}): run that build, or a later one"
        ))),
        v => Err(Error::Schema(format!(
            "the schema magic_automations is {}, and this build needs version {SCHEMA_VERSION}: \
             `engine::install` brings it there, or a migration of yours runs \
             `engine::migration` for each step",
            v.map_or("not installed".to_owned(), |v| format!("version {v}"))
        ))),
    }
}

/// The version of the schema the database has: `None` when there is none.
/// A schema `magic_automations` that is not the crate's is refused.
async fn version(conn: &mut PgConnection) -> Result<Option<i32>, Error> {
    let (schema, table): (bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'magic_automations'), \
                to_regclass('magic_automations.version') IS NOT NULL",
    )
    .fetch_one(&mut *conn)
    .await?;
    if !schema {
        return Ok(None);
    }
    let version = if table {
        sqlx::query_scalar::<_, i32>("SELECT version FROM magic_automations.version WHERE id = 1")
            .fetch_optional(&mut *conn)
            .await?
    } else {
        None
    };
    version.map(Some).ok_or_else(|| {
        Error::Schema(
            "the database has a schema named `magic_automations` that is not this crate's: the \
             engine keeps its tables there, so that one needs another name"
                .to_owned(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_step_records_its_version() {
        for version in 1..=SCHEMA_VERSION {
            assert!(migration(version)
                .unwrap()
                .contains(&format!("VALUES (1, {version})")));
        }
        assert_eq!(migration(0), None);
        assert_eq!(migration(-1), None);
        assert_eq!(migration(SCHEMA_VERSION + 1), None);
    }

    /// The functions of step 9, as `(name, the text up to its body, its
    /// body)`.
    fn functions() -> Vec<(&'static str, &'static str, &'static str)> {
        MIGRATIONS[8]
            .split("CREATE FUNCTION magic_automations.")
            .skip(1)
            .map(|made| {
                let (name, _) = made.split_once('(').unwrap();
                let (head, rest) = made.split_once("$$").unwrap();
                let (body, _) = rest.split_once("$$").unwrap();
                (name, head, body)
            })
            .collect()
    }

    /// What runs in the application's own writes, as the functions' owner,
    /// finds no object by the writer's `search_path`.
    #[test]
    fn what_notes_changes_trusts_no_search_path() {
        let names: Vec<&str> = functions().iter().map(|(name, ..)| *name).collect();
        assert_eq!(
            names,
            [
                "forget_watch",
                "is_heard",
                "note_older",
                "note_changes",
                "note_deleted",
                "note_truncated",
                "note_recheck",
                "watch_table",
                "unwatch_table",
            ]
        );
        for (name, head, _) in functions() {
            assert!(
                head.contains("SET search_path = pg_catalog, pg_temp"),
                "{name}"
            );
        }
    }

    /// Every function but the engine's own trigger is nobody's to call until
    /// it is granted.
    #[test]
    fn what_notes_changes_is_not_for_everyone() {
        let (_, revoked) = MIGRATIONS[8].split_once("REVOKE ALL ON FUNCTION").unwrap();
        for (name, ..) in functions() {
            assert_eq!(
                revoked.contains(&format!("magic_automations.{name}(")),
                name != "forget_watch",
                "{name}"
            );
        }
    }

    /// A local named as a reserved word, or as a column, fails only once it
    /// runs: in the application's write.
    #[test]
    fn the_locals_of_step_9_cannot_be_taken_for_a_column() {
        for (name, _, body) in functions() {
            let Some((_, declared)) = body.split_once("DECLARE\n") else {
                continue;
            };
            let (declared, _) = declared.split_once("\nBEGIN\n").unwrap();
            // A continued declaration is indented further.
            let locals = declared
                .lines()
                .filter_map(|line| line.strip_prefix("    "))
                .filter(|line| !line.starts_with(' '));
            for local in locals {
                assert!(local.starts_with("v_"), "{name}: {local}");
            }
        }
    }
}
