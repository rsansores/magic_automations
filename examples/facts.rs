//! Prints the catalogue a role sees, then resolves a fact path.
//!
//! ```sh
//! createdb shop
//! psql shop -c 'CREATE ROLE automations_reader NOLOGIN' -f examples/schema.sql
//! DATABASE_URL=postgres:///shop cargo run --example facts -- order_lines order.customer.district.name
//! ```

use magic_automations::{Cardinality, Catalog};
use sqlx::PgPool;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("DATABASE_URL")?;
    let pool = PgPool::connect(&url).await?;
    let catalog = Catalog::introspect(&pool, "automations_reader").await?;

    for subject in catalog.subjects() {
        println!(
            "{} — {}",
            subject.name(),
            subject.description().unwrap_or("(undescribed)")
        );
        for field in subject.fields() {
            let description = field.description().unwrap_or("(undescribed)");
            println!("  .{}: {:?} — {description}", field.name(), field.ty());
        }
        for relation in subject.relations() {
            let arrow = match relation.cardinality() {
                Cardinality::ManyToOne => "->",
                Cardinality::OneToMany => "->>",
            };
            println!("  .{} {arrow} {}", relation.name(), relation.target());
        }
    }

    let mut args = std::env::args().skip(1);
    if let (Some(root), Some(path)) = (args.next(), args.next()) {
        match catalog.resolve(&root, &path) {
            Ok(fact) => println!(
                "{root}.{path} is {}.{}: {:?}{}",
                fact.subject().name(),
                fact.field().name(),
                fact.field().ty(),
                if fact.is_many() {
                    ", any number of them"
                } else {
                    ""
                }
            ),
            Err(e) => println!("{root}.{path}: {e}"),
        }
    }
    Ok(())
}
