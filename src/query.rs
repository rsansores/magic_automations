use crate::expr::{
    self, Cause, Conjunct, ExpressionError, FactUse, Kind, Node, Scope as Mode, UseKind,
};
use crate::facts::{Calculated, Registered, Resolved, Target};
use crate::keyed::{self, Keyed};
use crate::model::Field;
use crate::model::{FieldType, Relation, Subject};
use crate::sources::bound;
use crate::sql::{self, ident, table, Bind, Binds, FactSql, Render, Statement};
use crate::until::{self, Timing};
use crate::value::{clamped, from_micros, micros};
use crate::window::Time;
use crate::{
    window, Aggregation, Error, Facts, Formula, Function, KeyedType, PathError, Value, ValueType,
    Window,
};
use sqlx::postgres::PgRow;
use sqlx::{PgExecutor, Row as _};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::time::SystemTime;

/// The moment a query reads its facts at, and the time zone its windows
/// count calendar days in.
///
/// Nothing dated after the moment is read — an aggregation with a time
/// ([`Aggregation::by`]) leaves out the rows after it, a window ends there,
/// and `now` in a condition is it — so a query at a moment of the past
/// reads what was known then, as far as the rows say. A field, and an
/// aggregation with no time, read the rows as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    now: SystemTime,
    time_zone: String,
    /// Whether the time zone is an offset, `±hh:mm`.
    offset: bool,
}

/// A time zone [`At::in_time_zone`] refuses: an offset not in ISO 8601,
/// such as POSIX's `UTC-6`, whose sign is the other.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is no time zone: write a zone name (America/Mexico_City) or an ISO 8601 offset (-06, -0600, -06:00)")]
pub struct TimeZoneError(String);

/// A time zone as the statement binds it, and whether it is an offset.
pub(crate) fn time_zone(zone: &str) -> Result<(String, bool), TimeZoneError> {
    let error = || TimeZoneError(zone.to_owned());
    let digits = |s: &str| s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = zone.strip_prefix(['+', '-']) {
        if !rest.is_ascii() {
            return Err(error());
        }
        let (hours, minutes) = match rest.len() {
            2 => (rest, "00"),
            4 => rest.split_at(2),
            5 if rest.as_bytes()[2] == b':' => (&rest[..2], &rest[3..]),
            _ => return Err(error()),
        };
        if !digits(hours) || !digits(minutes) || hours > "15" || minutes > "59" {
            return Err(error());
        }
        return Ok((format!("{}{hours}:{minutes}", &zone[..1]), true));
    }
    let posix = zone.char_indices().any(|(i, c)| {
        matches!(c, '+' | '-') && zone[i + 1..].starts_with(|d: char| d.is_ascii_digit())
    });
    if zone.is_empty() || (posix && !zone.contains('/')) {
        return Err(error());
    }
    Ok((zone.to_owned(), false))
}

impl At {
    /// `now`, to the microsecond, its days counted in UTC.
    pub fn new(now: SystemTime) -> Self {
        At {
            now: from_micros(micros(now)),
            time_zone: "UTC".to_owned(),
            offset: false,
        }
    }

    /// The same moment, its days counted in `time_zone`: a zone name the
    /// database knows (`America/Mexico_City`, `Etc/GMT+6`), or an ISO 8601
    /// offset from UTC (`-06`, `-0600`, `-06:00`: behind it). A name the
    /// database does not know fails the query.
    ///
    /// # Errors
    ///
    /// [`TimeZoneError`] for an offset not in ISO 8601 — POSIX's `UTC-6`,
    /// which PostgreSQL reads as six hours ahead — or no zone at all.
    pub fn in_time_zone(mut self, time_zone: &str) -> Result<Self, TimeZoneError> {
        (self.time_zone, self.offset) = self::time_zone(time_zone)?;
        Ok(self)
    }

    /// The moment.
    pub fn now(&self) -> SystemTime {
        self.now
    }

    /// The moment, as CEL's `now`.
    fn cel_now(&self) -> cel::Value {
        cel::Value::Timestamp(clamped(self.now).fixed_offset())
    }

    /// The time zone: a name, or an offset written `±hh:mm`.
    pub fn time_zone(&self) -> &str {
        &self.time_zone
    }
}

/// Which rows of its subject a query reads.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Scope {
    /// Every row the role sees: a sweep.
    All,
    /// The rows of these primary keys, each its values in the key's order:
    /// the row an event is about, or the many a sweep found before. A value
    /// is cast to its column's type, and the column compared as it is, for
    /// its index: a moment that keys a timestamp without time zone names
    /// the row whose wall time is the moment's in UTC, whatever the zone of
    /// the read, and one that keys a date the day of the moment in UTC.
    Keys(Vec<Vec<Value>>),
}

impl Scope {
    /// The rows of these keys, of one column each.
    pub fn keys<I, V>(keys: I) -> Self
    where
        I: IntoIterator<Item = V>,
        V: Into<Value>,
    {
        Scope::Keys(keys.into_iter().map(|k| vec![k.into()]).collect())
    }
}

/// A row a query read: its key, its facts, and whether its condition holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    key: Vec<Value>,
    facts: BTreeMap<String, Value>,
    faults: BTreeMap<String, String>,
    verdict: Result<bool, String>,
    /// Until when [`Row::holds`] stands if no data changes, in microseconds
    /// from the Unix epoch.
    until: i64,
}

impl Row {
    /// Its primary key's values, in the key's order; none when the subject
    /// has no primary key the role can read.
    pub fn key(&self) -> &[Value] {
        &self.key
    }

    /// The facts the query selected and its condition reads, by path.
    pub fn facts(&self) -> &BTreeMap<String, Value> {
        &self.facts
    }

    /// The fact of `path`, if the query read it.
    pub fn fact(&self, path: &str) -> Option<&Value> {
        self.facts.get(path)
    }

    /// Whether the condition holds of it: the part the database computed
    /// held, or the row would not have been read, and the rest held too.
    /// A condition that has an error for the row — a null compared with
    /// `<` — does not hold.
    pub fn holds(&self) -> bool {
        self.verdict == Ok(true)
    }

    /// The error the condition has for the row, if any.
    pub fn error(&self) -> Option<&str> {
        self.verdict.as_ref().err().map(String::as_str)
    }

    /// Why the fact of `path` has no value, when it is a registered fact
    /// whose function returned a value of another type than its own: it
    /// reads as null, and a condition that reads it has this error.
    pub fn fault(&self, path: &str) -> Option<&str> {
        self.faults.get(path).map(String::as_str)
    }

    /// Until when what [`Row::holds`] says stands if no data changes: a
    /// moment after the one it was read at, perhaps early and never late.
    /// None when nothing but data changes it, and of a query that is not
    /// dated ([`Query::dated`]).
    pub(crate) fn until(&self) -> Option<SystemTime> {
        (self.until != until::NEVER).then(|| from_micros(self.until))
    }
}

/// A read of facts about rows of one subject, in one SQL statement: the
/// facts selected, those a condition reads, and the calculated ones among
/// them, each aggregation a grouped subquery of that statement — however
/// many rows it reads.
///
/// The part of the condition the database computes as CEL would — the
/// conditions it joins with `&&` that compare facts and constants — is the
/// statement's `WHERE`; the rest is evaluated in memory, for the rows that
/// statement returns ([`Query::in_database`], [`Query::in_memory`]).
#[derive(Debug, Clone)]
pub struct Query<'f> {
    pub(crate) facts: &'f Facts,
    pub(crate) root: &'f Subject,
    pub(crate) uses: Vec<FactUse>,
    /// The uses a row shows: the rest are a registered fact's inputs.
    shown: Vec<bool>,
    conjuncts: Vec<Conjunct>,
    /// The relation each subject's rows are read from instead of its table,
    /// by subject: a backtest's rows as they were.
    pub(crate) tables: BTreeMap<String, String>,
    /// Whether each row says until when its verdict stands.
    dated: bool,
}

impl Facts {
    /// A query of the facts of `root`'s rows, selecting none yet.
    ///
    /// # Errors
    ///
    /// [`PathError::UnknownSubject`] when no subject is so named.
    pub fn query(&self, root: &str) -> Result<Query<'_>, PathError> {
        let root = self
            .catalog()
            .subject(root)
            .ok_or_else(|| PathError::UnknownSubject(root.to_owned()))?;
        Ok(Query {
            facts: self,
            root,
            uses: Vec::new(),
            shown: Vec::new(),
            conjuncts: Vec::new(),
            tables: BTreeMap::new(),
            dated: false,
        })
    }

    /// Checks `condition`, a CEL condition about a row of `root`, against
    /// the facts: its syntax, every path, every operator's types, enum
    /// values, and constants. What a condition is checked by before it is
    /// saved.
    ///
    /// # Errors
    ///
    /// An [`ExpressionError`] naming the position and the cause.
    pub fn check(&self, root: &str, condition: &str) -> Result<(), ExpressionError> {
        self.query(root)
            .map_err(|e| ExpressionError::new(condition, 0, Cause::Path(e)))?
            .filter(condition)
            .map(|_| ())
    }
}

