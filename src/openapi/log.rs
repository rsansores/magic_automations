//! The schemas of what an application answers of the run log: an entry of
//! it ([`LogEntry`]) and every type it holds, a run as its log tells it
//! ([`RunView`]), a run in a list ([`RunSummary`]) and what of a rule
//! waits ([`Waiting`]). Answered, never sent: each is described, and each
//! union named and discriminated, as the contract of an answer asks.

use super::*;
use crate::engine::{
    AiView, CancelCause, Cause, Cost, Delivery, DeliveryView, Entry, FiredView, Guard, JobId,
    JobMoment, JobSummary, JobView, LogEntry, Outcome, RowView, RunId, RunOutcome, RunSummary,
    RunView, Waiting,
};

/// A whole number of `least` or more, of 64 bits.
pub(super) fn whole(least: i64, description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Integer)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
        .minimum(Some(least))
        .maximum(Some(i64::MAX))
        .description(Some(description))
}

/// [`whole`], or null.
fn whole_or_null(least: i64, description: &str) -> ObjectBuilder {
    whole(least, description).schema_type(nullable(Type::Integer))
}

/// A number.
pub(super) fn number(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Number)
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Double)))
        .description(Some(description))
}

/// True or false.
pub(super) fn boolean(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Boolean)
        .description(Some(description))
}

/// True, false or null.
fn boolean_or_null(description: &str) -> ObjectBuilder {
    boolean(description).schema_type(nullable(Type::Boolean))
}

/// A value of a row as the log keeps it: a text (a moment in RFC 3339), a
/// number, a boolean or null.
fn logged(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(SchemaType::Array(vec![
            Type::String,
            Type::Number,
            Type::Boolean,
            Type::Null,
        ]))
        .description(Some(description))
}

/// A row's primary key, as the log keeps it.
pub(super) fn row_key(or_none: bool, description: &str) -> ArrayBuilder {
    let ty = if or_none {
        nullable(Type::Array)
    } else {
        SchemaType::Type(Type::Array)
    };
    ArrayBuilder::new()
        .schema_type(ty)
        .items(logged("A value of the key: a text, a number or a boolean."))
        .description(Some(description))
}

/// The facts read of a row, by path.
pub(super) fn facts(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Object)
        .additional_properties(Some(AdditionalProperties::RefOr(RefOr::T(Schema::Object(
            logged("The fact's value, as the log keeps it.").build(),
        )))))
        .description(Some(description))
}

/// What the AI extracted, by the field's name.
fn extracted(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(Type::Object)
        .additional_properties(Some(AdditionalProperties::RefOr(RefOr::T(Schema::Object(
            said(0, "What the AI extracted of the field.").build(),
        )))))
        .description(Some(description))
}

/// A list of the jobs `description` says.
fn jobs(description: &str) -> ArrayBuilder {
    ArrayBuilder::new()
        .items(Ref::from_schema_name(JobId::name()))
        .description(Some(description))
}

/// A list of `T`.
pub(super) fn many<T: ToSchema>(description: &str) -> ArrayBuilder {
    ArrayBuilder::new()
        .items(Ref::from_schema_name(T::name()))
        .description(Some(description))
}

/// Any JSON.
fn any(description: &str) -> RefOr<Schema> {
    RefOr::T(Schema::Object(
        ObjectBuilder::new()
            .schema_type(SchemaType::AnyValue)
            .description(Some(description))
            .build(),
    ))
}

/// The alternative of a union whose `property` is `value`.
fn variant(property: &str, value: &str, description: &str) -> ObjectBuilder {
    tag(object(description), property, value, "Which it is.")
}

component!(RunId, "AutomationRunId", run_id, none);

fn run_id() -> RefOr<Schema> {
    whole(1, "A run's id: one trigger of one rule, and the log of it.").into()
}

component!(JobId, "AutomationJobId", job_id, none);

fn job_id() -> RefOr<Schema> {
    whole(1, "A job's id: one action of one firing.").into()
}

component!(Cost, "AutomationCost", cost, none);

fn cost() -> RefOr<Schema> {
    object(
        "What it cost to ask the AI: the tokens, and what they cost, in the currency the \
         application is billed in.",
    )
    .property("input_tokens", whole(0, "The tokens of the question."))
    .required("input_tokens")
    .property("output_tokens", whole(0, "The tokens of the answer."))
    .required("output_tokens")
    .property("amount", number("What they cost."))
    .required("amount")
    .into()
}

component!(Delivery, "AutomationDelivery", delivery, none);

fn delivery() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["sent", "failed", "delivered", "read"]))
        .description(Some(
            "How far a message has got, as its provider told, in the order a message goes \
             through them: `sent`, handed on and not yet with the recipient; `failed`, it \
             could not be sent or delivered; `delivered`, on the recipient's device or mail \
             server; `read`, opened.",
        ))
        .into()
}

