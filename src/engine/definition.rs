use super::{Interval, IntervalError, Invalid, InvalidCode};
use crate::{Formula, KeyedValue};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// A rule, as data: what it is about, what sets it off, the conditions a
/// subject must meet, the limits on how often it acts, and what it does.
/// Stored as JSON, one version per edit.
///
/// ```
/// use magic_automations::engine::{Action, Definition, Guards, Interval, Schedule, Trigger};
///
/// let rule = Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
///     .condition("days_overdue > 0")
///     .guards(Guards::default().cooldown(Interval::days(7)).max_per_run(500))
///     .action(Action::notify("collections", "{{name}} is overdue", "{{name}} owes {{balance}}."))
///     .time_zone("America/Mexico_City");
/// let json = serde_json::to_string(&rule).unwrap();
/// assert_eq!(serde_json::from_str::<Definition>(&json).unwrap(), rule);
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Definition {
    /// The subject the rule is about: a table of the catalogue, with a
    /// primary key. Each run is about rows of it.
    pub subject: String,
    /// What sets it off.
    pub trigger: Trigger,
    /// Its own calculated facts: each a fact of the subject, by its name,
    /// for this rule alone — its conditions, its question to the AI and
    /// its texts name it as any other.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub facts: Vec<CalculatedFact>,
    /// The deterministic filter: a CEL condition about a row of the
    /// subject ([`Facts::check`](crate::Facts::check)). None holds of
    /// every row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
    /// A question to the AI, asked only of the rows the condition holds of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<AiCondition>,
    /// How often it may act.
    #[serde(default)]
    pub guards: Guards,
    /// What it does for each row it fires for, each action a job of its own.
    pub actions: Vec<Action>,
    /// The time zone of its schedule, its quiet hours and the days its
    /// facts' windows count: a zone name or an ISO 8601 offset, as
    /// [`At::in_time_zone`](crate::At::in_time_zone) takes. UTC by default.
    #[serde(default = "utc")]
    pub time_zone: String,
}

/// The time zone of a rule that names none.
pub(super) fn utc() -> String {
    "UTC".to_owned()
}

impl Definition {
    /// A rule about `subject`, set off by `trigger`, with no condition, no
    /// guards and no actions yet.
    pub fn new(subject: impl Into<String>, trigger: Trigger) -> Self {
        Definition {
            subject: subject.into(),
            trigger,
            facts: Vec::new(),
            condition: None,
            ask: None,
            guards: Guards::default(),
            actions: Vec::new(),
            time_zone: utc(),
        }
    }

    /// A rule read from its JSON, as it is stored and as an editor sends
    /// it: a key no part of a rule has is refused, as is anything else
    /// that does not read.
    ///
    /// ```
    /// use magic_automations::engine::Definition;
    ///
    /// let typo = serde_json::json!({
    ///     "subject": "customers", "trigger": {"on": "manual"}, "actions": [],
    ///     "facts": [{"name": "paid", "formula": {"aggregate": {
    ///         "function": "count", "list": "orders_by_customer", "widow": "30d"
    ///     }}}]
    /// });
    /// let refused = Definition::from_json(typo).unwrap_err();
    /// assert_eq!(refused.part(), "facts[0].formula.aggregate.widow");
    /// ```
    ///
    /// # Errors
    ///
    /// [`Invalid`], naming the part as a check names it — the key itself
    /// when there is no such key, the key missing when one is — and why.
    pub fn from_json(json: serde_json::Value) -> Result<Self, Invalid> {
        crate::strict::read(json).map_err(invalid)
    }

    /// The rule, with one more calculated fact of its own.
    #[must_use]
    pub fn fact(mut self, fact: CalculatedFact) -> Self {
        self.facts.push(fact);
        self
    }

    /// The rule, with its filter.
    #[must_use]
    pub fn condition(mut self, condition: impl Into<String>) -> Self {
        self.condition = Some(condition.into());
        self
    }

    /// The rule, with a question to the AI.
    #[must_use]
    pub fn ask(mut self, ask: AiCondition) -> Self {
        self.ask = Some(ask);
        self
    }

    /// The rule, with its guards.
    #[must_use]
    pub fn guards(mut self, guards: Guards) -> Self {
        self.guards = guards;
        self
    }

    /// The rule, with one more action.
    #[must_use]
    pub fn action(mut self, action: Action) -> Self {
        self.actions.push(action);
        self
    }

    /// The rule, in `time_zone`.
    #[must_use]
    pub fn time_zone(mut self, time_zone: impl Into<String>) -> Self {
        self.time_zone = time_zone.into();
        self
    }
}

/// What does not read at `part`, and why, as an [`Invalid`]: its code
/// read from what the reader said, which `each_code_of_what_does_not_read`
/// holds to every one.
fn invalid((part, reason): (String, String)) -> Invalid {
    Invalid::new(unreadable(&reason), part, reason)
}

/// The code of what does not read, as the reader says why.
pub(super) fn unreadable(reason: &str) -> InvalidCode {
    // The text a reason quotes is the caller's: only what is said after it
    // tells one reason from another.
    let after = |tail: &str| reason.starts_with('`') && reason.ends_with(tail);
    if reason.starts_with("unknown field") {
        InvalidCode::UnknownKey
    } else if reason.starts_with("missing field") {
        InvalidCode::MissingKey
    } else if reason.starts_with("unknown variant") {
        InvalidCode::UnknownVariant
    } else if after(&IntervalError::tail()) {
        InvalidCode::Interval
    } else if after(&crate::WindowError::tail()) {
        InvalidCode::Window
    } else if after(&ScheduleError::tail()) {
        InvalidCode::Schedule
    } else if after(&TimeOfDayError::tail()) {
        InvalidCode::QuietHours
    } else if after(crate::strict::BESIDE) {
        InvalidCode::TwoVariants
    } else {
        InvalidCode::Malformed
    }
}

/// A calculated fact of a rule: a name on the rule's subject, the value of
/// a formula for each of its rows, checked as
/// [`Facts::define`](crate::Facts::define) checks one. It is the rule's
/// alone: no other rule names it, and the application's facts are
/// unchanged by it.
///
/// ```
/// use magic_automations::engine::{CalculatedFact, Definition, Trigger};
/// use magic_automations::{Aggregation, Window};
///
/// // A customer's invoices sent in the last 30 days and not paid.
/// let unpaid = Aggregation::count("invoices_by_customer")
///     .filter("status == 'sent'")
///     .within(Window::Days(30))
///     .by("issued_on");
/// let rule = Definition::new("customers", Trigger::Manual)
///     .fact(CalculatedFact::new("unpaid", unpaid.into()))
///     .condition("unpaid >= 3");
/// # let _ = rule;
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct CalculatedFact {
    /// Its name, beside the subject's fields: an ASCII letter or `_`, then
    /// letters, digits and `_`, and no word CEL reserves (`in`, `null`…) or
    /// `now`; no field, relation or fact of the subject has it.
    pub name: String,
    /// What it is.
    pub formula: Formula,
}

