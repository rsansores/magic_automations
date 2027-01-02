use crate::catalog::{Raw, RawForeignKey, RawTable};
use crate::Error;
use std::collections::{BTreeMap, HashSet};

/// What [`Catalog::introspect_with`](crate::Catalog::introspect_with)
/// reads: the schemas, `public` unless told; the keys of the views among
/// them, which the database does not hold; the column that names a row's
/// tenant, for the names of relations; and the functions whose answers the
/// application tells of.
///
/// ```
/// use magic_automations::{Introspection, View};
///
/// let options = Introspection::new().schemas(&["public", "telemetry"]).view(
///     View::new("device_events")
///         .primary_key(&["tenant_id", "id"])
///         .references(&["tenant_id", "device_id"], "devices", &["tenant_id", "id"]),
/// );
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Introspection {
    pub(crate) schemas: Vec<String>,
    pub(crate) views: Vec<View>,
    pub(crate) tenant: Option<String>,
    pub(crate) announced: Vec<String>,
}

impl Default for Introspection {
    fn default() -> Self {
        Introspection::new()
    }
}

impl Introspection {
    /// The schema `public`, no view declared, no tenant's column said and
    /// no function announced.
    pub fn new() -> Self {
        Introspection {
            schemas: vec!["public".to_owned()],
            views: Vec::new(),
            tenant: None,
            announced: Vec::new(),
        }
    }

    /// Reads `schemas` instead.
    #[must_use]
    pub fn schemas(mut self, schemas: &[&str]) -> Self {
        self.schemas = schemas.iter().map(|s| (*s).to_owned()).collect();
        self
    }

    /// Declares the keys of a view.
    #[must_use]
    pub fn view(mut self, view: View) -> Self {
        self.views.push(view);
        self
    }

    /// The column that names a row's tenant, which a relation's name does
    /// not count where its key carries it: `(tenant_id, user_id)` to
    /// `users (tenant_id, user_id)` is `user`. A key's column shared by
    /// name with the table it references is not counted whatever this
    /// says, so it is needed only where the referenced key's columns are
    /// all named as the key's ([`Relation`](crate::Relation)).
    #[must_use]
    pub fn tenant_column(mut self, column: &str) -> Self {
        self.tenant = Some(column.to_owned());
        self
    }

    /// The functions, as `schema.name`, that row-level security policies and
    /// views ask, and whose answer changes only when the application says so
    /// ([`Engine::recheck_in`](crate::engine::Engine::recheck_in), or a
    /// table's `magic_automations.note_recheck` trigger): a permission, say.
    /// A rule over a table whose policy asks any other reads every row at
    /// each tick ([`Finding::UntoldVisibility`](crate::Finding::UntoldVisibility)).
    /// Said again, it adds to those said before.
    #[must_use]
    pub fn announces(mut self, functions: &[&str]) -> Self {
        self.announced.extend(owned(functions));
        self
    }
}

/// The keys of a view, declared: a view has no constraint of its own, so
/// its primary key and its references to other subjects are the
/// application's to say. They are what the constraints of a table are to
/// its catalogue: the primary key names the row an event is about, and a
/// reference is a [`Relation`](crate::Relation) each way, named as a
/// foreign key's is. A declaration names columns the role can read, of a
/// view and a target it can read, or introspection refuses it
/// ([`Error::InvalidView`]). Nothing declared is checked against the rows:
/// the key must name one row, as a constraint would make it.
///
/// A view needs no declaration to be a subject: one the role can read and
/// that declares nothing is a subject with no primary key — no rule is
/// about one of its rows, and a query of it reads them all — and no
/// relation. A view's fields are nullable whatever the columns under it:
/// PostgreSQL holds no `NOT NULL` of a view's column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub(crate) name: String,
    pub(crate) primary_key: Vec<String>,
    pub(crate) references: Vec<Reference>,
    pub(crate) over: Option<Over>,
    pub(crate) walk: Option<Vec<String>>,
}

/// The table a view's rows are of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Over {
    pub(crate) schema: String,
    pub(crate) table: String,
    /// A column of the view, and the table's it is.
    pub(crate) columns: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reference {
    pub(crate) columns: Vec<String>,
    pub(crate) target: String,
    pub(crate) target_columns: Vec<String>,
}

fn owned(columns: &[&str]) -> Vec<String> {
    columns.iter().map(|c| (*c).to_owned()).collect()
}

