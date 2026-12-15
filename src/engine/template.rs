//! The `{{…}}` in a rule's text: facts of the row, and what the AI and an
//! earlier action said, filled as `magic_channels` fills a message — a
//! fact as it reads, or, as `{{path | format}}`, written by the
//! application's [`Formatter`].

use super::hooks::{Failure, Formatter, Formatting};
use super::log::json;
use super::{Action, Block, Content, NoticeContent, Row};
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
pub(crate) fn texts(action: &Action) -> Vec<(String, String)> {
    let at = |field: &str, text: &String| (field.to_owned(), text.clone());
    match action {
        Action::Notify { audience, content } => {
            let mut out = vec![at("audience", audience)];
            out.extend(content_texts(&content.content()));
            out
        }
        Action::Send { to, content, .. } => {
            let mut out = vec![at("to", to)];
            out.extend(content_texts(content));
            out
        }
        Action::Execute { input, .. } => {
            let mut found = Vec::new();
            strings(input, &mut found);
            found.into_iter().map(|s| ("input".to_owned(), s)).collect()
        }
        Action::Ask { question, .. } => vec![at("question", question)],
        Action::Approval {
            audience,
            title,
            message,
            ..
        } => vec![
            at("audience", audience),
            at("title", title),
            at("message", message),
        ],
        Action::Document { .. } | Action::FollowUp { .. } => Vec::new(),
    }
}

/// The texts of `content`, with where each is in it.
fn content_texts(content: &Content) -> Vec<(String, String)> {
    let at = |field: &str, text: &String| (field.to_owned(), text.clone());
    match content {
        Content::Template { variables, .. } => {
            variables.iter().map(|v| at("content", &v.value)).collect()
        }
        Content::Text {
            subject,
            text,
            html,
        } => {
            let mut out: Vec<_> = subject.iter().map(|s| at("content.subject", s)).collect();
            out.push(at("content.text", text));
            out.extend(html.iter().map(|h| at("content.html", h)));
            out
        }
        Content::Blocks { subject, body } => {
            let mut out: Vec<_> = subject.iter().map(|s| at("content.subject", s)).collect();
            for (i, block) in body.iter().enumerate() {
                let here = format!("content.body[{i}]");
                match block {
                    Block::Heading { text } | Block::Paragraph { text } => {
                        out.push((format!("{here}.text"), text.clone()));
                    }
                    Block::Table { rows } => {
                        for (j, row) in rows.iter().enumerate() {
                            out.push((format!("{here}.rows[{j}].label"), row.label.clone()));
                            out.push((format!("{here}.rows[{j}].value"), row.value.clone()));
                        }
                    }
                    Block::Button { label, url } => {
                        out.push((format!("{here}.label"), label.clone()));
                        out.push((format!("{here}.url"), url.clone()));
                    }
                }
            }
            out
        }
    }
}

/// A message's text, as the channel takes it: its subject, its text, and
/// for an email its HTML. A provider's template has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub subject: Option<String>,
    pub text: String,
    pub html: Option<String>,
}

/// Text written in a rule, every name filled from `variables`.
pub(crate) fn write_text(
    subject: Option<&str>,
    text: &str,
    html: Option<&str>,
    variables: &Variables,
) -> Result<Written, String> {
    Ok(Written {
        subject: subject.map(|s| fill(s, variables)).transpose()?,
        text: fill(text, variables)?,
        html: html.map(|h| fill_html(h, variables)).transpose()?,
    })
}

/// Blocks written in a rule, every name filled from `variables`: their
/// text, and their HTML that reads on a phone.
pub(crate) fn write_blocks(
    subject: Option<&str>,
    body: &[Block],
    variables: &Variables,
) -> Result<Written, String> {
    let filled = body
        .iter()
        .map(|b| filled(b, variables))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Written {
        subject: subject.map(|s| fill(s, variables)).transpose()?,
        text: blocks_text(&filled),
        html: Some(blocks_html(&filled)),
    })
}

/// A notice's `content` written, every name filled from `variables`.
pub(crate) fn write_notice(
    content: &NoticeContent,
    variables: &Variables,
) -> Result<Written, String> {
    match content {
        NoticeContent::Text {
            subject,
            text,
            html,
        } => write_text(Some(subject), text, html.as_deref(), variables),
        NoticeContent::Blocks { subject, body } => write_blocks(Some(subject), body, variables),
    }
}

