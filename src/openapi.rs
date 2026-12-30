//! The schemas of what an application's HTTP API takes and answers of the
//! engine, for its OpenAPI document: `utoipa::ToSchema` for a rule
//! ([`Definition`]), what an editor saves ([`Saving`]), a rule as it is now
//! ([`Rule`]) and each version of it ([`Version`]), why one is refused
//! ([`Invalid`]), a rule the AI drafted ([`DraftDefinition`]), and every
//! type they hold.
//!
//! Each schema is named `Automation…`, so that it does not take the place
//! of one of the application's. Every type and property is described for a
//! reader who knows nothing of the crate; every text, number and list sent
//! is bounded as the engine checks it; a trigger (`on`) and an action (`do`)
//! are a `oneOf` of named alternatives with a discriminator mapping each tag
//! to one. A formula and a message's content, whose JSON is an object of
//! one key, the variant, are objects of exactly one of their properties;
//! an event's key is the text `subject` or an object with a `body`.
//!
//! An operation's input is the operation's: by default any JSON within the
//! bounds, an object of free keys among it. An application whose document
//! is to have none says its operations' inputs with [`OperationInputs`].

use crate::engine::check::{
    DEEPEST, LONGEST_TEXT, MOST_ACTIONS, MOST_FACTS, MOST_LISTED, MOST_TERMS,
};
use crate::engine::interval::LONGEST;
use crate::engine::{
    Action, AiCondition, Block, CalculatedFact, Channel, Content, Definition, DraftDefinition,
    EventKey, Existing, Guards, Interval, Invalid, InvalidCode, NoticeContent, QuietHours, Renamed,
    Rule, RuleId, RuleStatus, Saving, Schedule, SharedFact, SweepFires, TimeOfDay, Trigger,
    Unlisted, UnlistedKind, Variable, Version, WaitingApproval,
};
use crate::{Aggregation, Formula, Function, Thresholds, Window};
use std::borrow::Cow;
use utoipa::openapi::schema::{
    AdditionalProperties, AnyOfBuilder, ArrayBuilder, Discriminator, KnownFormat, Object,
    ObjectBuilder, OneOfBuilder, Schema, SchemaFormat, SchemaType, Type,
};
use utoipa::openapi::{OpenApi, Ref, RefOr};
use utoipa::{Modify, PartialSchema, ToSchema};

/// The schemas a document holds, by name.
type Schemas = Vec<(String, RefOr<Schema>)>;

const TRIGGER_EVENT: &str = "AutomationEventTrigger";
const TRIGGER_SWEEP: &str = "AutomationSweepTrigger";
const TRIGGER_MANUAL: &str = "AutomationManualTrigger";
const ACTION_NOTIFY: &str = "AutomationNotifyAction";
const ACTION_SEND: &str = "AutomationSendAction";
const ACTION_EXECUTE: &str = "AutomationExecuteAction";
const ACTION_DOCUMENT: &str = "AutomationDocumentAction";
const ACTION_ASK: &str = "AutomationAskAction";
const ACTION_FOLLOW_UP: &str = "AutomationFollowUpAction";
const ACTION_APPROVAL: &str = "AutomationApprovalAction";
const TEMPLATE_CONTENT: &str = "AutomationTemplateContent";
const TEXT_CONTENT: &str = "AutomationTextContent";
const BLOCKS_CONTENT: &str = "AutomationBlocksContent";
const NOTICE_TEXT_CONTENT: &str = "AutomationNoticeTextContent";
const NOTICE_BLOCKS_CONTENT: &str = "AutomationNoticeBlocksContent";
const BLOCK_HEADING: &str = "AutomationHeadingBlock";
const BLOCK_PARAGRAPH: &str = "AutomationParagraphBlock";
const BLOCK_TABLE: &str = "AutomationTableBlock";
const BLOCK_BUTTON: &str = "AutomationButtonBlock";
const ROW: &str = "AutomationRow";
const OPERATION_INPUT: &str = "AutomationOperationInput";
const AI_CONDITION: &str = "AutomationAiCondition";
const DRAFT_AI_CONDITION: &str = "AutomationDraftAiCondition";

/// The schemas of a rule a draft has its own of, `AutomationDraft…`: those
/// that hold a text or a list a draft leaves empty, and those that name
/// them.
const DRAFTED: [&str; 27] = [
    "AutomationDefinition",
    "AutomationTrigger",
    TRIGGER_EVENT,
    AI_CONDITION,
    "AutomationAction",
    ACTION_NOTIFY,
    ACTION_SEND,
    ACTION_EXECUTE,
    ACTION_DOCUMENT,
    ACTION_ASK,
    ACTION_FOLLOW_UP,
    ACTION_APPROVAL,
    "AutomationContent",
    TEMPLATE_CONTENT,
    TEXT_CONTENT,
    BLOCKS_CONTENT,
    "AutomationNoticeContent",
    NOTICE_TEXT_CONTENT,
    NOTICE_BLOCKS_CONTENT,
    "AutomationBlock",
    BLOCK_HEADING,
    BLOCK_PARAGRAPH,
    BLOCK_TABLE,
    BLOCK_BUTTON,
    ROW,
    "AutomationVariable",
    OPERATION_INPUT,
];

/// A name a fact or a field the AI extracts has.
const NAME: &str = "^[A-Za-z_][A-Za-z0-9_]*$";
/// A fact path: names joined by dots.
const PATH: &str = r"^[A-Za-z_][A-Za-z0-9_]*(\.[A-Za-z_][A-Za-z0-9_]*)*$";
/// A time of day, to the minute, unanchored.
const TIME: &str = "(?:[01][0-9]|2[0-3]):[0-5][0-9]";
/// An event type: printable ASCII without spaces.
const EVENT_TYPE: &str = "^[!-~]{1,255}$";
/// A JSON pointer: empty, or from `/`.
const POINTER: &str = "^$|^/";

/// A pattern of the whole numbers from `least` to `most`, written with no
/// leading zero.
fn numbers(least: u64, most: u64) -> String {
    let mut parts = Vec::new();
    let mut from = least;
    while from <= most {
        let top = (10u64.pow(from.to_string().len() as u32) - 1).min(most);
        parts.push(same_length(&from.to_string(), &top.to_string()));
        from = top + 1;
    }
    format!("(?:{})", parts.join("|"))
}

/// A pattern of the numbers from `low` to `high`, written with as many
/// digits.
fn same_length(low: &str, high: &str) -> String {
    let (first, rest) = (low.as_bytes()[0] as char, low.len() - 1);
    let last = high.as_bytes()[0] as char;
    let any = match rest {
        0 => String::new(),
        1 => "[0-9]".to_owned(),
        n => format!("[0-9]{{{n}}}"),
    };
    let digits = |from: char, to: char| {
        if from == to {
            from.to_string()
        } else {
            format!("[{from}-{to}]")
        }
    };
    if low[1..].bytes().all(|b| b == b'0') && high[1..].bytes().all(|b| b == b'9') {
        return format!("{}{any}", digits(first, last));
    }
    if first == last {
        return format!("{first}(?:{})", same_length(&low[1..], &high[1..]));
    }
    let mut parts = vec![format!(
        "{first}(?:{})",
        same_length(&low[1..], &"9".repeat(rest))
    )];
    if (last as u8) - (first as u8) > 1 {
        let (next, before) = ((first as u8 + 1) as char, (last as u8 - 1) as char);
        parts.push(format!("{}{any}", digits(next, before)));
    }
    parts.push(format!(
        "{last}(?:{})",
        same_length(&"0".repeat(rest), &high[1..])
    ));
    parts.join("|")
}

/// An interval of `least` seconds at least and ten years at most, as a
/// number of a unit: leading zeros, then the number.
fn interval_of(least: u64) -> String {
    let units = [("s", 1), ("m", 60), ("h", 60 * 60), ("d", 24 * 60 * 60)];
    let each: Vec<String> = units
        .iter()
        .map(|(unit, seconds)| {
            format!(
                "{}{unit}",
                numbers(least.div_ceil(*seconds).max(1), LONGEST / seconds)
            )
        })
        .collect();
    format!("0*(?:{})", each.join("|"))
}

/// `#/components/schemas/<name>`.
fn location(name: &str) -> String {
    format!("#/components/schemas/{name}")
}

