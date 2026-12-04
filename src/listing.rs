//! The facts as a front end lists them: every subject, the facts a
//! condition or a text can name on it, and the relations a path walks — as
//! JSON, for an editor's pickers and a catalogue page.

use crate::model::{Cardinality, Field, FieldType};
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
    /// Its primary key's columns, in the key's order: what names one of
    /// its rows. None when it has none the role can read all of, and no
    /// rule can be about it; an event rule's subject has a key of one
    /// column, which an event names.
    pub key: Option<Vec<String>>,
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
    /// A field's type, as the catalogue reads it, and a keyed value's as
    /// it is declared (a list's an enum); none for another defined fact.
    pub field_type: Option<FieldKind>,
    /// An enum field's values, in the type's order, and a keyed list's
    /// options; empty for any other.
    pub values: Vec<String>,
    /// Whether it may be null: a field's column, a keyed value as
    /// declared, or any other defined fact.
    pub nullable: bool,
    /// The column's comment, or a keyed value's description, if any.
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
    /// A value read by key from a related list ([`Facts::define_keyed`]),
    /// as an owner declares its own
    /// ([`OwnerFacts`](crate::engine::OwnerFacts)): typed as a field, a
    /// list's options its values.
    Keyed,
}

/// A field's type, as the catalogue reads it ([`FieldType`](crate::FieldType),
/// without an enum's values or another type's name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FieldKind {
    /// `text`, `varchar`, `char`, `name`, `citext`.
    Text,
    /// `smallint`, `integer`, `bigint`.
    Integer,
    /// `numeric`, `real`, `double precision`, `money`.
    Decimal,
    /// `boolean`.
    Boolean,
    /// `timestamp` and `timestamptz`.
    Timestamp,
    /// `date`.
    Date,
    /// `uuid`.
    Uuid,
    /// `json` and `jsonb`.
    Json,
    /// An enum type: its values are [`ListedFact::values`].
    Enum,
    /// Any other type, which a condition cannot use.
    Other,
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

impl From<&FieldType> for FieldKind {
    fn from(ty: &FieldType) -> Self {
        match ty {
            FieldType::Text => FieldKind::Text,
            FieldType::Integer => FieldKind::Integer,
            FieldType::Decimal => FieldKind::Decimal,
            FieldType::Boolean => FieldKind::Boolean,
            FieldType::Timestamp => FieldKind::Timestamp,
            FieldType::Date => FieldKind::Date,
            FieldType::Uuid => FieldKind::Uuid,
            FieldType::Json => FieldKind::Json,
            FieldType::Enum { .. } => FieldKind::Enum,
            FieldType::Other(_) => FieldKind::Other,
        }
    }
}

impl Facts {
    /// Every subject, its facts and its relations, as a front end lists
    /// them: what an editor offers to pick, and what a catalogue page shows.
    pub fn listing(&self) -> Listing {
        let subjects =
            self.catalog()
                .subjects()
                .iter()
                .map(|subject| {
                    let fields = subject.fields().iter().map(|f| listed(f, FactKind::Field));
                    let defined = self.defined_on(subject.name()).into_iter().map(
                        |(name, kind, ty, field)| match field {
                            Some(field) => listed(field, kind),
                            None => ListedFact {
                                name,
                                kind,
                                value_type: Some(ty),
                                field_type: None,
                                values: Vec::new(),
                                nullable: true,
                                description: None,
                            },
                        },
                    );
                    ListedSubject {
                        name: subject.name().to_owned(),
                        description: subject.description().map(str::to_owned),
                        key: subject.primary_key().map(<[String]>::to_vec),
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

/// A field, or a keyed value read as one, as a front end lists it.
fn listed(field: &Field, kind: FactKind) -> ListedFact {
    ListedFact {
        name: field.name().to_owned(),
        kind,
        value_type: ValueType::of(field.ty()),
        field_type: Some(field.ty().into()),
        values: match field.ty() {
            FieldType::Enum { values, .. } => values.clone(),
            _ => Vec::new(),
        },
        nullable: field.nullable(),
        description: field.description().map(str::to_owned),
    }
}