/// `block`, every text of it filled; a button's link refused unless it is
/// `https://`, `http://` or `mailto:`.
fn filled(block: &Block, variables: &Variables) -> Result<Block, String> {
    let fill = |text: &str| fill(text, variables);
    Ok(match block {
        Block::Heading { text } => Block::Heading { text: fill(text)? },
        Block::Paragraph { text } => Block::Paragraph { text: fill(text)? },
        Block::Table { rows } => Block::Table {
            rows: rows
                .iter()
                .map(|r| Ok(Row::new(fill(&r.label)?, fill(&r.value)?)))
                .collect::<Result<_, String>>()?,
        },
        Block::Button { label, url } => {
            let url = fill_link(url, variables)?;
            if !is_link(&url) {
                return Err(format!(
                    "a button's link is `https://`, `http://` or `mailto:`, not `{url}`"
                ));
            }
            Block::Button {
                label: fill(label)?,
                url,
            }
        }
    })
}

/// A button's `url` filled. A name it starts with is the link itself and
/// fills as the row holds it; every other value is a part of the link and
/// is percent-encoded, so `?q={{name}}` stays one query whatever the name.
fn fill_link(url: &str, variables: &Variables) -> Result<String, String> {
    let url = url.trim();
    let head = match url.strip_prefix("{{") {
        Some(rest) => rest.find("}}").map_or(0, |end| end + 4),
        None => 0,
    };
    let encoded: Variables = variables
        .iter()
        .map(|(k, v)| (k.clone(), percent_encode(v)))
        .collect();
    Ok(format!(
        "{}{}",
        fill(&url[..head], variables)?.trim(),
        fill(&url[head..], &encoded)?
    ))
}

/// `value` with every byte but the unreserved ones of RFC 3986 as `%XX`.
fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Whether `url` is a link a button may go to: `https://`, `http://` or
/// `mailto:`, any case.
pub(crate) fn is_link(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    ["https://", "http://", "mailto:"]
        .iter()
        .any(|scheme| lower.starts_with(scheme) && lower.len() > scheme.len())
}