component!(CancelCause, "AutomationCancelCause", cancel_cause, none);

fn cancel_cause() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["new_version", "deactivated", "archived"]))
        .description(Some(
            "Why a job will not run: `new_version`, a new version of its rule was saved, which \
             cancels what the versions before still had waiting; `deactivated` or `archived`, \
             its rule was.",
        ))
        .into()
}

const CAUSE_EVENT: &str = "AutomationRunCauseEvent";
const CAUSE_SWEEP: &str = "AutomationRunCauseSweep";
const CAUSE_MANUAL: &str = "AutomationRunCauseManual";
const CAUSE_BASELINE: &str = "AutomationRunCauseBaseline";

component!(Cause, "AutomationRunCause", run_cause, |s: &mut Schemas| {
    add(s, CAUSE_EVENT, cause_event, none);
    add(s, CAUSE_SWEEP, cause_sweep, none);
    add(s, CAUSE_MANUAL, cause_manual, none);
    add(s, CAUSE_BASELINE, cause_baseline, none);
});

fn run_cause() -> RefOr<Schema> {
    union(
        "trigger",
        &[
            ("event", CAUSE_EVENT),
            ("sweep", CAUSE_SWEEP),
            ("manual", CAUSE_MANUAL),
            ("baseline", CAUSE_BASELINE),
        ],
        "What set a run off, as `trigger` says: an event, a scheduled sweep, a request, or the \
         rule activated or edited, whose run records the rows its condition held of already and \
         fires nothing.",
    )
}

fn cause_event() -> RefOr<Schema> {
    variant("trigger", "event", "An event.")
        .property("id", said(0, "The event's id."))
        .required("id")
        .property("type", said(0, "The event's type."))
        .required("type")
        .into()
}

fn cause_sweep() -> RefOr<Schema> {
    variant("trigger", "sweep", "A sweep, at its scheduled moment.")
        .property("tick", moment(false, "The moment."))
        .required("tick")
        .into()
}

fn cause_manual() -> RefOr<Schema> {
    variant("trigger", "manual", "A request.")
        .property(
            "request",
            said(0, "The request's id: one request runs once."),
        )
        .required("request")
        .property("by", said(0, "Who asked, when the application said."))
        .into()
}

fn cause_baseline() -> RefOr<Schema> {
    variant(
        "trigger",
        "baseline",
        "The rule activated, or edited: the rows its condition held of already are recorded, and \
         nothing fires.",
    )
    .property(
        "since",
        version_number(
            "The version whose condition the edited one was compared with. Absent when there was \
             none: the rule was activated, or an edit gave it another subject or made a sweep of \
             it.",
        ),
    )
    .into()
}

const GUARD_COOLDOWN: &str = "AutomationHoldingGuardCooldown";
const GUARD_MAX_PER_HOUR: &str = "AutomationHoldingGuardMaxPerHour";

component!(
    Guard,
    "AutomationHoldingGuard",
    holding_guard,
    |s: &mut Schemas| {
        add(s, GUARD_COOLDOWN, guard_cooldown, none);
        add(s, GUARD_MAX_PER_HOUR, guard_max_per_hour, none);
    }
);

fn holding_guard() -> RefOr<Schema> {
    union(
        "name",
        &[
            ("cooldown", GUARD_COOLDOWN),
            ("max_per_hour", GUARD_MAX_PER_HOUR),
        ],
        "A limit of a rule that held a row back, as `name` says: the row did not fire.",
    )
}

fn guard_cooldown() -> RefOr<Schema> {
    variant(
        "name",
        "cooldown",
        "The rule fired for the row within its cooldown.",
    )
    .property("until", moment(false, "When the row may fire again."))
    .required("until")
    .into()
}

fn guard_max_per_hour() -> RefOr<Schema> {
    variant(
        "name",
        "max_per_hour",
        "The rule fired its most in the last hour: a row a sweep holds back so enters again at \
         the next sweep.",
    )
    .property("most", whole(1, "The most."))
    .required("most")
    .into()
}

/// The alternatives of a job's outcome: its tag's value, its schema's name.
pub(super) const OUTCOMES: [(&str, &str); 11] = [
    ("done", "AutomationJobOutcomeDone"),
    ("retrying", "AutomationJobOutcomeRetrying"),
    ("dead", "AutomationJobOutcomeDead"),
    ("cancelled", "AutomationJobOutcomeCancelled"),
    ("asked", "AutomationJobOutcomeAsked"),
    ("approved", "AutomationJobOutcomeApproved"),
    ("rejected", "AutomationJobOutcomeRejected"),
    ("expired", "AutomationJobOutcomeExpired"),
    ("still_holds", "AutomationJobOutcomeStillHolds"),
    ("no_longer_holds", "AutomationJobOutcomeNoLongerHolds"),
    ("not_readable", "AutomationJobOutcomeNotReadable"),
];

