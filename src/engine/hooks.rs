//! What the engine asks of the application: how a rule reads, what the AI
//! answers, how a write, a notice, a document and a message are made, and
//! what happened in the past. The engine knows no AI provider and no
//! operation of the application; each comes through one of these traits.

use super::{Event, Format, JobId, OwnerFact, Rule, RuleId, SharedFact};
use crate::{Subject, Value};
use async_trait::async_trait;
use magic_channels::{Chat, Disabled, Mailer, SendError, WhatsApp};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::SystemTime;

/// Why the application could not do what the engine asked: worth asking
/// again later or not. A job that fails transiently is retried; one that
/// fails for good is set aside as dead.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct Failure {
    reason: String,
    transient: bool,
}

impl Failure {
    /// A failure that asking again later may not meet: a provider busy or
    /// down, a lock.
    pub fn transient(reason: impl Into<String>) -> Self {
        Failure {
            reason: reason.into(),
            transient: true,
        }
    }

    /// A failure that asking again would meet again: a refusal, a request
    /// that cannot be made, an outcome that is not known.
    pub fn permanent(reason: impl Into<String>) -> Self {
        Failure {
            reason: reason.into(),
            transient: false,
        }
    }

    /// Whether asking again later may succeed.
    pub fn is_transient(&self) -> bool {
        self.transient
    }

    /// What went wrong.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

/// A message that did not go: transient only when the provider said it did
/// not send it and may if asked again ([`SendError::is_transient`]).
impl From<SendError> for Failure {
    fn from(error: SendError) -> Self {
        Failure {
            reason: error.to_string(),
            transient: error.is_transient(),
        }
    }
}

/// What a firing, or an action of it, is about: the rule, its version, the
/// row, and the key no repetition of it changes.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Origin {
    /// The rule.
    pub rule: RuleId,
    /// The version that fired.
    pub version: i32,
    /// The rule's owner.
    pub owner: String,
    /// The subject, a table of the catalogue.
    pub subject: String,
    /// The row's primary key, in the key's order.
    pub key: Vec<Value>,
    /// The same however often this is asked: a write or a message that
    /// takes one should be given it.
    pub idempotency_key: String,
    /// The reference of a message the action sends, its job's
    /// ([`JobId::reference`](super::JobId::reference)): what a notifier or
    /// a write that sends one of its own sets as its
    /// [`Message::reference`](magic_channels::Message::reference), so that
    /// the statuses its provider posts are recorded against the job
    /// ([`Engine::record_delivery`](super::Engine::record_delivery)).
    /// It names one message: a notifier that tells several people sends
    /// each a message of its own reference — or one of them this one —
    /// for the statuses of messages that share it are taken as one
    /// message's, the furthest kept. `None` for the AI condition's
    /// question, which is no job's.
    pub reference: Option<String>,
}

/// How a rule reads its facts: what the transaction it reads in is set up
/// with before the read — the role it reads as, so that the grants and
/// row-level security of that role decide what it sees, and whatever the
/// role's policies read (`set_config`).
///
/// The role it leaves the transaction in (`current_user`, which row-level
/// security applies to) must be one that security holds: a read as a
/// superuser or a role with `BYPASSRLS` is refused,
/// [`Error::Facts`](super::Error::Facts) of
/// [`crate::Error::BypassesRowSecurity`], and the run fails without
/// reading. A session that sets no role reads as the pool's own.
///
/// It leaves `application_name` as it is: the engine finds by it the read of
/// a baseline, or a count, that nobody waits for any more, to cancel it.
#[async_trait]
pub trait Session: Send + Sync {
    /// Sets up `conn`, in a transaction, to read `rule`'s facts.
    ///
    /// Whatever it sets that changes which rows the rule sees — who it reads
    /// as — must be told with
    /// [`Engine::recheck_in`](super::Engine::recheck_in) when it changes for
    /// a rule already active: a sweep reads again only the rows that
    /// changed.
    async fn begin(&self, conn: &mut PgConnection, rule: &Rule) -> Result<(), sqlx::Error>;

    /// Sets up `conn`, in a transaction, to list the keys of the rows of
    /// `rule`'s owner and, where the owner's column may be null, of those
    /// whose owner is null, whose changes are noted as every owner's: whether
    /// the rule may see them or not. Answers true, having set a role that may
    /// read the key columns of the tables and the owner's, and that sees both
    /// kinds of rows: no policy may narrow it further than the two. A row it
    /// does not see is read by no sweep until it changes, and is in no
    /// baseline, though the rule may see it.
    ///
    /// They are only keys to read as [`Session::begin`] says, and a row the
    /// rule does not see is never told of — but by a policy that fails for it
    /// (a division by zero): the log then says which row could not be read,
    /// and why.
    ///
    /// Not unless told, having done nothing: the keys are then listed as the
    /// rule reads, and a rule that sees few rows of many reads far for each
    /// page.
    async fn begin_keys(
        &self,
        _conn: &mut PgConnection,
        _rule: &Rule,
    ) -> Result<bool, sqlx::Error> {
        Ok(false)
    }
}

