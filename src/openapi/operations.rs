//! The writes of an application's own HTTP API that an `execute` action
//! may ask for, read from its OpenAPI document: each operation's input as
//! one object — its path and query parameters by name, its body under
//! `body` — what it does to a record of a subject, as its route says, and
//! why an action's input is none of its.

use super::OperationInputs;
use crate::engine::Method;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashSet};

/// The key of an operation's input that holds its body.
pub const BODY: &str = "body";

/// A write of an application's API an `execute` action may ask for, as its
/// OpenAPI document says it ([`OfferedOperation::of_document`]).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct OfferedOperation {
    /// Its `operationId`: what an action names it by.
    pub name: String,
    /// The HTTP method it is sent with, as the application gave it.
    pub method: String,
    /// Its route, `{name}` for each path parameter.
    pub path: String,
    /// The JSON Schema of its input: an object of its path and query
    /// parameters by name and its body under `body`, of no other property.
    pub input: Value,
    /// Whether it takes a body.
    pub has_body: bool,
    /// The fields its body takes, read through the document's
    /// `#/components/schemas/…` and `allOf`; none when its body takes any.
    body_fields: Option<BTreeSet<String>>,
}

/// Why an action's input is none of an operation's
/// ([`OfferedOperation::refusal`]).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputRefusal {
    /// A parameter the operation needs is left out, or null.
    Missing(String),
    /// A key the operation does not take: a parameter, or a field of its
    /// body (`body.<field>`).
    Unknown(String),
    /// It takes a body, and is sent none, or one with no field: nothing to
    /// change.
    NoChanges,
}

impl OfferedOperation {
    /// Each of `routes` — a method and a path of `document`, in the order
    /// the application lists them — that an action may ask for: a `POST`,
    /// `PUT` or `PATCH` with an `operationId`, whose body, if any, is JSON,
    /// and that holds no field the document marks `writeOnly` (a
    /// credential, which a rule would keep in plain text, version by
    /// version). A route the document does not have is passed over. What
    /// else an application holds back — a write its agents may not make,
    /// one that changes nothing — it leaves out of `routes`.
    pub fn of_document<'r>(
        document: &Value,
        routes: impl IntoIterator<Item = (&'r str, &'r str)>,
    ) -> Vec<OfferedOperation> {
        routes
            .into_iter()
            .filter_map(|(method, path)| {
                offered(document, method, path).map(|offer| OfferedOperation {
                    name: offer.name,
                    method: method.to_owned(),
                    path: path.to_owned(),
                    input: offer.input,
                    has_body: offer.has_body,
                    body_fields: offer.body_fields,
                })
            })
            .collect()
    }

    /// What it does to a record of a subject `is_subject` knows, read from
    /// its route: a `POST` to a subject's collection
    /// (`/api/customers`, `/api/customers/{id}/reception-units`) makes one
    /// of it; any other write whose path names a record of a subject
    /// (`/api/orders/{id}/assign`) changes that one — the innermost
    /// record it names. A segment is a subject's name with `_` for each
    /// `-`. None when the route names no subject's record.
    pub fn target(&self, is_subject: impl Fn(&str) -> bool) -> Option<(Method, String)> {
        target(&self.method, &self.path, is_subject)
    }

    /// Why `input` is none of its inputs, if it is not: a path or query
    /// parameter it needs left out, a key it does not take — but those of
    /// `also`, which the application reads itself — a field its body does
    /// not have, or a body with nothing to change. A placeholder
    /// (`{{…}}`) stands for any value, so only the keys are judged.
    pub fn refusal(&self, input: &Value, also: &[&str]) -> Option<InputRefusal> {
        let empty = Map::new();
        let arguments = input.as_object().unwrap_or(&empty);
        let properties = self.input["properties"].as_object();
        let required = self.input["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|name| *name != BODY);
        for name in required {
            if arguments.get(name).is_none_or(Value::is_null) {
                return Some(InputRefusal::Missing(name.to_owned()));
            }
        }
        for key in arguments.keys() {
            let taken =
                also.contains(&key.as_str()) || properties.is_some_and(|p| p.contains_key(key));
            if !taken {
                return Some(InputRefusal::Unknown(key.clone()));
            }
        }
        if self.changes_nothing(input) {
            return Some(InputRefusal::NoChanges);
        }
        let body = arguments.get(BODY).and_then(Value::as_object)?;
        let fields = self.body_fields.as_ref()?;
        body.keys()
            .find(|key| !fields.contains(*key))
            .map(|key| InputRefusal::Unknown(format!("{BODY}.{key}")))
    }

    /// Whether `input` sends it nothing to change: it takes a body, and the
    /// body is absent, null or an object with no field.
    fn changes_nothing(&self, input: &Value) -> bool {
        if !self.has_body {
            return false;
        }
        match input.get(BODY) {
            None | Some(Value::Null) => true,
            Some(Value::Object(fields)) => fields.is_empty(),
            Some(_) => false,
        }
    }
}

