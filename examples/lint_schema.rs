//! The schema lint, as a test of the application's own suite would run it.
//!
//! The database cannot say which tables are audited or which emit events,
//! so the application says, in its [`Conventions`]. Here a table is audited
//! when a trigger runs `audit_row`, and the tables that emit are the ones
//! the application's events are about — events raised from code leave no
//! trace in the schema, so the application lists them, next to the events
//! themselves. And the tables its automations sweep: each notes its changes
//! for them, by a migration that ran
//! `SELECT magic_automations.watch_table('orders')`, or the lint says it does
//! not.
//!
//! ```sh
//! DATABASE_URL=postgres:///shop cargo run --example lint_schema
//! ```

use magic_automations::{Catalog, Conventions, Table};
use sqlx::PgPool;

/// The tables the application's events are about, as `(schema, table)`.
const EMITTING: &[(&str, &str)] = &[("public", "orders"), ("public", "payouts")];

/// The tables its automations read on a schedule, as `(schema, table)`.
const SWEPT: &[(&str, &str)] = &[("public", "customers"), ("public", "orders")];

struct Shop;

impl Conventions for Shop {
    fn is_audited(&self, table: &Table) -> bool {
        table.triggers().iter().any(|t| t.function() == "audit_row")
    }

    fn emits(&self, table: &Table) -> bool {
        EMITTING.contains(&(table.schema(), table.name()))
    }

    fn is_swept(&self, table: &Table) -> bool {
        SWEPT.contains(&(table.schema(), table.name()))
    }
}

/// What the shop lives with, for now: each finding's key, and why.
const ACCEPTED: &[&str] = &[
    // The products are audited for the accountants; nothing reacts to them.
    "audited-without-event:public.products",
];

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("DATABASE_URL")?;
    let pool = PgPool::connect(&url).await?;
    let catalog = Catalog::introspect(&pool, "automations_reader").await?;

    let report = catalog.lint(&Shop).accept(ACCEPTED);
    if report.is_clean() {
        println!("the schema is clean");
    } else {
        print!("{report}");
    }
    // In a test: `report.assert_clean()`.
    Ok(())
}
