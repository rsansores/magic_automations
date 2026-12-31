//! The schemas held to what an API's contract owes a stranger — every
//! type and property described, every text, number and list bounded,
//! no free-form object, every `oneOf` discriminated — and to what the
//! engine reads: what it reads validates, and what it refuses does not.

use super::*;
use crate::engine::{Schedule, TimeOfDay};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

/// The schemas of what is sent and of what is answered, by name, as
/// `modify` lays them out: the operations' inputs said, the thresholds
/// narrowed.
fn document_with(modify: &dyn Modify) -> (Map<String, Value>, BTreeSet<String>) {
    let mut schemas = Schemas::new();
    add_type::<Saving>(&mut schemas);
    add_type::<RuleId>(&mut schemas);
    add_type::<RuleStatus>(&mut schemas);
    add_type::<Existing>(&mut schemas);
    let mut sent: BTreeSet<String> = schemas.iter().map(|(n, _)| n.clone()).collect();
    add_type::<Rule>(&mut schemas);
    add_type::<Version>(&mut schemas);
    add_type::<Invalid>(&mut schemas);
    add_type::<WaitingApproval>(&mut schemas);
    add_type::<DraftDefinition>(&mut schemas);
    answered(&mut schemas);
    let mut api = OpenApi::default();
    api.components = Some(utoipa::openapi::Components::default());
    if let Some(components) = api.components.as_mut() {
        components.schemas = schemas.into_iter().collect();
    }
    modify.modify(&mut api);
    let all: Map<String, Value> = serde_json::to_value(api).unwrap()["components"]["schemas"]
        .as_object()
        .unwrap()
        .clone();
    sent.retain(|name| all.contains_key(name));
    sent.extend(
        all.keys()
            .filter(|name| name.starts_with("AutomationOperation"))
            .cloned(),
    );
    (all, sent)
}

/// The schemas of what an application answers besides a rule: the run
/// log, its views and summaries, and what an editor reads.
fn answered(schemas: &mut Schemas) {
    use crate::engine::{
        Backtest, Drafted, LogEntry, PlanSummary, RunSummary, RunView, Vocabulary, Waiting,
    };
    add_type::<LogEntry>(schemas);
    add_type::<RunView>(schemas);
    add_type::<RunSummary>(schemas);
    add_type::<Waiting>(schemas);
    add_type::<crate::Listing>(schemas);
    add_type::<Vocabulary>(schemas);
    add_type::<Backtest>(schemas);
    add_type::<Drafted>(schemas);
    add_type::<PlanSummary>(schemas);
}

/// [`document_with`] the default input of an operation: any JSON.
fn document() -> (Map<String, Value>, BTreeSet<String>) {
    document_with(&OperationInputs::new())
}

/// The operations of a shop, each input described and closed.
fn operations() -> OperationInputs {
    let input = |property: &str| {
        serde_json::from_value::<Schema>(json!({
            "type": "object",
            "description": "What the operation acts on.",
            "properties": {property: {"type": "string", "maxLength": 36, "description": "Its id."}},
            "required": [property],
            "additionalProperties": false
        }))
        .unwrap()
    };
    OperationInputs::new()
        .operation("hold_order", input("order"))
        .operation("hold", input("customer"))
        .operation("hold-order", input("order"))
        .operation("hold", input("any"))
}

/// The JSON types `schema` says.
fn types(schema: &Value) -> Vec<&str> {
    match &schema["type"] {
        Value::String(t) => vec![t.as_str()],
        Value::Array(ts) => ts.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// The schema a `$ref` names, and its name.
fn resolve<'a>(schemas: &'a Map<String, Value>, reference: &'a str) -> (&'a str, &'a Value) {
    let name = reference
        .strip_prefix("#/components/schemas/")
        .unwrap_or_else(|| panic!("{reference} is no schema of the document"));
    let schema = schemas
        .get(name)
        .unwrap_or_else(|| panic!("{name} is not in the document"));
    (name, schema)
}

/// What is wrong with a description, for a reader of the document.
fn unfit(text: &str) -> Option<&'static str> {
    if text.trim().is_empty() {
        Some("is empty")
    } else if text.contains("::") || text.contains("](") {
        Some("names the code")
    } else if ["serde", "utoipa", "rustdoc", "crate"]
        .iter()
        .any(|w| text.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w))
    {
        Some("names the implementation")
    } else {
        None
    }
}

/// Everything `schema`, at `at`, owes a caller: described; and, sent,
/// bounded and typed, every `oneOf` discriminated.
fn breaches(
    schemas: &Map<String, Value>,
    at: &str,
    schema: &Value,
    sent: bool,
    out: &mut Vec<String>,
) {
    if let Some(reference) = schema["$ref"].as_str() {
        resolve(schemas, reference);
        return;
    }
    if let Some(problem) = schema["description"]
        .as_str()
        .map_or(Some("has none"), unfit)
    {
        out.push(format!("{at}: its description {problem}"));
    }
    if let Some(alternatives) = schema["oneOf"].as_array() {
        let nullable = alternatives.len() == 2
            && types(&alternatives[0]) == ["null"]
            && alternatives[1]["$ref"].is_string();
        if !nullable {
            discriminated(schemas, at, schema, alternatives, out);
        }
        return;
    }
    if let Some(alternatives) = schema["anyOf"].as_array() {
        let mut kinds = BTreeSet::new();
        for (i, alternative) in alternatives.iter().enumerate() {
            if !types(alternative).into_iter().all(|t| kinds.insert(t)) {
                out.push(format!("{at}: alternatives of one type"));
            }
            breaches(schemas, &format!("{at}({i})"), alternative, sent, out);
        }
        return;
    }
    if let Some(properties) = schema["properties"].as_object() {
        for (name, property) in properties {
            let here = format!("{at}.{name}");
            if property["description"].as_str().is_none() {
                out.push(format!("{here}: not described where it is used"));
            }
            breaches(schemas, &here, property, sent, out);
        }
    }
    if let Some(items) = schema.get("items") {
        breaches(schemas, &format!("{at}[]"), items, sent, out);
    }
    if !sent {
        return;
    }
    let ty = types(schema);
    let has = |key: &str| schema.get(key).is_some();
    if ty.contains(&"string") && !(has("maxLength") || has("pattern") || has("enum")) {
        out.push(format!("{at}: a text with no bound"));
    }
    if (ty.contains(&"number") || ty.contains(&"integer"))
        && !(has("enum") || (has("minimum") && has("maximum")))
    {
        out.push(format!("{at}: a number with no range"));
    }
    if ty.contains(&"array") && !has("maxItems") {
        out.push(format!("{at}: a list with no length"));
    }
    if ty.contains(&"object")
        && !(has("properties") && schema["additionalProperties"] == json!(false))
    {
        out.push(format!("{at}: a free-form object"));
    }
    if ty.is_empty() {
        out.push(format!("{at}: no type"));
    }
}