impl OperationInputs {
    /// The inputs of `operations` ([`OfferedOperation::of_document`]), each
    /// by its name, in their order.
    ///
    /// # Panics
    ///
    /// Never for an input `of_document` read: each is an object schema.
    pub fn offered(operations: &[OfferedOperation]) -> Self {
        operations.iter().fold(Self::new(), |inputs, operation| {
            let input: utoipa::openapi::RefOr<utoipa::openapi::schema::Schema> =
                serde_json::from_value(operation.input.clone())
                    .expect("an operation's input reads as a schema");
            inputs.operation(operation.name.clone(), input)
        })
    }
}

/// An operation as [`offered`] reads it.
struct Offer {
    name: String,
    input: Value,
    has_body: bool,
    body_fields: Option<BTreeSet<String>>,
}

/// The operation `method` `path` of `document` as an action asks for it:
/// its id, its input, whether it takes a body and the fields it does; none
/// when it is no write an action may ask for.
fn offered(document: &Value, method: &str, path: &str) -> Option<Offer> {
    if !matches!(method, "POST" | "PUT" | "PATCH") {
        return None;
    }
    let item = document["paths"].get(path)?;
    let op = item.get(method.to_ascii_lowercase())?;
    let id = op["operationId"].as_str()?;
    let body = &op["requestBody"]["content"];
    if !(body.is_null() || body.get("application/json").is_some()) {
        return None;
    }
    let body_schema = &body["application/json"]["schema"];
    if holds_a_secret(document, body_schema, &mut HashSet::new()) {
        return None;
    }
    let mut properties = Map::new();
    let mut required = Vec::new();
    for param in parameters(document, item, op) {
        if !matches!(param["in"].as_str(), Some("path" | "query")) {
            continue;
        }
        let Some(name) = param["name"].as_str().filter(|name| !name.is_empty()) else {
            continue;
        };
        let mut schema = param["schema"].clone();
        schema["description"] = param["description"].clone();
        properties.insert(name.to_owned(), schema);
        if param["required"].as_bool().unwrap_or(false) {
            required.push(Value::from(name));
        }
    }
    let has_body = !body.is_null();
    if has_body {
        let mut schema = body_schema.clone();
        schema["description"] = json!("What the operation is sent.");
        properties.insert(BODY.into(), schema);
        if op["requestBody"]["required"].as_bool().unwrap_or(false) {
            required.push(json!(BODY));
        }
    }
    let input = json!({
        "type": "object",
        "description": format!(
            "What `{method} {path}` is sent: its parameters by name, and its body under `body`."
        ),
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    });
    Some(Offer {
        name: id.to_owned(),
        input,
        has_body,
        body_fields: if has_body {
            fields_of(document, body_schema, &mut HashSet::new())
        } else {
            None
        },
    })
}

