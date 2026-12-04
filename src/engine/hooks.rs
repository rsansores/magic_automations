//! What the engine asks of the application: how a rule reads, what the AI
//! answers, how a write, a notice, a document and a message are made, and
//! what happened in the past. The engine knows no AI provider and no
//! operation of the application; each comes through one of these traits.

use super::{Event, JobId, OwnerFact, Rule, RuleId, SharedFact};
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
#[async_trait]
pub trait Session: Send + Sync {
    /// Sets up `conn`, in a transaction, to read `rule`'s facts.
    async fn begin(&self, conn: &mut PgConnection, rule: &Rule) -> Result<(), sqlx::Error>;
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

/// The past, for a backtest: the rows as they were at a moment, and the
/// events of a period.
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

    /// The events of `types` from `from` up to `to`, in order, each with its
    /// time: what an event rule is tested against.
    async fn events(
        &self,
        types: &[String],
        from: SystemTime,
        to: SystemTime,
    ) -> Result<Vec<Event>, Failure>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_that_may_have_gone_is_never_sent_again() {
        assert!(Failure::from(SendError::Failed("503".into())).is_transient());
        for gone in [
            SendError::Timeout,
            SendError::Unreachable("reset".into()),
            SendError::Refused("400".into()),
            SendError::NotConfigured("whatsapp".into()),
        ] {
            let failure = Failure::from(gone.clone());
            assert!(!failure.is_transient(), "{gone:?}");
            assert_eq!(failure.reason(), gone.to_string());
        }
    }
}
