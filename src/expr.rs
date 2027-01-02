use crate::facts::{Facts, Target};
use crate::model::{FieldType, Subject};
use crate::{PathError, ValueType};
use cel::common::ast::{CallExpr, Expr, IdedExpr, LiteralValue, SourceInfo};
use cel::parser::Parser;
use std::fmt;

/// Where in an expression something is: a character offset from its start,
/// and the line and column it falls on, both from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Position {
    offset: usize,
    line: usize,
    column: usize,
}

impl Position {
    fn at(source: &str, offset: usize) -> Self {
        let (mut line, mut column) = (1, 1);
        for c in source.chars().take(offset) {
            if c == '\n' {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        Position {
            offset,
            line,
            column,
        }
    }

    /// Characters before it, from the start of the expression.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Its line, from 1.
    pub fn line(&self) -> usize {
        self.line
    }

    /// Its column, in characters, from 1.
    pub fn column(&self) -> usize {
        self.column
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.line, self.column)
    }
}

/// Why an expression was refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum Cause {
    /// It is empty, or only spaces.
    #[error("a condition is empty")]
    Empty,
    /// It is no CEL: what the parser said.
    #[error("{0}")]
    Syntax(String),
    /// A name names no fact: the path, from the subject the expression is
    /// about, and its segment that is not there.
    #[error(transparent)]
    Path(PathError),
    /// A path walks a one-to-many relation, and so is a list: a condition
    /// asks about a list through a calculated fact that aggregates it.
    #[error("`{path}` walks the one-to-many relation `{relation}`: aggregate the list in a calculated fact")]
    Many {
        /// The path, as written.
        path: String,
        /// The one-to-many relation it walks.
        relation: String,
    },
    /// The field is of a type no condition can use: JSON, or one the
    /// catalogue types as other.
    #[error("`{path}` is of type {ty}, which a condition cannot use")]
    Unusable {
        /// The path, as written.
        path: String,
        /// The field's type, as the database writes it.
        ty: String,
    },
    /// A function or method no condition can call.
    #[error("there is no function `{0}`: a condition calls size, startsWith, endsWith, contains, int, double, string, timestamp and duration")]
    UnknownFunction(String),
    /// A construct conditions do not take.
    #[error("{0} cannot be used in a condition")]
    Unsupported(&'static str),
    /// An operator or function applied to values of types it does not take.
    #[error("`{operator}` does not take ({})", operands.join(", "))]
    Types {
        /// The operator or function.
        operator: String,
        /// The types of its operands, as CEL names them.
        operands: Vec<String>,
    },
    /// A string compared with an enum field is none of its values.
    #[error("`{value}` is not a value of `{path}`: it is one of {}", values.join(", "))]
    NotAValue {
        /// The field's path, as written.
        path: String,
        /// The string.
        value: String,
        /// The enum's values.
        values: Vec<String>,
    },
    /// The expression, or one of the conditions joined by `&&`, is not a
    /// `bool`.
    #[error("a condition is a bool, and this is {0}")]
    NotACondition(String),
    /// A part that holds no fact cannot be evaluated: `duration('3x')`,
    /// `1 / 0` — or is a string constant holding a NUL character, which no
    /// text the database holds is.
    #[error("{0}")]
    Invalid(String),
    /// `now` is the moment of the read, and the subject the condition is
    /// about has a fact of that name, which the condition cannot say.
    #[error("`now` is the moment of the read, and `{0}` has a field, relation or fact named `now` too: rename it")]
    NowTaken(String),
    /// An aggregation's filter is computed in the database, and this part
    /// of it cannot be.
    #[error("an aggregation's filter is computed in the database, and this cannot be")]
    NotInDatabase,
}

/// An expression refused: where, and why.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{position}: {cause}")]
pub struct ExpressionError {
    position: Position,
    cause: Cause,
}

impl ExpressionError {
    pub(crate) fn new(source: &str, offset: usize, cause: Cause) -> Self {
        ExpressionError {
            position: Position::at(source, offset),
            cause,
        }
    }

    /// Where it is.
    pub fn position(&self) -> Position {
        self.position
    }

    /// Why.
    pub fn cause(&self) -> &Cause {
        &self.cause
    }
}

/// The type of a node, as CEL has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ty {
    Bool,
    Int,
    UInt,
    Double,
    String,
    Bytes,
    Timestamp,
    Duration,
    Null,
    List(Box<Ty>),
    /// The elements of an empty list.
    Any,
}

impl Ty {
    fn of(value: ValueType) -> Ty {
        match value {
            ValueType::Bool => Ty::Bool,
            ValueType::Int => Ty::Int,
            ValueType::Double => Ty::Double,
            ValueType::String => Ty::String,
            ValueType::Timestamp => Ty::Timestamp,
        }
    }

