//! What a condition reads: the tables, as the tree of joins that reaches
//! each from a row of its subject; and the statements that walk it back,
//! from what changed to the rows of the subject it concerns.

use crate::facts::{Resolved, Target};
use crate::keyed::KeyedValue;
use crate::model::{Field, FieldType, Relation, Subject};
use crate::query::source;
use crate::sql::{self, ident, Bind, Binds, Statement};
use crate::value::{clamped, micros};
use crate::{Error, Facts, Query, Value, ValueType};
use std::collections::BTreeSet;
use std::time::SystemTime;

/// The tables a condition reads, as the tree of joins that reaches each from
/// a row of its subject: node 0 is the subject, and a node's parent comes
/// before it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Sources {
    pub(crate) nodes: Vec<Source>,
    /// What each defined fact it reads is, as data, by the path it is read
    /// at: of a registered one, its path alone.
    pub(crate) formulas: Vec<String>,
    /// Whether any is a registered fact, which is no data.
    pub(crate) registered: bool,
}

/// One place a table is read at: a table read through two relations is two.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Source {
    /// The node it is joined from; none for the subject.
    pub(crate) parent: Option<usize>,
    pub(crate) subject: String,
    /// Its columns the parent joins it by: what a change of it is noted by.
    /// The primary key, for the subject.
    pub(crate) link: Vec<String>,
    /// The parent's columns that equal them, in order; empty for the
    /// subject.
    pub(crate) parent_columns: Vec<String>,
    /// Every column of it the condition depends on, its link and those its
    /// own children are joined by among them.
    pub(crate) reads: BTreeSet<String>,
}

impl Sources {
    fn of(root: &Subject) -> Self {
        let key = root.primary_key().unwrap_or_default().to_vec();
        Sources {
            nodes: vec![Source {
                parent: None,
                subject: root.name().to_owned(),
                reads: key.iter().cloned().collect(),
                link: key,
                parent_columns: Vec::new(),
            }],
            formulas: Vec::new(),
            registered: false,
        }
    }

    /// The node `hops` reach from `at`, made if it was not.
    fn walk(&mut self, mut at: usize, hops: &[&Relation]) -> usize {
        for relation in hops {
            // The parent's side is read too: a row whose key to another
            // changes is a change of that row.
            let columns = relation.columns().iter().cloned();
            self.nodes[at].reads.extend(columns);
            let found = self.nodes.iter().position(|n| {
                n.parent == Some(at)
                    && n.subject == relation.target()
                    && n.link == relation.target_columns()
                    && n.parent_columns == relation.columns()
            });
            at = match found {
                Some(node) => node,
                None => {
                    self.nodes.push(Source {
                        parent: Some(at),
                        subject: relation.target().to_owned(),
                        link: relation.target_columns().to_vec(),
                        parent_columns: relation.columns().to_vec(),
                        reads: relation.target_columns().iter().cloned().collect(),
                    });
                    self.nodes.len() - 1
                }
            };
        }
        at
    }

    /// Adds what the fact `resolved`, which `path` names, reads, the node
    /// that holds it `at`.
    fn target(&mut self, facts: &Facts, at: usize, path: &str, resolved: &Resolved<'_>) {
        let catalog = facts.catalog();
        match resolved.target {
            Target::Field(field) => self.read(at, field.name()),
            Target::Keyed(keyed) => {
                let walk = catalog
                    .walk(resolved.subject.name(), &keyed.value.list)
                    .expect("a checked list");
                let list = self.walk(at, walk.hops());
                self.read(list, &keyed.value.key_column);
                self.read(list, &keyed.value.value_column);
                // Of two rows of the key, the last in it is read.
                self.key(list, walk.subject());
                // What it means to a person decides nothing.
                let value = KeyedValue {
                    description: None,
                    ..keyed.value.clone()
                };
                self.formula(path, &value);
            }
            Target::Calculated(calculated) => {
                self.formula(path, &calculated.formula);
                for field in calculated.formula.fields() {
                    self.read(at, field);
                }
                let aggregations = calculated.formula.aggregations();
                for (aggregation, filter) in aggregations.iter().zip(&calculated.filters) {
                    let walk = catalog
                        .walk(resolved.subject.name(), aggregation.list())
                        .expect("a checked list");
                    let list = self.walk(at, walk.hops());
                    // What `last` tells two rows of one time by.
                    self.key(list, walk.subject());
                    let filtered = filter.iter().flat_map(|f| &f.facts);
                    let paths = aggregation
                        .field()
                        .into_iter()
                        .chain(aggregation.time())
                        .chain(filtered.map(|u| u.path.as_str()));
                    for of_list in paths {
                        let names: Vec<&str> = of_list.split('.').collect();
                        let fact = facts
                            .resolve_fact(walk.subject(), &names, true)
                            .expect("a checked fact");
                        let holder = self.walk(list, &fact.hops);
                        let path = format!("{path}[{}].{of_list}", aggregation.list());
                        self.target(facts, holder, &path, &fact);
                    }
                }
            }
            // Its inputs are uses of their own.
            Target::Registered(_) => {
                self.registered = true;
                self.formulas.push(path.to_owned());
            }
        }
    }