component!(
    Outcome,
    "AutomationJobOutcome",
    job_outcome,
    |s: &mut Schemas| {
        add_type::<Cost>(s);
        add_type::<CancelCause>(s);
        let schemas: [fn() -> RefOr<Schema>; 11] = [
            outcome_done,
            outcome_retrying,
            outcome_dead,
            outcome_cancelled,
            outcome_asked,
            outcome_approved,
            outcome_rejected,
            outcome_expired,
            outcome_still_holds,
            outcome_no_longer_holds,
            outcome_not_readable,
        ];
        for ((_, name), schema) in OUTCOMES.iter().zip(schemas) {
            add(s, name, schema, none);
        }
    }
);

fn job_outcome() -> RefOr<Schema> {
    union(
        "outcome",
        &OUTCOMES,
        "What became of a job, as `outcome` says: it ran, it runs again later, it failed for \
         good, it will not run; or, of an approval, it was asked, approved, rejected or \
         expired; or, of a follow-up, its condition held again, no longer held, or its row \
         could not be read again.",
    )
}

fn outcome(value: &str, description: &str) -> ObjectBuilder {
    variant("outcome", value, description)
}

fn outcome_done() -> RefOr<Schema> {
    outcome("done", "It ran.")
        .property("result", any("What the application answered, if anything."))
        .property("cost", of::<Cost>("What the AI cost, for an `ask`."))
        .into()
}

fn outcome_retrying() -> RefOr<Schema> {
    outcome("retrying", "It failed for a while: it runs again later.")
        .property(
            "attempt",
            whole(
                0,
                "Which attempt failed, from 1; 0 for a failed job retried by hand, whose \
                 message's status starts afresh.",
            ),
        )
        .required("attempt")
        .property("at", moment(false, "When it runs again."))
        .required("at")
        .property("reason", said(0, "Why it failed."))
        .required("reason")
        .into()
}

fn outcome_dead() -> RefOr<Schema> {
    outcome(
        "dead",
        "It failed for good, or as often as it may: it runs again only when retried by hand.",
    )
    .property("reason", said(0, "Why."))
    .required("reason")
    .into()
}

fn outcome_cancelled() -> RefOr<Schema> {
    outcome("cancelled", "It will not run.")
        .property("cause", of::<CancelCause>("Why."))
        .required("cause")
        .property(
            "detail",
            said(
                0,
                "What else there is to say, in English: the failure a retry cancelled would \
                 have run again for.",
            ),
        )
        .into()
}

fn outcome_asked() -> RefOr<Schema> {
    outcome(
        "asked",
        "An approval was asked for, and waits for an answer.",
    )
    .property("until", moment(false, "Until when."))
    .required("until")
    .into()
}

fn outcome_approved() -> RefOr<Schema> {
    outcome("approved", "The approval was given: what it approves runs.")
        .property("by", said(0, "By whom, as the application names them."))
        .required("by")
        .into()
}

fn outcome_rejected() -> RefOr<Schema> {
    outcome(
        "rejected",
        "The approval was refused: what it approves does not run.",
    )
    .property("by", said(0, "By whom, as the application names them."))
    .required("by")
    .into()
}

fn outcome_expired() -> RefOr<Schema> {
    outcome("expired", "Nobody answered the approval in time.").into()
}

fn outcome_still_holds() -> RefOr<Schema> {
    outcome(
        "still_holds",
        "The follow-up's condition held again: what it runs after runs.",
    )
    .into()
}

fn outcome_no_longer_holds() -> RefOr<Schema> {
    outcome(
        "no_longer_holds",
        "The follow-up's condition no longer held: nothing more runs.",
    )
    .into()
}

fn outcome_not_readable() -> RefOr<Schema> {
    outcome(
        "not_readable",
        "The follow-up could not read its row again: the rule's reader may no longer see it, \
         or it is gone. Nothing more runs.",
    )
    .into()
}

/// The alternatives of how a run ended.
const RUN_OUTCOMES: [(&str, &str, &str); 10] = [
    (
        "completed",
        "AutomationRunOutcomeCompleted",
        "Every row it found was decided.",
    ),
    (
        "recorded",
        "AutomationRunOutcomeRecorded",
        "The rows the rule's condition held of already are recorded: none fired, and each fires \
         once it left the state and entered it again.",
    ),
    (
        "limit_reached",
        "AutomationRunOutcomeLimitReached",
        "It fired its most per run, and stopped: the rest wait for the next.",
    ),
    (
        "halted",
        "AutomationRunOutcomeHalted",
        "The rule, or every rule, is halted: nothing more fires.",
    ),
    (
        "deactivated",
        "AutomationRunOutcomeDeactivated",
        "The rule was deactivated while it ran: nothing more fires.",
    ),
    (
        "archived",
        "AutomationRunOutcomeArchived",
        "The rule was archived while it ran: nothing more fires.",
    ),
    (
        "superseded",
        "AutomationRunOutcomeSuperseded",
        "A new version of the rule was saved while it ran, or a shared fact it names was \
         renamed in its version: nothing more fires of what it read.",
    ),
    (
        "stopped",
        "AutomationRunOutcomeStopped",
        "The engine stopped while it ran: the rows it had not decided are decided by the next \
         run.",
    ),
    (
        "lease_lost",
        "AutomationRunOutcomeLeaseLost",
        "Another sweep took the rule when this one's lease of it ran out, or the rule was \
         deactivated and activated again while it ran: nothing more of this one is applied or \
         fires.",
    ),
    (
        "failed",
        "AutomationRunOutcomeFailed",
        "It could not finish.",
    ),
];

