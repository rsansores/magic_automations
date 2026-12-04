//! The `{{…}}` in a rule's text: facts of the row, and what the AI and an
//! earlier action said, filled as `magic_channels` fills a message.

use super::log::json;
use super::Action;
use crate::Value;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The values a text is filled with, by name.
pub(crate) type Variables = BTreeMap<String, String>;

/// What a job's text is filled with: the facts of its row as they were
/// read, and what the AI and the actions before it said.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Bindings {
    pub(crate) facts: BTreeMap<String, serde_json::Value>,
    pub(crate) context: BTreeMap<String, String>,
}

impl Bindings {
    /// The facts of `facts`, as read.
    pub(crate) fn of(facts: &BTreeMap<String, Value>) -> Self {
        Bindings {
            facts: facts.iter().map(|(k, v)| (k.clone(), json(v))).collect(),
            context: BTreeMap::new(),
        }
    }

    /// With `name` said as `value`.
    pub(crate) fn with(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.context.insert(name.into(), value.into());
        self
    }

    /// Only the facts of `paths`, and what was said: what a question to
    /// the AI is filled with, so that it quotes no fact the rule does not
    /// tell it.
    pub(crate) fn told(&self, paths: &[String]) -> Self {
        Bindings {
            facts: self
                .facts
                .iter()
                .filter(|(k, _)| paths.contains(k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            context: self.context.clone(),
        }
    }

    /// Every value, as text.
    pub(crate) fn variables(&self) -> Variables {
        self.facts
            .iter()
            .map(|(k, v)| (k.clone(), text(v)))
            .chain(self.context.iter().map(|(k, v)| (k.clone(), v.clone())))
            .collect()
    }

    /// The facts of `paths`, as values.
    pub(crate) fn values(&self, paths: &[String]) -> BTreeMap<String, Value> {
        paths
            .iter()
            .map(|p| {
                let value = match self.facts.get(p) {
                    Some(serde_json::Value::Bool(b)) => Value::Bool(*b),
                    Some(serde_json::Value::Number(n)) => n
                        .as_i64()
                        .map(Value::Int)
                        .or_else(|| n.as_f64().map(Value::Double))
                        .unwrap_or(Value::Null),
                    Some(serde_json::Value::String(s)) => Value::String(s.clone()),
                    _ => Value::Null,
                };
                (p.clone(), value)
            })
            .collect()
    }
}

/// The names a text uses.
pub(crate) fn names(text: &str) -> Vec<String> {
    magic_channels::variables_of(text)
}

/// Whether `name` is what the AI or an earlier action said rather than a
/// fact: `ai.…` or `document.…`.
pub(crate) fn is_context(name: &str) -> bool {
    name.starts_with("ai.") || name.starts_with("document.")
}

/// `text`, every name filled from `variables`.
pub(crate) fn fill(text: &str, variables: &Variables) -> Result<String, String> {
    magic_channels::render(text, variables).map_err(|e| e.to_string())
}

/// `value`, every string in it filled.
pub(crate) fn fill_json(
    value: &serde_json::Value,
    variables: &Variables,
) -> Result<serde_json::Value, String> {
    Ok(match value {
        serde_json::Value::String(s) => serde_json::Value::String(fill(s, variables)?),
        serde_json::Value::Array(items) => serde_json::Value::Array(
            items
                .iter()
                .map(|v| fill_json(v, variables))
                .collect::<Result<_, _>>()?,
        ),
        serde_json::Value::Object(map) => serde_json::Value::Object(
            map.iter()
                .map(|(k, v)| Ok((k.clone(), fill_json(v, variables)?)))
                .collect::<Result<_, String>>()?,
        ),
        other => other.clone(),
    })
}

/// A fact as text: null is empty, a moment RFC 3339.
fn text(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Every string of `value`.
fn strings(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::String(s) => out.push(s.clone()),
        serde_json::Value::Array(items) => items.iter().for_each(|v| strings(v, out)),
        serde_json::Value::Object(map) => map.values().for_each(|v| strings(v, out)),
        _ => {}
    }
}

/// The text of `action` itself, not of what runs after it, with where each
/// is in it.
pub(crate) fn texts(action: &Action) -> Vec<(&'static str, String)> {
    match action {
        Action::Notify {
            audience,
            title,
            body,
        } => vec![
            ("audience", audience.clone()),
            ("title", title.clone()),
            ("body", body.clone()),
        ],
        Action::Send { to, content, .. } => {
            let mut out = vec![("to", to.clone())];
            match content {
                super::Content::Template { variables, .. } => {
                    out.extend(variables.iter().map(|v| ("content", v.value.clone())));
                }
                super::Content::Text { subject, text } => {
                    out.extend(subject.iter().map(|s| ("content", s.clone())));
                    out.push(("content", text.clone()));
                }
            }
            out
        }
        Action::Execute { input, .. } => {
            let mut found = Vec::new();
            strings(input, &mut found);
            found.into_iter().map(|s| ("input", s)).collect()
        }
        Action::Ask { question, .. } => vec![("question", question.clone())],
        Action::Approval {
            audience,
            title,
            message,
            ..
        } => vec![
            ("audience", audience.clone()),
            ("title", title.clone()),
            ("message", message.clone()),
        ],
        Action::Document { .. } | Action::FollowUp { .. } => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_text_is_filled_with_facts_and_what_was_said() {
        let variables = Variables::from([
            ("customer.name".to_owned(), "Ann".to_owned()),
            ("ai.date".to_owned(), "2026-12-05".to_owned()),
        ]);
        assert_eq!(
            fill("{{customer.name}} pays on {{ ai.date }}", &variables).unwrap(),
            "Ann pays on 2026-12-05"
        );
        assert!(fill("{{customer.phone}}", &variables).is_err());
        assert_eq!(
            fill_json(
                &json!({"note": "{{customer.name}}", "n": [1, "{{ai.date}}"]}),
                &variables
            )
            .unwrap(),
            json!({"note": "Ann", "n": [1, "2026-12-05"]})
        );
        assert_eq!(names("{{a}} {{ b.c }} {{a}}"), ["a", "b.c"]);
        assert!(is_context("ai.answer") && is_context("document.url") && !is_context("aim"));
    }

    #[test]
    fn a_fact_reads_as_text() {
        let facts = BTreeMap::from([
            ("none".to_owned(), Value::Null),
            ("total".to_owned(), Value::Double(500.01)),
            ("count".to_owned(), Value::Int(-3)),
            ("at".to_owned(), Value::Timestamp(std::time::UNIX_EPOCH)),
        ]);
        let bindings = Bindings::of(&facts).with("ai.answer", "yes");
        let variables = bindings.variables();
        assert_eq!(variables["none"], "");
        assert_eq!(variables["total"], "500.01");
        assert_eq!(variables["count"], "-3");
        assert_eq!(variables["at"], "1970-01-01T00:00:00Z");
        assert_eq!(variables["ai.answer"], "yes");
        let values =
            bindings.values(&["total".to_owned(), "count".to_owned(), "missing".to_owned()]);
        assert_eq!(values["total"], Value::Double(500.01));
        assert_eq!(values["count"], Value::Int(-3));
        assert_eq!(values["missing"], Value::Null);
        let told = bindings.told(&["count".to_owned()]).variables();
        assert_eq!(told.keys().collect::<Vec<_>>(), ["ai.answer", "count"]);
    }
}
