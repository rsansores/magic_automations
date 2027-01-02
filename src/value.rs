use crate::model::FieldType;
use chrono::{DateTime, SecondsFormat, Utc};
use std::fmt;
use std::time::{Duration, SystemTime};

/// What a fact is, in a condition: the CEL type its values have.
///
/// A field's comes from its [`FieldType`]: text, an enum and a uuid are
/// strings, an integer is an `int`, a decimal a `double`, a timestamp and a
/// date (at midnight UTC) a `timestamp`. A JSON field and one of another
/// type are no fact a condition can use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ValueType {
    /// `bool`.
    Bool,
    /// `int`: a 64-bit integer.
    Int,
    /// `double`.
    Double,
    /// `string`.
    String,
    /// `timestamp`, in UTC.
    Timestamp,
}

impl ValueType {
    /// The type of a field's values, if a condition can use them.
    pub fn of(field: &FieldType) -> Option<ValueType> {
        match field {
            FieldType::Text | FieldType::Uuid | FieldType::Enum { .. } => Some(ValueType::String),
            FieldType::Integer => Some(ValueType::Int),
            FieldType::Decimal => Some(ValueType::Double),
            FieldType::Boolean => Some(ValueType::Bool),
            FieldType::Timestamp | FieldType::Date => Some(ValueType::Timestamp),
            _ => None,
        }
    }

    /// The PostgreSQL type a value of it is read and bound as.
    pub(crate) fn sql(self) -> &'static str {
        match self {
            ValueType::Bool => "bool",
            ValueType::Int => "int8",
            ValueType::Double => "float8",
            ValueType::String => "text",
            ValueType::Timestamp => "timestamptz",
        }
    }
}

impl fmt::Display for ValueType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ValueType::Bool => "bool",
            ValueType::Int => "int",
            ValueType::Double => "double",
            ValueType::String => "string",
            ValueType::Timestamp => "timestamp",
        })
    }
}

/// A fact's value, as a query read it: null, or a value of a [`ValueType`].
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum Value {
    /// No value: a null column, a relation that leads nowhere, an
    /// aggregation over no rows that has no value then.
    Null,
    /// A `bool`.
    Bool(bool),
    /// An `int`.
    Int(i64),
    /// A `double`.
    Double(f64),
    /// A `string`.
    String(String),
    /// A `timestamp`, to the microsecond; stored, with the `serde`
    /// feature, as RFC 3339 in UTC. PostgreSQL's `infinity` and
    /// `-infinity` are the latest and earliest moments a `timestamp` holds.
    #[cfg_attr(feature = "serde", serde(with = "rfc3339"))]
    Timestamp(SystemTime),
}

impl Value {
    /// Its type; none for null.
    pub fn ty(&self) -> Option<ValueType> {
        match self {
            Value::Null => None,
            Value::Bool(_) => Some(ValueType::Bool),
            Value::Int(_) => Some(ValueType::Int),
            Value::Double(_) => Some(ValueType::Double),
            Value::String(_) => Some(ValueType::String),
            Value::Timestamp(_) => Some(ValueType::Timestamp),
        }
    }

    /// Whether it is null.
    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    pub(crate) fn to_cel(&self) -> cel::Value {
        match self {
            Value::Null => cel::Value::Null,
            Value::Bool(b) => cel::Value::Bool(*b),
            Value::Int(i) => cel::Value::Int(*i),
            Value::Double(d) => cel::Value::Float(*d),
            Value::String(s) => cel::Value::String(s.clone().into()),
            Value::Timestamp(t) => cel::Value::Timestamp(clamped(*t).fixed_offset()),
        }
    }

    /// The text a key's value is bound as, cast to its column's type.
    pub(crate) fn key_text(&self) -> Option<String> {
        match self {
            Value::Null => None,
            Value::Bool(b) => Some(b.to_string()),
            Value::Int(i) => Some(i.to_string()),
            Value::Double(d) => Some(d.to_string()),
            Value::String(s) => Some(s.clone()),
            Value::Timestamp(t) => Some(rfc3339(*t)),
        }
    }

    /// The moment it is: a timestamp, or the text one is stored as in a key.
    pub(crate) fn moment(&self) -> Option<SystemTime> {
        match self {
            Value::Timestamp(t) => Some(*t),
            Value::String(text) => parsed(text).ok(),
            Value::Null | Value::Bool(_) | Value::Int(_) | Value::Double(_) => None,
        }
    }
}