component!(
    RunOutcome,
    "AutomationRunOutcome",
    run_outcome,
    |s: &mut Schemas| {
        let schemas: [fn() -> RefOr<Schema>; 10] = [
            || run_outcome_of(0),
            || run_outcome_of(1),
            || run_outcome_of(2),
            || run_outcome_of(3),
            || run_outcome_of(4),
            || run_outcome_of(5),
            || run_outcome_of(6),
            || run_outcome_of(7),
            || run_outcome_of(8),
            || run_outcome_of(9),
        ];
        for ((_, name, _), schema) in RUN_OUTCOMES.iter().zip(schemas) {
            add(s, name, schema, none);
        }
    }
);

fn run_outcome() -> RefOr<Schema> {
    let pairs: Vec<(&str, &str)> = RUN_OUTCOMES
        .iter()
        .map(|(value, name, _)| (*value, *name))
        .collect();
    union("outcome", &pairs, "How a run ended, as `outcome` says.")
}

/// The alternative `i` of [`RUN_OUTCOMES`].
fn run_outcome_of(i: usize) -> RefOr<Schema> {
    let (value, _, description) = RUN_OUTCOMES[i];
    let alternative = variant("outcome", value, description);
    match value {
        "recorded" => alternative
            .property(
                "rows",
                whole(
                    0,
                    "How many rows it recorded: every one the condition held of or, when it was \
                     compared with the one before, those that one did not.",
                ),
            )
            .required("rows")
            .property(
                "unread",
                said(
                    0,
                    "Why the condition before the edit could not be read, in English, when it \
                     could not: every row is recorded then, those that waited for the next sweep \
                     among them.",
                ),
            )
            .into(),
        "failed" => alternative
            .property("reason", said(0, "Why, in English."))
            .required("reason")
            .into(),
        _ => alternative.into(),
    }
}

/// The alternatives of an entry of the log.
const ENTRIES: [(&str, &str); 14] = [
    ("triggered", "AutomationEntryTriggered"),
    ("evaluated", "AutomationEntryEvaluated"),
    ("not_readable", "AutomationEntryNotReadable"),
    ("asked", "AutomationEntryAsked"),
    ("asked_before", "AutomationEntryAskedBefore"),
    ("ask_failed", "AutomationEntryAskFailed"),
    ("held", "AutomationEntryHeld"),
    ("fired", "AutomationEntryFired"),
    ("entered", "AutomationEntryEntered"),
    ("repeated", "AutomationEntryRepeated"),
    ("quiet", "AutomationEntryQuiet"),
    ("action", "AutomationEntryAction"),
    ("delivery", "AutomationEntryDelivery"),
    ("finished", "AutomationEntryFinished"),
];

component!(Entry, "AutomationEntry", entry, |s: &mut Schemas| {
    add_type::<Cause>(s);
    add_type::<Cost>(s);
    add_type::<Guard>(s);
    add_type::<JobId>(s);
    add_type::<Outcome>(s);
    add_type::<Delivery>(s);
    add_type::<RunOutcome>(s);
    let schemas: [fn() -> RefOr<Schema>; 14] = [
        entry_triggered,
        entry_evaluated,
        entry_not_readable,
        entry_asked,
        entry_asked_before,
        entry_ask_failed,
        entry_held,
        entry_fired,
        entry_entered,
        entry_repeated,
        entry_quiet,
        entry_action,
        entry_delivery,
        entry_finished,
    ];
    for ((_, name), schema) in ENTRIES.iter().zip(schemas) {
        add(s, name, schema, none);
    }
});

fn entry() -> RefOr<Schema> {
    union(
        "kind",
        &ENTRIES,
        "What happened in a run, or to a job of it, as `kind` says.",
    )
}

fn kind(value: &str, description: &str) -> ObjectBuilder {
    variant("kind", value, description)
}

/// The step and kind of a job's action.
fn action_of(object: ObjectBuilder) -> ObjectBuilder {
    object
        .property(
            "step",
            said(
                0,
                "The action's place in the rule: `0`, and `0.1` for the second action of what \
                 the first runs after.",
            ),
        )
        .required("step")
        .property(
            "action",
            said(0, "The action's kind: `send`, `notify`, `execute`…"),
        )
        .required("action")
}

