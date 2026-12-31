//! The schemas of what an application answers an editor besides a rule:
//! the facts it lists ([`Listing`]), what only the application knows that
//! a rule may use ([`Vocabulary`]), a rule tested against the past
//! ([`Backtest`]) and a rule drafted from a description ([`Drafted`]).
//! Answered, never sent: each is described, as the contract of an answer
//! asks.

use super::log::{boolean, facts, many, number, row_key, whole};
use super::*;
use crate::engine::{
    Backtest, Cost, Drafted, EventType, Firing, MessageTemplate, Method, Missing, MissingKind,
    Named, Operation, OwnerAt, PlanSummary, Vocabulary,
};
use crate::{FactKind, FieldKind, ListedFact, ListedRelation, ListedSubject, Listing, ValueType};

/// A list of texts.
fn texts(description: &str) -> ArrayBuilder {
    ArrayBuilder::new()
        .items(said(0, "One of them."))
        .description(Some(description))
}

component!(Listing, "AutomationListing", listing, |s: &mut Schemas| {
    add_type::<ListedSubject>(s);
    add_type::<Thresholds>(s);
});

fn listing() -> RefOr<Schema> {
    object(
        "The facts a rule can name, as an editor lists them: every subject a rule can be \
         about, in the catalogue's order, and the confidences an AI condition may ask for.",
    )
    .property("subjects", many::<ListedSubject>("The subjects."))
    .required("subjects")
    .property(
        "thresholds",
        of::<Thresholds>(
            "The confidences an AI condition's threshold may be: what a rule is saved with, \
             and what an editor offers.",
        ),
    )
    .required("thresholds")
    .into()
}

component!(Thresholds, "AutomationThresholds", thresholds, none);

fn thresholds() -> RefOr<Schema> {
    object("The confidences an AI condition's threshold may be, both ends included.")
        .property("least", number("The least, from 0."))
        .required("least")
        .property("most", number("The most, to 1."))
        .required("most")
        .into()
}

component!(
    ListedSubject,
    "AutomationListedSubject",
    listed_subject,
    |s: &mut Schemas| {
        add_type::<ListedFact>(s);
        add_type::<ListedRelation>(s);
    }
);

fn listed_subject() -> RefOr<Schema> {
    object("A kind of record a rule can be about, and what a rule can say of it.")
        .property("name", said(1, "Its name: what a rule's `subject` says."))
        .required("name")
        .property(
            "description",
            said_or_null(0, "What it is, when the application says."),
        )
        .required("description")
        .property(
            "key",
            ArrayBuilder::new()
                .schema_type(nullable(Type::Array))
                .items(said(1, "A column of the key."))
                .description(Some(
                    "The columns of its primary key, in the key's order: what names one of its \
                     records. Null when it has none the rules can read all of, and no rule can \
                     be about it.",
                )),
        )
        .required("key")
        .property(
            "facts",
            many::<ListedFact>(
                "Its fields, in the table's order, then the facts defined on it, by name.",
            ),
        )
        .required("facts")
        .property(
            "relations",
            many::<ListedRelation>("Its relations to other subjects, by name."),
        )
        .required("relations")
        .into()
}

component!(
    ListedFact,
    "AutomationListedFact",
    listed_fact,
    |s: &mut Schemas| {
        add_type::<FactKind>(s);
        add_type::<ValueType>(s);
        add_type::<FieldKind>(s);
    }
);

fn listed_fact() -> RefOr<Schema> {
    object("A fact of a subject: a field, or one defined on it.")
        .property(
            "name",
            said(1, "Its name, the last segment of a path that reaches it."),
        )
        .required("name")
        .property("kind", of::<FactKind>("What it is."))
        .required("kind")
        .property(
            "value_type",
            or_null::<ValueType>(
                "The type of its values in a condition; null for a field no condition can use.",
            ),
        )
        .required("value_type")
        .property(
            "field_type",
            or_null::<FieldKind>(
                "A field's type, and a keyed value's as it is declared; null for another \
                 defined fact.",
            ),
        )
        .required("field_type")
        .property(
            "values",
            texts(
                "An enumerated field's values, in their order, and a keyed list's options; \
                 empty for any other.",
            ),
        )
        .required("values")
        .property(
            "labels",
            texts(
                "What a person calls each of its values, in their order: a keyed choice's \
                 labels. Absent for any other, whose values are their own names.",
            ),
        )
        .property("nullable", boolean("Whether it may be null."))
        .required("nullable")
        .property(
            "description",
            said_or_null(0, "What it is, when the application says."),
        )
        .required("description")
        .into()
}