/// Every rule reads as one role: `SET LOCAL ROLE`. The engine's session,
/// unless the application gives another, as the catalogue's role.
#[derive(Debug, Clone)]
pub struct AsRole(pub String);

#[async_trait]
impl Session for AsRole {
    async fn begin(&self, conn: &mut PgConnection, _: &Rule) -> Result<(), sqlx::Error> {
        sqlx::query(&format!("SET LOCAL ROLE {}", crate::sql::ident(&self.0)))
            .execute(conn)
            .await
            .map(drop)
    }
}

/// What it cost to ask the AI: the tokens, and what they cost, in the
/// currency the implementation bills in. Recorded, never limited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Cost {
    /// The tokens of the question.
    pub input_tokens: u64,
    /// The tokens of the answer.
    pub output_tokens: u64,
    /// What they cost.
    pub amount: f64,
}

impl Cost {
    /// `input_tokens` and `output_tokens`, costing `amount`.
    pub fn new(input_tokens: u64, output_tokens: u64, amount: f64) -> Self {
        Cost {
            input_tokens,
            output_tokens,
            amount,
        }
    }
}

/// A question to the AI about one row.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Question {
    /// What it is about.
    pub origin: Origin,
    /// The question, its `{{…}}` filled from `facts` alone.
    pub question: String,
    /// The facts the rule tells the AI, by path: no others.
    pub facts: BTreeMap<String, Value>,
    /// What a yes extracts, by name; none for a question that is not a
    /// condition.
    pub fields: Vec<String>,
}

/// The AI's answer to a yes-or-no question.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Decision {
    /// Yes or no.
    pub holds: bool,
    /// How sure it says it is, from 0 to 1.
    pub confidence: f64,
    /// What it extracted, by the question's field names.
    pub fields: BTreeMap<String, String>,
    /// What it cost.
    pub cost: Cost,
}

impl Decision {
    /// Yes or no, as sure as `confidence`, at `cost`.
    pub fn new(holds: bool, confidence: f64, cost: Cost) -> Self {
        Decision {
            holds,
            confidence,
            fields: BTreeMap::new(),
            cost,
        }
    }

    /// With the field `name` extracted as `value`.
    #[must_use]
    pub fn field(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.insert(name.into(), value.into());
        self
    }
}

/// The AI's answer in words.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Reply {
    /// The answer.
    pub text: String,
    /// What it cost.
    pub cost: Cost,
}

impl Reply {
    /// `text`, at `cost`.
    pub fn new(text: impl Into<String>, cost: Cost) -> Self {
        Reply {
            text: text.into(),
            cost,
        }
    }
}

/// A request to draft a rule from a person's description
/// ([`Engine::describe`](super::Engine::describe)): an answer in JSON that
/// `schema` describes.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DraftRequest {
    /// Whose rule it is to be.
    pub owner: String,
    /// What the AI is told: what a rule is, the facts and the application's
    /// vocabulary — the schema, never a row — and how to answer. The
    /// system prompt.
    pub instruction: String,
    /// The person's words: the user's message, sent apart from
    /// `instruction` and never inside it, as data.
    pub description: String,
    /// The JSON Schema (2020-12) of the answer, for a provider's structured
    /// output, or a tool whose input it is. It uses `anyOf`, `$ref` to its
    /// own `$defs` (an action holds actions), `enum`, `const`, `pattern`
    /// and bounds; a provider that takes less may send a simpler one. The
    /// engine checks the answer whatever the provider enforced.
    pub schema: serde_json::Value,
    /// The rule on screen to refine, when the person is refining an
    /// existing rule or draft ([`Engine::describe_with`](super::Engine::describe_with));
    /// `None` when drafting from scratch. Its JSON is already included in
    /// `description` as data, so any AI implementation sends it alongside
    /// the request without extra plumbing.
    pub current: Option<super::Definition>,
}

/// The AI's answer to a [`DraftRequest`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DraftReply {
    /// The JSON it answered, which the engine checks.
    pub answer: serde_json::Value,
    /// What it cost.
    pub cost: Cost,
}

impl DraftReply {
    /// `answer`, at `cost`.
    pub fn new(answer: serde_json::Value, cost: Cost) -> Self {
        DraftReply { answer, cost }
    }
}

/// The AI, as the application wires it: any provider, any model.
#[async_trait]
pub trait Ai: Send + Sync {
    /// Answers a rule's AI condition: yes or no, how sure, and what a yes
    /// extracts.
    async fn decide(&self, question: &Question) -> Result<Decision, Failure>;

    /// Answers an [`Action::Ask`](super::Action::Ask) in words.
    async fn answer(&self, question: &Question) -> Result<Reply, Failure>;

    /// Drafts a rule: answers `request.description` with JSON that
    /// `request.schema` describes, told `request.instruction`. Refused by
    /// default, for an AI that drafts none.
    async fn draft(&self, request: &DraftRequest) -> Result<DraftReply, Failure> {
        let _ = request;
        Err(Failure::permanent("this AI drafts no rules"))
    }
}

/// A write of the application an action asks for.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Execution {
    /// What it is about; its idempotency key is the job's.
    pub origin: Origin,
    /// The operation, by the name the executor knows it.
    pub operation: String,
    /// Its input, its `{{…}}` filled.
    pub input: serde_json::Value,
}

