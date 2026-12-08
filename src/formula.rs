use crate::Window;
use serde::{Deserialize, Serialize};
use std::{fmt, ops};

/// What an [`Aggregation`] makes of the rows of its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "AggregateFunction"))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Function {
    /// How many rows: an `int`, 0 for none.
    Count,
    /// The sum of a numeric field: an `int` over an integer field, a
    /// `double` otherwise; 0 for no rows.
    Sum,
    /// The average of a numeric field: a `double`, null for no rows.
    Avg,
    /// The least value of a field, null for no rows. A string is compared
    /// by its code points, as a condition compares it.
    Min,
    /// The greatest value of a field, null for no rows.
    Max,
    /// The field of the latest row by the aggregation's time, null for no
    /// rows.
    Last,
}

impl fmt::Display for Function {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Function::Count => "count",
            Function::Sum => "sum",
            Function::Avg => "avg",
            Function::Min => "min",
            Function::Max => "max",
            Function::Last => "last",
        })
    }
}

/// An aggregation over a related list, stored as data: a [`Function`] of
/// the rows a list path reaches from its subject (`orders_by_customer`),
/// of a field of theirs, the rows a filter keeps, within a window of their
/// time — the one field that dates a row, which a window and `last` go by
/// ([`Aggregation::by`]).
///
/// ```
/// use magic_automations::{Aggregation, Window};
///
/// // A customer's paid orders in the last 30 days, and what they came to.
/// let paid = Aggregation::count("orders_by_customer")
///     .filter("status == 'paid'")
///     .within(Window::Days(30))
///     .by("placed_at");
/// let spent = Aggregation::sum("orders_by_customer", "total")
///     .within(Window::Days(30))
///     .by("placed_at");
/// // The total of the latest one.
/// let latest = Aggregation::last("orders_by_customer", "total").by("placed_at");
/// # let _ = (paid, spent, latest);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(deny_unknown_fields)]
pub struct Aggregation {
    /// What it makes of the rows.
    function: Function,
    /// The relation path, from the subject, to the rows it aggregates.
    list: String,
    /// The fact path, from a row of the list, of what it aggregates; none
    /// for a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    /// A CEL condition about a row of the list, which the rows it keeps
    /// hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    filter: Option<String>,
    /// How far back it looks, by the time of a row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<Window>,
    /// The fact path, from a row of the list, of the time the window and
    /// `last` go by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    time: Option<String>,
}

impl Aggregation {
    fn new(function: Function, list: &str, field: Option<&str>) -> Self {
        Aggregation {
            function,
            list: list.to_owned(),
            field: field.map(str::to_owned),
            filter: None,
            window: None,
            time: None,
        }
    }

    /// How many rows `list` reaches.
    pub fn count(list: &str) -> Self {
        Self::new(Function::Count, list, None)
    }

    /// The sum of `field` over the rows `list` reaches.
    pub fn sum(list: &str, field: &str) -> Self {
        Self::new(Function::Sum, list, Some(field))
    }

    /// The average of `field` over the rows `list` reaches.
    pub fn avg(list: &str, field: &str) -> Self {
        Self::new(Function::Avg, list, Some(field))
    }

    /// The least `field` of the rows `list` reaches.
    pub fn min(list: &str, field: &str) -> Self {
        Self::new(Function::Min, list, Some(field))
    }

    /// The greatest `field` of the rows `list` reaches.
    pub fn max(list: &str, field: &str) -> Self {
        Self::new(Function::Max, list, Some(field))
    }

    /// The `field` of the latest row `list` reaches, by its time
    /// ([`Aggregation::by`]).
    pub fn last(list: &str, field: &str) -> Self {
        Self::new(Function::Last, list, Some(field))
    }

    /// Keeps only the rows `condition` holds of: a CEL condition about a
    /// row of the list, computed in the database — its fields, and those of
    /// the rows its many-to-one relations reach.
    pub fn filter(mut self, condition: &str) -> Self {
        self.filter = Some(condition.to_owned());
        self
    }

    /// Keeps only the rows whose time ([`Aggregation::by`]) is within
    /// `window`.
    pub fn within(mut self, window: Window) -> Self {
        self.window = Some(window);
        self
    }

    /// Dates a row of the list by `time`, a fact path from it to a
    /// timestamp or date field: what the window and `last` go by.
    pub fn by(mut self, time: &str) -> Self {
        self.time = Some(time.to_owned());
        self
    }