/// A reference to the schema `name`, described where it is used.
fn to(name: &str, description: &str) -> RefOr<Schema> {
    let mut reference = Ref::from_schema_name(name);
    reference.description = description.to_owned();
    RefOr::Ref(reference)
}

/// [`to`] `T`'s schema.
fn of<T: ToSchema>(description: &str) -> RefOr<Schema> {
    to(&T::name(), description)
}

/// [`of`], or null.
fn or_null<T: ToSchema>(description: &str) -> RefOr<Schema> {
    OneOfBuilder::new()
        .item(Object::with_type(Type::Null))
        .item(Ref::from_schema_name(T::name()))
        .description(Some(description))
        .into()
}

/// Text of at least `least` characters and at most the longest.
fn text(least: usize, description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length((least > 0).then_some(least))
        .max_length(Some(LONGEST_TEXT))
        .description(Some(description))
}

/// Text the engine answers: as long as it was when it was saved.
fn said(least: usize, description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .min_length((least > 0).then_some(least))
        .description(Some(description))
}

/// [`said`], or null.
fn said_or_null(least: usize, description: &str) -> ObjectBuilder {
    said(least, description).schema_type(nullable(Type::String))
}

/// `ty`, or null.
fn nullable(ty: Type) -> SchemaType {
    SchemaType::Array(vec![ty, Type::Null])
}

/// [`text`], or null.
fn text_or_null(least: usize, description: &str) -> ObjectBuilder {
    text(least, description).schema_type(nullable(Type::String))
}

/// Text of the form `pattern`.
fn patterned(pattern: &str, description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .pattern(Some(pattern))
        .description(Some(description))
}

/// A list of `items`, from `least` to `most` of them.
fn list(
    items: impl Into<RefOr<Schema>>,
    least: usize,
    most: usize,
    description: &str,
) -> RefOr<Schema> {
    ArrayBuilder::new()
        .items(items.into())
        .min_items((least > 0).then_some(least))
        .max_items(Some(most))
        .description(Some(description))
        .into()
}

/// A whole number of 1 or more that fits 32 bits unsigned, or null.
fn most(description: &str) -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(nullable(Type::Integer))
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
        .minimum(Some(1))
        .maximum(Some(u32::MAX))
        .description(Some(description))
        .into()
}

/// An object of no other properties than those given it.
fn object(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Object)
        .additional_properties(Some(AdditionalProperties::<Schema>::FreeForm(false)))
        .description(Some(description))
}

/// The property `tag` of an alternative of a union: `value`, and nothing
/// else.
fn tag(object: ObjectBuilder, tag: &str, value: &str, description: &str) -> ObjectBuilder {
    object
        .property(
            tag,
            ObjectBuilder::new()
                .schema_type(Type::String)
                .enum_values(Some([value]))
                .description(Some(description)),
        )
        .required(tag)
}

/// A union of `alternatives`, each named and told apart by its `property`.
fn union(property: &str, alternatives: &[(&str, &str)], description: &str) -> RefOr<Schema> {
    let mut one_of = OneOfBuilder::new().description(Some(description));
    for (_, name) in alternatives {
        one_of = one_of.item(Ref::from_schema_name(*name));
    }
    one_of
        .discriminator(Some(Discriminator::with_mapping(
            property,
            alternatives
                .iter()
                .map(|(value, name)| (*value, location(name))),
        )))
        .into()
}

/// Adds the schema `name` to `schemas`, and then those it names, once.
fn add(schemas: &mut Schemas, name: &str, schema: fn() -> RefOr<Schema>, names: fn(&mut Schemas)) {
    if schemas.iter().any(|(n, _)| n == name) {
        return;
    }
    schemas.push((name.to_owned(), schema()));
    names(schemas);
}

/// [`add`] `T`'s schema.
fn add_type<T: ToSchema>(schemas: &mut Schemas) {
    add(schemas, &T::name(), T::schema, T::schemas);
}

/// `ToSchema` of `$ty` as the schema `$name`, made by `$schema`, naming
/// what `$names` adds.
macro_rules! component {
    ($ty:ty, $name:literal, $schema:expr, $names:expr) => {
        impl PartialSchema for $ty {
            fn schema() -> RefOr<Schema> {
                $schema()
            }
        }

        impl ToSchema for $ty {
            fn name() -> Cow<'static, str> {
                Cow::Borrowed($name)
            }

            fn schemas(schemas: &mut Schemas) {
                $names(schemas)
            }
        }
    };
}

fn none(_: &mut Schemas) {}

component!(
    Definition,
    "AutomationDefinition",
    definition,
    |s: &mut Schemas| {
        add_type::<Trigger>(s);
        add_type::<CalculatedFact>(s);
        add_type::<AiCondition>(s);
        add_type::<Guards>(s);
        add_type::<Action>(s);
    }
);

fn definition() -> RefOr<Schema> {
    object(
        "A rule, as data: the subject it is about, what sets it off, the condition a row of the \
         subject must meet, a question to the AI, the limits on how often it acts, and what it \
         does for each row it fires for. Each save of a rule is a version of it.",
    )
    .property(
        "subject",
        text(
            1,
            "The subject the rule is about: a table or view of the application's catalogue, by \
             its name, that has a primary key. Each run is about rows of it.",
        ),
    )
    .required("subject")
    .property("trigger", of::<Trigger>("What sets the rule off."))
    .required("trigger")
    .property(
        "facts",
        list(
            Ref::from_schema_name(CalculatedFact::name()),
            0,
            MOST_FACTS,
            &format!(
                "The rule's own calculated facts, at most {MOST_FACTS}: each a fact of the \
                 subject, by its name, for this rule alone. Its condition, its question to the AI \
                 and its texts name them as any other fact. None when absent."
            ),
        ),
    )
    .property(
        "condition",
        text_or_null(
            1,
            "The condition a row must meet for the rule to fire: a CEL expression about a row \
             of the subject, its fields and facts by their paths (`days_overdue > 0 && \
             customer.vip`). Every row meets an absent one.",
        ),
    )
    .property(
        "ask",
        or_null::<AiCondition>(
            "A yes-or-no question to the AI, asked only of the rows that meet the condition. \
             None when absent.",
        ),
    )
    .property(
        "guards",
        of::<Guards>("How often the rule may act. Nothing limits it when absent."),
    )
    .property(
        "actions",
        list(
            Ref::from_schema_name(Action::name()),
            1,
            MOST_ACTIONS,
            &format!(
                "What the rule does for each row it fires for, in order, each action a job of \
                 its own. At least one; at most {MOST_ACTIONS} in the whole rule, those that run \
                 after another included, nested at most {DEEPEST} deep."
            ),
        ),
    )
    .required("actions")
    .property(
        "time_zone",
        text(
            1,
            "The time zone of the rule's schedule, its quiet hours and the days its facts' \
             windows count: a zone name the database knows (`America/Mexico_City`) or an ISO \
             8601 offset (`-06:00`). UTC when absent.",
        )
        .default(Some("UTC".into())),
    )
    .into()
}

component!(
    DraftDefinition,
    "AutomationDraftDefinition",
    draft_definition,
    draft_schemas
);

/// The draft's name of the rule's schema `name`: `AutomationDraftAction`
/// of `AutomationAction`.
fn draft_name(name: &str) -> String {
    format!(
        "AutomationDraft{}",
        name.strip_prefix("Automation").unwrap_or(name)
    )
}

/// `schema`, a rule's, as a draft's: no text or list of it has a least
/// length, and what it names that a draft has its own of is the draft's.
fn drafted(schema: RefOr<Schema>) -> RefOr<Schema> {
    fn blank(value: &mut serde_json::Value) {
        use serde_json::Value;
        match value {
            Value::Object(map) => {
                map.remove("minLength");
                map.remove("minItems");
                map.values_mut().for_each(blank);
            }
            Value::Array(items) => items.iter_mut().for_each(blank),
            Value::String(text) => {
                let named = text.strip_prefix("#/components/schemas/");
                if let Some(name) = named.filter(|n| DRAFTED.contains(n)) {
                    *text = location(&draft_name(name));
                }
            }
            _ => {}
        }
    }
    let mut json = serde_json::to_value(schema).expect("a schema is JSON");
    blank(&mut json);
    serde_json::from_value(json).expect("a schema reads back")
}