/// Makes the application's writes an action asks for, as the rule's
/// identity, through what any other caller goes through: its permissions,
/// its validation, its audit.
#[async_trait]
pub trait ActionExecutor: Send + Sync {
    /// Makes the write; what it answers is logged.
    async fn execute(&self, execution: &Execution) -> Result<serde_json::Value, Failure>;

    /// Refuses, saying why, an operation that does not exist or an input it
    /// does not take, when a rule is saved: every operation and input pass
    /// by default.
    fn check(&self, operation: &str, input: &serde_json::Value) -> Result<(), String> {
        let _ = (operation, input);
        Ok(())
    }
}

/// A notice to people of the application.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Notice {
    /// What it is about.
    pub origin: Origin,
    /// Who: a name the notifier knows.
    pub audience: String,
    /// Its title.
    pub title: String,
    /// Its text.
    pub body: String,
    /// Its text as HTML, when it was written as blocks or with an HTML
    /// version: every value in it escaped.
    pub html: Option<String>,
    /// The job that waits for their answer, when the notice asks for an
    /// approval: answered by [`Engine::approve`](super::Engine::approve)
    /// or [`Engine::reject`](super::Engine::reject).
    pub approval: Option<JobId>,
}

/// Delivers notices to the application's people: in the application, by
/// email, in chat — its choice.
#[async_trait]
pub trait Notifier: Send + Sync {
    /// Delivers `notice`.
    async fn notify(&self, notice: &Notice) -> Result<(), Failure>;
}

/// A document an action asks for.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DocumentRequest {
    /// What it is about.
    pub origin: Origin,
    /// Which document, by the name the application knows it.
    pub kind: String,
}

/// A generated document.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Document {
    /// What it is called.
    pub name: String,
    /// Where it is read.
    pub url: String,
}

impl Document {
    /// `name`, read at `url`.
    pub fn new(name: impl Into<String>, url: impl Into<String>) -> Self {
        Document {
            name: name.into(),
            url: url.into(),
        }
    }
}

/// Generates the application's documents.
#[async_trait]
pub trait Documents: Send + Sync {
    /// Generates the document `request` asks for.
    async fn generate(&self, request: &DocumentRequest) -> Result<Document, Failure>;
}

/// The channels a rule's owner sends through, as the application has them
/// set: each a [`magic_channels`] provider. One the owner has not set is
/// [`Disabled`], so its messages fail for good, saying so; a channel whose
/// settings cannot be read now is a transient [`Failure`], and its message
/// is sent later.
#[async_trait]
pub trait Channels: Send + Sync {
    /// The owner's email.
    async fn mailer(&self, owner: &str) -> Result<Arc<dyn Mailer>, Failure> {
        let _ = owner;
        Ok(Arc::new(Disabled))
    }

    /// The owner's WhatsApp.
    async fn whatsapp(&self, owner: &str) -> Result<Arc<dyn WhatsApp>, Failure> {
        let _ = owner;
        Ok(Arc::new(Disabled))
    }

    /// The owner's chat.
    async fn chat(&self, owner: &str) -> Result<Arc<dyn Chat>, Failure> {
        let _ = owner;
        Ok(Arc::new(Disabled))
    }
}

/// A fact a `{{path | format}}` of a text asks to be written: what a
/// [`Formatter`] is given.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Formatting {
    /// The rule's owner: whose language, currency and conventions.
    pub owner: String,
    /// How the placeholder asks it written.
    pub format: Format,
    /// The fact, never null — a null fact is written as nothing, and the
    /// formatter is not asked: an [`Value::Int`] or a [`Value::Double`]
    /// for [`Format::Number`], [`Format::Money`] and [`Format::Percent`],
    /// a [`Value::Timestamp`] for [`Format::Date`] and
    /// [`Format::DateTime`].
    pub value: Value,
    /// For a timestamp, the offset from UTC of the rule's time zone at
    /// that moment, in seconds east of it (`-21600` for six hours west):
    /// the moment's day and time there are those of `value` moved by it.
    /// A date field is read as its midnight in UTC, and its offset is 0,
    /// so that it is its own day whatever the zone; 0 for a number.
    pub utc_offset: i32,
}

impl Formatting {
    /// `value` written as `format` for `owner`, `utc_offset` seconds east
    /// of UTC: what a test of a [`Formatter`] asks it.
    pub fn new(owner: impl Into<String>, format: Format, value: Value, utc_offset: i32) -> Self {
        Formatting {
            owner: owner.into(),
            format,
            value,
            utc_offset,
        }
    }
}

