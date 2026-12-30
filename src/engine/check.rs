//! A rule checked before it is saved, so that a saved rule is one that
//! runs: its subject, trigger, conditions, guards, and every `{{…}}`.

use super::template::{self, is_context, Format};
use super::{
    Action, ActionExecutor, Block, Content, Definition, EventKey, Guards, Interval, OwnerFact,
    Saving, SharedFact, Trigger,
};
use crate::catalog::is_name;
use crate::facts::Target;
use crate::Thresholds;
use crate::{
    Cause, DefinitionError, ExpressionError, Facts, FieldType, Formula, PathError, ValueType,
};
use std::borrow::Cow;
use std::fmt;

/// The most actions a rule has, those that run after another included.
pub(crate) const MOST_ACTIONS: usize = 64;

/// The most actions deep a rule nests what runs after another.
pub(crate) const DEEPEST: usize = 4;

/// The longest name a rule has, in characters.
pub const LONGEST_NAME: usize = 255;

/// The longest text a rule holds, in characters.
pub(crate) const LONGEST_TEXT: usize = 10_000;

/// The most calculated facts a rule has of its own.
pub(crate) const MOST_FACTS: usize = 16;

/// The most aggregations, fields and numbers one calculated fact's formula has.
pub(crate) const MOST_TERMS: usize = 16;

/// The most items of any list a rule holds: event types, the facts an AI
/// is told, the fields it extracts, a template's variables, the actions
/// that run after another, and the lists and objects of an operation's
/// input.
pub(crate) const MOST_LISTED: usize = 64;

/// Why a rule cannot be saved: the part of it, a code a front end words
/// in its language, what is wrong there, in English, and what it names
/// that the application does not have, when that is what is wrong.
/// Serialized for a front end as `{"part": …, "code": …, "reason": …}`,
/// with `"unlisted": {"kind": …, "name": …}` when it names one, which an
/// editor shows beside the part.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct Invalid {
    part: String,
    code: InvalidCode,
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unlisted: Option<Unlisted>,
}

/// What is wrong with a part of a rule, as a code that stays the same
/// whatever the reason says: what a front end words in its language
/// ([`Invalid::code`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum InvalidCode {
    /// The JSON has a key no part of a rule has there.
    UnknownKey,
    /// The JSON lacks a key the part needs.
    MissingKey,
    /// A tag (`on`, `do`) or a variant key names no kind there is.
    UnknownVariant,
    /// Two variants are given where one is: `{"number": …, "aggregate": …}`.
    TwoVariants,
    /// A value of the wrong type, or text that does not read as what it
    /// is: an interval, a window, a schedule, a time of day.
    Malformed,
    /// No subject is so named.
    UnknownSubject,
    /// The subject has no primary key the role can read.
    UnkeyedSubject,
    /// An event rule listens to no event type.
    NoEvent,
    /// An event type is not printable ASCII without spaces, of 255 bytes
    /// at most.
    EventType,
    /// An event names rows by one value, and the subject's primary key has
    /// several columns.
    CompositeKey,
    /// An event's key is no JSON pointer.
    Pointer,
    /// A sweep's schedule is no schedule.
    Schedule,
    /// The time zone is none the database knows.
    TimeZone,
    /// A condition, a recheck or an aggregation's filter does not check.
    Condition,
    /// A fact path names no fact of its subject.
    UnknownFact,
    /// A `{{…}}` of a text has no value where it is.
    Placeholder,
    /// A fact a question quotes is not among those the AI is told.
    UntoldFact,
    /// A `{{path | format}}` names no format there is.
    UnknownFormat,
    /// A `{{path | format}}` asks a format of a value it does not write: a
    /// date of a number, money of a text.
    FormatType,
    /// A text is empty.
    Empty,
    /// A text is longer than the longest.
    TooLong,
    /// A confidence is not from 0 to 1.
    Threshold,
    /// A field the AI extracts is no name, or one named twice.
    FieldName,
    /// The rule has no action.
    NoAction,
    /// A follow-up has nothing to run.
    NoFollowUpAction,
    /// An approval has nothing to approve.
    NoApprovedAction,
    /// Actions nest deeper than the deepest.
    TooDeep,
    /// More actions, or more items of a list, than the most.
    TooMany,
    /// A template's variable has no name, or another's.
    VariableName,
    /// An interval is not from 1 second to 10 years.
    Interval,
    /// A most per hour or per run is 0.
    Most,
    /// Quiet hours end when they start.
    QuietHours,
    /// The application's executor refuses the operation or its input.
    Operation,
    /// More calculated facts than the most.
    TooManyFacts,
    /// A formula of more aggregations, fields and numbers than the most.
    TooManyTerms,
    /// A calculated fact's name is no name.
    FactName,
    /// A field, a relation or another fact of the subject has the name.
    FactNameTaken,
    /// A shared fact has the name.
    SharedNameTaken,
    /// No shared fact is so named.
    UnknownSharedFact,
    /// A shared fact is changed to a fact of another subject.
    SubjectChanged,
    /// An aggregation's list is no path of relations from the subject.
    UnknownList,
    /// An aggregation's list reaches one row at most.
    NotAList,
    /// A keyed value's list is not a row's own list of values.
    NotOwnList,
    /// A keyed value's key or value column is no column of its list.
    NotAColumn,
    /// A keyed value's key is no value of its key column's type.
    KeyType,
    /// A keyed value read as the type its column holds names a column of
    /// another type, or a moment is read as text.
    ValueColumnType,
    /// A count has a field: it counts rows.
    CountField,
    /// The aggregation needs a field, and has none.
    MissingField,
    /// The field, or the time, is no field of a row of the list.
    UnknownField,
    /// The function does not take values of the field's type.
    FieldType,
    /// A window is not one there can be.
    Window,
    /// A window, or `last`, has no time to go by.
    MissingTime,
    /// The time is no timestamp or date field.
    TimeType,
    /// Arithmetic over a value that is no number.
    NotANumber,
    /// A number is not finite.
    Number,
    /// Only a sweep rule is swept.
    NotASweep,
    /// A drafted rule names what the application does not list: an event,
    /// an operation, an audience, a document, a template, a channel.
    NotListed,
    /// A message's blocks, or a table's rows, are none.
    NoBlocks,
    /// A button's link is not `https://`, `http://` or `mailto:`.
    Link,
}

impl InvalidCode {
    /// Every code.
    #[cfg(any(test, feature = "utoipa"))]
    pub(crate) const ALL: [InvalidCode; 59] = [
        InvalidCode::UnknownKey,
        InvalidCode::MissingKey,
        InvalidCode::UnknownVariant,
        InvalidCode::TwoVariants,
        InvalidCode::Malformed,
        InvalidCode::UnknownSubject,
        InvalidCode::UnkeyedSubject,
        InvalidCode::NoEvent,
        InvalidCode::EventType,
        InvalidCode::CompositeKey,
        InvalidCode::Pointer,
        InvalidCode::Schedule,
        InvalidCode::TimeZone,
        InvalidCode::Condition,
        InvalidCode::UnknownFact,
        InvalidCode::Placeholder,
        InvalidCode::UntoldFact,
        InvalidCode::UnknownFormat,
        InvalidCode::FormatType,
        InvalidCode::Empty,
        InvalidCode::TooLong,
        InvalidCode::Threshold,
        InvalidCode::FieldName,
        InvalidCode::NoAction,
        InvalidCode::NoFollowUpAction,
        InvalidCode::NoApprovedAction,
        InvalidCode::TooDeep,
        InvalidCode::TooMany,
        InvalidCode::VariableName,
        InvalidCode::Interval,
        InvalidCode::Most,
        InvalidCode::QuietHours,
        InvalidCode::Operation,
        InvalidCode::TooManyFacts,
        InvalidCode::TooManyTerms,
        InvalidCode::FactName,
        InvalidCode::FactNameTaken,
        InvalidCode::SharedNameTaken,
        InvalidCode::UnknownSharedFact,
        InvalidCode::SubjectChanged,
        InvalidCode::UnknownList,
        InvalidCode::NotAList,
        InvalidCode::NotOwnList,
        InvalidCode::NotAColumn,
        InvalidCode::KeyType,
        InvalidCode::ValueColumnType,
        InvalidCode::CountField,
        InvalidCode::MissingField,
        InvalidCode::UnknownField,
        InvalidCode::FieldType,
        InvalidCode::Window,
        InvalidCode::MissingTime,
        InvalidCode::TimeType,
        InvalidCode::NotANumber,
        InvalidCode::Number,
        InvalidCode::NotASweep,
        InvalidCode::NotListed,
        InvalidCode::NoBlocks,
        InvalidCode::Link,
    ];
}

/// Something a rule names that the application does not have — a fact, a
/// subject, or what a drafted rule names of the vocabulary: what kind of
/// thing, and the name as it was written.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[non_exhaustive]
pub struct Unlisted {
    /// What kind of thing.
    pub kind: UnlistedKind,
    /// Its name, as it was written: a subject, an event type, a fact's
    /// path, an audience, an operation, a document, a template, a
    /// template's variable, a channel.
    pub name: String,
}

impl UnlistedKind {
    /// Every kind.
    #[cfg(any(test, feature = "utoipa"))]
    pub(crate) const ALL: [UnlistedKind; 9] = [
        UnlistedKind::Subject,
        UnlistedKind::Event,
        UnlistedKind::Fact,
        UnlistedKind::Audience,
        UnlistedKind::Operation,
        UnlistedKind::Document,
        UnlistedKind::Template,
        UnlistedKind::Variable,
        UnlistedKind::Channel,
    ];
}

impl Unlisted {
    pub(crate) fn new(kind: UnlistedKind, name: impl Into<String>) -> Self {
        Unlisted {
            kind,
            name: name.into(),
        }
    }
}

/// The kinds of thing a rule may name that the application does not have:
/// a subject or a fact, of any rule; the rest, of a drafted one, by the
/// vocabulary ([`Vocabulary`](super::Vocabulary)).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum UnlistedKind {
    /// No subject of the catalogue.
    Subject,
    /// No event the vocabulary lists of the rule's subject.
    Event,
    /// No fact of the subject, nor a path through its relations to one.
    Fact,
    /// No audience the vocabulary lists.
    Audience,
    /// No operation — a write — the vocabulary lists on the subject.
    Operation,
    /// No document the vocabulary lists.
    Document,
    /// No template the vocabulary lists of the message's channel.
    Template,
    /// No variable of the template.
    Variable,
    /// No channel the owner has set.
    Channel,
}

impl Invalid {
    pub(crate) fn new(
        code: InvalidCode,
        part: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Invalid {
            part: part.into(),
            code,
            reason: reason.into(),
            unlisted: None,
        }
    }

    /// The same, naming `name`, a `kind` that is not there.
    pub(crate) fn naming(mut self, kind: UnlistedKind, name: impl Into<String>) -> Self {
        self.unlisted = Some(Unlisted::new(kind, name));
        self
    }