impl CalculatedFact {
    /// The fact `name`, the value of `formula`.
    pub fn new(name: impl Into<String>, formula: Formula) -> Self {
        CalculatedFact {
            name: name.into(),
            formula,
        }
    }
}

/// A calculated fact an owner shares among its rules: a name on a
/// subject, the value of a formula for each of its rows, which any rule of
/// the owner names as it names a field. The application keeps the owner's
/// shared facts and hands them to the engine ([`SharedFacts`](super::SharedFacts)),
/// which reads each rule with those of its owner: a change to one changes
/// every rule that names it, from its next run.
///
/// Its name is unique among the owner's shared facts, and no field,
/// relation or fact of its subject has it.
///
/// ```
/// use magic_automations::engine::SharedFact;
/// use magic_automations::{Aggregation, Window};
///
/// let spent = Aggregation::sum("orders_by_customer", "total")
///     .within(Window::Days(30))
///     .by("placed_at");
/// let fact = SharedFact::new("customers", "spent_30d", spent.into())
///     .description("What the customer spent in the last 30 days");
/// # let _ = fact;
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct SharedFact {
    /// The subject it is a fact of.
    pub subject: String,
    /// Its name: an ASCII letter or `_`, then letters, digits and `_`, and
    /// no word CEL reserves or `now`.
    pub name: String,
    /// What it is.
    pub formula: Formula,
    /// What it means, in words, for a person who picks it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// How many of the owner's rules name it, as the application counts
    /// them ([`Definition::shared_uses`]): what an editor says before it is
    /// changed. The engine reads nothing of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<u32>,
    /// How many of the rules [`SharedFact::rules`] counts — every rule of
    /// the owner that names it, the one being edited among them — a change
    /// to it switches off, as the application decides (one that holds its
    /// rules to a test before they run again, say): what an editor says
    /// beside the count before it is changed. The engine reads nothing of
    /// it, and switches nothing off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switched_off: Option<u32>,
}

impl SharedFact {
    /// The fact `name` of `subject`, the value of `formula`.
    pub fn new(subject: impl Into<String>, name: impl Into<String>, formula: Formula) -> Self {
        SharedFact {
            subject: subject.into(),
            name: name.into(),
            formula,
            description: None,
            rules: None,
            switched_off: None,
        }
    }

    /// Described as `description`.
    #[must_use]
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Named by `rules` of the owner's rules.
    #[must_use]
    pub fn rules(mut self, rules: u32) -> Self {
        self.rules = Some(rules);
        self
    }

    /// With `rules` of the rules that name it switched off by a change.
    #[must_use]
    pub fn switched_off(mut self, rules: u32) -> Self {
        self.switched_off = Some(rules);
        self
    }
}

/// A fact an owner declares of its own: a value each row of a subject has
/// for that owner alone — a field a tenant adds to its records, kept as
/// rows of a key/value list rather than as a column — read by key and
/// typed as declared ([`KeyedValue`]). The application declares each
/// owner's through [`OwnerFacts`](super::OwnerFacts), and the engine reads
/// every rule of the owner with them: no other owner's rule, listing or
/// draft knows them, and two owners may each have a fact of one name and
/// another type.
///
/// A rule names one as it names a field: `color` on its subject,
/// `customer.color` through a relation, in a condition, an aggregation's
/// field or filter, a question to the AI or a text. Its name is no field's,
/// relation's or defined fact's of its subject: one that is is none
/// ([`Engine::check_owner_fact`](super::Engine::check_owner_fact) says so).
/// A shared fact of its subject and name, and a fact of a rule's own, take
/// its place, as a fact of a rule's own takes a shared fact's.
///
/// ```
/// use magic_automations::engine::OwnerFact;
/// use magic_automations::{KeyedType, KeyedValue};
///
/// let color = OwnerFact::new(
///     "customers",
///     "color",
///     KeyedValue::new("customer_values_by_customer", "field_id", "7", "value", KeyedType::Text),
/// );
/// # let _ = color;
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct OwnerFact {
    /// The subject it is a fact of.
    pub subject: String,
    /// Its name: an ASCII letter or `_`, then letters, digits and `_`, and
    /// no word CEL reserves or `now`.
    pub name: String,
    /// Where its value is read, and as what.
    pub value: KeyedValue,
}

impl OwnerFact {
    /// The fact `name` of `subject`, read as `value` says.
    pub fn new(subject: impl Into<String>, name: impl Into<String>, value: KeyedValue) -> Self {
        OwnerFact {
            subject: subject.into(),
            name: name.into(),
            value,
        }
    }
}

/// What an editor saves: a rule, and the shared facts it creates or
/// changes on the way — a fact made in the rule for every rule of the
/// owner, a private one shared, a shared one edited from inside the rule.
/// [`Engine::check_saving`](super::Engine::check_saving) checks it whole;
/// the application stores the shared facts, then the rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Saving {
    /// The rule.
    pub definition: Definition,
    /// The shared facts it creates: no shared fact has the name of one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub create: Vec<SharedFact>,
    /// The shared facts it changes, each by its name: what it is from now
    /// on, for every rule that names it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub update: Vec<SharedFact>,
}

impl Saving {
    /// `definition`, and no shared fact.
    pub fn new(definition: Definition) -> Self {
        Saving {
            definition,
            create: Vec::new(),
            update: Vec::new(),
        }
    }

    /// With the shared fact `fact` created.
    #[must_use]
    pub fn create(mut self, fact: SharedFact) -> Self {
        self.create.push(fact);
        self
    }

    /// With the shared fact of `fact`'s name changed to `fact`.
    #[must_use]
    pub fn update(mut self, fact: SharedFact) -> Self {
        self.update.push(fact);
        self
    }

    /// What an editor sends, read as [`Definition::from_json`] reads a
    /// rule: a key no part has, or anything else that does not read, is an
    /// [`Invalid`] at its part (`definition.condition`, `create[0].name`).
    ///
    /// # Errors
    ///
    /// [`Invalid`], naming the part and why.
    pub fn from_json(json: serde_json::Value) -> Result<Self, Invalid> {
        crate::strict::read(json).map_err(invalid)
    }
}

/// What sets a rule off. Any rule also runs when it is asked to
/// ([`Engine::run`](super::Engine::run)).
// Read through `shapes::TriggerShape`, which holds how its JSON reads.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "on", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Trigger {
    /// An event of one of these types (its `ce-type`, as `order.placed.v1`),
    /// about the rows its key names.
    Event {
        /// The event types it listens to.
        types: Vec<String>,
        /// Where the event names the rows it is about.
        key: EventKey,
    },
    /// A sweep of every row, on a schedule, that fires for a row when the
    /// condition becomes true of it — once each time it enters the state,
    /// not at every sweep it stays in it — or, as `fires` says, at every
    /// sweep it holds of the row.
    Sweep {
        /// When it sweeps.
        schedule: Schedule,
        /// Which rows a sweep fires for: those that entered the state since
        /// the last one, unless it says every one.
        #[serde(default, skip_serializing_if = "SweepFires::is_entering")]
        fires: SweepFires,
    },
    /// Only when asked to.
    Manual,
}

