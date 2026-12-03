//! The facts a PostgreSQL application can automate over, read from the
//! database itself.
//!
//! An automation's condition is about facts: the fields of the row an event
//! is about, and of the rows related to it. [`Catalog::introspect`] reads
//! them from the schema — the tables the automations' role can read
//! ([`Subject`]s), their columns typed and described by their comments
//! ([`Field`]s), and the foreign keys between them, walked either way
//! ([`Relation`]s). Nothing is declared twice: a fact is a column, its
//! description the column's comment, and what an automation may see is what
//! its role is granted. Row-level security still decides which rows it sees,
//! for a role it holds (see [`Catalog::introspect_in`]).
//!
//! A fact path names a field from a subject, through relations
//! (`customer.district.name` from an order); [`Catalog::resolve`] resolves
//! it to a [`Fact`], or refuses it naming the segment that is not there. A
//! relation is named after its own key alone ([`Relation`]), so no change
//! elsewhere in the schema renames it.
//! [`Catalog::lint`] reports what keeps the schema from serving its
//! automations, as a [`Report`] a test asserts clean.
//!
//! [`Facts`] are what conditions are written over: the catalogue's fields,
//! and the facts defined on its subjects — calculated facts, aggregations
//! stored as data ([`Facts::define`], [`Formula`], [`Aggregation`],
//! [`Window`]), and the rare one a Rust function computes
//! ([`Facts::register_fact`]). A condition is CEL, checked against the
//! facts before it is saved ([`Facts::check`]), the error naming its
//! position and cause ([`ExpressionError`]). A [`Query`] reads the facts of
//! any number of rows of a subject in one SQL statement, each aggregation a
//! grouped subquery of it; the part of its condition the database computes
//! as CEL would is the statement's `WHERE`, and the rest is evaluated in
//! memory. CEL is for conditions alone: a calculated fact is data, not a
//! program.
//!
//! ```no_run
//! use magic_automations::{Catalog, Conventions, Table};
//!
//! struct Mine;
//!
//! impl Conventions for Mine {
//!     fn is_audited(&self, table: &Table) -> bool {
//!         table.triggers().iter().any(|t| t.function() == "audit_row")
//!     }
//!     fn emits(&self, table: &Table) -> bool {
//!         ["orders", "customers"].contains(&table.name())
//!     }
//! }
//!
//! # async fn run(pool: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
//! let catalog = Catalog::introspect(&pool, "automations").await?;
//!
//! let fact = catalog.resolve("orders", "customer.district.name")?;
//! println!("{}: {:?}", fact.path(), fact.field().ty());
//!
//! catalog.lint(&Mine).assert_clean();
//! # Ok(())
//! # }
//! ```
//!
//! # Public dependencies
//!
//! - [`sqlx`] 0.8: the pool a catalogue is read through, the executor a
//!   query runs on, and the database error ([`Error::Database`]).
//!
//! A moment is a [`std::time::SystemTime`]. CEL is [cel](https://docs.rs/cel),
//! inside the crate: no type of it is in the API.

#![deny(missing_docs)]

mod catalog;
mod error;
mod expr;
mod facts;
mod formula;
mod introspect;
mod lint;
mod model;
mod path;
mod query;
mod sql;
mod value;
mod window;

pub use catalog::Catalog;
pub use error::Error;
pub use expr::{Cause, ExpressionError, Position};
pub use facts::{DefinitionError, Facts};
pub use formula::{Aggregation, Formula, Function};
pub use lint::{Conventions, Finding, Report};
pub use model::{Cardinality, Field, FieldType, Relation, Subject, Table, Trigger};
pub use path::{Fact, PathError, Walk};
pub use query::{At, Query, Row, Scope, TimeZoneError};
pub use sql::Statement;
pub use value::{Value, ValueType};
pub use window::{Window, WindowError};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