    fn of_value(value: &cel::Value) -> Option<Ty> {
        Some(match value {
            cel::Value::Bool(_) => Ty::Bool,
            cel::Value::Int(_) => Ty::Int,
            cel::Value::UInt(_) => Ty::UInt,
            cel::Value::Float(_) => Ty::Double,
            cel::Value::String(_) => Ty::String,
            cel::Value::Bytes(_) => Ty::Bytes,
            cel::Value::Timestamp(_) => Ty::Timestamp,
            cel::Value::Duration(_) => Ty::Duration,
            cel::Value::Null => Ty::Null,
            cel::Value::List(items) => {
                let mut ty = Ty::Any;
                for item in items.iter() {
                    ty = unify(&ty, &Ty::of_value(item)?)?;
                }
                Ty::List(Box::new(ty))
            }
            _ => return None,
        })
    }

    pub(crate) fn value_type(&self) -> Option<ValueType> {
        match self {
            Ty::Bool => Some(ValueType::Bool),
            Ty::Int | Ty::UInt => Some(ValueType::Int),
            Ty::Double => Some(ValueType::Double),
            Ty::String => Some(ValueType::String),
            Ty::Timestamp => Some(ValueType::Timestamp),
            _ => None,
        }
    }

    fn is_number(&self) -> bool {
        matches!(self, Ty::Int | Ty::UInt | Ty::Double)
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::Bool => f.write_str("bool"),
            Ty::Int => f.write_str("int"),
            Ty::UInt => f.write_str("uint"),
            Ty::Double => f.write_str("double"),
            Ty::String => f.write_str("string"),
            Ty::Bytes => f.write_str("bytes"),
            Ty::Timestamp => f.write_str("timestamp"),
            Ty::Duration => f.write_str("duration"),
            Ty::Null => f.write_str("null"),
            Ty::List(t) => write!(f, "list({t})"),
            Ty::Any => f.write_str("dyn"),
        }
    }
}

/// The type a list of both has, if any: the same, or numbers.
fn unify(a: &Ty, b: &Ty) -> Option<Ty> {
    match (a, b) {
        (Ty::Any, t) | (t, Ty::Any) => Some(t.clone()),
        (a, b) if a == b => Some(a.clone()),
        (a, b) if a.is_number() && b.is_number() => Some(Ty::Double),
        _ => None,
    }
}

/// Whether `==` takes the two.
fn equatable(a: &Ty, b: &Ty) -> bool {
    a == b || (a.is_number() && b.is_number()) || matches!((a, b), (Ty::Null, _) | (_, Ty::Null))
}

/// Whether `<` takes the two.
fn ordered(a: &Ty, b: &Ty) -> bool {
    (a.is_number() && b.is_number())
        || (a == b && matches!(a, Ty::String | Ty::Timestamp | Ty::Duration | Ty::Bool))
}

/// A fact an expression reads.
#[derive(Debug, Clone)]
pub(crate) struct FactUse {
    pub(crate) path: String,
    pub(crate) ty: ValueType,
    pub(crate) kind: UseKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UseKind {
    Field,
    Calculated,
    Registered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    Neg,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    In,
    Cond,
    Size,
    StartsWith,
    EndsWith,
    Contains,
    Convert,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    Fact(usize),
    Now,
    Const(cel::Value),
    List(Vec<Node>),
    Op(Op, Vec<Node>),
}

/// An expression's node, typed: what it is, whether it reads a fact, and
/// whether the database can compute it as CEL would.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub(crate) kind: Kind,
    pub(crate) ty: Ty,
    start: usize,
    end: usize,
    pub(crate) facts: bool,
    /// Whether it reads the moment.
    pub(crate) now: bool,
    pub(crate) sql: bool,
    /// The CEL of a node that reads no fact, evaluated when it is bound.
    pub(crate) expr: Option<IdedExpr>,
}

/// One of the conditions an expression joins with `&&`.
#[derive(Debug, Clone)]
pub(crate) struct Conjunct {
    pub(crate) expr: IdedExpr,
    pub(crate) node: Node,
    pub(crate) text: String,
    /// Whether an error evaluating it in memory means it does not hold, as
    /// it would computed in the database, where an error is a null.
    pub(crate) error_does_not_hold: bool,
}

/// An expression checked against the facts of a subject.
#[derive(Debug, Clone)]
pub(crate) struct Checked {
    pub(crate) facts: Vec<FactUse>,
    pub(crate) conjuncts: Vec<Conjunct>,
}

/// What a name may be: any fact, or a field or keyed value reached through
/// many-to-one relations alone (an aggregation's filter, computed in the
/// database).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Condition,
    Filter,
}

const MAX_DEPTH: u16 = 64;