    /// What it makes of the rows.
    pub fn function(&self) -> Function {
        self.function
    }

    /// The relation path, from the subject, to the rows it aggregates.
    pub fn list(&self) -> &str {
        &self.list
    }

    /// The fact path, from a row of the list, of what it aggregates; none
    /// for a count.
    pub fn field(&self) -> Option<&str> {
        self.field.as_deref()
    }

    /// The condition a row is kept by, if any.
    pub fn condition(&self) -> Option<&str> {
        self.filter.as_deref()
    }

    /// The window, if any.
    pub fn window(&self) -> Option<Window> {
        self.window
    }

    /// The fact path, from a row of the list, of the time the window and
    /// `last` go by.
    pub fn time(&self) -> Option<&str> {
        self.time.as_deref()
    }
}

/// A calculated fact's formula, stored as data: aggregations, the row's own
/// fields, numbers, and arithmetic between them — no other language. Built
/// with `+`, `-`, `*` and `/`; a division by zero has no value (null).
///
/// ```
/// use magic_automations::{Aggregation, Formula, Window};
///
/// let spent = |window| Aggregation::sum("orders_by_customer", "total").within(window).by("placed_at");
/// let (month, weekday) = (spent(Window::Days(30)), spent(Window::SameWeekday(4)));
/// // This month's spend against the average of the same weekday in the last four weeks.
/// let ratio = Formula::from(month) / (Formula::from(weekday) / 4.0);
/// // What a customer may still spend: two columns of its own row.
/// let left = Formula::field("credit_limit") - Formula::field("balance");
/// # let _ = (ratio, left);
/// ```
// Read through `FormulaShape`, which holds how its JSON reads.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Formula {
    /// An aggregation's value.
    Aggregate(Aggregation),
    /// A field of the subject's row, by its name: one of its own columns,
    /// of a type a fact has — a number, where arithmetic takes it.
    Field(String),
    /// A number.
    Number(f64),
    /// The sum of two.
    Add(Box<Formula>, Box<Formula>),
    /// The first less the second.
    Subtract(Box<Formula>, Box<Formula>),
    /// The product of two.
    Multiply(Box<Formula>, Box<Formula>),
    /// The first divided by the second; null when the second is zero.
    Divide(Box<Formula>, Box<Formula>),
}

impl Formula {
    /// The field `name` of the subject's row: one of its own columns.
    pub fn field(name: impl Into<String>) -> Self {
        Formula::Field(name.into())
    }

    /// Its operator, as its JSON names it (`add`, `subtract`, `multiply`,
    /// `divide`); none for an aggregation, a field or a number.
    pub(crate) fn operator(&self) -> Option<&'static str> {
        match self {
            Formula::Add(..) => Some("add"),
            Formula::Subtract(..) => Some("subtract"),
            Formula::Multiply(..) => Some("multiply"),
            Formula::Divide(..) => Some("divide"),
            Formula::Aggregate(_) | Formula::Field(_) | Formula::Number(_) => None,
        }
    }

    /// How many aggregations, fields and numbers it is made of.
    pub(crate) fn terms(&self) -> usize {
        match self {
            Formula::Aggregate(_) | Formula::Field(_) | Formula::Number(_) => 1,
            Formula::Add(l, r)
            | Formula::Subtract(l, r)
            | Formula::Multiply(l, r)
            | Formula::Divide(l, r) => l.terms() + r.terms(),
        }
    }

    /// The aggregations it is made of, in order.
    pub fn aggregations(&self) -> Vec<&Aggregation> {
        let mut found = Vec::new();
        self.collect(&mut found);
        found
    }

    /// The fields of the subject's row it names, in order.
    pub fn fields(&self) -> Vec<&str> {
        match self {
            Formula::Field(name) => vec![name.as_str()],
            Formula::Aggregate(_) | Formula::Number(_) => Vec::new(),
            Formula::Add(l, r)
            | Formula::Subtract(l, r)
            | Formula::Multiply(l, r)
            | Formula::Divide(l, r) => {
                let mut found = l.fields();
                found.extend(r.fields());
                found
            }
        }
    }

    fn collect<'a>(&'a self, found: &mut Vec<&'a Aggregation>) {
        match self {
            Formula::Aggregate(a) => found.push(a),
            Formula::Field(_) | Formula::Number(_) => {}
            Formula::Add(l, r)
            | Formula::Subtract(l, r)
            | Formula::Multiply(l, r)
            | Formula::Divide(l, r) => {
                l.collect(found);
                r.collect(found);
            }
        }
    }
}