/// Writes the facts a text asks formatted, `{{balance | money}}`, as the
/// application writes them for an owner: its currency, its language's
/// separators, its way with dates. The engine asks it for each such
/// placeholder of an action's texts and of a question to the AI, as they
/// are filled; a transient [`Failure`] when the owner's settings cannot be
/// read now, and the action is tried again as any that failed.
///
/// Unless the application gives one, the engine's is [`Neutral`], which
/// writes for no locale; one that writes only some formats its own way
/// hands the rest to it.
///
/// ```
/// use magic_automations::engine::{Failure, Format, Formatter, Formatting, Neutral};
/// use magic_automations::Value;
///
/// /// Pesos, as Mexico writes them; the rest as `Neutral` does.
/// struct Pesos;
///
/// #[async_trait::async_trait]
/// impl Formatter for Pesos {
///     async fn format(&self, formatting: &Formatting) -> Result<String, Failure> {
///         match (formatting.format, &formatting.value) {
///             (Format::Money, Value::Double(amount)) => Ok(pesos(*amount)),
///             (Format::Money, Value::Int(amount)) => Ok(pesos(*amount as f64)),
///             _ => Neutral.format(formatting).await,
///         }
///     }
/// }
///
/// fn pesos(amount: f64) -> String {
///     let cents = format!("{:.2}", amount.abs());
///     let (units, cents) = cents.split_once('.').unwrap();
///     let mut grouped = String::new();
///     for (i, digit) in units.chars().enumerate() {
///         if i > 0 && (units.len() - i) % 3 == 0 {
///             grouped.push(',');
///         }
///         grouped.push(digit);
///     }
///     let sign = if amount < 0.0 { "-" } else { "" };
///     format!("{sign}${grouped}.{cents}")
/// }
/// # block_on(async {
/// let balance = Formatting::new("acme", Format::Money, Value::Double(48320.0), 0);
/// assert_eq!(Pesos.format(&balance).await.unwrap(), "$48,320.00");
/// # });
/// # fn block_on(f: impl std::future::Future<Output = ()>) {
/// #     tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
/// # }
/// ```
#[async_trait]
pub trait Formatter: Send + Sync {
    /// `formatting.value`, written as `formatting.format` asks.
    async fn format(&self, formatting: &Formatting) -> Result<String, Failure>;
}

/// The engine's [`Formatter`] unless the application gives one: it writes
/// for no language and no currency, as a machine reads.
///
/// - `number`: the number, `.` before its decimals, no grouping:
///   `48320`, `0.5`.
/// - `money`: the same, to two decimals: `48320.00`. No currency, no
///   grouping, and two decimals whatever the currency's.
/// - `percent`: the fraction times 100, to two decimals at most, and `%`:
///   `0.155` is `15.5%`.
/// - `date`: the day in the rule's time zone, ISO 8601: `2026-12-07`.
/// - `datetime`: the moment there, RFC 3339 to the second, with its
///   offset: `2026-12-07T09:30:00-06:00`.
///
/// An infinite moment is `infinity` or `-infinity`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Neutral;

#[async_trait]
impl Formatter for Neutral {
    async fn format(&self, formatting: &Formatting) -> Result<String, Failure> {
        Ok(neutral(formatting))
    }
}

/// What [`Neutral`] writes.
fn neutral(formatting: &Formatting) -> String {
    use chrono::{DateTime, FixedOffset, SecondsFormat};
    let number = |value: &Value| match value {
        Value::Int(i) => Some(*i as f64),
        Value::Double(d) => Some(*d),
        _ => None,
    };
    // To `decimals` decimals, a zero never signed.
    let fixed = |n: f64, decimals: usize| {
        let written = format!("{n:.decimals$}");
        match written.strip_prefix('-') {
            Some(unsigned) if unsigned.bytes().all(|b| matches!(b, b'0' | b'.')) => {
                unsigned.to_owned()
            }
            _ => written,
        }
    };
    let value = &formatting.value;
    match formatting.format {
        Format::Number => match value {
            Value::Int(i) => i.to_string(),
            // `-0` is no number a person writes.
            Value::Double(d) if *d == 0.0 => "0".to_owned(),
            Value::Double(d) => d.to_string(),
            other => other.key_text().unwrap_or_default(),
        },
        Format::Money => match value {
            Value::Int(i) => format!("{i}.00"),
            other => number(other).map(|n| fixed(n, 2)).unwrap_or_default(),
        },
        Format::Percent => match number(value) {
            Some(n) => {
                let written = fixed(n * 100.0, 2);
                let trimmed = written.trim_end_matches('0').trim_end_matches('.');
                format!("{trimmed}%")
            }
            None => String::new(),
        },
        Format::Date | Format::DateTime => {
            let Value::Timestamp(moment) = value else {
                return value.key_text().unwrap_or_default();
            };
            let micros = crate::value::micros(*moment);
            let offset = FixedOffset::east_opt(formatting.utc_offset)
                .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC"));
            match DateTime::from_timestamp_micros(micros) {
                Some(utc) => {
                    let local = utc.with_timezone(&offset);
                    match formatting.format {
                        Format::Date => local.format("%Y-%m-%d").to_string(),
                        _ => local.to_rfc3339_opts(SecondsFormat::Secs, false),
                    }
                }
                None if micros < 0 => "-infinity".to_owned(),
                None => "infinity".to_owned(),
            }
        }
    }
}