impl<'f> Query<'f> {
    /// The subject it reads rows of.
    pub fn root(&self) -> &'f Subject {
        self.root
    }

    fn add(&mut self, use_: FactUse, shown: bool) -> usize {
        if let Some(i) = self.uses.iter().position(|u| u.path == use_.path) {
            self.shown[i] |= shown;
            return i;
        }
        let kind = use_.kind;
        let path = use_.path.clone();
        self.uses.push(use_);
        self.shown.push(shown);
        let index = self.uses.len() - 1;
        if kind == UseKind::Registered {
            let names: Vec<&str> = path.split('.').collect();
            let (prefix, _) = names.split_at(names.len() - 1);
            let Ok(Resolved {
                target: Target::Registered(registered),
                ..
            }) = self.facts.resolve_fact(self.root, &names, false)
            else {
                unreachable!("a registered fact resolves")
            };
            for input in &registered.inputs {
                let mut names = prefix.to_vec();
                names.extend(input.split('.'));
                let input = self.resolve(&names).expect("an input resolves");
                self.add(input, false);
            }
        }
        index
    }

    fn resolve(&self, names: &[&str]) -> Result<FactUse, (usize, Cause)> {
        let resolved = self.facts.resolve_fact(self.root, names, false)?;
        let (ty, kind) = match resolved.target {
            Target::Field(f) | Target::Keyed(Keyed { field: f, .. }) => {
                (ValueType::of(f.ty()).expect("usable"), UseKind::Field)
            }
            Target::Calculated(c) => (c.ty, UseKind::Calculated),
            Target::Registered(r) => (r.ty, UseKind::Registered),
        };
        Ok(FactUse {
            path: names.join("."),
            ty,
            kind,
        })
    }

    /// Selects the fact of `path`, from the subject: a field, through
    /// many-to-one relations, or a defined fact.
    ///
    /// # Errors
    ///
    /// An [`ExpressionError`] naming the segment of the path refused.
    pub fn select(mut self, path: &str) -> Result<Self, ExpressionError> {
        let names: Vec<&str> = path.split('.').collect();
        if names.iter().any(|n| n.is_empty()) {
            return Err(ExpressionError::new(
                path,
                0,
                Cause::Path(PathError::Empty {
                    path: path.to_owned(),
                }),
            ));
        }
        let use_ = self.resolve(&names).map_err(|(i, cause)| {
            let offset = names[..i].iter().map(|n| n.chars().count() + 1).sum();
            ExpressionError::new(path, offset, cause)
        })?;
        self.add(use_, true);
        Ok(self)
    }

    /// Reads only the rows `condition` holds of: a CEL condition about a
    /// row of the subject, checked against the facts. Called again, the
    /// conditions are joined with `&&`.
    ///
    /// # Errors
    ///
    /// An [`ExpressionError`] naming the position and the cause.
    pub fn filter(mut self, condition: &str) -> Result<Self, ExpressionError> {
        let checked = expr::check(self.facts, self.root, Mode::Condition, condition)?;
        let map: Vec<usize> = checked
            .facts
            .into_iter()
            .map(|u| self.add(u, true))
            .collect();
        for mut conjunct in checked.conjuncts {
            remap(&mut conjunct.node, &map);
            self.conjuncts.push(conjunct);
        }
        Ok(self)
    }

    /// The conditions joined by `&&` the database computes, as written.
    pub fn in_database(&self) -> Vec<&str> {
        self.conjuncts
            .iter()
            .filter(|c| c.node.sql)
            .map(|c| c.text.as_str())
            .collect()
    }

    /// The conditions joined by `&&` evaluated in memory, as written.
    pub fn in_memory(&self) -> Vec<&str> {
        self.conjuncts
            .iter()
            .filter(|c| !c.node.sql)
            .map(|c| c.text.as_str())
            .collect()
    }

    /// The statement it runs for the rows of `scope` at `at`.
    ///
    /// # Errors
    ///
    /// [`Error::NoPrimaryKey`] and [`Error::KeyLength`], for keys the
    /// subject cannot be read by.
    pub fn statement(&self, scope: &Scope, at: &At) -> Result<Statement, Error> {
        Writer::new(self, at).statement(scope)
    }

    /// The query, its whole condition evaluated in memory: it reads every
    /// row of its scope the role sees, and [`Row::holds`] says which the
    /// condition holds of — so that a key it returns no row of is one the
    /// role cannot read, or that is gone. A condition the database would
    /// have computed decides as it would there: one it cannot evaluate (a
    /// null compared) does not hold, with no error.
    pub(crate) fn unfiltered(mut self) -> Self {
        for conjunct in &mut self.conjuncts {
            conjunct.error_does_not_hold = conjunct.node.sql;
            conjunct.node.sql = false;
        }
        self
    }

    /// The query, reading the rows of the subjects of `tables` from the SQL
    /// relation each maps to, which has its table's columns, rather than
    /// from the table.
    pub(crate) fn reading(mut self, tables: BTreeMap<String, String>) -> Self {
        self.tables = tables;
        self
    }

    /// The query, each of its rows saying until when its verdict stands if
    /// no data changes ([`Row::until`]). What the database filters out is
    /// not read, and says nothing: for the rows the condition does not hold
    /// of too, ask it of an [`unfiltered`](Query::unfiltered) one.
    pub(crate) fn dated(mut self) -> Self {
        self.dated = true;
        self
    }

    /// How its condition depends on time, its days counted in `time_zone`
    /// ([`At::in_time_zone`]): whether data alone changes it, each row can
    /// say when to read it again ([`Query::dated`]), or nobody can.
    pub(crate) fn timing(&self, time_zone: &str) -> Timing {
        // A local clock set back says a time twice, and goes back: a row of
        // such a time leaves a window, comes back and leaves again.
        let steady =
            time_zone == "UTC" || self::time_zone(time_zone).is_ok_and(|(_, offset)| offset);
        let mut dated = false;
        for conjunct in &self.conjuncts {
            if !until::known(conjunct) {
                return Timing::Unknown(format!(
                    "`{}` reads `now` other than in comparing moments, or the time between two",
                    conjunct.text
                ));
            }
            dated |= conjunct.node.now;
        }
        for i in self.decides() {
            let path = &self.uses[i].path;
            let names: Vec<&str> = path.split('.').collect();
            let resolved = self
                .facts
                .resolve_fact(self.root, &names, false)
                .expect("a use resolves");
            let Target::Calculated(calculated) = resolved.target else {
                continue;
            };
            let aggregations = calculated.formula.aggregations();
            for (aggregation, filter) in aggregations.iter().zip(&calculated.filters) {
                if filter
                    .iter()
                    .any(|f| f.conjuncts.iter().any(|c| c.node.now))
                {
                    return Timing::Unknown(format!("`{path}` keeps its rows by `now`"));
                }
                let Some(time) = aggregation.time() else {
                    continue;
                };
                dated = true;
                let list = self
                    .facts
                    .catalog()
                    .walk(resolved.subject.name(), aggregation.list())
                    .expect("a checked list");
                let names: Vec<&str> = time.split('.').collect();
                let naive = self
                    .facts
                    .resolve_fact(list.subject(), &names, true)
                    .expect("a checked fact")
                    .target
                    .field()
                    .is_some_and(|f| f.naive);
                let weekdays = matches!(aggregation.window(), Some(Window::SameWeekday(_)));
                if naive && !steady && !weekdays {
                    return Timing::Unknown(format!(
                        "`{path}` goes by `{time}`, a time of `{time_zone}` that does not say which when its clock is set back"
                    ));
                }
            }
        }
        if dated {
            Timing::Dated
        } else {
            Timing::Still
        }
    }

    /// The uses its condition reads, and the inputs of the registered ones.
    fn decides(&self) -> BTreeSet<usize> {
        let mut found: BTreeSet<usize> =
            self.conjuncts.iter().flat_map(|c| reads(&c.node)).collect();
        let inputs: Vec<usize> = found
            .iter()
            .filter(|&&i| self.uses[i].kind == UseKind::Registered)
            .flat_map(|&i| self.registered(i).1)
            .collect();
        found.extend(inputs);
        found
    }

    /// Reads the rows of `scope` at `at`, in one statement, and evaluates
    /// in memory what of the condition the database did not: a row the
    /// database part does not hold of is not read, so every row returned
    /// holds unless [`Row::holds`] says otherwise. Rows come in key order.
    ///
    /// Run it in a transaction as the automations' role, so that
    /// row-level security decides which rows it reads. The role is not
    /// checked here: on an executor that is a superuser or has `BYPASSRLS`,
    /// it reads every row.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when the database refuses the statement — a time
    /// zone it does not know, a key not of its column's type — and the
    /// errors of [`Query::statement`].
    pub async fn fetch<'c, E>(&self, executor: E, scope: &Scope, at: &At) -> Result<Vec<Row>, Error>
    where
        E: PgExecutor<'c>,
    {
        let statement = self.statement(scope, at)?;
        let rows = sqlx::query_with(statement.sql(), statement.arguments()?)
            .fetch_all(executor)
            .await?;
        let mut context = cel::Context::default();
        context.add_variable_from_value("now", at.cel_now());
        let now = micros(at.now);
        rows.iter()
            .map(|row| self.row(row, &statement, &context, now))
            .collect::<Result<_, sqlx::Error>>()
            .map_err(Error::from)
    }

    /// Runs PostgreSQL's `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` over the
    /// statement this query runs for `scope` at `at`, and returns the raw
    /// JSON plan array PostgreSQL produces.
    ///
    /// Run it inside a read-only transaction (`SET TRANSACTION READ ONLY`) as
    /// the automations' role, rolled back after, with a `statement_timeout`
    /// guarding against expensive plans. The role is not checked here: on an
    /// executor that is a superuser or has `BYPASSRLS`, the plan reflects
    /// every row.
    ///
    /// # Errors
    ///
    /// [`Error::Database`] when the database refuses or cancels the
    /// statement — a `statement_timeout`, a time zone it does not know, a key
    /// not of its column's type — and the errors of [`Query::statement`].
    pub async fn explain<'c, E>(
        &self,
        executor: E,
        scope: &Scope,
        at: &At,
    ) -> Result<serde_json::Value, Error>
    where
        E: PgExecutor<'c>,
    {
        let statement = self.statement(scope, at)?;
        let sql = format!(
            "EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {}",
            statement.sql()
        );
        let plan: serde_json::Value = sqlx::query_scalar_with(&sql, statement.arguments()?)
            .persistent(false)
            .fetch_one(executor)
            .await?;
        Ok(plan)
    }

    fn row(
        &self,
        row: &PgRow,
        statement: &Statement,
        context: &cel::Context,
        now: i64,
    ) -> Result<Row, sqlx::Error> {
        let keys = self.key_types().len();
        let mut values = Vec::with_capacity(self.uses.len());
        let mut column = keys;
        for use_ in &self.uses {
            if use_.kind == UseKind::Registered {
                values.push(Value::Null);
            } else {
                values.push(decode(row, column, use_.ty)?);
                column += 1;
            }
        }
        let key = (0..keys)
            .map(|i| decode(row, i, statement.columns[i]))
            .collect::<Result<_, _>>()?;
        if !self.dated {
            return Ok(self.evaluate(key, values, context));
        }
        let mut facts = vec![until::NEVER; self.uses.len()];
        for (i, &use_) in statement.dated.iter().enumerate() {
            let moment: Option<i64> = row.try_get(column + i)?;
            facts[use_] = moment.unwrap_or(until::NEVER);
        }
        Ok(self.judge(key, values, context, Some(Stands { facts, now })))
    }

    /// The row of `key` whose facts read `values`, the registered ones
    /// null: those computed, and the conditions left to memory evaluated.
    fn evaluate(&self, key: Vec<Value>, values: Vec<Value>, context: &cel::Context) -> Row {
        self.judge(key, values, context, None)
    }

    /// The same, and until when its verdict stands, when `stands` is given.
    fn judge(
        &self,
        key: Vec<Value>,
        mut values: Vec<Value>,
        context: &cel::Context,
        mut stands: Option<Stands>,
    ) -> Row {
        let mut errors: Vec<Option<String>> = vec![None; self.uses.len()];
        for (i, use_) in self.uses.iter().enumerate() {
            if use_.kind != UseKind::Registered {
                continue;
            }
            let (registered, inputs) = self.registered(i);
            let args: Vec<Value> = inputs.iter().map(|&j| values[j].clone()).collect();
            let value = (registered.function)(&args);
            if let Some(stands) = &mut stands {
                // A pure function of its inputs.
                let inputs = inputs.iter().map(|&j| stands.facts[j]);
                stands.facts[i] = inputs.min().unwrap_or(until::NEVER);
            }
            match value.ty() {
                Some(ty) if ty != registered.ty => {
                    errors[i] = Some(format!(
                        "`{}` is a {}, and its function returned a {ty}",
                        use_.path, registered.ty
                    ));
                    values[i] = Value::Null;
                }
                _ => values[i] = value,
            }
        }

        let mut scope = context.new_inner_scope();
        for (name, value) in tree(&self.uses, &values) {
            scope.add_variable_from_value(name, value);
        }
        let judged = |c: &Conjunct| {
            let result = match reads(&c.node).iter().find_map(|&i| errors[i].clone()) {
                Some(error) => Err(error),
                None => expr::evaluate(&c.expr, &scope).map_err(|e| e.to_string()),
            };
            match result {
                Ok(cel::Value::Bool(_)) => result,
                _ if c.error_does_not_hold => Ok(cel::Value::Bool(false)),
                result => result,
            }
        };
        let in_memory = self.conjuncts.iter().filter(|c| !c.node.sql);
        let (verdict, until) = match &stands {
            None => (verdict_of(in_memory.map(judged)), until::NEVER),
            Some(stands) => {
                // All of them, for each has its date: one the database
                // computed holds, or the row would not have been read.
                let results: Vec<_> = self
                    .conjuncts
                    .iter()
                    .map(|c| {
                        if c.node.sql {
                            Ok(cel::Value::Bool(true))
                        } else {
                            judged(c)
                        }
                    })
                    .collect();
                let until = self.until(&values, stands, &results);
                (verdict_of(results.into_iter()), until)
            }
        };

        let faults = self
            .uses
            .iter()
            .zip(errors)
            .zip(&self.shown)
            .filter_map(|((u, e), shown)| Some((u.path.clone(), e.filter(|_| *shown)?)))
            .collect();
        let facts = self
            .uses
            .iter()
            .zip(values)
            .zip(&self.shown)
            .filter(|(_, shown)| **shown)
            .map(|((u, v), _)| (u.path.clone(), v))
            .collect();
        Row {
            key,
            facts,
            faults,
            verdict,
            until,
        }
    }

    /// Until when a row of `values`, each of whose conditions came to its
    /// one of `results`, goes on holding, or not: while all hold, the first
    /// that may turn ends it; while some do not, the last of those to turn.
    fn until(
        &self,
        values: &[Value],
        stands: &Stands,
        results: &[Result<cel::Value, String>],
    ) -> i64 {
        let (mut holding, mut refusing) = (until::NEVER, None::<i64>);
        for (conjunct, result) in self.conjuncts.iter().zip(results) {
            let until = until::until(conjunct, values, &stands.facts, stands.now);
            if matches!(result, Ok(cel::Value::Bool(true))) {
                holding = holding.min(until);
            } else {
                refusing = refusing.max(Some(until));
            }
        }
        refusing
            .unwrap_or(holding)
            .max(stands.now.saturating_add(1))
    }

    /// The registered fact of use `i`, and the uses of its inputs.
    fn registered(&self, i: usize) -> (&'f Registered, Vec<usize>) {
        let names: Vec<&str> = self.uses[i].path.split('.').collect();
        let Ok(Resolved {
            target: Target::Registered(registered),
            ..
        }) = self.facts.resolve_fact(self.root, &names, false)
        else {
            unreachable!("a registered fact resolves")
        };
        let prefix = &names[..names.len() - 1];
        let inputs = registered
            .inputs
            .iter()
            .map(|input| {
                let mut path = prefix.join(".");
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(input);
                self.uses
                    .iter()
                    .position(|u| u.path == path)
                    .expect("an input is read")
            })
            .collect();
        (registered, inputs)
    }

    /// The value of each column of the primary key, in the key's order, as
    /// it is read whatever the zone: `column` is the SQL of the column of a
    /// name.
    pub(crate) fn key_columns(&self, column: impl Fn(&str) -> String) -> Vec<String> {
        self.root
            .primary_key()
            .unwrap_or_default()
            .iter()
            .map(|c| {
                let column = column(c);
                let field = self.root.field(c).expect("a key column");
                match field.ty() {
                    FieldType::Decimal => format!("{column}::text"),
                    _ => read_as(&column, field, "'UTC'"),
                }
            })
            .collect()
    }

    /// The keys a statement of [`Query::keys_of_links`] or
    /// [`Query::keys_after`] answers, as [`Row::key`] has them.
    pub(crate) fn keys(&self, rows: &[PgRow]) -> Result<Vec<Vec<Value>>, Error> {
        let types = self.key_types();
        rows.iter()
            .map(|row| {
                types
                    .iter()
                    .enumerate()
                    .map(|(i, ty)| decode(row, i, *ty))
                    .collect::<Result<Vec<Value>, _>>()
            })
            .collect::<Result<_, sqlx::Error>>()
            .map_err(Error::from)
    }

    /// The types of the primary key's columns.
    pub(crate) fn key_types(&self) -> Vec<ValueType> {
        self.root
            .primary_key()
            .unwrap_or_default()
            .iter()
            .map(|c| match self.root.field(c).expect("a key column").ty() {
                FieldType::Decimal => ValueType::String,
                ty => ValueType::of(ty).unwrap_or(ValueType::String),
            })
            .collect()
    }
}