/// Checks `source`, a CEL condition about a row of `root`.
pub(crate) fn check(
    facts: &Facts,
    root: &Subject,
    scope: Scope,
    source: &str,
) -> Result<Checked, ExpressionError> {
    if source.trim().is_empty() {
        return Err(ExpressionError::new(source, 0, Cause::Empty));
    }
    let (ast, info) = Parser::default()
        .max_recursion_depth(MAX_DEPTH)
        .parse_with_source_info(source)
        .map_err(|e| {
            let first = &e.errors[0];
            let (line, column) = (first.pos.0.max(1) as usize, first.pos.1.max(1) as usize);
            let offset = source
                .split_inclusive('\n')
                .take(line - 1)
                .map(|l| l.chars().count())
                .sum::<usize>()
                + column
                - 1;
            let message = first
                .msg
                .strip_prefix("Syntax error: ")
                .unwrap_or(&first.msg);
            ExpressionError::new(source, offset, Cause::Syntax(message.to_owned()))
        })?;
    let starts: Vec<usize> = source.char_indices().map(|(i, _)| i).collect();
    let mut checker = Checker {
        starts: &starts,
        facts,
        root,
        scope,
        source,
        info: &info,
        uses: Vec::new(),
        enums: Vec::new(),
    };
    let mut parts = Vec::new();
    let mut ands = Vec::new();
    split(&ast, &info, &starts, &mut parts, &mut ands);
    let chars: Vec<char> = source.chars().collect();
    let mut conjuncts = Vec::with_capacity(parts.len());
    for (i, part) in parts.into_iter().enumerate() {
        let node = checker.check(part)?;
        if node.ty != Ty::Bool {
            return Err(checker.error(node.start, Cause::NotACondition(node.ty.to_string())));
        }
        if scope == Scope::Filter && !node.sql {
            return Err(checker.error(node.start, Cause::NotInDatabase));
        }
        let from = if i == 0 { 0 } else { ands[i - 1] + 2 };
        let to = ands.get(i).copied().unwrap_or(chars.len());
        let text = balanced(&chars[from..to]);
        conjuncts.push(Conjunct {
            expr: part.clone(),
            node,
            text,
            error_does_not_hold: false,
        });
    }
    Ok(Checked {
        facts: checker.uses,
        conjuncts,
    })
}

/// The conditions `e` joins with `&&`, in order, and where each `&&`
/// between two of them is.
fn split<'e>(
    e: &'e IdedExpr,
    info: &SourceInfo,
    starts: &[usize],
    out: &mut Vec<&'e IdedExpr>,
    ands: &mut Vec<usize>,
) {
    if let Expr::Call(call) = &e.expr {
        if call.func_name == "_&&_" && call.target.is_none() && call.args.len() == 2 {
            split(&call.args[0], info, starts, out, ands);
            ands.push(
                info.offset_for(e.id)
                    .map_or(0, |(s, _)| chars(starts, s as usize)),
            );
            split(&call.args[1], info, starts, out, ands);
            return;
        }
    }
    out.push(e);
}

/// The characters before byte `offset`, given the byte each character
/// starts at: cel's offsets are of bytes.
fn chars(starts: &[usize], offset: usize) -> usize {
    starts.partition_point(|&i| i < offset)
}

/// The text between two `&&`, trimmed, without the parentheses of a group
/// it opens or closes and not both.
fn balanced(chars: &[char]) -> String {
    let (mut depth, mut close) = (0_i32, 0_i32);
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for &c in chars {
        match (quote, c) {
            (Some(_), _) if escaped => escaped = false,
            (Some(_), '\\') => escaped = true,
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') if depth > 0 => depth -= 1,
            (None, ')') => close += 1,
            _ => {}
        }
    }
    let mut text: String = chars.iter().collect();
    for _ in 0..depth {
        text = text.trim().strip_prefix('(').unwrap_or(&text).to_owned();
    }
    for _ in 0..close {
        text = text.trim().strip_suffix(')').unwrap_or(&text).to_owned();
    }
    text.trim().to_owned()
}

/// The paths `source` writes, whatever they name: each a list of its
/// segments and the character each starts at, read off the parse alone —
/// a name, or names joined by dots, that is not a function or a method
/// called. None when it does not parse.
pub(crate) fn paths_written(source: &str) -> Option<Vec<Vec<(String, usize)>>> {
    let (ast, info) = Parser::default()
        .max_recursion_depth(MAX_DEPTH)
        .parse_with_source_info(source)
        .ok()?;
    let starts: Vec<usize> = source.char_indices().map(|(i, _)| i).collect();
    let at = |id: u64| {
        info.offset_for(id)
            .map_or(0, |(s, _)| chars(&starts, s as usize))
    };
    let mut found = Vec::new();
    let mut walk = vec![&ast];
    while let Some(e) = walk.pop() {
        let mut segments = Vec::new();
        let mut on = e;
        let whole = loop {
            match &on.expr {
                Expr::Ident(name) => {
                    segments.push((name.clone(), at(on.id)));
                    break true;
                }
                Expr::Select(select) if !select.test => {
                    segments.push((select.field.clone(), at(on.id) + 1));
                    on = &select.operand;
                }
                _ => break false,
            }
        };
        if whole {
            segments.reverse();
            found.push(segments);
            continue;
        }
        match &e.expr {
            Expr::Call(call) => {
                walk.extend(call.target.as_deref());
                walk.extend(&call.args);
            }
            Expr::Select(select) => walk.push(&select.operand),
            Expr::List(list) => walk.extend(&list.elements),
            Expr::Map(map) => walk.extend(map.entries.iter().map(|e| match &e.expr {
                cel::common::ast::EntryExpr::MapEntry(m) => &m.value,
                cel::common::ast::EntryExpr::StructField(f) => &f.value,
            })),
            _ => {}
        }
    }
    found.sort_by_key(|p| p[0].1);
    Some(found)
}

