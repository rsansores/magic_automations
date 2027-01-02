//! A fact read from a key/value list: the value of the row of a related
//! list whose key column holds a key, stored as text and read as the type
//! the fact declares.

use crate::model::{Field, FieldType};
use serde::{Deserialize, Serialize};

/// A fact whose value is one row's of a related key/value list: the row of
/// `list` whose `key_column` is `key`, its `value_column` read as `ty`.
///
/// What a table of values by name gives each row of a subject — the extra
/// fields a tenant adds to its records, kept as rows `(record, field,
/// value)` rather than as columns. `list` is a path of relations from the
/// subject to those rows: many-to-one relations, if any, then one
/// one-to-many relation — over a foreign key or a reference a view declares
/// ([`View::references`](crate::View::references)). The statement reads it
/// as a correlated subquery, so a condition over it, and an aggregation's
/// filter, is computed in the database. It is nullable: a record may have
/// no row of the key.
///
/// The stored text is read as `ty` in SQL — or, [`native`](Self::native),
/// the column as it is, which already holds the type — and a text that is
/// not one of the type is null, never an error of the statement: an integer is
/// `[+-]digits`, a decimal a number in decimal or exponent notation
/// (exponent of two digits at most, no `NaN` or infinity), a boolean one of
/// `true`, `t`, `yes`, `y`, `on`, `1`, `false`, `f`, `no`, `n`, `off`, `0`
/// (any case), and a date `YYYY-MM-DD` of the calendar, read as midnight
/// UTC as a date field is; spaces around it aside. A list's value is its
/// text. Where two rows of the list have the key, the one last in the
/// list's primary key is read; without one, either.
///
/// ```
/// use magic_automations::{KeyedType, KeyedValue};
///
/// let color = KeyedValue::new("values_by_customer", "field_id", "7", "value", KeyedType::List(vec!["red".into(), "blue".into()]))
///     .description("The customer's colour");
/// # let _ = color;
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct KeyedValue {
    /// The path of relations from the subject to its rows of values:
    /// many-to-one relations, then one one-to-many relation.
    pub list: String,
    /// The column of a row of the list that holds the key.
    pub key_column: String,
    /// The key, as text: cast to the key column's type.
    pub key: String,
    /// The column of a row of the list that holds the value, read as text.
    pub value_column: String,
    /// What the value is read as.
    #[serde(rename = "type")]
    pub ty: KeyedType,
    /// What it means, in words, for a person who picks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Whether the value column holds the value as its type — a number in
    /// a `numeric`, a day in a `date`, a moment in a `timestamptz` — and is
    /// read as it is, with no text parsed: what a table of typed values
    /// keeps ([`KeyedValue::native`]). Its column's type is checked against
    /// `ty` when the fact is defined. Off, the column is read as text.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub native: bool,
}

/// What a [`KeyedValue`] is read as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum KeyedType {
    /// Its text.
    Text,
    /// A whole number: a CEL `int`.
    Integer,
    /// A number: a CEL `double`.
    Decimal,
    /// A boolean.
    Boolean,
    /// A day, read as midnight UTC: a CEL `timestamp`, as a date field.
    Date,
    /// One of these options, as text: a condition compares it with them
    /// alone, as an enum field's values. With none, it is text.
    List(Vec<String>),
    /// A moment: a CEL `timestamp`. Read from a `timestamptz` column, so
    /// only [`native`](KeyedValue::native).
    Timestamp,
    /// One of these options, compared by its value and shown by its label:
    /// a condition compares it with the values alone, as an enum field's,
    /// and an editor offers the labels ([`ListedFact::labels`](crate::ListedFact::labels)).
    /// With none, it is text.
    Choice(Vec<KeyedChoice>),
    /// Whether the record has a row of the key whose value column is set:
    /// a boolean, never null. What a fact says of a value a condition does
    /// not compare — a reference, a file — and, keyed by an option, of a
    /// multiple choice: that it holds it.
    Present,
}