    /// What it names that the application does not have, when that is
    /// what is wrong: a fact or a subject, and of a drafted rule what the
    /// vocabulary does not list.
    pub fn unlisted(&self) -> Option<&Unlisted> {
        self.unlisted.as_ref()
    }

    /// Where, as a path into the rule's JSON: `condition`,
    /// `actions[0].then[1].to`.
    pub fn part(&self) -> &str {
        &self.part
    }

    /// What is wrong, as a code: the same whatever the reason says, for a
    /// front end to word in its language.
    pub fn code(&self) -> InvalidCode {
        self.code
    }

    /// What is wrong, in English.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The same, its part a part of `whole`.
    pub(crate) fn within(mut self, whole: &str) -> Self {
        self.part = if self.part.is_empty() {
            whole.to_owned()
        } else {
            format!("{whole}.{}", self.part)
        };
        self
    }
}

/// Whether a rule is checked to be saved, or read to run.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Mode<'a> {
    /// To be saved, after the version given if any: a fact of its own may
    /// not have the name of a shared fact or of an owner's fact, unless
    /// that version had the fact already — the other came after it; and
    /// its AI condition's threshold is one of the thresholds given, the
    /// application's ([`Builder::thresholds`](super::Builder::thresholds)),
    /// unless that version had that threshold already.
    Save(Option<&'a Definition>, Thresholds),
    /// To run: a fact of its own is read in place of a shared fact or an
    /// owner's fact of its subject that has its name; a threshold from 0
    /// to 1 runs, so that a rule saved before the application narrowed
    /// its thresholds still does; and a condition alone, with no action,
    /// is read ([`condition_of`](super::baseline::condition_of)).
    Run,
}

impl Mode<'_> {
    /// The thresholds an AI condition of `threshold` may have: the
    /// application's when it is saved, but any from 0 to 1 when the
    /// version it is saved after had that threshold already — the range
    /// was narrowed after it — as a fact of its own keeps a name another
    /// fact took after it.
    fn thresholds(self, threshold: f64) -> Thresholds {
        match self {
            Mode::Save(previous, _)
                if previous
                    .and_then(|p| p.ask.as_ref())
                    .is_some_and(|ask| ask.threshold == threshold) =>
            {
                Thresholds::ANY
            }
            Mode::Save(_, thresholds) => thresholds,
            Mode::Run => Thresholds::ANY,
        }
    }
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.part, self.reason)
    }
}

/// What a rule reads of a row: the facts its text and its questions use,
/// and of them the days its texts write as a `date` or a `datetime`: the
/// date fields, read as their midnight in UTC.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Reads {
    pub(crate) paths: Vec<String>,
    pub(crate) days: Vec<String>,
}

impl Reads {
    fn add(&mut self, path: &str) {
        if !self.paths.iter().any(|p| p == path) {
            self.paths.push(path.to_owned());
        }
    }

    fn day(&mut self, path: &str) {
        if !self.days.iter().any(|p| p == path) {
            self.days.push(path.to_owned());
        }
    }
}

/// What a text may use besides the facts, where it is.
#[derive(Debug, Clone, Default)]
struct Scope {
    ai_fields: Vec<String>,
    answer: bool,
    document: bool,
}

impl Scope {
    fn allows(&self, name: &str) -> bool {
        match name.split_once('.') {
            Some(("ai", "answer")) => self.answer,
            Some(("ai", field)) => self.ai_fields.iter().any(|f| f == field),
            Some(("document", "name" | "url")) => self.document,
            _ => false,
        }
    }
}

/// Checks `definition` against `facts` and the owner's `shared` facts (and
/// the operations `executor` knows, if any), and says what it reads, and
/// the facts it is read against: `facts`, the shared facts and the rule's
/// own calculated facts.
pub(crate) fn check<'a>(
    definition: &Definition,
    facts: &'a Facts,
    shared: &[SharedFact],
    mode: Mode<'_>,
    executor: Option<&dyn ActionExecutor>,
) -> Result<(Reads, Cow<'a, Facts>), Invalid> {
    let (reads, facts, mut problems) = examine(definition, facts, shared, mode, executor);
    if problems.is_empty() {
        Ok((reads, facts))
    } else {
        Err(problems.remove(0))
    }
}

/// Everything wrong with `definition`, in the order [`check`] meets it —
/// a part may have more than one — and what it reads. A subject that
/// is not there is the only problem said, as nothing else can be checked.
pub(crate) fn problems(
    definition: &Definition,
    facts: &Facts,
    shared: &[SharedFact],
    mode: Mode<'_>,
    executor: Option<&dyn ActionExecutor>,
) -> (Reads, Vec<Invalid>) {
    let (reads, _, problems) = examine(definition, facts, shared, mode, executor);
    (reads, problems)
}

/// What is wrong with `formula` before it is checked against the
/// catalogue — too many terms, too long a text — as a part under it.
fn bounded(formula: &Formula) -> Result<(), Invalid> {
    if formula.terms() > MOST_TERMS {
        return Err(Invalid::new(
            InvalidCode::TooManyTerms,
            "",
            format!("a formula has {MOST_TERMS} aggregations, fields and numbers at most"),
        ));
    }
    let long = formula.aggregations().into_iter().any(|a| {
        [Some(a.list()), a.field(), a.condition(), a.time()]
            .into_iter()
            .flatten()
            .any(|t| t.chars().count() > LONGEST_TEXT)
    }) || formula
        .fields()
        .into_iter()
        .any(|f| f.chars().count() > LONGEST_TEXT);
    if long {
        return Err(Invalid::new(
            InvalidCode::TooLong,
            "",
            format!("it holds a text longer than {LONGEST_TEXT} characters"),
        ));
    }
    Ok(())
}

/// `facts` with the facts an owner declares, `owned`, each that checks:
/// one that does not — a name a field of its subject has, a list that is
/// not there — is none, and what names it is refused, saying so. Of two of
/// one subject and name, the first. A description longer than a text is
/// cut, not the fact.
pub(crate) fn owned(facts: &Facts, owned: &[OwnerFact]) -> Facts {
    let mut with = facts.clone();
    for fact in owned {
        let mut value = fact.value.clone();
        if let Some(description) = &mut value.description {
            if let Some((cut, _)) = description.char_indices().nth(LONGEST_TEXT) {
                description.truncate(cut);
            }
        }
        let _ = with.define_keyed_at(&fact.subject, &fact.name, value, true);
    }
    with
}

/// `facts` with the owner's `shared` facts, each that checks, but those a
/// fact of `rule`'s own takes the place of; `None` for every one. A shared
/// fact takes the place of an owner's fact of its subject and name, even
/// one that does not check.
pub(crate) fn with_shared(
    rule: Option<&Definition>,
    facts: &Facts,
    shared: &[SharedFact],
) -> Facts {
    let mut with = facts.clone();
    give_way(&mut with, shared, rule);
    for fact in shared {
        let mine = rule.is_some_and(|rule| {
            fact.subject == rule.subject && rule.facts.iter().any(|f| f.name == fact.name)
        });
        if !mine && bounded(&fact.formula).is_ok() {
            // A shared fact that does not check is none: what names it is
            // refused, saying so.
            let _ = with.define_at(&fact.subject, &fact.name, fact.formula.clone());
        }
    }
    with
}

/// Takes from `facts` every owner's fact a shared fact of `shared`, or a
/// fact of `rule`'s own, takes the place of: before any of those is
/// defined, so one that reads such a name is checked against what takes
/// its place, never left reading what is gone.
pub(crate) fn give_way(facts: &mut Facts, shared: &[SharedFact], rule: Option<&Definition>) {
    for fact in shared {
        facts.forget_owned(&fact.subject, &fact.name);
    }
    if let Some(rule) = rule {
        for fact in &rule.facts {
            facts.forget_owned(&rule.subject, &fact.name);
        }
    }
}

/// `facts` as a run of `definition` reads them: with the owner's `shared`
/// facts and the rule's own, each that checks.
pub(crate) fn context<'a>(
    definition: &Definition,
    facts: &'a Facts,
    shared: &[SharedFact],
) -> Cow<'a, Facts> {
    own_facts(definition, facts, shared, Mode::Run).0
}

/// `facts` with the owner's `shared` facts and the calculated facts of
/// `definition` defined, each that checks; and what is wrong with the
/// rule's own.
fn own_facts<'a>(
    definition: &Definition,
    facts: &'a Facts,
    shared: &[SharedFact],
    mode: Mode<'_>,
) -> (Cow<'a, Facts>, Vec<Invalid>) {
    if definition.facts.is_empty() && shared.is_empty() {
        return (Cow::Borrowed(facts), Vec::new());
    }

    let mut own = with_shared(Some(definition), facts, shared);
    let mut problems = Vec::new();
    if definition.facts.len() > MOST_FACTS {
        problems.push(Invalid::new(
            InvalidCode::TooManyFacts,
            "facts",
            format!("a rule has {MOST_FACTS} calculated facts at most"),
        ));
    }
    for (i, fact) in definition.facts.iter().enumerate().take(MOST_FACTS) {
        let part = format!("facts[{i}]");
        if let Err(problem) = bounded(&fact.formula) {
            problems.push(problem.within(&format!("{part}.formula")));
            continue;
        }
        if let Mode::Save(previous, _) = mode {
            let kept = previous.is_some_and(|p| p.facts.iter().any(|f| f.name == fact.name));
            let taken = if shared.iter().any(|s| s.name == fact.name) {
                Some((InvalidCode::SharedNameTaken, "a shared fact"))
            } else if facts.owns(&definition.subject, &fact.name) {
                Some((InvalidCode::FactNameTaken, "a fact of the owner's"))
            } else {
                None
            };
            if let Some((code, taken)) = taken.filter(|_| !kept) {
                problems.push(Invalid::new(
                    code,
                    format!("{part}.name"),
                    format!(
                        "{taken} is named `{}` already: a fact of the rule's own has another name",
                        fact.name
                    ),
                ));
            }
        }
        if let Err(placed) = own.define_at(&definition.subject, &fact.name, fact.formula.clone()) {
            let (at, error) = *placed;
            problems.push(defined(&format!("{part}{at}"), &error));
        }
    }
    (Cow::Owned(own), problems)
}

/// Checks `fact` as a shared fact of an owner whose other shared facts
/// are `others`: its subject, its name — no other shared fact, field,
/// relation or fact of its subject has it, but an owner's fact it
/// `replaces`, a shared fact changed — its formula and its description.
/// Parts are of the fact: `name`, `formula.aggregate.list`.
pub(crate) fn shared_fact(
    facts: &Facts,
    fact: &SharedFact,
    others: &[SharedFact],
    replaces: bool,
) -> Result<(), Invalid> {
    if facts.catalog().subject(&fact.subject).is_none() {
        return Err(Invalid::new(
            InvalidCode::UnknownSubject,
            "subject",
            format!("no subject is named `{}`", fact.subject),
        ));
    }
    if is_name(&fact.name) && others.iter().any(|o| o.name == fact.name) {
        return Err(Invalid::new(
            InvalidCode::SharedNameTaken,
            "name",
            format!("a shared fact is named `{}` already", fact.name),
        ));
    }
    bounded(&fact.formula).map_err(|e| e.within("formula"))?;
    let mut facts = facts.clone();
    give_way(&mut facts, others, None);
    if replaces {
        facts.forget_owned(&fact.subject, &fact.name);
    }
    facts
        .define_at(&fact.subject, &fact.name, fact.formula.clone())
        .map_err(|placed| {
            let (at, error) = *placed;
            defined(at.trim_start_matches('.'), &error)
        })?;
    described(fact.description.as_deref())
}