component!(FactKind, "AutomationFactKind", fact_kind, none);

fn fact_kind() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["field", "calculated", "registered", "keyed"]))
        .description(Some(
            "What a fact is: a `field` of the subject's table; a `calculated` fact, a formula \
             over its fields and its lists; a `registered` fact, which the application \
             computes; or a `keyed` value read by key from a related list.",
        ))
        .into()
}

component!(ValueType, "AutomationValueType", value_type, none);

fn value_type() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["bool", "int", "double", "string", "timestamp"]))
        .description(Some(
            "The type of a fact's values in a condition: a boolean, a whole number, a number, \
             a text, or a moment.",
        ))
        .into()
}

component!(FieldKind, "AutomationFieldKind", field_kind, none);

fn field_kind() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some([
            "text",
            "integer",
            "decimal",
            "boolean",
            "timestamp",
            "date",
            "uuid",
            "json",
            "enum",
            "other",
        ]))
        .description(Some(
            "A field's type, as the database holds it: `text`, `integer`, `decimal`, \
             `boolean`, `timestamp`, `date`, `uuid`, `json`, `enum` (its values listed), or \
             `other`, which a condition cannot use.",
        ))
        .into()
}

component!(
    ListedRelation,
    "AutomationListedRelation",
    listed_relation,
    none
);

fn listed_relation() -> RefOr<Schema> {
    object("A relation of a subject, as a fact's path walks it.")
        .property("name", said(1, "Its name: a segment of a path."))
        .required("name")
        .property("target", said(1, "The subject it leads to."))
        .required("target")
        .property(
            "columns",
            texts(
                "The subject's columns it joins on, in the key's order: of a relation to one \
                 record, its foreign key's; of a list, the subject's key.",
            ),
        )
        .required("columns")
        .property(
            "many",
            boolean(
                "Whether it leads to many records: a list, which only an aggregation reads, and \
                 no condition walks.",
            ),
        )
        .required("many")
        .property(
            "description",
            said_or_null(0, "What it is, when the application says."),
        )
        .required("description")
        .into()
}

component!(
    Vocabulary,
    "AutomationVocabulary",
    vocabulary,
    |s: &mut Schemas| {
        add_type::<EventType>(s);
        add_type::<Operation>(s);
        add_type::<Named>(s);
        add_type::<MessageTemplate>(s);
        add_type::<Channel>(s);
        add_type::<SharedFact>(s);
    }
);

fn vocabulary() -> RefOr<Schema> {
    object(
        "What only the application knows that a rule may use, besides the facts: the events \
         it emits, the writes it makes, its documents, audiences, message templates and \
         channels, and the facts its owner shares among its rules. Documents, templates and \
         channels absent are any the application names; listed, these and no other — none \
         when the list is empty.",
    )
    .property(
        "events",
        many::<EventType>("The events a rule may listen to; absent, no event rule."),
    )
    .property(
        "operations",
        many::<Operation>("The writes an `execute` action may ask for; absent, none."),
    )
    .property(
        "documents",
        many::<Named>("The documents a `document` action may ask for."),
    )
    .property(
        "audiences",
        many::<Named>("Who a notice or an approval may go to; absent, anyone."),
    )
    .property(
        "templates",
        many::<MessageTemplate>(
            "The templates a message may use: a channel none of them is of has none.",
        ),
    )
    .property(
        "channels",
        many::<Channel>("The channels a message may go by; absent, all three."),
    )
    .property(
        "shared",
        many::<SharedFact>("The calculated facts the owner shares among its rules."),
    )
    .into()
}

component!(
    EventType,
    "AutomationEventType",
    event_type,
    |s: &mut Schemas| {
        add_type::<EventKey>(s);
        add_type::<OwnerAt>(s);
    }
);