fn entry_triggered() -> RefOr<Schema> {
    kind(
        "triggered",
        "What set the run off: the first entry of every run.",
    )
    .property("by", of::<Cause>("What it was."))
    .required("by")
    .into()
}

fn entry_evaluated() -> RefOr<Schema> {
    kind(
        "evaluated",
        "The rule's condition, for a row: the facts it read and whether it held.",
    )
    .property("holds", boolean("Whether it held."))
    .required("holds")
    .property(
        "facts",
        facts("The facts read, by path: those the condition reads and those the actions use."),
    )
    .required("facts")
    .property(
        "error",
        said(
            0,
            "Why it could not be evaluated, in English, when it could not: it did not hold.",
        ),
    )
    .into()
}

fn entry_not_readable() -> RefOr<Schema> {
    kind(
        "not_readable",
        "The row an event or a request names could not be read: the rule's reader may not see \
         it, or it is gone. Its condition was not evaluated, and it does not fire.",
    )
    .into()
}

fn entry_asked() -> RefOr<Schema> {
    kind(
        "asked",
        "The AI condition, for a row the condition held of.",
    )
    .property(
        "holds",
        boolean("Whether it held: a yes of at least the threshold."),
    )
    .required("holds")
    .property("answer", boolean("The AI's yes or no."))
    .required("answer")
    .property(
        "confidence",
        number("How sure it said it was, from 0 to 1."),
    )
    .required("confidence")
    .property(
        "threshold",
        number("The least confidence of a yes that fires."),
    )
    .required("threshold")
    .property("fields", extracted("What it extracted, by field."))
    .required("fields")
    .property("cost", of::<Cost>("What it cost."))
    .required("cost")
    .into()
}

fn entry_asked_before() -> RefOr<Schema> {
    kind(
        "asked_before",
        "What the AI answered of the row in this window to another run stands: this run asked \
         nothing.",
    )
    .property("holds", boolean("Whether it held."))
    .required("holds")
    .into()
}

fn entry_ask_failed() -> RefOr<Schema> {
    kind(
        "ask_failed",
        "The AI could not be asked: the row does not fire this time.",
    )
    .property("reason", said(0, "Why, in English."))
    .required("reason")
    .into()
}

fn entry_held() -> RefOr<Schema> {
    kind("held", "A limit held the row back: it does not fire.")
        .property("guard", of::<Guard>("Which."))
        .required("guard")
        .into()
}

fn entry_fired() -> RefOr<Schema> {
    kind("fired", "The row fired: its actions are jobs.")
        .property(
            "window",
            said(0, "The firing's window, which makes it fire once."),
        )
        .required("window")
        .property("jobs", jobs("The jobs, one per action."))
        .required("jobs")
        .into()
}

fn entry_entered() -> RefOr<Schema> {
    kind(
        "entered",
        "Another sweep, at the same time, found the row entered the state: it fires there, not \
         here.",
    )
    .into()
}

fn entry_repeated() -> RefOr<Schema> {
    kind(
        "repeated",
        "The row fired already in this window, or what an earlier firing queued has not \
         finished yet: nothing runs again.",
    )
    .property(
        "window",
        said(
            0,
            "The window that fired: this one, or the earlier firing's.",
        ),
    )
    .required("window")
    .into()
}

fn entry_quiet() -> RefOr<Schema> {
    action_of(kind(
        "quiet",
        "A message waits for the rule's quiet hours to end. Its step and kind are empty in an \
         entry logged by an engine older than this one, which named the job alone.",
    ))
    .property("job", of::<JobId>("Its job."))
    .required("job")
    .property("until", moment(false, "When it goes."))
    .required("until")
    .into()
}

fn entry_action() -> RefOr<Schema> {
    action_of(kind("action", "What became of a job."))
        .property("job", of::<JobId>("The job."))
        .required("job")
        .property("outcome", of::<Outcome>("What became of it."))
        .required("outcome")
        .into()
}

fn entry_delivery() -> RefOr<Schema> {
    kind(
        "delivery",
        "How far the message a job sent has got, as its provider told: each a status after \
         the job's last. Logged as the status is told, after the run is over.",
    )
    .property("job", of::<JobId>("The job."))
    .required("job")
    .property("step", said(0, "The action's place in the rule."))
    .required("step")
    .property("status", of::<Delivery>("How far it got."))
    .required("status")
    .property("message_id", said(0, "The provider's id of the message."))
    .required("message_id")
    .property(
        "at",
        moment(
            false,
            "When it got there, as the provider says, where it does: the entry's own moment is \
             when the status was told.",
        ),
    )
    .property(
        "reason",
        said(0, "Why it failed, in the provider's words, when it did."),
    )
    .into()
}