/// Until when the facts of a row stand, read at a moment.
struct Stands {
    /// Each use's, in microseconds from the Unix epoch.
    facts: Vec<i64>,
    /// The moment.
    now: i64,
}

/// The verdict of the conditions evaluated in memory, as CEL's `&&` has
/// it: false when one is false, an error when one is and none is false.
fn verdict_of(results: impl Iterator<Item = Result<cel::Value, String>>) -> Result<bool, String> {
    let mut error = None;
    for result in results {
        match result {
            Ok(cel::Value::Bool(false)) => return Ok(false),
            Ok(cel::Value::Bool(true)) => {}
            Ok(other) => {
                error
                    .get_or_insert_with(|| format!("a condition is a bool, and this is {other:?}"));
            }
            Err(e) => {
                error.get_or_insert(e);
            }
        }
    }
    error.map_or(Ok(true), Err)
}

/// The facts as CEL variables: each path's first name, a map down to its
/// value.
fn tree(uses: &[FactUse], values: &[Value]) -> Vec<(String, cel::Value)> {
    #[derive(Default)]
    struct Branch {
        value: Option<cel::Value>,
        children: BTreeMap<String, Branch>,
    }
    fn into_cel(branch: Branch) -> cel::Value {
        if let Some(value) = branch.value {
            return value;
        }
        let map: HashMap<cel::objects::Key, cel::Value> = branch
            .children
            .into_iter()
            .map(|(k, b)| (cel::objects::Key::String(Arc::new(k)), into_cel(b)))
            .collect();
        cel::Value::Map(cel::objects::Map { map: Arc::new(map) })
    }
    let mut top = Branch::default();
    for (u, v) in uses.iter().zip(values) {
        let mut at = &mut top;
        for name in u.path.split('.') {
            at = at.children.entry(name.to_owned()).or_default();
        }
        at.value = Some(v.to_cel());
    }
    top.children
        .into_iter()
        .map(|(k, b)| (k, into_cel(b)))
        .collect()
}

fn decode(row: &PgRow, i: usize, ty: ValueType) -> Result<Value, sqlx::Error> {
    Ok(match ty {
        ValueType::Bool => row.try_get::<Option<bool>, _>(i)?.map(Value::Bool),
        ValueType::Int => row.try_get::<Option<i64>, _>(i)?.map(Value::Int),
        ValueType::Double => row.try_get::<Option<f64>, _>(i)?.map(Value::Double),
        ValueType::String => row.try_get::<Option<String>, _>(i)?.map(Value::String),
        ValueType::Timestamp => row
            .try_get::<Option<i64>, _>(i)?
            .map(|t| Value::Timestamp(from_micros(t))),
    }
    .unwrap_or(Value::Null))
}

/// Points a checked node's facts at the query's uses.
fn remap(node: &mut Node, map: &[usize]) {
    match &mut node.kind {
        Kind::Fact(i) => *i = map[*i],
        Kind::List(items) | Kind::Op(_, items) => items.iter_mut().for_each(|n| remap(n, map)),
        Kind::Now | Kind::Const(_) => {}
    }
}

/// The many-to-one joins from one row, made as paths need them.
struct Joins<'a> {
    catalog: &'a crate::Catalog,
    tables: &'a BTreeMap<String, String>,
    from: String,
    prefix: String,
    made: Vec<(Vec<&'a str>, String)>,
    text: String,
}

impl<'a> Joins<'a> {
    fn new(
        catalog: &'a crate::Catalog,
        tables: &'a BTreeMap<String, String>,
        from: &str,
        prefix: &str,
    ) -> Self {
        Joins {
            catalog,
            tables,
            from: from.to_owned(),
            prefix: prefix.to_owned(),
            made: Vec::new(),
            text: String::new(),
        }
    }