fn event_type() -> RefOr<Schema> {
    object("An event a rule may listen to.")
        .property(
            "type",
            said(1, "Its CloudEvents type, as `order.placed.v1`."),
        )
        .required("type")
        .property(
            "subject",
            said(
                1,
                "The subject whose records it names; absent for every subject.",
            ),
        )
        .property("label", said(0, "What a person calls it."))
        .property("description", said(0, "What it means."))
        .property(
            "key",
            of::<EventKey>("Where it names the records of its subject, when the application says."),
        )
        .property(
            "owner",
            of::<OwnerAt>("Where it names its owner, when the application says."),
        )
        .into()
}

component!(OwnerAt, "AutomationOwnerAt", owner_at, none);

fn owner_at() -> RefOr<Schema> {
    AnyOfBuilder::new()
        .item(
            ObjectBuilder::new()
                .schema_type(Type::String)
                .enum_values(Some(["attribute"]))
                .description(Some("Its CloudEvents extension attribute `owner`.")),
        )
        .item(
            object("A JSON pointer into its body.")
                .property(
                    "body",
                    said(
                        0,
                        "The pointer (`/tenant`): a text there, or a number written as its \
                         digits.",
                    ),
                )
                .required("body"),
        )
        .description(Some(
            "Where an event names its owner: the text `attribute`, its CloudEvents extension \
             attribute; or an object of a JSON pointer into its body.",
        ))
        .into()
}

component!(
    Operation,
    "AutomationVocabularyOperation",
    operation,
    |s: &mut Schemas| {
        add_type::<Method>(s);
    }
);

fn operation() -> RefOr<Schema> {
    object("A write of the application an `execute` action may ask for.")
        .property("name", said(1, "The name the application knows it by."))
        .required("name")
        .property(
            "subject",
            said(
                1,
                "The subject it acts on: a rule about that subject alone may ask for it, but a \
                 `create`, which makes a record of it from a rule about any subject. Absent, \
                 every subject.",
            ),
        )
        .property(
            "method",
            of::<Method>("What it does to its subject, when the application says."),
        )
        .property("label", said(0, "What a person calls it."))
        .property("description", said(0, "What it does."))
        .property(
            "input",
            ObjectBuilder::new()
                .schema_type(Type::Object)
                .description(Some("The JSON Schema of its input.")),
        )
        .into()
}

component!(Method, "AutomationVocabularyMethod", method, none);

fn method() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["create", "update"]))
        .description(Some(
            "What a write does to its subject: `create` makes a record of it; `update` changes \
             the record of the rule.",
        ))
        .into()
}

component!(Named, "AutomationNamed", named, none);

fn named() -> RefOr<Schema> {
    object("Something the application names: a document, an audience.")
        .property("name", said(1, "Its name: what a rule names it by."))
        .required("name")
        .property("label", said(0, "What a person calls it."))
        .property("description", said(0, "What it is."))
        .into()
}

component!(
    MessageTemplate,
    "AutomationMessageTemplate",
    message_template,
    |s: &mut Schemas| {
        add_type::<Channel>(s);
    }
);

fn message_template() -> RefOr<Schema> {
    object("A template a message provider holds.")
        .property("name", said(1, "Its name: what a message names it by."))
        .required("name")
        .property("channel", of::<Channel>("Its channel; absent for any."))
        .property(
            "language",
            said(0, "Its language, when the provider asks: `es_MX`."),
        )
        .property("variables", texts("Its variables, in its order."))
        .required("variables")
        .property("label", said(0, "What a person calls it."))
        .property("description", said(0, "What it says."))
        .into()
}

component!(
    Backtest,
    "AutomationBacktest",
    backtest,
    |s: &mut Schemas| {
        add_type::<RuleId>(s);
        add_type::<Firing>(s);
    }
);

fn backtest() -> RefOr<Schema> {
    object("What a rule would have done over a period of the past: nothing was done.")
        .property("rule", of::<RuleId>("The rule."))
        .required("rule")
        .property(
            "version",
            version_number("The version tested: the current one."),
        )
        .required("version")
        .property(
            "moments",
            whole(
                0,
                "How many moments it was evaluated at: the ticks of a sweep, the events of an \
                 event rule.",
            ),
        )
        .required("moments")
        .property(
            "firings",
            many::<Firing>("Every time it would have fired, in order."),
        )
        .required("firings")
        .property(
            "asks_ai",
            boolean(
                "Whether the rule asks the AI, which a test never does: each firing is a record \
                 the AI would have been asked about, and fired only on its yes.",
            ),
        )
        .required("asks_ai")
        .property(
            "as_of",
            boolean(
                "Whether the rule's subject was read as it was at each moment; otherwise as it \
                 is now, aggregations alone by their time, and the firings of a sweep that \
                 fires on entering hold the rows its condition held of before the period, which \
                 an activation at its start would not have fired for.",
            ),
        )
        .required("as_of")
        .into()
}