fn entry_finished() -> RefOr<Schema> {
    kind(
        "finished",
        "The run is over: the last entry of its own, though what became of its jobs, and of \
         their messages, is logged after it.",
    )
    .property(
        "evaluated",
        whole(0, "How many rows its condition was evaluated for."),
    )
    .required("evaluated")
    .property(
        "not_readable",
        whole(0, "How many rows it names it could not read."),
    )
    .required("not_readable")
    .property("fired", whole(0, "How many fired."))
    .required("fired")
    .property("outcome", of::<RunOutcome>("How it ended."))
    .required("outcome")
    .into()
}

component!(
    LogEntry,
    "AutomationLogEntry",
    log_entry,
    |s: &mut Schemas| {
        add_type::<RunId>(s);
        add_type::<RuleId>(s);
        add_type::<Entry>(s);
    }
);

fn log_entry() -> RefOr<Schema> {
    object("One entry of a rule's run log.")
        .property(
            "id",
            whole(1, "Its id: a run's entries are in the order of their ids."),
        )
        .required("id")
        .property("at", moment(false, "When it was logged."))
        .required("at")
        .property(
            "run",
            of::<RunId>("The run it belongs to: a job's entries belong to the run that fired it."),
        )
        .required("run")
        .property("rule", of::<RuleId>("The rule."))
        .required("rule")
        .property(
            "version",
            version_number("The version of the rule that ran."),
        )
        .required("version")
        .property(
            "key",
            row_key(
                true,
                "The row it is about, by its primary key; null for what is about the whole run, and \
                 for a row that took a sweep too long to read and that this version of the rule \
                 never fired for, which the rule may not see.",
            ),
        )
        .required("key")
        .property("entry", of::<Entry>("What happened."))
        .required("entry")
        .into()
}

component!(RunView, "AutomationRunView", run_view, |s: &mut Schemas| {
    add_type::<RunId>(s);
    add_type::<RuleId>(s);
    add_type::<Cause>(s);
    add_type::<RunOutcome>(s);
    add_type::<RowView>(s);
    add_type::<Cost>(s);
    add_type::<LogEntry>(s);
});

/// Milliseconds since the epoch, or null.
fn millis_or_null(description: &str) -> ObjectBuilder {
    ObjectBuilder::new()
        .schema_type(nullable(Type::Integer))
        .format(Some(SchemaFormat::KnownFormat(KnownFormat::Int64)))
        .description(Some(description))
}

fn run_view() -> RefOr<Schema> {
    object(
        "A run as its log tells it: what set it off, each row it decided, what became of each \
         job, and how it ended. Its names are in camelCase, as a web page reads them.",
    )
    .property("run", of::<RunId>("The run."))
    .required("run")
    .property("rule", of::<RuleId>("Its rule."))
    .required("rule")
    .property("version", version_number("The version that ran."))
    .required("version")
    .property(
        "cause",
        or_null::<Cause>("What set it off; null when the entries do not hold its start."),
    )
    .required("cause")
    .property(
        "started",
        millis_or_null(
            "When it started, in milliseconds since the epoch; null when the entries do not \
             hold its start.",
        ),
    )
    .required("started")
    .property(
        "finished",
        millis_or_null(
            "When it ended, in milliseconds since the epoch; null while it runs, or when the \
             entries do not hold its end.",
        ),
    )
    .required("finished")
    .property(
        "outcome",
        or_null::<RunOutcome>("How it ended; null while it runs."),
    )
    .required("outcome")
    .property(
        "evaluated",
        whole_or_null(
            0,
            "How many rows its condition was evaluated for, once it ended.",
        ),
    )
    .required("evaluated")
    .property(
        "notReadable",
        whole_or_null(
            0,
            "How many rows it names it could not read, once it ended.",
        ),
    )
    .required("notReadable")
    .property(
        "fired",
        whole_or_null(0, "How many rows fired, once it ended."),
    )
    .required("fired")
    .property(
        "rows",
        many::<RowView>("Each row it decided, in the order its first entry came."),
    )
    .required("rows")
    .property(
        "cost",
        of::<Cost>("What the AI cost, its condition and its answers together."),
    )
    .required("cost")
    .property(
        "other",
        many::<LogEntry>("The entries that are about no row and are no start or end."),
    )
    .required("other")
    .property(
        "partial",
        boolean(
            "Whether the entries hold only what was logged after its start: it is not known \
             to be running.",
        ),
    )
    .required("partial")
    .into()
}

component!(RowView, "AutomationRowView", row_view, |s: &mut Schemas| {
    add_type::<AiView>(s);
    add_type::<Guard>(s);
    add_type::<FiredView>(s);
    add_type::<JobView>(s);
});

