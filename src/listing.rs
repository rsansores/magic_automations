//! The facts as a front end lists them: every subject, the facts a
//! condition or a text can name on it, and the relations a path walks — as
//! JSON, for an editor's pickers and a catalogue page.

use crate::model::{Cardinality, FieldType};
use crate::{Facts, ValueType};
use serde::Serialize;

/// What [`Facts::listing`] answers: every subject of the catalogue, in the
/// catalogue's order.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Listing {
    /// The subjects.
    pub subjects: Vec<ListedSubject>,
}

/// A subject, as a front end lists it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct ListedSubject {
    /// Its name: what a rule's `subject` says.
    pub name: String,
    /// Its table's comment, if any.
    pub description: Option<String>,
    /// Whether a rule can be about it: it has a primary key the role can
    /// read, which names a row.
    pub keyed: bool,
    /// Its fields, in the table's order, then the facts defined on it, by
    /// name.
    pub facts: Vec<ListedFact>,
    /// Its relations, by name.
    pub relations: Vec<ListedRelation>,
}

/// A fact of a subject: a field, or one defined on it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct ListedFact {
    /// Its name, the last segment of a path that reaches it.
    pub name: String,
    /// What it is.
    pub kind: FactKind,
    /// The CEL type of its values; none for a field no condition can use
    /// (JSON, an array, another type).
    pub value_type: Option<ValueType>,
    /// A field's type, as the catalogue reads it: `text`, `integer`,
    /// `decimal`, `boolean`, `timestamp`, `date`, `uuid`, `json`, `enum`,
    /// or `other`; none for a defined fact.
    pub field_type: Option<String>,
    /// An enum field's values, in the type's order; empty for any other.
    pub values: Vec<String>,
    /// Whether it may be null: a field's column, or any defined fact.
    pub nullable: bool,
    /// The column's comment, if any.
    pub description: Option<String>,
}

/// What a fact is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FactKind {
    /// A column of the subject's table.
    Field,
    /// A calculated fact ([`Facts::define`]).
    Calculated,
    /// A fact a Rust function computes ([`Facts::register_fact`]).
    Registered,
}

/// A relation of a subject, as a path walks it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct ListedRelation {
    /// Its name: a segment of a path.
    pub name: String,
    /// The subject it leads to.
    pub target: String,
    /// Whether it leads to many rows: a list, which only an aggregation
    /// reads, and no condition walks.
    pub many: bool,
    /// The constraint's comment, if any.
    pub description: Option<String>,
}

fn field_type(ty: &FieldType) -> &'static str {
    match ty {
        FieldType::Text => "text",
        FieldType::Integer => "integer",
        FieldType::Decimal => "decimal",
        FieldType::Boolean => "boolean",
        FieldType::Timestamp => "timestamp",
        FieldType::Date => "date",
        FieldType::Uuid => "uuid",
        FieldType::Json => "json",
        FieldType::Enum { .. } => "enum",
        FieldType::Other(_) => "other",
    }
}

impl Facts {
    /// Every subject, its facts and its relations, as a front end lists
    /// them: what an editor offers to pick, and what a catalogue page shows.
    pub fn listing(&self) -> Listing {
        let subjects = self
            .catalog()
            .subjects()
            .iter()
            .map(|subject| {
                let fields = subject.fields().iter().map(|f| ListedFact {
                    name: f.name().to_owned(),
                    kind: FactKind::Field,
                    value_type: ValueType::of(f.ty()),
                    field_type: Some(field_type(f.ty()).to_owned()),
                    values: match f.ty() {
                        FieldType::Enum { values, .. } => values.clone(),
                        _ => Vec::new(),
                    },
                    nullable: f.nullable(),
                    description: f.description().map(str::to_owned),
                });
                let defined =
                    self.defined_on(subject.name())
                        .into_iter()
                        .map(|(name, kind, ty)| ListedFact {
                            name,
                            kind,
                            value_type: Some(ty),
                            field_type: None,
                            values: Vec::new(),
                            nullable: true,
                            description: None,
                        });
                ListedSubject {
                    name: subject.name().to_owned(),
                    description: subject.description().map(str::to_owned),
                    keyed: subject.primary_key().is_some(),
                    facts: fields.chain(defined).collect(),
                    relations: subject
                        .relations()
                        .iter()
                        .map(|r| ListedRelation {
                            name: r.name().to_owned(),
                            target: r.target().to_owned(),
                            many: r.cardinality() == Cardinality::OneToMany,
                            description: r.description().map(str::to_owned),
                        })
                        .collect(),
                }
            })
            .collect();
        Listing { subjects }
    }
}