/// The schemas a draft names: the draft's own of those a rule has that
/// hold what a draft leaves empty, and the rule's of the rest.
fn draft_schemas(schemas: &mut Schemas) {
    let mut rule = Schemas::new();
    Definition::schemas(&mut rule);
    for (name, schema) in rule {
        // The draft's own is its type's, described as a draft.
        if name == Definition::name() {
            continue;
        }
        let (name, schema) = if DRAFTED.contains(&name.as_str()) {
            (draft_name(&name), drafted(schema))
        } else {
            (name, schema)
        };
        if !schemas.iter().any(|(n, _)| *n == name) {
            schemas.push((name, schema));
        }
    }
}

fn draft_definition() -> RefOr<Schema> {
    let RefOr::T(Schema::Object(mut draft)) = drafted(definition()) else {
        unreachable!("a rule's schema is an object")
    };
    draft.description = Some(
        "A rule as the AI drafted it from a person's description, for the person to complete: \
         never saved, never active. It is a rule's JSON, but that a text or a list is empty \
         where the person still has something to say — who to tell, which template, the event \
         types — each such part said among what the draft lacks; and that its limits and its \
         time zone are absent when the description states none."
            .to_owned(),
    );
    let mut describe = |property: &str, description: &str| match draft.properties.get_mut(property)
    {
        Some(RefOr::T(Schema::Object(object))) => {
            object.description = Some(description.to_owned());
            object.default = None;
        }
        Some(RefOr::T(Schema::Array(list))) => list.description = Some(description.to_owned()),
        Some(RefOr::Ref(reference)) => description.clone_into(&mut reference.description),
        _ => unreachable!("a rule has `{property}`"),
    };
    describe(
        "subject",
        "The subject the rule is about: a table or view of the application's catalogue, by its \
         name. Empty when the AI named none there is, and then so is the rest of the draft.",
    );
    describe(
        "actions",
        &format!(
            "What the rule does for each row it fires for, in order; none yet when the \
             description says nothing the application can do. At most {MOST_ACTIONS} in the \
             whole rule, nested at most {DEEPEST} deep."
        ),
    );
    describe(
        "time_zone",
        "The time zone the description states, as a rule has one: a zone name or an ISO 8601 \
         offset. Absent when it states none: the application's own, then.",
    );
    describe(
        "guards",
        "How often the rule may act, as the description states it: an object of no limit when \
         it says there is none. Absent when it states nothing of it: the application's own, \
         then.",
    );
    RefOr::T(Schema::Object(draft))
}

component!(Trigger, "AutomationTrigger", trigger, |s: &mut Schemas| {
    add(s, TRIGGER_EVENT, event_trigger, add_type::<EventKey>);
    add(s, TRIGGER_SWEEP, sweep_trigger, |s| {
        add_type::<Schedule>(s);
        add_type::<SweepFires>(s);
    });
    add(s, TRIGGER_MANUAL, manual_trigger, none);
});

fn trigger() -> RefOr<Schema> {
    union(
        "on",
        &[
            ("event", TRIGGER_EVENT),
            ("sweep", TRIGGER_SWEEP),
            ("manual", TRIGGER_MANUAL),
        ],
        "What sets a rule off, as `on` says: an event, a schedule, or nothing but a request. \
         Any rule also runs when it is asked to.",
    )
}

const ON: &str = "What sets the rule off.";

fn event_trigger() -> RefOr<Schema> {
    tag(
        object(
            "An event of one of the types listed, about the rows of the subject its key names: \
             the rule runs for each such event once, however often it is delivered.",
        ),
        "on",
        "event",
        ON,
    )
    .property(
        "types",
        list(
            patterned(
                EVENT_TYPE,
                "An event type, its CloudEvents `type` (`order.placed.v1`): printable ASCII \
                 without spaces, of 255 bytes at most.",
            ),
            1,
            MOST_LISTED,
            &format!("The event types it listens to: at least one, at most {MOST_LISTED}."),
        ),
    )
    .required("types")
    .property(
        "key",
        of::<EventKey>(
            "Where the event names the rows it is about. The event's subject when absent.",
        ),
    )
    .into()
}

fn sweep_trigger() -> RefOr<Schema> {
    tag(
        object(
            "A sweep of every row of the subject on a schedule, which fires for a row when the \
             condition becomes true of it — once each time it does, not at every sweep it stays \
             true — or, as `fires` says, at every sweep it is true.",
        ),
        "on",
        "sweep",
        ON,
    )
    .property("schedule", of::<Schedule>("When it sweeps."))
    .required("schedule")
    .property(
        "fires",
        of::<SweepFires>("Which rows it fires for; `entering` when left out."),
    )
    .into()
}

fn manual_trigger() -> RefOr<Schema> {
    tag(
        object("Nothing but a request: the rule runs only when it is asked to."),
        "on",
        "manual",
        ON,
    )
    .into()
}

component!(EventKey, "AutomationEventKey", event_key, none);

fn event_key() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(SchemaType::Array(vec![Type::String, Type::Object]))
        .description(Some(
            "Where an event names the rows of the subject it is about, each by a value of the \
             subject's primary key, which has one column: the text `subject`, the event's \
             CloudEvents `subject`; or an object whose `body` is a JSON pointer into the event's \
             data (`/order_id`, `/ids`), at which is a string or a number, or a list of them.",
        ))
        .pattern(Some("^subject$"))
        .property(
            "body",
            patterned(
                POINTER,
                "A JSON pointer into the event's data: empty for the whole of it, or from `/`.",
            )
            .max_length(Some(LONGEST_TEXT)),
        )
        .required("body")
        .additional_properties(Some(AdditionalProperties::<Schema>::FreeForm(false)))
        .into()
}

component!(SweepFires, "AutomationSweepFires", sweep_fires, none);

fn sweep_fires() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["entering", "every_run"]))
        .description(Some(
            "Which rows a sweep fires for: `entering`, each row the condition became true of \
             since the last sweep, once each time it does — those it was true of when the rule \
             was activated fire nothing, unless the activation asks for them; `every_run`, each row it is true of, \
             at every sweep, except a row whose earlier firing has not finished yet (a message \
             waiting for quiet hours, a wait, an approval): it fires again once that has, and \
             its run logs `repeated`.",
        ))
        .into()
}

component!(Schedule, "AutomationSchedule", schedule, none);

fn schedule() -> RefOr<Schema> {
    let most = Schedule::MOST_TIMES;
    patterned(
        &format!(
            r"^\s*(?:every\s+{}|daily(?:\s+(?:mon|tue|wed|thu|fri|sat|sun)){{0,7}}(?:\s+{TIME}){{1,{most}}})\s*$",
            interval_of(60)
        ),
        &format!(
            "When a sweep runs: `every` and an interval of one minute to 10 years, counted from \
             midnight UTC of 1 January 1970 whatever the rule's time zone (`every 15m`); or \
             `daily`, the days of the week it runs on when not every one (`mon`, `tue`, `wed`, \
             `thu`, `fri`, `sat`, `sun`, each once), and from 1 to {most} different times of \
             day, in the rule's time zone (`daily 09:00 18:30`, `daily mon wed fri 09:00`)."
        ),
    )
    .into()
}

component!(Interval, "AutomationInterval", interval, none);

fn interval() -> RefOr<Schema> {
    patterned(
        &format!("^{}$", interval_of(1)),
        "A length of time: a whole number and a unit, s, m, h or d (`90s`, `15m`, `24h`, `7d`), \
         from 1 second to 10 years. A day is 24 hours.",
    )
    .into()
}

component!(TimeOfDay, "AutomationTimeOfDay", time_of_day, none);

fn time_of_day() -> RefOr<Schema> {
    patterned(
        &format!("^{TIME}$"),
        "A time of day, to the minute, from `00:00` to `23:59`.",
    )
    .into()
}

component!(Guards, "AutomationGuards", guards, |s: &mut Schemas| {
    add_type::<Interval>(s);
    add_type::<QuietHours>(s);
});

fn guards() -> RefOr<Schema> {
    object("How often a rule may act. Each limit is absent when it does not apply.")
        .property(
            "cooldown",
            or_null::<Interval>(
                "How long after the rule fired for a row it does not fire for that row again, \
                 whatever sets it off.",
            ),
        )
        .property(
            "max_per_hour",
            most("How many times the rule fires in the last hour, at most, over every row."),
        )
        .property(
            "max_per_run",
            most(
                "How many rows one run fires for, at most: a sweep that finds more stops there, \
                 and the rest fire at the next one.",
            ),
        )
        .property(
            "quiet_hours",
            or_null::<QuietHours>(
                "When a message the rule sends waits rather than goes: it goes once they are \
                 over.",
            ),
        )
        .into()
}