impl View {
    /// The view named `name`, unqualified, as its subject is.
    pub fn new(name: &str) -> Self {
        View {
            name: name.to_owned(),
            primary_key: Vec::new(),
            references: Vec::new(),
            over: None,
            walk: None,
        }
    }

    /// Its primary key's columns, in the key's order. A row with a null in
    /// any of them has no key: no sweep reads it.
    #[must_use]
    pub fn primary_key(mut self, columns: &[&str]) -> Self {
        self.primary_key = owned(columns);
        self
    }

    /// A reference from its `columns` to the `target_columns` of `target`
    /// — a table or a view, named as its subject is — as a foreign key
    /// `FOREIGN KEY (columns) REFERENCES target (target_columns)` would be.
    /// The columns referenced are a key of the target, in any order: a
    /// table's primary key or one of its unique keys, as a foreign key's
    /// are, or the primary key a view declares. Its constraint's name is
    /// `<view>_<columns joined by _>_fkey`.
    #[must_use]
    pub fn references(mut self, columns: &[&str], target: &str, target_columns: &[&str]) -> Self {
        self.references.push(Reference {
            columns: owned(columns),
            target: target.to_owned(),
            target_columns: owned(target_columns),
        });
        self
    }

    /// Its rows are those of the table `schema.table`, one each, some left
    /// out: what notes the table's changes notes the view's. `columns` pairs
    /// a column of the view with the table's, where their names differ; one
    /// named as a column of the table is that column. The view's primary key
    /// is of the table's columns. A view that joins or groups is over no one
    /// table: say nothing, and a rule that reads it reads every row at each
    /// tick.
    #[must_use]
    pub fn over(mut self, schema: &str, table: &str, columns: &[(&str, &str)]) -> Self {
        self.over = Some(Over {
            schema: schema.to_owned(),
            table: table.to_owned(),
            columns: columns
                .iter()
                .map(|(column, under)| ((*column).to_owned(), (*under).to_owned()))
                .collect(),
        });
        self
    }

    /// The order a read of every row walks it in: the columns of its primary
    /// key, as an index of the table under it has them. The key's own order,
    /// unless said.
    #[must_use]
    pub fn walked_by(mut self, columns: &[&str]) -> Self {
        self.walk = Some(owned(columns));
        self
    }

    /// Why its declaration is refused.
    pub(crate) fn invalid(&self, reason: String) -> Error {
        Error::InvalidView {
            view: self.name.clone(),
            reason,
        }
    }

    /// The column of the table `over` each of `columns`, the view's, is,
    /// where it is not named the same: an empty name for one the view makes
    /// itself, which its key may have none of. `is_under` says whether the
    /// table has a column.
    pub(crate) fn under(
        &self,
        over: &Over,
        columns: &[&str],
        is_under: impl Fn(&str) -> bool,
    ) -> Result<BTreeMap<String, String>, String> {
        let table = format!("{}.{}", over.schema, over.table);
        if let Some((_, c)) = over.columns.iter().find(|(_, under)| !is_under(under)) {
            return Err(format!("it is over `{table}`, which has no column `{c}`"));
        }
        let mut named = BTreeMap::new();
        for column in columns {
            let said = over.columns.iter().find(|(c, _)| c == column);
            let under = said.map_or(*column, |(_, under)| under.as_str());
            if !is_under(under) {
                if self.primary_key.iter().any(|c| c == column) {
                    return Err(format!(
                        "`{column}`, of its primary key, is not said to be any column of `{table}`"
                    ));
                }
                named.insert((*column).to_owned(), String::new());
            } else if under != *column {
                named.insert((*column).to_owned(), under.to_owned());
            }
        }
        Ok(named)
    }
}

/// The table or view named `name`, a readable one first.
fn named<'a>(tables: &'a [RawTable], name: &str) -> Option<&'a RawTable> {
    tables
        .iter()
        .filter(|t| t.name == name)
        .min_by_key(|t| !t.readable)
}

fn repeated(columns: &[String]) -> Option<&String> {
    let mut seen = HashSet::new();
    columns.iter().find(|c| !seen.insert(c.as_str()))
}

