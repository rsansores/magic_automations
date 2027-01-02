use crate::catalog::is_name;
use crate::expr::{self, Cause, Checked, ExpressionError, Scope};
use crate::keyed::{key_fits, native_fits, Keyed};
use crate::listing::FactKind;
use crate::model::{Cardinality, Field, FieldType, Relation, Subject};
use crate::{
    Aggregation, Catalog, Formula, Function, KeyedType, KeyedValue, PathError, Value, ValueType,
    WindowError,
};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

/// A [`DefinitionError`], and where in the fact's JSON it is.
pub(crate) type Placed = Box<(String, DefinitionError)>;

/// A Rust function computing a fact from the values of its inputs.
pub(crate) type FactFn = dyn Fn(&[Value]) -> Value + Send + Sync;

/// A calculated fact: its formula, checked, and the type of its value.
#[derive(Debug)]
pub(crate) struct Calculated {
    pub(crate) formula: Formula,
    pub(crate) ty: ValueType,
    /// Each aggregation's filter, checked, in the formula's order.
    pub(crate) filters: Vec<Option<Checked>>,
}

/// A fact a Rust function computes from other facts of its subject.
pub(crate) struct Registered {
    pub(crate) ty: ValueType,
    pub(crate) inputs: Vec<String>,
    pub(crate) function: Arc<FactFn>,
}

impl fmt::Debug for Registered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Registered")
            .field("ty", &self.ty)
            .field("inputs", &self.inputs)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
enum Defined {
    Calculated(Calculated),
    Registered(Registered),
    Keyed(Box<Keyed>),
}

/// What a fact path ends on.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target<'a> {
    Field(&'a Field),
    Calculated(&'a Calculated),
    Registered(&'a Registered),
    Keyed(&'a Keyed),
}

impl<'a> Target<'a> {
    /// The field a condition reads it as: a column, or a keyed value.
    pub(crate) fn field(self) -> Option<&'a Field> {
        match self {
            Target::Field(field) => Some(field),
            Target::Keyed(keyed) => Some(&keyed.field),
            Target::Calculated(_) | Target::Registered(_) => None,
        }
    }
}

/// A fact path resolved: the many-to-one relations it walks, the subject
/// it reaches and what it ends on there.
#[derive(Debug, Clone)]
pub(crate) struct Resolved<'a> {
    pub(crate) hops: Vec<&'a Relation>,
    pub(crate) subject: &'a Subject,
    pub(crate) target: Target<'a>,
}

/// The facts conditions are written over: a [`Catalog`]'s fields, and the
/// facts defined on its subjects — calculated facts, aggregations stored
/// as data ([`Facts::define`]), values read by key from a related list
/// ([`Facts::define_keyed`]), and the rare fact a Rust function computes
/// ([`Facts::register_fact`]).
///
/// A defined fact is a name on its subject, beside the subject's fields: a
/// path reaches it as it reaches a field (`customer.spent_30d` from an
/// order).
#[derive(Debug, Clone)]
pub struct Facts {
    catalog: Arc<Catalog>,
    defined: HashMap<(String, String), Arc<Defined>>,
}

/// What a keyed value of type `ty` is read as, in words.
fn kind_of(ty: &KeyedType) -> &'static str {
    match ty {
        KeyedType::Text => "text",
        KeyedType::Integer => "integer",
        KeyedType::Decimal => "decimal",
        KeyedType::Boolean => "boolean",
        KeyedType::Date => "date",
        KeyedType::Timestamp => "moment",
        KeyedType::List(_) | KeyedType::Choice(_) => "option",
        KeyedType::Present => "present",
    }
}

/// A fact defined on a subject, as [`Facts::defined_on`] lists it.
pub(crate) type DefinedOn<'a> = (
    String,
    FactKind,
    ValueType,
    Option<(&'a Field, &'a [String])>,
);

