//! Defines a calculated fact, checks a condition over it, and reads every
//! customer in one statement: a read by hand, of a small table. The engine's
//! own sweeps read a page of rows at a time, or only those that changed.
//!
//! ```sh
//! createdb shop
//! psql shop -c 'CREATE ROLE automations_reader NOLOGIN' -f examples/schema.sql
//! DATABASE_URL=postgres:///shop cargo run --example sweep -- "spent_30d > 100.0 && district.name == 'North'"
//! ```

use magic_automations::{Aggregation, At, Catalog, Facts, Scope, Window};
use sqlx::PgPool;
use std::time::SystemTime;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("DATABASE_URL")?;
    let pool = PgPool::connect(&url).await?;
    let mut facts = Facts::new(Catalog::introspect(&pool, "automations_reader").await?);

    facts.define(
        "customers",
        "spent_30d",
        Aggregation::sum("orders_by_customer", "total")
            .within(Window::Days(30))
            .by("placed_at")
            .into(),
    )?;

    let condition = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "spent_30d > 100.0".to_owned());
    let query = match facts.query("customers")?.select("name")?.filter(&condition) {
        Ok(query) => query,
        Err(e) => {
            println!("{condition}\n{e}");
            return Ok(());
        }
    };
    println!("in the database: {:?}", query.in_database());
    println!("in memory: {:?}", query.in_memory());

    let at = At::new(SystemTime::now());
    for row in query.fetch(&pool, &Scope::All, &at).await? {
        if row.holds() {
            println!("{:?}: {:?}", row.key(), row.facts());
        }
    }
    Ok(())
}