/// An option of a [`KeyedType::Choice`]: what is stored, and what a person
/// reads.
///
/// ```
/// use magic_automations::KeyedChoice;
///
/// let gold = KeyedChoice::new("6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c", "Gold");
/// assert_eq!(gold.label, "Gold");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct KeyedChoice {
    /// The value the column holds, as text: what a condition compares.
    pub value: String,
    /// What a person calls it.
    pub label: String,
}

impl KeyedChoice {
    /// The option stored as `value`, called `label`.
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        KeyedChoice {
            value: value.into(),
            label: label.into(),
        }
    }
}

impl KeyedValue {
    /// The value of the row of `list` whose `key_column` is `key`, its
    /// `value_column` read as `ty`.
    pub fn new(
        list: impl Into<String>,
        key_column: impl Into<String>,
        key: impl Into<String>,
        value_column: impl Into<String>,
        ty: KeyedType,
    ) -> Self {
        KeyedValue {
            list: list.into(),
            key_column: key_column.into(),
            key: key.into(),
            value_column: value_column.into(),
            ty,
            description: None,
            native: false,
        }
    }

    /// Read as the type its column already holds, with no text parsed.
    ///
    /// ```
    /// use magic_automations::{KeyedType, KeyedValue};
    ///
    /// let visits = KeyedValue::new("values_by_customer", "field_id", "7", "value_num", KeyedType::Integer)
    ///     .native();
    /// assert!(visits.native);
    /// ```
    #[must_use]
    pub fn native(mut self) -> Self {
        self.native = true;
        self
    }