impl Trigger {
    /// A sweep on `schedule` that fires for the rows that entered the
    /// state since the last one.
    pub fn sweep(schedule: Schedule) -> Self {
        Trigger::Sweep {
            schedule,
            fires: SweepFires::Entering,
        }
    }

    /// A sweep on `schedule` that fires for every row the condition holds
    /// of, at every sweep.
    pub fn sweep_every_run(schedule: Schedule) -> Self {
        Trigger::Sweep {
            schedule,
            fires: SweepFires::EveryRun,
        }
    }

    /// Whether it is a sweep, of either kind.
    pub(crate) fn sweeps(&self) -> bool {
        matches!(self, Trigger::Sweep { .. })
    }

    /// Whether it is a sweep that fires for the rows that entered the
    /// state alone, and so keeps which rows are in it.
    pub(crate) fn fires_on_entering(&self) -> bool {
        matches!(
            self,
            Trigger::Sweep {
                fires: SweepFires::Entering,
                ..
            }
        )
    }
}

/// Where an event names the rows of the subject it is about: a value of the
/// subject's primary key, which has one column, or a list of them.
// Read through `shapes::EventKeyShape`, which holds how its JSON reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EventKey {
    /// The event's subject, its CloudEvents `subject` attribute (`ce-subject`).
    #[default]
    Subject,
    /// The value at a JSON pointer of its body (`/order_id`, `/ids`): a
    /// string or a number, or a list of them.
    Body(String),
}

/// Which rows a sweep fires for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum SweepFires {
    /// Each row the condition became true of since the last sweep: once
    /// each time it enters the state. A rule that does not say fires so.
    /// What the condition holds of when the rule is activated fires
    /// nothing, unless who activates it says otherwise
    /// ([`Existing`](crate::engine::Existing)).
    #[default]
    Entering,
    /// Each row the condition is true of, at every sweep — except a row
    /// whose earlier firing has not finished yet (a message waiting for
    /// quiet hours, a wait, an approval): it fires again once that has, and
    /// its run logs [`Entry::Repeated`](crate::engine::Entry::Repeated).
    EveryRun,
}

impl SweepFires {
    /// Whether it fires for the rows that entered the state alone.
    pub fn is_entering(&self) -> bool {
        *self == SweepFires::Entering
    }
}

/// When a sweep runs.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(type = "string"))]
#[non_exhaustive]
pub enum Schedule {
    /// Every interval, counted from midnight UTC of 1 January 1970 whatever
    /// the rule's time zone: `every 15m`. One minute at least. `every 24h`
    /// is midnight UTC; a time of day of the rule's zone is `daily`.
    Every(Interval),
    /// At these times of these days of the week, in the rule's time zone:
    /// `daily 09:00` every day, `daily mon wed fri 08:00 14:00` on three.
    Daily {
        /// The days it runs on.
        days: Weekdays,
        /// The times of each of them it runs at.
        times: Vec<TimeOfDay>,
    },
}

/// Text that is no [`Schedule`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no schedule: write `every <interval>` (`every 15m`, one minute at least) or `daily`, the days of the week if not all of them, and times of day (`daily 09:00 18:30`, `daily mon wed fri 09:00`)")]
pub struct ScheduleError(String);

/// A day of the week.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Weekday {
    /// `mon`.
    Monday,
    /// `tue`.
    Tuesday,
    /// `wed`.
    Wednesday,
    /// `thu`.
    Thursday,
    /// `fri`.
    Friday,
    /// `sat`.
    Saturday,
    /// `sun`.
    Sunday,
}

impl Weekday {
    /// Monday to Sunday.
    pub const ALL: [Weekday; 7] = [
        Weekday::Monday,
        Weekday::Tuesday,
        Weekday::Wednesday,
        Weekday::Thursday,
        Weekday::Friday,
        Weekday::Saturday,
        Weekday::Sunday,
    ];

    /// How a schedule writes it: `mon`.
    pub fn word(self) -> &'static str {
        ["mon", "tue", "wed", "thu", "fri", "sat", "sun"][self.index()]
    }

    fn index(self) -> usize {
        self as usize
    }

    fn of_word(word: &str) -> Option<Self> {
        Weekday::ALL.into_iter().find(|d| d.word() == word)
    }
}

/// Some days of the week: those a daily schedule runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Weekdays(u8);

impl Weekdays {
    /// Every day of the week.
    pub const ALL: Weekdays = Weekdays(0b111_1111);

    /// These days.
    pub fn of(days: impl IntoIterator<Item = Weekday>) -> Self {
        Weekdays(days.into_iter().fold(0, |bits, d| bits | 1 << d.index()))
    }

    /// Whether it holds `day`.
    pub fn contains(self, day: Weekday) -> bool {
        self.0 & 1 << day.index() != 0
    }

    /// Its days, Monday first.
    pub fn iter(self) -> impl Iterator<Item = Weekday> {
        Weekday::ALL.into_iter().filter(move |d| self.contains(*d))
    }

    /// Whether it holds no day.
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Its days as ISO 8601 numbers them, as PostgreSQL's `isodow` does:
    /// Monday is 1, Sunday 7.
    pub(crate) fn iso(self) -> Vec<i32> {
        self.iter().map(|d| d.index() as i32 + 1).collect()
    }
}

impl Default for Weekdays {
    fn default() -> Self {
        Weekdays::ALL
    }
}

impl ScheduleError {
    /// What it says after the text it quotes: what tells it from another
    /// error, whatever the text.
    pub(crate) fn tail() -> String {
        Self(String::new()).to_string().split_off(2)
    }
}

impl FromStr for Schedule {
    type Err = ScheduleError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || ScheduleError(text.to_owned());
        let mut words = text.split_whitespace();
        let schedule = match words.next() {
            Some("every") => {
                let interval: Interval = words
                    .next()
                    .ok_or_else(error)?
                    .parse()
                    .map_err(|_| error())?;
                if words.next().is_some() {
                    return Err(error());
                }
                Schedule::Every(interval)
            }
            Some("daily") => {
                let mut words = words.peekable();
                let mut days = Vec::new();
                while let Some(day) = words.peek().and_then(|w| Weekday::of_word(w)) {
                    if days.contains(&day) {
                        return Err(error());
                    }
                    days.push(day);
                    words.next();
                }
                Schedule::Daily {
                    days: if days.is_empty() {
                        Weekdays::ALL
                    } else {
                        Weekdays::of(days)
                    },
                    times: words
                        .map(str::parse)
                        .collect::<Result<_, _>>()
                        .map_err(|_| error())?,
                }
            }
            _ => return Err(error()),
        };
        if schedule.is_valid() {
            Ok(schedule)
        } else {
            Err(error())
        }
    }
}

