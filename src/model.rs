use crate::Finding;
use std::collections::{BTreeMap, BTreeSet};

/// A table or view of the introspected schemas, whether the role can read
/// it or not: what [`Conventions`](crate::Conventions) are asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub(crate) schema: String,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) triggers: Vec<Trigger>,
    pub(crate) subject: bool,
    pub(crate) view: bool,
    pub(crate) watched: bool,
    /// What the linter says of it where automations sweep it.
    pub(crate) unswept: Vec<Finding>,
}

impl Table {
    /// The schema it lives in.
    pub fn schema(&self) -> &str {
        &self.schema
    }

    /// Its name, unqualified.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its comment (`COMMENT ON TABLE`, `COMMENT ON VIEW`), if any.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Whether it is a view, rather than an ordinary or partitioned table.
    pub fn is_view(&self) -> bool {
        self.view
    }

    /// The triggers declared on it, by name, constraint triggers the
    /// database makes for itself left out.
    pub fn triggers(&self) -> &[Trigger] {
        &self.triggers
    }

    /// Whether it is a [`Subject`]: the role can read it, and its name is
    /// one a fact path can say.
    pub fn is_subject(&self) -> bool {
        self.subject
    }

    /// Whether its changes are noted for the sweeps that read it
    /// (`magic_automations.watch_table`): a view's, when the table under it
    /// ([`View::over`](crate::View::over)) does.
    pub fn is_watched(&self) -> bool {
        self.watched
    }
}

/// A trigger on a [`Table`], and the function it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    pub(crate) name: String,
    pub(crate) function_schema: String,
    pub(crate) function: String,
}

impl Trigger {
    /// The trigger's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The schema of the function it runs.
    pub fn function_schema(&self) -> &str {
        &self.function_schema
    }

    /// The name of the function it runs, unqualified.
    pub fn function(&self) -> &str {
        &self.function
    }
}

/// How a subject's changes are noted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Watch {
    /// What its triggers call the table: their first argument.
    pub(crate) source: String,
    /// The table itself, for a read of its keys.
    pub(crate) schema: String,
    pub(crate) table: String,
    /// The table's column of its rows' owner, the triggers' second argument,
    /// and its type as a cast names it: whether the role may or not, for the
    /// keys of an owner may be another role's to read.
    pub(crate) owner: Option<(String, String)>,
    /// The table's column of each of the subject's that is not named the
    /// same, empty for one the view makes itself; empty when they all are.
    pub(crate) columns: BTreeMap<String, String>,
}

impl Watch {
    /// The table's column that the subject's column `subject` is. An empty
    /// name, which no column has, when the view makes it itself: it is no
    /// link, and the columns it is made of are among [`Visible::columns`].
    pub(crate) fn column<'a>(&'a self, subject: &'a str) -> &'a str {
        self.columns.get(subject).map_or(subject, String::as_str)
    }
}

/// What decides which of a subject's rows the role sees, besides the
/// session's own settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Visible {
    /// Columns of the watched table its policies and its view read.
    pub(crate) columns: BTreeSet<String>,
    /// The text of each, for the plan's fingerprint.
    pub(crate) rules: Vec<String>,
    /// Why a change of what is visible cannot be told, if it cannot.
    pub(crate) untold: Option<String>,
}

/// A table or view the role can read: what a condition can be about, and
/// what a fact path starts from or walks through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    pub(crate) schema: String,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) primary_key: Option<Vec<String>>,
    pub(crate) fields: Vec<Field>,
    pub(crate) relations: Vec<Relation>,
    /// How its changes are noted, when they are.
    pub(crate) watch: Option<Watch>,
    /// The order its keys are walked in, when it is not the key's own.
    pub(crate) walk: Option<Vec<String>>,
    pub(crate) visible: Visible,
}

impl Subject {
    /// The schema of its table.
    pub fn schema(&self) -> &str {
        &self.schema
    }

    /// Its name: its table's, unqualified.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its table's comment, if any.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// Its primary key's columns, in the key's order: what names one of its
    /// rows. None when it has none, or the role cannot read all of them. A
    /// view's is the one declared ([`View::primary_key`](crate::View::primary_key)).
    pub fn primary_key(&self) -> Option<&[String]> {
        self.primary_key.as_deref()
    }