    /// Described as `description`.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}

/// A keyed value defined on a subject: what a condition reads it as — a
/// field of its name and type, which no column is — and where it is read.
#[derive(Debug)]
pub(crate) struct Keyed {
    pub(crate) field: Field,
    pub(crate) value: KeyedValue,
    /// The type of the key column, which the key is cast to.
    pub(crate) key_type: FieldType,
    /// An owner's, which a shared fact or a rule's own of its name takes
    /// the place of.
    pub(crate) owned: bool,
    /// A choice's labels, in the order of its values; empty for any other.
    pub(crate) labels: Vec<String>,
}

impl Keyed {
    pub(crate) fn new(name: &str, value: KeyedValue, key_type: FieldType, owned: bool) -> Self {
        let mut labels = Vec::new();
        let ty = match &value.ty {
            KeyedType::Text => FieldType::Text,
            KeyedType::Integer => FieldType::Integer,
            KeyedType::Decimal => FieldType::Decimal,
            KeyedType::Boolean => FieldType::Boolean,
            KeyedType::Date => FieldType::Date,
            KeyedType::List(options) if options.is_empty() => FieldType::Text,
            KeyedType::List(options) => {
                let mut values: Vec<String> = Vec::with_capacity(options.len());
                for option in options {
                    if !values.contains(option) {
                        values.push(option.clone());
                    }
                }
                FieldType::Enum {
                    name: name.to_owned(),
                    values,
                }
            }
            KeyedType::Timestamp => FieldType::Timestamp,
            KeyedType::Choice(options) if options.is_empty() => FieldType::Text,
            KeyedType::Choice(options) => {
                let mut values: Vec<String> = Vec::with_capacity(options.len());
                for option in options {
                    if !values.contains(&option.value) {
                        values.push(option.value.clone());
                        labels.push(option.label.clone());
                    }
                }
                FieldType::Enum {
                    name: name.to_owned(),
                    values,
                }
            }
            KeyedType::Present => FieldType::Boolean,
        };
        // Whether the row is there is known of every record.
        let nullable = value.ty != KeyedType::Present;
        Keyed {
            field: Field {
                name: name.to_owned(),
                ty,
                // A record may have no row of the key, or one not of the type.
                nullable,
                description: value.description.clone(),
                naive: false,
                plain: false,
                declared: None,
            },
            value,
            key_type,
            owned,
            labels,
        }
    }
}

/// Whether a column of type `column` holds the values of a keyed value of
/// type `ty` read [`native`](KeyedValue::native): `naive`, a `timestamp`
/// without time zone, holds no moment.
pub(crate) fn native_fits(ty: &KeyedType, column: &FieldType, naive: bool) -> bool {
    match ty {
        KeyedType::Text => matches!(
            column,
            FieldType::Text | FieldType::Uuid | FieldType::Enum { .. }
        ),
        KeyedType::Integer | KeyedType::Decimal => {
            matches!(column, FieldType::Integer | FieldType::Decimal)
        }
        KeyedType::Boolean => *column == FieldType::Boolean,
        KeyedType::Date => *column == FieldType::Date,
        KeyedType::Timestamp => *column == FieldType::Timestamp && !naive,
        KeyedType::List(_) | KeyedType::Choice(_) => matches!(
            column,
            FieldType::Text | FieldType::Uuid | FieldType::Enum { .. } | FieldType::Integer
        ),
        KeyedType::Present => true,
    }
}

/// `column`, a column that holds the type ([`native_fits`]), read as `ty`
/// with no text parsed: as a field of the type is. A number the type
/// cannot hold — a fraction or a magnitude past `int8` as an integer, a
/// magnitude past a double's range (above its largest, or below its
/// smallest subnormal), an infinity or `NaN` as a decimal — is null, as
/// [`cast`] makes it of a text, never an error of the statement.
pub(crate) fn native(ty: &FieldType, column: &str) -> String {
    match ty {
        FieldType::Integer => format!(
            "CASE WHEN {column}::numeric = trunc({column}::numeric) AND {column}::numeric \
             BETWEEN -9223372036854775808 AND 9223372036854775807 THEN {column}::int8 END"
        ),
        FieldType::Decimal => format!(
            "CASE WHEN {column}::numeric = 0 OR abs({column}::numeric) \
             BETWEEN 4.9406564584124654e-324 AND 1.7976931348623157e308 THEN {column}::float8 END"
        ),
        FieldType::Boolean => column.to_owned(),
        FieldType::Date => format!("({column}::timestamp AT TIME ZONE 'UTC')"),
        FieldType::Timestamp => format!("{column}::timestamptz"),
        _ => format!("{column}::text"),
    }
}

/// Whether `key` is a value of a column of type `ty` — what PostgreSQL
/// casts without an error — for the types the key is cast to.
pub(crate) fn key_fits(key: &str, ty: &FieldType) -> bool {
    match ty {
        FieldType::Integer => key.parse::<i64>().is_ok(),
        FieldType::Uuid => is_uuid(key),
        FieldType::Boolean => matches!(key, "true" | "false"),
        FieldType::Enum { values, .. } => values.iter().any(|v| v == key),
        _ => true,
    }
}

fn is_uuid(key: &str) -> bool {
    let groups: Vec<&str> = key.split('-').collect();
    groups.len() == 5
        && groups
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The key bound as text, cast to the key column's type: compared with
/// the column as it is, for its index.
pub(crate) fn key_sql(column: &str, ty: &FieldType, key: &str) -> String {
    match ty {
        FieldType::Integer => format!("{column} = {key}::int8"),
        FieldType::Uuid => format!("{column} = {key}::uuid"),
        FieldType::Boolean => format!("{column} = {key}::bool"),
        FieldType::Text => format!("{column} = {key}"),
        _ => format!("{column}::text = {key}"),
    }
}

/// What a keyed value of type `ty` reads of `text`, the SQL of its stored
/// text: the text without the spaces around it, or as it is.
pub(crate) fn stored(ty: &FieldType, text: &str) -> String {
    match ty {
        FieldType::Integer | FieldType::Decimal | FieldType::Boolean | FieldType::Date => {
            format!("btrim({text}::text)")
        }
        _ => format!("{text}::text"),
    }
}

/// `t`, a column of what [`stored`] reads, read as `ty`: null where it is
/// not a value of the type, never an error. Each `CASE` guards the cast
/// inside it, which PostgreSQL evaluates only once the guard holds.
pub(crate) fn cast(ty: &FieldType, t: &str) -> String {
    match ty {
        FieldType::Integer => format!(
            "CASE WHEN {t} ~ '^[+-]?[0-9]{{1,30}}$' THEN CASE WHEN {t}::numeric \
             BETWEEN -9223372036854775808 AND 9223372036854775807 THEN {t}::int8 END END"
        ),
        // At most 38 digits each side of the point and an exponent of two:
        // within a double's range, so the cast neither overflows nor
        // underflows.
        FieldType::Decimal => format!(
            "CASE WHEN {t} ~ '^[+-]?([0-9]{{1,38}}([.][0-9]{{0,38}})?|[.][0-9]{{1,38}})([eE][+-]?[0-9]{{1,2}})?$' \
             THEN {t}::float8 END"
        ),
        FieldType::Boolean => format!(
            "CASE WHEN lower({t}) IN ('true', 't', 'yes', 'y', 'on', '1') THEN true \
             WHEN lower({t}) IN ('false', 'f', 'no', 'n', 'off', '0') THEN false END"
        ),
        FieldType::Date => {
            let (y, m, d) = (
                format!("substr({t}, 1, 4)::int"),
                format!("substr({t}, 6, 2)::int"),
                format!("substr({t}, 9, 2)::int"),
            );
            format!(
                "CASE WHEN {t} ~ '^[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}$' THEN CASE WHEN {y} >= 1 \
                 AND {m} BETWEEN 1 AND 12 AND {d} BETWEEN 1 AND CASE WHEN {m} IN (4, 6, 9, 11) \
                 THEN 30 WHEN {m} = 2 THEN CASE WHEN ({y} % 4 = 0 AND {y} % 100 <> 0) \
                 OR {y} % 400 = 0 THEN 29 ELSE 28 END ELSE 31 END \
                 THEN ({t}::date::timestamp AT TIME ZONE 'UTC') END END"
            )
        }
        _ => t.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_fits_the_columns_type() {
        assert!(key_fits("42", &FieldType::Integer));
        assert!(!key_fits("4x", &FieldType::Integer));
        assert!(key_fits(
            "6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c",
            &FieldType::Uuid
        ));
        assert!(!key_fits("6f1b0c2e", &FieldType::Uuid));
        assert!(key_fits("anything", &FieldType::Text));
    }

    #[test]
    fn a_list_reads_as_an_enum_of_its_options_or_text() {
        let list = |options: &[&str]| {
            let ty = KeyedType::List(options.iter().map(|o| (*o).to_owned()).collect());
            Keyed::new(
                "color",
                KeyedValue::new("l", "k", "1", "v", ty),
                FieldType::Integer,
                true,
            )
            .field
            .ty
        };
        assert_eq!(
            list(&["red", "blue", "red"]),
            FieldType::Enum {
                name: "color".into(),
                values: vec!["red".into(), "blue".into()]
            }
        );
        assert_eq!(list(&[]), FieldType::Text);
    }

    #[test]
    fn it_reads_from_json_as_it_is_written() {
        let value: KeyedValue = serde_json::from_str(
            r#"{"list": "values_by_customer", "key_column": "field_id", "key": "7", "value_column": "value", "type": {"list": ["a"]}}"#,
        )
        .unwrap();
        assert_eq!(value.ty, KeyedType::List(vec!["a".into()]));
        assert!(serde_json::from_str::<KeyedValue>(
            r#"{"list": "l", "key_column": "k", "key": "7", "value_column": "v", "type": "text", "colour": 1}"#
        )
        .is_err());
    }
}
