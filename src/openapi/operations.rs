//! The writes of an application's own HTTP API that an `execute` action
//! may ask for, read from its OpenAPI document: each operation's input as
//! one object — its path and query parameters by name, its body under
//! `body` — what it does to a record of a subject, as its route says, and
//! why an action's input is none of its.

use super::OperationInputs;
use crate::engine::Method;
use serde_json::{json, Map, Value};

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
                offered(document, method, path).map(|(name, input, has_body)| OfferedOperation {
                    name,
                    method: method.to_owned(),
                    path: path.to_owned(),
                    input,
                    has_body,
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
        let fields = self.input["properties"][BODY]["properties"].as_object()?;
        body.keys()
            .find(|key| !fields.contains_key(*key))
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

/// The operation `method` `path` of `document` as an action asks for it:
/// its id, its input and whether it takes a body; none when it is no write
/// an action may ask for.
fn offered(document: &Value, method: &str, path: &str) -> Option<(String, Value, bool)> {
    if !matches!(method, "POST" | "PUT" | "PATCH") {
        return None;
    }
    let op = document["paths"]
        .get(path)?
        .get(method.to_ascii_lowercase())?;
    let id = op["operationId"].as_str()?;
    let body = &op["requestBody"]["content"];
    if !(body.is_null() || body.get("application/json").is_some()) {
        return None;
    }
    if holds_a_secret(document, &body["application/json"]["schema"], 0) {
        return None;
    }
    let mut properties = Map::new();
    let mut required = Vec::new();
    for param in op["parameters"].as_array().into_iter().flatten() {
        if !matches!(param["in"].as_str(), Some("path" | "query")) {
            continue;
        }
        let name = param["name"].as_str().unwrap_or_default();
        let mut schema = param["schema"].clone();
        schema["description"] = param["description"].clone();
        properties.insert(name.to_owned(), schema);
        if param["required"].as_bool().unwrap_or(false) {
            required.push(Value::from(name));
        }
    }
    if !body.is_null() {
        let mut schema = body["application/json"]["schema"].clone();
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
    Some((id.to_owned(), input, !body.is_null()))
}

/// Whether `schema` — or any schema it holds or names — has a field its
/// document marks `writeOnly`: a credential the API takes and never
/// answers.
fn holds_a_secret(document: &Value, schema: &Value, depth: usize) -> bool {
    if depth > 16 {
        return false;
    }
    let held = |s: &Value| holds_a_secret(document, s, depth + 1);
    match schema {
        Value::Object(fields) => {
            if fields.get("writeOnly") == Some(&Value::Bool(true)) {
                return true;
            }
            if let Some(name) = fields
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| r.strip_prefix("#/components/schemas/"))
            {
                return held(&document["components"]["schemas"][name]);
            }
            fields.values().any(held)
        }
        Value::Array(items) => items.iter().any(held),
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
                "/api/orders/{id}/assign": {"patch": {}}
            },
            "components": {"schemas": {
                "Hold": {"type": "object", "properties": {"reason": {"type": "string"}}},
                "Password": {"type": "object", "properties": {"secret": {"type": "string", "writeOnly": true}}}
            }}
        })
    }

    fn routes() -> [(&'static str, &'static str); 7] {
        [
            ("POST", "/api/customers/{id}/hold"),
            ("POST", "/api/customers"),
            ("GET", "/api/customers"),
            ("PUT", "/api/users/{id}/password"),
            ("POST", "/api/files"),
            ("PATCH", "/api/orders/{id}/assign"),
            ("POST", "/api/nowhere"),
        ]
    }

    #[test]
    fn an_operation_is_offered_with_its_parameters_and_body_as_one_input() {
        let offered = OfferedOperation::of_document(&document(), routes());
        let names: Vec<&str> = offered.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(names, ["hold_customer", "create_customer"]);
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
        assert_eq!(inputs.inputs.len(), 2);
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
        // The body's fields are its schema's, read where it names one inline.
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