impl Schedule {
    /// The most times of day a daily schedule has.
    pub(crate) const MOST_TIMES: usize = 48;

    pub(crate) fn is_valid(&self) -> bool {
        match self {
            Schedule::Every(interval) => interval.is_valid() && interval.duration().as_secs() >= 60,
            Schedule::Daily { days, times } => {
                let mut sorted = times.clone();
                sorted.sort();
                sorted.dedup();
                !days.is_empty()
                    && !times.is_empty()
                    && times.len() <= Self::MOST_TIMES
                    && sorted.len() == times.len()
            }
        }
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Schedule::Every(interval) => write!(f, "every {interval}"),
            Schedule::Daily { days, times } => {
                f.write_str("daily")?;
                if *days != Weekdays::ALL {
                    days.iter().try_for_each(|d| write!(f, " {}", d.word()))?;
                }
                times.iter().try_for_each(|t| write!(f, " {t}"))
            }
        }
    }
}

impl Serialize for Schedule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Schedule {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// A time of day, to the minute: `09:00`, `21:30`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(test, derive(ts_rs::TS), ts(type = "string"))]
pub struct TimeOfDay(u16);

/// Text that is no [`TimeOfDay`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no time of day: write hours and minutes, `09:00` to `23:59`")]
pub struct TimeOfDayError(String);

impl TimeOfDayError {
    /// What it says after the text it quotes: what tells it from another
    /// error, whatever the text.
    pub(crate) fn tail() -> String {
        Self(String::new()).to_string().split_off(2)
    }
}

impl TimeOfDay {
    /// `hour:minute`, if it is a time of day.
    pub fn new(hour: u8, minute: u8) -> Option<Self> {
        (hour < 24 && minute < 60).then(|| TimeOfDay(u16::from(hour) * 60 + u16::from(minute)))
    }

    /// Minutes since midnight.
    pub fn minutes(&self) -> u16 {
        self.0
    }

    /// As PostgreSQL's `time` reads it.
    pub(crate) fn sql(&self) -> String {
        format!("{:02}:{:02}", self.0 / 60, self.0 % 60)
    }
}

impl FromStr for TimeOfDay {
    type Err = TimeOfDayError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || TimeOfDayError(text.to_owned());
        let two = |s: &str| {
            (s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u8>().ok())
                .flatten()
        };
        let (hour, minute) = text.split_once(':').ok_or_else(error)?;
        TimeOfDay::new(two(hour).ok_or_else(error)?, two(minute).ok_or_else(error)?)
            .ok_or_else(error)
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.sql())
    }
}

impl Serialize for TimeOfDay {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TimeOfDay {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

/// How often a rule may act. None limits it by default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct Guards {
    /// How long after it fired for a row it does not fire for that row
    /// again, whatever sets it off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cooldown: Option<Interval>,
    /// How many times it fires in the last hour, at most, for every row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_per_hour: Option<u32>,
    /// How many rows one run fires for, at most: a sweep that finds more
    /// stops there, and the rest fire at the next one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_per_run: Option<u32>,
    /// When a message ([`Action::Send`]) waits, rather than goes: it goes
    /// once they are over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_hours: Option<QuietHours>,
}

impl Guards {
    /// With a cooldown.
    #[must_use]
    pub fn cooldown(mut self, cooldown: Interval) -> Self {
        self.cooldown = Some(cooldown);
        self
    }

    /// With a most per hour.
    #[must_use]
    pub fn max_per_hour(mut self, most: u32) -> Self {
        self.max_per_hour = Some(most);
        self
    }

    /// With a most per run.
    #[must_use]
    pub fn max_per_run(mut self, most: u32) -> Self {
        self.max_per_run = Some(most);
        self
    }

    /// With quiet hours.
    #[must_use]
    pub fn quiet_hours(mut self, quiet: QuietHours) -> Self {
        self.quiet_hours = Some(quiet);
        self
    }
}

/// The hours from `from` to `to` of each day, in the rule's time zone:
/// across midnight when `to` is earlier (`21:00` to `08:00`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct QuietHours {
    /// When they start.
    pub from: TimeOfDay,
    /// When they end.
    pub to: TimeOfDay,
}

impl QuietHours {
    /// Whether a moment at `minute` of its day, in the rule's time zone, is
    /// within them: `from` is, `to` is not.
    pub fn contains(&self, minute: u16) -> bool {
        let (from, to) = (self.from.0, self.to.0);
        if from <= to {
            (from..to).contains(&minute)
        } else {
            minute >= from || minute < to
        }
    }

    /// Whether they span the whole day of their time zone, or none of it:
    /// a rule holds no such quiet hours.
    pub(crate) fn is_valid(&self) -> bool {
        self.from != self.to
    }
}

/// A yes-or-no question to the AI about a row the condition holds of, and
/// the answer's least confidence for the rule to fire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct AiCondition {
    /// The question, in plain words; `{{path}}` puts in it a fact of
    /// `facts`, and no other.
    pub question: String,
    /// The facts the AI is told, by path: only these leave the database.
    #[serde(default)]
    pub facts: Vec<String>,
    /// What the AI extracts when it answers yes (`date`, `amount`): each
    /// `{{ai.<name>}}` in the actions.
    #[serde(default)]
    pub fields: Vec<String>,
    /// The least confidence of a yes that fires: from 0 to 1, or within
    /// the range the application allows when the rule is saved
    /// ([`Builder::thresholds`](super::Builder::thresholds)).
    pub threshold: f64,
}

impl AiCondition {
    /// `question`, telling the AI `facts`, firing on a yes of at least
    /// `threshold`.
    pub fn new<I, S>(question: impl Into<String>, facts: I, threshold: f64) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        AiCondition {
            question: question.into(),
            facts: facts.into_iter().map(Into::into).collect(),
            fields: Vec::new(),
            threshold,
        }
    }

    /// With the fields the AI extracts.
    #[must_use]
    pub fn extract<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.fields = fields.into_iter().map(Into::into).collect();
        self
    }
}