/// Evaluates a node that reads no fact.
pub(crate) fn evaluate(expr: &IdedExpr, context: &cel::Context) -> cel::ResolveResult {
    cel::Value::resolve(expr, context)
}

struct Checker<'a> {
    /// The byte each character of the source starts at.
    starts: &'a [usize],
    facts: &'a Facts,
    root: &'a Subject,
    scope: Scope,
    source: &'a str,
    info: &'a SourceInfo,
    uses: Vec<FactUse>,
    /// The values of each use's enum, when it is one.
    enums: Vec<Option<Vec<String>>>,
}

impl Checker<'_> {
    fn error(&self, offset: usize, cause: Cause) -> ExpressionError {
        ExpressionError::new(self.source, offset, cause)
    }

    /// Where node `id` starts and ends, in characters.
    fn span(&self, id: u64) -> (usize, usize) {
        self.info.offset_for(id).map_or((0, 0), |(s, e)| {
            (
                chars(self.starts, s as usize),
                chars(self.starts, e as usize),
            )
        })
    }

    fn check(&mut self, e: &IdedExpr) -> Result<Node, ExpressionError> {
        let (start, end) = self.span(e.id);
        match &e.expr {
            Expr::Literal(LiteralValue::Bytes(_)) => {
                Err(self.error(start, Cause::Unsupported("bytes")))
            }
            Expr::Literal(_) => self.constant(e, start, end),
            Expr::Ident(name) if name == "now" && self.facts.names(self.root, "now") => {
                Err(self.error(start, Cause::NowTaken(self.root.name().to_owned())))
            }
            Expr::Ident(name) if name == "now" => Ok(Node {
                kind: Kind::Now,
                ty: Ty::Timestamp,
                start,
                end,
                facts: false,
                now: true,
                sql: true,
                expr: Some(e.clone()),
            }),
            Expr::Ident(_) | Expr::Select(_) => self.path(e),
            Expr::List(list) => {
                if !list.optional_indices.is_empty() {
                    return Err(self.error(start, Cause::Unsupported("an optional element")));
                }
                let mut ty = Ty::Any;
                let mut items = Vec::with_capacity(list.elements.len());
                for item in &list.elements {
                    let node = self.check(item)?;
                    ty = unify(&ty, &node.ty).ok_or_else(|| {
                        self.error(node.start, Cause::Unsupported("a list of mixed types"))
                    })?;
                    items.push(node);
                }
                let node = self.node(Kind::List(items), Ty::List(Box::new(ty)), start, end);
                self.fold(node, e)
            }
            Expr::Call(call) => self.call(e, call, start, end),
            Expr::Comprehension(_) => Err(self.error(
                start,
                Cause::Unsupported("a macro over a list (all, exists, map, filter)"),
            )),
            Expr::Map(_) => Err(self.error(start, Cause::Unsupported("a map"))),
            Expr::Struct(_) => Err(self.error(start, Cause::Unsupported("a message"))),
            Expr::Unspecified => Err(self.error(start, Cause::Unsupported("this"))),
        }
    }

    /// A node of children: where it is, what it reads.
    fn node(&self, kind: Kind, ty: Ty, start: usize, end: usize) -> Node {
        let children: &[Node] = match &kind {
            Kind::List(items) | Kind::Op(_, items) => items,
            _ => &[],
        };
        Node {
            start: children.iter().map(|c| c.start).fold(start, usize::min),
            end: children.iter().map(|c| c.end).fold(end, usize::max),
            facts: children.iter().any(|c| c.facts),
            now: children.iter().any(|c| c.now),
            sql: false,
            kind,
            ty,
            expr: None,
        }
    }

    /// A node that reads no fact and not the moment is evaluated now: to a
    /// constant, or to the error it is.
    fn fold(&self, mut node: Node, e: &IdedExpr) -> Result<Node, ExpressionError> {
        if node.facts {
            return Ok(node);
        }
        if node.now {
            node.expr = Some(e.clone());
            node.sql = node.ty.value_type().is_some() && exact(&node);
            return Ok(node);
        }
        let value = evaluate(e, &cel::Context::default())
            .map_err(|err| self.error(node.start, Cause::Invalid(err.to_string())))?;
        if nul(&value) {
            return Err(self.error(
                node.start,
                Cause::Invalid(
                    "a string with a NUL character, which no text the database holds is".to_owned(),
                ),
            ));
        }
        node.sql = bindable(&value);
        node.ty = Ty::of_value(&value).unwrap_or(node.ty);
        node.kind = Kind::Const(value);
        node.expr = Some(e.clone());
        Ok(node)
    }

    fn constant(&self, e: &IdedExpr, start: usize, end: usize) -> Result<Node, ExpressionError> {
        let node = self.node(Kind::Const(cel::Value::Null), Ty::Null, start, end);
        self.fold(node, e)
    }

    fn path(&mut self, e: &IdedExpr) -> Result<Node, ExpressionError> {
        let mut segments = Vec::new();
        let mut at = e;
        loop {
            match &at.expr {
                Expr::Ident(name) => {
                    segments.push((name.as_str(), self.span(at.id).0));
                    break;
                }
                Expr::Select(select) if !select.test => {
                    segments.push((select.field.as_str(), self.span(at.id).0 + 1));
                    at = &select.operand;
                }
                Expr::Select(_) => {
                    return Err(self.error(self.span(at.id).0, Cause::Unsupported("has()")))
                }
                _ => {
                    return Err(self.error(
                        self.span(at.id).0,
                        Cause::Unsupported("a field of a computed value"),
                    ))
                }
            }
        }
        segments.reverse();
        let names: Vec<&str> = segments.iter().map(|(n, _)| *n).collect();
        let path = names.join(".");
        let (last, last_at) = segments[segments.len() - 1];
        let (start, end) = (segments[0].1, last_at + last.chars().count() - 1);

        let resolved = self
            .facts
            .resolve_fact(self.root, &names, self.scope == Scope::Filter)
            .map_err(|(i, cause)| self.error(segments[i].1, cause))?;
        let (ty, kind, values) = match resolved.target {
            Target::Field(field) | Target::Keyed(crate::keyed::Keyed { field, .. }) => {
                let values = match field.ty() {
                    FieldType::Enum { values, .. } => Some(values.clone()),
                    _ => None,
                };
                let ty = ValueType::of(field.ty()).expect("a usable field");
                (ty, UseKind::Field, values)
            }
            Target::Calculated(c) => (c.ty, UseKind::Calculated, None),
            Target::Registered(r) => (r.ty, UseKind::Registered, None),
        };
        let index = match self.uses.iter().position(|u| u.path == path) {
            Some(i) => i,
            None => {
                self.uses.push(FactUse { path, ty, kind });
                self.enums.push(values);
                self.uses.len() - 1
            }
        };
        Ok(Node {
            kind: Kind::Fact(index),
            ty: Ty::of(ty),
            start,
            end,
            facts: true,
            now: false,
            sql: kind != UseKind::Registered,
            expr: None,
        })
    }

    fn call(
        &mut self,
        e: &IdedExpr,
        call: &CallExpr,
        start: usize,
        end: usize,
    ) -> Result<Node, ExpressionError> {
        let name = call.func_name.as_str();
        let method = call.target.is_some();
        let arity = call.args.len() + usize::from(method);
        let (op, display) = match (name, method, arity) {
            ("_==_", false, 2) => (Op::Eq, "=="),
            ("_!=_", false, 2) => (Op::Ne, "!="),
            ("_<_", false, 2) => (Op::Lt, "<"),
            ("_<=_", false, 2) => (Op::Le, "<="),
            ("_>_", false, 2) => (Op::Gt, ">"),
            ("_>=_", false, 2) => (Op::Ge, ">="),
            ("_&&_", false, 2) => (Op::And, "&&"),
            ("_||_", false, 2) => (Op::Or, "||"),
            ("!_", false, 1) => (Op::Not, "!"),
            ("-_", false, 1) => (Op::Neg, "-"),
            ("_+_", false, 2) => (Op::Add, "+"),
            ("_-_", false, 2) => (Op::Sub, "-"),
            ("_*_", false, 2) => (Op::Mul, "*"),
            ("_/_", false, 2) => (Op::Div, "/"),
            ("_%_", false, 2) => (Op::Mod, "%"),
            ("@in", false, 2) => (Op::In, "in"),
            ("_?_:_", false, 3) => (Op::Cond, "?:"),
            ("size", _, 1) => (Op::Size, "size"),
            ("startsWith", true, 2) => (Op::StartsWith, "startsWith"),
            ("endsWith", true, 2) => (Op::EndsWith, "endsWith"),
            ("contains", true, 2) => (Op::Contains, "contains"),
            ("int" | "double" | "string" | "timestamp" | "duration", false, 1) => {
                (Op::Convert, name)
            }
            ("_[_]" | "_[?_]" | "_?._", ..) => {
                return Err(self.error(start, Cause::Unsupported("an index")))
            }
            _ => return Err(self.error(start, Cause::UnknownFunction(name.to_owned()))),
        };
        let mut args = Vec::with_capacity(arity);
        if let Some(target) = &call.target {
            args.push(self.check(target)?);
        }
        for arg in &call.args {
            args.push(self.check(arg)?);
        }
        let tys: Vec<&Ty> = args.iter().map(|a| &a.ty).collect();
        let ty = match (op, tys.as_slice()) {
            (Op::Eq | Op::Ne, [a, b]) if equatable(a, b) => Some(Ty::Bool),
            (Op::Lt | Op::Le | Op::Gt | Op::Ge, [a, b]) if ordered(a, b) => Some(Ty::Bool),
            (Op::And | Op::Or, [Ty::Bool, Ty::Bool]) | (Op::Not, [Ty::Bool]) => Some(Ty::Bool),
            (Op::Neg, [t @ (Ty::Int | Ty::Double | Ty::Duration)]) => Some((*t).clone()),
            (Op::Add, [Ty::String, Ty::String]) => Some(Ty::String),
            (Op::Add, [Ty::Timestamp, Ty::Duration] | [Ty::Duration, Ty::Timestamp]) => {
                Some(Ty::Timestamp)
            }
            (Op::Add | Op::Sub, [Ty::Duration, Ty::Duration]) => Some(Ty::Duration),
            (Op::Sub, [Ty::Timestamp, Ty::Duration]) => Some(Ty::Timestamp),
            (Op::Sub, [Ty::Timestamp, Ty::Timestamp]) => Some(Ty::Duration),
            (Op::Add | Op::Sub | Op::Mul | Op::Div, [a, b]) if a == b && a.is_number() => {
                Some((*a).clone())
            }
            (Op::Mod, [a @ (Ty::Int | Ty::UInt), b]) if a == b => Some((*a).clone()),
            (Op::In, [a, Ty::List(b)]) if **b == Ty::Any || equatable(a, b) => Some(Ty::Bool),
            (Op::Cond, [Ty::Bool, a, b]) => match (a, b) {
                (Ty::Null, t) | (t, Ty::Null) => Some((*t).clone()),
                (a, b) if a == b => Some((*a).clone()),
                _ => None,
            },
            (Op::Size, [Ty::String]) => Some(Ty::Int),
            (Op::StartsWith | Op::EndsWith | Op::Contains, [Ty::String, Ty::String]) => {
                Some(Ty::Bool)
            }
            (Op::Convert, [t]) => match (name, t) {
                ("int", Ty::Int | Ty::UInt | Ty::Double | Ty::String | Ty::Timestamp) => {
                    Some(Ty::Int)
                }
                ("double", Ty::Int | Ty::UInt | Ty::Double | Ty::String) => Some(Ty::Double),
                (
                    "string",
                    Ty::Int
                    | Ty::UInt
                    | Ty::Double
                    | Ty::String
                    | Ty::Bool
                    | Ty::Timestamp
                    | Ty::Duration,
                ) => Some(Ty::String),
                ("timestamp", Ty::String | Ty::Timestamp) => Some(Ty::Timestamp),
                ("duration", Ty::String | Ty::Duration) => Some(Ty::Duration),
                _ => None,
            },
            _ => None,
        }
        .ok_or_else(|| {
            self.error(
                start.min(args.iter().map(|a| a.start).min().unwrap_or(start)),
                Cause::Types {
                    operator: display.to_owned(),
                    operands: tys.iter().map(|t| t.to_string()).collect(),
                },
            )
        })?;
        if matches!(op, Op::Eq | Op::Ne | Op::In) {
            self.enum_values(&args)?;
        }
        // `==`, `!=` and `in` hold of a null, where an operation that has an
        // error for it is a null in the database too: their operands are
        // facts and values, never such an operation.
        let total = |n: &Node| !n.facts || matches!(n.kind, Kind::Fact(_));
        let sql = match (op, args.as_slice()) {
            (Op::Eq | Op::Ne, [a, b]) => {
                a.sql && b.sql && scalar(&a.ty) && scalar(&b.ty) && total(a) && total(b)
            }
            (Op::Lt | Op::Le | Op::Gt | Op::Ge, [a, b]) => {
                a.sql && b.sql && scalar(&a.ty) && scalar(&b.ty)
            }
            (Op::And | Op::Or | Op::Not, args) => args.iter().all(|a| a.sql),
            (Op::In, [a, b]) => {
                a.sql && scalar(&a.ty) && total(a) && b.sql && matches!(b.kind, Kind::Const(_))
            }
            (Op::StartsWith | Op::EndsWith | Op::Contains | Op::Size, args) => {
                args.iter().all(|a| a.sql)
            }
            _ => false,
        };
        let mut node = self.node(Kind::Op(op, args), ty, start, end);
        node.sql = sql;
        self.fold(node, e)
    }

    /// Refuses a string compared with an enum field that is none of its
    /// values.
    fn enum_values(&self, args: &[Node]) -> Result<(), ExpressionError> {
        let (fact, other) = match args {
            [Node {
                kind: Kind::Fact(i),
                ..
            }, other]
            | [other, Node {
                kind: Kind::Fact(i),
                ..
            }] => (*i, other),
            _ => return Ok(()),
        };
        let Some(values) = &self.enums[fact] else {
            return Ok(());
        };
        let strings: Vec<(&str, usize)> = match &other.kind {
            Kind::Const(cel::Value::String(s)) => vec![(s.as_str(), other.start)],
            Kind::Const(cel::Value::List(items)) => items
                .iter()
                .filter_map(|i| match i {
                    cel::Value::String(s) => Some((s.as_str(), other.start)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        for (value, at) in strings {
            if !values.iter().any(|v| v == value) {
                return Err(self.error(
                    at,
                    Cause::NotAValue {
                        path: self.uses[fact].path.clone(),
                        value: value.to_owned(),
                        values: values.clone(),
                    },
                ));
            }
        }
        Ok(())
    }
}

/// Whether a type is one the database compares as CEL does.
fn scalar(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Bool | Ty::Int | Ty::UInt | Ty::Double | Ty::String | Ty::Timestamp | Ty::Null
    )
}

/// Whether a constant can be bound as a parameter.
fn bindable(value: &cel::Value) -> bool {
    match value {
        cel::Value::UInt(u) => i64::try_from(*u).is_ok(),
        cel::Value::Float(f) => !f.is_nan(),
        cel::Value::Timestamp(_) => microseconds(value),
        cel::Value::Bool(_) | cel::Value::Int(_) | cel::Value::String(_) | cel::Value::Null => true,
        cel::Value::List(items) => {
            items
                .iter()
                .all(|i| bindable(i) && !matches!(i, cel::Value::Null | cel::Value::List(_)))
                && matches!(
                    Ty::of_value(value),
                    Some(Ty::List(t)) if matches!(*t, Ty::Any | Ty::Bool | Ty::Int | Ty::UInt | Ty::Double | Ty::String | Ty::Timestamp)
                )
        }
        _ => false,
    }
}

/// Whether a constant is a whole number of microseconds, as the database
/// holds a timestamp: CEL holds nanoseconds.
fn microseconds(value: &cel::Value) -> bool {
    match value {
        cel::Value::Timestamp(t) => t.timestamp_subsec_nanos() % 1000 == 0,
        cel::Value::Duration(d) => d.subsec_nanos() % 1000 == 0,
        cel::Value::List(items) => items.iter().all(microseconds),
        _ => true,
    }
}

/// Whether every constant of a node is microseconds, so that its value at
/// the moment, which is microseconds, binds exactly.
fn exact(node: &Node) -> bool {
    match &node.kind {
        Kind::Const(value) => microseconds(value),
        Kind::List(items) | Kind::Op(_, items) => items.iter().all(exact),
        Kind::Fact(_) | Kind::Now => true,
    }
}

/// Whether a constant holds a NUL character.
fn nul(value: &cel::Value) -> bool {
    match value {
        cel::Value::String(s) => s.contains('\0'),
        cel::Value::List(items) => items.iter().any(nul),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::catalog::tests::sample;
    use crate::{Cause, ExpressionError, Facts, PathError};

    fn check(root: &str, source: &str) -> Result<(), ExpressionError> {
        Facts::new(sample()).check(root, source)
    }

    /// The error's line, column and cause.
    fn refused(root: &str, source: &str) -> (usize, usize, Cause) {
        let err = check(root, source).unwrap_err();
        (
            err.position().line(),
            err.position().column(),
            err.cause().clone(),
        )
    }

    #[test]
    fn a_condition_over_the_facts_is_accepted() {
        for source in [
            "customer.district.name == 'North' && total > 100",
            "status in ['paid', 'shipped'] || total >= 2.5",
            "placed_at > now - duration('24h') && !customer.vip",
            "customer.birthday == null || customer.name.startsWith('A')",
            "size(customer.name) > 3 ? total > 1.0 : total < 1.0",
            "int(total) % 2 == 0 && string(customer_id) != ''",
        ] {
            assert_eq!(check("orders", source), Ok(()), "{source}");
        }
    }

    #[test]
    fn a_name_that_is_no_fact_is_refused_at_its_segment() {
        let (line, column, cause) = refused("orders", "total > 1 && customer.region.name == 'x'");
        assert_eq!((line, column), (1, 23));
        assert_eq!(
            cause,
            Cause::Path(PathError::Missing {
                path: "customer.region.name".into(),
                subject: "customers".into(),
                segment: "region".into(),
            })
        );
        let err = check("orders", "colour == 'red'").unwrap_err();
        assert_eq!(
            err.to_string(),
            "1:1: `colour`: `orders` has no field or relation `colour`"
        );
        assert!(matches!(
            refused("orders", "customer == null").2,
            Cause::Path(PathError::NotAField { .. })
        ));
        assert!(matches!(
            refused("orders", "total.amount > 1").2,
            Cause::Path(PathError::NotARelation { .. })
        ));
        assert!(matches!(
            check("payouts", "id > 1").unwrap_err().cause(),
            Cause::Path(PathError::UnknownSubject(s)) if s == "payouts"
        ));
    }

    #[test]
    fn a_list_or_a_field_no_condition_can_use_is_refused() {
        assert_eq!(
            refused("customers", "orders_by_customer.total > 1"),
            (
                1,
                1,
                Cause::Many {
                    path: "orders_by_customer.total".into(),
                    relation: "orders_by_customer".into(),
                }
            )
        );
        assert_eq!(
            refused("orders", "customer.notes == 'x'"),
            (
                1,
                10,
                Cause::Unusable {
                    path: "customer.notes".into(),
                    ty: "json".into(),
                }
            )
        );
        assert!(matches!(
            refused("customers", "tags == 'x'").2,
            Cause::Unusable { ty, .. } if ty == "text[]"
        ));
    }

    #[test]
    fn types_are_checked_and_the_error_names_the_operator() {
        let (line, column, cause) = refused("orders", "total + 1 > 2");
        assert_eq!((line, column), (1, 1));
        assert_eq!(
            cause,
            Cause::Types {
                operator: "+".into(),
                operands: vec!["double".into(), "int".into()],
            }
        );
        assert_eq!(
            check("orders", "customer.name < 3")
                .unwrap_err()
                .to_string(),
            "1:1: `<` does not take (string, int)"
        );
        assert!(matches!(
            refused("orders", "placed_at > 'yesterday'").2,
            Cause::Types { .. }
        ));
        assert!(matches!(
            refused("orders", "total").2,
            Cause::NotACondition(t) if t == "double"
        ));
        assert!(matches!(
            refused("orders", "total > 1 && 'yes'").2,
            Cause::NotACondition(t) if t == "string"
        ));
    }

    #[test]
    fn a_string_compared_with_an_enum_is_one_of_its_values() {
        assert_eq!(
            refused("orders", "status == 'payed'"),
            (
                1,
                11,
                Cause::NotAValue {
                    path: "status".into(),
                    value: "payed".into(),
                    values: vec!["open".into(), "paid".into(), "shipped".into()],
                }
            )
        );
        assert!(matches!(
            refused("orders", "status in ['paid', 'sent']").2,
            Cause::NotAValue { value, .. } if value == "sent"
        ));
    }

    #[test]
    fn the_position_is_a_line_and_a_column() {
        let (line, column, cause) = refused("orders", "total > 1 &&\n  customer.colour == 'red'");
        assert_eq!((line, column), (2, 12));
        assert!(
            matches!(cause, Cause::Path(PathError::Missing { segment, .. }) if segment == "colour")
        );
        let err = check("orders", "total >").unwrap_err();
        assert_eq!((err.position().line(), err.position().column()), (1, 8));
        assert_eq!(err.position().offset(), 7);
        assert!(matches!(err.cause(), Cause::Syntax(m) if m.contains("mismatched input")));
    }

    #[test]
    fn functions_macros_and_constructs_conditions_do_not_take_are_refused() {
        assert_eq!(
            refused("orders", "total > 1 && matches(customer.name, 'a.*')"),
            (1, 21, Cause::UnknownFunction("matches".into()))
        );
        assert!(matches!(
            refused("orders", "[1, 2].exists(x, x > total)").2,
            Cause::Unsupported(_)
        ));
        assert!(matches!(
            refused("orders", "has(customer.name)").2,
            Cause::Unsupported(_)
        ));
        assert!(matches!(
            refused("orders", "{'a': 1}.a == 1").2,
            Cause::Unsupported(_)
        ));
        assert!(matches!(
            refused("orders", "[1, 2][0] == 1").2,
            Cause::Unsupported(_)
        ));
    }

    #[test]
    fn each_condition_joined_by_and_is_its_text() {
        let facts = Facts::new(sample());
        let query = facts
            .query("orders")
            .unwrap()
            .filter("(total > 1.0 && customer.name == ')(') &&\n (status == 'paid' || total < 0.5)")
            .unwrap();
        assert_eq!(
            query.in_database(),
            [
                "total > 1.0",
                "customer.name == ')('",
                "(status == 'paid' || total < 0.5)"
            ]
        );
    }

    #[test]
    fn a_position_counts_characters() {
        let (line, column, _) =
            refused("orders", "customer.name == 'ñññ' && customer.colour == 'x'");
        assert_eq!((line, column), (1, 36));
        let facts = Facts::new(sample());
        let query = facts
            .query("customers")
            .unwrap()
            .filter("name == 'ñññññ' && vip")
            .unwrap();
        assert_eq!(query.in_database(), ["name == 'ñññññ'", "vip"]);
    }

    #[test]
    fn a_comparison_with_not_a_number_is_cels_alone() {
        let facts = Facts::new(sample());
        let query = facts
            .query("orders")
            .unwrap()
            .filter("total < double('NaN') && total in [1.0, double('NaN')] && total > 1.0")
            .unwrap();
        assert_eq!(query.in_database(), ["total > 1.0"]);
    }

    #[test]
    fn a_constant_finer_than_a_microsecond_is_cels_alone() {
        let facts = Facts::new(sample());
        let query = facts
            .query("orders")
            .unwrap()
            .filter(
                "placed_at >= timestamp('2026-12-01T00:00:00.0000005Z') && \
                 placed_at < now - duration('500ns') && \
                 placed_at in [timestamp('2026-12-01T00:00:00.000000001Z')] && \
                 placed_at < now - duration('1us') && \
                 placed_at > timestamp('2026-12-01T00:00:00.000001Z')",
            )
            .unwrap();
        assert_eq!(
            query.in_database(),
            [
                "placed_at < now - duration('1us')",
                "placed_at > timestamp('2026-12-01T00:00:00.000001Z')"
            ]
        );
    }

    #[test]
    fn a_string_with_a_nul_character_is_refused() {
        for source in [
            "customer.name == 'a\\x00'",
            "customer.name in ['b', 'a\\000']",
        ] {
            assert!(
                matches!(refused("orders", source).2, Cause::Invalid(_)),
                "{source}"
            );
        }
    }

    #[test]
    fn a_part_that_reads_no_fact_is_evaluated_when_checked() {
        assert!(matches!(
            refused("orders", "placed_at > now - duration('3x')").2,
            Cause::Invalid(_)
        ));
        assert!(matches!(
            refused("orders", "total > 1 / 0").2,
            Cause::Invalid(_)
        ));
    }
}