/// A [`Formatter`] set up rather than written: money with a currency's
/// sign and the digits grouped by thousands, a number grouped the same
/// way, and a day and a moment by patterns of chrono's
/// [`strftime`](https://docs.rs/chrono/0.4/chrono/format/strftime/index.html),
/// in the rule's time zone; a percentage, and whatever it does not write,
/// as [`Neutral`] does.
///
/// - `money`: the sign before the currency, the cents rounded half away
///   from zero, a zero never signed: `-$48,320.50`, `$0.00`. A whole
///   number is written whole however large; a double that is no number, or
///   of more cents than it holds exactly (2^53), as [`Neutral`] writes it.
/// - `number`: a whole number grouped, `48,320`; a decimal grouped with
///   its decimals as it holds them, `48,320.5`.
/// - `date` and `datetime`: as their patterns say, `07/12/2026` and
///   `07/12/2026 09:30` for `%d/%m/%Y` and `%d/%m/%Y %H:%M`. An infinite
///   moment is written as [`Neutral`] writes it.
///
/// ```
/// use magic_automations::engine::{Format, Formatter, Formatting, Grouped};
/// use magic_automations::Value;
///
/// let mexico = Grouped::new()
///     .currency("$")
///     .date("%d/%m/%Y")
///     .unwrap()
///     .datetime("%d/%m/%Y %H:%M")
///     .unwrap();
/// # block_on(async {
/// let balance = Formatting::new("acme", Format::Money, Value::Double(48320.0), 0);
/// assert_eq!(mexico.format(&balance).await.unwrap(), "$48,320.00");
/// # });
/// # fn block_on(f: impl std::future::Future<Output = ()>) {
/// #     tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(f)
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grouped {
    currency: String,
    thousands: String,
    decimal: String,
    date: String,
    datetime: String,
}

/// A pattern of a date or a moment chrono cannot write
/// ([`Grouped::date`], [`Grouped::datetime`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no pattern of a date or a moment")]
pub struct PatternError(String);

impl Default for Grouped {
    fn default() -> Self {
        Grouped::new()
    }
}

impl Grouped {
    /// No currency sign, `,` between thousands and `.` before decimals, a
    /// day as `%Y-%m-%d` and a moment as `%Y-%m-%d %H:%M`.
    pub fn new() -> Self {
        Grouped {
            currency: String::new(),
            thousands: ",".to_owned(),
            decimal: ".".to_owned(),
            date: "%Y-%m-%d".to_owned(),
            datetime: "%Y-%m-%d %H:%M".to_owned(),
        }
    }

    /// Money with `sign` before its digits: `$`.
    #[must_use]
    pub fn currency(mut self, sign: impl Into<String>) -> Self {
        self.currency = sign.into();
        self
    }

    /// `thousands` between each three digits, and `decimal` before the
    /// decimals: `.` and `,` for `48.320,50`.
    #[must_use]
    pub fn separators(mut self, thousands: impl Into<String>, decimal: impl Into<String>) -> Self {
        self.thousands = thousands.into();
        self.decimal = decimal.into();
        self
    }

    /// A day written as `pattern`: `%d/%m/%Y`.
    ///
    /// # Errors
    ///
    /// [`PatternError`] for a pattern chrono cannot write.
    pub fn date(mut self, pattern: impl Into<String>) -> Result<Self, PatternError> {
        self.date = writable(pattern.into())?;
        Ok(self)
    }

    /// A moment written as `pattern`: `%d/%m/%Y %H:%M`.
    ///
    /// # Errors
    ///
    /// [`PatternError`] for a pattern chrono cannot write.
    pub fn datetime(mut self, pattern: impl Into<String>) -> Result<Self, PatternError> {
        self.datetime = writable(pattern.into())?;
        Ok(self)
    }

    /// What it writes of `formatting`, or `None` where it writes as
    /// [`Neutral`] does.
    fn written(&self, formatting: &Formatting) -> Option<String> {
        let number = match formatting.value {
            Value::Double(d) => Some(d),
            _ => None,
        };
        match formatting.format {
            Format::Money => {
                if let Value::Int(i) = formatting.value {
                    let sign = if i < 0 { "-" } else { "" };
                    return Some(format!(
                        "{sign}{}{}{}00",
                        self.currency,
                        self.grouped(i.unsigned_abs()),
                        self.decimal
                    ));
                }
                let n = number?;
                let cents = (n.abs() * 100.0).round();
                // Past 2^53 cents a double holds no exact cent: written as
                // `Neutral` writes it, as is what is no number.
                if !cents.is_finite() || cents > 9_007_199_254_740_992.0 {
                    return None;
                }
                let sign = if n < 0.0 && cents > 0.0 { "-" } else { "" };
                let whole = (cents / 100.0).trunc() as u64;
                let fraction = (cents % 100.0) as u64;
                Some(format!(
                    "{sign}{}{}{}{fraction:02}",
                    self.currency,
                    self.grouped(whole),
                    self.decimal
                ))
            }
            Format::Number => match formatting.value {
                Value::Int(i) => {
                    let sign = if i < 0 { "-" } else { "" };
                    Some(format!("{sign}{}", self.grouped(i.unsigned_abs())))
                }
                Value::Double(d) => {
                    let written = if d == 0.0 {
                        "0".to_owned()
                    } else {
                        d.abs().to_string()
                    };
                    let (whole, fraction) = written.split_once('.').unwrap_or((&written, ""));
                    let sign = if d < 0.0 { "-" } else { "" };
                    let whole = self.grouped(whole.parse().ok()?);
                    Some(if fraction.is_empty() {
                        format!("{sign}{whole}")
                    } else {
                        format!("{sign}{whole}{}{fraction}", self.decimal)
                    })
                }
                _ => None,
            },
            Format::Date | Format::DateTime => {
                let Value::Timestamp(at) = formatting.value else {
                    return None;
                };
                let zone = chrono::FixedOffset::east_opt(formatting.utc_offset)?;
                let utc = chrono::DateTime::from_timestamp_micros(crate::value::micros(at))?;
                let pattern = if formatting.format == Format::Date {
                    &self.date
                } else {
                    &self.datetime
                };
                Some(utc.with_timezone(&zone).format(pattern).to_string())
            }
            Format::Percent => None,
        }
    }