/// What a rule does for a row it fires for. Each is a durable job: retried
/// when it fails for a while, set aside when it fails for good, and never
/// run twice for one firing. Text may hold `{{path}}`, a fact of the row
/// (read when it fired); `{{ai.<field>}}`, what the AI condition
/// extracted; and in what an action runs after, its result.
// Read through `shapes::ActionShape`, which holds how its JSON reads.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "do", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Action {
    /// A notice to people of the application, delivered by its
    /// [`Notifier`](super::Notifier).
    Notify {
        /// Who: a name the notifier knows (a role, a group, a user).
        audience: String,
        /// What it says, as a message written in the rule says it, with a
        /// title.
        content: NoticeContent,
    },
    /// A message through [`magic_channels`], with the owner's channel.
    Send {
        /// Email, WhatsApp or chat.
        channel: Channel,
        /// The recipient: an address, a phone number in E.164, a chat
        /// channel.
        to: String,
        /// What it says.
        content: Content,
    },
    /// A write of the application, by its [`ActionExecutor`](super::ActionExecutor).
    Execute {
        /// The operation, by the name the executor knows it.
        operation: String,
        /// Its input: every string in it may hold `{{…}}`.
        #[cfg_attr(test, ts(type = "unknown"))]
        input: serde_json::Value,
    },
    /// A document, generated by the application's
    /// [`Documents`](super::Documents); `then` has `{{document.name}}` and
    /// `{{document.url}}`.
    Document {
        /// Which document, by the name the application knows it.
        kind: String,
        /// What runs once it is generated.
        then: Vec<Action>,
    },
    /// A question to the AI, telling it `facts`; `then` has its answer,
    /// `{{ai.answer}}`.
    Ask {
        /// The question; a `{{path}}` in it is one of `facts`.
        question: String,
        /// The facts the AI is told, by path.
        facts: Vec<String>,
        /// What runs with the answer.
        then: Vec<Action>,
    },
    /// A look again, `after` the firing: `then` runs if `recheck` — the
    /// rule's condition, unless it says another — still holds of the row,
    /// read anew.
    FollowUp {
        /// How long it waits.
        after: Interval,
        /// The condition checked again; the rule's when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recheck: Option<String>,
        /// What runs if it holds.
        then: Vec<Action>,
    },
    /// A request for a person's approval, noticed to `audience`; `then`
    /// runs once approved ([`Engine::approve`](super::Engine::approve)).
    /// Unanswered, it expires.
    Approval {
        /// Who may approve.
        audience: String,
        /// The request's title.
        title: String,
        /// What they are asked.
        message: String,
        /// How long it waits for an answer.
        expires: Interval,
        /// What runs once approved.
        then: Vec<Action>,
    },
}

impl Action {
    /// A notice to `audience`, titled `title`, saying `text`.
    pub fn notify(
        audience: impl Into<String>,
        title: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        Action::Notify {
            audience: audience.into(),
            content: NoticeContent::Text {
                subject: title.into(),
                text: text.into(),
                html: None,
            },
        }
    }

    /// What runs after it.
    pub fn then(&self) -> &[Action] {
        match self {
            Action::Document { then, .. }
            | Action::Ask { then, .. }
            | Action::FollowUp { then, .. }
            | Action::Approval { then, .. } => then,
            Action::Notify { .. } | Action::Send { .. } | Action::Execute { .. } => &[],
        }
    }

    /// Its kind, as the log and the jobs name it.
    pub fn kind(&self) -> &'static str {
        match self {
            Action::Notify { .. } => "notify",
            Action::Send { .. } => "send",
            Action::Execute { .. } => "execute",
            Action::Document { .. } => "document",
            Action::Ask { .. } => "ask",
            Action::FollowUp { .. } => "follow_up",
            Action::Approval { .. } => "approval",
        }
    }
}

/// The channel a message goes by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Channel {
    /// [`magic_channels::Mailer`].
    Email,
    /// [`magic_channels::WhatsApp`].
    #[serde(rename = "whatsapp")]
    WhatsApp,
    /// [`magic_channels::Chat`].
    Chat,
}

impl Channel {
    /// Its name, as its JSON says it: `email`, `whatsapp`, `chat`.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Channel::Email => "email",
            Channel::WhatsApp => "whatsapp",
            Channel::Chat => "chat",
        }
    }
}

/// What a message says.
// Read through `shapes::ContentShape`, which holds how its JSON reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Content {
    /// A template the provider holds, with the values of its variables in
    /// its order.
    Template {
        /// Its name.
        name: String,
        /// Its language, when the provider asks.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        /// Each variable it uses and its value.
        variables: Vec<Variable>,
    },
    /// Text written in the rule.
    Text {
        /// The subject, for an email.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<String>,
        /// The text.
        text: String,
        /// An HTML version of the message, for an email: every `{{…}}` fills
        /// as in `text`, with each interpolated value HTML-escaped so row
        /// data cannot inject markup.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        html: Option<String>,
    },
    /// Blocks written in the rule: an email gets them as HTML that reads on
    /// a phone, every other channel as text.
    Blocks {
        /// The subject, for an email.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<String>,
        /// Its blocks, in order.
        body: Vec<Block>,
    },
}

/// What a notice says: a message written in the rule, text or blocks, and
/// its subject, which is the notice's title. Never a provider's template.
// Read through `shapes::NoticeContentShape`, which holds how its JSON reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum NoticeContent {
    /// Text, as [`Content::Text`] with its subject.
    Text {
        /// The notice's title.
        subject: String,
        /// The text.
        text: String,
        /// An HTML version of it, filled as [`Content::Text`]'s.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        html: Option<String>,
    },
    /// Blocks, as [`Content::Blocks`] with its subject.
    Blocks {
        /// The notice's title.
        subject: String,
        /// Its blocks, in order.
        body: Vec<Block>,
    },
}

impl NoticeContent {
    /// The same, as a message's content.
    pub fn content(&self) -> Content {
        match self.clone() {
            NoticeContent::Text {
                subject,
                text,
                html,
            } => Content::Text {
                subject: Some(subject),
                text,
                html,
            },
            NoticeContent::Blocks { subject, body } => Content::Blocks {
                subject: Some(subject),
                body,
            },
        }
    }
}

/// A part of a message written as [`Content::Blocks`]: every text of it
/// may hold `{{…}}`, filled as any other.
// Read through `shapes::BlockShape`, which holds how its JSON reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "block", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Block {
    /// A heading.
    Heading {
        /// Its text.
        text: String,
    },
    /// A paragraph: a line break in it is one in the message.
    Paragraph {
        /// Its text.
        text: String,
    },
    /// Rows of a label and its value.
    Table {
        /// The rows, in order.
        rows: Vec<Row>,
    },
    /// A link drawn as a button.
    Button {
        /// What it says.
        label: String,
        /// Where it goes: `https://`, `http://` or `mailto:`, once filled.
        url: String,
    },
}

/// A row of a [`Block::Table`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct Row {
    /// What the value is.
    pub label: String,
    /// The value.
    pub value: String,
}

impl Row {
    /// `label` is `value`.
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Row {
            label: label.into(),
            value: value.into(),
        }
    }
}

/// A template's variable and its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct Variable {
    /// The variable, as the template names it (`1`, `name`).
    pub name: String,
    /// Its value.
    pub value: String,
}