    /// The alias of the row `hops` reach, joined if it was not.
    fn alias(&mut self, hops: &[&'a Relation]) -> String {
        let mut at = self.from.clone();
        let mut path = Vec::with_capacity(hops.len());
        for relation in hops {
            path.push(relation.name());
            if let Some((_, alias)) = self.made.iter().find(|(p, _)| *p == path) {
                at = alias.clone();
                continue;
            }
            let alias = ident(&format!("{}{}", self.prefix, self.made.len()));
            let target = self
                .catalog
                .subject(relation.target())
                .expect("a relation leads to a subject");
            self.text.push_str(&format!(
                " LEFT JOIN {} {alias} ON {}",
                source(self.tables, target),
                on(&alias, relation.target_columns(), &at, relation.columns())
            ));
            self.made.push((path.clone(), alias.clone()));
            at = alias;
        }
        at
    }
}

/// Where the rows of `subject` are read from: its table, or the relation
/// that stands for it.
pub(crate) fn source(tables: &BTreeMap<String, String>, subject: &Subject) -> String {
    match tables.get(subject.name()) {
        Some(sql) => format!("({sql})"),
        None => table(subject),
    }
}

/// `a.x = b.y AND …`, column by column.
fn on(a: &str, a_columns: &[String], b: &str, b_columns: &[String]) -> String {
    a_columns
        .iter()
        .zip(b_columns)
        .map(|(x, y)| format!("{a}.{} = {b}.{}", ident(x), ident(y)))
        .collect::<Vec<_>>()
        .join(" AND ")
}

/// `column`, a `field`, as its [`ValueType`] reads it: a decimal NaN is
/// null, a timestamp without time zone is a time in `zone`, a date a
/// timestamp at midnight UTC, and a field of no such type text.
fn read_as(column: &str, field: &Field, zone: &str) -> String {
    match field.ty() {
        FieldType::Integer => format!("{column}::int8"),
        FieldType::Decimal => format!("NULLIF({column}::float8, 'NaN'::float8)"),
        FieldType::Boolean => column.to_owned(),
        FieldType::Timestamp if field.naive => format!("({column} AT TIME ZONE {zone})"),
        FieldType::Timestamp => format!("{column}::timestamptz"),
        FieldType::Date => format!("({column}::timestamp AT TIME ZONE 'UTC')"),
        _ => format!("{column}::text"),
    }
}

/// A fact's SQL, in each part of the statement.
#[derive(Debug, Clone)]
enum Plan {
    /// A field: its SQL over the root's joins, and its column of `base`.
    Field { base: FactSql, column: String },
    /// A calculated fact: its expression over `base` and the aggregations.
    Calculated(String),
    /// A registered fact, computed in memory.
    Registered,
}

/// Of how many keys a read is, at most, for what it reads to be looked up
/// by the list of them: one the database goes through whole for each row it
/// has no index to find by.
const FEW: usize = 1000;

/// The statement being written.
struct Writer<'q, 'f> {
    query: &'q Query<'f>,
    at: &'q At,
    binds: Binds,
    now: Option<String>,
    zone: Option<String>,
    /// Whether it reads the rows of given keys alone, [`FEW`] at most.
    few: bool,
    ctes: Vec<String>,
    aggregation_joins: String,
    anchors: Vec<String>,
    /// The keyed values read so far: each subquery's aliases are its own.
    keyed: usize,
    /// The aggregations written so far: the same.
    aggregations: usize,
    /// Whether the aggregations being written say until when they stand too.
    dating: bool,
    /// What those of the fact being written say it by.
    dates: Vec<String>,
}

impl<'q, 'f> Writer<'q, 'f> {
    fn new(query: &'q Query<'f>, at: &'q At) -> Self {
        Writer {
            query,
            at,
            binds: Binds::default(),
            now: None,
            zone: None,
            few: false,
            ctes: Vec::new(),
            aggregation_joins: String::new(),
            anchors: Vec::new(),
            keyed: 0,
            aggregations: 0,
            dating: false,
            dates: Vec::new(),
        }
    }

    fn now(&mut self) -> String {
        if self.now.is_none() {
            self.now = Some(self.binds.bind(Bind::Timestamp(clamped(self.at.now))));
        }
        self.now.clone().expect("bound")
    }

    /// The time zone's parameter. An ISO offset is an interval: as text,
    /// PostgreSQL would read it as a POSIX zone, whose sign is the other.
    fn zone(&mut self) -> String {
        if self.zone.is_none() {
            let mut parameter = self.binds.bind(Bind::Text(self.at.time_zone.clone()));
            if self.at.offset {
                parameter.push_str("::interval");
            }
            self.zone = Some(parameter);
        }
        self.zone.clone().expect("bound")
    }

    /// A field of the row `alias`, as its [`ValueType`] reads it
    /// ([`read_as`]), the time zone the read's.
    fn field(&mut self, alias: &str, field: &Field) -> FactSql {
        let column = format!("{alias}.{}", ident(field.name()));
        // Bound only by a field that reads it.
        let zone = match field.ty() {
            FieldType::Timestamp if field.naive => self.zone(),
            _ => String::new(),
        };
        FactSql {
            value: read_as(&column, field, &zone),
            column: field.plain.then_some(column),
        }
    }

    /// A keyed value of the row `alias`, a `subject`: the value of the row
    /// of its list that has its key, read as its type, in a subquery of its
    /// own — so a condition over it is one the database computes.
    fn keyed(&mut self, alias: &str, subject: &Subject, keyed: &Keyed) -> FactSql {
        let catalog = self.query.facts.catalog();
        let n = self.keyed;
        self.keyed += 1;
        let walk = catalog
            .walk(subject.name(), &keyed.value.list)
            .expect("a checked list");
        let mut from = String::new();
        let mut previous = String::new();
        let mut join = String::new();
        for (i, relation) in walk.hops().iter().enumerate() {
            let target = catalog.subject(relation.target()).expect("a subject");
            let h = ident(&format!("v{n}h{i}"));
            if i == 0 {
                from = format!("{} {h}", source(&self.query.tables, target));
                join = on(&h, relation.target_columns(), alias, relation.columns());
            } else {
                from.push_str(&format!(
                    " JOIN {} {h} ON {}",
                    source(&self.query.tables, target),
                    on(&h, relation.target_columns(), &previous, relation.columns())
                ));
            }
            previous = h;
        }
        let key = self.binds.bind(Bind::Text(keyed.value.key.clone()));
        let key = keyed::key_sql(
            &format!("{previous}.{}", ident(&keyed.value.key_column)),
            &keyed.key_type,
            &key,
        );
        let text = format!("{previous}.{}", ident(&keyed.value.value_column));
        let order: Vec<String> = walk
            .subject()
            .primary_key()
            .unwrap_or_default()
            .iter()
            .map(|c| format!("{previous}.{} DESC", ident(c)))
            .collect();
        let order = if order.is_empty() {
            String::new()
        } else {
            format!(" ORDER BY {}", order.join(", "))
        };
        if keyed.value.ty == KeyedType::Present {
            return FactSql::value(format!(
                "EXISTS (SELECT FROM {from} WHERE {join} AND {key} AND {text} IS NOT NULL)"
            ));
        }
        let ty = keyed.field.ty();
        let read = ident(&format!("v{n}"));
        let t = format!("{read}.\"t\"");
        let (value, row) = if keyed.value.native {
            (t, keyed::native(ty, &text))
        } else {
            (keyed::cast(ty, &t), keyed::stored(ty, &text))
        };
        FactSql::value(format!(
            "(SELECT {value} FROM (SELECT {row} AS \"t\" FROM {from} WHERE {join} AND {key}{order} LIMIT 1) {read})"
        ))
    }

    /// The SQL of a field or a keyed value of the row `alias`, a `subject`.
    fn read(&mut self, alias: &str, subject: &Subject, target: Target<'_>) -> FactSql {
        match target {
            Target::Field(field) => self.field(alias, field),
            Target::Keyed(keyed) => self.keyed(alias, subject, keyed),
            Target::Calculated(_) | Target::Registered(_) => {
                unreachable!("the database reads fields and keyed values")
            }
        }
    }

    fn statement(mut self, scope: &Scope) -> Result<Statement, Error> {
        let query = self.query;
        self.few = matches!(scope, Scope::Keys(keys) if keys.len() <= FEW);
        let catalog = query.facts.catalog();
        let mut context = cel::Context::default();
        context.add_variable_from_value("now", self.at.cel_now());

        let mut joins = Joins::new(catalog, &query.tables, "\"r\"", "j");
        let key_types = query.key_types();
        let mut base_columns = Vec::new();
        let keys = query.key_columns(|c| format!("\"r\".{}", ident(c)));
        let primary = query.root.primary_key().unwrap_or_default();
        for (i, (c, value)) in primary.iter().zip(keys).enumerate() {
            base_columns.push(format!("{value} AS \"k{i}\""));
            base_columns.push(format!("\"r\".{} AS \"o{i}\"", ident(c)));
        }
        let mut columns: Vec<ValueType> = key_types.clone();
        let read = |sql: String, ty: ValueType| match ty {
            ValueType::Timestamp => sql::micros(&sql),
            _ => sql,
        };
        let mut select: Vec<String> = key_types
            .iter()
            .enumerate()
            .map(|(i, ty)| read(format!("\"b\".\"k{i}\""), *ty))
            .collect();

        let decides = if query.dated {
            query.decides()
        } else {
            BTreeSet::new()
        };
        let mut dates: Vec<(usize, Vec<String>)> = Vec::new();
        let mut plans = Vec::with_capacity(query.uses.len());
        for (i, use_) in query.uses.iter().enumerate() {
            let names: Vec<&str> = use_.path.split('.').collect();
            let resolved = query
                .facts
                .resolve_fact(query.root, &names, false)
                .expect("a use resolves");
            let plan = match resolved.target {
                Target::Field(_) | Target::Keyed(_) => {
                    let alias = joins.alias(&resolved.hops);
                    let base = self.read(&alias, resolved.subject, resolved.target);
                    base_columns.push(format!("{} AS \"f{i}\"", base.value));
                    Plan::Field {
                        base,
                        column: format!("\"b\".\"f{i}\""),
                    }
                }
                Target::Calculated(calculated) => {
                    let alias = joins.alias(&resolved.hops);
                    self.dating = decides.contains(&i);
                    let sql = self.calculated(&alias, resolved.subject, calculated, &context);
                    if !self.dates.is_empty() {
                        dates.push((i, std::mem::take(&mut self.dates)));
                    }
                    Plan::Calculated(sql)
                }
                Target::Registered(_) => Plan::Registered,
            };
            match &plan {
                Plan::Field { column: sql, .. } | Plan::Calculated(sql) => {
                    select.push(read(sql.clone(), use_.ty));
                    columns.push(use_.ty);
                }
                Plan::Registered => {}
            }
            plans.push(plan);
        }
        // After every fact, until when the calculated ones stand.
        let mut dated = Vec::with_capacity(dates.len());
        for (i, moments) in dates {
            select.push(sql::micros(&format!("LEAST({})", moments.join(", "))));
            columns.push(ValueType::Timestamp);
            dated.push(i);
        }
        base_columns.extend(self.anchors.iter().cloned());
        if base_columns.is_empty() {
            base_columns.push("NULL AS \"none\"".to_owned());
        }

        let mut base_where = vec![self.scope(scope)?];
        let mut final_where = Vec::new();
        for conjunct in query.conjuncts.iter().filter(|c| c.node.sql) {
            let fields_only = reads(&conjunct.node)
                .iter()
                .all(|&i| matches!(plans[i], Plan::Field { .. }));
            let facts = |i: usize| match &plans[i] {
                Plan::Field { base, column } => {
                    if fields_only {
                        base.clone()
                    } else {
                        FactSql::value(column.clone())
                    }
                }
                Plan::Calculated(sql) => FactSql::value(sql.clone()),
                Plan::Registered => unreachable!("a registered fact is computed in memory"),
            };
            let sql = Render {
                binds: &mut self.binds,
                facts: &facts,
                context: &context,
            }
            .node(&conjunct.node);
            if fields_only {
                base_where.push(sql);
            } else {
                final_where.push(sql);
            }
        }

        let mut sql = format!(
            "WITH \"base\" AS (SELECT {} FROM {} \"r\"{} WHERE {})",
            base_columns.join(", "),
            source(&query.tables, query.root),
            joins.text,
            and(&base_where),
        );
        for cte in &self.ctes {
            sql.push_str(", ");
            sql.push_str(cte);
        }
        let order: Vec<String> = (0..key_types.len())
            .map(|i| format!("\"b\".\"o{i}\""))
            .collect();
        sql.push_str(&format!(
            " SELECT {} FROM \"base\" \"b\"{} WHERE {}",
            if select.is_empty() {
                "NULL".to_owned()
            } else {
                select.join(", ")
            },
            self.aggregation_joins,
            and(&final_where),
        ));
        if !order.is_empty() {
            sql.push_str(&format!(" ORDER BY {}", order.join(", ")));
        }
        Ok(Statement {
            sql,
            binds: self.binds.binds,
            columns,
            dated,
        })
    }

