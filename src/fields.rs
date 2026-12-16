//! Every field of a [`magic_fields`] table of values a fact of its owner's:
//! the `magic_fields` feature.
//!
//! An application that keeps the fields its users add to their records
//! with `magic_fields` says which fields each owner has, on which subject
//! and through which list of the subject's values ([`OwnerFields`]);
//! [`FieldFacts`] makes each one a fact of that owner's
//! ([`OwnerFacts`]), read from the column of its type with no text parsed.
//!
//! | Field type | Fact | Read from |
//! |---|---|---|
//! | text, email, phone | text | `value_text` |
//! | integer | integer | `value_num` |
//! | decimal | decimal | `value_num` |
//! | yes or no | boolean | `value_bool` |
//! | date | date, as midnight UTC | `value_date` |
//! | moment | timestamp | `value_ts` |
//! | choice | one of its options, by id, shown by label | `value_option_id` |
//! | multiple choice | per option, whether the record holds it | `value_option_id` |
//! | reference | whether it is set | `value_<kind>_id` |
//!
//! A field of a type this version does not know is no fact.

use crate::engine::{Failure, OwnerFact, OwnerFacts};
use crate::{KeyedChoice, KeyedType, KeyedValue};
use async_trait::async_trait;
use magic_fields::{Field, Rules};
use sqlx::PgConnection;
use uuid::Uuid;

/// A field an owner has, and where the values of its subject's records are
/// kept.
///
/// `list` is the path of relations from the subject to its rows in the
/// table of values `magic_fields_create_values` created: many-to-one
/// relations, if any, then one one-to-many relation — over the table's
/// foreign key to the records (`owner_id`), or a view over the table that
/// declares one ([`View::references`](crate::View::references)). The fact
/// is named by the field's key, and described by nothing, unless the
/// application says otherwise.
///
/// ```
/// use magic_automations::fields::OwnerField;
/// use magic_fields::{Choice, Field, Rules};
/// use uuid::Uuid;
///
/// let (gold, silver) = (Uuid::from_u128(1), Uuid::from_u128(2));
/// let tier = Field::new(Uuid::from_u128(7), "tier", Rules::Choice { options: vec![Choice::new(gold), Choice::new(silver)] });
/// let tier = OwnerField::new("customers", "customer_values_by_owner", tier)
///     .description("The customer's tier")
///     .label(gold, "Gold")
///     .label(silver, "Silver");
/// assert_eq!(tier.facts()[0].name, "tier");
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct OwnerField {
    /// The subject whose records hold it.
    pub subject: String,
    /// The path of relations from the subject to its rows of values.
    pub list: String,
    /// The field, as `magic_fields` checks its values.
    pub field: Field,
    /// The fact's name: the field's key, unless the application says.
    pub name: String,
    /// What it means, in words, for a person who picks it.
    pub description: Option<String>,
    /// What a person calls each option of a choice or a multiple choice,
    /// by its id: an option without one is called by its id.
    pub labels: Vec<(Uuid, String)>,
}

impl OwnerField {
    /// `field` of the records of `subject`, its values reached through
    /// `list`.
    pub fn new(subject: impl Into<String>, list: impl Into<String>, field: Field) -> Self {
        OwnerField {
            subject: subject.into(),
            list: list.into(),
            name: field.key().to_owned(),
            field,
            description: None,
            labels: Vec::new(),
        }
    }

    /// Named `name` as a fact, rather than by the field's key.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Described as `description`.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// The option `option` called `label`.
    #[must_use]
    pub fn label(mut self, option: Uuid, label: impl Into<String>) -> Self {
        self.labels.push((option, label.into()));
        self
    }

    /// What a person calls `option`.
    fn label_of(&self, option: Uuid) -> String {
        self.labels
            .iter()
            .find(|(id, _)| *id == option)
            .map_or_else(|| option.to_string(), |(_, label)| label.clone())
    }