component!(
    QuietHours,
    "AutomationQuietHours",
    quiet_hours,
    |s: &mut Schemas| {
        add_type::<TimeOfDay>(s);
    }
);

fn quiet_hours() -> RefOr<Schema> {
    object(
        "The hours from `from` to `to` of each day, in the rule's time zone: across midnight \
         when `to` is earlier (`21:00` to `08:00`). They end at another time than they start.",
    )
    .property("from", of::<TimeOfDay>("When they start."))
    .required("from")
    .property("to", of::<TimeOfDay>("When they end."))
    .required("to")
    .into()
}

component!(AiCondition, "AutomationAiCondition", ai_condition, none);

fn ai_condition() -> RefOr<Schema> {
    object(
        "A yes-or-no question to the AI about a row that meets the rule's condition, and the \
         least confidence of a yes for the rule to fire.",
    )
    .property(
        "question",
        text(
            1,
            "The question, in plain words. `{{path}}` puts in it a fact of those the AI is told, \
             and of no other.",
        ),
    )
    .required("question")
    .property(
        "facts",
        list(
            patterned(
                PATH,
                "A fact of the subject, by its path (`customer.name`).",
            ),
            0,
            MOST_LISTED,
            &format!(
                "The facts the AI is told, by their paths, at most {MOST_LISTED}: only these \
                 leave the database. None when absent."
            ),
        ),
    )
    .property(
        "fields",
        list(
            patterned(
                NAME,
                "A field's name: an ASCII letter or `_`, then letters, digits and `_`.",
            ),
            0,
            MOST_LISTED,
            &format!(
                "What the AI extracts when it answers yes (`date`, `amount`), each named once, at \
                 most {MOST_LISTED}: the actions say each as `{{{{ai.<name>}}}}`. None when \
                 absent."
            ),
        ),
    )
    .property("threshold", threshold(Thresholds::ANY))
    .required("threshold")
    .into()
}

/// An AI condition's threshold, one of `thresholds`.
fn threshold(thresholds: Thresholds) -> ObjectBuilder {
    let Thresholds { least, most, .. } = thresholds;
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Double)))
        .minimum(Some(least))
        .maximum(Some(most))
        .description(Some(format!(
            "The least confidence of a yes that fires, from {least} to {most}."
        )))
}

component!(Action, "AutomationAction", action, |s: &mut Schemas| {
    add(s, ACTION_NOTIFY, notify, add_type::<NoticeContent>);
    add(s, ACTION_SEND, send, |s| {
        add_type::<Channel>(s);
        add_type::<Content>(s);
    });
    add(s, ACTION_EXECUTE, execute, |s| {
        add(s, OPERATION_INPUT, operation_input, none);
    });
    add(s, ACTION_DOCUMENT, document, none);
    add(s, ACTION_ASK, ask, none);
    add(s, ACTION_FOLLOW_UP, follow_up, add_type::<Interval>);
    add(s, ACTION_APPROVAL, approval, add_type::<Interval>);
});

fn action() -> RefOr<Schema> {
    union(
        "do",
        &[
            ("notify", ACTION_NOTIFY),
            ("send", ACTION_SEND),
            ("execute", ACTION_EXECUTE),
            ("document", ACTION_DOCUMENT),
            ("ask", ACTION_ASK),
            ("follow_up", ACTION_FOLLOW_UP),
            ("approval", ACTION_APPROVAL),
        ],
        "What a rule does for a row it fires for, as `do` says. Each action is a durable job: \
         retried when it fails for a while, set aside when it fails for good, and never run \
         twice for one firing. A text may hold `{{path}}`, a fact of the row as it was when the \
         rule fired — `{{path | format}}` writes it as `number`, `money` or `percent` (a \
         number), or `date` or `datetime` (a timestamp), as the application writes those; \
         `{{ai.<field>}}`, what the AI extracted; and, in what runs after an action, what it \
         gave.",
    )
}

const DO: &str = "What the action does.";

/// An action of `kind`, described as `description`.
fn doing(kind: &str, description: &str) -> ObjectBuilder {
    tag(object(description), "do", kind, DO)
}

/// What runs after an action: `least` of them at least.
fn then(least: usize, description: &str) -> RefOr<Schema> {
    list(
        Ref::from_schema_name(Action::name()),
        least,
        MOST_ACTIONS,
        &format!(
            "{description} Each is an action as any other; the rule has {MOST_ACTIONS} at most \
             in all, nested at most {DEEPEST} deep."
        ),
    )
}

fn notify() -> RefOr<Schema> {
    doing(
        "notify",
        "A notice to people of the application, which the application delivers.",
    )
    .property(
        "audience",
        text(
            1,
            "Who: a name the application knows (a role, a group, a person).",
        ),
    )
    .required("audience")
    .property(
        "content",
        of::<NoticeContent>("What it says, written as a message is, with a title."),
    )
    .required("content")
    .into()
}

fn send() -> RefOr<Schema> {
    doing(
        "send",
        "A message to someone outside the application, through the channel the rule's owner \
         has set.",
    )
    .property("channel", of::<Channel>("The channel it goes by."))
    .required("channel")
    .property(
        "to",
        text(
            1,
            "The recipient: an email address, a phone number in E.164, or a chat channel.",
        ),
    )
    .required("to")
    .property("content", of::<Content>("What it says."))
    .required("content")
    .into()
}

fn execute() -> RefOr<Schema> {
    doing(
        "execute",
        "An operation of the application: a write it makes, by its name, with an input.",
    )
    .property(
        "operation",
        text(1, "The operation, by the name the application knows it."),
    )
    .required("operation")
    .property(
        "input",
        to(
            OPERATION_INPUT,
            "Its input, as the operation takes it: every text in it may hold `{{…}}`.",
        ),
    )
    .required("input")
    .into()
}

fn operation_input() -> RefOr<Schema> {
    let input = || Ref::from_schema_name(OPERATION_INPUT);
    AnyOfBuilder::new()
        .description(Some(format!(
            "The input of an operation of the application, as the operation takes it: JSON, \
             whose texts may hold `{{{{…}}}}`, each text of at most {LONGEST_TEXT} characters \
             and each list or object of at most {MOST_LISTED} items. The application checks it \
             against the operation; one that publishes its operations' inputs puts their schema \
             in place of this one."
        )))
        .item(
            ObjectBuilder::new()
                .schema_type(Type::Object)
                .max_properties(Some(MOST_LISTED))
                .property_names(Some(
                    ObjectBuilder::new()
                        .schema_type(Type::String)
                        .max_length(Some(LONGEST_TEXT)),
                ))
                .additional_properties(Some(input()))
                .description(Some("An object, its values inputs.")),
        )
        .item(
            ArrayBuilder::new()
                .items(input())
                .max_items(Some(MOST_LISTED))
                .description(Some("A list of inputs.")),
        )
        .item(text(0, "A text."))
        .item(
            ObjectBuilder::new()
                .schema_type(Type::Number)
                .minimum(Some(f64::MIN))
                .maximum(Some(f64::MAX))
                .description(Some("A number.")),
        )
        .item(
            ObjectBuilder::new()
                .schema_type(Type::Boolean)
                .description(Some("True or false.")),
        )
        .item(
            ObjectBuilder::new()
                .schema_type(Type::Null)
                .description(Some("Nothing.")),
        )
        .into()
}

fn document() -> RefOr<Schema> {
    doing(
        "document",
        "A document the application generates. What runs after it may say \
         `{{document.name}}` and `{{document.url}}`.",
    )
    .property(
        "kind",
        text(1, "Which document, by the name the application knows it."),
    )
    .required("kind")
    .property(
        "then",
        then(0, "What runs once it is generated. None when absent."),
    )
    .into()
}

fn ask() -> RefOr<Schema> {
    doing(
        "ask",
        "A question to the AI, telling it facts of the row. What runs after it may say its \
         answer, `{{ai.answer}}`.",
    )
    .property(
        "question",
        text(
            1,
            "The question. `{{path}}` puts in it a fact of those the AI is told, and of no \
             other.",
        ),
    )
    .required("question")
    .property(
        "facts",
        list(
            patterned(
                PATH,
                "A fact of the subject, by its path (`customer.name`).",
            ),
            0,
            MOST_LISTED,
            &format!(
                "The facts the AI is told, by their paths, at most {MOST_LISTED}. None when \
                 absent."
            ),
        ),
    )
    .property(
        "then",
        then(0, "What runs with the answer. None when absent."),
    )
    .into()
}