    /// The scope's condition on the root.
    fn scope(&mut self, scope: &Scope) -> Result<String, Error> {
        let Scope::Keys(keys) = scope else {
            return Ok("true".to_owned());
        };
        let root = self.query.root;
        let primary = root
            .primary_key()
            .ok_or_else(|| Error::NoPrimaryKey(root.name().to_owned()))?;
        if let Some(key) = keys.iter().find(|k| k.len() != primary.len()) {
            return Err(Error::KeyLength {
                subject: root.name().to_owned(),
                expected: primary.len(),
                got: key.len(),
            });
        }
        let mut columns = Vec::with_capacity(primary.len());
        let mut arrays = Vec::with_capacity(primary.len());
        let mut conditions = Vec::new();
        for (i, name) in primary.iter().enumerate() {
            let field = root.field(name).expect("a key column");
            if matches!(field.ty(), FieldType::Timestamp | FieldType::Date) {
                // A moment is bound in microseconds, as it is read: no text
                // of it is one PostgreSQL might not read back.
                let values: Vec<Option<i64>> =
                    keys.iter().map(|k| k[i].moment().map(micros)).collect();
                let least = values.iter().flatten().min().copied();
                let most = values.iter().flatten().max().copied();
                // The column bare, an index's, and the moments turned into
                // its type.
                let moments = sql::moments(&self.binds.bind(Bind::Micros(values)));
                let column = format!("\"r\".{}", ident(name));
                if primary.len() > 1 {
                    // What the parts of a table kept by time are left out by.
                    for (compared, end) in [(">=", least), ("<=", most)] {
                        let Some(end) = end else { continue };
                        let end = Value::Timestamp(from_micros(end));
                        let end = bound(&mut self.binds, &end, Some(field), "timestamptz");
                        conditions.push(format!("{column} {compared} {end}"));
                    }
                }
                columns.push(column);
                arrays.push(match field.ty() {
                    FieldType::Date => format!(
                        "ARRAY(SELECT (m AT TIME ZONE 'UTC')::date FROM unnest({moments}) WITH ORDINALITY u(m, o) ORDER BY o)"
                    ),
                    _ if field.naive => format!(
                        "ARRAY(SELECT m AT TIME ZONE 'UTC' FROM unnest({moments}) WITH ORDINALITY u(m, o) ORDER BY o)"
                    ),
                    _ => moments,
                });
                continue;
            }
            let values = keys.iter().map(|k| k[i].key_text()).collect();
            let array = self.binds.bind(Bind::Texts(values));
            let column = format!("\"r\".{}", ident(name));
            let (column, ty) = match (field.ty(), &field.declared) {
                (FieldType::Integer, _) => (column, "int8"),
                (FieldType::Decimal, _) => (column, "numeric"),
                (FieldType::Boolean, _) => (column, "bool"),
                (FieldType::Uuid, _) => (column, "uuid"),
                (FieldType::Text, _) => (column, "text"),
                // The column bare, as its index has it.
                (FieldType::Enum { .. }, Some(ty)) => (column, ty.as_str()),
                _ => (format!("{column}::text"), "text"),
            };
            columns.push(column);
            arrays.push(format!("{array}::{ty}[]"));
        }
        // Column by column, which the database looks up inside a view that is
        // a security barrier too, where no join reaches; and then the keys
        // themselves, which the values of several may be crossed in.
        if columns.len() == 1 || self.few {
            for (column, array) in columns.iter().zip(&arrays) {
                conditions.push(format!("{column} = ANY({array})"));
            }
        }
        if columns.len() != 1 {
            conditions.push(format!(
                "({}) IN (SELECT * FROM unnest({}))",
                columns.join(", "),
                arrays.join(", ")
            ));
        }
        Ok(and(&conditions))
    }

    /// The SQL of a calculated fact of the row `alias`, a `subject`: each
    /// aggregation a grouped subquery of the rows `base` reaches.
    fn calculated(
        &mut self,
        alias: &str,
        subject: &'f Subject,
        calculated: &'f Calculated,
        context: &cel::Context,
    ) -> String {
        let mut filters = calculated.filters.iter();
        let sql = self.formula(alias, subject, &calculated.formula, &mut filters, context);
        // An infinity less an infinity is NaN, which CEL and PostgreSQL
        // order differently: it is null, as a stored NaN is.
        match calculated.ty {
            ValueType::Double => format!("NULLIF({sql}, 'NaN'::float8)"),
            _ => sql,
        }
    }

    fn formula(
        &mut self,
        alias: &str,
        subject: &'f Subject,
        formula: &'f Formula,
        filters: &mut std::slice::Iter<'f, Option<expr::Checked>>,
        context: &cel::Context,
    ) -> String {
        let mut operation = |this: &mut Self, l: &'f Formula, r: &'f Formula, op: &str| {
            let l = this.formula(alias, subject, l, filters, context);
            let r = this.formula(alias, subject, r, filters, context);
            match op {
                "/" => format!("({l}::float8 / NULLIF({r}::float8, 0))"),
                op => format!("({l}::float8 {op} {r}::float8)"),
            }
        };
        match formula {
            Formula::Aggregate(a) => {
                let filter = filters.next().expect("a filter per aggregation");
                self.aggregation(alias, subject, a, filter.as_ref(), context)
            }
            Formula::Field(name) => {
                // Read with the row, as an aggregation's anchors are, and
                // named by the base.
                let field = subject.field(name).expect("a checked field");
                let value = self.field(alias, field).value;
                let column = format!("\"c{}\"", self.anchors.len());
                self.anchors.push(format!("{value} AS {column}"));
                format!("\"b\".{column}")
            }
            Formula::Number(n) => self.binds.bind(Bind::Double(*n)),
            Formula::Add(l, r) => operation(self, l, r, "+"),
            Formula::Subtract(l, r) => operation(self, l, r, "-"),
            Formula::Multiply(l, r) => operation(self, l, r, "*"),
            Formula::Divide(l, r) => operation(self, l, r, "/"),
        }
    }

    fn aggregation(
        &mut self,
        alias: &str,
        subject: &'f Subject,
        aggregation: &'f Aggregation,
        filter: Option<&'f expr::Checked>,
        context: &cel::Context,
    ) -> String {
        let facts = self.query.facts;
        let catalog = facts.catalog();
        let n = self.aggregations;
        self.aggregations += 1;
        let walk = catalog
            .walk(subject.name(), aggregation.list())
            .expect("a checked list");
        let hops = walk.hops();
        let first = hops[0];

        let anchors: Vec<String> = (0..first.columns().len())
            .map(|j| format!("\"n{n}_{j}\""))
            .collect();
        for (j, column) in first.columns().iter().enumerate() {
            self.anchors
                .push(format!("{alias}.{} AS \"n{n}_{j}\"", ident(column)));
        }

        let mut from = String::new();
        let mut previous = String::new();
        for (i, relation) in hops.iter().enumerate() {
            let target = catalog.subject(relation.target()).expect("a subject");
            let h = ident(&format!("a{n}h{i}"));
            if i == 0 {
                from = format!("{} {h}", source(&self.query.tables, target));
            } else {
                from.push_str(&format!(
                    " JOIN {} {h} ON {}",
                    source(&self.query.tables, target),
                    on(&h, relation.target_columns(), &previous, relation.columns())
                ));
            }
            previous = h;
        }
        let element = walk.subject();
        let mut joins = Joins::new(catalog, &self.query.tables, &previous, &format!("a{n}e"));
        let value = match aggregation.field() {
            Some(path) => {
                let (resolved, alias) = element_fact(facts, element, &mut joins, path);
                let field = resolved.target.field().expect("a field or keyed value");
                let ty = ValueType::of(field.ty()).expect("usable");
                Some((
                    self.read(&alias, resolved.subject, resolved.target).value,
                    ty,
                ))
            }
            None => None,
        };
        let time = aggregation.time().map(|path| {
            let (resolved, alias) = element_fact(facts, element, &mut joins, path);
            let Target::Field(field) = resolved.target else {
                unreachable!("a time is a field")
            };
            let column = format!("{alias}.{}", ident(field.name()));
            match field.ty() {
                FieldType::Date => (column, Time::Date),
                _ if field.naive => (column, Time::Naive),
                _ => (column, Time::Zoned),
            }
        });

        let group: Vec<String> = first
            .target_columns()
            .iter()
            .map(|c| format!("{}.{}", ident(&format!("a{n}h0")), ident(c)))
            .collect();
        let mut conditions = Vec::new();
        if self.few {
            // As the rows of the keys are looked up ([`Writer::scope`]): an
            // array is read once, and then is a parameter.
            for (column, anchor) in group.iter().zip(&anchors) {
                let found = format!("ARRAY(SELECT {anchor} FROM \"base\")");
                conditions.push(format!("{column} = ANY({found})"));
            }
        }
        if !self.few || group.len() != 1 {
            conditions.push(format!(
                "({}) IN (SELECT {} FROM \"base\")",
                group.join(", "),
                anchors.join(", ")
            ));
        }

        // What the rows that may come in or leave by time alone hold, and
        // the first moment one does.
        let mut dated = None;
        if let Some((t, kind)) = &time {
            let (now, zone) = (self.now(), self.zone());
            let window = aggregation.window();
            let count = window.map(|window| {
                self.binds.bind(Bind::Int4(
                    i32::try_from(window.count()).expect("a window fits an int4"),
                ))
            });
            let count = count.unwrap_or_default();
            if self.dating {
                // Nothing comes in so late, and no date is past the last.
                let since = window::since(window, t, *kind, &now, &zone, &count);
                let since = format!("{since} AND {t} < '9999-12-31'");
                let turns = window::turns(window, t, *kind, &now, &zone, &count);
                dated = Some((conditions.len(), since, turns));
            }
            conditions.push(match window {
                Some(window) => window::condition(window, t, *kind, &now, &zone, &count),
                None => window::until(t, *kind, &now, &zone),
            });
        }
        if let Some(filter) = filter {
            let mut uses = Vec::with_capacity(filter.facts.len());
            for u in &filter.facts {
                let (resolved, alias) = element_fact(facts, element, &mut joins, &u.path);
                uses.push(self.read(&alias, resolved.subject, resolved.target));
            }
            let facts = |i: usize| uses[i].clone();
            for conjunct in &filter.conjuncts {
                let sql = Render {
                    binds: &mut self.binds,
                    facts: &facts,
                    context,
                }
                .node(&conjunct.node);
                conditions.push(sql);
            }
        }

        let (x, ty) = value.unwrap_or((String::new(), ValueType::Int));
        let name = ident(&format!("a{n}"));
        let keys: Vec<String> = group
            .iter()
            .enumerate()
            .map(|(j, g)| format!("{g} AS \"k{j}\""))
            .collect();
        let aggregate = match (aggregation.function(), ty) {
            (Function::Count, _) => "count(*)".to_owned(),
            (Function::Sum, ValueType::Int) => format!("sum({x})::int8"),
            (Function::Sum, _) => format!("sum({x})::float8"),
            (Function::Avg, _) => format!("avg({x})::float8"),
            (Function::Min, ValueType::String) => format!("min({x} COLLATE \"C\")"),
            (Function::Max, ValueType::String) => format!("max({x} COLLATE \"C\")"),
            (Function::Min, ValueType::Bool) => format!("bool_and({x})"),
            (Function::Max, ValueType::Bool) => format!("bool_or({x})"),
            (Function::Min, _) => format!("min({x})"),
            (Function::Max, _) => format!("max({x})"),
            (Function::Last, _) => {
                // The latest row of each group, as an index on the key and
                // the time finds it.
                let (t, _) = time.as_ref().expect("last has a time");
                let mut order = group.clone();
                order.push(format!("{t} DESC NULLS LAST"));
                for column in element.primary_key().unwrap_or_default() {
                    order.push(format!("{previous}.{} DESC", ident(column)));
                }
                self.ctes.push(format!(
                    "{name} AS (SELECT DISTINCT ON ({}) {}, {x} AS \"v\" FROM {from}{} WHERE {} ORDER BY {})",
                    group.join(", "),
                    keys.join(", "),
                    joins.text,
                    and(&conditions),
                    order.join(", "),
                ));
                String::new()
            }
        };
        let by: Vec<String> = (1..=group.len()).map(|j| j.to_string()).collect();
        if aggregation.function() != Function::Last {
            self.ctes.push(format!(
                "{name} AS (SELECT {}, {aggregate} AS \"v\" FROM {from}{} WHERE {} GROUP BY {})",
                keys.join(", "),
                joins.text,
                and(&conditions),
                by.join(", "),
            ));
        }
        let join = |name: &str| {
            let on: Vec<String> = anchors
                .iter()
                .enumerate()
                .map(|(j, a)| format!("{name}.\"k{j}\" = \"b\".{a}"))
                .collect();
            format!(" LEFT JOIN {name} ON {}", on.join(" AND "))
        };
        self.aggregation_joins.push_str(&join(&name));
        if let Some((place, since, turns)) = dated {
            // The same rows, but for those their time keeps out for now.
            let name = ident(&format!("u{n}"));
            conditions[place] = since;
            self.ctes.push(format!(
                "{name} AS (SELECT {}, {turns} AS \"v\" FROM {from}{} WHERE {} GROUP BY {})",
                keys.join(", "),
                joins.text,
                and(&conditions),
                by.join(", "),
            ));
            self.aggregation_joins.push_str(&join(&name));
            self.dates.push(format!("{name}.\"v\""));
        }
        match aggregation.function() {
            // None for no rows, unless there is no row to aggregate for: a
            // relation that leads nowhere.
            Function::Count | Function::Sum => {
                let nowhere: Vec<String> = anchors
                    .iter()
                    .map(|a| format!("\"b\".{a} IS NULL"))
                    .collect();
                format!(
                    "CASE WHEN {} THEN NULL ELSE COALESCE({name}.\"v\", 0) END",
                    nowhere.join(" OR ")
                )
            }
            _ => format!("{name}.\"v\""),
        }
    }
}

/// A field or a keyed value of a row of an aggregation's list, and the
/// alias of the row that holds it.
fn element_fact<'a>(
    facts: &'a Facts,
    element: &'a Subject,
    joins: &mut Joins<'a>,
    path: &str,
) -> (Resolved<'a>, String) {
    let names: Vec<&str> = path.split('.').collect();
    let resolved = facts
        .resolve_fact(element, &names, true)
        .expect("a checked fact");
    let alias = joins.alias(&resolved.hops);
    (resolved, alias)
}