    /// The facts the field is: one, or for a multiple choice one per
    /// option ([`fields`](self) says each); none for a type this version
    /// does not know.
    pub fn facts(&self) -> Vec<OwnerFact> {
        let field = self.field.id().to_string();
        let read = |column: &str, ty: KeyedType| {
            let mut value = KeyedValue::new(&self.list, "field_id", &field, column, ty).native();
            value.description.clone_from(&self.description);
            vec![OwnerFact::new(&self.subject, &self.name, value)]
        };
        match self.field.rules() {
            Rules::Text { .. } | Rules::Email | Rules::Phone => read("value_text", KeyedType::Text),
            Rules::Integer { .. } => read("value_num", KeyedType::Integer),
            Rules::Decimal { .. } => read("value_num", KeyedType::Decimal),
            Rules::Boolean => read("value_bool", KeyedType::Boolean),
            Rules::Date { .. } => read("value_date", KeyedType::Date),
            Rules::DateTime { .. } => read("value_ts", KeyedType::Timestamp),
            Rules::Choice { options } => {
                let options = options
                    .iter()
                    .map(|o| KeyedChoice::new(o.id().to_string(), self.label_of(o.id())))
                    .collect();
                read("value_option_id", KeyedType::Choice(options))
            }
            Rules::MultiChoice { options, .. } => {
                let ids: Vec<Uuid> = options.iter().map(magic_fields::Choice::id).collect();
                ids.iter().map(|id| self.holds(*id, &ids)).collect()
            }
            Rules::Reference { kind } => read(&format!("value_{kind}_id"), KeyedType::Present),
            _ => Vec::new(),
        }
    }

    /// Whether a record holds `option` of a multiple choice whose options
    /// are `all`: a fact named by the field's and the first eight hex
    /// digits of the option's id — all 32 where two options share them —
    /// and described by the field's description and the option's label.
    fn holds(&self, option: Uuid, all: &[Uuid]) -> OwnerFact {
        let hex = option.simple().to_string();
        let short = &hex[..8];
        let shared = all
            .iter()
            .filter(|o| o.simple().to_string().starts_with(short))
            .count()
            > 1;
        let name = format!("{}_{}", self.name, if shared { &hex } else { short });
        let label = self.label_of(option);
        let mut value = KeyedValue::new(
            &self.list,
            "value_option_id",
            option.to_string(),
            "value_option_id",
            KeyedType::Present,
        );
        value.description = Some(match &self.description {
            Some(description) => format!("{description}: {label}"),
            None => format!("{}: {label}", self.name),
        });
        OwnerFact::new(&self.subject, name, value)
    }
}

/// The fields each owner has, as the application keeps their definitions
/// ([`magic_fields::Definitions`] reads them by id; this, by owner).
#[async_trait]
pub trait OwnerFields: Send + Sync {
    /// The fields `owner` has, in an order that holds from one call to the
    /// next; a transient [`Failure`] when they cannot be read now. `conn`
    /// is as [`OwnerFacts::facts`] is handed it.
    async fn fields(
        &self,
        conn: &mut PgConnection,
        owner: &str,
    ) -> Result<Vec<OwnerField>, Failure>;
}

/// Every field of each owner a fact of its own: the [`OwnerFacts`] of an
/// application whose fields are `magic_fields`', handed to
/// [`Builder::owner_facts`](crate::engine::Builder::owner_facts).
///
/// ```no_run
/// use async_trait::async_trait;
/// use magic_automations::engine::{Engine, Failure};
/// use magic_automations::fields::{FieldFacts, OwnerField, OwnerFields};
/// use magic_automations::{Catalog, Facts};
/// use magic_fields::{Field, Rules};
/// use sqlx::PgConnection;
/// use uuid::Uuid;
///
/// /// Every field of a tenant is a text of its customers, for the
/// /// example's sake.
/// struct Fields;
///
/// #[async_trait]
/// impl OwnerFields for Fields {
///     async fn fields(&self, conn: &mut PgConnection, owner: &str) -> Result<Vec<OwnerField>, Failure> {
///         let rows: Vec<(Uuid, String, String)> =
///             sqlx::query_as("SELECT id, key, name FROM fields WHERE tenant = $1 ORDER BY id")
///                 .bind(owner)
///                 .fetch_all(conn)
///                 .await
///                 .map_err(|e| Failure::transient(e.to_string()))?;
///         Ok(rows
///             .into_iter()
///             .map(|(id, key, name)| {
///                 OwnerField::new("customers", "customer_values_by_owner", Field::new(id, key, Rules::text(100)))
///                     .description(name)
///             })
///             .collect())
///     }
/// }
///
/// # async fn run(pool: sqlx::PgPool, catalog: Catalog) {
/// let engine = Engine::builder(pool, Facts::new(catalog))
///     .owner_facts(FieldFacts::new(Fields))
///     .build();
/// # let _ = engine;
/// # }
/// ```
pub struct FieldFacts<F>(F);

impl<F: OwnerFields> FieldFacts<F> {
    /// The facts of the fields `fields` says each owner has.
    pub fn new(fields: F) -> Self {
        FieldFacts(fields)
    }
}