impl Variable {
    /// `name` is `value`.
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Variable {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// The tagged enums of a rule, as their JSON is read: each through an
/// externally tagged mirror ([`crate::strict`]), so that a key no shape has
/// is refused at its path.
mod shapes {
    use super::{
        Action, Block, Channel, Content, EventKey, Interval, NoticeContent, Row, Schedule,
        SweepFires, Trigger, Variable,
    };
    use crate::strict::{externally_tagged, internally_tagged};
    use serde::{Deserialize, Deserializer};

    #[derive(Deserialize)]
    #[serde(remote = "Trigger", rename_all = "snake_case", deny_unknown_fields)]
    enum TriggerShape {
        Event {
            types: Vec<String>,
            #[serde(default)]
            key: EventKey,
        },
        Sweep {
            schedule: Schedule,
            #[serde(default)]
            fires: SweepFires,
        },
        Manual {},
    }

    #[derive(Deserialize)]
    #[serde(remote = "EventKey", rename_all = "snake_case")]
    enum EventKeyShape {
        Subject,
        Body(String),
    }

    #[derive(Deserialize)]
    #[serde(remote = "Action", rename_all = "snake_case", deny_unknown_fields)]
    enum ActionShape {
        Notify {
            audience: String,
            content: NoticeContent,
        },
        Send {
            channel: Channel,
            to: String,
            content: Content,
        },
        Execute {
            operation: String,
            input: serde_json::Value,
        },
        Document {
            kind: String,
            #[serde(default)]
            then: Vec<Action>,
        },
        Ask {
            question: String,
            #[serde(default)]
            facts: Vec<String>,
            #[serde(default)]
            then: Vec<Action>,
        },
        FollowUp {
            after: Interval,
            #[serde(default)]
            recheck: Option<String>,
            then: Vec<Action>,
        },
        Approval {
            audience: String,
            title: String,
            message: String,
            expires: Interval,
            then: Vec<Action>,
        },
    }

    #[derive(Deserialize)]
    #[serde(remote = "Content", rename_all = "snake_case", deny_unknown_fields)]
    enum ContentShape {
        Template {
            name: String,
            #[serde(default)]
            language: Option<String>,
            #[serde(default)]
            variables: Vec<Variable>,
        },
        Text {
            #[serde(default)]
            subject: Option<String>,
            text: String,
            #[serde(default)]
            html: Option<String>,
        },
        Blocks {
            #[serde(default)]
            subject: Option<String>,
            body: Vec<Block>,
        },
    }

    #[derive(Deserialize)]
    #[serde(
        remote = "NoticeContent",
        rename_all = "snake_case",
        deny_unknown_fields
    )]
    enum NoticeContentShape {
        Text {
            subject: String,
            text: String,
            #[serde(default)]
            html: Option<String>,
        },
        Blocks {
            subject: String,
            body: Vec<Block>,
        },
    }

    #[derive(Deserialize)]
    #[serde(remote = "Block", rename_all = "snake_case", deny_unknown_fields)]
    enum BlockShape {
        Heading { text: String },
        Paragraph { text: String },
        Table { rows: Vec<Row> },
        Button { label: String, url: String },
    }

    /// Reads `$ty` through its mirror `$shape`, at the JSON given.
    macro_rules! through {
        ($ty:ty, $shape:literal) => {
            |json| {
                #[derive(Deserialize)]
                struct Shape(#[serde(with = $shape)] $ty);
                serde_path_to_error::deserialize(json).map(|Shape(read)| read)
            }
        };
    }

    impl<'de> Deserialize<'de> for Trigger {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            internally_tagged(deserializer, "on", through!(Trigger, "TriggerShape"))
        }
    }