/// `blocks` as plain text: a blank line between blocks, a row as
/// `label: value`, a button as `label: url`.
pub(crate) fn blocks_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .map(|block| match block {
            Block::Heading { text } | Block::Paragraph { text } => text.clone(),
            Block::Table { rows } => rows
                .iter()
                .map(|r| format!("{}: {}", r.label, r.value))
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Button { label, url } => format!("{label}: {url}"),
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// `blocks` as HTML that reads on a phone: one column, tables as wide as
/// the screen and no wider, every style inline, no image and no script —
/// a fragment the application puts in its own frame. Every text of them
/// is escaped.
pub(crate) fn blocks_html(blocks: &[Block]) -> String {
    const FONT: &str = "font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;";
    let mut out = String::new();
    for block in blocks {
        match block {
            Block::Heading { text } => out.push_str(&format!(
                "<h2 style=\"margin:0 0 12px;{FONT}font-size:20px;line-height:1.3;font-weight:600;\">{}</h2>\n",
                escape_html(text)
            )),
            Block::Paragraph { text } => out.push_str(&format!(
                "<p style=\"margin:0 0 16px;{FONT}font-size:14px;line-height:1.5;\">{}</p>\n",
                escape_html(text).replace('\n', "<br>")
            )),
            Block::Table { rows } => {
                out.push_str(
                    "<table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" \
                     style=\"width:100%;max-width:100%;border-collapse:collapse;table-layout:fixed;margin:0 0 16px;\">\n",
                );
                for row in rows {
                    out.push_str(&format!(
                        "<tr><td style=\"width:40%;padding:6px 8px 6px 0;vertical-align:top;{FONT}font-size:14px;line-height:1.4;color:#6b7280;word-break:break-word;overflow-wrap:anywhere;\">{}</td>\
                         <td style=\"padding:6px 0;vertical-align:top;{FONT}font-size:14px;line-height:1.4;word-break:break-word;overflow-wrap:anywhere;\">{}</td></tr>\n",
                        escape_html(&row.label),
                        escape_html(&row.value)
                    ));
                }
                out.push_str("</table>\n");
            }
            Block::Button { label, url } => out.push_str(&format!(
                "<p style=\"margin:0 0 16px;\"><a href=\"{}\" style=\"display:inline-block;padding:10px 18px;border-radius:6px;\
                 background-color:#111827;color:#ffffff;text-decoration:none;{FONT}font-size:14px;font-weight:600;\">{}</a></p>\n",
                escape_html(url),
                escape_html(label)
            )),
        }
    }
    out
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

    fn order() -> Vec<Block> {
        vec![
            Block::Heading {
                text: "Order {{id}}".into(),
            },
            Block::Paragraph {
                text: "Hello {{customer.name}},\nyour order is on its way.".into(),
            },
            Block::Table {
                rows: vec![
                    Row::new("Total", "{{total}}"),
                    Row::new("Address", "{{address}}"),
                ],
            },
            Block::Button {
                label: "Track it".into(),
                url: "https://example.com/orders/{{id}}".into(),
            },
        ]
    }

    fn values() -> Variables {
        Variables::from([
            ("id".to_owned(), "42".to_owned()),
            ("customer.name".to_owned(), "Ann <b>&</b> Bo".to_owned()),
            ("total".to_owned(), "$1,250.00".to_owned()),
            ("address".to_owned(), "\"Main\" St. 1".to_owned()),
        ])
    }

    #[test]
    fn blocks_are_written_as_html_of_one_column_that_reads_on_a_phone() {
        let written = write_blocks(Some("Order {{id}}"), &order(), &values()).unwrap();
        assert_eq!(written.subject.as_deref(), Some("Order 42"));
        let html = written.html.unwrap();
        let expected = include_str!("snapshots/blocks.html");
        if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
            std::fs::write(
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/src/engine/snapshots/blocks.html"
                ),
                &html,
            )
            .unwrap();
        } else {
            assert_eq!(html, expected, "UPDATE_SNAPSHOTS=1 rewrites it");
        }
        // One column, as wide as the screen and no wider: no fixed width
        // but a fraction, nothing that loads, nothing that runs.
        assert!(html.contains(r#"width="100%""#));
        for absent in [
            "<img",
            "<script",
            "<style",
            "<link",
            "url(",
            "width:600",
            "px;width",
            "class=",
        ] {
            assert!(!html.contains(absent), "{absent}");
        }
        assert!(html.matches("<table").count() == 1);
        assert!(html.contains("word-break:break-word"));
    }

    #[test]
    fn what_fills_a_block_is_escaped_and_what_it_says_is_its_text() {
        let written = write_blocks(None, &order(), &values()).unwrap();
        let html = written.html.unwrap();
        assert!(html.contains("Hello Ann &lt;b&gt;&amp;&lt;/b&gt; Bo,<br>your order"));
        assert!(html.contains("&quot;Main&quot; St. 1"));
        assert!(!html.contains("<b>"));
        assert_eq!(
            written.text,
            "Order 42\n\nHello Ann <b>&</b> Bo,\nyour order is on its way.\n\n\
             Total: $1,250.00\nAddress: \"Main\" St. 1\n\nTrack it: https://example.com/orders/42"
        );
    }

    #[test]
    fn a_button_goes_only_to_a_web_page_or_an_address() {
        let button = |url: &str| {
            vec![Block::Button {
                label: "Go".into(),
                url: url.into(),
            }]
        };
        let link = Variables::from([
            ("site".to_owned(), "javascript:alert(1)".to_owned()),
            (
                "page".to_owned(),
                "https://example.com/a?b=1&c=\"2\"".to_owned(),
            ),
            ("name".to_owned(), "Ann & Bo/#?".to_owned()),
            ("email".to_owned(), "ann@example.com".to_owned()),
        ]);
        let html = |url: &str| {
            write_blocks(None, &button(url), &link).map(|written| written.html.unwrap())
        };
        assert!(html("{{site}}").is_err());
        assert!(html("data:text/html,x").is_err());
        // A name that starts the link is the link; one inside it, a part.
        assert!(html("{{page}}")
            .unwrap()
            .contains(r#"href="https://example.com/a?b=1&amp;c=&quot;2&quot;""#));
        assert!(html("https://example.com/search?q={{name}}")
            .unwrap()
            .contains(r#"href="https://example.com/search?q=Ann%20%26%20Bo%2F%23%3F""#));
        assert!(html(" {{page}}&d={{name}} ").unwrap().contains(
            r#"href="https://example.com/a?b=1&amp;c=&quot;2&quot;&amp;d=Ann%20%26%20Bo%2F%23%3F""#
        ));
        assert!(html("mailto:{{email}}")
            .unwrap()
            .contains(r#"href="mailto:ann%40example.com""#));
        for fine in ["https://a.b", "HTTP://a.b", "mailto:a@b.c"] {
            assert!(is_link(fine), "{fine}");
        }
        for not in ["https://", "ftp://a.b", "javascript:x", "//a.b", ""] {
            assert!(!is_link(not), "{not}");
        }
    }

    #[test]
    fn a_notice_and_a_message_say_their_blocks_where_they_are() {
        let notice = Action::Notify {
            audience: "sales".into(),
            content: NoticeContent::Blocks {
                subject: "s".into(),
                body: order(),
            },
        };
        let parts: Vec<String> = texts(&notice).into_iter().map(|(at, _)| at).collect();
        assert_eq!(
            parts,
            [
                "audience",
                "content.subject",
                "content.body[0].text",
                "content.body[1].text",
                "content.body[2].rows[0].label",
                "content.body[2].rows[0].value",
                "content.body[2].rows[1].label",
                "content.body[2].rows[1].value",
                "content.body[3].label",
                "content.body[3].url",
            ]
        );
    }
}