/// Whether a union's alternatives are each a named schema, its tag's value
/// mapped to it, and that schema says that value of its tag and no other.
fn discriminated(
    schemas: &Map<String, Value>,
    at: &str,
    schema: &Value,
    alternatives: &[Value],
    out: &mut Vec<String>,
) {
    let tag = schema["discriminator"]["propertyName"].as_str();
    let mapping = schema["discriminator"]["mapping"].as_object();
    let (Some(tag), Some(mapping)) = (tag, mapping) else {
        return out.push(format!("{at}: a union with no discriminator"));
    };
    let refs: BTreeSet<&str> = alternatives
        .iter()
        .filter_map(|a| a["$ref"].as_str())
        .collect();
    let mapped: BTreeSet<&str> = mapping.values().filter_map(Value::as_str).collect();
    if refs.len() != alternatives.len() || refs != mapped {
        out.push(format!("{at}: its mapping is not its alternatives"));
    }
    for (value, reference) in mapping {
        says(
            schemas,
            at,
            reference.as_str().unwrap_or_default(),
            tag,
            value,
            out,
        );
    }
}

/// Whether the schema `reference` names says `tag: value`, and nothing
/// else of `tag`: itself, or each alternative of it.
fn says(
    schemas: &Map<String, Value>,
    at: &str,
    reference: &str,
    tag: &str,
    value: &str,
    out: &mut Vec<String>,
) {
    let (name, alternative) = resolve(schemas, reference);
    if let Some(alternatives) = alternative["oneOf"].as_array() {
        for inner in alternatives {
            says(
                schemas,
                at,
                inner["$ref"].as_str().unwrap_or_default(),
                tag,
                value,
                out,
            );
        }
        return;
    }
    let said = &alternative["properties"][tag];
    let required = alternative["required"]
        .as_array()
        .is_some_and(|r| r.contains(&json!(tag)));
    if said["enum"] != json!([value]) || !required {
        out.push(format!("{at}: {name} does not say `{tag}: {value}`"));
    }
}

/// Everything the schemas of `document` owe a caller and do not keep.
fn every_breach((schemas, sent): &(Map<String, Value>, BTreeSet<String>)) -> Vec<String> {
    let mut out = Vec::new();
    for (name, schema) in schemas {
        assert!(name.starts_with("Automation"), "{name}");
        breaches(schemas, name, schema, sent.contains(name), &mut out);
    }
    out
}

#[test]
fn every_schema_keeps_the_contract_once_the_operations_are_said() {
    let said = document_with(&operations());
    assert_eq!(every_breach(&said), Vec::<String>::new());
    let (schemas, sent) = &said;
    for name in [
        "AutomationDefinition",
        "AutomationTrigger",
        "AutomationAction",
        "AutomationApprovalAction",
        "AutomationExecuteAction",
        "AutomationOperationHoldOrder",
        "AutomationOperationHold",
        "AutomationOperationHoldOrder1",
        "AutomationFormula",
        "AutomationAggregation",
        "AutomationSharedFact",
    ] {
        assert!(sent.contains(name), "{name} is not among what is sent");
    }
    assert!(!sent.contains("AutomationRule"));
    assert!(!schemas.contains_key("AutomationOperationInput"));
    // Laid over again, it is as it was.
    let mut api = OpenApi::default();
    api.components = Some(utoipa::openapi::Components::default());
    if let Some(components) = api.components.as_mut() {
        let mut all = Schemas::new();
        add_type::<Saving>(&mut all);
        components.schemas = all.into_iter().collect();
        components
            .schemas
            .insert("AutomationOperationHoldOrder1".into(), Object::new().into());
    }
    operations().modify(&mut api);
    let once = serde_json::to_value(&api).unwrap();
    operations().modify(&mut api);
    assert_eq!(serde_json::to_value(&api).unwrap(), once);
    let held = &once["components"]["schemas"];
    assert!(held["AutomationOperationHoldOrder2"]["properties"]["input"].is_object());
    // The operation said twice is its last input.
    assert_eq!(
        schemas["AutomationOperationHold"]["properties"]["input"]["required"],
        json!(["any"])
    );
}

/// Unsaid, an operation's input is any JSON within the bounds: the one
/// free-form object of the document.
#[test]
fn an_operations_input_unsaid_is_the_one_free_form_object() {
    assert_eq!(
        every_breach(&document()),
        ["AutomationOperationInput(0): a free-form object"]
    );
}

/// A host that names a rule in a type of its own gets every schema it
/// reaches into its document.
#[test]
fn a_host_document_holds_every_schema_a_rule_reaches() {
    #[derive(utoipa::ToSchema, serde::Serialize)]
    struct Create {
        name: String,
        saving: Saving,
    }

    #[derive(utoipa::OpenApi)]
    #[openapi(components(schemas(
        Create,
        Rule,
        Invalid,
        DraftDefinition,
        crate::engine::LogEntry,
        crate::engine::RunView,
        crate::engine::RunSummary,
        crate::engine::Waiting,
        crate::Listing,
        crate::engine::Vocabulary,
        crate::engine::Backtest,
        crate::engine::Drafted,
        crate::engine::PlanSummary,
    )))]
    struct Api;

    let mut api = <Api as utoipa::OpenApi>::openapi();
    operations().modify(&mut api);
    let api = serde_json::to_value(api).unwrap();
    let held: BTreeSet<&str> = api["components"]["schemas"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let (schemas, _) = document_with(&operations());
    for name in schemas.keys() {
        if ![
            "AutomationRuleStatus",
            "AutomationExisting",
            "AutomationVersion",
            "AutomationRenamed",
            "AutomationWaitingApproval",
        ]
        .contains(&name.as_str())
        {
            assert!(held.contains(name.as_str()), "{name} is missing: {held:?}");
        }
    }
    assert_eq!(
        api["components"]["schemas"]["Create"]["properties"]["saving"]["$ref"],
        "#/components/schemas/AutomationSaving"
    );
}

