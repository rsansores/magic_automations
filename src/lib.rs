//! Let the people who use your application write their own automations —
//! *when something becomes true, do this* — safely, over its PostgreSQL
//! data: rules checked against the schema when they are saved, run on
//! events, schedules or demand, with limits, durable actions, a log of
//! every run and a test against the past. The editor for Vue 3 is
//! [`magic_automations_vue`](https://www.npmjs.com/package/magic_automations_vue);
//! a [live demo](https://rsansores.github.io/magic_automations/) runs in the
//! browser.
//!
//! The facts a PostgreSQL application can automate over, read from the
//! database itself.
//!
//! An automation's condition is about facts: the fields of the row an event
//! is about, and of the rows related to it. [`Catalog::introspect`] reads
//! them from the schema — the tables and views the automations' role can
//! read ([`Subject`]s), their columns typed and described by their comments
//! ([`Field`]s), and the foreign keys between them, walked either way
//! ([`Relation`]s); a view's keys, which the database does not hold, are
//! declared, and so may be the column that names a row's tenant
//! ([`Introspection`], [`Catalog::introspect_with`]). Nothing else is
//! declared: a fact is a column, its description the column's comment, and
//! what an automation may see is what its role is granted. Row-level
//! security still decides which rows it sees: a role that bypasses it is
//! refused (see [`Catalog::introspect_with`] and
//! [`Error::BypassesRowSecurity`]).
//!
//! A fact path names a field from a subject, through relations
//! (`customer.district.name` from an order); [`Catalog::resolve`] resolves
//! it to a [`Fact`], or refuses it naming the segment that is not there. A
//! relation is named after its own key's column (`customer_id` →
//! `customer`), a tenant's column a composite key carries not counted
//! ([`Relation`]).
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
//! The [`engine`] runs rules over the facts: versioned rules kept as data,
//! set off by events (from NATS JetStream with the `jetstream` feature), by
//! sweeps that fire when a condition becomes true, or on demand; an
//! optional AI question asked only of the rows the condition holds of,
//! and told only the facts the rule lists; guards; durable jobs for its
//! actions; a run log; backtests; and rules drafted by the AI from a
//! person's description, checked as a saved rule is.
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
//! # Features
//!
//! - `serde`: `Serialize` and `Deserialize` for values. A rule, and the
//!   formulas, aggregations and windows of its calculated facts, are stored
//!   as JSON whatever the features, and what a front end reads —
//!   [`Facts::listing`], and the engine's rules, versions, log entries and
//!   backtests — is serialized whatever the features too.
//! - `jetstream`: [`engine::jetstream`], the engine's trigger on events in
//!   NATS JetStream.
//! - `utoipa`: `utoipa::ToSchema` for what an application's HTTP API
//!   takes and answers of the engine — [`engine::Definition`],
//!   [`engine::Saving`], [`engine::Rule`], [`engine::Version`],
//!   [`engine::Invalid`] and every type they hold — each schema named
//!   `Automation…`, every text, number and list bounded as the engine
//!   checks it; the schemas of what the engine answers (a log entry, a
//!   folded run, a run's summary, the listing, the vocabulary, a backtest);
//!   `openapi::OperationInputs`, which says the input of each operation an
//!   execute action runs; and `openapi::OfferedOperation`, which reads
//!   those operations of the application's own document.
//! - `magic_fields`: `fields`, which makes every field of a
//!   [`magic_fields`](https://docs.rs/magic_fields) table of values a fact
//!   of its owner's, read from the column of its type
//!   (`fields::FieldFacts`).
//! - `testkit`: `testkit`, what an application's tests do to the engine's
//!   tables that the engine never would — plant a run's log and firings,
//!   hold a row, age a rule's jobs, snapshot every rule, version and job.
//!   Enabled under `[dev-dependencies]` only: it writes the engine's tables
//!   with no check.
//!
//! # Public dependencies
//!
//! - [`sqlx`] 0.8: the pool a catalogue is read through, the executor a
//!   query runs on, and the database error ([`Error::Database`]).
//! - [`serde_json`] 1: an event's body, a write's input and answer, and the
//!   facts a log entry holds.
//! - [`magic_channels`] 0.3: the channels an owner's messages go through
//!   ([`engine::Channels`]), and the statuses their providers post of them
//!   ([`engine::Engine::record_delivery`]).
//! - [`async_trait`] 0.1: the engine's traits are `#[async_trait]`, so they
//!   are held as `dyn`; an application implements them with it too.
//! - [`async_nats`](https://docs.rs/async-nats) 0.50, with `jetstream`: the
//!   JetStream context the listener reads through.
//! - [`utoipa`](https://docs.rs/utoipa) 5, with `utoipa`: the schemas
//!   ([`utoipa::ToSchema`](https://docs.rs/utoipa/5/utoipa/trait.ToSchema.html))
//!   and the document an operation's inputs are laid over.
//! - [`magic_fields`](https://docs.rs/magic_fields) 0.1 and
//!   [`uuid`](https://docs.rs/uuid) 1, with `magic_fields`: the fields an
//!   application hands over, and the ids of their options.
//!
//! A moment is a [`std::time::SystemTime`]. CEL is [cel](https://docs.rs/cel),
//! inside the crate: no type of it is in the API.

#![deny(missing_docs)]

mod catalog;
pub mod engine;
mod error;
mod expr;
mod facts;
#[cfg(feature = "magic_fields")]
pub mod fields;
mod formula;
mod introspect;
mod keyed;
mod lint;
mod listing;
mod model;
#[cfg(feature = "utoipa")]
pub mod openapi;
mod options;
mod path;
mod query;
mod role;
mod sources;
mod sql;
mod strict;
#[cfg(feature = "testkit")]
pub mod testkit;
mod until;
mod value;
mod window;

pub use catalog::Catalog;
pub use error::{Error, RlsBypass};
pub use expr::{Cause, ExpressionError, Position};
pub use facts::{DefinitionError, Facts};
pub use formula::{Aggregation, Formula, Function};
pub use keyed::{KeyedChoice, KeyedType, KeyedValue};
pub use lint::{Conventions, Finding, Report};
pub use listing::{
    FactKind, FieldKind, ListedFact, ListedRelation, ListedSubject, Listing, Thresholds,
};
pub use model::{Cardinality, Field, FieldType, Relation, Subject, Table, Trigger};
pub use options::{Introspection, View};
pub use path::{Fact, PathError, Walk};
pub use query::{At, Query, Row, Scope, TimeZoneError};
pub use sql::Statement;
pub use value::{Value, ValueType};
pub use window::{Window, WindowError};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