/// [`Formula`], as its JSON is read.
#[derive(Deserialize)]
#[serde(remote = "Formula", rename_all = "snake_case")]
enum FormulaShape {
    Aggregate(Aggregation),
    Field(String),
    Number(f64),
    Add(Box<Formula>, Box<Formula>),
    Subtract(Box<Formula>, Box<Formula>),
    Multiply(Box<Formula>, Box<Formula>),
    Divide(Box<Formula>, Box<Formula>),
}

impl<'de> Deserialize<'de> for Formula {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Shape(#[serde(with = "FormulaShape")] Formula);
        crate::strict::externally_tagged(
            deserializer,
            &[
                "aggregate",
                "field",
                "number",
                "add",
                "subtract",
                "multiply",
                "divide",
            ],
            |json| serde_path_to_error::deserialize(json).map(|Shape(f)| f),
        )
    }
}

impl From<Aggregation> for Formula {
    fn from(value: Aggregation) -> Self {
        Formula::Aggregate(value)
    }
}

impl From<f64> for Formula {
    fn from(value: f64) -> Self {
        Formula::Number(value)
    }
}

macro_rules! arithmetic {
    ($trait:ident, $method:ident, $variant:ident) => {
        impl<T: Into<Formula>> ops::$trait<T> for Formula {
            type Output = Formula;

            fn $method(self, rhs: T) -> Formula {
                Formula::$variant(Box::new(self), Box::new(rhs.into()))
            }
        }
    };
}

arithmetic!(Add, add, Add);
arithmetic!(Sub, sub, Subtract);
arithmetic!(Mul, mul, Multiply);
arithmetic!(Div, div, Divide);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arithmetic_builds_a_formula_of_its_aggregations() {
        let a = Aggregation::count("orders_by_customer");
        let b = Aggregation::sum("orders_by_customer", "total");
        let f = (Formula::from(a.clone()) + 1.0) * Formula::from(b.clone()) / 2.0
            - Formula::Number(3.0);
        assert_eq!(f.aggregations(), [&a, &b]);
        assert!(matches!(f, Formula::Subtract(..)));
    }

    #[test]
    fn an_aggregation_is_its_parts() {
        let a = Aggregation::last("orders_by_customer", "total")
            .filter("status == 'paid'")
            .within(Window::Hours(24))
            .by("placed_at");
        assert_eq!(a.function(), Function::Last);
        assert_eq!(a.list(), "orders_by_customer");
        assert_eq!(a.field(), Some("total"));
        assert_eq!(a.condition(), Some("status == 'paid'"));
        assert_eq!(a.window(), Some(Window::Hours(24)));
        assert_eq!(a.time(), Some("placed_at"));
        assert_eq!(Aggregation::count("x").field(), None);
        assert_eq!(Function::Avg.to_string(), "avg");
    }

    #[test]
    fn a_formula_is_stored_as_data() {
        let f = Formula::from(
            Aggregation::count("orders_by_customer")
                .filter("status == 'paid'")
                .within(Window::Days(30))
                .by("placed_at"),
        ) / 4.0;
        let json = serde_json::to_value(&f).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"divide": [
                {"aggregate": {
                    "function": "count",
                    "list": "orders_by_customer",
                    "filter": "status == 'paid'",
                    "window": "30d",
                    "time": "placed_at"
                }},
                {"number": 4.0}
            ]})
        );
        assert_eq!(serde_json::from_value::<Formula>(json).unwrap(), f);
        assert!(serde_json::from_value::<Window>(serde_json::json!("30x")).is_err());
    }

    #[test]
    fn a_field_of_the_row_is_a_term() {
        let f = Formula::field("total_volume_sum") - Formula::field("calculated_total_volume_sum");
        let json = serde_json::to_value(&f).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"subtract": [
                {"field": "total_volume_sum"},
                {"field": "calculated_total_volume_sum"}
            ]})
        );
        assert_eq!(serde_json::from_value::<Formula>(json).unwrap(), f);
        assert_eq!(
            f.fields(),
            ["total_volume_sum", "calculated_total_volume_sum"]
        );
        assert!(f.aggregations().is_empty());
        assert_eq!(f.terms(), 2);
        let wrong = serde_json::from_value::<Formula>(serde_json::json!({"field": 1}));
        assert!(wrong.is_err());
    }
}