/// Why a fact could not be defined.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum DefinitionError {
    /// The subject is none of the catalogue's.
    #[error("no subject is named `{0}`")]
    UnknownSubject(String),
    /// The name is no name a fact path can say, or `now`, which a
    /// condition says for the moment of the read.
    #[error("`{0}` is no name: an ASCII letter or _, then letters, digits and _, and not now")]
    InvalidName(String),
    /// The subject has a field or a relation of that name already.
    #[error("`{subject}` has a field or relation named `{name}` already")]
    NameTaken {
        /// The subject.
        subject: String,
        /// The name.
        name: String,
    },
    /// The subject has a defined fact of that name already.
    #[error("`{subject}` has a fact named `{name}` already")]
    FactTaken {
        /// The subject.
        subject: String,
        /// The name.
        name: String,
    },
    /// An aggregation's list is no path of relations from the subject.
    #[error("the list `{list}`: {cause}")]
    List {
        /// The list path, as written.
        list: String,
        /// Its segment that is not there, or is a field.
        cause: PathError,
    },
    /// An aggregation's list reaches one row at most: it walks no
    /// one-to-many relation.
    #[error(
        "`{0}` reaches one row at most, and an aggregation needs a list: a one-to-many relation"
    )]
    NotAList(String),
    /// The aggregation needs a field, and has none.
    #[error("{function} over `{list}` needs a field")]
    MissingField {
        /// The function.
        function: Function,
        /// The list.
        list: String,
    },
    /// A count has a field: it counts rows.
    #[error("a count over `{0}` counts rows, and takes no field")]
    UnexpectedField(String),
    /// The field, or the time, is no fact of a row of the list.
    #[error("`{path}` of a row of `{list}`: {cause}")]
    Fact {
        /// The list.
        list: String,
        /// The path, from a row of the list.
        path: String,
        /// Why.
        cause: Box<Cause>,
    },
    /// The function does not take values of the field's type: a sum or an
    /// average takes numbers.
    #[error("{function} does not take `{field}`, a {ty}")]
    FieldType {
        /// The function.
        function: Function,
        /// The field's path.
        field: String,
        /// Its type.
        ty: ValueType,
    },
    /// A window, or `last`, needs a time ([`Aggregation::by`]), and there is
    /// none.
    #[error("a window, or last, over `{0}` needs the time of a row: by(...)")]
    MissingTime(String),
    /// The window is of no hours or weeks, or longer than the longest.
    #[error(transparent)]
    Window(WindowError),
    /// The time is no timestamp or date field.
    #[error("`{0}` is no timestamp or date field")]
    TimeType(String),
    /// An aggregation's filter is refused.
    #[error("the filter over `{list}`, {error}")]
    Filter {
        /// The list.
        list: String,
        /// Where in the filter, and why.
        error: Box<ExpressionError>,
    },
    /// Arithmetic over an aggregation whose value is no number.
    #[error("arithmetic takes numbers, and the {function} over `{list}` is a {ty}")]
    NotANumber {
        /// The aggregation's function.
        function: Function,
        /// Its list.
        list: String,
        /// The type of its value.
        ty: ValueType,
    },
    /// A number of the formula is not finite.
    #[error("{0} is no finite number")]
    NotFinite(f64),
    /// A field a formula names is no column of the subject's row.
    #[error("the field `{field}` of the row: {cause}")]
    Field {
        /// The field, as written.
        field: String,
        /// Why.
        cause: Box<Cause>,
    },
    /// Arithmetic over a field of the row whose value is no number.
    #[error("arithmetic takes numbers, and the field `{field}` is a {ty}")]
    FieldNotANumber {
        /// The field.
        field: String,
        /// Its type.
        ty: ValueType,
    },
    /// An input of a registered fact is no fact of its subject.
    #[error("the input `{input}`: {cause}")]
    Input {
        /// The input's path, as written.
        input: String,
        /// Why.
        cause: Box<Cause>,
    },
    /// A keyed value's list is not many-to-one relations followed by
    /// exactly one one-to-many relation: a row of the subject would read
    /// the values of many others, or of none.
    #[error(
        "`{0}` is no list of a row's own values: many-to-one relations, then one one-to-many relation"
    )]
    NotOwnList(String),
    /// A keyed value's key or value column is no column of a row of its
    /// list.
    #[error("`{column}` is no column of a row of `{list}`")]
    NotAColumn {
        /// The list.
        list: String,
        /// The column, as written.
        column: String,
    },
    /// A keyed value's key is no value of its key column's type.
    #[error("`{key}` is no value of `{column}`")]
    KeyType {
        /// The key.
        key: String,
        /// The key column.
        column: String,
    },
    /// A keyed value read [`native`](KeyedValue::native) names a value
    /// column that does not hold its type.
    #[error("`{column}` of `{list}` holds no {ty} value")]
    NativeType {
        /// The list.
        list: String,
        /// The value column.
        column: String,
        /// The type it is read as.
        ty: String,
    },
    /// A keyed moment ([`KeyedType::Timestamp`](crate::KeyedType::Timestamp))
    /// is read from a column of its type alone: it is not read
    /// [`native`](KeyedValue::native).
    #[error("a moment is read from a column of its type: `{0}` is read as text")]
    MomentAsText(String),
}

impl Facts {
    /// The facts of `catalog`, none defined yet.
    pub fn new(catalog: Catalog) -> Self {
        Facts {
            catalog: Arc::new(catalog),
            defined: HashMap::new(),
        }
    }

    /// The catalogue.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// The type of the fact defined on `subject` as `name`, if any.
    pub fn defined(&self, subject: &str, name: &str) -> Option<ValueType> {
        match &**self.defined.get(&(subject.to_owned(), name.to_owned()))? {
            Defined::Calculated(c) => Some(c.ty),
            Defined::Registered(r) => Some(r.ty),
            Defined::Keyed(k) => ValueType::of(&k.field.ty),
        }
    }