fn follow_up() -> RefOr<Schema> {
    doing(
        "follow_up",
        "A look again, a while after the rule fired: what runs after it runs if a condition \
         still holds of the row, read anew.",
    )
    .property("after", of::<Interval>("How long it waits."))
    .required("after")
    .property(
        "recheck",
        text_or_null(
            1,
            "The condition checked again, a CEL expression about a row of the subject; the \
             rule's own when absent.",
        ),
    )
    .property(
        "then",
        then(1, "What runs if it holds: at least one action."),
    )
    .required("then")
    .into()
}

fn approval() -> RefOr<Schema> {
    doing(
        "approval",
        "A request for a person's approval, noticed to an audience: what runs after it runs \
         once someone approves. Unanswered, it expires.",
    )
    .property(
        "audience",
        text(1, "Who may approve: a name the application knows."),
    )
    .required("audience")
    .property("title", text(1, "The request's title."))
    .required("title")
    .property("message", text(1, "What they are asked."))
    .required("message")
    .property(
        "expires",
        of::<Interval>("How long it waits for an answer."),
    )
    .required("expires")
    .property(
        "then",
        then(1, "What runs once approved: at least one action."),
    )
    .required("then")
    .into()
}

component!(Channel, "AutomationChannel", channel, none);

fn channel() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["email", "whatsapp", "chat"]))
        .description(Some(
            "The channel a message goes by: email, WhatsApp or a chat.",
        ))
        .into()
}

component!(Content, "AutomationContent", content, |s: &mut Schemas| {
    add(s, TEMPLATE_CONTENT, template_content, |s| {
        add_type::<Variable>(s)
    });
    add(s, TEXT_CONTENT, text_content, none);
    add(s, BLOCKS_CONTENT, blocks_content, add_type::<Block>);
});

fn content() -> RefOr<Schema> {
    object(
        "What a message says: an object of exactly one of its properties, `template`, `text` \
         or `blocks`.",
    )
    .property(
        "template",
        to(
            TEMPLATE_CONTENT,
            "A template the provider of the channel holds.",
        ),
    )
    .property("text", to(TEXT_CONTENT, "Text written in the rule."))
    .property(
        "blocks",
        to(
            BLOCKS_CONTENT,
            "Blocks written in the rule: HTML that reads on a phone for an email, text for \
             any other channel.",
        ),
    )
    .min_properties(Some(1))
    .max_properties(Some(1))
    .into()
}

component!(
    NoticeContent,
    "AutomationNoticeContent",
    notice_content,
    |s: &mut Schemas| {
        add(s, NOTICE_TEXT_CONTENT, notice_text_content, none);
        add(
            s,
            NOTICE_BLOCKS_CONTENT,
            notice_blocks_content,
            add_type::<Block>,
        );
    }
);

fn notice_content() -> RefOr<Schema> {
    object(
        "What a notice says: an object of exactly one of its properties, `text` or `blocks`, \
         each with the notice's title as its `subject`. Never a provider's template.",
    )
    .property("text", to(NOTICE_TEXT_CONTENT, "Text written in the rule."))
    .property(
        "blocks",
        to(
            NOTICE_BLOCKS_CONTENT,
            "Blocks written in the rule: HTML that reads on a phone, and text.",
        ),
    )
    .min_properties(Some(1))
    .max_properties(Some(1))
    .into()
}

fn template_content() -> RefOr<Schema> {
    object("A template the provider of a channel holds, with the values of its variables.")
        .property("name", text(1, "The template's name."))
        .required("name")
        .property(
            "language",
            text_or_null(
                0,
                "Its language (`es_MX`), when the provider asks for one. None when absent.",
            ),
        )
        .property(
            "variables",
            list(
                Ref::from_schema_name(Variable::name()),
                0,
                MOST_LISTED,
                &format!(
                    "Each variable it uses and its value, at most {MOST_LISTED}. None when absent."
                ),
            ),
        )
        .into()
}

fn text_content() -> RefOr<Schema> {
    text_written(object("Text written in the rule.").property(
        "subject",
        text_or_null(1, "The subject, for an email. None when absent."),
    ))
}

fn notice_text_content() -> RefOr<Schema> {
    text_written(
        object("Text written in the rule, with a title.")
            .property("subject", text(1, "The notice's title."))
            .required("subject"),
    )
}

/// `content` with a text and its HTML.
fn text_written(content: ObjectBuilder) -> RefOr<Schema> {
    content
        .property("text", text(1, "The text."))
        .property(
            "html",
            text_or_null(
                1,
                "An HTML version of the message, for an email: each `{{…}}` value is \
                 HTML-escaped when filled. None when absent.",
            ),
        )
        .required("text")
        .into()
}

fn blocks_content() -> RefOr<Schema> {
    blocks_written(
        object(
            "Blocks written in the rule, in order. An email gets them as HTML of one column \
             that reads on a phone, every value in it escaped, and as text beside it; any other \
             channel as the text: a blank line between blocks, a row as `label: value`, a \
             button as `label: url`.",
        )
        .property(
            "subject",
            text_or_null(1, "The subject, for an email. None when absent."),
        ),
    )
}

fn notice_blocks_content() -> RefOr<Schema> {
    blocks_written(
        object(
            "Blocks written in the rule, in order, with a title: HTML of one column that reads \
             on a phone, and text beside it, as a message's.",
        )
        .property("subject", text(1, "The notice's title."))
        .required("subject"),
    )
}

/// `content` with its blocks.
fn blocks_written(content: ObjectBuilder) -> RefOr<Schema> {
    content
        .property(
            "body",
            list(
                Ref::from_schema_name(Block::name()),
                1,
                MOST_LISTED,
                &format!("Its blocks, in order: at least one, at most {MOST_LISTED}."),
            ),
        )
        .required("body")
        .into()
}

component!(Block, "AutomationBlock", block, |s: &mut Schemas| {
    add(s, BLOCK_HEADING, heading_block, none);
    add(s, BLOCK_PARAGRAPH, paragraph_block, none);
    add(s, BLOCK_TABLE, table_block, |s| add(s, ROW, row, none));
    add(s, BLOCK_BUTTON, button_block, none);
});

fn block() -> RefOr<Schema> {
    union(
        "block",
        &[
            ("heading", BLOCK_HEADING),
            ("paragraph", BLOCK_PARAGRAPH),
            ("table", BLOCK_TABLE),
            ("button", BLOCK_BUTTON),
        ],
        "A part of a message written as blocks, as `block` says. Each text of it may hold \
         `{{…}}`, filled as any other.",
    )
}

const BLOCK: &str = "What the block is.";

fn heading_block() -> RefOr<Schema> {
    tag(object("A heading."), "block", "heading", BLOCK)
        .property("text", text(1, "Its text."))
        .required("text")
        .into()
}

fn paragraph_block() -> RefOr<Schema> {
    tag(object("A paragraph."), "block", "paragraph", BLOCK)
        .property(
            "text",
            text(1, "Its text: a line break in it is one in the message."),
        )
        .required("text")
        .into()
}

fn table_block() -> RefOr<Schema> {
    tag(
        object("Rows of a label and its value."),
        "block",
        "table",
        BLOCK,
    )
    .property(
        "rows",
        list(
            Ref::from_schema_name(ROW),
            1,
            MOST_LISTED,
            &format!("The rows, in order: at least one, at most {MOST_LISTED}."),
        ),
    )
    .required("rows")
    .into()
}

fn row() -> RefOr<Schema> {
    object("A row of a table: a label and its value.")
        .property("label", text(1, "What the value is."))
        .required("label")
        .property("value", text(1, "The value."))
        .required("value")
        .into()
}

fn button_block() -> RefOr<Schema> {
    tag(
        object("A link drawn as a button."),
        "block",
        "button",
        BLOCK,
    )
    .property("label", text(1, "What it says."))
    .required("label")
    .property(
        "url",
        text(
            1,
            "Where it goes: a link that is `https://`, `http://` or `mailto:` once filled.",
        ),
    )
    .required("url")
    .into()
}

component!(Variable, "AutomationVariable", variable, none);