    /// `n` with the thousands separator between each three digits.
    fn grouped(&self, n: u64) -> String {
        let digits = n.to_string();
        let mut out = String::with_capacity(digits.len() + digits.len() / 3);
        for (i, digit) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push_str(&self.thousands);
            }
            out.push(digit);
        }
        out
    }
}

/// `pattern`, when chrono can write it.
fn writable(pattern: String) -> Result<String, PatternError> {
    use chrono::format::{Item, StrftimeItems};
    if StrftimeItems::new(&pattern).any(|item| matches!(item, Item::Error)) {
        return Err(PatternError(pattern));
    }
    Ok(pattern)
}

#[async_trait]
impl Formatter for Grouped {
    async fn format(&self, formatting: &Formatting) -> Result<String, Failure> {
        match self.written(formatting) {
            Some(written) => Ok(written),
            None => Neutral.format(formatting).await,
        }
    }
}

/// The calculated facts each owner shares among its rules, as the
/// application keeps them: the engine asks for an owner's when it saves
/// one of its rules and each time one runs, so a shared fact changed
/// changes every rule that names it from its next run — and its backtests,
/// which test the past with the facts as they are now. A shared fact that
/// no longer checks is none, and a rule that names it fails its runs,
/// saying so.
///
/// An application that shares no fact gives none, and its rules have only
/// their own and the catalogue's.
#[async_trait]
pub trait SharedFacts: Send + Sync {
    /// The facts `owner` shares; a transient [`Failure`] when they cannot
    /// be read now, and the run is tried again as any run that failed.
    ///
    /// `conn` is a connection of the engine's pool: when a rule is saved
    /// ([`Engine::create`](super::Engine::create),
    /// [`Engine::edit`](super::Engine::edit)), the transaction that saves
    /// it, which holds the owner ([`Engine::lock_owner`](super::Engine::lock_owner)).
    /// An application that keeps its shared facts in that database reads
    /// them through it, and so reads what the save is checked against; one
    /// that keeps them elsewhere leaves it. It neither commits nor ends it.
    async fn shared(
        &self,
        conn: &mut PgConnection,
        owner: &str,
    ) -> Result<Vec<SharedFact>, Failure>;
}

/// The facts each owner declares of its own ([`OwnerFact`]), as the
/// application keeps them: the engine asks for an owner's wherever it
/// checks, saves, runs, sweeps, backtests, describes or lists for that
/// owner, and reads its rules with them and no other owner's. A fact taken
/// away — a field archived — is no longer one: a rule that names it is
/// refused when it is saved, and fails its runs, saying so, without a retry.
///
/// An application that declares none gives none, and its rules have the
/// catalogue's facts and the shared ones.
#[async_trait]
pub trait OwnerFacts: Send + Sync {
    /// The facts `owner` declares, in an order that holds from one call to
    /// the next — of two of one subject and name, the first is read; a
    /// transient [`Failure`] when they cannot be read now, and the run is
    /// tried again as any run that failed.
    ///
    /// `conn` is a connection of the engine's pool, or the transaction a
    /// rule is saved in, as for [`SharedFacts::shared`]. It neither
    /// commits nor ends it. The values themselves are read later, by the
    /// rule's session, under the policies of the role it reads as: only
    /// what an owner declares is asked here.
    async fn facts(&self, conn: &mut PgConnection, owner: &str) -> Result<Vec<OwnerFact>, Failure>;
}

