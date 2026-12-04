use super::Interval;
use crate::Formula;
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
/// let rule = Definition::new("customers", Trigger::Sweep { schedule: "daily 09:00".parse().unwrap() })
///     .condition("days_overdue > 0")
///     .guards(Guards::default().cooldown(Interval::days(7)).max_per_run(500))
///     .action(Action::Notify {
///         audience: "collections".into(),
///         title: "{{name}} is overdue".into(),
///         body: "{{name}} owes {{balance}}.".into(),
///     })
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

fn utc() -> String {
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

/// What sets a rule off. Any rule also runs when it is asked to
/// ([`Engine::run`](super::Engine::run)).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "on", rename_all = "snake_case", deny_unknown_fields)]
#[non_exhaustive]
pub enum Trigger {
    /// An event of one of these types (its `ce-type`, as `order.placed.v1`),
    /// about the rows its key names.
    Event {
        /// The event types it listens to.
        types: Vec<String>,
        /// Where the event names the rows it is about.
        #[serde(default)]
        key: EventKey,
    },
    /// A sweep of every row, on a schedule, that fires for a row when the
    /// condition becomes true of it: once each time it enters the state,
    /// not at every sweep it stays in it.
    Sweep {
        /// When it sweeps.
        schedule: Schedule,
    },
    /// Only when asked to.
    Manual,
}

/// Where an event names the rows of the subject it is about: a value of the
/// subject's primary key, which has one column, or a list of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[non_exhaustive]
pub enum EventKey {
    /// The event's subject, its CloudEvents `subject` attribute (`ce-subject`).
    #[default]
    Subject,
    /// The value at a JSON pointer of its body (`/order_id`, `/ids`): a
    /// string or a number, or a list of them.
    Body(String),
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
    /// At these times of each day, in the rule's time zone: `daily 09:00`,
    /// `daily 08:00 14:00`.
    Daily(Vec<TimeOfDay>),
}

/// Text that is no [`Schedule`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no schedule: write `every <interval>` (`every 15m`, one minute at least) or `daily` and times of day (`daily 09:00 18:30`)")]
pub struct ScheduleError(String);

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
            Some("daily") => Schedule::Daily(
                words
                    .map(str::parse)
                    .collect::<Result<_, _>>()
                    .map_err(|_| error())?,
            ),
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
            Schedule::Daily(times) => {
                let mut sorted = times.clone();
                sorted.sort();
                sorted.dedup();
                !times.is_empty() && times.len() <= Self::MOST_TIMES && sorted.len() == times.len()
            }
        }
    }
}

impl fmt::Display for Schedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Schedule::Every(interval) => write!(f, "every {interval}"),
            Schedule::Daily(times) => {
                f.write_str("daily")?;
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
    /// The least confidence, from 0 to 1, of a yes that fires.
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
#[non_exhaustive]
pub enum Action {
    /// A notice to people of the application, delivered by its
    /// [`Notifier`](super::Notifier).
    Notify {
        /// Who: a name the notifier knows (a role, a group, a user).
        audience: String,
        /// Its title.
        title: String,
        /// Its text.
        body: String,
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
        #[serde(default)]
        then: Vec<Action>,
    },
    /// A question to the AI, telling it `facts`; `then` has its answer,
    /// `{{ai.answer}}`.
    Ask {
        /// The question; a `{{path}}` in it is one of `facts`.
        question: String,
        /// The facts the AI is told, by path.
        #[serde(default)]
        facts: Vec<String>,
        /// What runs with the answer.
        #[serde(default)]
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

/// What a message says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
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
        #[serde(default)]
        variables: Vec<Variable>,
    },
    /// Text written in the rule.
    Text {
        /// The subject, for an email.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<String>,
        /// The text.
        text: String,
    },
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

#[cfg(test)]
mod tests {
    use super::*;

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
        ] {
            assert!(refused.parse::<Schedule>().is_err(), "{refused}");
        }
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
}