fn variable() -> RefOr<Schema> {
    object("A template's variable, and its value.")
        .property(
            "name",
            text(
                1,
                "The variable, as the template names it (`1`, `name`): no other variable of the \
                 template has it.",
            ),
        )
        .required("name")
        .property("value", text(1, "Its value."))
        .required("value")
        .into()
}

component!(
    CalculatedFact,
    "AutomationCalculatedFact",
    calculated_fact,
    |s: &mut Schemas| {
        add_type::<Formula>(s);
    }
);

/// A calculated fact's name.
fn fact_name() -> ObjectBuilder {
    patterned(
        NAME,
        "Its name, beside the subject's fields: an ASCII letter or `_`, then letters, digits \
         and `_`; no word CEL reserves (`in`, `null`…) nor `now`; and no field, relation or \
         other fact of the subject has it.",
    )
}

fn calculated_fact() -> RefOr<Schema> {
    object(
        "A calculated fact of a rule's own: a name on the rule's subject, the value of a \
         formula for each of its rows.",
    )
    .property("name", fact_name())
    .required("name")
    .property("formula", of::<Formula>("What it is."))
    .required("formula")
    .into()
}

component!(Formula, "AutomationFormula", formula, |s: &mut Schemas| {
    add_type::<Aggregation>(s);
});

/// Two formulas, an operator's operands.
fn operands(description: &str) -> RefOr<Schema> {
    ArrayBuilder::new()
        .items(Ref::from_schema_name(Formula::name()))
        .min_items(Some(2))
        .max_items(Some(2))
        .description(Some(description))
        .into()
}

fn formula() -> RefOr<Schema> {
    object(&format!(
        "A calculated fact's formula: an aggregation, a field of the subject's row, a number, \
         or arithmetic between two formulas, as an object of exactly one of its properties. A \
         formula is {MOST_TERMS} aggregations, fields and numbers at most; a division by zero \
         has no value."
    ))
    .property("aggregate", of::<Aggregation>("An aggregation's value."))
    .property(
        "field",
        patterned(
            NAME,
            "A field of the subject's row, by its name: one of its own columns, a number where \
             arithmetic takes it.",
        )
        .max_length(Some(LONGEST_TEXT)),
    )
    .property(
        "number",
        ObjectBuilder::new()
            .schema_type(Type::Number)
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Double)))
            .minimum(Some(f64::MIN))
            .maximum(Some(f64::MAX))
            .description(Some("A number.")),
    )
    .property("add", operands("The sum of the two."))
    .property("subtract", operands("The first less the second."))
    .property("multiply", operands("The product of the two."))
    .property(
        "divide",
        operands("The first divided by the second; no value when the second is zero."),
    )
    .min_properties(Some(1))
    .max_properties(Some(1))
    .into()
}

component!(
    Aggregation,
    "AutomationAggregation",
    aggregation,
    |s: &mut Schemas| {
        add_type::<Function>(s);
        add_type::<Window>(s);
    }
);

fn aggregation() -> RefOr<Schema> {
    object(
        "An aggregation over a list related to the subject: a function of the rows the list \
         reaches from a row of the subject, of a field of theirs, of the rows a filter keeps, \
         within a window of their time.",
    )
    .property("function", of::<Function>("What it makes of the rows."))
    .required("function")
    .property(
        "list",
        patterned(
            PATH,
            "The relations, from the subject, to the rows it aggregates, joined by dots \
             (`orders_by_customer`): one of them leads to many rows.",
        )
        .max_length(Some(LONGEST_TEXT)),
    )
    .required("list")
    .property(
        "field",
        patterned(
            PATH,
            "The path, from a row of the list, of what it aggregates. A count takes none; \
             every other function takes one.",
        )
        .schema_type(nullable(Type::String))
        .max_length(Some(LONGEST_TEXT)),
    )
    .property(
        "filter",
        text_or_null(
            1,
            "A CEL condition about a row of the list, which the rows it keeps meet. Every row \
             when absent.",
        ),
    )
    .property(
        "window",
        or_null::<Window>("How far back it looks, by the time of a row. Every row when absent."),
    )
    .property(
        "time",
        patterned(
            PATH,
            "The path, from a row of the list, of its timestamp or date: what a window and \
             `last` go by, and what they need.",
        )
        .schema_type(nullable(Type::String))
        .max_length(Some(LONGEST_TEXT)),
    )
    .into()
}

component!(Function, "AutomationAggregateFunction", function, none);

fn function() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["count", "sum", "avg", "min", "max", "last"]))
        .description(Some(
            "What an aggregation makes of its rows: `count`, how many; `sum` or `avg` of a \
             numeric field; `min` or `max` of a field; `last`, the field of the latest row by \
             its time. A count, and the sum of no rows, is 0; every other function of no rows \
             has no value.",
        ))
        .into()
}

component!(Window, "AutomationWindow", window, none);

fn window() -> RefOr<Schema> {
    patterned(
        &format!(
            "^(?:{}h|{}d|{}sw)$",
            numbers(1, u64::from(Window::MOST_HOURS)),
            numbers(0, u64::from(Window::MOST_DAYS)),
            numbers(1, u64::from(Window::MOST_WEEKS)),
        ),
        &format!(
            "How far back an aggregation looks from the moment it is read: `<n>h`, the last n \
             hours, up to {}; `<n>d`, the last n calendar days and today so far, in the rule's \
             time zone, up to {} (`0d` is today); or `<n>sw`, the same weekday as today in each \
             of the last n weeks, up to {}.",
            Window::MOST_HOURS,
            Window::MOST_DAYS,
            Window::MOST_WEEKS
        ),
    )
    .into()
}

component!(Saving, "AutomationSaving", saving, |s: &mut Schemas| {
    add_type::<Definition>(s);
    add_type::<SharedFact>(s);
});

fn saving() -> RefOr<Schema> {
    object(
        "What an editor saves: a rule, and the shared facts it creates or changes on the way. \
         It is checked whole, and saved whole or not at all.",
    )
    .property("definition", of::<Definition>("The rule."))
    .required("definition")
    .property(
        "create",
        list(
            Ref::from_schema_name(SharedFact::name()),
            0,
            MOST_LISTED,
            &format!(
                "The shared facts it creates, at most {MOST_LISTED}: no shared fact of the \
                 owner's has the name of one. None when absent."
            ),
        ),
    )
    .property(
        "update",
        list(
            Ref::from_schema_name(SharedFact::name()),
            0,
            MOST_LISTED,
            &format!(
                "The shared facts it changes, each by its name, at most {MOST_LISTED}: what it \
                 is from now on, for every rule that names it. None when absent."
            ),
        ),
    )
    .into()
}

component!(
    SharedFact,
    "AutomationSharedFact",
    shared_fact,
    |s: &mut Schemas| {
        add_type::<Formula>(s);
    }
);

fn shared_fact() -> RefOr<Schema> {
    object(
        "A calculated fact an owner shares among its rules: a name on a subject, the value of \
         a formula for each of its rows, which any rule of the owner names as it names a field.",
    )
    .property(
        "subject",
        text(1, "The subject it is a fact of, by its name."),
    )
    .required("subject")
    .property(
        "name",
        patterned(
            NAME,
            "Its name: an ASCII letter or `_`, then letters, digits and `_`, and no word CEL \
             reserves nor `now`. No other shared fact of the owner, and no field, relation or \
             fact of its subject, has it.",
        ),
    )
    .required("name")
    .property("formula", of::<Formula>("What it is."))
    .required("formula")
    .property(
        "description",
        text_or_null(0, "What it means, in words, for a person who picks it."),
    )
    .property(
        "rules",
        ObjectBuilder::new()
            .schema_type(nullable(Type::Integer))
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
            .minimum(Some(0))
            .maximum(Some(u32::MAX))
            .description(Some(
                "How many of the owner's rules name it, as an editor says before it is \
                 changed. Saving ignores it.",
            )),
    )
    .property(
        "switched_off",
        ObjectBuilder::new()
            .schema_type(nullable(Type::Integer))
            .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
            .minimum(Some(0))
            .maximum(Some(u32::MAX))
            .description(Some(
                "How many of the rules `rules` counts, every rule of the owner that names it, \
                 a change to it switches off, as the application decides, for an editor to say \
                 before it is changed. Saving ignores it.",
            )),
    )
    .into()
}

component!(RuleId, "AutomationRuleId", rule_id, none);