/// The parameters of `op`: those its path `item` declares for all its
/// operations, then its own — one of its own takes the place of the path's
/// of the same name and place — each `#/components/parameters/…` read
/// where it is named. One that names nothing it can read is passed over.
fn parameters<'d>(document: &'d Value, item: &'d Value, op: &'d Value) -> Vec<&'d Value> {
    let resolved = |param: &'d Value| -> Option<&'d Value> {
        match param.get("$ref").and_then(Value::as_str) {
            Some(reference) => reference
                .strip_prefix("#/components/parameters/")
                .and_then(|name| document["components"]["parameters"].get(name)),
            None => Some(param),
        }
    };
    let own: Vec<&Value> = op["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(resolved)
        .collect();
    let same = |a: &Value, b: &Value| a["name"] == b["name"] && a["in"] == b["in"];
    let shared = item["parameters"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(resolved)
        .filter(|param| !own.iter().any(|o| same(o, param)));
    shared.chain(own.iter().copied()).collect()
}

/// The fields an object `schema` takes, its `$ref`s to
/// `#/components/schemas/…` and its `allOf` read: none when it takes any —
/// it says no `properties`, allows others, or names what cannot be read.
fn fields_of<'d>(
    document: &'d Value,
    schema: &'d Value,
    seen: &mut HashSet<&'d str>,
) -> Option<BTreeSet<String>> {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let name = reference.strip_prefix("#/components/schemas/")?;
        if !seen.insert(name) {
            return Some(BTreeSet::new());
        }
        return fields_of(document, document["components"]["schemas"].get(name)?, seen);
    }
    if !matches!(
        schema.get("additionalProperties"),
        None | Some(Value::Bool(false))
    ) {
        return None;
    }
    let mut fields: BTreeSet<String> = match schema.get("properties") {
        Some(Value::Object(properties)) => properties.keys().cloned().collect(),
        Some(_) => return None,
        None if schema.get("allOf").is_some() => BTreeSet::new(),
        None => return None,
    };
    for part in schema["allOf"].as_array().into_iter().flatten() {
        fields.extend(fields_of(document, part, seen)?);
    }
    Some(fields)
}

/// Whether `schema` — or any schema it holds or names — has a field its
/// document marks `writeOnly`: a credential the API takes and never
/// answers. A `$ref` that cannot be read might: it counts as one. Each
/// component is read once (`seen`): a cycle names nothing new.
fn holds_a_secret<'d>(document: &'d Value, schema: &'d Value, seen: &mut HashSet<&'d str>) -> bool {
    match schema {
        Value::Object(fields) => {
            if fields.get("writeOnly") == Some(&Value::Bool(true)) {
                return true;
            }
            if let Some(reference) = fields.get("$ref").and_then(Value::as_str) {
                let Some(name) = reference.strip_prefix("#/components/schemas/") else {
                    return true;
                };
                if !seen.insert(name) {
                    return false;
                }
                return match document["components"]["schemas"].get(name) {
                    Some(named) => holds_a_secret(document, named, seen),
                    None => true,
                };
            }
            fields.values().any(|s| holds_a_secret(document, s, seen))
        }
        Value::Array(items) => items.iter().any(|s| holds_a_secret(document, s, seen)),
        _ => false,
    }
}