    /// The facts defined on `subject`, by name: each one's name, kind and
    /// type, and the field a keyed value reads as, with its choice's labels.
    pub(crate) fn defined_on(&self, subject: &str) -> Vec<DefinedOn<'_>> {
        let mut defined: Vec<_> = self
            .defined
            .iter()
            .filter(|((s, _), _)| s == subject)
            .map(|((_, name), defined)| match &**defined {
                Defined::Calculated(c) => (name.clone(), FactKind::Calculated, c.ty, None),
                Defined::Registered(r) => (name.clone(), FactKind::Registered, r.ty, None),
                Defined::Keyed(k) => (
                    name.clone(),
                    FactKind::Keyed,
                    ValueType::of(&k.field.ty).expect("a keyed value is typed"),
                    Some((&k.field, &k.labels[..])),
                ),
            })
            .collect();
        defined.sort_by(|a, b| a.0.cmp(&b.0));
        defined
    }

    /// Whether `subject` has an owner's keyed value `name`.
    pub(crate) fn owns(&self, subject: &str, name: &str) -> bool {
        matches!(
            self.defined
                .get(&(subject.to_owned(), name.to_owned()))
                .map(|d| &**d),
            Some(Defined::Keyed(k)) if k.owned
        )
    }

    /// Takes away the owner's keyed value `name` of `subject`, if any: a
    /// fact of the same name takes its place. Only before the facts that
    /// may read it are defined: a formula's paths are resolved again when
    /// its SQL is written.
    pub(crate) fn forget_owned(&mut self, subject: &str, name: &str) {
        if self.owns(subject, name) {
            self.defined.remove(&(subject.to_owned(), name.to_owned()));
        }
    }

    fn subject(&self, name: &str) -> Result<&Subject, DefinitionError> {
        self.catalog
            .subject(name)
            .ok_or_else(|| DefinitionError::UnknownSubject(name.to_owned()))
    }

    /// Whether `subject` has a field, a relation or a defined fact `name`.
    pub(crate) fn names(&self, subject: &Subject, name: &str) -> bool {
        subject.field(name).is_some()
            || subject.relation(name).is_some()
            || self
                .defined
                .contains_key(&(subject.name().to_owned(), name.to_owned()))
    }

    fn free(&self, subject: &Subject, name: &str) -> Result<(), DefinitionError> {
        if !is_name(name) || name == "now" {
            return Err(DefinitionError::InvalidName(name.to_owned()));
        }
        let taken = |name: &str| (subject.name().to_owned(), name.to_owned());
        if subject.field(name).is_some() || subject.relation(name).is_some() {
            let (subject, name) = taken(name);
            return Err(DefinitionError::NameTaken { subject, name });
        }
        if self.defined.contains_key(&taken(name)) {
            let (subject, name) = taken(name);
            return Err(DefinitionError::FactTaken { subject, name });
        }
        Ok(())
    }

    /// Defines the calculated fact `name` on `subject`, the value of
    /// `formula` for each of its rows: checked here against the catalogue
    /// — the lists, the fields and their types, the filters — so a formula
    /// that is saved is one that can be computed.
    ///
    /// # Errors
    ///
    /// A [`DefinitionError`] naming the part of the formula refused, or
    /// the name.
    pub fn define(
        &mut self,
        subject: &str,
        name: &str,
        formula: Formula,
    ) -> Result<(), DefinitionError> {
        self.define_at(subject, name, formula)
            .map_err(|placed| placed.1)
    }

    /// [`Facts::define`], the error with where in the fact it is, as a
    /// path into its JSON: `.name`, `.formula.divide[0].aggregate.list`.
    pub(crate) fn define_at(
        &mut self,
        subject: &str,
        name: &str,
        formula: Formula,
    ) -> Result<(), Placed> {
        let anchor = self
            .subject(subject)
            .map_err(|e| Box::new((String::new(), e)))?;
        self.free(anchor, name)
            .map_err(|e| Box::new((".name".to_owned(), e)))?;
        let mut filters = Vec::new();
        let ty = self.formula(anchor, &formula, ".formula", &mut filters)?;
        self.defined.insert(
            (subject.to_owned(), name.to_owned()),
            Arc::new(Defined::Calculated(Calculated {
                formula,
                ty,
                filters,
            })),
        );
        Ok(())
    }

    /// Defines the fact `name` on `subject` as the value `value` reads
    /// from a related key/value list: checked here against the catalogue —
    /// the list, its key and value columns, and the key, a value of its
    /// column's type. A condition reads it as a field of its type, a
    /// list's options its values; an aggregation's field and filter may
    /// name it, its time may not.
    ///
    /// # Errors
    ///
    /// A [`DefinitionError`] naming the part refused, or the name.
    pub fn define_keyed(
        &mut self,
        subject: &str,
        name: &str,
        value: KeyedValue,
    ) -> Result<(), DefinitionError> {
        self.define_keyed_at(subject, name, value, false)
            .map_err(|placed| placed.1)
    }

    /// [`Facts::define_keyed`], an owner's when `owned`, the error with
    /// where in the fact it is: `.name`, `.value.list`, `.value.key`.
    pub(crate) fn define_keyed_at(
        &mut self,
        subject: &str,
        name: &str,
        value: KeyedValue,
        owned: bool,
    ) -> Result<(), Placed> {
        let anchor = self
            .subject(subject)
            .map_err(|e| Box::new((String::new(), e)))?;
        self.free(anchor, name)
            .map_err(|e| Box::new((".name".to_owned(), e)))?;
        let at = |part: &str, e| Box::new((format!(".value.{part}"), e));
        let list = value.list.clone();
        let walk = self.catalog.walk(subject, &list).map_err(|cause| {
            at(
                "list",
                DefinitionError::List {
                    list: list.clone(),
                    cause,
                },
            )
        })?;
        if !walk.is_many() {
            return Err(at("list", DefinitionError::NotAList(list)));
        }
        let many = |r: &Relation| r.cardinality() == Cardinality::OneToMany;
        let hops = walk.hops();
        if hops.iter().filter(|r| many(r)).count() > 1 || !hops.last().is_some_and(|r| many(r)) {
            return Err(at("list", DefinitionError::NotOwnList(list)));
        }
        let element = walk.subject();
        let column = |part: &str, name: &str| {
            element.field(name).ok_or_else(|| {
                at(
                    part,
                    DefinitionError::NotAColumn {
                        list: list.clone(),
                        column: name.to_owned(),
                    },
                )
            })
        };
        let value_column = column("value_column", &value.value_column)?;
        if value.ty == KeyedType::Timestamp && !value.native {
            return Err(at(
                "native",
                DefinitionError::MomentAsText(value.value_column.clone()),
            ));
        }
        if value.native && !native_fits(&value.ty, value_column.ty(), value_column.naive) {
            return Err(at(
                "value_column",
                DefinitionError::NativeType {
                    list: list.clone(),
                    column: value.value_column.clone(),
                    ty: kind_of(&value.ty).to_owned(),
                },
            ));
        }
        let key_type = column("key_column", &value.key_column)?.ty().clone();
        if !key_fits(&value.key, &key_type) {
            return Err(at(
                "key",
                DefinitionError::KeyType {
                    key: value.key.clone(),
                    column: value.key_column.clone(),
                },
            ));
        }
        self.defined.insert(
            (subject.to_owned(), name.to_owned()),
            Arc::new(Defined::Keyed(Box::new(Keyed::new(
                name, value, key_type, owned,
            )))),
        );
        Ok(())
    }

    fn formula(
        &self,
        anchor: &Subject,
        formula: &Formula,
        at: &str,
        filters: &mut Vec<Option<Checked>>,
    ) -> Result<ValueType, Placed> {
        let number = |f: &Formula, at: String, filters: &mut Vec<Option<Checked>>| {
            let ty = self.formula(anchor, f, &at, filters)?;
            match (f, ty) {
                (_, ValueType::Int | ValueType::Double) => Ok(()),
                (Formula::Aggregate(a), ty) => Err(Box::new((
                    format!("{at}.aggregate"),
                    DefinitionError::NotANumber {
                        function: a.function(),
                        list: a.list().to_owned(),
                        ty,
                    },
                ))),
                (Formula::Field(name), ty) => Err(Box::new((
                    format!("{at}.field"),
                    DefinitionError::FieldNotANumber {
                        field: name.clone(),
                        ty,
                    },
                ))),
                _ => unreachable!("arithmetic is a number"),
            }
        };
        match formula {
            Formula::Aggregate(a) => {
                let (ty, filter) = self
                    .aggregation(anchor, a)
                    .map_err(|e| Box::new((format!("{at}.aggregate{}", part_of(a, &e)), e)))?;
                filters.push(filter);
                Ok(ty)
            }
            Formula::Field(name) => self
                .row_field(anchor, name)
                .map_err(|e| Box::new((format!("{at}.field"), e))),
            Formula::Number(n) if n.is_finite() => Ok(ValueType::Double),
            Formula::Number(n) => Err(Box::new((
                format!("{at}.number"),
                DefinitionError::NotFinite(*n),
            ))),
            Formula::Add(l, r)
            | Formula::Subtract(l, r)
            | Formula::Multiply(l, r)
            | Formula::Divide(l, r) => {
                let op = formula.operator().expect("arithmetic");
                number(l, format!("{at}.{op}[0]"), filters)?;
                number(r, format!("{at}.{op}[1]"), filters)?;
                Ok(ValueType::Double)
            }
        }
    }

    /// The type of `name`, a field of a row of `anchor` a formula names:
    /// one of its own columns, of a type a fact has — no relation, no
    /// keyed value and no fact defined.
    fn row_field(&self, anchor: &Subject, name: &str) -> Result<ValueType, DefinitionError> {
        let error = |cause| DefinitionError::Field {
            field: name.to_owned(),
            cause: Box::new(cause),
        };
        let names: Vec<&str> = name.split('.').collect();
        if names.iter().any(|n| n.is_empty()) {
            return Err(error(Cause::Path(PathError::Empty {
                path: name.to_owned(),
            })));
        }
        if names.len() > 1 {
            return Err(error(Cause::Unsupported(
                "a path through a relation, as a field of a formula,",
            )));
        }
        match self.resolve_fact(anchor, &names, true) {
            Ok(Resolved {
                target: Target::Field(field),
                ..
            }) => Ok(ValueType::of(field.ty()).expect("a usable field")),
            Ok(_) | Err((_, Cause::Unsupported(_))) => Err(error(Cause::Unsupported(
                "a fact that is no column, as a field of a formula,",
            ))),
            Err((_, cause)) => Err(error(cause)),
        }
    }

    fn aggregation(
        &self,
        anchor: &Subject,
        a: &Aggregation,
    ) -> Result<(ValueType, Option<Checked>), DefinitionError> {
        let list = a.list().to_owned();
        let walk = self
            .catalog
            .walk(anchor.name(), a.list())
            .map_err(|cause| DefinitionError::List {
                list: list.clone(),
                cause,
            })?;
        if !walk.is_many() {
            return Err(DefinitionError::NotAList(list));
        }
        let element = walk.subject();
        let fact = |path: &str| -> Result<Target<'_>, DefinitionError> {
            let names: Vec<&str> = path.split('.').collect();
            let error = |cause| DefinitionError::Fact {
                list: list.clone(),
                path: path.to_owned(),
                cause: Box::new(cause),
            };
            if names.iter().any(|n| n.is_empty()) {
                return Err(error(Cause::Path(PathError::Empty {
                    path: path.to_owned(),
                })));
            }
            self.resolve_fact(element, &names, true)
                .map(|resolved| resolved.target)
                .map_err(|(_, cause)| error(cause))
        };

        let field = match (a.function(), a.field()) {
            (Function::Count, None) => None,
            (Function::Count, Some(_)) => return Err(DefinitionError::UnexpectedField(list)),
            (function, None) => return Err(DefinitionError::MissingField { function, list }),
            (_, Some(path)) => Some((path, fact(path)?.field().expect("a field or keyed value"))),
        };
        let ty = match (a.function(), field) {
            (Function::Count, _) => ValueType::Int,
            (function, Some((path, field))) => {
                let ty = ValueType::of(field.ty()).expect("a usable field");
                match (function, ty) {
                    (Function::Sum, ValueType::Int) => ValueType::Int,
                    (Function::Sum | Function::Avg, ValueType::Int | ValueType::Double) => {
                        ValueType::Double
                    }
                    (Function::Sum | Function::Avg, ty) => {
                        return Err(DefinitionError::FieldType {
                            function,
                            field: path.to_owned(),
                            ty,
                        })
                    }
                    (_, ty) => ty,
                }
            }
            (_, None) => unreachable!("a field is required"),
        };

        if let Some(window) = a.window() {
            window.check().map_err(DefinitionError::Window)?;
        }
        match (
            a.time(),
            a.window().is_some() || a.function() == Function::Last,
        ) {
            (Some(time), _) => {
                let column = match fact(time)? {
                    Target::Field(field) => Some(field),
                    _ => None,
                };
                if !column.is_some_and(|f| matches!(f.ty(), FieldType::Timestamp | FieldType::Date))
                {
                    return Err(DefinitionError::TimeType(time.to_owned()));
                }
            }
            (None, true) => return Err(DefinitionError::MissingTime(list)),
            (None, false) => {}
        }

        let filter = a
            .condition()
            .map(|source| expr::check(self, element, Scope::Filter, source))
            .transpose()
            .map_err(|error| DefinitionError::Filter {
                list: list.clone(),
                error: Box::new(error),
            })?;
        Ok((ty, filter))
    }

    /// Registers `function` as the fact `name` of `subject`, of type `ty`:
    /// computed, for a row, from the values of `inputs` — fact paths from
    /// the subject (its fields, through many-to-one relations, and its
    /// calculated facts), in order. It returns a value of `ty`, or null.
    ///
    /// The rare calculation no aggregation makes. The inputs are read in
    /// the same query as every other fact, and the function runs in memory
    /// for each row, so a condition over the fact is never computed in the
    /// database.
    ///
    /// It is a pure function of its inputs: no clock, and nothing else
    /// read. A sweep reads a row again when one of them may have changed,
    /// and cannot know of anything else. Nor can it know that the function
    /// itself changed: say so with
    /// [`Builder::revision`](crate::engine::Builder::revision), or a rule
    /// that reads the fact reads every row at each tick.
    ///
    /// # Errors
    ///
    /// A [`DefinitionError`] naming the subject, the name or the input
    /// refused.
    pub fn register_fact<F>(
        &mut self,
        subject: &str,
        name: &str,
        ty: ValueType,
        inputs: &[&str],
        function: F,
    ) -> Result<(), DefinitionError>
    where
        F: Fn(&[Value]) -> Value + Send + Sync + 'static,
    {
        let anchor = self.subject(subject)?;
        self.free(anchor, name)?;
        for input in inputs {
            let names: Vec<&str> = input.split('.').collect();
            let error = |cause| DefinitionError::Input {
                input: (*input).to_owned(),
                cause: Box::new(cause),
            };
            if names.iter().any(|n| n.is_empty()) {
                return Err(error(Cause::Path(PathError::Empty {
                    path: (*input).to_owned(),
                })));
            }
            match self.resolve_fact(anchor, &names, false) {
                Ok(Resolved {
                    target: Target::Registered(_),
                    ..
                }) => {
                    return Err(error(Cause::Unsupported(
                        "a registered fact, as another's input,",
                    )))
                }
                Ok(_) => {}
                Err((_, cause)) => return Err(error(cause)),
            }
        }
        self.defined.insert(
            (subject.to_owned(), name.to_owned()),
            Arc::new(Defined::Registered(Registered {
                ty,
                inputs: inputs.iter().map(|i| (*i).to_owned()).collect(),
                function: Arc::new(function),
            })),
        );
        Ok(())
    }

    /// Resolves the fact path `names` from `root`: many-to-one relations,
    /// then a field, a keyed value or, unless `fields` alone — what the
    /// database reads — a defined fact. The error names the segment, by
    /// index.
    pub(crate) fn resolve_fact(
        &self,
        root: &Subject,
        names: &[&str],
        fields: bool,
    ) -> Result<Resolved<'_>, (usize, Cause)> {
        let path = names.join(".");
        let root = self
            .catalog
            .subject(root.name())
            .expect("a subject of the catalogue");
        let (last, walk) = names.split_last().expect("a path has a name");
        let mut subject = root;
        let mut hops = Vec::with_capacity(walk.len());
        for (i, segment) in walk.iter().enumerate() {
            let Some(relation) = subject.relation(segment) else {
                let (p, s, seg) = (
                    path.clone(),
                    subject.name().to_owned(),
                    (*segment).to_owned(),
                );
                let cause = if subject.field(segment).is_some()
                    || self.defined.contains_key(&(s.clone(), seg.clone()))
                {
                    PathError::NotARelation {
                        path: p,
                        subject: s,
                        segment: seg,
                    }
                } else {
                    PathError::Missing {
                        path: p,
                        subject: s,
                        segment: seg,
                    }
                };
                return Err((i, Cause::Path(cause)));
            };
            if relation.cardinality() == Cardinality::OneToMany {
                return Err((
                    i,
                    Cause::Many {
                        path,
                        relation: relation.name().to_owned(),
                    },
                ));
            }
            hops.push(relation);
            subject = self
                .catalog
                .subject(relation.target())
                .expect("a relation leads to a subject");
        }

        let at = names.len() - 1;
        let target = if let Some(field) = subject.field(last) {
            if ValueType::of(field.ty()).is_none() {
                let ty = match field.ty() {
                    FieldType::Other(t) => t.clone(),
                    _ => "json".to_owned(),
                };
                return Err((at, Cause::Unusable { path, ty }));
            }
            Target::Field(field)
        } else {
            match self
                .defined
                .get(&(subject.name().to_owned(), (*last).to_owned()))
                .map(|d| &**d)
            {
                Some(Defined::Calculated(c)) if !fields => Target::Calculated(c),
                Some(Defined::Registered(r)) if !fields => Target::Registered(r),
                Some(Defined::Keyed(k)) => Target::Keyed(k),
                Some(_) => {
                    return Err((
                        at,
                        Cause::Unsupported("a calculated or registered fact, in a filter,"),
                    ))
                }
                None => {
                    let (p, s, seg) = (path.clone(), subject.name().to_owned(), (*last).to_owned());
                    let cause = if subject.relation(last).is_some() {
                        PathError::NotAField {
                            path: p,
                            subject: s,
                            segment: seg,
                        }
                    } else {
                        PathError::Missing {
                            path: p,
                            subject: s,
                            segment: seg,
                        }
                    };
                    return Err((at, Cause::Path(cause)));
                }
            }
        };
        Ok(Resolved {
            hops,
            subject,
            target,
        })
    }
}