#[async_trait]
impl<F: OwnerFields> OwnerFacts for FieldFacts<F> {
    async fn facts(&self, conn: &mut PgConnection, owner: &str) -> Result<Vec<OwnerFact>, Failure> {
        let fields = self.0.fields(conn, owner).await?;
        Ok(fields.iter().flat_map(OwnerField::facts).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_fields::Choice;

    fn fact(rules: Rules) -> Vec<OwnerFact> {
        let field = Field::new(Uuid::from_u128(7), "f", rules);
        OwnerField::new("customers", "values_by_owner", field).facts()
    }

    #[test]
    fn each_type_is_read_from_the_column_it_keeps() {
        let read = |rules: Rules| {
            let facts = fact(rules);
            let value = &facts[0].value;
            assert!(value.native);
            assert_eq!(value.key_column, "field_id");
            assert_eq!(value.key, Uuid::from_u128(7).to_string());
            (value.value_column.clone(), value.ty.clone())
        };
        assert_eq!(
            read(Rules::text(10)),
            ("value_text".into(), KeyedType::Text)
        );
        assert_eq!(read(Rules::Email), ("value_text".into(), KeyedType::Text));
        assert_eq!(read(Rules::Phone), ("value_text".into(), KeyedType::Text));
        assert_eq!(
            read(Rules::integer()),
            ("value_num".into(), KeyedType::Integer)
        );
        assert_eq!(
            read(Rules::decimal()),
            ("value_num".into(), KeyedType::Decimal)
        );
        assert_eq!(
            read(Rules::Boolean),
            ("value_bool".into(), KeyedType::Boolean)
        );
        assert_eq!(
            read(Rules::Date {
                min: None,
                max: None
            }),
            ("value_date".into(), KeyedType::Date)
        );
        assert_eq!(
            read(Rules::DateTime {
                min: None,
                max: None
            }),
            ("value_ts".into(), KeyedType::Timestamp)
        );
        assert_eq!(
            read(Rules::Reference {
                kind: "user".into()
            }),
            ("value_user_id".into(), KeyedType::Present)
        );
    }

    #[test]
    fn a_choice_is_its_options_by_id_shown_by_label() {
        let (gold, silver) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let field = Field::new(
            Uuid::from_u128(7),
            "tier",
            Rules::Choice {
                options: vec![Choice::new(gold), Choice::archived(silver)],
            },
        );
        let facts = OwnerField::new("customers", "values_by_owner", field)
            .label(gold, "Gold")
            .facts();
        assert_eq!(
            facts[0].value.ty,
            KeyedType::Choice(vec![
                KeyedChoice::new(gold.to_string(), "Gold"),
                KeyedChoice::new(silver.to_string(), silver.to_string()),
            ])
        );
    }

    #[test]
    fn a_multiple_choice_is_a_fact_per_option_it_holds() {
        let red = Uuid::parse_str("6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c").unwrap();
        let rose = Uuid::parse_str("6f1b0c2e-0000-4c1e-9b3a-0d2e4f6a8b9c").unwrap();
        let blue = Uuid::parse_str("0a1b2c3d-8a7d-4c1e-9b3a-0d2e4f6a8b9c").unwrap();
        let field = Field::new(
            Uuid::from_u128(7),
            "colors",
            Rules::MultiChoice {
                options: vec![Choice::new(red), Choice::new(rose), Choice::new(blue)],
                min: None,
                max: None,
            },
        );
        let facts = OwnerField::new("customers", "values_by_owner", field)
            .description("Colours")
            .label(blue, "Blue")
            .facts();
        let named: Vec<(&str, &str, &str, Option<&str>)> = facts
            .iter()
            .map(|f| {
                (
                    f.name.as_str(),
                    f.value.key_column.as_str(),
                    f.value.key.as_str(),
                    f.value.description.as_deref(),
                )
            })
            .collect();
        let blue_text = blue.to_string();
        assert_eq!(
            named[2],
            (
                "colors_0a1b2c3d",
                "value_option_id",
                blue_text.as_str(),
                Some("Colours: Blue")
            )
        );
        assert_eq!(named[0].0, "colors_6f1b0c2e8a7d4c1e9b3a0d2e4f6a8b9c");
        assert_eq!(named[1].0, "colors_6f1b0c2e00004c1e9b3a0d2e4f6a8b9c");
        assert!(facts
            .iter()
            .all(|f| f.value.ty == KeyedType::Present && !f.value.native));
    }

    #[test]
    fn a_fact_is_named_and_described_as_the_application_says() {
        let field = Field::new(Uuid::from_u128(7), "plate", Rules::text(10));
        let facts = OwnerField::new("trucks", "values_by_owner", field)
            .name("license_plate")
            .description("The plate")
            .facts();
        assert_eq!(facts[0].name, "license_plate");
        assert_eq!(facts[0].subject, "trucks");
        assert_eq!(facts[0].value.description.as_deref(), Some("The plate"));
    }
}
