//! The `{{…}}` in a rule's text: facts of the row, and what the AI and an
//! earlier action said, filled as `magic_channels` fills a message — a
//! fact as it reads, or, as `{{path | format}}`, written by the
//! application's [`Formatter`].

use super::hooks::{Failure, Formatter, Formatting};
use super::log::json;
use super::Action;
use crate::{Value, ValueType};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::time::SystemTime;

/// The values a text is filled with, by name.
pub(crate) type Variables = BTreeMap<String, String>;

/// How a `{{path | format}}` of a text writes its fact: what the
/// application's [`Formatter`] is asked for, in the language, currency and
/// conventions it chooses. A format takes a fact of some types only, and
/// a rule that asks one of another is refused when it is checked
/// ([`InvalidCode::FormatType`](super::InvalidCode::FormatType)); one
/// that is none of these, as
/// [`InvalidCode::UnknownFormat`](super::InvalidCode::UnknownFormat).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Format {
    /// A number, as a number reads: `{{count | number}}`. An `int` or a
    /// `double`.
    Number,
    /// An amount of money: `{{balance | money}}`. An `int` or a
    /// `double`, in the currency the application chooses.
    Money,
    /// A fraction as a percentage: `{{share | percent}}`, `0.15` written
    /// as 15 %. An `int` or a `double`.
    Percent,
    /// The day of a moment, in the rule's time zone: `{{due_at | date}}`.
    /// A `timestamp`; a date field is its own day, whatever the zone.
    Date,
    /// A moment, its day and its time, in the rule's time zone:
    /// `{{placed_at | datetime}}`. A `timestamp`.
    #[serde(rename = "datetime")]
    DateTime,
}

impl Format {
    /// Every format.
    pub(crate) const ALL: [Format; 5] = [
        Format::Number,
        Format::Money,
        Format::Percent,
        Format::Date,
        Format::DateTime,
    ];

    /// As a placeholder names it: `money`, `datetime`.
    pub fn name(self) -> &'static str {
        match self {
            Format::Number => "number",
            Format::Money => "money",
            Format::Percent => "percent",
            Format::Date => "date",
            Format::DateTime => "datetime",
        }
    }

    /// The format a placeholder names `name`, if any.
    pub(crate) fn named(name: &str) -> Option<Format> {
        Format::ALL.into_iter().find(|f| f.name() == name)
    }

    /// Whether it writes a fact of type `ty`.
    pub(crate) fn takes(self, ty: ValueType) -> bool {
        match self {
            Format::Number | Format::Money | Format::Percent => {
                matches!(ty, ValueType::Int | ValueType::Double)
            }
            Format::Date | Format::DateTime => ty == ValueType::Timestamp,
        }
    }

    /// What it takes, said.
    pub(crate) fn takes_said(self) -> &'static str {
        match self {
            Format::Number | Format::Money | Format::Percent => "a number (`int` or `double`)",
            Format::Date | Format::DateTime => "a `timestamp`",
        }
    }

    fn of_moments(self) -> bool {
        matches!(self, Format::Date | Format::DateTime)
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A placeholder's name cut into what it fills — a fact's path, or what
/// was said — and the format it asks for, if any, each trimmed:
/// `balance | money` is `balance` and `money`; `balance`, `balance` and
/// none.
pub(crate) fn split(name: &str) -> (&str, Option<&str>) {
    match name.split_once('|') {
        Some((path, format)) => (path.trim(), Some(format.trim())),
        None => (name, None),
    }
}

/// What a job's text is filled with: the facts of its row as they were
/// read, and what the AI and the actions before it said.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Bindings {
    pub(crate) facts: BTreeMap<String, serde_json::Value>,
    pub(crate) context: BTreeMap<String, String>,
    /// The facts that are days, not moments — a date field, read as its
    /// midnight in UTC — that a `date` or `datetime` writes: each its own
    /// day, whatever the rule's time zone.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) days: BTreeSet<String>,
}

/// What a formatted placeholder is written with: the application's
/// formatter, whose texts — its owner's — and in which time zone, and the
/// database, which knows the zones.
pub(crate) struct Writer<'a> {
    pub(crate) formatter: &'a dyn Formatter,
    pub(crate) pool: &'a PgPool,
    pub(crate) owner: &'a str,
    pub(crate) time_zone: &'a str,
}