/// Adds what `views` declare to what introspection read: the primary keys
/// first, so a reference to a view finds its key.
pub(crate) fn declare(raw: &mut Raw, views: &[View]) -> Result<(), Error> {
    let mut ids = Vec::with_capacity(views.len());
    let mut seen = HashSet::new();
    for view in views {
        let invalid = |reason: String| Error::InvalidView {
            view: view.name.clone(),
            reason,
        };
        if !seen.insert(view.name.as_str()) {
            return Err(invalid("it is declared twice".to_owned()));
        }
        let table = subject(raw, &view.name).map_err(invalid)?;
        if !table.view {
            return Err(invalid(
                "it is a table, whose keys are its constraints".to_owned(),
            ));
        }
        readable(raw, table, &view.primary_key).map_err(invalid)?;
        if let Some(over) = &view.over {
            let said: Vec<String> = over.columns.iter().map(|(c, _)| c.clone()).collect();
            readable(raw, table, &said).map_err(invalid)?;
        }
        if let Some(walk) = &view.walk {
            let sorted = |columns: &[String]| {
                let mut columns = columns.to_vec();
                columns.sort();
                columns
            };
            if sorted(walk) != sorted(&view.primary_key) {
                return Err(invalid(format!(
                    "it is walked by ({}), which are not the columns of its primary key",
                    walk.join(", ")
                )));
            }
        }
        let id = table.id;
        ids.push(id);
        let table = raw
            .tables
            .iter_mut()
            .find(|t| t.id == id)
            .expect("the view found");
        table.primary_key = view.primary_key.clone();
        raw.details.entry(id).or_default().walk = view.walk.clone();
    }
    for (view, id) in views.iter().zip(ids) {
        let invalid = |reason: String| Error::InvalidView {
            view: view.name.clone(),
            reason,
        };
        let table = raw.tables.iter().find(|t| t.id == id).expect("the view");
        let mut from = HashSet::new();
        let mut keys = Vec::with_capacity(view.references.len());
        for r in &view.references {
            if r.columns.is_empty() || r.columns.len() != r.target_columns.len() {
                return Err(invalid(format!(
                    "its reference to `{}` has {} columns and {} referenced",
                    r.target,
                    r.columns.len(),
                    r.target_columns.len()
                )));
            }
            let mut sorted = r.columns.clone();
            sorted.sort();
            if !from.insert(sorted) {
                return Err(invalid(format!(
                    "two of its references are from ({})",
                    r.columns.join(", ")
                )));
            }
            let target = subject(raw, &r.target)
                .map_err(|reason| invalid(format!("it references `{}`: {reason}", r.target)))?;
            readable(raw, table, &r.columns).map_err(invalid)?;
            readable(raw, target, &r.target_columns).map_err(invalid)?;
            let referenced: HashSet<&String> = r.target_columns.iter().collect();
            let is_key = |key: &Vec<String>| key.iter().collect::<HashSet<_>>() == referenced;
            let keyed = if target.view {
                is_key(&target.primary_key)
            } else {
                target.unique_keys.iter().any(is_key)
            };
            if !keyed {
                return Err(invalid(format!(
                    "it references ({}) of `{}`, which are not its primary key nor a unique key",
                    r.target_columns.join(", "),
                    target.name,
                )));
            }
            keys.push(RawForeignKey {
                name: format!("{}_{}_fkey", view.name, r.columns.join("_")),
                table: id,
                target: target.id,
                columns: r.columns.clone(),
                target_columns: r.target_columns.clone(),
                description: None,
                // An index is the base table's, out of a view's sight.
                indexed: true,
            });
        }
        raw.foreign_keys.extend(keys);
    }
    Ok(())
}

/// The table or view named `name`, when the role can read it.
pub(crate) fn subject<'a>(raw: &'a Raw, name: &str) -> Result<&'a RawTable, String> {
    match named(&raw.tables, name) {
        Some(t) if t.readable => Ok(t),
        Some(_) => Err(format!("the role cannot read `{name}`")),
        None => Err(format!(
            "no table or view of the schemas introspected is named `{name}`"
        )),
    }
}

