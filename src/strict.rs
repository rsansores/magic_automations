//! A rule's JSON read so that what does not read is refused where it is:
//! a key no shape has, at its path (`facts[0].formula.aggregate.widow`).
//!
//! A tagged enum is read from its JSON as a whole, and what is wrong inside
//! it would be said at the enum. Each is read instead through an externally
//! tagged mirror of it, tracked, and its error says the path within it
//! (`at `then[1].to`: …`), which the path to the enum is joined to.

use serde::de::{Deserialize, Deserializer, Error as _};
use serde_json::{Map, Value};
use serde_path_to_error::Segment;

/// What a reason ends with when two variants are given where one is.
pub(crate) const BESIDE: &str = "`: it is one of them, not both";

/// A shape's error, and where in its JSON.
pub(crate) type Tracked = serde_path_to_error::Error<serde_json::Error>;

/// `json` as a `T`, or where in it — a path into it, as an
/// [`Invalid`](crate::engine::Invalid) names a part — and why it is not one.
pub(crate) fn read<T: serde::de::DeserializeOwned>(json: Value) -> Result<T, (String, String)> {
    serde_path_to_error::deserialize(json).map_err(|e| placed(&e, None))
}

/// An enum stored with its variant at `tag` (`{"do": "notify", …}`), read
/// through `shape`, which reads its externally tagged mirror.
pub(crate) fn internally_tagged<'de, D, T>(
    deserializer: D,
    tag: &'static str,
    shape: fn(Value) -> Result<T, Tracked>,
) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
{
    let mut map = Map::deserialize(deserializer)?;
    let variant = map
        .remove(tag)
        .ok_or_else(|| D::Error::missing_field(tag))?;
    let variant = String::deserialize(variant).map_err(|e| D::Error::custom(nest(tag, &e)))?;
    shape(Value::Object(Map::from_iter([(
        variant,
        Value::Object(map),
    )])))
    .map_err(|e| {
        let (path, reason) = placed(&e, Some(tag));
        D::Error::custom(nest(&path, &reason))
    })
}

/// An enum stored as its variant: a string for a unit one, or an object
/// of one key, the variant (`{"aggregate": …}`), read through `shape`. A
/// key beside the variant is refused at its path, as a struct refuses one.
pub(crate) fn externally_tagged<'de, D, T>(
    deserializer: D,
    variants: &[&str],
    shape: fn(Value) -> Result<T, Tracked>,
) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    if let Some(map) = value.as_object().filter(|m| m.len() > 1) {
        // Sorted, so that the key refused is the same whatever order the
        // map keeps.
        let mut keys: Vec<&String> = map.keys().collect();
        keys.sort();
        let (key, reason) = match keys.iter().find(|k| !variants.contains(&k.as_str())) {
            Some(key) => (
                key,
                format!("unknown field `{key}`, {}", expected(variants)),
            ),
            None => (
                &keys[1],
                format!("`{}` is beside `{}{BESIDE}", keys[1], keys[0]),
            ),
        };
        return Err(D::Error::custom(nest(key, &reason)));
    }
    shape(value).map_err(|e| {
        let (path, reason) = placed(&e, None);
        D::Error::custom(nest(&path, &reason))
    })
}

/// What serde says a shape expects of `variants`.
fn expected(variants: &[&str]) -> String {
    let quoted: Vec<String> = variants.iter().map(|v| format!("`{v}`")).collect();
    match quoted.as_slice() {
        [one] => format!("expected {one}"),
        [one, other] => format!("expected {one} or {other}"),
        _ => format!("expected one of {}", quoted.join(", ")),
    }
}

/// Where `error` is and why: its path, joined to the path a nested shape's
/// error says, and to the field it misses. Read through a mirror of an
/// enum tagged by `tag`, the mirror's variant is the tag's value: an error
/// within it has the variant left out of its path, and one about the
/// variant itself is at the tag.
fn placed(error: &Tracked, tag: Option<&str>) -> (String, String) {
    let mut segments = error.path().iter().peekable();
    let mut path = String::new();
    if let Some(tag) = tag {
        match segments.peek() {
            Some(Segment::Enum { .. }) => {
                segments.next();
            }
            _ => path.push_str(tag),
        }
    }
    for segment in segments {
        let part = match segment {
            Segment::Seq { index } => format!("[{index}]"),
            Segment::Map { key } => key.clone(),
            Segment::Enum { variant } => variant.clone(),
            Segment::Unknown => "?".to_owned(),
        };
        path = join(&path, &part);
    }
    let message = error.inner().to_string();
    let (within, reason) = unnest(&message);
    if within.is_empty() {
        if let Some(field) = missing_field(reason) {
            path = join(&path, field);
        }
    } else {
        path = join(&path, within);
    }
    (path, reason.to_owned())
}

/// `reason`, said at `path` within a shape.
pub(crate) fn nest(path: &str, reason: &dyn std::fmt::Display) -> String {
    if path.is_empty() {
        reason.to_string()
    } else {
        format!("at `{path}`: {reason}")
    }
}

/// The path a nested shape's error says, if any, and its reason.
fn unnest(message: &str) -> (&str, &str) {
    message
        .strip_prefix("at `")
        .and_then(|rest| rest.split_once("`: "))
        .unwrap_or(("", message))
}

fn missing_field(reason: &str) -> Option<&str> {
    reason
        .strip_prefix("missing field `")
        .and_then(|rest| rest.strip_suffix('`'))
}

fn join(path: &str, part: &str) -> String {
    match (path.is_empty(), part.starts_with('[')) {
        (true, _) => part.to_owned(),
        (false, true) => format!("{path}{part}"),
        (false, false) => format!("{path}.{part}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::{Content, EventKey};
    use crate::Formula;
    use serde::de::DeserializeOwned;

    /// The variants a key beside one is refused against are `T`'s.
    fn lists_its_variants<T: DeserializeOwned + std::fmt::Debug>() {
        let said = |json| serde_json::from_value::<T>(json).unwrap_err().to_string();
        let unknown = said(serde_json::json!({"nope": 1}));
        let beside = said(serde_json::json!({"nope": 1, "zzz": 2}));
        let expected = |m: &str| m.split_once(", expected").map(|(_, e)| e.to_owned());
        assert!(unknown.starts_with("unknown variant `nope`"), "{unknown}");
        assert!(
            beside.starts_with("at `nope`: unknown field `nope`"),
            "{beside}"
        );
        assert_eq!(expected(&unknown), expected(&beside));
    }

    #[test]
    fn a_key_beside_a_variant_is_refused_against_the_variants() {
        lists_its_variants::<Formula>();
        lists_its_variants::<EventKey>();
        lists_its_variants::<Content>();
    }
}