    impl<'de> Deserialize<'de> for EventKey {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            externally_tagged(
                deserializer,
                &["subject", "body"],
                through!(EventKey, "EventKeyShape"),
            )
        }
    }

    impl<'de> Deserialize<'de> for Action {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            internally_tagged(deserializer, "do", |mut json| {
                if let Some(notify) = json.get_mut("notify") {
                    written_before(notify);
                }
                through!(Action, "ActionShape")(json)
            })
        }
    }

    /// A notice as it was written before it took a message's content, a
    /// `title` and a `body`, as the content it is: a text whose subject is
    /// the title. One with its content is left as it is.
    fn written_before(notify: &mut serde_json::Value) {
        let Some(map) = notify.as_object_mut() else {
            return;
        };
        if map.contains_key("content") || !(map.contains_key("title") || map.contains_key("body")) {
            return;
        }
        let mut text = serde_json::Map::new();
        if let Some(title) = map.remove("title") {
            text.insert("subject".into(), title);
        }
        if let Some(body) = map.remove("body") {
            text.insert("text".into(), body);
        }
        map.insert(
            "content".into(),
            serde_json::json!({ "text": serde_json::Value::Object(text) }),
        );
    }

    impl<'de> Deserialize<'de> for Content {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            externally_tagged(
                deserializer,
                &["template", "text", "blocks"],
                through!(Content, "ContentShape"),
            )
        }
    }

    impl<'de> Deserialize<'de> for NoticeContent {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            externally_tagged(
                deserializer,
                &["text", "blocks"],
                through!(NoticeContent, "NoticeContentShape"),
            )
        }
    }

    impl<'de> Deserialize<'de> for Block {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            internally_tagged(deserializer, "block", through!(Block, "BlockShape"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_written_with_a_title_and_a_body_reads_as_its_content() {
        let before: Action = serde_json::from_value(serde_json::json!({
            "do": "notify", "audience": "sales", "title": "{{name}}", "body": "owes"
        }))
        .unwrap();
        assert_eq!(before, Action::notify("sales", "{{name}}", "owes"));
        assert_eq!(
            serde_json::to_value(&before).unwrap(),
            serde_json::json!({
                "do": "notify", "audience": "sales",
                "content": {"text": {"subject": "{{name}}", "text": "owes"}}
            })
        );
        for refused in [
            serde_json::json!({"do": "notify", "audience": "a", "title": "t"}),
            serde_json::json!({"do": "notify", "audience": "a", "title": "t", "body": "b",
                "content": {"text": {"text": "b"}}}),
            serde_json::json!({"do": "notify", "audience": "a"}),
        ] {
            assert!(
                serde_json::from_value::<Action>(refused.clone()).is_err(),
                "{refused}"
            );
        }
        let blocks: Content = serde_json::from_value(serde_json::json!({"blocks": {"body": [
            {"block": "heading", "text": "a"},
            {"block": "table", "rows": [{"label": "l", "value": "v"}]},
            {"block": "button", "label": "b", "url": "https://a.b"}
        ]}}))
        .unwrap();
        assert_eq!(
            blocks,
            Content::Blocks {
                subject: None,
                body: vec![
                    Block::Heading { text: "a".into() },
                    Block::Table {
                        rows: vec![Row::new("l", "v")]
                    },
                    Block::Button {
                        label: "b".into(),
                        url: "https://a.b".into()
                    },
                ],
            }
        );
        let unknown = serde_json::from_value::<Content>(serde_json::json!({"blocks": {"body": [
            {"block": "image", "src": "x"}
        ]}}));
        assert!(unknown.is_err());
    }

    #[test]
    fn a_schedule_is_written_as_it_reads() {
        assert_eq!(
            "every 15m".parse(),
            Ok(Schedule::Every(Interval::minutes(15)))
        );
        let daily: Schedule = "daily 09:00 18:30".parse().unwrap();
        assert_eq!(daily.to_string(), "daily 09:00 18:30");
        for refused in [
            "",
            "every",
            "every 30s",
            "every 1h 2h",
            "daily",
            "daily 9:00",
            "daily 24:00",
            "daily 09:00 09:00",
            "hourly",
            "daily mon",
            "daily mon mon 09:00",
            "daily 09:00 mon",
            "daily monday 09:00",
            "every 15m mon",
        ] {
            assert!(refused.parse::<Schedule>().is_err(), "{refused}");
        }
    }

    #[test]
    fn a_daily_schedule_names_its_weekdays_unless_it_runs_on_all() {
        let three: Schedule = "daily fri mon wed 09:00 18:30".parse().unwrap();
        assert_eq!(
            three,
            Schedule::Daily {
                days: Weekdays::of([Weekday::Monday, Weekday::Wednesday, Weekday::Friday]),
                times: vec!["09:00".parse().unwrap(), "18:30".parse().unwrap()],
            }
        );
        assert_eq!(three.to_string(), "daily mon wed fri 09:00 18:30");
        assert_eq!(three.to_string().parse::<Schedule>(), Ok(three));
        let all: Schedule = "daily mon tue wed thu fri sat sun 09:00".parse().unwrap();
        assert_eq!(all, "daily 09:00".parse().unwrap());
        assert_eq!(all.to_string(), "daily 09:00");
        let none = Schedule::Daily {
            days: Weekdays::of([]),
            times: vec!["09:00".parse().unwrap()],
        };
        assert!(!none.is_valid(), "at least one day");
        assert_eq!(
            Weekdays::of([Weekday::Monday, Weekday::Sunday]).iso(),
            [1, 7]
        );
    }

    #[test]
    fn a_stored_sweep_without_fires_fires_on_entering() {
        let stored = serde_json::json!({"on": "sweep", "schedule": "daily 09:00"});
        let read: Trigger = crate::strict::read(stored.clone()).unwrap();
        assert_eq!(read, Trigger::sweep("daily 09:00".parse().unwrap()));
        assert!(read.fires_on_entering());
        assert_eq!(
            serde_json::to_value(&read).unwrap(),
            stored,
            "written as it was"
        );

        let every = serde_json::json!({
            "on": "sweep", "schedule": "daily mon 09:00", "fires": "every_run"
        });
        let read: Trigger = crate::strict::read(every.clone()).unwrap();
        assert_eq!(
            read,
            Trigger::sweep_every_run("daily mon 09:00".parse().unwrap())
        );
        assert!(!read.fires_on_entering());
        assert_eq!(serde_json::to_value(&read).unwrap(), every);
        let refused =
            serde_json::json!({"on": "sweep", "schedule": "daily 09:00", "fires": "often"});
        assert!(crate::strict::read::<Trigger>(refused).is_err());
    }

    #[test]
    fn quiet_hours_may_cross_midnight() {
        let night = QuietHours {
            from: "21:00".parse().unwrap(),
            to: "08:00".parse().unwrap(),
        };
        let minute = |t: &str| t.parse::<TimeOfDay>().unwrap().minutes();
        assert!(!night.contains(minute("20:59")));
        assert!(night.contains(minute("21:00")));
        assert!(night.contains(minute("00:00")));
        assert!(night.contains(minute("07:59")));
        assert!(!night.contains(minute("08:00")));
        let lunch = QuietHours {
            from: "13:00".parse().unwrap(),
            to: "14:00".parse().unwrap(),
        };
        assert!(lunch.contains(minute("13:30")) && !lunch.contains(minute("14:00")));
        assert!(!QuietHours {
            from: night.from,
            to: night.from
        }
        .is_valid());
    }

    #[test]
    fn a_rule_is_stored_as_json() {
        let rule = Definition::new(
            "customers",
            Trigger::Event {
                types: vec!["payment.recorded.v1".into()],
                key: EventKey::Body("/customer_id".into()),
            },
        )
        .condition("balance > 0.0")
        .ask(AiCondition::new("Does {{name}} promise to pay?", ["notes"], 0.8).extract(["date"]))
        .action(Action::FollowUp {
            after: Interval::days(3),
            recheck: None,
            then: vec![Action::Send {
                channel: Channel::WhatsApp,
                to: "{{phone}}".into(),
                content: Content::Template {
                    name: "reminder".into(),
                    language: Some("es_MX".into()),
                    variables: vec![Variable::new("1", "{{name}}")],
                },
            }],
        });
        let json = serde_json::to_value(&rule).unwrap();
        assert_eq!(json["trigger"]["on"], "event");
        assert_eq!(json["trigger"]["key"]["body"], "/customer_id");
        assert_eq!(json["actions"][0]["do"], "follow_up");
        assert_eq!(json["actions"][0]["after"], "3d");
        assert_eq!(json["actions"][0]["then"][0]["channel"], "whatsapp");
        assert_eq!(serde_json::from_value::<Definition>(json).unwrap(), rule);
        let unknown = serde_json::json!({
            "subject": "customers", "trigger": {"on": "manual"}, "actions": [], "colour": "red"
        });
        assert!(serde_json::from_value::<Definition>(unknown).is_err());
    }

    /// A rule with every shape a rule holds, each object of it at a path.
    fn every_shape() -> (serde_json::Value, Vec<&'static str>) {
        let rule = serde_json::json!({
            "subject": "customers",
            "trigger": {"on": "event", "types": ["payment.recorded.v1"], "key": {"body": "/id"}},
            "facts": [{"name": "ratio", "formula": {"divide": [
                {"aggregate": {"function": "count", "list": "orders_by_customer", "window": "30d", "time": "placed_at"}},
                {"number": 4.0}
            ]}}],
            "condition": "ratio > 1.0",
            "ask": {"question": "Is {{name}} upset?", "facts": ["name"], "threshold": 0.8},
            "guards": {"cooldown": "1d", "quiet_hours": {"from": "21:00", "to": "08:00"}},
            "actions": [
                {"do": "follow_up", "after": "3d", "then": [
                    {"do": "send", "channel": "whatsapp", "to": "{{phone}}", "content": {"template": {
                        "name": "reminder", "variables": [{"name": "1", "value": "{{name}}"}]
                    }}}
                ]},
                {"do": "approval", "audience": "sales", "title": "t", "message": "m", "expires": "1d", "then": [
                    {"do": "document", "kind": "statement", "then": [
                        {"do": "ask", "question": "q", "then": [
                            {"do": "notify", "audience": "sales", "title": "t", "body": "{{ai.answer}}"}
                        ]}
                    ]}
                ]},
                {"do": "send", "channel": "email", "to": "a@b.c", "content": {"text": {"text": "hi", "html": "<p>hi</p>"}}},
                {"do": "execute", "operation": "hold", "input": {"any": "key"}}
            ]
        });
        let objects = vec![
            "",
            "trigger",
            "facts[0]",
            "facts[0].formula.divide[0].aggregate",
            "ask",
            "guards",
            "guards.quiet_hours",
            "actions[0]",
            "actions[0].then[0]",
            "actions[0].then[0].content.template",
            "actions[0].then[0].content.template.variables[0]",
            "actions[1].then[0].then[0].then[0]",
            "actions[2].content.text",
            "actions[3]",
        ];
        (rule, objects)
    }

    /// `part` as a JSON pointer.
    fn pointer(part: &str) -> String {
        part.split(['.', '['])
            .filter(|s| !s.is_empty())
            .map(|s| format!("/{}", s.trim_end_matches(']')))
            .collect()
    }

    #[test]
    fn a_key_no_shape_has_is_refused_where_it_is() {
        let (rule, objects) = every_shape();
        assert!(Definition::from_json(rule.clone()).is_ok());
        for at in objects {
            let mut typo = rule.clone();
            typo.pointer_mut(&pointer(at)).unwrap()["widow"] = "30d".into();
            let refused = Definition::from_json(typo.clone()).unwrap_err();
            let part = if at.is_empty() {
                "widow".to_owned()
            } else {
                format!("{at}.widow")
            };
            assert_eq!(refused.part(), part, "{refused}");
            assert!(
                refused.reason().starts_with("unknown field `widow`"),
                "{refused}"
            );
            assert!(serde_json::from_value::<Definition>(typo).is_err(), "{at}");
        }
        let mut manual = rule.clone();
        manual["trigger"] = serde_json::json!({"on": "manual", "widow": "30d"});
        assert_eq!(
            Definition::from_json(manual).unwrap_err().part(),
            "trigger.widow"
        );
        // An execute's input is the operation's, any keys it has.
        let mut input = rule.clone();
        input["actions"][3]["input"]["widow"] = "30d".into();
        assert!(Definition::from_json(input).is_ok());
    }

    #[test]
    fn a_key_beside_a_variant_is_refused_where_it_is() {
        let (rule, _) = every_shape();
        for (at, key, reason) in [
            ("facts[0].formula", "widow", "unknown field `widow`"),
            (
                "facts[0].formula.divide[1]",
                "aggregate",
                "`number` is beside `aggregate`",
            ),
            ("trigger.key", "widow", "unknown field `widow`"),
            (
                "actions[0].then[0].content",
                "widow",
                "unknown field `widow`",
            ),
        ] {
            let mut typo = rule.clone();
            let value = if key == "aggregate" {
                serde_json::json!({})
            } else {
                "30d".into()
            };
            typo.pointer_mut(&pointer(at)).unwrap()[key] = value;
            let refused = Definition::from_json(typo).unwrap_err();
            let expected = if key == "aggregate" {
                format!("{at}.number")
            } else {
                format!("{at}.{key}")
            };
            assert_eq!(refused.part(), expected, "{refused}");
            assert!(refused.reason().starts_with(reason), "{refused}");
        }
    }

    #[test]
    fn each_code_of_what_does_not_read() {
        let (rule, _) = every_shape();
        let cases: [(&str, serde_json::Value, InvalidCode); 14] = [
            ("/colour", "red".into(), InvalidCode::UnknownKey),
            (
                "/trigger",
                serde_json::json!({"types": ["a"]}),
                InvalidCode::MissingKey,
            ),
            ("/actions/2/do", "shout".into(), InvalidCode::UnknownVariant),
            (
                "/actions/2/content",
                serde_json::json!({"text": {"text": "x"}, "template": {"name": "x"}}),
                InvalidCode::TwoVariants,
            ),
            ("/ask/threshold", "high".into(), InvalidCode::Malformed),
            ("/guards/cooldown", "0s".into(), InvalidCode::Interval),
            (
                "/facts/0/formula/divide/0/aggregate/window",
                "30x".into(),
                InvalidCode::Window,
            ),
            (
                "/trigger",
                serde_json::json!({"on": "sweep", "schedule": "every 30s"}),
                InvalidCode::Schedule,
            ),
            (
                "/guards/quiet_hours/from",
                "24:00".into(),
                InvalidCode::QuietHours,
            ),
            ("/actions/0/after", "soon".into(), InvalidCode::Interval),
            // What the caller wrote says nothing of what is wrong.
            (
                "/ask/threshold",
                "x` is no interval".into(),
                InvalidCode::Malformed,
            ),
            (
                "/guards/cooldown",
                "1x` is beside `y`: it is one of them, not both".into(),
                InvalidCode::Interval,
            ),
            (
                "/facts/0/formula/divide/0/aggregate/window",
                "x` is no schedule: write".into(),
                InvalidCode::Window,
            ),
            (
                "/actions/0/do",
                "x` is no interval".into(),
                InvalidCode::UnknownVariant,
            ),
        ];
        for (at, value, code) in cases {
            let mut typo = rule.clone();
            match typo.pointer_mut(at) {
                Some(place) => *place = value,
                None => typo["colour"] = value,
            }
            let refused = Definition::from_json(typo).unwrap_err();
            assert_eq!(refused.code(), code, "{at}: {refused}");
        }
    }

    #[test]
    fn what_does_not_read_is_refused_where_it_is() {
        let (rule, _) = every_shape();
        let mut cases: Vec<(serde_json::Value, &str, &str)> = Vec::new();
        let mut edit = |change: &dyn Fn(&mut serde_json::Value), part, reason| {
            let mut typo = rule.clone();
            change(&mut typo);
            cases.push((typo, part, reason));
        };
        edit(
            &|r| r["actions"][1]["then"][0]["then"][0]["then"][0]["do"] = "shout".into(),
            "actions[1].then[0].then[0].then[0].do",
            "unknown variant `shout`",
        );
        edit(
            &|r| {
                drop(
                    r["actions"][0]["then"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("to"),
                )
            },
            "actions[0].then[0].to",
            "missing field `to`",
        );
        edit(
            &|r| drop(r["trigger"].as_object_mut().unwrap().remove("on")),
            "trigger.on",
            "missing field `on`",
        );
        edit(
            &|r| drop(r.as_object_mut().unwrap().remove("actions")),
            "actions",
            "missing field `actions`",
        );
        edit(
            &|r| r["ask"]["threshold"] = "high".into(),
            "ask.threshold",
            "invalid type",
        );
        edit(
            &|r| r["facts"][0]["formula"]["divide"][0]["aggregate"]["window"] = "30x".into(),
            "facts[0].formula.divide[0].aggregate.window",
            "`30x` is no window",
        );
        edit(
            &|r| r["actions"][0]["after"] = "soon".into(),
            "actions[0].after",
            "`soon`",
        );
        for (typo, part, reason) in cases {
            let refused = Definition::from_json(typo).unwrap_err();
            assert_eq!(refused.part(), part, "{refused}");
            assert!(refused.reason().contains(reason), "{refused}");
        }
    }
}