impl Bindings {
    /// The facts of `facts`, as read; of them, `days` are days.
    pub(crate) fn of(facts: &BTreeMap<String, Value>, days: &[String]) -> Self {
        Bindings {
            facts: facts.iter().map(|(k, v)| (k.clone(), json(v))).collect(),
            context: BTreeMap::new(),
            days: days
                .iter()
                .filter(|d| facts.contains_key(*d))
                .cloned()
                .collect(),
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
            days: self.days.clone(),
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

    /// Every value `texts` name, as text: [`Bindings::variables`], and
    /// each `{{path | format}}` of them written by `writer`'s formatter —
    /// a null fact as nothing, without asking it. A placeholder whose fact
    /// has no value here is left out, and the text it is in fails to fill,
    /// saying so.
    pub(crate) async fn variables_for(
        &self,
        texts: &[&str],
        writer: &Writer<'_>,
    ) -> Result<Variables, Failure> {
        let mut variables = self.variables();
        // Each fact and format written once, and each moment's offset read
        // once, however the texts write the placeholder.
        let mut written: HashMap<(&str, Format), String> = HashMap::new();
        let mut offsets: BTreeMap<SystemTime, i32> = BTreeMap::new();
        let names: Vec<String> = texts.iter().flat_map(|text| names(text)).collect();
        for name in &names {
            let (path, Some(format)) = split(name) else {
                continue;
            };
            if variables.contains_key(name) {
                continue;
            }
            let format = Format::named(format).ok_or_else(|| {
                Failure::permanent(format!("`{name}`: no format is named `{format}`"))
            })?;
            let Some(fact) = self.facts.get(path) else {
                continue;
            };
            if let Some(text) = written.get(&(path, format)) {
                variables.insert(name.clone(), text.clone());
                continue;
            }
            let text = match self.value(path, fact, format)? {
                Value::Null => String::new(),
                value => {
                    let utc_offset = match &value {
                        Value::Timestamp(t) if !self.days.contains(path) => match offsets.get(t) {
                            Some(offset) => *offset,
                            None => {
                                let offset = utc_offset(writer.pool, writer.time_zone, *t).await?;
                                offsets.insert(*t, offset);
                                offset
                            }
                        },
                        _ => 0,
                    };
                    let formatting = Formatting {
                        owner: writer.owner.to_owned(),
                        format,
                        value,
                        utc_offset,
                    };
                    writer.formatter.format(&formatting).await?
                }
            };
            written.insert((path, format), text.clone());
            variables.insert(name.clone(), text);
        }
        Ok(variables)
    }

    /// The fact of `path`, as read, as a value `format` writes: refused,
    /// for good, when it is not one — the rule checked it is.
    fn value(
        &self,
        path: &str,
        fact: &serde_json::Value,
        format: Format,
    ) -> Result<Value, Failure> {
        let value = match fact {
            serde_json::Value::Null => Some(Value::Null),
            serde_json::Value::Number(n) if !format.of_moments() => n
                .as_i64()
                .map(Value::Int)
                .or_else(|| n.as_f64().map(Value::Double)),
            serde_json::Value::String(_) if format.of_moments() => {
                crate::value::rfc3339::deserialize(fact.clone())
                    .ok()
                    .map(Value::Timestamp)
            }
            _ => None,
        };
        value.ok_or_else(|| {
            Failure::permanent(format!(
                "`{path}` is `{fact}`, which `{format}` does not write: it writes {}",
                format.takes_said()
            ))
        })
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

/// The offset from UTC of `time_zone` at `moment`, in seconds east, as
/// the database knows the zone: a time zone that is none — the rule was
/// checked — is UTC, as a rule's schedule reads it.
/// An infinite moment has none.
async fn utc_offset(pool: &PgPool, time_zone: &str, moment: SystemTime) -> Result<i32, Failure> {
    if crate::value::rfc3339(moment).ends_with("infinity") {
        return Ok(0);
    }
    let (z, zone) = super::time::zone(2, time_zone);
    sqlx::query_scalar::<_, i32>(&format!(
        "SELECT EXTRACT(EPOCH FROM ($1::timestamptz AT TIME ZONE {z}) \
                                 - ($1::timestamptz AT TIME ZONE 'UTC'))::int4"
    ))
    .bind(crate::value::clamped(moment))
    .bind(zone)
    .fetch_one(pool)
    .await
    .map_err(|e| Failure::transient(format!("the offset of `{time_zone}`: {e}")))
}

/// `text`, every name filled from `variables`.
pub(crate) fn fill(text: &str, variables: &Variables) -> Result<String, String> {
    magic_channels::render(text, variables).map_err(|e| e.to_string())
}

/// Escapes `&`, `<`, `>`, `"` and `'` for HTML text and quoted attributes.
pub(crate) fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// `html`, every name filled from `variables` with each interpolated value
/// HTML-escaped so row data cannot inject markup while the template's own
/// HTML stays intact.
pub(crate) fn fill_html(html: &str, variables: &Variables) -> Result<String, String> {
    let escaped: Variables = variables
        .iter()
        .map(|(k, v)| (k.clone(), escape_html(v)))
        .collect();
    fill(html, &escaped)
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
                super::Content::Text {
                    subject,
                    text,
                    html,
                } => {
                    out.extend(subject.iter().map(|s| ("content", s.clone())));
                    out.push(("content", text.clone()));
                    out.extend(html.iter().map(|h| ("content.html", h.clone())));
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
    fn html_is_filled_with_escaped_values_keeping_template_markup() {
        let variables = Variables::from([
            (
                "customer.name".to_owned(),
                "O'Brien & <script>alert(\"x\")</script>".to_owned(),
            ),
            (
                "document.url".to_owned(),
                "https://example.com/doc?a=1&b=2".to_owned(),
            ),
        ]);
        let rendered = fill_html(
            "<p>Hello <strong>{{customer.name}}</strong>, <a href=\"{{document.url}}\">view</a></p>",
            &variables,
        )
        .unwrap();
        assert_eq!(
            rendered,
            "<p>Hello <strong>O&#39;Brien &amp; &lt;script&gt;alert(&quot;x&quot;)&lt;/script&gt;</strong>, <a href=\"https://example.com/doc?a=1&amp;b=2\">view</a></p>"
        );
        assert!(fill_html("<p>{{missing}}</p>", &variables).is_err());
    }

    #[test]
    fn a_fact_reads_as_text() {
        let facts = BTreeMap::from([
            ("none".to_owned(), Value::Null),
            ("total".to_owned(), Value::Double(500.01)),
            ("count".to_owned(), Value::Int(-3)),
            ("at".to_owned(), Value::Timestamp(std::time::UNIX_EPOCH)),
        ]);
        let bindings = Bindings::of(&facts, &[]).with("ai.answer", "yes");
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