fn rule_id() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::Integer)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
        .minimum(Some(1))
        .maximum(Some(i64::MAX))
        .description(Some("A rule's id."))
        .into()
}

component!(RuleStatus, "AutomationRuleStatus", rule_status, none);

fn rule_status() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["live", "archived"]))
        .description(Some(
            "Which of an owner's rules: `live`, those not archived, active or not; or \
             `archived`.",
        ))
        .into()
}

component!(Existing, "AutomationExisting", existing, none);

fn existing() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["skip", "include"]))
        .description(Some(
            "What activating a sweep that fires on `entering` does with the rows its condition \
             is true of already: `skip`, it fires nothing for them until the condition stops \
             being true of them and becomes true again; `include`, it fires for them at its \
             first sweep, within its limits. It changes nothing of a rule of another trigger, \
             nor of a sweep that fires at `every_run`.",
        ))
        .into()
}

/// A moment, in RFC 3339.
fn moment(or_none: bool, description: &str) -> ObjectBuilder {
    let ty = if or_none {
        nullable(Type::String)
    } else {
        SchemaType::Type(Type::String)
    };
    ObjectBuilder::new()
        .schema_type(ty)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::DateTime)))
        .description(Some(description))
}

/// A version's number, from 1.
fn version_number(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Integer)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int32)))
        .minimum(Some(1))
        .maximum(Some(i32::MAX))
        .description(Some(description))
}

component!(Rule, "AutomationRule", rule, |s: &mut Schemas| {
    add_type::<RuleId>(s);
    add_type::<Definition>(s);
});

fn rule() -> RefOr<Schema> {
    object("A rule as it is now: its current version, and its switches.")
        .property("id", of::<RuleId>("Its id."))
        .required("id")
        .property(
            "owner",
            said(
                0,
                "Whose it is, as the application names them: a tenant, an account. No two \
                 rules of an owner that are not archived have one name.",
            ),
        )
        .required("owner")
        .property("name", said(1, "Its name."))
        .required("name")
        .property("version", version_number("Its current version, from 1."))
        .required("version")
        .property(
            "definition",
            of::<Definition>("What its current version says."),
        )
        .required("definition")
        .property(
            "active",
            ObjectBuilder::new()
                .schema_type(Type::Boolean)
                .description(Some("Whether what sets it off runs it.")),
        )
        .required("active")
        .property(
            "halted",
            ObjectBuilder::new()
                .schema_type(Type::Boolean)
                .description(Some(
                "Whether its kill switch is on: nothing fires, and none of its jobs runs, until \
                 it is off.",
            )),
        )
        .required("halted")
        .property("created_at", moment(false, "When it was created."))
        .required("created_at")
        .property(
            "archived_at",
            moment(
                true,
                "When it was archived; null for a rule that is not. An archived rule is \
                 inactive, and nothing runs it until it is restored and activated again.",
            ),
        )
        .required("archived_at")
        .property(
            "archived_by",
            said_or_null(0, "Who archived it, if the application said."),
        )
        .required("archived_by")
        .into()
}

component!(Version, "AutomationVersion", version, |s: &mut Schemas| {
    add_type::<RuleId>(s);
    add_type::<Definition>(s);
    add_type::<Renamed>(s);
});

fn version() -> RefOr<Schema> {
    object("One version of a rule, as it was saved, with the shared facts renamed in it since.")
        .property("rule", of::<RuleId>("The rule."))
        .required("rule")
        .property("version", version_number("The version, from 1."))
        .required("version")
        .property("definition", of::<Definition>("What it says."))
        .required("definition")
        .property(
            "created_by",
            said_or_null(0, "Who saved it, if the application said."),
        )
        .required("created_by")
        .property("created_at", moment(false, "When it was saved."))
        .required("created_at")
        .property(
            "renamed",
            ArrayBuilder::new()
                .items(Ref::from_schema_name(Renamed::name()))
                .description(Some(
                    "The shared facts renamed in it since it was saved, in order: what it says \
                     names them so. Its number, and what runs of it, are as they were.",
                )),
        )
        .required("renamed")
        .into()
}

component!(Renamed, "AutomationRenamed", renamed, none);

fn renamed() -> RefOr<Schema> {
    object("A shared fact renamed in a version of a rule, which kept its number.")
        .property("subject", said(1, "The subject the shared fact is of."))
        .required("subject")
        .property("from", said(1, "Its name before."))
        .required("from")
        .property("to", said(1, "Its name since."))
        .required("to")
        .property(
            "by",
            said_or_null(0, "Who renamed it, if the application said."),
        )
        .required("by")
        .property("at", moment(false, "When."))
        .required("at")
        .into()
}

component!(
    WaitingApproval,
    "AutomationWaitingApproval",
    waiting_approval,
    |s: &mut Schemas| {
        add_type::<RuleId>(s);
    }
);

fn waiting_approval() -> RefOr<Schema> {
    object("An approval that waits for an answer: its rule, its row and what its notice said.")
        .property(
            "job",
            ObjectBuilder::new()
                .schema_type(Type::Integer)
                .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
                .minimum(Some(1))
                .maximum(Some(i64::MAX))
                .description(Some("Its job: what is approved or rejected.")),
        )
        .required("job")
        .property("rule", of::<RuleId>("The rule that asked it."))
        .required("rule")
        .property("rule_name", said(1, "The rule's name."))
        .required("rule_name")
        .property(
            "version",
            version_number("The version of the rule that asked it."),
        )
        .required("version")
        .property(
            "key",
            ArrayBuilder::new()
                .items(
                    ObjectBuilder::new()
                        .schema_type(SchemaType::Array(vec![
                            Type::String,
                            Type::Number,
                            Type::Boolean,
                        ]))
                        .description(Some("A value of the key, as JSON.")),
                )
                .min_items(Some(1))
                .description(Some("The row it is about, by its primary key.")),
        )
        .required("key")
        .property("audience", said(0, "Who answers it, as its notice said."))
        .required("audience")
        .property("title", said(0, "Its notice's title."))
        .required("title")
        .property("message", said(0, "Its notice's message."))
        .required("message")
        .property("expires_at", moment(false, "When it expires, unanswered."))
        .required("expires_at")
        .into()
}

component!(Invalid, "AutomationInvalid", invalid, |s: &mut Schemas| {
    add_type::<InvalidCode>(s);
    add_type::<Unlisted>(s);
});

fn invalid() -> RefOr<Schema> {
    object(
        "Why a rule cannot be saved: the part of it, what is wrong there as a code, and the \
         same in English.",
    )
    .property(
        "part",
        said(
            0,
            "Where, as a path into what was sent: `condition`, `actions[0].then[1].to`, \
             `definition.condition` of what an editor saves. Empty for the whole.",
        ),
    )
    .required("part")
    .property(
        "code",
        of::<InvalidCode>("What is wrong, as a code to word in any language."),
    )
    .required("code")
    .property("reason", said(1, "What is wrong, in English."))
    .required("reason")
    .property(
        "unlisted",
        of::<Unlisted>(
            "What it names that the application does not have, when that is what is wrong. \
             Absent otherwise.",
        ),
    )
    .into()
}

component!(
    Unlisted,
    "AutomationUnlisted",
    unlisted,
    |s: &mut Schemas| {
        add_type::<UnlistedKind>(s);
    }
);

fn unlisted() -> RefOr<Schema> {
    object(
        "Something a rule names that the application does not have: what kind of thing, and \
         its name as it was written.",
    )
    .property("kind", of::<UnlistedKind>("What kind of thing."))
    .required("kind")
    .property(
        "name",
        said(
            0,
            "Its name, as it was written: a subject, an event type, a fact's path, an \
             audience, an operation, a document, a template, a template's variable, a channel.",
        ),
    )
    .required("name")
    .into()
}

component!(UnlistedKind, "AutomationUnlistedKind", unlisted_kind, none);

fn unlisted_kind() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(
            UnlistedKind::ALL
                .iter()
                .map(|k| serde_json::to_value(k).unwrap_or_default()),
        ))
        .description(Some(
            "The kind of thing a rule names that the application does not have: a `subject` \
             or a `fact` of any rule; and of a rule the AI drafted, an `event`, an `audience`, \
             an `operation` (a write of the application), a `document`, a `template` of the \
             message's channel, a template's `variable` or a `channel` the application does \
             not list.",
        ))
        .into()
}

component!(InvalidCode, "AutomationInvalidCode", invalid_code, none);