fn row_view() -> RefOr<Schema> {
    object("One row of a run, decided.")
        .property("key", row_key(false, "The row, by its primary key."))
        .required("key")
        .property(
            "id",
            said(2, "The key as one text: the JSON of its values."),
        )
        .required("id")
        .property("facts", facts("The facts read, by path."))
        .required("facts")
        .property(
            "holds",
            boolean_or_null("Whether the condition held; null before it was evaluated."),
        )
        .required("holds")
        .property(
            "error",
            said_or_null(0, "Why it could not be evaluated, in English."),
        )
        .required("error")
        .property(
            "notReadable",
            boolean(
                "That it could not be read: the rule's reader may not see it, or it is gone. \
                 Its condition was not evaluated.",
            ),
        )
        .required("notReadable")
        .property("ai", or_null::<AiView>("What the AI said of it."))
        .required("ai")
        .property(
            "askedBefore",
            boolean_or_null(
                "That what the AI said of it in this window to another run stands, and whether \
                 it held.",
            ),
        )
        .required("askedBefore")
        .property(
            "askFailed",
            said_or_null(0, "Why the AI could not be asked, in English."),
        )
        .required("askFailed")
        .property("held", or_null::<Guard>("The limit that held it back."))
        .required("held")
        .property("fired", or_null::<FiredView>("Its firing."))
        .required("fired")
        .property(
            "entered",
            boolean("That another sweep found it entered the state first."),
        )
        .required("entered")
        .property(
            "repeated",
            said_or_null(
                0,
                "That it fired in this window already: the window that did.",
            ),
        )
        .required("repeated")
        .property(
            "jobs",
            many::<JobView>("What became of each of its jobs, in the order each was first named."),
        )
        .required("jobs")
        .into()
}

component!(AiView, "AutomationAiView", ai_view, |s: &mut Schemas| {
    add_type::<Cost>(s);
});

fn ai_view() -> RefOr<Schema> {
    object("What the AI said of a row.")
        .property(
            "holds",
            boolean("Whether it held: a yes of at least the threshold."),
        )
        .required("holds")
        .property("answer", boolean("The AI's yes or no."))
        .required("answer")
        .property(
            "confidence",
            number("How sure it said it was, from 0 to 1."),
        )
        .required("confidence")
        .property(
            "threshold",
            number("The least confidence of a yes that fires."),
        )
        .required("threshold")
        .property("fields", extracted("What it extracted, by field."))
        .required("fields")
        .property("cost", of::<Cost>("What it cost."))
        .required("cost")
        .into()
}

component!(
    FiredView,
    "AutomationFiredView",
    fired_view,
    |s: &mut Schemas| {
        add_type::<JobId>(s);
    }
);

fn fired_view() -> RefOr<Schema> {
    object("A row's firing.")
        .property("window", said(0, "Its window, which makes it fire once."))
        .required("window")
        .property("jobs", jobs("Its jobs, one per action."))
        .required("jobs")
        .into()
}

component!(JobView, "AutomationJobView", job_view, |s: &mut Schemas| {
    add_type::<JobId>(s);
    add_type::<Outcome>(s);
    add_type::<DeliveryView>(s);
    add_type::<JobMoment>(s);
});

fn job_view() -> RefOr<Schema> {
    object("What became of one job of a row.")
        .property("job", of::<JobId>("The job."))
        .required("job")
        .property(
            "step",
            said(
                0,
                "The action's place in the rule; empty until an entry says it.",
            ),
        )
        .required("step")
        .property(
            "action",
            said(0, "The action's kind; empty until an entry says it."),
        )
        .required("action")
        .property(
            "outcomes",
            many::<Outcome>("Each outcome logged, in order."),
        )
        .required("outcomes")
        .property(
            "outcome",
            or_null::<Outcome>("The last of them: where the job stands."),
        )
        .required("outcome")
        .property(
            "quietUntil",
            moment(
                true,
                "When a message of it waits for the quiet hours to end.",
            ),
        )
        .required("quietUntil")
        .property(
            "delivery",
            or_null::<DeliveryView>(
                "How far the message it sent has got: the furthest status its provider told, \
                 but for a job retried by hand, whose new message starts afresh.",
            ),
        )
        .required("delivery")
        .property(
            "history",
            many::<JobMoment>(
                "Each entry about it that is no delivery, in order: when it waited for the \
                 quiet hours and each outcome, with the moment of each.",
            ),
        )
        .required("history")
        .into()
}

component!(
    JobMoment,
    "AutomationJobMoment",
    job_moment,
    |s: &mut Schemas| {
        add_type::<Outcome>(s);
    }
);

fn job_moment() -> RefOr<Schema> {
    object("An entry of the log about a job: a wait for the quiet hours, or an outcome.")
        .property(
            "id",
            whole(1, "The entry's id: a run's entries are in its order."),
        )
        .required("id")
        .property("at", moment(false, "When it was logged."))
        .required("at")
        .property(
            "outcome",
            or_null::<Outcome>("The outcome; null for a wait for the quiet hours."),
        )
        .required("outcome")
        .property(
            "quietUntil",
            moment(
                true,
                "Until when its message waits for the quiet hours; null for an outcome.",
            ),
        )
        .required("quietUntil")
        .into()
}