impl From<bool> for Value {
    fn from(value: bool) -> Self {
        Value::Bool(value)
    }
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Value::Int(value)
    }
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Value::Double(value)
    }
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Value::String(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Value::String(value)
    }
}

impl From<SystemTime> for Value {
    fn from(value: SystemTime) -> Self {
        Value::Timestamp(value)
    }
}

/// A moment in RFC 3339, in UTC, to the microsecond — a year before 1 or
/// after 9999 with its sign, `+10000` — or `infinity` or `-infinity`, as
/// PostgreSQL writes them, for one beyond any date.
pub(crate) fn rfc3339(time: SystemTime) -> String {
    let m = micros(time);
    match DateTime::from_timestamp_micros(m) {
        Some(t) => t.to_rfc3339_opts(SecondsFormat::AutoSi, true),
        None if m < 0 => "-infinity".to_owned(),
        None => "infinity".to_owned(),
    }
}

/// The moment [`rfc3339()`] wrote as `text`.
fn parsed(text: &str) -> Result<SystemTime, chrono::ParseError> {
    match text {
        "infinity" => return Ok(from_micros(i64::MAX)),
        "-infinity" => return Ok(from_micros(i64::MIN)),
        _ => {}
    }
    // RFC 3339 holds years 1 to 9999; PostgreSQL holds more, which chrono
    // writes with a sign: `+10000-01-01T00:00:00Z`.
    DateTime::parse_from_rfc3339(text)
        .or_else(|_| {
            let zoned = text.strip_suffix('Z').map(|t| format!("{t}+00:00"));
            DateTime::parse_from_str(zoned.as_deref().unwrap_or(text), "%Y-%m-%dT%H:%M:%S%.f%:z")
        })
        .map(|t| from_micros(t.with_timezone(&Utc).timestamp_micros()))
}

/// Microseconds from the Unix epoch, saturating.
pub(crate) fn micros(time: SystemTime) -> i64 {
    let saturate = |d: Duration| i64::try_from(d.as_micros()).unwrap_or(i64::MAX);
    match time.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(after) => saturate(after),
        Err(before) => i64::try_from(before.duration().as_micros()).map_or(i64::MIN, |m| -m),
    }
}