fn invalid_code() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(
            InvalidCode::ALL
                .iter()
                .map(|c| serde_json::to_value(c).unwrap_or_default()),
        ))
        .description(Some(
            "What is wrong with a part of a rule, as a code that stays the same whatever the \
             reason says: `unknown_key`, `missing_key`, `unknown_variant`, `two_variants` and \
             `malformed` for JSON that does not read as a rule; `empty`, `too_long` and \
             `too_many` for a text or a list out of its bounds; and the rest for a rule that \
             reads and does not check, each named for what is wrong.",
        ))
        .into()
}

/// The confidences an application takes as an AI condition's threshold,
/// laid over a document that holds the schemas of a rule ([`Modify`]): the
/// `threshold` of `AutomationAiCondition` — and of a draft's,
/// `AutomationDraftAiCondition`, which the engine drafts within them — is
/// bounded and described as the engine checks it ([`Builder::thresholds`](crate::engine::Builder::thresholds)),
/// in place of from 0 to 1. A document without the schema is left as it is.
///
/// The schema is one, of what is sent and of what is answered. A rule
/// saved before the range was narrowed holds the threshold it was saved
/// with, which may be outside it: it is answered with it, and saved again
/// keeping it. An application that builds its engine with its range from
/// its first rule has none.
///
/// ```
/// use magic_automations::openapi::AiThresholds;
/// use magic_automations::Thresholds;
/// use utoipa::{Modify, OpenApi};
///
/// #[derive(OpenApi)]
/// #[openapi(components(schemas(magic_automations::engine::Saving)))]
/// struct Api;
///
/// let mut api = Api::openapi();
/// // The engine's: `engine.thresholds()`.
/// AiThresholds::new(Thresholds::within(0.5..=0.99)).modify(&mut api);
/// let json = serde_json::to_value(&api).unwrap();
/// let threshold = &json["components"]["schemas"]["AutomationAiCondition"]["properties"]["threshold"];
/// assert_eq!((threshold["minimum"].as_f64(), threshold["maximum"].as_f64()), (Some(0.5), Some(0.99)));
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AiThresholds(Thresholds);

impl AiThresholds {
    /// `thresholds`, the engine's
    /// ([`Engine::thresholds`](crate::engine::Engine::thresholds)).
    pub fn new(thresholds: Thresholds) -> Self {
        AiThresholds(thresholds)
    }
}

impl Modify for AiThresholds {
    fn modify(&self, openapi: &mut OpenApi) {
        let Some(components) = openapi.components.as_mut() else {
            return;
        };
        for name in [AI_CONDITION, DRAFT_AI_CONDITION] {
            if let Some(RefOr::T(Schema::Object(condition))) = components.schemas.get_mut(name) {
                condition
                    .properties
                    .insert("threshold".to_owned(), threshold(self.0).into());
            }
        }
    }
}

/// The operations an application's executor runs, each with the schema of
/// its input, laid over a document that holds the schemas of a rule
/// ([`Modify`]): an execute action becomes one alternative per operation,
/// told apart by `operation`, its `input` the operation's own schema in
/// place of any JSON, so that the document holds no free-form object. A
/// document without the schemas of a rule, or given no operation, is left
/// as it is, and so is one they were laid over already.
///
/// A draft's execute action (`AutomationDraftExecuteAction`) is left as it
/// is: a draft names an operation of those the application lists, or none
/// yet, and its input may have texts emptied where what the AI wrote was
/// refused, so its input is any JSON within the bounds
/// (`AutomationDraftOperationInput`). A draft is answered, never sent.
///
/// Each input is described, as every type of the document is. The engine
/// puts a fact of the row in place of each `{{…}}` of its texts, and holds
/// every text of it to 10 000 characters and every list or object to 64
/// items: an input's schema takes a text with `{{…}}` wherever a value may
/// come from a fact, and is no looser than those bounds.
///
/// ```
/// use magic_automations::openapi::OperationInputs;
/// use utoipa::openapi::schema::{AdditionalProperties, ObjectBuilder, Schema, Type};
/// use utoipa::{Modify, OpenApi};
///
/// #[derive(OpenApi)]
/// #[openapi(components(schemas(magic_automations::engine::Saving)))]
/// struct Api;
///
/// let order = ObjectBuilder::new()
///     .schema_type(Type::String)
///     .max_length(Some(36))
///     .description(Some("The order, by its id."));
/// let hold = ObjectBuilder::new()
///     .schema_type(Type::Object)
///     .description(Some("Which order to hold."))
///     .property("order", order)
///     .required("order")
///     .additional_properties(Some(AdditionalProperties::<Schema>::FreeForm(false)));
/// let mut api = Api::openapi();
/// OperationInputs::new()
///     .operation("hold_order", hold)
///     .modify(&mut api);
/// let schemas = &api.components.unwrap().schemas;
/// assert!(schemas.contains_key("AutomationOperationHoldOrder"));
/// assert!(!schemas.contains_key("AutomationOperationInput"));
/// ```
#[derive(Clone, Default)]
pub struct OperationInputs {
    inputs: Vec<(String, RefOr<Schema>)>,
}

impl std::fmt::Debug for OperationInputs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.inputs.iter().map(|(operation, _)| operation))
            .finish()
    }
}

impl OperationInputs {
    /// No operation yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// With the operation `name`, whose input is `input`: the operation's
    /// one, if it was given before.
    #[must_use]
    pub fn operation(mut self, name: impl Into<String>, input: impl Into<RefOr<Schema>>) -> Self {
        let name = name.into();
        self.inputs.retain(|(given, _)| *given != name);
        self.inputs.push((name, input.into()));
        self
    }
}

impl Modify for OperationInputs {
    fn modify(&self, openapi: &mut OpenApi) {
        let Some(components) = openapi.components.as_mut() else {
            return;
        };
        let schemas = &mut components.schemas;
        let laid = schemas
            .get(ACTION_EXECUTE)
            .is_some_and(|execute| matches!(execute, RefOr::T(Schema::OneOf(_))));
        if self.inputs.is_empty() || !schemas.contains_key(ACTION_EXECUTE) || laid {
            return;
        }
        schemas.remove(OPERATION_INPUT);
        let mut alternatives: Vec<(&str, String)> = Vec::new();
        for (i, (operation, input)) in self.inputs.iter().enumerate() {
            let base = format!("AutomationOperation{}", pascal(operation));
            let taken = |name: &str| {
                schemas.contains_key(name) || alternatives.iter().any(|(_, n)| n == name)
            };
            let mut name = base.clone();
            let mut suffix = i;
            while taken(&name) {
                name = format!("{base}{suffix}");
                suffix += 1;
            }
            schemas.insert(name.clone(), operation_action(operation, input.clone()));
            alternatives.push((operation, name));
        }
        let pairs: Vec<(&str, &str)> = alternatives
            .iter()
            .map(|(operation, name)| (*operation, name.as_str()))
            .collect();
        schemas.insert(
            ACTION_EXECUTE.to_owned(),
            union(
                "operation",
                &pairs,
                "An operation of the application, as `operation` says: a write it makes, with \
                 its input.",
            ),
        );
    }
}

/// `name` in PascalCase, of its ASCII letters and digits.
fn pascal(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let (first, rest) = word.split_at(1);
            format!("{}{rest}", first.to_ascii_uppercase())
        })
        .collect()
}

/// An execute action of `operation`, with `input`.
fn operation_action(operation: &str, input: RefOr<Schema>) -> RefOr<Schema> {
    let input = match input {
        RefOr::Ref(mut reference) if reference.description.is_empty() => {
            reference.description = "Its input.".to_owned();
            RefOr::Ref(reference)
        }
        other => other,
    };
    doing(
        "execute",
        &format!(
            "The operation `{operation}` of the application, with its input: each text of it \
             may hold `{{{{…}}}}`, a fact of the row, is at most {LONGEST_TEXT} characters, and \
             each list or object of it at most {MOST_LISTED} items."
        ),
    )
    .property(
        "operation",
        ObjectBuilder::new()
            .schema_type(Type::String)
            .enum_values(Some([operation]))
            .description(Some("The operation, by the name the application knows it.")),
    )
    .required("operation")
    .property("input", input)
    .required("input")
    .into()
}

mod catalogue;
mod log;
mod operations;

pub use operations::{InputRefusal, OfferedOperation, BODY};
#[cfg(test)]
mod tests;