/// What is wrong with a fact's description, if anything.
fn described(description: Option<&str>) -> Result<(), Invalid> {
    match description {
        Some(d) if d.chars().count() > LONGEST_TEXT => Err(Invalid::new(
            InvalidCode::TooLong,
            "description",
            format!("it is longer than {LONGEST_TEXT} characters"),
        )),
        _ => Ok(()),
    }
}

/// Checks `fact` as one an owner declares, whose other facts are `others`
/// and whose shared facts are `shared`: its subject, its name — no field,
/// relation or defined fact of its subject, and no other fact of the
/// owner's or shared fact of its subject has it — its value and its
/// description. Parts are of the fact: `name`, `value.list`,
/// `value.description`.
pub(crate) fn owner_fact(
    facts: &Facts,
    fact: &OwnerFact,
    others: &[OwnerFact],
    shared: &[SharedFact],
) -> Result<(), Invalid> {
    if facts.catalog().subject(&fact.subject).is_none() {
        return Err(Invalid::new(
            InvalidCode::UnknownSubject,
            "subject",
            format!("no subject is named `{}`", fact.subject),
        ));
    }
    let same = |subject: &str, name: &str| subject == fact.subject && name == fact.name;
    let taken = if others.iter().any(|o| same(&o.subject, &o.name)) {
        Some((InvalidCode::FactNameTaken, "another fact of the owner's"))
    } else if shared.iter().any(|s| same(&s.subject, &s.name)) {
        Some((InvalidCode::SharedNameTaken, "a shared fact"))
    } else {
        None
    };
    if let Some((code, taken)) = taken {
        return Err(Invalid::new(
            code,
            "name",
            format!("{taken} is named `{}` already", fact.name),
        ));
    }
    described(fact.value.description.as_deref()).map_err(|e| e.within("value"))?;
    facts
        .clone()
        .define_keyed_at(&fact.subject, &fact.name, fact.value.clone(), true)
        .map_err(|placed| {
            let (at, error) = *placed;
            defined(at.trim_start_matches('.'), &error)
        })
}

/// Checks `saving` — each shared fact it creates or changes, then its rule
/// with the shared facts as they will be — against `facts` and the owner's
/// `shared` facts as they are, the rule saved after `previous` if it is an
/// edit. Says the owner's shared facts once it is saved.
pub(crate) fn saving(
    saving: &Saving,
    facts: &Facts,
    shared: &[SharedFact],
    previous: Option<&Definition>,
    thresholds: Thresholds,
    executor: Option<&dyn ActionExecutor>,
) -> Result<Vec<SharedFact>, Invalid> {
    for (part, list) in [("create", &saving.create), ("update", &saving.update)] {
        if list.len() > MOST_LISTED {
            return Err(Invalid::new(
                InvalidCode::TooMany,
                part,
                format!("a list has {MOST_LISTED} items at most"),
            ));
        }
    }
    let mut after = shared.to_vec();
    for (i, fact) in saving.create.iter().enumerate() {
        shared_fact(facts, fact, &after, false).map_err(|e| e.within(&format!("create[{i}]")))?;
        after.push(fact.clone());
    }
    for (i, fact) in saving.update.iter().enumerate() {
        let at = after
            .iter()
            .position(|s| s.name == fact.name)
            .ok_or_else(|| {
                Invalid::new(
                    InvalidCode::UnknownSharedFact,
                    format!("update[{i}].name"),
                    format!("no shared fact is named `{}`", fact.name),
                )
            })?;
        if after[at].subject != fact.subject {
            return Err(Invalid::new(
                InvalidCode::SubjectChanged,
                format!("update[{i}].subject"),
                format!(
                    "`{}` is a fact of `{}`: a shared fact keeps its subject",
                    fact.name, after[at].subject
                ),
            ));
        }
        let mut others = after.clone();
        others.remove(at);
        shared_fact(facts, fact, &others, true).map_err(|e| e.within(&format!("update[{i}]")))?;
        after[at] = fact.clone();
    }
    // A fact the rule had keeps a shared fact's name only when the shared
    // one came after it, not when this saving makes it.
    let previous = previous.map(|p| {
        let mut kept = p.clone();
        kept.facts
            .retain(|f| !saving.create.iter().any(|c| c.name == f.name));
        kept
    });
    check(
        &saving.definition,
        facts,
        &after,
        Mode::Save(previous.as_ref(), thresholds),
        executor,
    )
    .map_err(|e| e.within("definition"))?;
    Ok(after)
}

fn examine<'a>(
    definition: &Definition,
    facts: &'a Facts,
    shared: &[SharedFact],
    mode: Mode<'_>,
    executor: Option<&dyn ActionExecutor>,
) -> (Reads, Cow<'a, Facts>, Vec<Invalid>) {
    let subject = match facts.catalog().subject(&definition.subject) {
        Some(subject) => subject,
        None => {
            let name = definition.subject.as_str();
            let unknown = Invalid::new(
                InvalidCode::UnknownSubject,
                "subject",
                format!("no subject is named `{name}`"),
            );
            // An empty name names nothing that is not there.
            let unknown = match name {
                "" => unknown,
                _ => unknown.naming(UnlistedKind::Subject, name),
            };
            return (Reads::default(), Cow::Borrowed(facts), vec![unknown]);
        }
    };
    let Some(key) = subject.primary_key() else {
        let unkeyed = format!(
            "`{}` has no primary key the role can read",
            definition.subject
        );
        return (
            Reads::default(),
            Cow::Borrowed(facts),
            vec![Invalid::new(
                InvalidCode::UnkeyedSubject,
                "subject",
                unkeyed,
            )],
        );
    };
    let key = key.len();
    let (own, mut found) = own_facts(definition, facts, shared, mode);
    let mut checker = Checker {
        facts: &own,
        definition,
        executor,
        count: 0,
        reads: Reads::default(),
        problems: Vec::new(),
    };
    checker.report(
        crate::query::time_zone(&definition.time_zone)
            .map(drop)
            .map_err(|e| Invalid::new(InvalidCode::TimeZone, "time_zone", e.to_string())),
    );
    checker.report(trigger(&definition.trigger, key));
    checker.problems.append(&mut found);
    if let Some(condition) = &definition.condition {
        checker.report(
            checker
                .facts
                .check(&definition.subject, condition)
                .map(drop)
                .map_err(|e| expression("condition", &e)),
        );
    }
    checker.report(guards(&definition.guards));

    let mut scope = Scope::default();
    if let Some(ask) = &definition.ask {
        checker.report(text("ask.question", &ask.question));
        let thresholds = mode.thresholds(ask.threshold);
        if !thresholds.contains(ask.threshold) {
            checker.report(Err(Invalid::new(
                InvalidCode::Threshold,
                "ask.threshold",
                format!(
                    "a confidence is from {} to {}",
                    thresholds.least, thresholds.most
                ),
            )));
        }
        for (i, path) in ask.facts.iter().enumerate() {
            let fact = checker.fact(InvalidCode::UnknownFact, &format!("ask.facts[{i}]"), path);
            checker.report(fact);
        }
        for (i, name) in ask.fields.iter().enumerate() {
            if !is_name(name) || ask.fields[..i].contains(name) {
                checker.report(Err(Invalid::new(
                    InvalidCode::FieldName,
                    format!("ask.fields[{i}]"),
                    format!("`{name}` is no field name, or one named twice"),
                )));
            }
        }
        let uses = checker.uses(
            "ask.question",
            &ask.question,
            &Scope::default(),
            Some(&ask.facts),
        );
        checker.report(uses);
        scope.ai_fields.clone_from(&ask.fields);
    }

    if definition.actions.is_empty() && matches!(mode, Mode::Save(..)) {
        checker.report(Err(Invalid::new(
            InvalidCode::NoAction,
            "actions",
            "a rule does something: it has an action",
        )));
    }
    checker.actions("actions", &definition.actions, &scope, 1);
    let (reads, mut problems) = (checker.reads, checker.problems);
    if let Mode::Save(..) = mode {
        // What is too big is said first, and in its place alone.
        let mut big = match serde_json::to_value(definition) {
            Ok(json) => oversized("", &json),
            Err(e) => vec![Invalid::new(InvalidCode::Malformed, "", e.to_string())],
        };
        problems.retain(|p| !big.iter().any(|b| inside(&p.part, &b.part)));
        big.append(&mut problems);
        problems = big;
    }
    (reads, own, problems)
}

/// `list`, at `part`, refused when it has more than [`MOST_LISTED`] items.
fn listed<T>(part: &str, list: &[T]) -> Result<(), Invalid> {
    if list.len() > MOST_LISTED {
        return Err(Invalid::new(
            InvalidCode::TooMany,
            part,
            format!("a list has {MOST_LISTED} items at most"),
        ));
    }
    Ok(())
}

/// Whether `part` is `whole` or a part of it.
fn inside(part: &str, whole: &str) -> bool {
    part.strip_prefix(whole)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['.', '[']))
}