/// [`OfferedOperation::target`] of `method` on `path`.
fn target(method: &str, path: &str, is_subject: impl Fn(&str) -> bool) -> Option<(Method, String)> {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let table = |segment: &str| segment.replace('-', "_");
    let is_param = |segment: &str| segment.starts_with('{');
    if method == "POST" {
        if let Some(last) = segments.last().filter(|s| !is_param(s)) {
            if is_subject(&table(last)) {
                return Some((Method::Create, table(last)));
            }
        }
    }
    segments
        .windows(2)
        .rfind(|pair| !is_param(pair[0]) && is_param(pair[1]))
        .map(|pair| table(pair[0]))
        .filter(|subject| is_subject(subject))
        .map(|subject| (Method::Update, subject))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shop's document: a write with a body and parameters, one with a
    /// credential, one with a form body, a read, and one with no id.
    fn document() -> Value {
        json!({
            "paths": {
                "/api/customers/{id}/hold": {
                    "post": {
                        "operationId": "hold_customer",
                        "parameters": [
                            {"in": "path", "name": "id", "required": true,
                             "description": "The customer.", "schema": {"type": "string", "format": "uuid"}},
                            {"in": "query", "name": "notify", "required": false,
                             "description": "Whether to tell them.", "schema": {"type": "boolean"}},
                            {"in": "header", "name": "X-Audit-Reason", "schema": {"type": "string"}}
                        ],
                        "requestBody": {"required": true, "content": {"application/json": {
                            "schema": {"$ref": "#/components/schemas/Hold"}}}}
                    }
                },
                "/api/customers": {
                    "post": {"operationId": "create_customer", "requestBody": {"content": {
                        "application/json": {"schema": {"type": "object", "properties": {"name": {"type": "string"}}}}}}},
                    "get": {"operationId": "list_customers"}
                },
                "/api/users/{id}/password": {
                    "put": {"operationId": "set_password", "requestBody": {"content": {
                        "application/json": {"schema": {"$ref": "#/components/schemas/Password"}}}}}
                },
                "/api/files": {
                    "post": {"operationId": "upload", "requestBody": {"content": {
                        "multipart/form-data": {"schema": {"type": "object"}}}}}
                },
                "/api/orders/{id}/assign": {"patch": {}},
                "/api/orders/{order}/notes": {
                    "parameters": [
                        {"$ref": "#/components/parameters/Order"},
                        {"in": "query", "name": "notify", "schema": {"type": "boolean"}}
                    ],
                    "post": {
                        "operationId": "add_note",
                        "parameters": [
                            {"in": "query", "name": "notify", "required": true,
                             "description": "Whether to tell them.", "schema": {"type": "boolean"}},
                            {"in": "query", "schema": {"type": "string"}},
                            {"$ref": "#/components/parameters/Nowhere"}
                        ],
                        "requestBody": {"content": {"application/json": {"schema": {"allOf": [
                            {"$ref": "#/components/schemas/Note"},
                            {"type": "object", "properties": {"pinned": {"type": "boolean"}}}
                        ]}}}}
                    }
                },
                "/api/trees": {
                    "post": {"operationId": "plant", "requestBody": {"content": {
                        "application/json": {"schema": {"$ref": "#/components/schemas/Node"}}}}}
                },
                "/api/deep": {
                    "post": {"operationId": "deep", "requestBody": {"content": {
                        "application/json": {"schema": {"$ref": "#/components/schemas/D0"}}}}}
                },
                "/api/elsewhere": {
                    "post": {"operationId": "elsewhere", "requestBody": {"content": {
                        "application/json": {"schema": {"$ref": "other.json#/Thing"}}}}}
                }
            },
            "components": {
                "schemas": deep_components(),
                "parameters": {
                    "Order": {"in": "path", "name": "order", "required": true,
                              "description": "The order.", "schema": {"type": "integer"}}
                }
            }
        })
    }

    /// The shop's schemas, among them a tree node that names itself in
    /// many places, and a secret 40 components down.
    fn deep_components() -> Value {
        let mut schemas = json!({
            "Hold": {"type": "object", "properties": {"reason": {"type": "string"}}},
            "Password": {"type": "object", "properties": {"secret": {"type": "string", "writeOnly": true}}},
            "Note": {"type": "object", "properties": {"text": {"type": "string"}}},
            "Node": {"type": "object", "properties": {
                "name": {"type": "string"},
                "parent": {"$ref": "#/components/schemas/Node"},
                "first": {"$ref": "#/components/schemas/Node"},
                "next": {"$ref": "#/components/schemas/Node"},
                "children": {"type": "array", "items": {"$ref": "#/components/schemas/Node"}}
            }},
            "D40": {"type": "object", "properties": {"token": {"type": "string", "writeOnly": true}}}
        });
        for depth in 0..40 {
            schemas[format!("D{depth}")] = json!({"type": "object", "properties": {
                "inner": {"$ref": format!("#/components/schemas/D{}", depth + 1)}}});
        }
        schemas
    }

    fn routes() -> [(&'static str, &'static str); 11] {
        [
            ("POST", "/api/customers/{id}/hold"),
            ("POST", "/api/customers"),
            ("GET", "/api/customers"),
            ("PUT", "/api/users/{id}/password"),
            ("POST", "/api/files"),
            ("PATCH", "/api/orders/{id}/assign"),
            ("POST", "/api/nowhere"),
            ("POST", "/api/orders/{order}/notes"),
            ("POST", "/api/trees"),
            ("POST", "/api/deep"),
            ("POST", "/api/elsewhere"),
        ]
    }

    #[test]
    fn an_operation_is_offered_with_its_parameters_and_body_as_one_input() {
        let offered = OfferedOperation::of_document(&document(), routes());
        let names: Vec<&str> = offered.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(
            names,
            ["hold_customer", "create_customer", "add_note", "plant"],
            "a secret however deep, or behind a reference it cannot read, holds an operation back"
        );
        assert_eq!(
            offered[0].input,
            json!({
                "type": "object",
                "description": "What `POST /api/customers/{id}/hold` is sent: its parameters by name, and its body under `body`.",
                "properties": {
                    "id": {"type": "string", "format": "uuid", "description": "The customer."},
                    "notify": {"type": "boolean", "description": "Whether to tell them."},
                    "body": {"$ref": "#/components/schemas/Hold", "description": "What the operation is sent."}
                },
                "required": ["id", "body"],
                "additionalProperties": false
            })
        );
        assert!(offered[0].has_body);
        assert_eq!(offered[1].input["required"], json!([]));
        let inputs = OperationInputs::offered(&offered);
        assert_eq!(inputs.inputs.len(), 4);
    }

    #[test]
    fn an_operation_takes_its_paths_parameters_and_those_it_names() {
        let offered = OfferedOperation::of_document(&document(), routes());
        let note = &offered[2];
        assert_eq!(
            note.input["properties"],
            json!({
                "order": {"type": "integer", "description": "The order."},
                "notify": {"type": "boolean", "description": "Whether to tell them."},
                "body": {"allOf": [
                    {"$ref": "#/components/schemas/Note"},
                    {"type": "object", "properties": {"pinned": {"type": "boolean"}}}
                ], "description": "What the operation is sent."}
            }),
            "the operation's own `notify` over its path's; one with no name, or that names nothing, passed over"
        );
        assert_eq!(note.input["required"], json!(["order", "notify"]));
        assert_eq!(
            note.refusal(
                &json!({"order": 1, "notify": true, "body": {"text": "x", "pinned": true}}),
                &[]
            ),
            None
        );
        assert_eq!(
            note.refusal(
                &json!({"order": 1, "notify": true, "body": {"txt": "x"}}),
                &[]
            ),
            Some(InputRefusal::Unknown("body.txt".into()))
        );
        let plant = &offered[3];
        assert_eq!(
            plant.refusal(&json!({"body": {"name": "oak", "children": []}}), &[]),
            None
        );
        assert_eq!(
            plant.refusal(&json!({"body": {"colour": "green"}}), &[]),
            Some(InputRefusal::Unknown("body.colour".into()))
        );
    }

    #[test]
    fn a_route_says_what_it_does_to_a_record_of_a_subject() {
        let subjects = ["customers", "reception_units", "orders"];
        let is_subject = |s: &str| subjects.contains(&s);
        let at = |method: &str, path: &str| target(method, path, is_subject);
        assert_eq!(
            at("POST", "/api/customers"),
            Some((Method::Create, "customers".into()))
        );
        assert_eq!(
            at("POST", "/api/customers/{id}/reception-units"),
            Some((Method::Create, "reception_units".into()))
        );
        assert_eq!(
            at("PUT", "/api/customers/{id}/reception-units/{unit_id}"),
            Some((Method::Update, "reception_units".into()))
        );
        assert_eq!(
            at("POST", "/api/call-center/orders/{id}/assign"),
            Some((Method::Update, "orders".into()))
        );
        assert_eq!(
            at("PATCH", "/api/customers"),
            None,
            "a write to a collection but a POST names no record"
        );
        assert_eq!(at("POST", "/api/reports/{id}/send"), None);
    }

    #[test]
    fn an_input_is_refused_for_the_key_it_lacks_or_does_not_take() {
        let offered = OfferedOperation::of_document(&document(), routes());
        let hold = &offered[0];
        let refused = |input: Value| hold.refusal(&input, &["reason"]);
        assert_eq!(
            refused(json!({"body": {"reason": "late"}})),
            Some(InputRefusal::Missing("id".into()))
        );
        assert_eq!(
            refused(json!({"id": null, "body": {"reason": "late"}})),
            Some(InputRefusal::Missing("id".into()))
        );
        assert_eq!(
            refused(json!({"id": "{{id}}", "colour": "red", "body": {"reason": "x"}})),
            Some(InputRefusal::Unknown("colour".into()))
        );
        assert_eq!(
            refused(json!({"id": "{{id}}", "body": {}})),
            Some(InputRefusal::NoChanges)
        );
        assert_eq!(
            refused(json!({"id": "{{id}}"})),
            Some(InputRefusal::NoChanges)
        );
        assert_eq!(
            refused(json!({"id": "{{id}}", "body": {"reasn": "late"}})),
            Some(InputRefusal::Unknown("body.reasn".into())),
            "the body's fields read through the component it names"
        );
        let create = &offered[1];
        assert_eq!(
            create.refusal(&json!({"body": {"name": "Ann", "age": 3}}), &[]),
            Some(InputRefusal::Unknown("body.age".into()))
        );
        assert_eq!(create.refusal(&json!({"body": {"name": "Ann"}}), &[]), None);
        assert_eq!(
            refused(json!({"id": "{{id}}", "reason": "audit", "body": {"reason": "late"}})),
            None,
            "a key the application reads itself is taken"
        );
    }
}
