use crate::catalog::{Raw, RawForeignKey, RawTable};
use crate::Error;
use std::collections::HashSet;

/// What [`Catalog::introspect_with`](crate::Catalog::introspect_with)
/// reads: the schemas, `public` unless told, and the keys of the views
/// among them, which the database does not hold.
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
}

impl Default for Introspection {
    fn default() -> Self {
        Introspection::new()
    }
}

impl Introspection {
    /// The schema `public`, and no view declared.
    pub fn new() -> Self {
        Introspection {
            schemas: vec!["public".to_owned()],
            views: Vec::new(),
        }
    }

    /// Reads `schemas` instead.
    pub fn schemas(mut self, schemas: &[&str]) -> Self {
        self.schemas = schemas.iter().map(|s| (*s).to_owned()).collect();
        self
    }

    /// Declares the keys of a view.
    pub fn view(mut self, view: View) -> Self {
        self.views.push(view);
        self
    }
}

/// The keys of a view, declared: a view has no constraint of its own, so
/// its primary key and its references to other subjects are the
/// application's to say. They are what the constraints of a table are to
/// its catalogue: the primary key names the row an event is about, and a
/// reference is a [`Relation`](crate::Relation) each way, named as a
/// foreign key's is. Nothing declared is checked against the rows — the
/// key must name one row, and the columns referenced one row of the
/// target, as a constraint would make them.
///
/// A view needs no declaration to be a subject: one the role can read and
/// that declares nothing is a subject with no primary key — no rule is
/// about one of its rows, and a query of it reads them all — and no
/// relation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub(crate) name: String,
    pub(crate) primary_key: Vec<String>,
    pub(crate) references: Vec<Reference>,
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
        }
    }

    /// Its primary key's columns, in the key's order.
    pub fn primary_key(mut self, columns: &[&str]) -> Self {
        self.primary_key = owned(columns);
        self
    }

    /// A reference from its `columns` to the `target_columns` of `target`
    /// — a table or a view, named as its subject is — as a foreign key
    /// `FOREIGN KEY (columns) REFERENCES target (target_columns)` would be.
    /// Its constraint's name is `<view>_<columns joined by _>_fkey`.
    pub fn references(mut self, columns: &[&str], target: &str, target_columns: &[&str]) -> Self {
        self.references.push(Reference {
            columns: owned(columns),
            target: target.to_owned(),
            target_columns: owned(target_columns),
        });
        self
    }
}

/// The table or view named `name`, a readable one first.
fn named<'a>(tables: &'a [RawTable], name: &str) -> Option<&'a RawTable> {
    tables
        .iter()
        .filter(|t| t.name == name)
        .min_by_key(|t| !t.readable)
}

/// Adds what `views` declare to what introspection read.
pub(crate) fn declare(raw: &mut Raw, views: &[View]) -> Result<(), Error> {
    let mut seen = HashSet::new();
    for view in views {
        let invalid = |reason: String| Error::InvalidView {
            view: view.name.clone(),
            reason,
        };
        if !seen.insert(view.name.as_str()) {
            return Err(invalid("it is declared twice".to_owned()));
        }
        let table = named(&raw.tables, &view.name).ok_or_else(|| {
            invalid("no table or view of the schemas introspected is so named".to_owned())
        })?;
        if !table.view {
            return Err(invalid(
                "it is a table, whose keys are its constraints".to_owned(),
            ));
        }
        let id = table.id;
        let has = |table: i64, column: &str| {
            raw.columns
                .iter()
                .any(|c| c.table == table && c.name == column)
        };
        let missing = |table: &RawTable, columns: &[String]| {
            columns
                .iter()
                .find(|c| !has(table.id, c))
                .map(|c| invalid(format!("`{}` has no column `{c}`", table.name)))
        };
        if let Some(e) = missing(table, &view.primary_key) {
            return Err(e);
        }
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
            let target = named(&raw.tables, &r.target).ok_or_else(|| {
                invalid(format!(
                    "it references `{}`, and no table or view of the schemas introspected is so named",
                    r.target
                ))
            })?;
            if let Some(e) =
                missing(table, &r.columns).or_else(|| missing(target, &r.target_columns))
            {
                return Err(e);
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
        let table = raw
            .tables
            .iter_mut()
            .find(|t| t.id == id)
            .expect("the view found");
        table.primary_key = view.primary_key.clone();
    }
    Ok(())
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
            primary_key: if view { Vec::new() } else { vec!["id".into()] },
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

    /// Devices, and a view of their events that declares nothing.
    fn raw() -> Raw {
        Raw {
            tables: vec![
                relation(1, "devices", false),
                relation(2, "device_events", true),
            ],
            columns: vec![
                column(1, "tenant_id"),
                column(1, "id"),
                column(2, "tenant_id"),
                column(2, "id"),
                column(2, "device_id"),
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
    fn a_declaration_of_what_is_not_there_is_refused() {
        let refused = |view: View| declare(&mut raw(), &[view]).unwrap_err().to_string();
        assert_eq!(
            refused(View::new("devices")),
            "the keys declared of the view `devices`: it is a table, whose keys are its constraints"
        );
        assert_eq!(
            refused(View::new("events")),
            "the keys declared of the view `events`: no table or view of the schemas introspected is so named"
        );
        assert_eq!(
            refused(View::new("device_events").primary_key(&["key"])),
            "the keys declared of the view `device_events`: `device_events` has no column `key`"
        );
        assert_eq!(
            refused(View::new("device_events").references(&["device_id"], "devices", &["uid"])),
            "the keys declared of the view `device_events`: `devices` has no column `uid`"
        );
        assert_eq!(
            refused(View::new("device_events").references(&["device_id"], "sites", &["id"])),
            "the keys declared of the view `device_events`: it references `sites`, and no table or view of the schemas introspected is so named"
        );
        assert_eq!(
            refused(View::new("device_events").references(&["device_id"], "devices", &[])),
            "the keys declared of the view `device_events`: its reference to `devices` has 1 columns and 0 referenced"
        );
        let err = declare(&mut raw(), &[events(), events()]).unwrap_err();
        assert!(err.to_string().ends_with("it is declared twice"), "{err}");
    }
}