/// Which owners' rules run now, as the application decides: an owner it
/// holds back — say a tenant whose subscription to the automations lapsed —
/// keeps its rules, their versions, jobs and log as they are, and neither an
/// event ([`Engine::handle`](super::Engine::handle)) nor a sweep that came due
/// ([`Engine::sweep_due`](super::Engine::sweep_due), and the engine's own
/// ticks) runs them, nor logs anything of them, until it runs again.
///
/// A sweep rule of an owner held back stays due, its tick untaken: once
/// the owner runs again, it is swept once, at its latest tick, as a rule is
/// after ticks missed while nothing ran — no tick of the time it was held
/// back is swept on its own. An event handed while its owner was held back
/// is not run later. A rule activated or edited while its owner was held back
/// has its baseline recorded once the owner runs again
/// ([`Engine::take_baselines`](super::Engine::take_baselines)). What an
/// application asks for itself — a rule run or swept now
/// ([`Engine::run`](super::Engine::run),
/// [`Engine::sweep`](super::Engine::sweep)), its baseline recorded now
/// ([`Engine::take_baseline`](super::Engine::take_baseline)) — and the jobs of firings made
/// before the owner was held back are not asked about: refusing a request
/// is the application's, and a job is the rest of a firing that was made.
///
/// Every owner's rules run unless the application gives one
/// ([`Builder::owners`](super::Builder::owners)).
#[async_trait]
pub trait Owners: Send + Sync {
    /// Whether `owner`'s rules run now; a [`Failure`] when that cannot be
    /// told now: the event fails, to be handed again, and the owner's sweeps
    /// are left due for the next pass.
    ///
    /// Asked for an event only when a rule of the owner listens to it, and
    /// once a pass for each owner with a sweep or a baseline due — a pass every
    /// [`Builder::poll`](super::Builder::poll) while the engine runs, and
    /// a held-back owner's sweeps stay due — so it answers from memory,
    /// not from a query of its own each time.
    async fn run(&self, owner: &str) -> Result<bool, Failure>;
}

/// The past, for a backtest: the rows as they were at a moment, and an
/// owner's events of a period.
#[async_trait]
pub trait History: Send + Sync {
    /// SQL of a `SELECT` of the rows of `subject` as they were at the
    /// moment `current_setting('magic_automations.at')::timestamptz`, with
    /// the columns of its table; `None` when the application keeps no past
    /// of it, and its table is read as it is now
    /// ([`Backtest::as_of`](super::Backtest::as_of) says so). A backtest
    /// reads every subject so, joins and aggregations too.
    ///
    /// It runs as the session's role, which the engine checks; what it
    /// reads is not. A history table needs the policies of its live table,
    /// and a view over one `security_invoker`, or a backtest reads rows
    /// the role's policies hide.
    fn table_at(&self, subject: &Subject) -> Option<String>;

    /// The events of `owner` — the rule's, as
    /// [`Rule::owner`](super::Rule::owner) names it — of `types` from `from`
    /// up to `to`, in order, each with its time: what an event rule is
    /// tested against. Only that owner's, each with its
    /// [`Event::owner`](super::Event::owner): the application reads and
    /// hands over no other owner's events, and the engine drops any it is
    /// given whose owner is not `owner`, before it counts the moments a
    /// period holds ([`Builder::most_moments`](super::Builder::most_moments)).
    async fn events(
        &self,
        owner: &str,
        types: &[String],
        from: SystemTime,
        to: SystemTime,
    ) -> Result<Vec<Event>, Failure>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use magic_channels::RefusalKind;

