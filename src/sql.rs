use crate::expr::{evaluate, Kind, Node, Op, Ty};
use crate::model::{Field, FieldType, Subject};
use crate::ValueType;
use chrono::{DateTime, Utc};
use sqlx::postgres::PgArguments;
use sqlx::Arguments;

/// A value bound to a statement's parameter.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Bind {
    Bool(bool),
    Int(i64),
    Int4(i32),
    Double(f64),
    Text(String),
    Timestamp(DateTime<Utc>),
    Bools(Vec<bool>),
    Ints(Vec<i64>),
    Doubles(Vec<f64>),
    Texts(Vec<Option<String>>),
    Timestamps(Vec<DateTime<Utc>>),
}

impl Bind {
    fn sql_type(&self) -> &'static str {
        match self {
            Bind::Bool(_) => "bool",
            Bind::Int(_) => "int8",
            Bind::Int4(_) => "int4",
            Bind::Double(_) => "float8",
            Bind::Text(_) => "text",
            Bind::Timestamp(_) => "timestamptz",
            Bind::Bools(_) => "bool[]",
            Bind::Ints(_) => "int8[]",
            Bind::Doubles(_) => "float8[]",
            Bind::Texts(_) => "text[]",
            Bind::Timestamps(_) => "timestamptz[]",
        }
    }

    fn add(self, args: &mut PgArguments) -> Result<(), sqlx::error::BoxDynError> {
        match self {
            Bind::Bool(v) => args.add(v),
            Bind::Int(v) => args.add(v),
            Bind::Int4(v) => args.add(v),
            Bind::Double(v) => args.add(v),
            Bind::Text(v) => args.add(v),
            Bind::Timestamp(v) => args.add(v),
            Bind::Bools(v) => args.add(v),
            Bind::Ints(v) => args.add(v),
            Bind::Doubles(v) => args.add(v),
            Bind::Texts(v) => args.add(v),
            Bind::Timestamps(v) => args.add(v),
        }
    }
}

/// The one SQL statement a [`Query`](crate::Query) runs, and what it binds:
/// every value a condition, a filter, a window or a scope holds is a
/// parameter, and every identifier is the catalogue's, quoted.
#[derive(Debug, Clone, PartialEq)]
pub struct Statement {
    pub(crate) sql: String,
    pub(crate) binds: Vec<Bind>,
    /// The type of each column, in order.
    pub(crate) columns: Vec<ValueType>,
}

impl Statement {
    /// The SQL.
    pub fn sql(&self) -> &str {
        &self.sql
    }

    /// How many parameters it binds.
    pub fn parameters(&self) -> usize {
        self.binds.len()
    }

    pub(crate) fn arguments(&self) -> Result<PgArguments, sqlx::Error> {
        let mut args = PgArguments::default();
        for bind in self.binds.iter().cloned() {
            bind.add(&mut args).map_err(sqlx::Error::Encode)?;
        }
        Ok(args)
    }
}

/// A statement being written: its parameters so far.
#[derive(Debug, Default)]
pub(crate) struct Binds {
    pub(crate) binds: Vec<Bind>,
}

impl Binds {
    /// Binds `bind`, and returns its parameter, cast to its type.
    pub(crate) fn bind(&mut self, bind: Bind) -> String {
        let ty = bind.sql_type();
        self.binds.push(bind);
        format!("${}::{ty}", self.binds.len())
    }
}

/// An identifier, quoted.
pub(crate) fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A subject's table, qualified and quoted.
pub(crate) fn table(subject: &Subject) -> String {
    format!("{}.{}", ident(subject.schema()), ident(subject.name()))
}

/// The value of `field` of the row `alias`, as its [`ValueType`] reads it:
/// a date is a timestamp at midnight UTC; a field of no such type is read
/// as text.
pub(crate) fn field(alias: &str, field: &Field) -> String {
    let column = format!("{alias}.{}", ident(field.name()));
    match field.ty() {
        FieldType::Integer => format!("{column}::int8"),
        FieldType::Decimal => format!("{column}::float8"),
        FieldType::Boolean => column,
        FieldType::Timestamp => format!("{column}::timestamptz"),
        FieldType::Date => format!("({column}::timestamp AT TIME ZONE 'UTC')"),
        _ => format!("{column}::text"),
    }
}

/// What a node's rendering needs: each fact's SQL, the parameters, and the
/// moment a node that reads it is evaluated at.
pub(crate) struct Render<'a> {
    pub(crate) binds: &'a mut Binds,
    pub(crate) facts: &'a dyn Fn(usize) -> String,
    pub(crate) context: &'a cel::Context<'a, 'a>,
}