    /// The columns the role can read, in the table's order; a column whose
    /// name a fact path cannot say is left out
    /// ([`Finding::InvalidName`](crate::Finding::InvalidName)).
    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    /// The field named `name`, if the role can read it.
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }

    /// The relations to other subjects, both ways, in name order.
    pub fn relations(&self) -> &[Relation] {
        &self.relations
    }

    /// The relation named `name`, if any.
    pub fn relation(&self, name: &str) -> Option<&Relation> {
        self.relations.iter().find(|r| r.name == name)
    }
}

/// A column of a [`Subject`] the role can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub(crate) name: String,
    pub(crate) ty: FieldType,
    pub(crate) nullable: bool,
    pub(crate) description: Option<String>,
    /// A `timestamp` without time zone.
    pub(crate) naive: bool,
    /// The column compares as its value does in a condition.
    pub(crate) plain: bool,
    /// The column's type as a cast names it — `"schema"."type"`, with no
    /// modifier, for a cast to `varchar(3)` would cut a value — when the
    /// role may use its schema.
    pub(crate) declared: Option<String>,
}

impl Field {
    /// The column's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What its values are.
    pub fn ty(&self) -> &FieldType {
        &self.ty
    }

    /// Whether it may be null.
    pub fn nullable(&self) -> bool {
        self.nullable
    }

    /// Its comment (`COMMENT ON COLUMN`), if any; a blank one is none.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

/// What a field's values are. A domain is the type it is over.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FieldType {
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
    /// An enum type, and its values in their order.
    Enum {
        /// The type's name, unqualified.
        name: String,
        /// Its values, in the type's order.
        values: Vec<String>,
    },
    /// Any other type — an array, `bytea`, `time`, `interval`, a range, an
    /// extension's — as the database writes it (`text[]`, `interval`). A
    /// fact of it can be read and compared with nothing.
    Other(String),
}

/// How many rows of the target one row of a subject is related to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cardinality {
    /// At most one: the subject holds the foreign key.
    ManyToOne,
    /// Any number: the target holds the foreign key.
    OneToMany,
}

/// A way from one [`Subject`] to another: a foreign key — or a reference a
/// view declares ([`View::references`](crate::View::references)) — walked
/// from the subject that holds it ([`Cardinality::ManyToOne`]) or from the
/// one it references ([`Cardinality::OneToMany`]).
///
/// A relation's name comes from its own key: a many-to-one relation is
/// named after its column without `_id` (`customer_id` → `customer`); a
/// column the key shares by name with the referenced one — the tenant's,
/// in a composite key `(tenant_id, customer_id)` to `(tenant_id, id)` — is
/// not counted, and where every column is shared, the tenant's alone is
/// not, when it was said
/// ([`Introspection::tenant_column`](crate::Introspection::tenant_column)).
/// A key that leaves not one such column is named after its constraint.
/// The one-to-many relation back is `<the holder>_by_<that name>`
/// (`orders_by_customer`).
///
/// Each of the two is named on its own subject. A name another field or
/// relation of the subject has too
/// ([`Finding::NameTaken`](crate::Finding::NameTaken)), or that is no name
/// a fact path can say
/// ([`Finding::InvalidName`](crate::Finding::InvalidName)), is given up
/// for the constraint's: `orders_customer_id_fkey` beside a column
/// `customer`, while `orders_by_customer` back keeps its name. A relation
/// whose constraint's name is taken too, or is no name, is left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relation {
    pub(crate) name: String,
    pub(crate) cardinality: Cardinality,
    pub(crate) target: String,
    pub(crate) columns: Vec<String>,
    pub(crate) target_columns: Vec<String>,
    pub(crate) constraint: String,
    pub(crate) description: Option<String>,
}

impl Relation {
    /// Its name, unique among the subject's fields and relations.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// One row or many.
    pub fn cardinality(&self) -> Cardinality {
        self.cardinality
    }

    /// The name of the subject it leads to.
    pub fn target(&self) -> &str {
        &self.target
    }

    /// The subject's columns the join takes, in the key's order.
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    /// The target's columns they equal, in the same order.
    pub fn target_columns(&self) -> &[String] {
        &self.target_columns
    }

    /// The foreign key's constraint name; a view's reference's, the one
    /// declared or `<view>_<columns>_fkey`.
    pub fn constraint(&self) -> &str {
        &self.constraint
    }

    /// The constraint's comment (`COMMENT ON CONSTRAINT`), if any.
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}