/// What is wrong with `value` as `schema` says, each at its path; and every
/// property of a named schema `value` has, in `seen`.
struct Validator<'a> {
    schemas: &'a Map<String, Value>,
    seen: BTreeSet<(String, String)>,
}

impl Validator<'_> {
    fn errors(&mut self, name: &str, value: &Value) -> Vec<String> {
        let mut out = Vec::new();
        let schema = self.schemas[name].clone();
        self.check(name, &schema, value, "", &mut out);
        out
    }

    fn check(
        &mut self,
        within: &str,
        schema: &Value,
        value: &Value,
        at: &str,
        out: &mut Vec<String>,
    ) {
        if let Some(reference) = schema["$ref"].as_str() {
            let (name, target) = resolve(self.schemas, reference);
            let target = target.clone();
            return self.check(name, &target, value, at, out);
        }
        if let Some(alternatives) = schema["oneOf"].as_array().or(schema["anyOf"].as_array()) {
            if let Some(tag) = schema["discriminator"]["propertyName"].as_str() {
                let chosen = value[tag]
                    .as_str()
                    .and_then(|v| schema["discriminator"]["mapping"][v].as_str());
                match chosen {
                    Some(reference) => {
                        let target = json!({ "$ref": reference });
                        self.check(within, &target, value, at, out);
                    }
                    None => out.push(format!("{at}: no alternative is tagged so")),
                }
            } else if !alternatives.iter().any(|a| {
                let mut none = Vec::new();
                self.check(within, a, value, at, &mut none);
                none.is_empty()
            }) {
                out.push(format!("{at}: none of the alternatives"));
            }
            return;
        }
        let ty = types(schema);
        let is = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        if !ty.is_empty() && !ty.contains(&is) && !(is == "integer" && ty.contains(&"number")) {
            return out.push(format!("{at}: a {is}, not a {ty:?}"));
        }
        if let Some(values) = schema["enum"].as_array() {
            if !values.contains(value) {
                out.push(format!("{at}: {value} is none of {values:?}"));
            }
        }
        let number = |key: &str| schema[key].as_f64();
        match value {
            Value::String(text) => {
                let length = text.chars().count() as f64;
                if number("maxLength").is_some_and(|m| length > m)
                    || number("minLength").is_some_and(|m| length < m)
                {
                    out.push(format!("{at}: a text of {length} characters"));
                }
                if let Some(pattern) = schema["pattern"].as_str() {
                    if !Regex::new(pattern).unwrap().is_match(text) {
                        out.push(format!("{at}: `{text}` is not of the form {pattern}"));
                    }
                }
            }
            Value::Number(n) => {
                let n = n.as_f64().unwrap();
                if number("minimum").is_some_and(|m| n < m)
                    || number("maximum").is_some_and(|m| n > m)
                {
                    out.push(format!("{at}: {n} is out of range"));
                }
            }
            Value::Array(items) => {
                let length = items.len() as f64;
                if number("maxItems").is_some_and(|m| length > m)
                    || number("minItems").is_some_and(|m| length < m)
                {
                    out.push(format!("{at}: a list of {length}"));
                }
                if let Some(of) = schema.get("items") {
                    for (i, item) in items.iter().enumerate() {
                        self.check(within, of, item, &format!("{at}[{i}]"), out);
                    }
                }
            }
            Value::Object(map) => {
                let length = map.len() as f64;
                if number("maxProperties").is_some_and(|m| length > m)
                    || number("minProperties").is_some_and(|m| length < m)
                {
                    out.push(format!("{at}: an object of {length} properties"));
                }
                for required in schema["required"].as_array().into_iter().flatten() {
                    if !map.contains_key(required.as_str().unwrap()) {
                        out.push(format!("{at}: lacks {required}"));
                    }
                }
                for (key, item) in map {
                    let here = format!("{at}.{key}");
                    if let Some(names) = schema.get("propertyNames") {
                        let key = Value::String(key.clone());
                        self.check(within, names, &key, &format!("{here} (its name)"), out);
                    }
                    match (
                        schema["properties"].get(key),
                        &schema["additionalProperties"],
                    ) {
                        (Some(property), _) => {
                            self.seen.insert((within.to_owned(), key.clone()));
                            self.check(within, property, item, &here, out);
                        }
                        (None, Value::Bool(false)) => out.push(format!("{here}: no such property")),
                        (None, Value::Object(_)) => {
                            let extra = schema["additionalProperties"].clone();
                            self.check(within, &extra, item, &here, out);
                        }
                        (None, _) => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// A rule with every part a rule has.
fn every_part() -> Value {
    json!({
        "subject": "customers",
        "trigger": {"on": "event", "types": ["payment.recorded.v1"], "key": {"body": "/id"}},
        "facts": [
            {"name": "ratio", "formula": {"divide": [
                {"aggregate": {
                    "function": "sum", "list": "orders_by_customer", "field": "total",
                    "filter": "status == 'paid'", "window": "30d", "time": "placed_at"
                }},
                {"number": 4.5}
            ]}},
            {"name": "_mixed", "formula": {"add": [
                {"subtract": [{"field": "id"}, {"number": 2}]},
                {"multiply": [
                    {"aggregate": {"function": "count", "list": "orders_by_customer",
                        "field": null, "filter": null, "window": null, "time": null}},
                    {"number": -1e300}
                ]}
            ]}}
        ],
        "condition": "ratio > 1.0",
        "ask": {"question": "Is {{name}} upset?", "facts": ["name", "district.name"],
            "fields": ["why"], "threshold": 0.8},
        "guards": {"cooldown": "1d", "max_per_hour": 4294967295u32, "max_per_run": 1,
            "quiet_hours": {"from": "21:00", "to": "08:00"}},
        "actions": [
            {"do": "follow_up", "after": "3d", "recheck": "ratio > 2.0", "then": [
                {"do": "send", "channel": "whatsapp", "to": "{{phone}}", "content": {"template": {
                    "name": "reminder", "language": "es_MX",
                    "variables": [{"name": "1", "value": "{{name}}"}]
                }}}
            ]},
            {"do": "approval", "audience": "sales", "title": "t", "message": "m", "expires": "1d",
                "then": [
                    {"do": "document", "kind": "statement", "then": [
                        {"do": "ask", "question": "q", "facts": ["name"], "then": [
                            {"do": "notify", "audience": "sales", "content": {"text": {"subject": "t", "text": "{{ai.answer}}", "html": "<p>{{ai.answer}}</p>"}}}
                        ]}
                    ]}
                ]},
            {"do": "send", "channel": "email", "to": "a@b.c",
                "content": {"text": {"subject": "Hi", "text": "hi", "html": "<p>hi</p>"}}},
            {"do": "execute", "operation": "hold",
                "input": {"any": ["key", 1, 2.5, true, null, {"deep": "{{id}}"}]}},
            {"do": "notify", "audience": "sales", "content": {"blocks": {"subject": "{{name}}", "body": [
                {"block": "heading", "text": "{{name}}"},
                {"block": "paragraph", "text": "Line one\nline two"},
                {"block": "table", "rows": [{"label": "Ratio", "value": "{{ratio}}"}]},
                {"block": "button", "label": "Open", "url": "https://example.com/{{id}}"}
            ]}}},
            {"do": "send", "channel": "email", "to": "a@b.c", "content": {"blocks": {"subject": "s", "body": [
                {"block": "paragraph", "text": "{{name}}"}
            ]}}}
        ],
        "time_zone": "America/Mexico_City"
    })
}

/// The other triggers, and the least of the rest.
fn the_least() -> Vec<Value> {
    let least = |trigger: Value| {
        json!({
            "subject": "customers", "trigger": trigger,
            "actions": [{"do": "notify", "audience": "a", "content": {"text": {"subject": "t", "text": "b"}}}]
        })
    };
    vec![
        least(json!({"on": "sweep", "schedule": "daily 09:00 18:30"})),
        least(json!({"on": "sweep", "schedule": "every 15m"})),
        least(json!({"on": "sweep", "schedule": "daily mon wed fri 09:00", "fires": "every_run"})),
        least(json!({"on": "sweep", "schedule": "daily sun 09:00", "fires": "entering"})),
        least(json!({"on": "manual"})),
        least(json!({"on": "event", "types": ["a.b"], "key": "subject"})),
        least(json!({"on": "event", "types": ["a.b"]})),
        json!({
            "subject": "customers", "trigger": {"on": "manual"}, "condition": null, "ask": null,
            "guards": {"cooldown": null, "max_per_hour": null, "max_per_run": null,
                "quiet_hours": null},
            "actions": [{"do": "follow_up", "after": "90s", "recheck": null, "then": [
                {"do": "send", "channel": "chat", "to": "#c", "content": {"text": {
                    "subject": null, "text": "x", "html": null}}},
                {"do": "send", "channel": "email", "to": "x", "content": {"template": {
                    "name": "x", "language": null}}},
                {"do": "document", "kind": "k"},
                {"do": "ask", "question": "q"}
            ]}]
        }),
    ]
}

fn a_saving() -> Value {
    let fact = |name: &str| {
        json!({
            "subject": "customers", "name": name,
            "formula": {"aggregate": {"function": "last", "list": "orders_by_customer",
                "field": "total", "time": "placed_at"}},
            "description": "The latest order's total", "rules": 0, "switched_off": 0
        })
    };
    json!({
        "definition": every_part(),
        "create": [fact("latest")],
        "update": [fact("spent"), {"subject": "customers", "name": "n",
            "formula": {"number": 1}, "description": null, "rules": null, "switched_off": null}]
    })
}

#[test]
fn what_the_engine_reads_is_what_the_schemas_say() {
    let (schemas, sent) = document();
    let mut validator = Validator {
        schemas: &schemas,
        seen: BTreeSet::new(),
    };
    let mut rules = vec![every_part()];
    rules.extend(the_least());
    for rule in &rules {
        Definition::from_json(rule.clone()).unwrap();
        assert_eq!(
            validator.errors("AutomationDefinition", rule),
            Vec::<String>::new(),
            "{rule}"
        );
    }
    let saving = a_saving();
    Saving::from_json(saving.clone()).unwrap();
    assert_eq!(
        validator.errors("AutomationSaving", &saving),
        Vec::<String>::new()
    );

    // Every property a schema sent declares is one the engine reads.
    for name in &sent {
        for property in schemas[name]["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|p| p.0)
        {
            assert!(
                validator.seen.contains(&(name.clone(), property.clone())),
                "{name}.{property} is in no rule the engine read"
            );
        }
    }
}

#[test]
fn what_the_engine_answers_is_what_the_schemas_say() {
    let (schemas, _) = document();
    let mut validator = Validator {
        schemas: &schemas,
        seen: BTreeSet::new(),
    };
    let definition = Definition::from_json(every_part()).unwrap();
    let at = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_796_115_600);
    let rule = Rule {
        id: RuleId(7),
        owner: "acme".into(),
        name: "Late payers".into(),
        version: 2,
        definition: definition.clone(),
        active: true,
        halted: false,
        created_at: at,
        archived_at: None,
        archived_by: None,
        renames: 0,
        holding_of: None,
        baseline: false,
    };
    let archived = Rule {
        archived_at: Some(at),
        archived_by: Some("ann".into()),
        ..rule.clone()
    };
    for rule in [rule, archived] {
        let json = serde_json::to_value(&rule).unwrap();
        assert_eq!(
            validator.errors("AutomationRule", &json),
            Vec::<String>::new(),
            "{json}"
        );
    }
    let version = Version {
        rule: RuleId(7),
        version: 1,
        definition,
        created_by: Some("ann".into()),
        created_at: at,
        renamed: vec![Renamed {
            subject: "customers".into(),
            from: "spent".into(),
            to: "spent_ever".into(),
            by: None,
            at,
        }],
    };
    let json = serde_json::to_value(&version).unwrap();
    assert_eq!(
        validator.errors("AutomationVersion", &json),
        Vec::<String>::new()
    );
    for key in [
        vec![crate::Value::Int(1)],
        vec![crate::Value::from("a"), true.into()],
    ] {
        let waiting = WaitingApproval {
            job: crate::engine::JobId(41),
            rule: RuleId(7),
            rule_name: "Late payers".into(),
            version: 2,
            key,
            audience: "managers".into(),
            title: "Block Ann?".into(),
            message: String::new(),
            expires_at: at,
        };
        let json = serde_json::to_value(&waiting).unwrap();
        assert_eq!(
            validator.errors("AutomationWaitingApproval", &json),
            Vec::<String>::new(),
            "{json}"
        );
    }
    for code in InvalidCode::ALL {
        let invalid = Invalid::new(code, "condition", "why");
        let json = serde_json::to_value(&invalid).unwrap();
        assert_eq!(
            validator.errors("AutomationInvalid", &json),
            Vec::<String>::new()
        );
    }
    for kind in UnlistedKind::ALL {
        let invalid = Invalid::new(InvalidCode::NotListed, "condition", "why").naming(kind, "x");
        let json = serde_json::to_value(&invalid).unwrap();
        assert_eq!(
            validator.errors("AutomationInvalid", &json),
            Vec::<String>::new()
        );
    }
    for status in [RuleStatus::Live, RuleStatus::Archived] {
        let json = serde_json::to_value(status).unwrap();
        assert_eq!(
            validator.errors("AutomationRuleStatus", &json),
            Vec::<String>::new()
        );
    }
    for existing in [Existing::Skip, Existing::Include] {
        let json = serde_json::to_value(existing).unwrap();
        assert_eq!(
            validator.errors("AutomationExisting", &json),
            Vec::<String>::new()
        );
    }
    for name in [
        "AutomationRule",
        "AutomationVersion",
        "AutomationInvalid",
        "AutomationUnlisted",
        "AutomationWaitingApproval",
    ] {
        for property in schemas[name]["properties"].as_object().unwrap().keys() {
            assert!(
                validator
                    .seen
                    .contains(&(name.to_owned(), property.clone())),
                "{name}.{property} is answered by no value"
            );
        }
    }
}

#[test]
fn what_the_engine_refuses_the_schemas_refuse() {
    let (schemas, _) = document();
    let mut validator = Validator {
        schemas: &schemas,
        seen: BTreeSet::new(),
    };
    let long = "x".repeat(LONGEST_TEXT + 1);
    // Read: refused as the JSON is read.
    let read: Vec<(&str, Value)> = vec![
        ("/colour", json!("red")),
        ("/trigger", json!({"types": ["a"]})),
        ("/trigger", json!({"on": "hourly"})),
        ("/trigger", json!({"on": "manual", "types": ["a"]})),
        ("/trigger/key", json!("body")),
        ("/trigger/key", json!({"body": "/id", "subject": {}})),
        ("/actions/0/do", json!("shout")),
        ("/actions/0/after", json!("soon")),
        (
            "/actions/0/then/0/content",
            json!({"template": {"name": "x"}, "text": {"text": "x"}}),
        ),
        ("/actions/0/then/0/channel", json!("fax")),
        ("/facts/0/formula/divide/0/aggregate/window", json!("30x")),
        (
            "/facts/0/formula/divide/0/aggregate/function",
            json!("median"),
        ),
        ("/facts/0/formula/divide", json!([{"number": 1}])),
        ("/facts/0/formula/divide/1", json!({"number": 1, "add": []})),
        ("/guards/quiet_hours/from", json!("24:00")),
        ("/guards/max_per_run", json!(-1)),
        ("/ask/threshold", json!("high")),
        ("/actions", json!(null)),
        ("/actions/4/content/blocks/body/0/block", json!("image")),
        ("/actions/4/content/blocks/body/3/colour", json!("red")),
        (
            "/actions/4/content",
            json!({"template": {"name": "x", "variables": []}}),
        ),
        ("/actions/4/content/blocks/subject", json!(null)),
    ];
    // Checked: read, and refused once checked.
    let types: Vec<String> = (0..=MOST_LISTED).map(|i| format!("t.{i}")).collect();
    let headings = vec![json!({"block": "heading", "text": "h"}); MOST_LISTED + 1];
    let rows = vec![json!({"label": "l", "value": "v"}); MOST_LISTED + 1];
    let checked: Vec<(&str, Value)> = vec![
        ("/condition", json!(long)),
        ("/actions/3/input/any/5/deep", json!(long)),
        ("/trigger/types", json!(types)),
        ("/trigger/types", json!([])),
        ("/trigger/types/0", json!("a b")),
        ("/trigger/key/body", json!("id")),
        ("/ask/threshold", json!(1.5)),
        ("/ask/fields/0", json!("two words")),
        ("/guards/max_per_hour", json!(0)),
        ("/actions", json!([])),
        ("/actions/0/then", json!([])),
        ("/actions/1/title", json!("")),
        ("/actions/4/content/blocks/body", json!([])),
        ("/actions/4/content/blocks/body/2/rows", json!([])),
        ("/actions/4/content/blocks/body/0/text", json!("")),
        ("/actions/4/content/blocks/body", json!(headings)),
        ("/actions/4/content/blocks/body/2/rows", json!(rows)),
        ("/actions/4/content/blocks/subject", json!("")),
        ("/facts/0/name", json!("1st")),
    ];
    for (reads, cases) in [(false, read), (true, checked)] {
        for (pointer, value) in cases {
            let mut rule = every_part();
            match rule.pointer_mut(pointer) {
                Some(place) => *place = value,
                None => {
                    let (parent, key) = pointer.rsplit_once('/').unwrap();
                    rule.pointer_mut(parent).unwrap()[key] = value;
                }
            }
            assert_eq!(
                Definition::from_json(rule.clone()).is_ok(),
                reads,
                "{pointer}"
            );
            assert_ne!(
                validator.errors("AutomationDefinition", &rule),
                Vec::<String>::new(),
                "{pointer} is not refused"
            );
        }
    }
}

/// The numbers a pattern of [`numbers`] takes are those of its range.
#[test]
fn a_range_of_numbers_is_a_pattern() {
    for (least, most) in [
        (0, 9),
        (1, 9),
        (5, 5),
        (0, 0),
        (7, 1234),
        (60, 3600),
        (1, 10_000),
        (99, 101),
    ] {
        let pattern = Regex::new(&format!("^{}$", numbers(least, most))).unwrap();
        for n in 0..=12_000u64 {
            assert_eq!(
                pattern.is_match(&n.to_string()),
                (least..=most).contains(&n),
                "{n} in {least}..={most}"
            );
        }
        assert!(!pattern.is_match(&format!("0{least}")));
    }
}

/// A schema, whether the engine reads a text as one, and texts.
type Case<'a> = (&'a str, fn(&str) -> bool, Vec<String>);

/// What the engine reads of each text it parses, its pattern takes, and
/// what it refuses its pattern refuses.
#[test]
fn each_pattern_takes_what_the_engine_reads() {
    let (schemas, _) = document();
    let pattern = |name: &str| Regex::new(schemas[name]["pattern"].as_str().unwrap()).unwrap();
    let texts = |list: &[&str]| list.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
    let longest = |seconds: u64| crate::engine::interval::LONGEST / seconds;
    let around = |unit: &str, most: u64| -> Vec<String> {
        [0, 1, 2, most - 1, most, most + 1, most * 10]
            .into_iter()
            .map(|n| format!("{n}{unit}"))
            .collect()
    };
    let mut intervals = texts(&[
        "90s", "15m", "0007d", "0d", "00", "7", "7w", "1.5h", " 7d", "d",
    ]);
    for (unit, seconds) in [("s", 1), ("m", 60), ("h", 3600), ("d", 86_400)] {
        intervals.extend(around(unit, longest(seconds)));
    }
    let mut windows = texts(&["07d", "30x", "d", "0", "-1d"]);
    windows.extend(around("h", u64::from(Window::MOST_HOURS)));
    windows.extend(around("d", u64::from(Window::MOST_DAYS)));
    windows.extend(around("sw", u64::from(Window::MOST_WEEKS)));
    let mut every: Vec<String> = intervals.iter().map(|i| format!("every {i}")).collect();
    every.extend(texts(&[
        "every 59s",
        "every 60s",
        "every  15m",
        "\tevery 15m ",
        "daily 09:00",
        "daily  08:00\t14:00 20:30 ",
        "daily 09:00 09:00",
        "every",
        "daily",
        "daily 9:00",
        "hourly",
        "every 15m daily",
        "daily mon wed fri 09:00",
        "daily sun  08:00 20:30",
        "daily mon tue wed thu fri sat sun 09:00",
        "daily mon",
        "daily 09:00 mon",
        "daily monday 09:00",
        "daily mon mon 09:00",
    ]));
    let cases: [Case; 4] = [
        (
            "AutomationInterval",
            |t| t.parse::<Interval>().is_ok(),
            intervals,
        ),
        ("AutomationWindow", |t| t.parse::<Window>().is_ok(), windows),
        (
            "AutomationTimeOfDay",
            |t| t.parse::<TimeOfDay>().is_ok(),
            texts(&[
                "00:00", "09:00", "23:59", "24:00", "9:00", "12:60", "12:00 ",
            ]),
        ),
        (
            "AutomationSchedule",
            |t| t.parse::<Schedule>().is_ok(),
            every,
        ),
    ];
    for (name, reads, texts) in cases {
        let pattern = pattern(name);
        for text in texts {
            // Two times of day, or days of the week, alike are said, not
            // patterned.
            if text == "daily 09:00 09:00" || text == "daily mon mon 09:00" {
                continue;
            }
            assert_eq!(pattern.is_match(&text), reads(&text), "{name}: `{text}`");
        }
    }
    let times: Vec<String> = (0..=Schedule::MOST_TIMES)
        .map(|i| format!("{:02}:{:02}", i / 2, (i % 2) * 30))
        .collect();
    for most in [Schedule::MOST_TIMES, Schedule::MOST_TIMES + 1] {
        let daily = format!("daily {}", times[..most].join(" "));
        assert_eq!(
            pattern("AutomationSchedule").is_match(&daily),
            daily.parse::<Schedule>().is_ok(),
            "{daily}"
        );
    }
}

/// The bounds the schemas publish are the engine's, by its own constants.
#[test]
fn the_bounds_published_are_the_engines() {
    let (schemas, _) = document();
    let definition = &schemas["AutomationDefinition"]["properties"];
    assert_eq!(definition["facts"]["maxItems"], MOST_FACTS);
    assert_eq!(definition["actions"]["maxItems"], MOST_ACTIONS);
    assert_eq!(definition["subject"]["maxLength"], LONGEST_TEXT);
    assert!(schemas["AutomationAction"]["description"].is_string());
    let then = &schemas["AutomationApprovalAction"]["properties"]["then"];
    assert_eq!(then["maxItems"], MOST_ACTIONS);
    assert!(then["description"]
        .as_str()
        .unwrap()
        .contains(&format!("nested at most {DEEPEST} deep")));
    assert!(schemas["AutomationFormula"]["description"]
        .as_str()
        .unwrap()
        .contains(&format!(
            "{MOST_TERMS} aggregations, fields and numbers at most"
        )));
    let threshold = &schemas["AutomationAiCondition"]["properties"]["threshold"];
    assert_eq!(
        (threshold["minimum"].as_f64(), threshold["maximum"].as_f64()),
        (Some(0.0), Some(1.0))
    );
    let most = &schemas["AutomationGuards"]["properties"]["max_per_run"];
    assert_eq!(
        (most["minimum"].as_u64(), most["maximum"].as_u64()),
        (Some(1), Some(u64::from(u32::MAX)))
    );
    let codes: Vec<Value> = InvalidCode::ALL
        .iter()
        .map(|c| serde_json::to_value(c).unwrap())
        .collect();
    assert_eq!(schemas["AutomationInvalidCode"]["enum"], json!(codes));
}

/// The thresholds an application narrows are those its document
/// publishes, and what is outside them it refuses, as the engine does.
#[test]
fn the_thresholds_published_are_the_applications() {
    let narrowed = document_with(&AiThresholds::new(Thresholds::within(0.5..=0.99)));
    assert_eq!(every_breach(&narrowed), every_breach(&document()));
    let (schemas, _) = narrowed;
    let threshold = &schemas["AutomationAiCondition"]["properties"]["threshold"];
    assert_eq!(
        (threshold["minimum"].as_f64(), threshold["maximum"].as_f64()),
        (Some(0.5), Some(0.99))
    );
    assert_eq!(
        &schemas["AutomationDraftAiCondition"]["properties"]["threshold"],
        threshold
    );
    assert!(threshold["description"]
        .as_str()
        .unwrap()
        .contains("from 0.5 to 0.99"));
    let mut validator = Validator {
        schemas: &schemas,
        seen: BTreeSet::new(),
    };
    for (value, taken) in [(0.49, false), (0.5, true), (0.99, true), (1.0, false)] {
        let mut rule = every_part();
        rule["ask"]["threshold"] = json!(value);
        assert_eq!(
            validator.errors("AutomationDefinition", &rule).is_empty(),
            taken,
            "{value}"
        );
    }
    let mut api = OpenApi::default();
    AiThresholds::new(Thresholds::within(0.5..=0.99)).modify(&mut api);
    assert!(api == OpenApi::default());
}

/// What the engine drafts — blanks left for the person, the limits and
/// the time zone absent or stated — is what the draft's schema says; a
/// rule, read, is a draft too; and the draft's schemas are the rule's but
/// for what a draft leaves empty.
#[test]
fn what_the_engine_drafts_is_what_the_draft_schema_says() {
    use crate::engine::describe::settle;
    use crate::engine::{MessageTemplate, Named, Vocabulary};
    use crate::Facts;

    let (schemas, sent) = document();
    assert!(!sent.iter().any(|name| name.starts_with("AutomationDraft")));
    let mut validator = Validator {
        schemas: &schemas,
        seen: BTreeSet::new(),
    };
    let vocabulary = Vocabulary::default()
        .audience(Named::new("sales"))
        .templates([MessageTemplate::new("note", None, ["1"])])
        .documents([]);
    let answers = [
        json!({"definition": {
            "subject": "orders",
            "trigger": {"on": "event", "types": ["order.shipped.v1"]},
            "condition": "total > 10.0",
            "ask": {"question": "Is {{planet}} odd?", "facts": ["planet"], "fields": [], "threshold": 0.7},
            "guards": {"max_per_run": 5},
            "time_zone": "America/Mexico_City",
            "actions": [
                {"do": "notify", "audience": "", "content": {"text": {"subject": "{{planet}}", "text": ""}}},
                {"do": "send", "channel": "whatsapp", "to": "",
                 "content": {"template": {"name": "made_up", "variables": []}}},
                {"do": "send", "channel": "email", "to": "{{id}}",
                 "content": {"text": {"subject": "{{planet}}", "text": "-"}}},
                {"do": "document", "kind": "invoice"},
                {"do": "execute", "operation": "drop", "input": {"why": "{{planet}}"}},
                {"do": "ask", "question": "", "facts": [], "then": []},
                {"do": "follow_up", "after": "1d", "then": [
                    {"do": "approval", "audience": "", "title": "", "message": "",
                     "expires": "1d", "then": [
                        {"do": "notify", "audience": "sales", "content": {"text": {"subject": "t", "text": "b"}}},
                     ]},
                ]},
            ],
        }, "unresolved": []}),
        json!({"definition": {"subject": "planets", "actions": []}, "unresolved": []}),
        json!({"definition": {"subject": "orders", "trigger": {"on": "manual"},
               "guards": {}, "time_zone": "UTC", "actions": []}, "unresolved": []}),
    ];
    let mut drafts = Vec::new();
    for answer in &answers {
        let (draft, _) = settle(
            answer.as_object().unwrap(),
            &Facts::new(crate::catalog::tests::sample()),
            None,
            &vocabulary,
            Thresholds::ANY,
        );
        drafts.push(serde_json::to_value(&draft).unwrap());
    }
    assert_eq!(drafts[1]["subject"], "");
    assert!(drafts[0].get("guards").is_some() && drafts[1].get("guards").is_none());
    assert_eq!(drafts[2]["time_zone"], "UTC");
    drafts.push(every_part());
    drafts.extend(the_least());
    for draft in &drafts {
        assert_eq!(
            validator.errors("AutomationDraftDefinition", draft),
            Vec::<String>::new(),
            "{draft}"
        );
        serde_json::from_value::<DraftDefinition>(draft.clone()).unwrap();
    }

    let draft = &schemas["AutomationDraftDefinition"];
    assert_eq!(draft["required"], json!(["subject", "trigger", "actions"]));
    assert!(draft["properties"]["time_zone"].get("default").is_none());
    assert!(draft["properties"]["actions"].get("minItems").is_none());
    for name in DRAFTED {
        let ours = &schemas[&draft_name(name)];
        let theirs = serde_json::to_string(&schemas[name])
            .unwrap()
            .replace("\"minLength\":1,", "")
            .replace("\"minItems\":1,", "");
        let ours = serde_json::to_string(ours).unwrap();
        assert!(
            !ours.contains("minLength") && !ours.contains("minItems"),
            "{name}"
        );
        let named_as_theirs = DRAFTED.iter().fold(ours.clone(), |text, n| {
            text.replace(&format!("/{}\"", draft_name(n)), &format!("/{n}\""))
        });
        if name != "AutomationDefinition" {
            assert_eq!(named_as_theirs, theirs, "{name}");
        }
    }
}

/// What the engine answers of its run log, of a run, of a page of runs and
/// of what an editor reads validates against the schemas, every property
/// of each answered by some value, and every alternative of each union.
#[test]
fn what_the_engine_answers_of_its_runs_and_catalogue_is_what_the_schemas_say() {
    use crate::engine::contract_tests as fixtures;
    use crate::engine::{
        Cause, Entry, Explain, JobId, LogEntry, RunOutcome, RunSummary, RunView, Waiting,
    };
    let (schemas, _) = document();
    let mut validator = Validator {
        schemas: &schemas,
        seen: BTreeSet::new(),
    };
    let mut holds = |name: &str, value: Value| {
        assert_eq!(
            validator.errors(name, &value),
            Vec::<String>::new(),
            "{name}: {value}"
        );
    };
    let mut entries = [fixtures::log(), fixtures::ai_log()].concat();
    let mut more = |entry: Entry| {
        let mut logged = entries[0].clone();
        logged.id = 1000 + entries.len() as i64;
        logged.entry = entry;
        entries.push(logged);
    };
    more(Entry::Evaluated {
        holds: false,
        facts: std::collections::BTreeMap::new(),
        error: Some("no such column".into()),
    });
    more(Entry::Triggered {
        by: Cause::Manual {
            request: "r-1".into(),
            by: Some("ann".into()),
        },
    });
    for since in [None, Some(2)] {
        more(Entry::Triggered {
            by: Cause::Baseline { since },
        });
    }
    for outcome in [
        RunOutcome::Recorded {
            rows: 3,
            unread: Some("no such column".into()),
        },
        RunOutcome::LimitReached,
        RunOutcome::Halted,
        RunOutcome::Deactivated,
        RunOutcome::Archived,
        RunOutcome::Superseded,
        RunOutcome::Stopped,
        RunOutcome::LeaseLost,
    ] {
        more(Entry::Finished {
            evaluated: 0,
            not_readable: 0,
            fired: 0,
            outcome,
        });
    }
    for entry in &entries {
        holds("AutomationLogEntry", serde_json::to_value(entry).unwrap());
    }
    // A run's view, with an entry about no row among what it holds.
    let mut log = fixtures::log();
    let mut whole_run: LogEntry = log[1].clone();
    whole_run.id = 99;
    whole_run.key = None;
    log.push(whole_run);
    for entries in [log, fixtures::ai_log()] {
        let view = RunView::of(&entries).unwrap();
        holds("AutomationRunView", serde_json::to_value(&view).unwrap());
    }
    // A run in a list: one that ended with a job that failed, and one
    // whose start is gone and whose job has not ended.
    let failing = RunSummary::of(&entries, &[]).unwrap();
    assert!(failing.failed.is_some() && failing.finished.is_some());
    let open = RunSummary::of(&fixtures::log()[2..], &[JobId(7)]).unwrap();
    assert!(open.started.is_none());
    // The names a summary's `ended` is keyed by are a job outcome's.
    for (name, _) in super::log::OUTCOMES {
        let kind: crate::engine::OutcomeKind = serde_json::from_value(json!(name)).unwrap();
        assert_eq!(serde_json::to_value(kind).unwrap(), json!(name));
    }
    for summary in [failing, open] {
        holds(
            "AutomationRunSummary",
            serde_json::to_value(&summary).unwrap(),
        );
    }
    holds(
        "AutomationWaiting",
        serde_json::to_value(Waiting {
            follow_ups: 1,
            approvals: 0,
        })
        .unwrap(),
    );
    for facts in [fixtures::facts(), fixtures::owned()] {
        holds(
            "AutomationListing",
            serde_json::to_value(facts.listing()).unwrap(),
        );
    }
    // A template's language is the provider's, which the crate passes on.
    let mut vocabulary = serde_json::to_value(fixtures::vocabulary()).unwrap();
    vocabulary["templates"][0]["language"] = "es_MX".into();
    holds("AutomationVocabulary", vocabulary);
    holds(
        "AutomationBacktest",
        serde_json::to_value(fixtures::backtest()).unwrap(),
    );
    holds(
        "AutomationDrafted",
        serde_json::to_value(fixtures::drafted()).unwrap(),
    );
    for plan in [
        Some(json!([{"Execution Time": 1.5, "Plan": {"Actual Rows": 3}}])),
        None,
    ] {
        let explain = Explain {
            rule: RuleId(1),
            version: 1,
            timed_out: plan.is_none(),
            plan,
            in_memory: vec!["vip".into()],
        };
        holds(
            "AutomationPlanSummary",
            serde_json::to_value(explain.summary()).unwrap(),
        );
    }
    drop(holds);
    for (name, schema) in &schemas {
        let Some(properties) = schema["properties"].as_object() else {
            continue;
        };
        let families = [
            "AutomationEntry",
            "AutomationRunCause",
            "AutomationHoldingGuard",
            "AutomationJobOutcome",
            "AutomationRunOutcome",
        ];
        let answered = [
            "AutomationLogEntry",
            "AutomationRunView",
            "AutomationRowView",
            "AutomationAiView",
            "AutomationFiredView",
            "AutomationJobView",
            "AutomationJobMoment",
            "AutomationDeliveryView",
            "AutomationRunSummary",
            "AutomationJobSummary",
            "AutomationWaiting",
            "AutomationCost",
            "AutomationListing",
            "AutomationThresholds",
            "AutomationListedSubject",
            "AutomationListedFact",
            "AutomationListedRelation",
            "AutomationVocabulary",
            "AutomationEventType",
            "AutomationVocabularyOperation",
            "AutomationNamed",
            "AutomationMessageTemplate",
            "AutomationBacktest",
            "AutomationFiring",
            "AutomationDrafted",
            "AutomationMissing",
            "AutomationPlanSummary",
        ];
        if !answered.contains(&name.as_str()) && !families.iter().any(|f| name.starts_with(f)) {
            continue;
        }
        for property in properties.keys() {
            assert!(
                validator.seen.contains(&(name.clone(), property.clone())),
                "{name}.{property} is answered by no value"
            );
        }
    }
}
