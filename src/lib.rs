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
//! - [`sqlx`] 0.8: the pool a catalogue is read through, and the database
//!   error ([`Error::Database`]).

#![deny(missing_docs)]

mod catalog;
mod error;
mod introspect;
mod lint;
mod model;
mod path;

pub use catalog::Catalog;
pub use error::Error;
pub use lint::{Conventions, Finding, Report};
pub use model::{Cardinality, Field, FieldType, Relation, Subject, Table, Trigger};
pub use path::{Fact, PathError};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