impl Render<'_> {
    /// The SQL of `node`, which the database can compute as CEL would: a
    /// null where CEL has an error, and no error where CEL has none.
    pub(crate) fn node(&mut self, node: &Node) -> String {
        if !node.facts {
            return self.value(node);
        }
        let Kind::Op(op, args) = &node.kind else {
            let Kind::Fact(i) = node.kind else {
                unreachable!("a node that reads a fact is a fact or an operation")
            };
            return (self.facts)(i);
        };
        let collate = |n: &Node| {
            if n.ty == Ty::String {
                " COLLATE \"C\""
            } else {
                ""
            }
        };
        match (op, args.as_slice()) {
            (Op::Eq | Op::Ne, [a, b]) => {
                let not = if *op == Op::Eq { " NOT" } else { "" };
                let c = if collate(a).is_empty() {
                    collate(b)
                } else {
                    collate(a)
                };
                format!(
                    "({}{c} IS{not} DISTINCT FROM {})",
                    self.node(a),
                    self.node(b)
                )
            }
            (Op::Lt | Op::Le | Op::Gt | Op::Ge, [a, b]) => {
                let symbol = match op {
                    Op::Lt => "<",
                    Op::Le => "<=",
                    Op::Gt => ">",
                    _ => ">=",
                };
                format!("({}{} {symbol} {})", self.node(a), collate(a), self.node(b))
            }
            (Op::And, [a, b]) => format!("({} AND {})", self.node(a), self.node(b)),
            (Op::Or, [a, b]) => format!("({} OR {})", self.node(a), self.node(b)),
            (Op::Not, [a]) => format!("(NOT {})", self.node(a)),
            (
                Op::In,
                [_, Node {
                    kind: Kind::Const(cel::Value::List(items)),
                    ..
                }],
            ) if items.is_empty() => "false".to_owned(),
            (Op::In, [a, b]) => format!(
                "COALESCE({}{} = ANY({}), false)",
                self.node(a),
                collate(a),
                self.node(b)
            ),
            (Op::StartsWith, [a, b]) => {
                format!(
                    "starts_with({} COLLATE \"C\", {})",
                    self.node(a),
                    self.node(b)
                )
            }
            (Op::EndsWith, [a, b]) => {
                let (a, b) = (self.node(a), self.node(b));
                format!("(right({a}, char_length({b})) COLLATE \"C\" = {b})")
            }
            (Op::Contains, [a, b]) => {
                format!(
                    "(strpos({} COLLATE \"C\", {}) > 0)",
                    self.node(a),
                    self.node(b)
                )
            }
            (Op::Size, [a]) => format!("char_length({})::int8", self.node(a)),
            _ => unreachable!("the node was found computable in the database"),
        }
    }

    /// A node that reads no fact, as a parameter: its constant, or its
    /// value at the moment — or a null, when CEL has an error for it.
    fn value(&mut self, node: &Node) -> String {
        let value = match &node.kind {
            Kind::Const(v) => Ok(v.clone()),
            _ => evaluate(
                node.expr.as_ref().expect("a node of no fact keeps its CEL"),
                self.context,
            ),
        };
        let null = || match node.ty.value_type() {
            Some(ty) => format!("NULL::{}", ty.sql()),
            None => "NULL".to_owned(),
        };
        match value {
            Ok(value) => bind(self.binds, &value).unwrap_or_else(null),
            Err(_) => null(),
        }
    }
}

/// Binds a CEL value, if it is one a parameter can hold.
fn bind(binds: &mut Binds, value: &cel::Value) -> Option<String> {
    let scalar = |value: &cel::Value| -> Option<Bind> {
        Some(match value {
            cel::Value::Bool(b) => Bind::Bool(*b),
            cel::Value::Int(i) => Bind::Int(*i),
            cel::Value::UInt(u) => Bind::Int(i64::try_from(*u).ok()?),
            cel::Value::Float(f) => Bind::Double(*f),
            cel::Value::String(s) => Bind::Text(s.to_string()),
            cel::Value::Timestamp(t) => Bind::Timestamp(t.with_timezone(&Utc)),
            _ => return None,
        })
    };
    if let cel::Value::Null = value {
        return Some("NULL".to_owned());
    }
    if let cel::Value::List(items) = value {
        let items: Vec<Bind> = items.iter().map(scalar).collect::<Option<_>>()?;
        let numbers = items
            .iter()
            .all(|b| matches!(b, Bind::Int(_) | Bind::Double(_)));
        let ints = items.iter().all(|b| matches!(b, Bind::Int(_)));
        let array = if ints {
            Bind::Ints(
                items
                    .into_iter()
                    .filter_map(|b| match b {
                        Bind::Int(i) => Some(i),
                        _ => None,
                    })
                    .collect(),
            )
        } else if numbers {
            let doubles = items.into_iter().filter_map(|b| match b {
                Bind::Int(i) => Some(i as f64),
                Bind::Double(d) => Some(d),
                _ => None,
            });
            Bind::Doubles(doubles.collect())
        } else {
            match &items[0] {
                Bind::Text(_) => Bind::Texts(
                    items
                        .into_iter()
                        .map(|b| match b {
                            Bind::Text(s) => Some(s),
                            _ => None,
                        })
                        .collect(),
                ),
                Bind::Bool(_) => Bind::Bools(
                    items
                        .into_iter()
                        .filter_map(|b| match b {
                            Bind::Bool(v) => Some(v),
                            _ => None,
                        })
                        .collect(),
                ),
                Bind::Timestamp(_) => Bind::Timestamps(
                    items
                        .into_iter()
                        .filter_map(|b| match b {
                            Bind::Timestamp(v) => Some(v),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => return None,
            }
        };
        return Some(binds.bind(array));
    }
    Some(binds.bind(scalar(value)?))
}