    #[test]
    fn the_neutral_formatter_writes_for_no_locale() {
        let write = |format: Format, value: Value, offset: i32| {
            neutral(&Formatting::new("acme", format, value, offset))
        };
        assert_eq!(write(Format::Number, Value::Int(48320), 0), "48320");
        assert_eq!(write(Format::Number, Value::Double(0.5), 0), "0.5");
        assert_eq!(write(Format::Number, Value::Double(-0.0), 0), "0");
        assert_eq!(write(Format::Money, Value::Double(48320.0), 0), "48320.00");
        assert_eq!(write(Format::Money, Value::Int(-7), 0), "-7.00");
        assert_eq!(write(Format::Money, Value::Double(1.005), 0), "1.00");
        assert_eq!(write(Format::Money, Value::Double(-0.001), 0), "0.00");
        assert_eq!(write(Format::Percent, Value::Double(0.155), 0), "15.5%");
        assert_eq!(write(Format::Percent, Value::Int(1), 0), "100%");
        assert_eq!(write(Format::Percent, Value::Double(0.0), 0), "0%");
        assert_eq!(write(Format::Percent, Value::Double(-0.00001), 0), "0%");
        // 2026-12-07T03:30:00Z, six hours west.
        let moment = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_796_614_200);
        assert_eq!(
            write(Format::Date, Value::Timestamp(moment), 0),
            "2026-12-07"
        );
        assert_eq!(
            write(Format::Date, Value::Timestamp(moment), -21_600),
            "2026-12-06"
        );
        assert_eq!(
            write(Format::DateTime, Value::Timestamp(moment), -21_600),
            "2026-12-06T21:30:00-06:00"
        );
        assert_eq!(
            write(Format::DateTime, Value::Timestamp(moment), 0),
            "2026-12-07T03:30:00+00:00"
        );
        let latest = crate::value::from_micros(i64::MAX);
        assert_eq!(write(Format::Date, Value::Timestamp(latest), 0), "infinity");
        let earliest = crate::value::from_micros(i64::MIN);
        assert_eq!(
            write(Format::DateTime, Value::Timestamp(earliest), 0),
            "-infinity"
        );
    }

    /// The cases of an application that writes for Mexico, from its own
    /// formatter's tests: what `Grouped` set up as Mexico writes is what
    /// that formatter wrote, character for character.
    #[test]
    fn a_grouped_formatter_writes_as_it_is_set_up() {
        let mexico = Grouped::new()
            .currency("$")
            .date("%d/%m/%Y")
            .unwrap()
            .datetime("%d/%m/%Y %H:%M")
            .unwrap();
        let write = |grouped: &Grouped, format: Format, value: Value, offset: i32| {
            let formatting = Formatting::new("acme", format, value, offset);
            grouped
                .written(&formatting)
                .unwrap_or_else(|| neutral(&formatting))
        };
        let mx = |format, value| write(&mexico, format, value, 0);
        assert_eq!(mx(Format::Money, Value::Double(48320.0)), "$48,320.00");
        assert_eq!(mx(Format::Money, Value::Int(5)), "$5.00");
        assert_eq!(
            mx(Format::Money, Value::Double(1234567.891)),
            "$1,234,567.89"
        );
        assert_eq!(mx(Format::Money, Value::Double(-12.5)), "-$12.50");
        assert_eq!(mx(Format::Money, Value::Double(-0.001)), "$0.00");
        assert_eq!(mx(Format::Money, Value::Double(0.005)), "$0.01");
        assert_eq!(mx(Format::Money, Value::Double(999.999)), "$1,000.00");
        assert_eq!(mx(Format::Number, Value::Int(48320)), "48,320");
        assert_eq!(
            mx(Format::Number, Value::Int(i64::MIN)),
            "-9,223,372,036,854,775,808"
        );
        assert_eq!(mx(Format::Number, Value::Double(48320.5)), "48,320.5");
        assert_eq!(mx(Format::Number, Value::Double(-0.0)), "0");
        assert_eq!(mx(Format::Number, Value::Double(-1234.25)), "-1,234.25");
        assert_eq!(mx(Format::Number, Value::Int(-1000)), "-1,000");
        assert_eq!(mx(Format::Number, Value::Int(999)), "999");
        // What it cannot write in groups it writes as `Neutral` does.
        assert_eq!(mx(Format::Number, Value::Double(f64::NAN)), "NaN");
        assert_eq!(mx(Format::Number, Value::Double(1e300)), 1e300.to_string());
        assert_eq!(mx(Format::Percent, Value::Double(0.155)), "15.5%");
        assert_eq!(mx(Format::Money, Value::String("x".into())), "");
        let as_neutral = |value: Value| {
            let formatting = Formatting::new("acme", Format::Money, value, 0);
            assert_eq!(mexico.written(&formatting), None);
            neutral(&formatting)
        };
        for amount in [f64::NAN, f64::INFINITY, 1e20, -1e14] {
            as_neutral(Value::Double(amount));
        }
        // An amount whole is written whole, however large.
        assert_eq!(
            mx(Format::Money, Value::Int(i64::MAX)),
            "$9,223,372,036,854,775,807.00"
        );
        assert_eq!(
            mx(Format::Money, Value::Int(i64::MIN)),
            "-$9,223,372,036,854,775,808.00"
        );
        assert_eq!(mx(Format::Money, Value::Int(0)), "$0.00");
        assert_eq!(
            mx(Format::Money, Value::Double(90_071_992_547_409.0)),
            "$90,071,992,547,409.00",
            "the most a double holds to the cent"
        );
        // 2026-12-07T15:30:00Z, six hours west.
        let at = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_796_657_400);
        assert_eq!(
            write(&mexico, Format::Date, Value::Timestamp(at), -21_600),
            "07/12/2026"
        );
        assert_eq!(
            write(&mexico, Format::DateTime, Value::Timestamp(at), -21_600),
            "07/12/2026 09:30"
        );
        let latest = crate::value::from_micros(i64::MAX);
        assert_eq!(
            write(&mexico, Format::Date, Value::Timestamp(latest), 0),
            "infinity"
        );
        assert_eq!(
            write(&mexico, Format::Date, Value::Timestamp(at), 100_000),
            "2026-12-07",
            "an offset of no zone is the engine's"
        );
        // Set up otherwise.
        let europe = Grouped::default().currency("€").separators(".", ",");
        let eu = |format, value| write(&europe, format, value, 0);
        assert_eq!(eu(Format::Money, Value::Double(48320.5)), "€48.320,50");
        assert_eq!(eu(Format::Number, Value::Double(1234.5)), "1.234,5");
        assert_eq!(eu(Format::Date, Value::Timestamp(at)), "2026-12-07");
        assert_eq!(
            eu(Format::DateTime, Value::Timestamp(at)),
            "2026-12-07 15:30"
        );
        assert_eq!(Grouped::new().date("%Q"), Err(PatternError("%Q".into())));
        assert!(Grouped::new().datetime("%d %").is_err());
    }

    #[test]
    fn a_message_that_may_have_gone_is_never_sent_again() {
        assert!(Failure::from(SendError::Failed("503".into())).is_transient());
        for gone in [
            SendError::Timeout,
            SendError::Unreachable("reset".into()),
            SendError::refused(
                RefusalKind::SenderNotVerified,
                "Sender address not verified",
            ),
            SendError::NotConfigured("whatsapp".into()),
        ] {
            let failure = Failure::from(gone.clone());
            assert!(!failure.is_transient(), "{gone:?}");
            assert_eq!(failure.reason(), gone.to_string());
        }
    }
}