/// The facts a node reads.
pub(crate) fn reads(node: &Node) -> Vec<usize> {
    let mut found = Vec::new();
    fn walk(node: &Node, found: &mut Vec<usize>) {
        match &node.kind {
            Kind::Fact(i) => found.push(*i),
            Kind::List(items) | Kind::Op(_, items) => items.iter().for_each(|n| walk(n, found)),
            Kind::Now | Kind::Const(_) => {}
        }
    }
    walk(node, &mut found);
    found
}

fn and(conditions: &[String]) -> String {
    if conditions.is_empty() {
        "true".to_owned()
    } else {
        conditions.join(" AND ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::{sample, swept};
    use crate::catalog::RawDetail;
    use chrono::{TimeZone, Utc};

    fn at() -> At {
        At::new(Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap().into())
    }

    fn facts() -> Facts {
        let mut facts = Facts::new(sample());
        let month = |a: Aggregation| a.within(Window::Days(30)).by("placed_at");
        facts
            .define(
                "customers",
                "spent_30d",
                month(Aggregation::sum("orders_by_customer", "total")).into(),
            )
            .unwrap();
        facts
            .define(
                "customers",
                "paid_30d",
                month(Aggregation::count("orders_by_customer").filter("status == 'paid'")).into(),
            )
            .unwrap();
        facts
            .register_fact(
                "customers",
                "band",
                ValueType::String,
                &["spent_30d", "name"],
                |args| match &args[0] {
                    Value::Double(d) if *d >= 1000.0 => Value::from("high"),
                    Value::Double(_) => Value::from("low"),
                    _ => Value::Null,
                },
            )
            .unwrap();
        facts
    }

    #[test]
    fn what_the_database_computes_as_cel_does_is_pushed_into_the_query() {
        let facts = facts();
        let query = facts
            .query("orders")
            .unwrap()
            .filter(
                "customer.district.name == 'North' && total * 2.0 > 100.0 && \
                 status in ['paid', 'shipped'] && customer.band == 'high' && \
                 (customer.name.startsWith('A') || customer.vip) && \
                 placed_at > now - duration('24h') && customer.paid_30d >= 2",
            )
            .unwrap();
        assert_eq!(
            query.in_database(),
            [
                "customer.district.name == 'North'",
                "status in ['paid', 'shipped']",
                "(customer.name.startsWith('A') || customer.vip)",
                "placed_at > now - duration('24h')",
                "customer.paid_30d >= 2",
            ]
        );
        assert_eq!(
            query.in_memory(),
            ["total * 2.0 > 100.0", "customer.band == 'high'"]
        );
    }

    #[test]
    fn every_value_is_bound_and_every_identifier_is_the_catalogues() {
        let facts = facts();
        let query = facts
            .query("orders")
            .unwrap()
            .filter("customer.name == 'O\\'Brien\"; DROP TABLE orders; --' && status == 'paid'")
            .unwrap();
        let statement = query.statement(&Scope::All, &at()).unwrap();
        let sql = statement.sql();
        assert!(!sql.contains("Brien"), "{sql}");
        assert!(!sql.contains("'paid'"), "{sql}");
        assert!(sql.contains("\"public\".\"orders\" \"r\""), "{sql}");
        assert!(sql.contains("IS NOT DISTINCT FROM $1::text"), "{sql}");
        assert_eq!(statement.parameters(), 2);
    }

    #[test]
    fn a_condition_on_fields_alone_filters_the_rows_before_the_aggregations() {
        let facts = facts();
        let query = facts
            .query("customers")
            .unwrap()
            .filter("vip && spent_30d > 100.0")
            .unwrap();
        let sql = query.statement(&Scope::All, &at()).unwrap().sql;
        let (base, rest) = sql
            .split_once("), \"a0\"")
            .expect("base, then the aggregations");
        assert!(base.contains("WHERE true AND \"r\".\"vip\""), "{base}");
        let (_, main) = rest.rsplit_once(" SELECT ").unwrap();
        assert!(
            main.contains(
                "WHERE (NULLIF(CASE WHEN \"b\".\"n0_0\" IS NULL THEN NULL ELSE COALESCE(\"a0\".\"v\", 0) END, 'NaN'::float8) > $"
            ),
            "{main}"
        );
    }

    #[test]
    fn aggregations_over_many_rows_are_grouped_subqueries_of_one_statement() {
        let facts = facts();
        let query = facts
            .query("customers")
            .unwrap()
            .select("spent_30d")
            .unwrap()
            .select("paid_30d")
            .unwrap()
            .select("district.name")
            .unwrap();
        let sql = query.statement(&Scope::All, &at()).unwrap().sql;
        assert_eq!(sql.matches("WITH ").count(), 1, "{sql}");
        assert_eq!(sql.matches(" GROUP BY ").count(), 2, "{sql}");
        assert!(
            sql.contains("sum(NULLIF(\"a0h0\".\"total\"::float8, 'NaN'::float8))::float8"),
            "{sql}"
        );
        assert!(sql.contains("count(*)"), "{sql}");
        assert!(
            sql.contains("(\"a0h0\".\"customer_id\") IN (SELECT \"n0_0\" FROM \"base\")"),
            "{sql}"
        );
        assert!(
            sql.contains("LEFT JOIN \"a1\" ON \"a1\".\"k0\" = \"b\".\"n1_0\""),
            "{sql}"
        );
    }

    #[test]
    fn an_iso_offset_is_an_interval_and_a_name_is_text() {
        let facts = facts();
        let query = facts
            .query("customers")
            .unwrap()
            .select("spent_30d")
            .unwrap();
        let sql = |zone: &str| {
            query
                .statement(&Scope::All, &at().in_time_zone(zone).unwrap())
                .unwrap()
                .sql
        };
        assert!(sql("-06").contains("AT TIME ZONE $2::text::interval"));
        assert!(sql("America/Mexico_City").contains("AT TIME ZONE $2::text)"));
        for (zone, written) in [("-06", "-06:00"), ("+0530", "+05:30"), ("-06:00", "-06:00")] {
            assert_eq!(at().in_time_zone(zone).unwrap().time_zone(), written);
        }
        for name in ["UTC", "America/Mexico_City", "Etc/GMT+6", "EST5EDT"] {
            assert_eq!(at().in_time_zone(name).unwrap().time_zone(), name);
        }
        for refused in [
            "",
            "-6",
            "UTC-6",
            "GMT+3",
            "+06:0",
            "-16",
            "+05:60",
            "-06:00:00",
        ] {
            assert_eq!(
                at().in_time_zone(refused),
                Err(TimeZoneError(refused.to_owned())),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_scope_of_keys_binds_them_cast_to_the_key() {
        let facts = facts();
        let query = facts.query("customers").unwrap().select("name").unwrap();
        let statement = query.statement(&Scope::keys([1_i64, 2]), &at()).unwrap();
        assert!(
            statement
                .sql()
                .contains("\"r\".\"id\" = ANY($1::text[]::int8[])"),
            "{}",
            statement.sql()
        );
        assert_eq!(
            statement.binds[0],
            Bind::Texts(vec![Some("1".into()), Some("2".into())])
        );
        assert!(matches!(
            query.statement(&Scope::Keys(vec![vec![]]), &at()),
            Err(Error::KeyLength {
                expected: 1,
                got: 0,
                ..
            })
        ));
    }

    #[test]
    fn a_key_of_several_columns_is_looked_up_by_each_within_its_moments() {
        let mut catalog = sample();
        let orders = catalog.subjects.iter_mut().find(|s| s.name == "orders");
        orders.unwrap().primary_key = Some(vec!["placed_at".into(), "id".into()]);
        let facts = Facts::new(catalog);
        let query = facts.query("orders").unwrap();
        let noon = micros(at().now());
        let key = |at: i64, id: &str| vec![Value::Timestamp(from_micros(at)), Value::from(id)];
        let scope = |keys| query.statement(&Scope::Keys(keys), &at()).unwrap();

        let some = scope(vec![key(noon, "a"), key(noon - 5, "b"), key(noon - 2, "c")]);
        let moments = sql::moments("$1::int8[]");
        let expected = format!(
            "WHERE \"r\".\"placed_at\" >= $2::timestamptz AND \"r\".\"placed_at\" <= $3::timestamptz \
             AND \"r\".\"placed_at\" = ANY({moments}) AND \"r\".\"id\" = ANY($4::text[]::uuid[]) \
             AND (\"r\".\"placed_at\", \"r\".\"id\") IN (SELECT * FROM unnest({moments}, $4::text[]::uuid[])))"
        );
        assert!(some.sql().contains(&expected), "{}", some.sql());
        assert_eq!(
            some.binds[1..3],
            [
                Bind::Timestamp(clamped(from_micros(noon - 5))),
                Bind::Timestamp(clamped(from_micros(noon))),
            ]
        );

        // Many are no list to go through for each row.
        let many = scope(vec![key(noon, "a"); FEW + 1]);
        assert!(!many.sql().contains("= ANY("), "{}", many.sql());
        assert!(
            many.sql().contains(") IN (SELECT * FROM unnest("),
            "{}",
            many.sql()
        );
    }

    #[test]
    fn the_rows_of_some_keys_aggregate_what_a_list_of_them_finds() {
        let facts = facts();
        let query = facts.query("customers").unwrap();
        let query = query.select("spent_30d").unwrap();
        let sql = |scope: Scope| query.statement(&scope, &at()).unwrap().sql;
        let some = sql(Scope::keys([1_i64, 2]));
        assert!(
            some.contains(
                " WHERE \"a0h0\".\"customer_id\" = ANY(ARRAY(SELECT \"n0_0\" FROM \"base\")) AND "
            ),
            "{some}"
        );
        assert!(!some.contains(" IN (SELECT "), "{some}");
        let many = sql(Scope::keys(vec![1_i64; FEW + 1]));
        assert!(!many.contains("= ANY(ARRAY("), "{many}");
        assert!(
            many.contains("(\"a0h0\".\"customer_id\") IN (SELECT \"n0_0\" FROM \"base\")"),
            "{many}"
        );
    }

    /// The facts of a table `a` whose key `id` is of the type `ty`, which a
    /// cast names `declared`.
    fn keyed_by(ty: FieldType, declared: Option<&str>) -> Facts {
        let mut catalog = swept(RawDetail::default());
        let fields = &mut catalog.subjects[0].fields;
        let id = fields.iter_mut().find(|f| f.name == "id").unwrap();
        id.ty = ty;
        id.declared = declared.map(str::to_owned);
        Facts::new(catalog)
    }

    #[test]
    fn a_stored_moment_names_the_row_it_was_read_of() {
        let facts = keyed_by(FieldType::Timestamp, None);
        let query = facts.query("a").unwrap();
        let scope = |key: Value| {
            let scope = Scope::Keys(vec![vec![key]]);
            query.statement(&scope, &at()).unwrap().binds.remove(0)
        };
        let noon = Bind::Micros(vec![Some(micros(at().now()))]);
        assert_eq!(scope(Value::Timestamp(at().now())), noon);
        assert_eq!(scope(Value::from("2026-12-02T12:00:00Z")), noon);
        assert_eq!(scope(Value::from("noon")), Bind::Micros(vec![None]));
    }

    #[test]
    fn an_enum_key_is_cast_and_its_column_is_not_if_the_role_may_name_its_type() {
        let sql = |declared| {
            let kind = FieldType::Enum {
                name: "kind".into(),
                values: vec!["x".into()],
            };
            let facts = keyed_by(kind, declared);
            let query = facts.query("a").unwrap();
            let statement = query.statement(&Scope::keys(["x"]), &at()).unwrap();
            statement.sql
        };
        let named = sql(Some("\"app\".\"kind\""));
        assert!(
            named.contains("\"r\".\"id\" = ANY($1::text[]::\"app\".\"kind\"[])"),
            "{named}"
        );
        let unnamed = sql(None);
        assert!(
            unnamed.contains("\"r\".\"id\"::text = ANY($1::text[]::text[])"),
            "{unnamed}"
        );
    }

    /// [`sample`], with the facts of its orders' time, a `timestamp`
    /// without time zone when `naive`.
    fn timed(naive: bool) -> Facts {
        let mut catalog = sample();
        for field in catalog.subjects.iter_mut().flat_map(|s| &mut s.fields) {
            field.naive = naive && field.name == "placed_at";
        }
        let mut facts = Facts::new(catalog);
        let orders = || Aggregation::count("orders_by_customer");
        for (name, fact) in [
            ("ever", orders()),
            ("so_far", orders().by("placed_at")),
            ("day", orders().within(Window::Hours(24)).by("placed_at")),
            (
                "weekday",
                orders().within(Window::SameWeekday(4)).by("placed_at"),
            ),
            ("fresh", orders().filter("placed_at > now - duration('1h')")),
        ] {
            facts.define("customers", name, fact.into()).unwrap();
        }
        facts
            .register_fact("customers", "busy", ValueType::Bool, &["day"], |args| {
                Value::Bool(matches!(args[0], Value::Int(n) if n > 3))
            })
            .unwrap();
        facts
    }

    #[test]
    fn a_condition_is_still_or_dated_or_nobody_knows() {
        let timing = |naive: bool, zone: &str, condition: &str| {
            let facts = timed(naive);
            let query = facts.query("customers").unwrap().filter(condition).unwrap();
            query.timing(zone)
        };
        let mexico = "America/Mexico_City";
        assert_eq!(timing(false, mexico, "vip && ever > 3"), Timing::Still);
        for dated in [
            "birthday < now",
            "so_far > 3",
            "day > 3",
            "weekday > 3",
            "busy",
        ] {
            assert_eq!(timing(false, mexico, dated), Timing::Dated, "{dated}");
            // Its local clock never goes back.
            for zone in ["UTC", "-06:00"] {
                assert_eq!(timing(true, zone, dated), Timing::Dated, "{dated}");
            }
        }
        assert_eq!(timing(true, mexico, "weekday > 3"), Timing::Dated);
        for (naive, unknown) in [
            (false, "fresh > 3"),
            (false, "vip && int(now) > 3"),
            (true, "day > 3"),
            (true, "so_far > 3"),
            (true, "vip && busy"),
        ] {
            let timing = timing(naive, mexico, unknown);
            assert!(matches!(timing, Timing::Unknown(_)), "{unknown}");
        }
        // A fact selected alone decides nothing.
        let facts = timed(true);
        let query = facts.query("customers").unwrap().filter("vip").unwrap();
        let query = query.select("day").unwrap();
        assert_eq!(query.timing(mexico), Timing::Still);
    }

    #[test]
    fn a_dated_read_says_when_each_calculated_fact_of_its_condition_turns() {
        let facts = timed(false);
        let query = facts
            .query("customers")
            .unwrap()
            .select("so_far")
            .unwrap()
            .filter("day > 3 && ever > 1 && busy")
            .unwrap();
        let plain = query.statement(&Scope::All, &at()).unwrap();
        assert!(!plain.sql.contains("\"u"), "{}", plain.sql);
        assert!(plain.dated.is_empty());

        let query = query.unfiltered().dated();
        let statement = query.statement(&Scope::All, &at()).unwrap();
        let day = query.uses.iter().position(|u| u.path == "day").unwrap();
        assert_eq!(statement.dated, [day]);
        // The key, the three facts computed there, and the one date.
        assert_eq!(statement.columns.len(), 5);
        let sql = statement.sql();
        assert_eq!(sql.matches("\"u1\" AS (").count(), 1, "{sql}");
        assert_eq!(sql.matches(" LEFT JOIN \"u").count(), 1, "{sql}");
        assert!(
            sql.contains("LEFT JOIN \"u1\" ON \"u1\".\"k0\" = \"b\".\"n1_0\""),
            "{sql}"
        );
        let (_, dates) = sql.split_once("\"u1\" AS (").unwrap();
        let (_, condition) = dates.split_once(" WHERE (\"a1h0\".").unwrap();
        // What its time keeps out for now is not left out.
        assert!(
            condition.starts_with(
                "\"customer_id\") IN (SELECT \"n1_0\" FROM \"base\") AND \"a1h0\".\"placed_at\" >= "
            ),
            "{sql}"
        );
        assert!(
            condition.contains("AND \"a1h0\".\"placed_at\" < '9999-12-31' GROUP BY 1)"),
            "{sql}"
        );
        assert!(sql.contains("isfinite(LEAST(\"u1\".\"v\"))"), "{sql}");
    }

    #[test]
    fn a_row_stands_until_what_decides_it_may_turn() {
        let facts = timed(false);
        let now = micros(at().now());
        let hour = 3_600_000_000;
        let query = facts
            .query("customers")
            .unwrap()
            .filter("vip && birthday < now && busy")
            .unwrap()
            .unfiltered()
            .dated();
        let paths: Vec<&str> = query.uses.iter().map(|u| u.path.as_str()).collect();
        assert_eq!(paths, ["vip", "birthday", "busy", "day"]);
        let mut context = cel::Context::default();
        context.add_variable_from_value("now", at().cel_now());
        let until = |vip: bool, birthday: i64, day: i64| {
            let values = vec![
                Value::Bool(vip),
                Value::Timestamp(from_micros(now + birthday)),
                Value::Null,
                Value::Int(day),
            ];
            let never = until::NEVER;
            let facts = vec![never, never, never, now + 5 * hour];
            let row = query.judge(vec![], values, &context, Some(Stands { facts, now }));
            (row.holds(), row.until().map(|t| (micros(t) - now) / hour))
        };
        // All hold: the first to turn.
        assert_eq!(until(true, -hour, 9), (true, Some(5)));
        // Only data brings back what data keeps out.
        assert_eq!(until(false, 3 * hour + 2, 9), (false, None));
        // The last to turn, of those that do not hold.
        assert_eq!(until(true, 3 * hour + 2, 9), (false, Some(3)));
        assert_eq!(until(true, 3 * hour + 2, 1), (false, Some(5)));
        // Not dated, it does not say.
        let row = query.evaluate(vec![], vec![Value::Null; 4], &context);
        assert_eq!(row.until(), None);
    }

    #[test]
    fn a_registered_fact_is_computed_from_its_inputs_in_memory() {
        let facts = facts();
        let query = facts
            .query("orders")
            .unwrap()
            .select("customer.band")
            .unwrap()
            .filter("customer.band == 'high'")
            .unwrap();
        assert_eq!(query.in_memory(), ["customer.band == 'high'"]);
        let paths: Vec<&str> = query.uses.iter().map(|u| u.path.as_str()).collect();
        assert_eq!(
            paths,
            ["customer.band", "customer.spent_30d", "customer.name"]
        );

        let mut context = cel::Context::default();
        context.add_variable_from_value("now", at().cel_now());
        let row = |spent: Value| {
            query.evaluate(
                vec![Value::from("k")],
                vec![Value::Null, spent, Value::from("Ann")],
                &context,
            )
        };
        let high = row(Value::Double(1500.0));
        assert!(high.holds());
        assert_eq!(high.fact("customer.band"), Some(&Value::from("high")));
        assert_eq!(high.facts().len(), 1, "an input is read, not shown");
        assert_eq!(high.key(), [Value::from("k")]);
        assert!(!row(Value::Double(10.0)).holds());
        let none = row(Value::Null);
        assert!(!none.holds());
        assert_eq!(none.error(), None);
    }

    #[test]
    fn an_equality_with_a_constant_compares_the_column_an_index_serves() {
        let facts = facts();
        let query = facts
            .query("customers")
            .unwrap()
            .filter("id == 3 && district_id != 2 && vip in [true] && id > 1")
            .unwrap();
        let sql = query.statement(&Scope::All, &at()).unwrap().sql;
        assert!(
            sql.contains("(\"r\".\"id\" = $1::int8 AND \"r\".\"id\" IS NOT NULL)"),
            "{sql}"
        );
        assert!(
            sql.contains("(\"r\".\"district_id\" <> $2::int8 OR \"r\".\"district_id\" IS NULL)"),
            "{sql}"
        );
        assert!(
            sql.contains("(\"r\".\"vip\" = ANY($3::bool[]) AND \"r\".\"vip\" IS NOT NULL)"),
            "{sql}"
        );
        assert!(sql.contains("(\"r\".\"id\" > $4::int8)"), "{sql}");
    }

    #[test]
    fn an_equality_over_an_operation_that_can_fail_stays_in_memory() {
        let facts = facts();
        let query = facts
            .query("customers")
            .unwrap()
            .filter("size(name) != 0 && name.startsWith('A') != true && (vip == true) == true && size(name) in [1]")
            .unwrap();
        assert!(query.in_database().is_empty(), "{:?}", query.in_database());
    }

    #[test]
    fn an_equality_with_a_value_cel_has_an_error_for_is_null() {
        let facts = facts();
        let query = facts
            .query("orders")
            .unwrap()
            .filter("customer.name == string(now - duration('87000000h') - duration('87000000h'))")
            .unwrap();
        assert_eq!(
            query.in_database(),
            ["customer.name == string(now - duration('87000000h') - duration('87000000h'))"]
        );
        let sql = query.statement(&Scope::All, &at()).unwrap().sql;
        assert!(sql.contains("WHERE true AND NULL::bool"), "{sql}");
    }

    #[test]
    fn a_registered_fact_of_the_wrong_type_is_an_error_of_the_conditions_that_read_it() {
        let mut facts = Facts::new(sample());
        facts
            .register_fact("customers", "score", ValueType::Int, &["name"], |_| {
                Value::from("ten")
            })
            .unwrap();
        let query = facts
            .query("customers")
            .unwrap()
            .filter("score > 1")
            .unwrap();
        let row = query.evaluate(
            vec![],
            vec![Value::Null, Value::from("Ann")],
            &cel::Context::default(),
        );
        assert!(!row.holds());
        assert_eq!(
            row.error(),
            Some("`score` is a int, and its function returned a string")
        );

        let query = facts
            .query("customers")
            .unwrap()
            .select("score")
            .unwrap()
            .filter("name == 'Ann'")
            .unwrap();
        let row = query.evaluate(
            vec![],
            vec![Value::Null, Value::from("Ann")],
            &cel::Context::default(),
        );
        assert!(row.holds(), "{row:?}");
        assert_eq!(row.fact("score"), Some(&Value::Null));
        assert_eq!(
            row.fault("score"),
            Some("`score` is a int, and its function returned a string")
        );
        assert_eq!(row.fault("name"), None);
    }

    #[test]
    fn memory_evaluates_as_cel_and_an_error_does_not_hold() {
        let facts = Facts::new(sample());
        let query = facts
            .query("orders")
            .unwrap()
            .filter("total * 2.0 > 10.0")
            .unwrap();
        let context = cel::Context::default();
        let row = |total: Value| query.evaluate(vec![], vec![total], &context);
        assert!(row(Value::Double(6.0)).holds());
        assert!(!row(Value::Double(4.0)).holds());
        let null = row(Value::Null);
        assert!(!null.holds());
        assert!(null.error().is_some());
    }

    #[test]
    fn a_native_keyed_value_is_read_as_its_column_and_a_present_one_as_a_row_there() {
        use crate::{KeyedType, KeyedValue};
        let mut facts = Facts::new(crate::catalog::tests::with_values());
        let value = |ty| {
            KeyedValue::new(
                "customer_values_by_customer",
                "field_id",
                "6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c",
                "value",
                ty,
            )
        };
        facts
            .define_keyed("customers", "code", value(KeyedType::Text).native())
            .unwrap();
        facts
            .define_keyed("customers", "noted", value(KeyedType::Present))
            .unwrap();
        let query = facts
            .query("customers")
            .unwrap()
            .filter("code == 'A' && noted")
            .unwrap();
        let sql = query
            .statement(&Scope::All, &at())
            .unwrap()
            .sql()
            .to_owned();
        assert!(
            sql.contains(
                "(SELECT \"v0\".\"t\" FROM (SELECT \"v0h0\".\"value\"::text AS \"t\" FROM \"public\".\"customer_values\" \"v0h0\""
            ),
            "{sql}"
        );
        assert!(
            sql.contains(
                "EXISTS (SELECT FROM \"public\".\"customer_values\" \"v1h0\" WHERE \"v1h0\".\"customer_id\" = \"r\".\"id\" \
                 AND \"v1h0\".\"field_id\" = $2::text::uuid AND \"v1h0\".\"value\" IS NOT NULL)"
            ),
            "{sql}"
        );
        assert!(!sql.contains("btrim"), "{sql}");
    }

    #[test]
    fn a_keyed_value_is_a_subquery_of_its_list_its_key_bound() {
        use crate::{KeyedType, KeyedValue};
        let mut facts = Facts::new(crate::catalog::tests::with_values());
        let tier = KeyedValue::new(
            "customer_values_by_customer",
            "field_id",
            "6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c",
            "value",
            KeyedType::Integer,
        );
        facts.define_keyed("customers", "visits", tier).unwrap();
        let query = facts
            .query("orders")
            .unwrap()
            .filter("customer.visits > 2")
            .unwrap();
        assert_eq!(query.in_database(), ["customer.visits > 2"]);
        let statement = query.statement(&Scope::All, &at()).unwrap();
        let sql = statement.sql();
        assert!(
            sql.contains("(SELECT CASE WHEN \"v0\".\"t\" ~ '^[+-]?[0-9]{1,30}$'"),
            "{sql}"
        );
        assert!(
            sql.contains(
                "(SELECT btrim(\"v0h0\".\"value\"::text) AS \"t\" FROM \"public\".\"customer_values\" \"v0h0\" \
                 WHERE \"v0h0\".\"customer_id\" = \"j0\".\"id\" AND \"v0h0\".\"field_id\" = $1::text::uuid \
                 ORDER BY \"v0h0\".\"id\" DESC LIMIT 1) \"v0\")"
            ),
            "{sql}"
        );
        assert!(!sql.contains("6f1b0c2e"), "{sql}");
        let (base, _) = sql.split_once(" SELECT ").unwrap();
        assert!(base.contains("WHERE true AND"), "{base}");
    }

    #[test]
    fn or_conditions_validate_compile_to_parameterized_sql_and_fall_back_to_memory() {
        let facts = facts();
        // Parameterized SQL for OR conditions.
        let sql_or = facts
            .query("orders")
            .unwrap()
            .filter("status == 'open' || total > 100.0")
            .unwrap();
        assert_eq!(sql_or.in_database(), ["status == 'open' || total > 100.0"]);
        assert!(sql_or.in_memory().is_empty());
        let stmt = sql_or.statement(&Scope::All, &at()).unwrap();
        assert!(stmt.sql().contains(" OR "), "{}", stmt.sql());
        assert_eq!(stmt.parameters(), 2);
        assert!(!stmt.sql().contains("open"), "{}", stmt.sql());

        // Catalogue validation rejects unknown facts and invalid enum values on either side of OR.
        assert!(facts
            .check("orders", "status == 'open' || nonexistent > 1")
            .is_err());
        assert!(facts
            .check("orders", "total > 10.0 || status == 'bogus'")
            .is_err());

        // When one branch of OR cannot run in SQL (e.g. arithmetic), the OR conjunct runs in memory.
        let mem_or = facts
            .query("orders")
            .unwrap()
            .filter("status == 'open' || total * 2.0 > 500.0")
            .unwrap();
        assert!(mem_or.in_database().is_empty());
        assert_eq!(
            mem_or.in_memory(),
            ["status == 'open' || total * 2.0 > 500.0"]
        );
        let mut ctx = cel::Context::default();
        ctx.add_variable_from_value("now", at().cel_now());
        // Row where first branch holds, second does not -> holds.
        let row_left = mem_or.evaluate(
            vec![Value::from("o1")],
            vec![Value::from("open"), Value::Double(10.0)],
            &ctx,
        );
        assert!(row_left.holds());
        // Row where first branch is false, second holds -> holds.
        let row_right = mem_or.evaluate(
            vec![Value::from("o2")],
            vec![Value::from("paid"), Value::Double(300.0)],
            &ctx,
        );
        assert!(row_right.holds());
        // Row where neither holds -> does not hold.
        let row_neither = mem_or.evaluate(
            vec![Value::from("o3")],
            vec![Value::from("paid"), Value::Double(10.0)],
            &ctx,
        );
        assert!(!row_neither.holds());
    }
}