/// Every text of `json`, at `part`, longer than the longest, and every list
/// or object of more items than the most: what a rule saved holds, the
/// input of an operation included.
fn oversized(part: &str, json: &serde_json::Value) -> Vec<Invalid> {
    let at = |key: &str| {
        if part.is_empty() {
            key.to_owned()
        } else {
            format!("{part}.{key}")
        }
    };
    match json {
        serde_json::Value::String(text) if text.chars().count() > LONGEST_TEXT => {
            vec![Invalid::new(
                InvalidCode::TooLong,
                part,
                format!("it is longer than {LONGEST_TEXT} characters"),
            )]
        }
        serde_json::Value::Array(items) if items.len() > MOST_LISTED => vec![Invalid::new(
            InvalidCode::TooMany,
            part,
            format!("a list has {MOST_LISTED} items at most"),
        )],
        serde_json::Value::Object(map) if map.len() > MOST_LISTED => vec![Invalid::new(
            InvalidCode::TooMany,
            part,
            format!("an object has {MOST_LISTED} keys at most"),
        )],
        serde_json::Value::Object(map) if map.keys().any(|k| k.chars().count() > LONGEST_TEXT) => {
            vec![Invalid::new(
                InvalidCode::TooLong,
                part,
                format!("a key of it is longer than {LONGEST_TEXT} characters"),
            )]
        }
        serde_json::Value::Array(items) => items
            .iter()
            .enumerate()
            .flat_map(|(i, item)| oversized(&format!("{part}[{i}]"), item))
            .collect(),
        serde_json::Value::Object(map) => map
            .iter()
            .flat_map(|(key, value)| match value {
                // An action's content is named by its parts, not its kind:
                // `content.body`, not `content.blocks.body`.
                serde_json::Value::Object(content)
                    if key == "content" && map.contains_key("do") && content.len() == 1 =>
                {
                    content
                        .values()
                        .flat_map(|written| oversized(&at(key), written))
                        .collect()
                }
                _ => oversized(&at(key), value),
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether `pointer` is a JSON pointer: empty, the whole document, or
/// starting with `/`.
pub(crate) fn is_pointer(pointer: &str) -> bool {
    pointer.is_empty() || pointer.starts_with('/')
}

fn trigger(trigger: &Trigger, key_columns: usize) -> Result<(), Invalid> {
    match trigger {
        Trigger::Event { types, key } => {
            if types.is_empty() {
                return Err(Invalid::new(
                    InvalidCode::NoEvent,
                    "trigger.types",
                    "an event rule listens to a type",
                ));
            }
            for (i, ty) in types.iter().enumerate() {
                if ty.is_empty() || ty.len() > 255 || !ty.chars().all(|c| matches!(c, '!'..='~')) {
                    return Err(Invalid::new(
                        InvalidCode::EventType,
                        format!("trigger.types[{i}]"),
                        "an event type is printable ASCII, without spaces, of 255 bytes at most",
                    ));
                }
            }
            if key_columns != 1 {
                return Err(Invalid::new(
                    InvalidCode::CompositeKey,
                    "trigger.key",
                    "an event names rows by one value, and the subject's primary key has \
                     several columns",
                ));
            }
            if let EventKey::Body(pointer) = key {
                if !is_pointer(pointer) {
                    return Err(Invalid::new(
                        InvalidCode::Pointer,
                        "trigger.key.body",
                        "a JSON pointer is empty or starts with `/`",
                    ));
                }
            }
        }
        Trigger::Sweep { schedule, .. } => {
            if !schedule.is_valid() {
                return Err(Invalid::new(
                    InvalidCode::Schedule,
                    "trigger.schedule",
                    format!("`{schedule}` is no schedule"),
                ));
            }
        }
        Trigger::Manual => {}
    }
    Ok(())
}

fn guards(guards: &Guards) -> Result<(), Invalid> {
    if guards.cooldown.is_some_and(|c| !c.is_valid()) {
        return Err(Invalid::new(
            InvalidCode::Interval,
            "guards.cooldown",
            "an interval is from 1 second to 10 years",
        ));
    }
    for (part, most) in [
        ("guards.max_per_hour", guards.max_per_hour),
        ("guards.max_per_run", guards.max_per_run),
    ] {
        if most == Some(0) {
            return Err(Invalid::new(
                InvalidCode::Most,
                part,
                "a most is 1 or more: a rule that never fires is inactive",
            ));
        }
    }
    if guards.quiet_hours.is_some_and(|q| !q.is_valid()) {
        return Err(Invalid::new(
            InvalidCode::QuietHours,
            "guards.quiet_hours",
            "quiet hours end at another time than they start",
        ));
    }
    Ok(())
}

fn interval(part: &str, interval: Interval) -> Result<(), Invalid> {
    if interval.is_valid() {
        Ok(())
    } else {
        Err(Invalid::new(
            InvalidCode::Interval,
            part,
            "an interval is from 1 second to 10 years",
        ))
    }
}

fn text(part: &str, text: &str) -> Result<(), Invalid> {
    if text.trim().is_empty() {
        return Err(Invalid::new(InvalidCode::Empty, part, "it is empty"));
    }
    if text.chars().count() > LONGEST_TEXT {
        return Err(Invalid::new(
            InvalidCode::TooLong,
            part,
            format!("it is longer than {LONGEST_TEXT} characters"),
        ));
    }
    Ok(())
}

/// A condition at `part` refused as `error` says: empty, about a fact
/// there is not, or otherwise not a condition.
pub(crate) fn expression(part: &str, error: &ExpressionError) -> Invalid {
    let code = match error.cause() {
        Cause::Empty => InvalidCode::Empty,
        Cause::Path(_) => InvalidCode::UnknownFact,
        _ => InvalidCode::Condition,
    };
    let invalid = Invalid::new(code, part, error.to_string());
    match unknown_path(error) {
        Some(path) => invalid.naming(UnlistedKind::Fact, path),
        None => invalid,
    }
}

/// The path `error` says names no fact, if that is what it says.
fn unknown_path(error: &ExpressionError) -> Option<&str> {
    match error.cause() {
        Cause::Path(
            PathError::Missing { path, .. }
            | PathError::NotARelation { path, .. }
            | PathError::NotAField { path, .. },
        ) => Some(path),
        _ => None,
    }
}

/// A calculated or keyed fact at `part` refused as `error` says.
fn defined(part: &str, error: &DefinitionError) -> Invalid {
    let code = match error {
        DefinitionError::UnknownSubject(_) => InvalidCode::UnknownSubject,
        DefinitionError::InvalidName(_) => InvalidCode::FactName,
        DefinitionError::NameTaken { .. } | DefinitionError::FactTaken { .. } => {
            InvalidCode::FactNameTaken
        }
        DefinitionError::List { .. } => InvalidCode::UnknownList,
        DefinitionError::NotAList(_) => InvalidCode::NotAList,
        DefinitionError::MissingField { .. } => InvalidCode::MissingField,
        DefinitionError::UnexpectedField(_) => InvalidCode::CountField,
        DefinitionError::Fact { .. }
        | DefinitionError::Input { .. }
        | DefinitionError::Field { .. } => InvalidCode::UnknownField,
        DefinitionError::FieldType { .. } => InvalidCode::FieldType,
        DefinitionError::MissingTime(_) => InvalidCode::MissingTime,
        DefinitionError::Window(_) => InvalidCode::Window,
        DefinitionError::TimeType(_) => InvalidCode::TimeType,
        DefinitionError::Filter { error, .. } => {
            return expression(part, error);
        }
        DefinitionError::NotANumber { .. } | DefinitionError::FieldNotANumber { .. } => {
            InvalidCode::NotANumber
        }
        DefinitionError::NotFinite(_) => InvalidCode::Number,
        DefinitionError::NotOwnList(_) => InvalidCode::NotOwnList,
        DefinitionError::NotAColumn { .. } => InvalidCode::NotAColumn,
        DefinitionError::KeyType { .. } => InvalidCode::KeyType,
        DefinitionError::NativeType { .. } | DefinitionError::MomentAsText(_) => {
            InvalidCode::ValueColumnType
        }
    };
    Invalid::new(code, part, error.to_string())
}

/// What checks a rule's actions, and gathers what they read.
struct Checker<'a> {
    facts: &'a Facts,
    definition: &'a Definition,
    executor: Option<&'a dyn ActionExecutor>,
    count: usize,
    reads: Reads,
    problems: Vec<Invalid>,
}

impl Checker<'_> {
    /// Keeps what `checked` found wrong, if anything.
    fn report(&mut self, checked: Result<(), Invalid>) {
        if let Err(problem) = checked {
            self.problems.push(problem);
        }
    }

    /// Checks `path` as a fact of the rule's subject, and reads it: refused
    /// as `code` when it is none.
    fn fact(&mut self, code: InvalidCode, part: &str, path: &str) -> Result<(), Invalid> {
        self.facts
            .query(&self.definition.subject)
            .map_err(|e| Invalid::new(InvalidCode::UnknownSubject, part, e.to_string()))?
            .select(path)
            .map_err(|e| {
                let invalid = Invalid::new(code, part, format!("`{path}`: {e}"));
                match unknown_path(&e) {
                    Some(_) => invalid.naming(UnlistedKind::Fact, path),
                    None => invalid,
                }
            })?;
        self.reads.add(path);
        Ok(())
    }

    /// Checks every `{{…}}` of `text`: a fact, or what `scope` has. In a
    /// question to the AI (`told`), a fact is one of those it is told: no
    /// other leaves the database.
    fn uses(
        &mut self,
        part: &str,
        text: &str,
        scope: &Scope,
        told: Option<&[String]>,
    ) -> Result<(), Invalid> {
        for name in template::names(text) {
            let (name, format) = template::split(&name);
            if is_context(name) {
                if !scope.allows(name) {
                    return Err(Invalid::new(
                        InvalidCode::Placeholder,
                        part,
                        format!(
                            "`{name}` has no value here: the AI condition's fields are \
                             `ai.<field>`, an `ask`'s answer `ai.answer` and a document \
                             `document.name` and `document.url`, in what runs after them"
                        ),
                    ));
                }
            } else {
                self.fact(InvalidCode::Placeholder, part, name)?;
                if told.is_some_and(|told| told.iter().all(|t| t != name)) {
                    return Err(Invalid::new(
                        InvalidCode::UntoldFact,
                        part,
                        format!(
                            "`{name}` is quoted, and is not among the facts the AI is told: \
                             list it, or take it out of the question"
                        ),
                    ));
                }
            }
            if let Some(format) = format {
                self.format(part, name, format)?;
            }
        }
        Ok(())
    }

    /// Checks that `written` is a format, and one that writes what `name`
    /// — a fact, or what was said, which is text — fills a text with.
    fn format(&mut self, part: &str, name: &str, written: &str) -> Result<(), Invalid> {
        let format = Format::named(written).ok_or_else(|| {
            let names: Vec<String> = Format::ALL.iter().map(|f| format!("`{f}`")).collect();
            Invalid::new(
                InvalidCode::UnknownFormat,
                part,
                format!(
                    "`{name} | {written}`: `{written}` is no format; a placeholder's is one of {}",
                    names.join(", ")
                ),
            )
        })?;
        let (ty, day) = if is_context(name) {
            (ValueType::String, false)
        } else {
            self.kind(name)
        };
        if !format.takes(ty) {
            return Err(Invalid::new(
                InvalidCode::FormatType,
                part,
                format!(
                    "`{name}` is a {ty}, and `{format}` writes {}",
                    format.takes_said()
                ),
            ));
        }
        if day && matches!(format, Format::Date | Format::DateTime) {
            self.reads.day(name);
        }
        Ok(())
    }

    /// The type of the fact `path`, one of the rule's subject that checks,
    /// and whether it is a day: a date field, or an owner's keyed date.
    fn kind(&self, path: &str) -> (ValueType, bool) {
        let names: Vec<&str> = path.split('.').collect();
        let resolved = self
            .facts
            .catalog()
            .subject(&self.definition.subject)
            .and_then(|subject| self.facts.resolve_fact(subject, &names, false).ok());
        let Some(resolved) = resolved else {
            return (ValueType::String, false);
        };
        let ty = match resolved.target {
            Target::Field(_) | Target::Keyed(_) => resolved
                .target
                .field()
                .and_then(|f| ValueType::of(f.ty()))
                .unwrap_or(ValueType::String),
            Target::Calculated(c) => c.ty,
            Target::Registered(r) => r.ty,
        };
        let day = resolved
            .target
            .field()
            .is_some_and(|f| *f.ty() == FieldType::Date);
        (ty, day)
    }

    fn actions(&mut self, part: &str, actions: &[Action], scope: &Scope, depth: usize) {
        if depth > DEEPEST && !actions.is_empty() {
            self.report(Err(Invalid::new(
                InvalidCode::TooDeep,
                part,
                format!("actions nest {DEEPEST} deep at most"),
            )));
            return;
        }
        for (i, action) in actions.iter().enumerate() {
            let part = format!("{part}[{i}]");
            self.count += 1;
            if self.count > MOST_ACTIONS {
                self.report(Err(Invalid::new(
                    InvalidCode::TooMany,
                    part,
                    format!("a rule has {MOST_ACTIONS} actions at most"),
                )));
                return;
            }
            let told = match action {
                Action::Ask { facts, .. } => Some(facts.as_slice()),
                _ => None,
            };
            for (field, value) in template::texts(action) {
                let at = format!("{part}.{field}");
                if self.problems.iter().any(|p| p.part == at) {
                    continue;
                }
                let checked = if field == "input" {
                    Ok(())
                } else {
                    text(&at, &value)
                }
                .and_then(|()| self.uses(&at, &value, scope, told));
                self.report(checked);
            }
            let inner = self.action(&part, action, scope);
            self.actions(&format!("{part}.then"), action.then(), &inner, depth + 1);
        }
    }

    /// Checks what is particular to `action`, and says what what runs after
    /// it may use.
    fn action(&mut self, part: &str, action: &Action, scope: &Scope) -> Scope {
        let mut inner = scope.clone();
        match action {
            Action::Send {
                content:
                    Content::Template {
                        name, variables, ..
                    },
                ..
            } => {
                self.report(text(&format!("{part}.content.name"), name));
                for (j, v) in variables.iter().enumerate() {
                    if v.name.trim().is_empty() || variables[..j].iter().any(|w| w.name == v.name) {
                        self.report(Err(Invalid::new(
                            InvalidCode::VariableName,
                            format!("{part}.content.variables[{j}]"),
                            "a variable has a name, and no other has it",
                        )));
                    }
                }
            }
            Action::Execute { operation, input } => {
                let at = format!("{part}.operation");
                let checked = text(&at, operation).and_then(|()| match self.executor {
                    Some(executor) => executor
                        .check(operation, input)
                        .map_err(|why| Invalid::new(InvalidCode::Operation, &at, why)),
                    None => Ok(()),
                });
                self.report(checked);
            }
            Action::Document { kind, .. } => {
                self.report(text(&format!("{part}.kind"), kind));
                inner.document = true;
            }
            Action::Ask { facts: told, .. } => {
                for (j, path) in told.iter().enumerate() {
                    let fact = self.fact(
                        InvalidCode::UnknownFact,
                        &format!("{part}.facts[{j}]"),
                        path,
                    );
                    self.report(fact);
                }
                inner.answer = true;
            }
            Action::FollowUp {
                after,
                recheck,
                then,
            } => {
                self.report(interval(&format!("{part}.after"), *after));
                if let Some(recheck) = recheck {
                    self.report(
                        self.facts
                            .check(&self.definition.subject, recheck)
                            .map(drop)
                            .map_err(|e| expression(&format!("{part}.recheck"), &e)),
                    );
                }
                if then.is_empty() {
                    self.report(Err(Invalid::new(
                        InvalidCode::NoFollowUpAction,
                        format!("{part}.then"),
                        "a follow-up does something",
                    )));
                }
            }
            Action::Approval { expires, then, .. } => {
                self.report(interval(&format!("{part}.expires"), *expires));
                if then.is_empty() {
                    self.report(Err(Invalid::new(
                        InvalidCode::NoApprovedAction,
                        format!("{part}.then"),
                        "an approval approves something",
                    )));
                }
            }
            Action::Notify { content, .. } => self.content(part, &content.content()),
            Action::Send { content, .. } => self.content(part, content),
        }
        inner
    }

    /// Checks the blocks of `content`, when it is written as blocks.
    fn content(&mut self, part: &str, content: &Content) {
        let Content::Blocks { body, .. } = content else {
            return;
        };
        let body_at = format!("{part}.content.body");
        if body.is_empty() {
            self.report(Err(Invalid::new(
                InvalidCode::NoBlocks,
                &body_at,
                "a message written as blocks has one at least",
            )));
        }
        self.report(listed(&body_at, body));
        for (i, block) in body.iter().enumerate() {
            let at = format!("{part}.content.body[{i}]");
            match block {
                Block::Table { rows } if rows.is_empty() => {
                    self.report(Err(Invalid::new(
                        InvalidCode::NoBlocks,
                        format!("{at}.rows"),
                        "a table has a row at least",
                    )));
                }
                Block::Table { rows } => self.report(listed(&format!("{at}.rows"), rows)),
                // A link that starts with a `{{…}}` is checked once filled.
                Block::Button { url, .. }
                    if !url.trim_start().starts_with("{{") && !template::is_link(url) =>
                {
                    let at = format!("{at}.url");
                    if !self.problems.iter().any(|p| p.part == at) {
                        self.report(Err(Invalid::new(
                            InvalidCode::Link,
                            &at,
                            "a button's link is `https://`, `http://` or `mailto:`",
                        )));
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::sample;
    use crate::engine::Saving;
    use crate::engine::{AiCondition, Channel, Interval, NoticeContent, Row, Variable};
    use serde_json::json;

    fn facts() -> Facts {
        Facts::new(sample())
    }

    fn notify(text: &str) -> Action {
        Action::notify("sales", text, "-")
    }

    fn rule() -> Definition {
        Definition::new(
            "orders",
            Trigger::Event {
                types: vec!["order.placed.v1".into()],
                key: EventKey::Body("/id".into()),
            },
        )
        .condition("total > 100.0")
    }

    fn part(definition: &Definition) -> String {
        check(definition, &facts(), &[], Mode::Run, None)
            .map(|(reads, _)| reads)
            .unwrap_err()
            .part()
            .to_owned()
    }

    #[test]
    fn a_rule_reads_the_facts_its_text_and_questions_use() {
        let definition = rule()
            .ask(
                AiCondition::new(
                    "Is {{customer.name}} new?",
                    ["customer.vip", "customer.name"],
                    0.7,
                )
                .extract(["why"]),
            )
            .action(notify(
                "{{status}} order of {{customer.name}}, because {{ai.why}}",
            ));
        let (reads, _) = check(&definition, &facts(), &[], Mode::Run, None).unwrap();
        assert_eq!(reads.paths, ["customer.vip", "customer.name", "status"]);
    }

    #[test]
    fn what_an_action_says_is_used_only_after_it() {
        let document = rule().action(Action::Document {
            kind: "invoice".into(),
            then: vec![Action::Ask {
                question: "Summarise {{document.name}}".into(),
                facts: vec![],
                then: vec![notify("{{ai.answer}} {{document.url}}")],
            }],
        });
        assert!(check(&document, &facts(), &[], Mode::Run, None).is_ok());
        assert_eq!(
            part(&rule().action(notify("{{document.url}}"))),
            "actions[0].content.subject"
        );
        assert_eq!(
            part(&rule().action(notify("{{ai.answer}}"))),
            "actions[0].content.subject"
        );
        assert_eq!(
            part(&rule().action(notify("{{ai.why}}"))),
            "actions[0].content.subject"
        );
    }

    #[test]
    fn a_rule_is_refused_naming_its_part() {
        let save = Mode::Save(None, Thresholds::ANY);
        let nothing = check(&rule(), &facts(), &[], save, None).unwrap_err();
        assert_eq!(nothing.part(), "actions");
        assert!(check(&rule(), &facts(), &[], Mode::Run, None).is_ok());
        let valid = rule().action(notify("hi"));
        let mut unknown = valid.clone();
        unknown.subject = "planets".into();
        assert_eq!(part(&unknown), "subject");
        assert_eq!(
            part(&valid.clone().condition("colour == 'red'")),
            "condition"
        );
        assert_eq!(part(&valid.clone().time_zone("UTC+6")), "time_zone");
        assert_eq!(
            part(&valid.clone().guards(Guards::default().max_per_run(0))),
            "guards.max_per_run"
        );
        assert_eq!(
            part(
                &valid
                    .clone()
                    .guards(Guards::default().cooldown(Interval::days(0)))
            ),
            "guards.cooldown"
        );
        let unsure = valid
            .clone()
            .ask(AiCondition::new("Sure?", Vec::<String>::new(), 1.5));
        assert_eq!(part(&unsure), "ask.threshold");
        let mut untyped = valid.clone();
        untyped.trigger = Trigger::Event {
            types: vec!["order placed".into()],
            key: EventKey::Subject,
        };
        assert_eq!(part(&untyped), "trigger.types[0]");
        let mut pointer = valid.clone();
        pointer.trigger = Trigger::Event {
            types: vec!["order.placed.v1".into()],
            key: EventKey::Body("id".into()),
        };
        assert_eq!(part(&pointer), "trigger.key.body");
        let twice = valid.clone().action(Action::Send {
            channel: Channel::WhatsApp,
            to: "{{customer.name}}".into(),
            content: Content::Template {
                name: "hello".into(),
                language: None,
                variables: vec![Variable::new("1", "a"), Variable::new("1", "b")],
            },
        });
        assert_eq!(part(&twice), "actions[1].content.variables[1]");
        let empty = valid.clone().action(Action::FollowUp {
            after: Interval::days(1),
            recheck: Some("status == 'paid'".into()),
            then: vec![],
        });
        assert_eq!(part(&empty), "actions[1].then");
        let recheck = valid.clone().action(Action::FollowUp {
            after: Interval::days(1),
            recheck: Some("status == 'lost'".into()),
            then: vec![notify("x")],
        });
        assert_eq!(part(&recheck), "actions[1].recheck");
        let mut deep = notify("deep");
        for _ in 0..DEEPEST {
            deep = Action::Ask {
                question: "?".into(),
                facts: vec![],
                then: vec![deep],
            };
        }
        assert_eq!(
            part(&rule().action(deep)),
            "actions[0].then[0].then[0].then[0].then"
        );
    }

    /// The part and the code of what is wrong first with `definition`,
    /// checked to be saved.
    fn refused(definition: &Definition) -> (String, InvalidCode) {
        let invalid = check(
            definition,
            &facts(),
            &[],
            Mode::Save(None, Thresholds::ANY),
            None,
        )
        .unwrap_err();
        (invalid.part().to_owned(), invalid.code())
    }

    #[test]
    fn a_threshold_is_saved_within_the_applications_range_and_runs_within_0_and_1() {
        let narrowed = Thresholds::within(0.5..=0.99);
        let catalogue = facts();
        let asking = |threshold| {
            rule()
                .ask(AiCondition::new("Sure?", Vec::<String>::new(), threshold))
                .action(notify("hi"))
        };
        for (threshold, saved) in [
            (0.49, false),
            (0.5, true),
            (0.99, true),
            (1.0, false),
            (f64::NAN, false),
        ] {
            let checked = check(
                &asking(threshold),
                &catalogue,
                &[],
                Mode::Save(None, narrowed),
                None,
            );
            match checked {
                Ok(_) => assert!(saved, "{threshold}"),
                Err(refused) => {
                    assert!(!saved, "{threshold}");
                    assert_eq!(
                        (refused.part(), refused.code()),
                        ("ask.threshold", InvalidCode::Threshold)
                    );
                    assert_eq!(refused.reason(), "a confidence is from 0.5 to 0.99");
                }
            }
        }
        // Saved before the range was narrowed, it still runs, and is saved
        // again as long as it keeps that threshold.
        assert!(check(&asking(0.3), &catalogue, &[], Mode::Run, None).is_ok());
        let before = asking(0.3);
        assert!(check(
            &asking(0.3),
            &catalogue,
            &[],
            Mode::Save(Some(&before), narrowed),
            None
        )
        .is_ok());
        assert!(check(
            &asking(0.4),
            &catalogue,
            &[],
            Mode::Save(Some(&before), narrowed),
            None
        )
        .is_err());
        assert!(check(&asking(1.5), &catalogue, &[], Mode::Run, None).is_err());
    }

    #[test]
    #[should_panic(expected = "within 0 and 1, and not empty")]
    fn an_empty_threshold_range_is_none() {
        let _ = Thresholds::within(0.9..=0.5);
    }

    #[tokio::test]
    #[should_panic(expected = "within 0 and 1, and not empty")]
    async fn an_engine_is_not_built_with_thresholds_beyond_1() {
        let pool = sqlx::PgPool::connect_lazy("postgres://localhost/none").unwrap();
        let _ = super::super::Engine::builder(pool, facts()).thresholds(0.5..=1.5);
    }

    #[test]
    fn a_placeholder_asks_a_format_of_a_value_it_writes() {
        let formatted = rule()
            .ask(AiCondition::new(
                "Is {{ total | money }} a lot?",
                ["total"],
                0.7,
            ))
            .action(notify(
                "{{total|number}} {{total | percent}} {{placed_at | datetime}} \
                 {{customer.birthday | date}} {{customer.birthday | datetime}} {{placed_at | date}}",
            ));
        let (reads, _) = check(&formatted, &facts(), &[], Mode::Run, None).unwrap();
        assert_eq!(
            reads.paths,
            ["total", "placed_at", "customer.birthday"],
            "a fact is read as any other"
        );
        assert_eq!(reads.days, ["customer.birthday"], "a date field is a day");
        assert_eq!(template::split(" a.b | money "), ("a.b", Some("money")));
        assert_eq!(template::split("a.b"), ("a.b", None));

        let at = |text: &str| refused(&rule().action(notify(text)));
        let title = "actions[0].content.subject".to_owned();
        for unknown in [
            "{{total | currency}}",
            "{{total |}}",
            "{{total | money | number}}",
            "{{total | Money}}",
        ] {
            assert_eq!(
                at(unknown),
                (title.clone(), InvalidCode::UnknownFormat),
                "{unknown}"
            );
        }
        for mistyped in [
            "{{status | money}}",
            "{{customer.name | number}}",
            "{{customer.vip | percent}}",
            "{{total | date}}",
            "{{customer.name | datetime}}",
        ] {
            assert_eq!(
                at(mistyped),
                (title.clone(), InvalidCode::FormatType),
                "{mistyped}"
            );
        }
        assert_eq!(
            refused(
                &rule()
                    .ask(AiCondition::new("?", ["status"], 0.7).extract(["why"]))
                    .action(notify("{{ai.why | money}}"))
            ),
            (title.clone(), InvalidCode::FormatType),
            "what the AI said is text"
        );
        assert_eq!(
            at("{{nothing | money}}"),
            (title.clone(), InvalidCode::Placeholder),
            "the fact is checked before its format"
        );
        assert_eq!(
            refused(
                &rule()
                    .ask(AiCondition::new("{{total | money}}?", ["status"], 0.7))
                    .action(notify("x"))
            ),
            ("ask.question".to_owned(), InvalidCode::UntoldFact)
        );
    }

    #[test]
    fn a_message_of_blocks_has_blocks_rows_and_links_and_a_notice_a_title() {
        let blocks = |body: Vec<Block>| Content::Blocks {
            subject: Some("Order {{id}}".into()),
            body,
        };
        let send = |content: Content| {
            rule().action(Action::Send {
                channel: Channel::Email,
                to: "a@b.c".into(),
                content,
            })
        };
        let notice = |content: NoticeContent| {
            rule().action(Action::Notify {
                audience: "sales".into(),
                content,
            })
        };
        let fine = blocks(vec![
            Block::Heading {
                text: "{{total | money}}".into(),
            },
            Block::Table {
                rows: vec![Row::new("Status", "{{status}}")],
            },
            Block::Button {
                label: "Open".into(),
                url: "{{status}}".into(),
            },
            Block::Button {
                label: "Write".into(),
                url: "mailto:sales@example.com".into(),
            },
        ]);
        let (reads, _) = check(&send(fine.clone()), &facts(), &[], Mode::Run, None).unwrap();
        assert_eq!(reads.paths, ["id", "total", "status"]);
        let Content::Blocks { body, .. } = fine else {
            unreachable!()
        };
        let notice_of = |subject: &str| {
            notice(NoticeContent::Blocks {
                subject: subject.into(),
                body: body.clone(),
            })
        };
        assert!(check(&notice_of("Order {{id}}"), &facts(), &[], Mode::Run, None).is_ok());

        let refused = |definition: &Definition| {
            let error = check(definition, &facts(), &[], Mode::Run, None).unwrap_err();
            (error.part().to_owned(), error.code())
        };
        let at = |part: &str, code| (part.to_owned(), code);
        assert_eq!(
            refused(&send(blocks(vec![]))),
            at("actions[0].content.body", InvalidCode::NoBlocks)
        );
        assert_eq!(
            refused(&send(blocks(vec![Block::Table { rows: vec![] }]))),
            at("actions[0].content.body[0].rows", InvalidCode::NoBlocks)
        );
        assert_eq!(
            refused(&send(blocks(vec![Block::Button {
                label: "Run".into(),
                url: "javascript:alert(1)".into(),
            }]))),
            at("actions[0].content.body[0].url", InvalidCode::Link)
        );
        assert_eq!(
            refused(&send(blocks(vec![Block::Paragraph {
                text: "{{nothing}}".into(),
            }]))),
            at("actions[0].content.body[0].text", InvalidCode::Placeholder)
        );
        assert_eq!(
            refused(&send(blocks(vec![Block::Table {
                rows: vec![Row::new("Total", " ")],
            }]))),
            at(
                "actions[0].content.body[0].rows[0].value",
                InvalidCode::Empty
            )
        );
        assert_eq!(
            refused(&notice_of(" ")),
            at("actions[0].content.subject", InvalidCode::Empty)
        );
        let heading = Block::Heading { text: "a".into() };
        assert_eq!(
            refused(&send(blocks(vec![heading; MOST_LISTED + 1]))),
            at("actions[0].content.body", InvalidCode::TooMany)
        );
        let row = Row::new("a", "b");
        assert_eq!(
            refused(&send(blocks(vec![Block::Table {
                rows: vec![row; MOST_LISTED + 1],
            }]))),
            at("actions[0].content.body[0].rows", InvalidCode::TooMany)
        );
    }

    #[test]
    fn a_refusal_has_a_code_whatever_its_reason_says() {
        let valid = rule().action(notify("hi"));
        let said = |definition: &Definition, part: &str, code: InvalidCode| {
            assert_eq!(refused(definition), (part.to_owned(), code));
        };
        said(&rule(), "actions", InvalidCode::NoAction);
        let mut unknown = valid.clone();
        unknown.subject = "planets".into();
        said(&unknown, "subject", InvalidCode::UnknownSubject);
        said(
            &valid.clone().condition("colour == 'red'"),
            "condition",
            InvalidCode::UnknownFact,
        );
        said(
            &valid.clone().condition("total > 'many'"),
            "condition",
            InvalidCode::Condition,
        );
        said(
            &valid.clone().condition(" "),
            "condition",
            InvalidCode::Empty,
        );
        said(
            &valid.clone().time_zone("UTC+6"),
            "time_zone",
            InvalidCode::TimeZone,
        );
        said(
            &valid.clone().guards(Guards::default().max_per_hour(0)),
            "guards.max_per_hour",
            InvalidCode::Most,
        );
        said(
            &valid
                .clone()
                .ask(AiCondition::new("Sure?", Vec::<String>::new(), 1.5)),
            "ask.threshold",
            InvalidCode::Threshold,
        );
        said(
            &valid.clone().action(notify("{{ai.why}}")),
            "actions[1].content.subject",
            InvalidCode::Placeholder,
        );
        said(
            &valid.clone().action(notify(" ")),
            "actions[1].content.subject",
            InvalidCode::Empty,
        );
        let mut many = valid.clone();
        many.trigger = Trigger::Event {
            types: vec![],
            key: EventKey::Subject,
        };
        said(&many, "trigger.types", InvalidCode::NoEvent);
    }

    #[test]
    fn every_code_is_listed_once() {
        use ts_rs::TS;
        let decl = InvalidCode::decl(&ts_rs::Config::new());
        let declared: Vec<&str> = decl.split('"').skip(1).step_by(2).collect();
        let listed: Vec<String> = InvalidCode::ALL
            .iter()
            .map(|c| {
                serde_json::to_value(c)
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(listed, declared);
    }

    #[test]
    fn every_unlisted_kind_is_listed_once() {
        use ts_rs::TS;
        let decl = UnlistedKind::decl(&ts_rs::Config::new());
        let declared: Vec<&str> = decl.split('"').skip(1).step_by(2).collect();
        let listed: Vec<serde_json::Value> = UnlistedKind::ALL
            .iter()
            .map(|k| serde_json::to_value(k).unwrap())
            .collect();
        assert_eq!(listed, declared);
    }

    #[test]
    fn a_save_refused_for_what_is_not_there_names_it() {
        let unlisted = |definition: &Definition| {
            check(definition, &Facts::new(sample()), &[], Mode::Run, None)
                .unwrap_err()
                .unlisted()
                .cloned()
        };
        let valid = rule().action(notify("hi"));
        assert_eq!(
            unlisted(&valid.clone().condition("colour == 'red'")),
            Some(Unlisted::new(UnlistedKind::Fact, "colour"))
        );
        assert_eq!(
            unlisted(&Definition::new("planets", Trigger::Manual).action(notify("hi"))),
            Some(Unlisted::new(UnlistedKind::Subject, "planets"))
        );
        let refused = check(
            &valid.clone().condition("colour == 'red'"),
            &Facts::new(sample()),
            &[],
            Mode::Run,
            None,
        )
        .unwrap_err();
        assert_eq!(
            serde_json::to_value(&refused).unwrap()["unlisted"],
            serde_json::json!({"kind": "fact", "name": "colour"})
        );
        // An empty subject or path, or a path through a list, names nothing
        // absent.
        assert_eq!(
            unlisted(&Definition::new("", Trigger::Manual).action(notify("hi"))),
            None
        );
        assert_eq!(
            unlisted(&valid.clone().condition("customer..name == 'x'")),
            None
        );
        assert_eq!(
            unlisted(&valid.condition("customer.orders_by_customer.total > 1.0")),
            None
        );
    }

    #[test]
    fn every_text_and_list_of_a_rule_saved_is_bounded() {
        let valid = rule().action(notify("hi"));
        let long = "x".repeat(LONGEST_TEXT + 1);
        assert_eq!(
            refused(&valid.clone().condition(format!("status == '{long}'"))),
            ("condition".to_owned(), InvalidCode::TooLong)
        );
        assert_eq!(
            refused(&valid.clone().time_zone(long.clone())),
            ("time_zone".to_owned(), InvalidCode::TooLong)
        );
        let mut types = valid.clone();
        types.trigger = Trigger::Event {
            types: (0..=MOST_LISTED).map(|i| format!("order.{i}.v1")).collect(),
            key: EventKey::Body("/id".into()),
        };
        assert_eq!(
            refused(&types),
            ("trigger.types".to_owned(), InvalidCode::TooMany)
        );
        let blocks = |body: Vec<Block>| {
            valid.clone().action(Action::Send {
                channel: Channel::Email,
                to: "a@b.c".into(),
                content: Content::Blocks {
                    subject: Some(long.clone()),
                    body,
                },
            })
        };
        let heading = Block::Heading { text: "a".into() };
        let said = |definition: &Definition| {
            problems(
                definition,
                &facts(),
                &[],
                Mode::Save(None, Thresholds::ANY),
                None,
            )
            .1
            .into_iter()
            .map(|p| (p.part().to_owned(), p.code()))
            .collect::<Vec<_>>()
        };
        assert_eq!(
            said(&blocks(vec![heading; MOST_LISTED + 1])),
            [
                ("actions[1].content.body".to_owned(), InvalidCode::TooMany),
                (
                    "actions[1].content.subject".to_owned(),
                    InvalidCode::TooLong
                ),
            ]
        );
        let input = |keys: usize, text: &str| {
            let map: serde_json::Map<String, serde_json::Value> =
                (0..keys).map(|i| (format!("k{i}"), text.into())).collect();
            valid.clone().action(Action::Execute {
                operation: "hold".into(),
                input: serde_json::json!({ "nested": [map] }),
            })
        };
        assert!(check(
            &input(MOST_LISTED, &"x".repeat(LONGEST_TEXT)),
            &facts(),
            &[],
            Mode::Save(None, Thresholds::ANY),
            None
        )
        .is_ok());
        assert_eq!(
            refused(&input(MOST_LISTED + 1, "x")),
            (
                "actions[1].input.nested[0]".to_owned(),
                InvalidCode::TooMany
            )
        );
        assert_eq!(
            refused(&input(1, &long)),
            (
                "actions[1].input.nested[0].k0".to_owned(),
                InvalidCode::TooLong
            )
        );
        let mut key = serde_json::Map::new();
        key.insert(long.clone(), "x".into());
        let keyed = valid.clone().action(Action::Execute {
            operation: "hold".into(),
            input: key.into(),
        });
        assert_eq!(
            refused(&keyed),
            ("actions[1].input".to_owned(), InvalidCode::TooLong)
        );
        // A rule read to run is not refused what it was saved with.
        assert!(check(&input(1, &long), &facts(), &[], Mode::Run, None).is_ok());
    }

    #[test]
    fn an_operation_the_executor_does_not_know_is_refused() {
        struct Known;
        #[async_trait::async_trait]
        impl ActionExecutor for Known {
            async fn execute(
                &self,
                _: &super::super::Execution,
            ) -> Result<serde_json::Value, super::super::Failure> {
                Ok(json!(null))
            }
            fn check(&self, operation: &str, _: &serde_json::Value) -> Result<(), String> {
                (operation == "ship")
                    .then_some(())
                    .ok_or_else(|| "unknown".to_owned())
            }
        }
        let write = |operation: &str| {
            rule().action(Action::Execute {
                operation: operation.into(),
                input: json!({"order": "{{id}}", "note": ["{{customer.name}}"]}),
            })
        };
        let (reads, _) = check(&write("ship"), &facts(), &[], Mode::Run, Some(&Known)).unwrap();
        assert_eq!(reads.paths, ["customer.name", "id"]);
        let refused = check(&write("sink"), &facts(), &[], Mode::Run, Some(&Known)).unwrap_err();
        assert_eq!(
            (refused.part(), refused.reason()),
            ("actions[0].operation", "unknown")
        );
        assert_eq!(
            part(&write("{{status}}").action(notify("{{nothing}}"))),
            "actions[1].content.subject"
        );
    }

    #[test]
    fn a_rules_own_calculated_fact_is_a_fact_of_its_subject_for_it_alone() {
        use crate::engine::CalculatedFact;
        use crate::{Aggregation, Formula, Window};
        let paid = Aggregation::count("orders_by_customer")
            .filter("status == 'paid'")
            .within(Window::Days(30))
            .by("placed_at");
        let spent = Aggregation::sum("orders_by_customer", "total");
        let definition = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new("paid_30d", paid.clone().into()))
            .fact(CalculatedFact::new(
                "average",
                Formula::from(spent) / Formula::from(paid),
            ))
            .condition("paid_30d >= 3 && average > 100.0")
            .action(notify("{{name}} paid {{paid_30d}} orders"));
        let facts = facts();
        let (reads, own) = check(&definition, &facts, &[], Mode::Run, None).unwrap();
        assert_eq!(reads.paths, ["name", "paid_30d"]);
        assert!(own.defined("customers", "paid_30d").is_some());
        assert!(facts.defined("customers", "paid_30d").is_none());

        let wrong = |fact: CalculatedFact| {
            let definition = Definition::new("customers", Trigger::Manual)
                .fact(fact)
                .action(notify("x"));
            let error = check(&definition, &facts, &[], Mode::Run, None).unwrap_err();
            (error.part().to_owned(), error.reason().to_owned())
        };
        let count = || Formula::from(Aggregation::count("orders_by_customer"));
        assert_eq!(
            wrong(CalculatedFact::new("name", count())).0,
            "facts[0].name"
        );
        assert_eq!(wrong(CalculatedFact::new("2x", count())).0, "facts[0].name");
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                Aggregation::count("purchases").into()
            ))
            .0,
            "facts[0].formula.aggregate.list"
        );
        let (part, reason) = wrong(CalculatedFact::new(
            "x",
            count() / Formula::from(Aggregation::sum("orders_by_customer", "status")),
        ));
        assert_eq!(part, "facts[0].formula.divide[1].aggregate.field");
        assert_eq!(reason, "sum does not take `status`, a string");
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                (count()
                    + Formula::from(
                        Aggregation::last("orders_by_customer", "status").by("placed_at")
                    ))
                    * 2.0
            ))
            .0,
            "facts[0].formula.multiply[0].add[1].aggregate"
        );
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                Aggregation::count("orders_by_customer")
                    .within(Window::Days(1))
                    .into()
            ))
            .0,
            "facts[0].formula.aggregate.time"
        );
        assert_eq!(
            wrong(CalculatedFact::new(
                "x",
                Aggregation::count("orders_by_customer")
                    .filter("total > 'x'")
                    .into()
            ))
            .0,
            "facts[0].formula.aggregate.filter"
        );
        assert_eq!(
            wrong(CalculatedFact::new("x", count() + f64::INFINITY)).0,
            "facts[0].formula.add[1].number"
        );
        let mut long = count();
        for _ in 0..MOST_TERMS {
            long = long + 1.0;
        }
        assert_eq!(wrong(CalculatedFact::new("x", long)).0, "facts[0].formula");

        let twice = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new("n", count()))
            .fact(CalculatedFact::new("n", count()))
            .action(notify("x"));
        assert_eq!(
            check(&twice, &facts, &[], Mode::Run, None)
                .unwrap_err()
                .part(),
            "facts[1].name"
        );
        let mut many = Definition::new("customers", Trigger::Manual).action(notify("x"));
        for i in 0..=MOST_FACTS {
            many = many.fact(CalculatedFact::new(format!("n{i}"), count()));
        }
        assert_eq!(
            check(&many, &facts, &[], Mode::Run, None)
                .unwrap_err()
                .part(),
            "facts"
        );
        // A fact that does not check is no fact: the condition naming it is
        // refused too.
        let broken = Definition::new("customers", Trigger::Manual)
            .fact(CalculatedFact::new(
                "x",
                Aggregation::count("purchases").into(),
            ))
            .condition("x > 0")
            .action(notify("x"));
        let parts: Vec<String> = problems(&broken, &facts, &[], Mode::Run, None)
            .1
            .iter()
            .map(|p| p.part().to_owned())
            .collect();
        assert_eq!(parts, ["facts[0].formula.aggregate.list", "condition"]);
    }

    #[test]
    fn a_rules_own_fact_of_its_rows_columns_is_checked_naming_the_part() {
        use crate::engine::CalculatedFact;
        use crate::Formula;
        let facts = facts();
        let rule = |formula: Formula, condition: &str| {
            Definition::new("orders", Trigger::Manual)
                .fact(CalculatedFact::new("difference", formula))
                .condition(condition)
                .action(notify("{{difference}}"))
        };
        let total = || Formula::field("total");
        let fine = rule(
            total() - Formula::field("customer_id"),
            "difference > 500.0",
        );
        let (reads, own) = check(&fine, &facts, &[], Mode::Run, None).unwrap();
        assert_eq!(reads.paths, ["difference"]);
        assert_eq!(
            own.defined("orders", "difference"),
            Some(crate::ValueType::Double)
        );

        let refused = |formula: Formula| {
            let error = check(
                &rule(formula, "difference > 0.0"),
                &facts,
                &[],
                Mode::Run,
                None,
            )
            .unwrap_err();
            (
                error.part().to_owned(),
                error.code(),
                error.reason().to_owned(),
            )
        };
        assert_eq!(
            refused(total() - Formula::field("totl")),
            (
                "facts[0].formula.subtract[1].field".to_owned(),
                InvalidCode::UnknownField,
                "the field `totl` of the row: `totl`: `orders` has no field or relation `totl`"
                    .to_owned()
            )
        );
        assert_eq!(
            refused(total() - Formula::field("status")),
            (
                "facts[0].formula.subtract[1].field".to_owned(),
                InvalidCode::NotANumber,
                "arithmetic takes numbers, and the field `status` is a string".to_owned()
            )
        );
        assert_eq!(
            refused(total() - Formula::field("customer.district_id")).0,
            "facts[0].formula.subtract[1].field"
        );
        // A field alone is its type: a condition comparing it to a number
        // is refused there.
        let text = refused(Formula::field("status"));
        assert_eq!(
            (text.0.as_str(), text.1),
            ("condition", InvalidCode::Condition)
        );
        assert_eq!(
            refused(total() + Formula::field("x".repeat(LONGEST_TEXT + 1))).1,
            InvalidCode::TooLong
        );
    }

    fn spent() -> SharedFact {
        SharedFact::new(
            "customers",
            "spent",
            crate::Aggregation::sum("orders_by_customer", "total").into(),
        )
    }

    fn own_count(name: &str) -> crate::engine::CalculatedFact {
        crate::engine::CalculatedFact::new(
            name,
            crate::Aggregation::count("orders_by_customer").into(),
        )
    }

    #[test]
    fn a_rule_names_its_owners_shared_facts_as_any_fact() {
        let facts = facts();
        let shared = [spent()];
        let rule = Definition::new("orders", Trigger::Manual)
            .condition("customer.spent > 100.0")
            .action(notify("{{customer.spent}}"));
        let (reads, _) = check(
            &rule,
            &facts,
            &shared,
            Mode::Save(None, Thresholds::ANY),
            None,
        )
        .unwrap();
        assert_eq!(reads.paths, ["customer.spent"]);
        assert_eq!(
            check(&rule, &facts, &[], Mode::Save(None, Thresholds::ANY), None)
                .unwrap_err()
                .part(),
            "condition"
        );
        // A shared fact that no longer checks is none.
        let broken = [SharedFact::new(
            "customers",
            "spent",
            crate::Aggregation::sum("purchases", "total").into(),
        )];
        assert_eq!(
            check(&rule, &facts, &broken, Mode::Run, None)
                .unwrap_err()
                .part(),
            "condition"
        );
    }

    #[test]
    fn a_fact_of_the_rules_own_takes_the_place_of_a_shared_fact_of_its_name() {
        let facts = facts();
        let shared = [spent()];
        let rule = Definition::new("customers", Trigger::Manual)
            .fact(own_count("spent"))
            .condition("spent == 1")
            .action(notify("x"));
        // Read to run, its own is the one read: a count, an int.
        let (_, own) = check(&rule, &facts, &shared, Mode::Run, None).unwrap();
        assert_eq!(
            own.defined("customers", "spent"),
            Some(crate::ValueType::Int)
        );
        // Saved, a fact of its own does not take a shared fact's name…
        let refused = check(
            &rule,
            &facts,
            &shared,
            Mode::Save(None, Thresholds::ANY),
            None,
        )
        .unwrap_err();
        assert_eq!(refused.part(), "facts[0].name");
        assert!(refused.reason().contains("a shared fact is named `spent`"));
        // …unless the version it follows had it, before the shared one came.
        assert!(check(
            &rule,
            &facts,
            &shared,
            Mode::Save(Some(&rule), Thresholds::ANY),
            None
        )
        .is_ok());
        let renamed = Definition::new("customers", Trigger::Manual)
            .fact(own_count("orders"))
            .action(notify("x"));
        assert!(check(
            &rule,
            &facts,
            &shared,
            Mode::Save(Some(&renamed), Thresholds::ANY),
            None
        )
        .is_err());
        // Nor the name of a field or of another fact of the subject.
        let field = rule.clone().fact(own_count("name"));
        let refused =
            check(&field, &facts, &[], Mode::Save(None, Thresholds::ANY), None).unwrap_err();
        assert_eq!(
            (refused.part(), refused.reason()),
            (
                "facts[1].name",
                "`customers` has a field or relation named `name` already"
            )
        );
        let twice = rule.clone().fact(own_count("spent"));
        let refused =
            check(&twice, &facts, &[], Mode::Save(None, Thresholds::ANY), None).unwrap_err();
        assert_eq!(
            (refused.part(), refused.reason()),
            (
                "facts[1].name",
                "`customers` has a fact named `spent` already"
            )
        );
    }

    #[test]
    fn a_shared_fact_is_checked_against_the_catalogue_and_the_other_shared_facts() {
        let facts = facts();
        let refused = |fact: SharedFact, others: &[SharedFact]| {
            let invalid = shared_fact(&facts, &fact, others, false).unwrap_err();
            (invalid.part().to_owned(), invalid.reason().to_owned())
        };
        assert!(shared_fact(&facts, &spent(), &[], false).is_ok());
        let on = |subject: &str, name: &str| {
            SharedFact::new(
                subject,
                name,
                crate::Aggregation::count("orders_by_customer").into(),
            )
        };
        assert_eq!(
            refused(spent(), &[on("districts", "spent")]),
            (
                "name".into(),
                "a shared fact is named `spent` already".into()
            )
        );
        assert_eq!(
            refused(on("customers", "name"), &[]),
            (
                "name".into(),
                "`customers` has a field or relation named `name` already".into()
            )
        );
        assert_eq!(refused(on("customers", "Spent 30d"), &[]).0, "name");
        assert_eq!(refused(on("planets", "x"), &[]).0, "subject");
        assert_eq!(
            refused(on("districts", "x"), &[]).0,
            "formula.aggregate.list"
        );
        let mut long = spent();
        long.description = Some("x".repeat(LONGEST_TEXT + 1));
        assert_eq!(refused(long, &[]).0, "description");
        let mut app = facts.clone();
        app.define(
            "customers",
            "orders",
            crate::Aggregation::count("orders_by_customer").into(),
        )
        .unwrap();
        let invalid = shared_fact(&app, &on("customers", "orders"), &[], false).unwrap_err();
        assert_eq!(invalid.part(), "name");
    }

    #[test]
    fn what_an_editor_saves_is_checked_whole_each_part_where_it_is() {
        let facts = facts();
        let shared = vec![spent()];
        let rule = Definition::new("customers", Trigger::Manual)
            .condition("spent > 10.0 && orders_7d > 1")
            .action(notify("x"));
        let week = crate::Aggregation::count("orders_by_customer")
            .within(crate::Window::Days(7))
            .by("placed_at");
        let made = SharedFact::new("customers", "orders_7d", week.clone().into());
        let saving = Saving::new(rule.clone()).create(made.clone());
        let after = super::saving(&saving, &facts, &shared, None, Thresholds::ANY, None).unwrap();
        assert_eq!(after, [spent(), made.clone()]);
        // Without it, the rule names what is not there.
        let refused = super::saving(
            &Saving::new(rule.clone()),
            &facts,
            &shared,
            None,
            Thresholds::ANY,
            None,
        )
        .unwrap_err();
        assert_eq!(refused.part(), "definition.condition");
        // Made twice, it is refused.
        let refused =
            super::saving(&saving, &facts, &after, None, Thresholds::ANY, None).unwrap_err();
        assert_eq!(refused.part(), "create[0].name");
        // Changed, it is what it is from now on; one that is not there is
        // refused.
        let month = SharedFact::new(
            "customers",
            "spent",
            crate::Aggregation::sum("orders_by_customer", "total")
                .within(crate::Window::Days(30))
                .by("placed_at")
                .into(),
        );
        let changed = super::saving(
            &Saving::new(rule.clone()).update(month.clone()),
            &facts,
            &after,
            Some(&rule),
            Thresholds::ANY,
            None,
        )
        .unwrap();
        assert_eq!(changed, [month.clone(), made.clone()]);
        let refused = super::saving(
            &Saving::new(rule.clone()).update(SharedFact::new("customers", "nothing", week.into())),
            &facts,
            &after,
            None,
            Thresholds::ANY,
            None,
        )
        .unwrap_err();
        assert_eq!(refused.part(), "update[0].name");
        let mut wrong = month;
        wrong.formula = crate::Aggregation::sum("orders_by_customer", "status").into();
        let refused = super::saving(
            &Saving::new(rule.clone()).update(wrong),
            &facts,
            &after,
            None,
            Thresholds::ANY,
            None,
        )
        .unwrap_err();
        assert_eq!(refused.part(), "update[0].formula.aggregate.field");
        // A private fact shared: it leaves the rule, and becomes the owner's.
        let private = Definition::new("customers", Trigger::Manual)
            .fact(own_count("orders_ever"))
            .condition("orders_ever > 1")
            .action(notify("x"));
        let shared_now = Definition::new("customers", Trigger::Manual)
            .condition("orders_ever > 1")
            .action(notify("x"));
        let made = SharedFact::new("customers", "orders_ever", own_count("x").formula);
        assert!(super::saving(
            &Saving::new(shared_now).create(made.clone()),
            &facts,
            &shared,
            Some(&private),
            Thresholds::ANY,
            None
        )
        .is_ok());
        // Kept private beside a shared one of its name, it is refused, even
        // when the version it follows had it.
        for previous in [None, Some(&private)] {
            let refused = super::saving(
                &Saving::new(private.clone()).create(made.clone()),
                &facts,
                &shared,
                previous,
                Thresholds::ANY,
                None,
            )
            .unwrap_err();
            assert_eq!(refused.part(), "definition.facts[0].name");
        }
        // A shared fact keeps its subject.
        let mut moved = spent();
        moved.subject = "districts".into();
        let refused = super::saving(
            &Saving::new(rule).update(moved),
            &facts,
            &shared,
            None,
            Thresholds::ANY,
            None,
        )
        .unwrap_err();
        assert_eq!(refused.part(), "update[0].subject");
    }

    #[test]
    fn html_email_content_is_checked_for_placeholders_and_bounds() {
        let facts = facts();
        let make = |html: Option<&str>| {
            Definition::new("customers", Trigger::Manual).action(Action::Send {
                channel: Channel::Email,
                to: "a@example.com".into(),
                content: Content::Text {
                    subject: Some("Hi {{name}}".into()),
                    text: "Hello {{name}}".into(),
                    html: html.map(str::to_owned),
                },
            })
        };
        let (reads, _) = check(
            &make(Some("<p>Hello <b>{{district.name}}</b></p>")),
            &facts,
            &[],
            Mode::Save(None, Thresholds::ANY),
            None,
        )
        .unwrap();
        assert!(reads.paths.contains(&"district.name".to_owned()));
        assert!(reads.paths.contains(&"name".to_owned()));

        let bad = check(
            &make(Some("<p>{{missing_fact}}</p>")),
            &facts,
            &[],
            Mode::Save(None, Thresholds::ANY),
            None,
        )
        .unwrap_err();
        assert_eq!(bad.part(), "actions[0].content.html");
        assert_eq!(bad.code(), InvalidCode::Placeholder);

        let empty = check(
            &make(Some("   ")),
            &facts,
            &[],
            Mode::Save(None, Thresholds::ANY),
            None,
        )
        .unwrap_err();
        assert_eq!(empty.part(), "actions[0].content.html");
        assert_eq!(empty.code(), InvalidCode::Empty);

        let too_long = "x".repeat(LONGEST_TEXT + 1);
        let over = check(
            &make(Some(&too_long)),
            &facts,
            &[],
            Mode::Save(None, Thresholds::ANY),
            None,
        )
        .unwrap_err();
        assert_eq!(over.part(), "actions[0].content.html");
        assert_eq!(over.code(), InvalidCode::TooLong);
    }
}