/// Where in an aggregation `error` is: `.list`, `.field`, `.time`,
/// `.window` or `.filter`.
fn part_of(a: &Aggregation, error: &DefinitionError) -> &'static str {
    match error {
        DefinitionError::List { .. } | DefinitionError::NotAList(_) => ".list",
        DefinitionError::MissingField { .. }
        | DefinitionError::UnexpectedField(_)
        | DefinitionError::FieldType { .. } => ".field",
        DefinitionError::Fact { path, .. } if a.field() == Some(path.as_str()) => ".field",
        DefinitionError::Fact { .. }
        | DefinitionError::MissingTime(_)
        | DefinitionError::TimeType(_) => ".time",
        DefinitionError::Window(_) => ".window",
        DefinitionError::Filter { .. } => ".filter",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use crate::catalog::tests::sample;
    use crate::{
        Aggregation, Cause, DefinitionError, Facts, Formula, Function, PathError, Value, ValueType,
        Window,
    };

    fn define(formula: impl Into<Formula>) -> Result<(), DefinitionError> {
        Facts::new(sample()).define("customers", "fact", formula.into())
    }

    #[test]
    fn a_calculated_fact_is_typed_by_its_formula() {
        let mut facts = Facts::new(sample());
        let orders = "orders_by_customer";
        let month = |a: Aggregation| a.within(Window::Days(30)).by("placed_at");
        for (name, formula, ty) in [
            (
                "paid",
                Formula::from(month(Aggregation::count(orders).filter("status == 'paid'"))),
                ValueType::Int,
            ),
            (
                "spent",
                Aggregation::sum(orders, "total").into(),
                ValueType::Double,
            ),
            (
                "average",
                Aggregation::avg(orders, "total").into(),
                ValueType::Double,
            ),
            (
                "first",
                Aggregation::min(orders, "placed_at").into(),
                ValueType::Timestamp,
            ),
            (
                "best",
                Aggregation::max(orders, "status").into(),
                ValueType::String,
            ),
            (
                "latest",
                Aggregation::last(orders, "total").by("placed_at").into(),
                ValueType::Double,
            ),
            (
                "ids",
                Aggregation::sum(orders, "customer_id").into(),
                ValueType::Int,
            ),
            (
                "ratio",
                Formula::from(Aggregation::count(orders))
                    / Formula::from(Aggregation::count(orders)),
                ValueType::Double,
            ),
        ] {
            facts.define("customers", name, formula).unwrap();
            assert_eq!(facts.defined("customers", name), Some(ty), "{name}");
        }
        let walked =
            Aggregation::count("customers_by_district.orders_by_customer").filter("customer.vip");
        facts
            .define("districts", "vip_orders", walked.into())
            .unwrap();
        assert_eq!(
            facts.defined("districts", "vip_orders"),
            Some(ValueType::Int)
        );
        assert_eq!(facts.defined("customers", "nothing"), None);
    }

    #[test]
    fn a_list_that_is_not_there_is_named() {
        let err = define(Aggregation::sum("purchases", "total")).unwrap_err();
        assert_eq!(
            err,
            DefinitionError::List {
                list: "purchases".into(),
                cause: PathError::Missing {
                    path: "purchases".into(),
                    subject: "customers".into(),
                    segment: "purchases".into(),
                },
            }
        );
        assert_eq!(
            err.to_string(),
            "the list `purchases`: `purchases`: `customers` has no field or relation `purchases`"
        );
        assert_eq!(
            define(Aggregation::count("district")),
            Err(DefinitionError::NotAList("district".into()))
        );
        assert!(matches!(
            define(Aggregation::count("name")),
            Err(DefinitionError::List {
                cause: PathError::NotARelation { .. },
                ..
            })
        ));
    }

    #[test]
    fn the_field_and_the_time_are_facts_of_a_row_of_the_list_of_a_type_the_function_takes() {
        assert!(matches!(
            define(Aggregation::sum("orders_by_customer", "price")),
            Err(DefinitionError::Fact { path, .. }) if path == "price"
        ));
        assert_eq!(
            define(Aggregation::sum("orders_by_customer", "status")),
            Err(DefinitionError::FieldType {
                function: Function::Sum,
                field: "status".into(),
                ty: ValueType::String,
            })
        );
        assert!(matches!(
            define(Aggregation::avg("orders_by_customer", "customer.notes")),
            Err(DefinitionError::Fact { cause, .. }) if matches!(*cause, Cause::Unusable { .. })
        ));
        assert_eq!(
            define(
                Aggregation::count("orders_by_customer")
                    .within(Window::Hours(24))
                    .by("total")
            ),
            Err(DefinitionError::TimeType("total".into()))
        );
        assert!(define(
            Aggregation::count("orders_by_customer")
                .within(Window::Days(7))
                .by("customer.birthday")
        )
        .is_ok());
        assert!(matches!(
            define(
                Aggregation::count("orders_by_customer")
                    .within(Window::SameWeekday(0))
                    .by("placed_at")
            ),
            Err(DefinitionError::Window(_))
        ));
    }

    #[test]
    fn a_filter_is_a_condition_the_database_computes() {
        let err = define(Aggregation::count("orders_by_customer").filter("status == 'payed'"))
            .unwrap_err();
        let DefinitionError::Filter { list, error } = &err else {
            panic!("{err:?}")
        };
        assert_eq!(list, "orders_by_customer");
        assert_eq!(error.position().column(), 11);
        assert!(matches!(error.cause(), Cause::NotAValue { .. }));
        assert_eq!(
            err.to_string(),
            "the filter over `orders_by_customer`, 1:11: `payed` is not a value of `status`: it is one of open, paid, shipped"
        );
        let err = define(Aggregation::count("orders_by_customer").filter("total * 2.0 > 10.0"))
            .unwrap_err();
        assert!(
            matches!(&err, DefinitionError::Filter { error, .. } if *error.cause() == Cause::NotInDatabase)
        );
    }

    #[test]
    fn arithmetic_takes_numbers() {
        let latest = Aggregation::last("orders_by_customer", "status").by("placed_at");
        assert_eq!(
            define(Formula::from(latest) + 1.0),
            Err(DefinitionError::NotANumber {
                function: Function::Last,
                list: "orders_by_customer".into(),
                ty: ValueType::String,
            })
        );
        assert!(matches!(
            define(Formula::from(Aggregation::count("orders_by_customer")) * f64::NAN),
            Err(DefinitionError::NotFinite(_))
        ));
    }

    #[test]
    fn a_field_of_the_row_is_one_of_its_own_columns() {
        let mut facts = Facts::new(sample());
        let at = |facts: &mut Facts, formula: Formula| {
            facts
                .define_at("orders", "fact", formula)
                .map(|()| facts.defined("orders", "fact"))
        };
        let spent = || Formula::from(Aggregation::count("customer.orders_by_customer"));
        assert_eq!(
            at(&mut facts, Formula::field("total") - spent()),
            Ok(Some(ValueType::Double))
        );
        assert_eq!(
            at(&mut Facts::new(sample()), Formula::field("status")),
            Ok(Some(ValueType::String))
        );
        let (part, error) =
            *at(&mut Facts::new(sample()), spent() - Formula::field("totl")).unwrap_err();
        assert_eq!(part, ".formula.subtract[1].field");
        assert!(
            matches!(&error, DefinitionError::Field { field, cause }
                if field == "totl" && matches!(**cause, Cause::Path(PathError::Missing { .. }))),
            "{error:?}"
        );
        assert_eq!(
            error.to_string(),
            "the field `totl` of the row: `totl`: `orders` has no field or relation `totl`"
        );
        let (part, error) =
            *at(&mut Facts::new(sample()), Formula::field("status") * 2.0).unwrap_err();
        assert_eq!(part, ".formula.multiply[0].field");
        assert_eq!(
            error,
            DefinitionError::FieldNotANumber {
                field: "status".into(),
                ty: ValueType::String,
            }
        );
        for name in ["customer.vip", "customer", "", "customer_id."] {
            let (part, error) = *at(&mut Facts::new(sample()), Formula::field(name)).unwrap_err();
            assert_eq!(part, ".formula.field", "{name}");
            assert!(matches!(error, DefinitionError::Field { .. }), "{error:?}");
        }
    }

    #[test]
    fn a_window_and_last_need_the_time_of_a_row() {
        let orders = "orders_by_customer";
        assert_eq!(
            define(Aggregation::count(orders).within(Window::Days(1))),
            Err(DefinitionError::MissingTime(orders.into()))
        );
        assert_eq!(
            define(Aggregation::last(orders, "total")),
            Err(DefinitionError::MissingTime(orders.into()))
        );
        assert_eq!(
            define(Aggregation::sum(orders, "status"))
                .unwrap_err()
                .to_string(),
            "sum does not take `status`, a string"
        );
    }

    #[test]
    fn a_name_is_a_name_and_free() {
        let mut facts = Facts::new(sample());
        let count = || Formula::from(Aggregation::count("orders_by_customer"));
        assert_eq!(
            facts.define("customers", "orders count", count()),
            Err(DefinitionError::InvalidName("orders count".into()))
        );
        assert_eq!(
            facts.define("customers", "now", count()),
            Err(DefinitionError::InvalidName("now".into()))
        );
        for taken in ["name", "district", "orders_by_customer"] {
            assert!(matches!(
                facts.define("customers", taken, count()),
                Err(DefinitionError::NameTaken { .. })
            ));
        }
        facts.define("customers", "orders", count()).unwrap();
        assert!(matches!(
            facts.define("customers", "orders", count()),
            Err(DefinitionError::FactTaken { .. })
        ));
        assert_eq!(
            facts.define("payouts", "x", count()),
            Err(DefinitionError::UnknownSubject("payouts".into()))
        );
    }

    #[test]
    fn a_registered_fact_reads_facts_of_its_subject() {
        let mut facts = Facts::new(sample());
        facts
            .define(
                "customers",
                "spent",
                Aggregation::sum("orders_by_customer", "total").into(),
            )
            .unwrap();
        facts
            .register_fact(
                "customers",
                "tier",
                ValueType::String,
                &["spent", "district.name"],
                |_| Value::Null,
            )
            .unwrap();
        assert_eq!(facts.defined("customers", "tier"), Some(ValueType::String));
        assert!(facts.check("orders", "customer.tier == 'gold'").is_ok());
        assert!(matches!(
            facts.register_fact("customers", "bad", ValueType::Int, &["district.size"], |_| Value::Null),
            Err(DefinitionError::Input { input, .. }) if input == "district.size"
        ));
        assert!(matches!(
            facts.register_fact("customers", "again", ValueType::Int, &["tier"], |_| Value::Null),
            Err(DefinitionError::Input { cause, .. }) if matches!(*cause, Cause::Unsupported(_))
        ));
        assert!(matches!(
            facts.register_fact("customers", "tier", ValueType::Int, &[], |_| Value::Null),
            Err(DefinitionError::FactTaken { .. })
        ));
    }

    #[test]
    fn a_filter_reads_fields_alone() {
        let mut facts = Facts::new(sample());
        facts
            .define(
                "customers",
                "spent",
                Aggregation::sum("orders_by_customer", "total").into(),
            )
            .unwrap();
        let err = facts
            .define(
                "districts",
                "big",
                Aggregation::count("customers_by_district")
                    .filter("spent > 10.0")
                    .into(),
            )
            .unwrap_err();
        assert!(
            matches!(&err, DefinitionError::Filter { error, .. } if matches!(error.cause(), Cause::Unsupported(_)))
        );
    }

    fn keyed(ty: crate::KeyedType) -> crate::KeyedValue {
        crate::KeyedValue::new(
            "customer_values_by_customer",
            "field_id",
            "6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c",
            "value",
            ty,
        )
    }

    #[test]
    fn a_keyed_value_is_typed_as_declared_and_read_by_conditions_and_filters() {
        use crate::catalog::tests::with_values;
        use crate::KeyedType;
        let mut facts = Facts::new(with_values());
        facts
            .define_keyed(
                "customers",
                "tier",
                keyed(KeyedType::List(vec!["gold".into(), "silver".into()])),
            )
            .unwrap();
        facts
            .define_keyed("customers", "visits", keyed(KeyedType::Integer))
            .unwrap();
        let mut express = keyed(KeyedType::Boolean);
        express.list = "order_values_by_order".into();
        express.key = "3".into();
        facts.define_keyed("orders", "express", express).unwrap();
        assert_eq!(facts.defined("customers", "tier"), Some(ValueType::String));
        assert_eq!(facts.defined("customers", "visits"), Some(ValueType::Int));
        assert!(facts
            .check("orders", "customer.tier == 'gold' && customer.visits > 2")
            .is_ok());
        let err = facts.check("customers", "tier == 'bronze'").unwrap_err();
        assert!(matches!(err.cause(), Cause::NotAValue { .. }), "{err}");
        facts
            .define(
                "customers",
                "express_orders",
                Aggregation::count("orders_by_customer")
                    .filter("express")
                    .into(),
            )
            .unwrap();
        facts
            .define(
                "districts",
                "visits",
                Aggregation::sum("customers_by_district", "visits").into(),
            )
            .unwrap();
        let err = facts
            .define(
                "customers",
                "last_express",
                Aggregation::last("orders_by_customer", "total")
                    .by("express")
                    .into(),
            )
            .unwrap_err();
        assert_eq!(err, DefinitionError::TimeType("express".into()));
    }

    #[test]
    fn a_native_keyed_value_names_a_column_of_its_type() {
        use crate::catalog::tests::with_values;
        use crate::{KeyedChoice, KeyedType};
        let facts = Facts::new(with_values());
        let define = |value| facts.clone().define_keyed("customers", "x", value);
        // `value` is text: a text, or an option, read as it is.
        assert!(define(keyed(KeyedType::Text).native()).is_ok());
        let choice = KeyedType::Choice(vec![KeyedChoice::new("a", "A")]);
        assert!(define(keyed(choice).native()).is_ok());
        assert_eq!(
            define(keyed(KeyedType::Integer).native()),
            Err(DefinitionError::NativeType {
                list: "customer_values_by_customer".into(),
                column: "value".into(),
                ty: "integer".into(),
            })
        );
        assert_eq!(
            define(keyed(KeyedType::Timestamp).native())
                .unwrap_err()
                .to_string(),
            "`value` of `customer_values_by_customer` holds no moment value"
        );
        // A moment is never parsed from text.
        assert_eq!(
            define(keyed(KeyedType::Timestamp)),
            Err(DefinitionError::MomentAsText("value".into()))
        );
        let placed = facts
            .clone()
            .define_keyed_at("customers", "x", keyed(KeyedType::Timestamp), true)
            .unwrap_err();
        assert_eq!(placed.0, ".value.native");
        // A customer's own id is an integer, which a number is read from.
        let mut id = keyed(KeyedType::Decimal).native();
        id.value_column = "customer_id".into();
        assert!(define(id).is_ok());
    }

    #[test]
    fn a_choice_is_an_enum_of_its_values_and_whether_a_row_is_there_a_boolean() {
        use crate::catalog::tests::with_values;
        use crate::{FieldType, KeyedChoice, KeyedType};
        let mut facts = Facts::new(with_values());
        let tier = KeyedType::Choice(vec![
            KeyedChoice::new("g", "Gold"),
            KeyedChoice::new("s", "Silver"),
            KeyedChoice::new("g", "Gold again"),
        ]);
        facts
            .define_keyed("customers", "tier", keyed(tier))
            .unwrap();
        facts
            .define_keyed("customers", "noted", keyed(KeyedType::Present))
            .unwrap();
        assert!(facts.check("customers", "tier == 'g' && noted").is_ok());
        let err = facts.check("customers", "tier == 'Gold'").unwrap_err();
        assert!(matches!(err.cause(), Cause::NotAValue { .. }), "{err}");
        let listed = |name: &str| {
            facts
                .defined_on("customers")
                .into_iter()
                .find(|d| d.0 == name)
                .and_then(|d| d.3)
                .map(|(field, labels)| (field.ty().clone(), field.nullable(), labels.to_vec()))
                .unwrap()
        };
        assert_eq!(
            listed("tier"),
            (
                FieldType::Enum {
                    name: "tier".into(),
                    values: vec!["g".into(), "s".into()]
                },
                true,
                vec!["Gold".into(), "Silver".into()]
            )
        );
        assert_eq!(listed("noted"), (FieldType::Boolean, false, vec![]));
    }

    #[test]
    fn a_keyed_value_reads_a_list_of_the_subject_by_a_key_of_its_column() {
        use crate::catalog::tests::with_values;
        use crate::KeyedType;
        let facts = Facts::new(with_values());
        let define =
            |subject: &str, name: &str, value| facts.clone().define_keyed(subject, name, value);
        assert!(matches!(
            define("customers", "name", keyed(KeyedType::Text)),
            Err(DefinitionError::NameTaken { .. })
        ));
        let mut value = keyed(KeyedType::Text);
        value.list = "district".into();
        assert_eq!(
            define("customers", "x", value),
            Err(DefinitionError::NotAList("district".into()))
        );
        let mut value = keyed(KeyedType::Text);
        value.value_column = "amount".into();
        assert_eq!(
            define("customers", "x", value).unwrap_err().to_string(),
            "`amount` is no column of a row of `customer_values_by_customer`"
        );
        let mut value = keyed(KeyedType::Text);
        value.key = "7".into();
        assert_eq!(
            define("customers", "x", value),
            Err(DefinitionError::KeyType {
                key: "7".into(),
                column: "field_id".into()
            })
        );
        let placed = facts
            .clone()
            .define_keyed_at(
                "customers",
                "x",
                {
                    let mut v = keyed(KeyedType::Text);
                    v.key_column = "nope".into();
                    v
                },
                true,
            )
            .unwrap_err();
        assert_eq!(placed.0, ".value.key_column");
    }
}