/// The moment `micros` microseconds from the Unix epoch. One beyond any
/// date chrono holds is infinity — the latest or earliest moment — and one
/// the platform cannot hold is the nearest it can.
pub(crate) fn from_micros(micros: i64) -> SystemTime {
    let micros = match DateTime::from_timestamp_micros(micros) {
        Some(_) => micros,
        None if micros < 0 => i64::MIN,
        None => i64::MAX,
    };
    let at = |m: i128| {
        let m = i64::try_from(m).expect("between two i64");
        let d = Duration::from_micros(m.unsigned_abs());
        if m >= 0 {
            SystemTime::UNIX_EPOCH.checked_add(d)
        } else {
            SystemTime::UNIX_EPOCH.checked_sub(d)
        }
    };
    let (mut fits, mut over) = (0_i128, i128::from(micros));
    if let Some(t) = at(over) {
        return t;
    }
    while (over - fits).abs() > 1 {
        let middle = fits + (over - fits) / 2;
        if at(middle).is_some() {
            fits = middle;
        } else {
            over = middle;
        }
    }
    at(fits).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// A moment as chrono has it, to the microsecond: one beyond its range is
/// its earliest or latest, as PostgreSQL's infinities order.
pub(crate) fn clamped(time: SystemTime) -> DateTime<Utc> {
    let m = micros(time);
    DateTime::from_timestamp_micros(m).unwrap_or(if m < 0 {
        DateTime::<Utc>::MIN_UTC
    } else {
        DateTime::<Utc>::MAX_UTC
    })
}

/// A moment stored as the function `rfc3339` writes it: `#[serde(with = …)]`.
pub(crate) mod rfc3339 {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::time::SystemTime;

    pub(crate) fn serialize<S: Serializer>(time: &SystemTime, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&super::rfc3339(*time))
    }

    /// The same, for a moment that may be none: `null`.
    pub(crate) fn optional<S: Serializer>(
        time: &Option<SystemTime>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match time {
            Some(time) => s.serialize_some(&super::rfc3339(*time)),
            None => s.serialize_none(),
        }
    }

    /// The same, read: `null` is none.
    pub(crate) fn read_optional<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<SystemTime>, D::Error> {
        #[derive(Deserialize)]
        struct Moment(#[serde(deserialize_with = "deserialize")] SystemTime);
        Ok(Option::<Moment>::deserialize(d)?.map(|m| m.0))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<SystemTime, D::Error> {
        super::parsed(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_fields_type_is_its_values_type_in_a_condition() {
        assert_eq!(ValueType::of(&FieldType::Uuid), Some(ValueType::String));
        assert_eq!(ValueType::of(&FieldType::Date), Some(ValueType::Timestamp));
        assert_eq!(ValueType::of(&FieldType::Decimal), Some(ValueType::Double));
        assert_eq!(ValueType::of(&FieldType::Json), None);
        assert_eq!(ValueType::of(&FieldType::Other("bytea".into())), None);
        assert_eq!(Value::from(3_i64).ty(), Some(ValueType::Int));
        assert!(Value::Null.is_null());
        assert_eq!(ValueType::Timestamp.to_string(), "timestamp");
    }

    #[test]
    fn a_moment_beyond_any_date_is_the_latest_or_earliest() {
        let far = SystemTime::UNIX_EPOCH + Duration::from_secs(u64::from(u32::MAX) * 4_000);
        assert_eq!(clamped(far), DateTime::<Utc>::MAX_UTC);
        assert_eq!(
            from_micros(i64::MAX),
            SystemTime::UNIX_EPOCH + Duration::from_micros(i64::MAX.unsigned_abs())
        );
        assert_eq!(micros(from_micros(-5)), -5);
        assert_eq!(micros(from_micros(i64::MIN)), i64::MIN);
        assert_eq!(micros(from_micros(i64::MAX)), i64::MAX);
        assert_eq!(rfc3339(from_micros(i64::MAX)), "infinity");
        assert_eq!(rfc3339(from_micros(i64::MIN)), "-infinity");
        assert_eq!(
            Value::Timestamp(far).key_text().as_deref(),
            Some("infinity")
        );
        let beyond = DateTime::<Utc>::MAX_UTC.timestamp_micros() + 1;
        assert_eq!(micros(from_micros(beyond)), i64::MAX);
        assert_eq!(clamped(from_micros(i64::MIN)), DateTime::<Utc>::MIN_UTC);
    }

    #[test]
    fn a_timestamp_is_written_in_rfc_3339_utc() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_micros(1_764_676_800_123_456);
        assert_eq!(rfc3339(t), "2025-12-02T12:00:00.123456Z");
        assert_eq!(
            Value::Timestamp(t).key_text().as_deref(),
            Some("2025-12-02T12:00:00.123456Z")
        );
    }

    #[test]
    fn the_text_of_a_stored_moment_is_the_moment() {
        for m in [
            0,
            1_764_676_800_123_456,
            253_402_322_399_000_000,
            -62_198_755_200_000_000,
            i64::MAX,
            i64::MIN,
        ] {
            let moment = Value::Timestamp(from_micros(m));
            let stored = Value::String(moment.key_text().unwrap());
            assert_eq!(stored.moment(), moment.moment(), "{stored:?}");
            assert_eq!(stored.moment(), Some(from_micros(m)));
        }
        for none in [Value::Null, Value::Int(3), Value::from("yesterday")] {
            assert_eq!(none.moment(), None);
        }
    }

    #[cfg(feature = "serde")]
    #[test]
    fn a_value_is_stored_as_data() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_676_800);
        let values = vec![
            Value::Null,
            Value::Int(2),
            Value::from("a"),
            Value::Timestamp(t),
            Value::Timestamp(from_micros(i64::MAX)),
            Value::Timestamp(from_micros(i64::MIN)),
            Value::Timestamp(from_micros(253_402_322_399_000_000)),
            Value::Timestamp(from_micros(-62_198_755_200_000_000)),
        ];
        let json = serde_json::to_value(&values).unwrap();
        assert_eq!(
            json,
            serde_json::json!([
                "null",
                {"int": 2},
                {"string": "a"},
                {"timestamp": "2025-12-02T12:00:00Z"},
                {"timestamp": "infinity"},
                {"timestamp": "-infinity"},
                {"timestamp": "+10000-01-01T05:59:59Z"},
                {"timestamp": "-0001-01-01T00:00:00Z"}
            ])
        );
        assert_eq!(serde_json::from_value::<Vec<Value>>(json).unwrap(), values);
    }
}