component!(
    DeliveryView,
    "AutomationDeliveryView",
    delivery_view,
    |s: &mut Schemas| {
        add_type::<Delivery>(s);
    }
);

fn delivery_view() -> RefOr<Schema> {
    object("How far a job's message has got.")
        .property("status", of::<Delivery>("Its status."))
        .required("status")
        .property("messageId", said(0, "The provider's id of the message."))
        .required("messageId")
        .property(
            "at",
            moment(
                true,
                "When it got there, as the provider says, where it does.",
            ),
        )
        .required("at")
        .property(
            "reason",
            said_or_null(0, "Why it failed, in the provider's words."),
        )
        .required("reason")
        .into()
}

component!(
    RunSummary,
    "AutomationRunSummary",
    run_summary,
    |s: &mut Schemas| {
        add_type::<RunId>(s);
        add_type::<RuleId>(s);
        add_type::<Cause>(s);
        add_type::<RunOutcome>(s);
        add_type::<JobSummary>(s);
        add_type::<JobId>(s);
    }
);

fn run_summary() -> RefOr<Schema> {
    object(
        "A run in a list: how it started and ended, and how many of its jobs ended how; of a \
         size that does not grow with the rows the run decided nor with the jobs it made.",
    )
    .property("run", of::<RunId>("The run."))
    .required("run")
    .property("rule", of::<RuleId>("Its rule."))
    .required("rule")
    .property("version", version_number("The version that ran."))
    .required("version")
    .property(
        "first",
        moment(
            false,
            "When the first of its entries the log still keeps was logged: its start, unless \
             the log no longer has it.",
        ),
    )
    .required("first")
    .property(
        "cause",
        or_null::<Cause>("What set it off; null when its start is no longer in the log."),
    )
    .required("cause")
    .property(
        "started",
        moment(
            true,
            "When it started; null when its start is no longer in the log.",
        ),
    )
    .required("started")
    .property(
        "finished",
        moment(true, "When it ended; null while it runs."),
    )
    .required("finished")
    .property(
        "outcome",
        or_null::<RunOutcome>("How it ended; null while it runs."),
    )
    .required("outcome")
    .property(
        "evaluated",
        whole_or_null(
            0,
            "How many rows its condition was evaluated for, once it ended.",
        ),
    )
    .required("evaluated")
    .property(
        "not_readable",
        whole_or_null(
            0,
            "How many rows it names it could not read, once it ended.",
        ),
    )
    .required("not_readable")
    .property(
        "fired",
        whole_or_null(0, "How many rows fired, once it ended."),
    )
    .required("fired")
    .property(
        "ended",
        ObjectBuilder::new()
            .schema_type(Type::Object)
            .description(Some(
                "How many of its jobs that have ended ended each way, by the name of their last \
                 outcome: a job not ended yet is counted in `unfinished` alone, and one with no \
                 outcome logged in neither.",
            ))
            .property_names(Some(
                ObjectBuilder::new()
                    .schema_type(Type::String)
                    .enum_values(Some(OUTCOMES.iter().map(|(name, _)| *name)))
                    .description(Some("The name of an outcome, as a job's outcome says it.")),
            ))
            .additional_properties(Some(whole(1, "How many jobs ended so."))),
    )
    .required("ended")
    .property(
        "unfinished",
        whole(
            0,
            "How many of its jobs have not ended yet: they wait to run, run, or wait for an \
             answer or a moment.",
        ),
    )
    .required("unfinished")
    .property(
        "failed",
        or_null::<JobSummary>(
            "The first of its ended jobs, in the order each first had an outcome, whose last \
             outcome is `dead`: what failed for good; null when none did.",
        ),
    )
    .required("failed")
    .into()
}

component!(
    JobSummary,
    "AutomationJobSummary",
    job_summary,
    |s: &mut Schemas| {
        add_type::<JobId>(s);
        add_type::<Outcome>(s);
    }
);

fn job_summary() -> RefOr<Schema> {
    action_of(object(
        "What became of a job last, as a run in a list says it.",
    ))
    .property("job", of::<JobId>("The job."))
    .required("job")
    .property("outcome", of::<Outcome>("Its last outcome."))
    .required("outcome")
    .property("at", moment(false, "When that was logged."))
    .required("at")
    .into()
}

component!(Waiting, "AutomationWaiting", waiting, none);

fn waiting() -> RefOr<Schema> {
    object("What of a rule waits: what a new version of it, or its deactivation, cancels.")
        .property(
            "follow_ups",
            whole(0, "Its follow-ups that wait for their time."),
        )
        .required("follow_ups")
        .property(
            "approvals",
            whole(0, "Its approvals that wait for an answer."),
        )
        .required("approvals")
        .into()
}