    fn read(&mut self, at: usize, column: &str) {
        self.nodes[at].reads.insert(column.to_owned());
    }

    fn key(&mut self, at: usize, subject: &Subject) {
        let key = subject.primary_key().unwrap_or_default();
        self.nodes[at].reads.extend(key.iter().cloned());
    }

    /// Says what the fact `path` names is: of two with one formula, both,
    /// or one that took another's would go unseen.
    fn formula(&mut self, path: &str, formula: &impl serde::Serialize) {
        let formula = serde_json::to_string(formula).expect("a formula is JSON");
        self.formulas.push(format!("{path} = {formula}"));
    }
}

impl Query<'_> {
    /// What it reads. Ask it of a query that selects nothing: a selected
    /// fact is a dependency here.
    pub(crate) fn sources(&self) -> Sources {
        let mut sources = Sources::of(self.root);
        for use_ in &self.uses {
            let names: Vec<&str> = use_.path.split('.').collect();
            let resolved = self
                .facts
                .resolve_fact(self.root, &names, false)
                .expect("a use resolves");
            let at = sources.walk(0, &resolved.hops);
            sources.target(self.facts, at, &use_.path, &resolved);
        }
        sources
    }

    /// The links of the parent of `node` whose rows join any of `links`, in
    /// columns `c1`, `c2`…, text; and, in each row, `more`: whether `links`
    /// join over `most` rows of it, of which it reads no more.
    ///
    /// Run it as the rule's session, which decides which rows it sees.
    ///
    /// # Errors
    ///
    /// [`Error::KeyLength`] for a link of another length than the node's,
    /// and [`Error::NoPrimaryKey`] when the parent is a subject without one.
    ///
    /// # Panics
    ///
    /// When `node` is none of `sources` or is the subject, which no row
    /// joins.
    pub(crate) fn lift(
        &self,
        sources: &Sources,
        node: usize,
        links: &[Vec<String>],
        most: u32,
    ) -> Result<Statement, Error> {
        let node = &sources.nodes[node];
        let parent = &sources.nodes[node.parent.expect("a node joined from another")];
        if parent.link.is_empty() {
            return Err(Error::NoPrimaryKey(parent.subject.clone()));
        }
        let subject = self
            .facts
            .catalog()
            .subject(&parent.subject)
            .expect("a subject of the catalogue");
        let mut binds = Binds::default();
        let arrays = arrays(&mut binds, &node.subject, node.link.len(), links)?;
        let mut on = Vec::with_capacity(arrays.len());
        // The same of each column alone: a parent that is a view may be a
        // security barrier, and a join looks nothing up inside one.
        let mut among = Vec::with_capacity(arrays.len());
        for (i, (name, array)) in node.parent_columns.iter().zip(&arrays).enumerate() {
            let (column, ty) = typed(&format!("\"p\".{}", ident(name)), subject.field(name));
            on.push(format!("{column} = \"l\".\"c{}\"::{ty}", i + 1));
            among.push(format!("{column} = ANY({array}::{ty}[])"));
        }
        let rows = unnest(&arrays);
        let columns: Vec<String> = parent
            .link
            .iter()
            .map(|name| format!("\"p\".{}", ident(name)))
            .collect();
        let selected: Vec<String> = columns
            .iter()
            .enumerate()
            .map(|(i, column)| format!("{column}::text AS \"c{}\"", i + 1))
            .collect();
        let known = columns.iter().map(|c| format!("{c} IS NOT NULL"));
        let conditions: Vec<String> = among.into_iter().chain(known).collect();
        let names: Vec<String> = (1..=columns.len()).map(|i| format!("\"c{i}\"")).collect();
        let limit = binds.bind(Bind::Int(i64::from(most) + 1));
        let most = binds.bind(Bind::Int(i64::from(most)));
        // The limit is of the rows joined: a `DISTINCT` of them all would
        // read every one of a parent with many.
        let sql = format!(
            "WITH \"j\" AS MATERIALIZED (SELECT {} FROM {rows} JOIN {} \"p\" ON {} WHERE {} LIMIT {limit}) \
             SELECT DISTINCT {}, (SELECT count(*) FROM \"j\") > {most} AS \"more\" FROM \"j\"",
            selected.join(", "),
            source(&self.tables, subject),
            on.join(" AND "),
            conditions.join(" AND "),
            names.join(", "),
        );
        let mut types = vec![ValueType::String; columns.len()];
        types.push(ValueType::Bool);
        Ok(Statement {
            sql,
            binds: binds.binds,
            columns: types,
            dated: Vec::new(),
        })
    }

    /// The keys `links` of the subject say, as its rows' are read
    /// ([`Query::keys`]), in no order: of rows that may be gone, for it
    /// reads no table, and so needs no session.
    ///
    /// # Errors
    ///
    /// [`Error::NoPrimaryKey`], and [`Error::KeyLength`] for a link of
    /// another length than the key.
    pub(crate) fn keys_of_links(&self, links: &[Vec<String>]) -> Result<Statement, Error> {
        let primary = self.primary()?;
        let mut binds = Binds::default();
        let arrays = arrays(&mut binds, self.root.name(), primary.len(), links)?;
        let rows = unnest(&arrays);
        let columns: Vec<String> = primary
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let (_, ty) = typed("", self.root.field(name));
                format!("\"l\".\"c{}\"::{ty} AS {}", i + 1, ident(name))
            })
            .collect();
        let sql = format!(
            "SELECT {} FROM (SELECT {} FROM {rows}) \"r\"",
            self.selected_key(|name| format!("\"r\".{}", ident(name))),
            columns.join(", "),
        );
        Ok(self.of_keys(sql, binds))
    }

    /// The keys of the subject after the key `after`, in the order it is
    /// walked in, `most` of them ([`Query::keys`]): of `owner`'s rows, read
    /// from the table its changes are noted of, and of those with no owner,
    /// which are noted as every owner's; or, with no owner said, of the rows
    /// the session sees. A key with a null column is none.
    ///
    /// # Errors
    ///
    /// [`Error::NoPrimaryKey`], and [`Error::KeyLength`] for an `after` of
    /// another length. [`Error::Database`], a column not found, when an
    /// owner is said and the subject's changes are noted of no table with
    /// one: every owner's keys are not read for one's.
    pub(crate) fn keys_after(
        &self,
        owner: Option<&str>,
        after: Option<&[Value]>,
        most: u32,
    ) -> Result<Statement, Error> {
        let primary = self.primary()?;
        if let Some(key) = after.filter(|k| k.len() != primary.len()) {
            return Err(Error::KeyLength {
                subject: self.root.name().to_owned(),
                expected: primary.len(),
                got: key.len(),
            });
        }
        let mut binds = Binds::default();
        let mut conditions = Vec::new();
        // What says a row has no owner, if one may have none, which stands
        // for the first of the conditions; and what asks the table whether
        // one may.
        let mut nobodys = None;
        let watch = self.root.watch.as_ref().filter(|_| owner.is_some());
        // The SQL of a column of the subject's, of the table read.
        let column = |name: &str| {
            let name = watch.map_or(name, |w| w.column(name));
            format!("\"r\".{}", ident(name))
        };
        let from = match owner {
            None => source(&self.tables, self.root),
            Some(owner) => {
                let owned = watch.and_then(|w| Some((w, w.owner.as_ref()?)));
                let (watch, (by, ty)) = owned.ok_or_else(|| {
                    let owner = format!("the owner of a row of {}", self.root.name());
                    Error::Database(sqlx::Error::ColumnNotFound(owner))
                })?;
                let owner = binds.bind(Bind::Text(owner.to_owned()));
                conditions.push(format!("\"r\".{} = {owner}::{ty}", ident(by)));
                let table = format!("{}.{}", ident(&watch.schema), ident(&watch.table));
                // One the role reads no column of may be null, as far as is
                // known, and a view's is always said so: the table tells.
                let mut fields = self.root.fields().iter();
                let field = fields.find(|f| watch.column(f.name()) == by);
                if field.is_none_or(Field::nullable) {
                    let named = binds.bind(Bind::Text(table.clone()));
                    let called = binds.bind(Bind::Text(by.clone()));
                    let may = format!(
                        "SELECT NOT \"a\".\"attnotnull\" \
                         FROM \"pg_catalog\".\"pg_attribute\" \"a\" \
                         WHERE \"a\".\"attrelid\" = {named}::regclass \
                         AND \"a\".\"attname\" = {called}::name"
                    );
                    nobodys = Some((format!("\"r\".{} IS NULL", ident(by)), may));
                }
                table
            }
        };

        let walk = self.root.walk.as_deref().unwrap_or(primary);
        let mut order = Vec::with_capacity(walk.len());
        let mut passed = Vec::with_capacity(walk.len());
        for name in walk {
            let field = self.root.field(name);
            let bare = column(name);
            if field.is_some_and(Field::nullable) {
                conditions.push(format!("{bare} IS NOT NULL"));
            }
            let (ordered, ty) = typed(&bare, field);
            if let Some(after) = after {
                let i = primary.iter().position(|c| c == name);
                let value = &after[i.expect("a walk is of the key's columns")];
                passed.push(bound(&mut binds, value, field, &ty));
            }
            order.push(ordered);
        }
        if passed.len() > 1 {
            // Said of the first column alone too: of a table kept in parts
            // by time, those already walked are left out by no comparison of
            // several.
            conditions.push(format!("{} >= {}", order[0], passed[0]));
        }
        if !passed.is_empty() {
            conditions.push(format!("({}) > ({})", order.join(", "), passed.join(", ")));
        }
        if conditions.is_empty() {
            conditions.push("true".to_owned());
        }
        let limit = binds.bind(Bind::Int(i64::from(most)));
        let page = |selected: &str, conditions: &[String]| {
            format!(
                "SELECT {selected} FROM {from} \"r\" WHERE {} ORDER BY {} LIMIT {limit}",
                conditions.join(" AND "),
                order.join(", "),
            )
        };
        let Some((nobodys, may)) = nobodys else {
            let sql = page(&self.selected_key(column), &conditions);
            return Ok(self.of_keys(sql, binds));
        };
        // A page of each, and the first of both: one condition on either
        // would be read in the order of no index that leads with the owner.
        // The second is not begun of a table whose owner is never null: its
        // limit would stop it at no row, and every page would look through
        // all that is left of a table no index tells it has none.
        let named: Vec<String> = primary
            .iter()
            .map(|name| format!("{} AS {}", column(name), ident(name)))
            .collect();
        let named = named.join(", ");
        let own = page(&named, &conditions);
        conditions[0] = nobodys;
        let shared = page(&named, &conditions);
        let column = |name: &str| format!("\"r\".{}", ident(name));
        let order: Vec<String> = walk
            .iter()
            .map(|name| typed(&column(name), self.root.field(name)).0)
            .collect();
        let sql = format!(
            "SELECT {} FROM (({own}) UNION ALL \
             (SELECT * FROM ({shared}) \"r\" WHERE ({may}))) \"r\" ORDER BY {} LIMIT {limit}",
            self.selected_key(column),
            order.join(", "),
        );
        Ok(self.of_keys(sql, binds))
    }

    /// The subject's primary key.
    fn primary(&self) -> Result<&[String], Error> {
        self.root
            .primary_key()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| Error::NoPrimaryKey(self.root.name().to_owned()))
    }

    /// The columns [`Query::keys`] decodes, `column` the SQL of the column
    /// of a name.
    fn selected_key(&self, column: impl Fn(&str) -> String) -> String {
        self.key_columns(column)
            .into_iter()
            .zip(self.key_types())
            .map(|(value, ty)| match ty {
                ValueType::Timestamp => sql::micros(&value),
                _ => value,
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn of_keys(&self, sql: String, binds: Binds) -> Statement {
        Statement {
            sql,
            binds: binds.binds,
            columns: self.key_types(),
            dated: Vec::new(),
        }
    }
}

/// The columns of the rows `links`, `columns` of them in each, bound: an
/// array of text of each.
fn arrays(
    binds: &mut Binds,
    subject: &str,
    columns: usize,
    links: &[Vec<String>],
) -> Result<Vec<String>, Error> {
    if let Some(link) = links.iter().find(|l| l.len() != columns) {
        return Err(Error::KeyLength {
            subject: subject.to_owned(),
            expected: columns,
            got: link.len(),
        });
    }
    let arrays = (0..columns).map(|i| {
        let values = links.iter().map(|l| Some(l[i].clone())).collect();
        binds.bind(Bind::Texts(values))
    });
    Ok(arrays.collect())
}

/// The rows [`arrays`] bound, as the relation `l` of the columns `c1`,
/// `c2`…, text.
fn unnest(arrays: &[String]) -> String {
    let names: Vec<String> = (1..=arrays.len()).map(|i| format!("\"c{i}\"")).collect();
    format!(
        "unnest({}) AS \"l\" ({})",
        arrays.join(", "),
        names.join(", ")
    )
}

/// `column`, of `field`, as it is compared with a text cast to a type, and
/// that type. The column is bare, for its index, and the type its own; or,
/// when the role may not name that, the column's text.
fn typed(column: &str, field: Option<&Field>) -> (String, String) {
    let ty = field.and_then(|f| {
        f.declared.clone().or_else(|| {
            let ty = match f.ty() {
                FieldType::Integer => "int8",
                FieldType::Decimal => "numeric",
                FieldType::Boolean => "bool",
                FieldType::Uuid => "uuid",
                FieldType::Text => "text",
                FieldType::Date => "date",
                FieldType::Timestamp if f.naive => "timestamp",
                FieldType::Timestamp => "timestamptz",
                FieldType::Json | FieldType::Enum { .. } | FieldType::Other(_) => return None,
            };
            Some(ty.to_owned())
        })
    });
    match ty {
        Some(ty) => (column.to_owned(), ty),
        None => (format!("{column}::text"), "text".to_owned()),
    }
}

/// A value of a key, bound, as what the column of `field`, cast to `ty`, is
/// compared with.
pub(crate) fn bound(binds: &mut Binds, value: &Value, field: Option<&Field>, ty: &str) -> String {
    let cast = |binds: &mut Binds, value: &Value| match value.key_text() {
        Some(text) => format!("{}::{ty}", binds.bind(Bind::Text(text))),
        None => format!("NULL::{ty}"),
    };
    let Some(field) = field else {
        return cast(binds, value);
    };
    // A key's moment is read in UTC, whatever the zone: as it is written
    // back here.
    match field.ty() {
        FieldType::Timestamp if !field.naive => moment(binds, value.moment()),
        FieldType::Timestamp => {
            let moment = moment(binds, value.moment());
            format!("({moment} AT TIME ZONE 'UTC')")
        }
        FieldType::Date => {
            let moment = moment(binds, value.moment());
            format!("({moment} AT TIME ZONE 'UTC')::date")
        }
        _ => cast(binds, value),
    }
}

/// A moment, bound: the infinite ones, which order after and before any
/// other, by their names.
fn moment(binds: &mut Binds, moment: Option<SystemTime>) -> String {
    match moment.map(|m| (m, micros(m))) {
        None => "NULL::timestamptz".to_owned(),
        Some((_, i64::MAX)) => "'infinity'::timestamptz".to_owned(),
        Some((_, i64::MIN)) => "'-infinity'::timestamptz".to_owned(),
        Some((m, _)) => binds.bind(Bind::Timestamp(clamped(m))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::tests::{sample, swept, watch, with_values};
    use crate::catalog::RawDetail;
    use crate::value::from_micros;
    use crate::{Aggregation, At, Formula, KeyedType, Scope, Window};
    use std::collections::BTreeMap;

    fn sources(facts: &Facts, subject: &str, condition: &str) -> Sources {
        let query = facts.query(subject).unwrap().filter(condition).unwrap();
        let sources = query.sources();
        // No table the statement names is left out, and none is added: a new
        // kind of fact is a dependency too.
        let at = At::new(SystemTime::UNIX_EPOCH);
        for query in [query.clone(), query.unfiltered().dated()] {
            let statement = query.statement(&Scope::All, &at).unwrap();
            let named: BTreeSet<&str> = statement
                .sql()
                .split("\"public\".\"")
                .skip(1)
                .map(|rest| rest.split('"').next().unwrap())
                .collect();
            let read: BTreeSet<&str> = sources.nodes.iter().map(|n| n.subject.as_str()).collect();
            assert_eq!(named, read, "{}", statement.sql());
        }
        sources
    }

    /// Each node: its parent, its subject, its link, and the parent's
    /// columns.
    fn joins(sources: &Sources) -> Vec<(Option<usize>, &str, String, String)> {
        let nodes = sources.nodes.iter();
        nodes
            .map(|n| {
                let parent = n.parent_columns.join(",");
                (n.parent, n.subject.as_str(), n.link.join(","), parent)
            })
            .collect()
    }

    fn reads(sources: &Sources, node: usize) -> Vec<&str> {
        let reads = sources.nodes[node].reads.iter();
        reads.map(String::as_str).collect()
    }

    fn join(
        parent: usize,
        subject: &'static str,
        link: &str,
        columns: &str,
    ) -> (Option<usize>, &'static str, String, String) {
        (Some(parent), subject, link.into(), columns.into())
    }

    fn links(links: &[&[&str]]) -> Vec<Vec<String>> {
        links
            .iter()
            .map(|link| link.iter().map(|c| (*c).to_owned()).collect())
            .collect()
    }

    /// A subject `a` of `tenant_id` and `id`, both its key when `both`,
    /// noted as the table `base.a`.
    fn noted(both: bool, walk: Option<&[&str]>) -> Facts {
        let mut watch = watch();
        watch.columns = BTreeMap::from([("id".to_owned(), "uid".to_owned())]);
        let mut catalog = swept(RawDetail {
            watch: Some(watch),
            ..RawDetail::default()
        });
        let a = &mut catalog.subjects[0];
        if both {
            a.primary_key = Some(vec!["tenant_id".into(), "id".into()]);
        }
        a.walk = walk.map(|w| w.iter().map(|c| (*c).to_owned()).collect());
        Facts::new(catalog)
    }

    #[test]
    fn a_condition_is_a_tree_of_the_tables_it_reads() {
        let facts = Facts::new(sample());
        let own = sources(&facts, "orders", "status == 'paid'");
        assert_eq!(own.nodes.len(), 1);
        assert_eq!(own.nodes[0].link, ["id"]);
        assert_eq!(reads(&own, 0), ["id", "status"]);
        assert!(own.formulas.is_empty() && !own.registered);

        let far = sources(
            &facts,
            "orders",
            "customer.district.name == 'North' && customer.vip",
        );
        assert_eq!(
            joins(&far)[1..],
            [
                join(0, "customers", "id", "customer_id"),
                join(1, "districts", "id", "district_id"),
            ]
        );
        assert_eq!(reads(&far, 0), ["customer_id", "id"]);
        assert_eq!(reads(&far, 1), ["district_id", "id", "vip"]);
        assert_eq!(reads(&far, 2), ["id", "name"]);

        // A table read through two relations is two places of it.
        let two = sources(
            &facts,
            "transfers",
            "origin.name == 'North' || destination.name == 'North'",
        );
        assert_eq!(
            joins(&two)[1..],
            [
                join(0, "districts", "id", "origin_id"),
                join(0, "districts", "id", "destination_id"),
            ]
        );
    }

    #[test]
    fn an_aggregation_reads_its_list_and_what_its_rows_lead_to() {
        let mut facts = Facts::new(sample());
        let north = Aggregation::sum("orders_by_customer", "total")
            .filter("customer.district.name == 'North'")
            .within(Window::Days(30))
            .by("placed_at");
        let formula = Formula::from(north) / Formula::field("id");
        facts.define("customers", "share", formula.clone()).unwrap();
        facts
            .register_fact("customers", "band", ValueType::Int, &["share"], |_| {
                Value::Null
            })
            .unwrap();
        let share = sources(&facts, "customers", "share > 1.0");
        assert_eq!(
            joins(&share)[1..],
            [
                join(0, "orders", "customer_id", "id"),
                join(1, "customers", "id", "customer_id"),
                join(2, "districts", "id", "district_id"),
            ]
        );
        assert_eq!(
            reads(&share, 1),
            ["customer_id", "id", "placed_at", "total"]
        );
        let formula = serde_json::to_string(&formula).unwrap();
        assert_eq!(share.formulas, [format!("share = {formula}")]);
        assert!(!share.registered);

        // A registered fact reads what its inputs do.
        let band = sources(&facts, "customers", "band > 1");
        assert!(band.registered);
        assert_eq!(band.nodes, share.nodes);
        assert_eq!(band.formulas, ["band", share.formulas[0].as_str()]);
    }

    #[test]
    fn a_fact_that_takes_the_formula_of_another_is_told() {
        let of = |third: &str| {
            let mut facts = Facts::new(sample());
            for (name, status) in [("first", "paid"), ("second", "open"), ("third", third)] {
                let count = Aggregation::count("orders_by_customer");
                let count = count.filter(&format!("status == '{status}'"));
                facts.define("customers", name, count.into()).unwrap();
            }
            sources(&facts, "customers", "first + second + third > 3")
        };
        let (paid, open) = (of("paid"), of("open"));
        assert_eq!(paid.nodes, open.nodes);
        assert_eq!((paid.formulas.len(), open.formulas.len()), (3, 3));
        assert_ne!(paid, open);
        assert_eq!(paid, of("paid"));
    }

    #[test]
    fn a_keyed_value_reads_its_list_and_is_told_from_another_of_it() {
        let value = |key: &str, description: &str| {
            let mut facts = Facts::new(with_values());
            let value = KeyedValue::new(
                "customer_values_by_customer",
                "field_id",
                key,
                "value",
                KeyedType::Integer,
            );
            facts
                .define_keyed("customers", "visits", value.description(description))
                .unwrap();
            sources(&facts, "orders", "customer.visits > 2")
        };
        let one = "6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c";
        let visits = value(one, "Visits");
        assert_eq!(
            joins(&visits)[1..],
            [
                join(0, "customers", "id", "customer_id"),
                join(1, "customer_values", "customer_id", "id"),
            ]
        );
        assert_eq!(
            reads(&visits, 2),
            ["customer_id", "field_id", "id", "value"]
        );
        assert_eq!(value(one, "Times seen"), visits);
        let other = value("6f1b0c2e-8a7d-4c1e-9b3a-000000000000", "Visits");
        assert_eq!(other.nodes, visits.nodes);
        assert_ne!(other, visits);
    }

    #[test]
    fn a_lift_is_one_join_cut_before_its_links_are_told_apart() {
        let mut catalog = sample();
        let customers = catalog.subjects.iter_mut().find(|s| s.name == "customers");
        let fields = &mut customers.unwrap().fields;
        let district = fields.iter_mut().find(|f| f.name == "district_id");
        district.unwrap().declared = Some("\"pg_catalog\".\"int4\"".into());
        let facts = Facts::new(catalog);
        let condition = "customer.district.name == 'North'";
        let query = facts.query("orders").unwrap().filter(condition).unwrap();
        let sources = query.sources();

        let lift = query
            .lift(&sources, 2, &links(&[&["3"], &["4"]]), 500)
            .unwrap();
        assert_eq!(
            lift.sql(),
            "WITH \"j\" AS MATERIALIZED (SELECT \"p\".\"id\"::text AS \"c1\" \
             FROM unnest($1::text[]) AS \"l\" (\"c1\") \
             JOIN \"public\".\"customers\" \"p\" \
             ON \"p\".\"district_id\" = \"l\".\"c1\"::\"pg_catalog\".\"int4\" \
             WHERE \"p\".\"district_id\" = ANY($1::text[]::\"pg_catalog\".\"int4\"[]) \
             AND \"p\".\"id\" IS NOT NULL LIMIT $2::int8) \
             SELECT DISTINCT \"c1\", (SELECT count(*) FROM \"j\") > $3::int8 AS \"more\" FROM \"j\""
        );
        assert_eq!(
            lift.binds,
            [
                Bind::Texts(vec![Some("3".into()), Some("4".into())]),
                Bind::Int(501),
                Bind::Int(500),
            ]
        );
        assert_eq!(lift.columns, [ValueType::String, ValueType::Bool]);

        let refused = query.lift(&sources, 1, &links(&[&["3", "4"]]), 500);
        assert!(matches!(
            refused,
            Err(Error::KeyLength {
                expected: 1,
                got: 2,
                ..
            })
        ));
    }

    #[test]
    fn a_links_key_is_read_as_a_rows_is_and_of_no_table() {
        let facts = Facts::new(sample());
        let query = facts.query("orders").unwrap();
        let keys = query.keys_of_links(&links(&[&["a"]])).unwrap();
        assert_eq!(
            keys.sql(),
            "SELECT \"r\".\"id\"::text FROM (SELECT \"l\".\"c1\"::uuid AS \"id\" \
             FROM unnest($1::text[]) AS \"l\" (\"c1\")) \"r\""
        );
        assert_eq!(keys.columns, [ValueType::String]);

        let mut catalog = sample();
        let orders = catalog.subjects.iter_mut().find(|s| s.name == "orders");
        orders.unwrap().primary_key = Some(vec!["id".into(), "placed_at".into()]);
        let facts = Facts::new(catalog);
        let query = facts.query("orders").unwrap();
        let keys = query.keys_of_links(&links(&[&["a", "b"]])).unwrap();
        // A moment travels in microseconds, as a row's does.
        let moment = sql::micros("\"r\".\"placed_at\"::timestamptz");
        assert!(keys.sql().contains(&moment), "{}", keys.sql());
        assert!(
            keys.sql()
                .contains("\"l\".\"c2\"::timestamptz AS \"placed_at\""),
            "{}",
            keys.sql()
        );
        assert!(matches!(
            query.keys_of_links(&links(&[&["a"]])),
            Err(Error::KeyLength { expected: 2, .. })
        ));
    }

    #[test]
    fn a_page_of_an_owners_keys_is_read_of_the_table_in_the_order_of_its_walk() {
        let facts = noted(false, None);
        let query = facts.query("a").unwrap();
        let first = query.keys_after(Some("7"), None, 500).unwrap();
        assert_eq!(
            first.sql(),
            "SELECT \"r\".\"uid\"::int8 FROM \"base\".\"a\" \"r\" \
             WHERE \"r\".\"tenant_id\" = $1::text::\"pg_catalog\".\"int4\" \
             ORDER BY \"r\".\"uid\" LIMIT $2::int8"
        );
        assert_eq!(first.binds, [Bind::Text("7".into()), Bind::Int(500)]);

        // `after` is a key, in the key's order; the walk has its own.
        let facts = noted(true, Some(&["id", "tenant_id"]));
        let query = facts.query("a").unwrap();
        let after = [Value::Int(7), Value::Int(9)];
        let next = query.keys_after(None, Some(&after), 2).unwrap();
        assert_eq!(
            next.sql(),
            "SELECT \"r\".\"tenant_id\"::int8, \"r\".\"id\"::int8 FROM \"public\".\"a\" \"r\" \
             WHERE \"r\".\"id\" >= $1::text::int8 \
             AND (\"r\".\"id\", \"r\".\"tenant_id\") > ($1::text::int8, $2::text::int8) \
             ORDER BY \"r\".\"id\", \"r\".\"tenant_id\" LIMIT $3::int8"
        );
        assert_eq!(
            next.binds,
            [Bind::Text("9".into()), Bind::Text("7".into()), Bind::Int(2)]
        );
        assert!(matches!(
            query.keys_after(None, Some(&after[..1]), 2),
            Err(Error::KeyLength { .. })
        ));
    }

    #[test]
    fn a_page_of_an_owners_keys_has_those_of_no_owner_when_there_may_be_any() {
        let page = |change: fn(&mut Subject)| {
            let mut watch = watch();
            watch.columns = BTreeMap::from([("id".to_owned(), "uid".to_owned())]);
            let mut catalog = swept(RawDetail {
                watch: Some(watch),
                ..RawDetail::default()
            });
            change(&mut catalog.subjects[0]);
            let facts = Facts::new(catalog);
            let query = facts.query("a").unwrap();
            let after = [Value::Int(9)];
            let page = query.keys_after(Some("7"), Some(&after), 2).unwrap();
            (page.sql().to_owned(), page.binds)
        };
        let (sql, binds) = page(|a| {
            let mut fields = a.fields.iter_mut();
            fields.find(|f| f.name == "tenant_id").unwrap().nullable = true;
        });
        assert_eq!(
            sql,
            "SELECT \"r\".\"id\"::int8 FROM (\
             (SELECT \"r\".\"uid\" AS \"id\" FROM \"base\".\"a\" \"r\" \
             WHERE \"r\".\"tenant_id\" = $1::text::\"pg_catalog\".\"int4\" \
             AND (\"r\".\"uid\") > ($4::text::int8) ORDER BY \"r\".\"uid\" LIMIT $5::int8) \
             UNION ALL \
             (SELECT * FROM (SELECT \"r\".\"uid\" AS \"id\" FROM \"base\".\"a\" \"r\" \
             WHERE \"r\".\"tenant_id\" IS NULL \
             AND (\"r\".\"uid\") > ($4::text::int8) ORDER BY \"r\".\"uid\" LIMIT $5::int8) \"r\" \
             WHERE (SELECT NOT \"a\".\"attnotnull\" FROM \"pg_catalog\".\"pg_attribute\" \"a\" \
             WHERE \"a\".\"attrelid\" = $2::text::regclass \
             AND \"a\".\"attname\" = $3::text::name))\
             ) \"r\" ORDER BY \"r\".\"id\" LIMIT $5::int8"
        );
        assert_eq!(
            binds,
            [
                Bind::Text("7".into()),
                Bind::Text("\"base\".\"a\"".into()),
                Bind::Text("tenant_id".into()),
                Bind::Text("9".into()),
                Bind::Int(2)
            ]
        );
        // Of a column the role may not read, nothing says it is never null.
        let (hidden, _) = page(|a| a.fields.retain(|f| f.name != "tenant_id"));
        assert_eq!(hidden, sql);
        let (told, _) = page(|_| ());
        assert!(!told.contains("IS NULL"), "{told}");
    }

    #[test]
    fn an_owner_no_column_tells_is_refused_and_not_read_past() {
        let facts = Facts::new(sample());
        let query = facts.query("orders").unwrap();
        assert!(matches!(
            query.keys_after(Some("7"), None, 500),
            Err(Error::Database(sqlx::Error::ColumnNotFound(_)))
        ));
        assert_eq!(
            query.keys_after(None, None, 500).unwrap().sql(),
            "SELECT \"r\".\"id\"::text FROM \"public\".\"orders\" \"r\" \
             WHERE true ORDER BY \"r\".\"id\" LIMIT $1::int8"
        );
    }

    #[test]
    fn a_page_goes_on_from_a_moment_as_read_or_as_stored() {
        let page = |ty: FieldType, naive: bool, after: Value| {
            let mut catalog = swept(RawDetail::default());
            let fields = &mut catalog.subjects[0].fields;
            let id = fields.iter_mut().find(|f| f.name == "id").unwrap();
            (id.ty, id.naive, id.nullable) = (ty, naive, true);
            let facts = Facts::new(catalog);
            let query = facts.query("a").unwrap();
            let page = query.keys_after(None, Some(&[after]), 1).unwrap();
            let (_, rest) = page.sql().split_once(" WHERE ").unwrap();
            let (condition, _) = rest.split_once(" ORDER BY ").unwrap();
            (condition.to_owned(), page.binds)
        };
        let noon = from_micros(1_796_212_800_000_000);
        let bind = Bind::Timestamp(clamped(noon));
        for after in [Value::Timestamp(noon), Value::from("2026-12-02T12:00:00Z")] {
            let (condition, binds) = page(FieldType::Timestamp, false, after);
            assert_eq!(
                condition,
                "\"r\".\"id\" IS NOT NULL AND (\"r\".\"id\") > ($1::timestamptz)"
            );
            assert_eq!(binds[0], bind);
        }
        let (naive, _) = page(FieldType::Timestamp, true, Value::Timestamp(noon));
        assert!(
            naive.ends_with(" > (($1::timestamptz AT TIME ZONE 'UTC'))"),
            "{naive}"
        );
        let (date, _) = page(FieldType::Date, false, Value::Timestamp(noon));
        assert!(
            date.ends_with(" > (($1::timestamptz AT TIME ZONE 'UTC')::date)"),
            "{date}"
        );
        let last = Value::Timestamp(from_micros(i64::MAX));
        let (last, _) = page(FieldType::Timestamp, false, last);
        assert!(last.ends_with(" > ('infinity'::timestamptz)"), "{last}");
    }
}