/// Refuses `columns` of `table` when one is repeated, or not one the role
/// can read.
fn readable(raw: &Raw, table: &RawTable, columns: &[String]) -> Result<(), String> {
    if let Some(c) = repeated(columns) {
        return Err(format!("`{c}` is named twice"));
    }
    match columns.iter().find(|c| {
        !raw.columns
            .iter()
            .any(|r| r.table == table.id && &r.name == *c && r.readable)
    }) {
        Some(c) => Err(format!(
            "`{}` has no column `{c}` the role can read",
            table.name
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{build, RawColumn};
    use crate::{Cardinality, FieldType};

    fn relation(id: i64, name: &str, view: bool) -> RawTable {
        RawTable {
            id,
            schema: "public".into(),
            name: name.into(),
            description: None,
            readable: true,
            primary_key: if view {
                Vec::new()
            } else {
                vec!["tenant_id".into(), "id".into()]
            },
            unique_keys: if view {
                Vec::new()
            } else {
                vec![vec!["tenant_id".into(), "id".into()], vec!["serial".into()]]
            },
            view,
            guarded: view,
        }
    }

    fn column(table: i64, name: &str) -> RawColumn {
        RawColumn {
            table,
            name: name.into(),
            nullable: false,
            description: Some(format!("The {name}.")),
            readable: true,
            ty: FieldType::Integer,
            naive: false,
            plain: true,
        }
    }

    /// Devices, a view of their events that declares nothing, and a table
    /// and a column the role cannot read.
    fn raw() -> Raw {
        Raw {
            tables: vec![
                relation(1, "devices", false),
                relation(2, "device_events", true),
                RawTable {
                    readable: false,
                    ..relation(3, "sites", false)
                },
            ],
            columns: vec![
                column(1, "tenant_id"),
                column(1, "id"),
                column(1, "serial"),
                column(2, "tenant_id"),
                column(2, "id"),
                column(2, "device_id"),
                column(2, "site_id"),
                RawColumn {
                    readable: false,
                    ..column(2, "payload")
                },
                column(3, "tenant_id"),
                column(3, "id"),
            ],
            ..Raw::default()
        }
    }

    fn events() -> View {
        View::new("device_events")
            .primary_key(&["tenant_id", "id"])
            .references(&["tenant_id", "device_id"], "devices", &["tenant_id", "id"])
    }

    #[test]
    fn a_views_declared_keys_are_its_primary_key_and_a_relation_each_way() {
        let mut raw = raw();
        declare(&mut raw, &[events()]).unwrap();
        let catalog = build("r", raw).unwrap();
        let view = catalog.subject("device_events").unwrap();
        assert_eq!(
            view.primary_key(),
            Some(&["tenant_id".to_owned(), "id".to_owned()][..])
        );
        let device = view.relation("device").unwrap();
        assert_eq!(device.cardinality(), Cardinality::ManyToOne);
        assert_eq!(
            device.constraint(),
            "device_events_tenant_id_device_id_fkey"
        );
        let back = catalog
            .subject("devices")
            .unwrap()
            .relation("device_events_by_device")
            .unwrap();
        assert_eq!(back.columns(), ["tenant_id", "id"]);
        assert_eq!(back.target_columns(), ["tenant_id", "device_id"]);
        assert!(catalog.findings.is_empty(), "{:?}", catalog.findings);
    }

    #[test]
    fn a_view_that_declares_nothing_has_no_key_and_no_relation() {
        let mut raw = raw();
        declare(&mut raw, &[]).unwrap();
        let catalog = build("r", raw).unwrap();
        let view = catalog.subject("device_events").unwrap();
        assert_eq!(view.primary_key(), None);
        assert!(view.relations().is_empty());
    }

    #[test]
    fn a_view_references_a_table_by_a_unique_key() {
        let mut raw = raw();
        raw.columns.push(column(2, "serial_id"));
        let views = [View::new("device_events").references(&["serial_id"], "devices", &["serial"])];
        declare(&mut raw, &views).unwrap();
        let catalog = build("r", raw).unwrap();
        let serial = catalog
            .subject("device_events")
            .unwrap()
            .relation("serial")
            .unwrap();
        assert_eq!(serial.target_columns(), ["serial"]);
    }

    #[test]
    fn a_view_references_another_by_the_key_it_declares_whatever_their_order() {
        let mut raw = raw();
        raw.tables.push(relation(4, "kinds", true));
        raw.columns.push(column(4, "code"));
        raw.columns.push(column(2, "kind_id"));
        let views = [
            View::new("device_events").references(&["kind_id"], "kinds", &["code"]),
            View::new("kinds").primary_key(&["code"]),
        ];
        declare(&mut raw, &views).unwrap();
        let catalog = build("r", raw).unwrap();
        let kind = catalog
            .subject("device_events")
            .unwrap()
            .relation("kind")
            .unwrap();
        assert_eq!(kind.target(), "kinds");
    }

    #[test]
    fn a_view_is_walked_by_its_key_in_the_order_it_says() {
        let mut raw = raw();
        declare(&mut raw, &[events().walked_by(&["id", "tenant_id"])]).unwrap();
        let catalog = build("r", raw).unwrap();
        let view = catalog.subject("device_events").unwrap();
        assert_eq!(view.walk, Some(vec!["id".to_owned(), "tenant_id".into()]));
        assert_eq!(catalog.subject("devices").unwrap().walk, None);
    }

    #[test]
    fn a_views_columns_are_the_tables_it_is_over() {
        let columns = ["tenant_id", "id", "at", "total"];
        let under = |view: &View, table: &[&str]| {
            let over = view.over.as_ref().unwrap();
            view.under(over, &columns, |c| table.contains(&c))
        };
        let view = View::new("v").primary_key(&["id"]);
        // As named, or as said, or made by the view itself.
        let renamed = view.clone().over("base", "t", &[("at", "event_at")]);
        assert_eq!(
            under(&renamed, &["tenant_id", "id", "event_at"]).unwrap(),
            BTreeMap::from([
                ("at".to_owned(), "event_at".to_owned()),
                ("total".to_owned(), String::new()),
            ])
        );
        assert_eq!(
            under(&renamed, &["tenant_id", "id"]).unwrap_err(),
            "it is over `base.t`, which has no column `event_at`"
        );
        assert_eq!(
            under(&view.over("base", "t", &[]), &["tenant_id", "uid"]).unwrap_err(),
            "`id`, of its primary key, is not said to be any column of `base.t`"
        );
    }

    #[test]
    fn a_declaration_of_what_is_not_there_or_not_a_key_is_refused() {
        let events = || View::new("device_events");
        let cases = [
            (
                View::new("devices"),
                "it is a table, whose keys are its constraints",
            ),
            (
                View::new("events"),
                "no table or view of the schemas introspected is named `events`",
            ),
            (
                events().primary_key(&["key"]),
                "`device_events` has no column `key` the role can read",
            ),
            (
                events().primary_key(&["payload"]),
                "`device_events` has no column `payload` the role can read",
            ),
            (events().primary_key(&["id", "id"]), "`id` is named twice"),
            (
                events().references(&["tenant_id", "device_id"], "devices", &["tenant_id", "uid"]),
                "`devices` has no column `uid` the role can read",
            ),
            (
                events().references(&["tenant_id", "site_id"], "sites", &["tenant_id", "id"]),
                "it references `sites`: the role cannot read `sites`",
            ),
            (
                events().references(&["device_id"], "zones", &["id"]),
                "it references `zones`: no table or view of the schemas introspected is named `zones`",
            ),
            (
                events().references(&["device_id"], "devices", &[]),
                "its reference to `devices` has 1 columns and 0 referenced",
            ),
            (
                events().references(&["device_id"], "devices", &["id"]),
                "it references (id) of `devices`, which are not its primary key nor a unique key",
            ),
            (
                events().references(
                    &["tenant_id", "device_id"],
                    "devices",
                    &["tenant_id", "serial"],
                ),
                "it references (tenant_id, serial) of `devices`, which are not its primary key nor a unique key",
            ),
            (
                events()
                    .references(&["tenant_id", "device_id"], "devices", &["tenant_id", "id"])
                    .references(&["device_id", "tenant_id"], "devices", &["id", "tenant_id"]),
                "two of its references are from (device_id, tenant_id)",
            ),
            (
                events().over("base", "events", &[("uid", "id")]),
                "`device_events` has no column `uid` the role can read",
            ),
            (
                events().over("base", "events", &[("id", "a"), ("id", "b")]),
                "`id` is named twice",
            ),
            (
                events()
                    .primary_key(&["tenant_id", "id"])
                    .walked_by(&["id"]),
                "it is walked by (id), which are not the columns of its primary key",
            ),
            (
                events().walked_by(&["id"]),
                "it is walked by (id), which are not the columns of its primary key",
            ),
            (
                events().references(&["device_id", "device_id"], "devices", &["tenant_id", "id"]),
                "`device_id` is named twice",
            ),
            (
                events().references(&["tenant_id", "id"], "device_events", &["tenant_id", "id"]),
                "it references (tenant_id, id) of `device_events`, which are not its primary key nor a unique key",
            ),
        ];
        for (view, reason) in cases {
            let name = view.name.clone();
            assert_eq!(
                declare(&mut raw(), &[view]).unwrap_err().to_string(),
                format!("the keys declared of the view `{name}`: {reason}")
            );
        }
        let err = declare(&mut raw(), &[events(), events()]).unwrap_err();
        assert!(err.to_string().ends_with("it is declared twice"), "{err}");

        let mut unreadable = raw();
        unreadable.tables[1].readable = false;
        assert_eq!(
            declare(&mut unreadable, &[events()])
                .unwrap_err()
                .to_string(),
            "the keys declared of the view `device_events`: the role cannot read `device_events`"
        );
    }
}