component!(Firing, "AutomationFiring", firing, none);

fn firing() -> RefOr<Schema> {
    object("A record a rule would have fired for.")
        .property("at", moment(false, "When."))
        .required("at")
        .property("key", row_key(false, "The record, by its primary key."))
        .required("key")
        .property(
            "facts",
            facts("The facts the rule read of it then, by path."),
        )
        .required("facts")
        .into()
}

component!(Drafted, "AutomationDrafted", drafted, |s: &mut Schemas| {
    add_type::<DraftDefinition>(s);
    add_type::<Missing>(s);
    add_type::<Cost>(s);
});

fn drafted() -> RefOr<Schema> {
    object("A rule drafted from a description: never saved, never active.")
        .property(
            "definition",
            of::<DraftDefinition>(
                "The draft: every fact, event, operation and name in it is one the application \
                 has; what is missing is empty.",
            ),
        )
        .required("definition")
        .property(
            "missing",
            many::<Missing>(
                "What the person still has to say, and what was taken out, in the order of the \
                 steps.",
            ),
        )
        .required("missing")
        .property("cost", of::<Cost>("What asking the AI cost."))
        .required("cost")
        .into()
}

component!(Missing, "AutomationMissing", missing, |s: &mut Schemas| {
    add_type::<MissingKind>(s);
    add_type::<InvalidCode>(s);
    add_type::<Unlisted>(s);
});

fn missing() -> RefOr<Schema> {
    object("Something a draft lacks, at a part of it.")
        .property(
            "part",
            said(
                0,
                "Where, as a path into the rule's JSON: `trigger.types`, `actions[1].audience`; \
                 empty for what the AI wrote that no part of a rule has a place for.",
            ),
        )
        .required("part")
        .property(
            "kind",
            of::<MissingKind>(
                "Whether the description left it out, or the AI wrote what the rule cannot hold.",
            ),
        )
        .required("kind")
        .property(
            "detail",
            said(
                0,
                "The AI's question to the person, or why what it wrote was taken out, in \
                 English.",
            ),
        )
        .required("detail")
        .property(
            "code",
            of::<InvalidCode>(
                "Why, as the code of what the checks found there, to word in any language; \
                 absent for a question the AI asked.",
            ),
        )
        .property(
            "unlisted",
            of::<Unlisted>(
                "What the AI named that the application does not have, when that is why the \
                 part was refused.",
            ),
        )
        .into()
}

component!(MissingKind, "AutomationMissingKind", missing_kind, none);

fn missing_kind() -> RefOr<Schema> {
    ObjectBuilder::new()
        .schema_type(Type::String)
        .enum_values(Some(["unresolved", "refused"]))
        .description(Some(
            "Why a part of a draft is missing: `unresolved`, the description does not say it \
             and the person does; `refused`, what the AI wrote there is not something the rule \
             can hold, and was taken out.",
        ))
        .into()
}

component!(PlanSummary, "AutomationPlanSummary", plan_summary, none);

fn plan_summary() -> RefOr<Schema> {
    object(
        "What reading a rule's records cost the database, as its query plan said it, beside the \
         parts of its condition evaluated in memory.",
    )
    .property(
        "execution_ms",
        number("How long the query ran, in milliseconds; null when it did not finish.")
            .schema_type(nullable(Type::Number)),
    )
    .required("execution_ms")
    .property(
        "timed_out",
        boolean("Whether the database cancelled the query before it finished."),
    )
    .required("timed_out")
    .property(
        "seq_scan_rows",
        whole(
            0,
            "How many rows the plan read table by table, without an index: those it kept and \
             those its filters removed, in every loop.",
        ),
    )
    .required("seq_scan_rows")
    .property("rows", whole(0, "How many rows the query answered."))
    .required("rows")
    .property(
        "in_memory",
        texts("The parts of the condition evaluated in memory rather than by the database."),
    )
    .required("in_memory")
    .into()
}
