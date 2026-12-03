use crate::model::{Cardinality, Field, FieldType, Relation, Subject, Table, Trigger};
use crate::Error;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The facts an application offers its automations: every table of the
/// introspected schemas, and the subjects among them — the tables the role
/// can read, with the columns it can read and the relations between them.
///
/// Built by [`Catalog::introspect`] from the database itself: its tables,
/// columns, types, comments, foreign keys and what the role is granted.
/// Which rows the role sees of a subject is row-level security's to decide,
/// when a fact is read; the catalogue says what can be asked, not of whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub(crate) role: String,
    pub(crate) tables: Vec<Table>,
    pub(crate) subjects: Vec<Subject>,
}

impl Catalog {
    /// The role the catalogue was read for.
    pub fn role(&self) -> &str {
        &self.role
    }

    /// The subjects, in name order.
    pub fn subjects(&self) -> &[Subject] {
        &self.subjects
    }

    /// The subject named `name`, if the role can read a table so named.
    pub fn subject(&self, name: &str) -> Option<&Subject> {
        self.subjects
            .binary_search_by(|s| s.name.as_str().cmp(name))
            .ok()
            .map(|i| &self.subjects[i])
    }

    /// Every table of the introspected schemas, subjects or not, in schema
    /// and name order.
    pub fn tables(&self) -> &[Table] {
        &self.tables
    }
}

/// What introspection reads, before it is a catalogue.
#[derive(Debug, Default)]
pub(crate) struct Raw {
    pub(crate) tables: Vec<RawTable>,
    pub(crate) columns: Vec<RawColumn>,
    pub(crate) foreign_keys: Vec<RawForeignKey>,
    pub(crate) triggers: Vec<RawTrigger>,
}

#[derive(Debug)]
pub(crate) struct RawTable {
    pub(crate) id: i64,
    pub(crate) schema: String,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) readable: bool,
}

#[derive(Debug)]
pub(crate) struct RawColumn {
    pub(crate) table: i64,
    pub(crate) name: String,
    pub(crate) nullable: bool,
    pub(crate) description: Option<String>,
    pub(crate) readable: bool,
    pub(crate) ty: FieldType,
}

#[derive(Debug)]
pub(crate) struct RawForeignKey {
    pub(crate) name: String,
    pub(crate) table: i64,
    pub(crate) target: i64,
    pub(crate) columns: Vec<String>,
    pub(crate) target_columns: Vec<String>,
    pub(crate) description: Option<String>,
    pub(crate) indexed: bool,
}

#[derive(Debug)]
pub(crate) struct RawTrigger {
    pub(crate) table: i64,
    pub(crate) name: String,
    pub(crate) function_schema: String,
    pub(crate) function: String,
}

fn described(comment: Option<String>) -> Option<String> {
    comment.filter(|c| !c.trim().is_empty())
}

/// The first of `candidates` no field or relation of the subject has, and
/// failing every one, the last with `_2`, `_3`… appended.
fn free_name(taken: &mut BTreeSet<String>, candidates: &[String]) -> String {
    let name = candidates
        .iter()
        .find(|c| !taken.contains(*c))
        .cloned()
        .unwrap_or_else(|| {
            let last = candidates.last().expect("a name to try");
            (2..)
                .map(|n| format!("{last}_{n}"))
                .find(|c| !taken.contains(c))
                .expect("a free suffix")
        });
    taken.insert(name.clone());
    name
}

pub(crate) fn build(role: &str, raw: Raw) -> Result<Catalog, Error> {
    let mut triggers: HashMap<i64, Vec<Trigger>> = HashMap::new();
    for t in raw.triggers {
        triggers.entry(t.table).or_default().push(Trigger {
            name: t.name,
            function_schema: t.function_schema,
            function: t.function,
        });
    }

    let mut subjects: BTreeMap<i64, Subject> = BTreeMap::new();
    let mut names: HashMap<&str, &RawTable> = HashMap::new();
    for t in raw.tables.iter().filter(|t| t.readable) {
        if let Some(first) = names.insert(&t.name, t) {
            return Err(Error::DuplicateSubject {
                name: t.name.clone(),
                schemas: [first.schema.clone(), t.schema.clone()],
            });
        }
        subjects.insert(
            t.id,
            Subject {
                schema: t.schema.clone(),
                name: t.name.clone(),
                description: described(t.description.clone()),
                fields: Vec::new(),
                relations: Vec::new(),
            },
        );
    }

    for c in raw.columns.into_iter().filter(|c| c.readable) {
        if let Some(subject) = subjects.get_mut(&c.table) {
            subject.fields.push(Field {
                name: c.name,
                ty: c.ty,
                nullable: c.nullable,
                description: described(c.description),
            });
        }
    }

    let readable = |table: i64, columns: &[String]| {
        subjects
            .get(&table)
            .is_some_and(|s| columns.iter().all(|c| s.field(c).is_some()))
    };
    let mut keys: Vec<&RawForeignKey> = raw
        .foreign_keys
        .iter()
        .filter(|k| readable(k.table, &k.columns) && readable(k.target, &k.target_columns))
        .collect();
    keys.sort_by(|a, b| {
        let (ta, tb) = (&subjects[&a.table].name, &subjects[&b.table].name);
        (ta, &a.name).cmp(&(tb, &b.name))
    });

    let mut taken: HashMap<i64, BTreeSet<String>> = subjects
        .iter()
        .map(|(id, s)| (*id, s.fields.iter().map(|f| f.name.clone()).collect()))
        .collect();

    let mut forward = Vec::with_capacity(keys.len());
    for k in &keys {
        let mut candidates = Vec::new();
        if let [column] = k.columns.as_slice() {
            if let Some(stem) = column.strip_suffix("_id").filter(|s| !s.is_empty()) {
                candidates.push(stem.to_owned());
            }
        }
        candidates.push(k.name.clone());
        let name = free_name(taken.get_mut(&k.table).expect("a subject"), &candidates);
        forward.push(name);
    }

    let mut siblings: HashMap<(i64, i64), usize> = HashMap::new();
    for k in &keys {
        *siblings.entry((k.table, k.target)).or_default() += 1;
    }

    for (k, name) in keys.iter().zip(&forward) {
        let holder = subjects[&k.table].name.clone();
        let target = subjects[&k.target].name.clone();
        let mut candidates = Vec::new();
        if siblings[&(k.table, k.target)] == 1 {
            candidates.push(holder.clone());
        }
        candidates.push(format!("{holder}_by_{name}"));
        candidates.push(format!("{holder}_by_{}", k.name));
        let reverse = free_name(taken.get_mut(&k.target).expect("a subject"), &candidates);

        let description = described(k.description.clone());
        subjects
            .get_mut(&k.table)
            .expect("a subject")
            .relations
            .push(Relation {
                name: name.clone(),
                cardinality: Cardinality::ManyToOne,
                target,
                columns: k.columns.clone(),
                target_columns: k.target_columns.clone(),
                constraint: k.name.clone(),
                description: description.clone(),
                indexed: k.indexed,
            });
        subjects
            .get_mut(&k.target)
            .expect("a subject")
            .relations
            .push(Relation {
                name: reverse,
                cardinality: Cardinality::OneToMany,
                target: holder,
                columns: k.target_columns.clone(),
                target_columns: k.columns.clone(),
                constraint: k.name.clone(),
                description,
                indexed: k.indexed,
            });
    }

    let mut subjects: Vec<Subject> = subjects.into_values().collect();
    for s in &mut subjects {
        s.relations.sort_by(|a, b| a.name.cmp(&b.name));
    }
    subjects.sort_by(|a, b| a.name.cmp(&b.name));

    let mut tables: Vec<Table> = raw
        .tables
        .iter()
        .map(|t| Table {
            schema: t.schema.clone(),
            name: t.name.clone(),
            description: described(t.description.clone()),
            triggers: triggers.remove(&t.id).unwrap_or_default(),
            readable: t.readable,
        })
        .collect();
    tables.sort_by(|a, b| (&a.schema, &a.name).cmp(&(&b.schema, &b.name)));

    Ok(Catalog {
        role: role.to_owned(),
        tables,
        subjects,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A small schema, as introspection would read it: districts, their
    /// customers, the customers' orders and the transfers between two
    /// districts; `payouts` the role cannot read.
    pub(crate) fn sample() -> Catalog {
        let table = |id, name: &str, readable| RawTable {
            id,
            schema: "public".into(),
            name: name.into(),
            description: Some(format!("The {name}.")),
            readable,
        };
        let column = |table, name: &str, ty| RawColumn {
            table,
            name: name.into(),
            nullable: false,
            description: Some(format!("The {name}.")),
            readable: true,
            ty,
        };
        let key = |name: &str, table, target, column: &str| RawForeignKey {
            name: name.into(),
            table,
            target,
            columns: vec![column.into()],
            target_columns: vec!["id".into()],
            description: None,
            indexed: true,
        };
        let raw = Raw {
            tables: vec![
                table(1, "districts", true),
                table(2, "customers", true),
                table(3, "orders", true),
                table(4, "transfers", true),
                table(5, "payouts", false),
            ],
            columns: vec![
                column(1, "id", FieldType::Integer),
                column(1, "name", FieldType::Text),
                column(2, "id", FieldType::Integer),
                column(2, "district_id", FieldType::Integer),
                column(2, "name", FieldType::Text),
                column(3, "id", FieldType::Uuid),
                column(3, "customer_id", FieldType::Integer),
                column(3, "total", FieldType::Decimal),
                column(4, "id", FieldType::Integer),
                column(4, "origin_id", FieldType::Integer),
                column(4, "destination_id", FieldType::Integer),
                column(5, "id", FieldType::Integer),
            ],
            foreign_keys: vec![
                key("customers_district_id_fkey", 2, 1, "district_id"),
                key("orders_customer_id_fkey", 3, 2, "customer_id"),
                key("transfers_origin_id_fkey", 4, 1, "origin_id"),
                key("transfers_destination_id_fkey", 4, 1, "destination_id"),
            ],
            triggers: Vec::new(),
        };
        build("automations", raw).expect("a catalogue")
    }

    fn relations(catalog: &Catalog, subject: &str) -> Vec<(String, Cardinality, String)> {
        catalog
            .subject(subject)
            .unwrap()
            .relations()
            .iter()
            .map(|r| (r.name().to_owned(), r.cardinality(), r.target().to_owned()))
            .collect()
    }

    #[test]
    fn a_key_is_a_relation_each_way_named_after_its_column_and_its_holder() {
        let catalog = sample();
        assert_eq!(
            relations(&catalog, "customers"),
            [
                (
                    "district".into(),
                    Cardinality::ManyToOne,
                    "districts".into()
                ),
                ("orders".into(), Cardinality::OneToMany, "orders".into()),
            ]
        );
        assert_eq!(
            relations(&catalog, "districts"),
            [
                (
                    "customers".into(),
                    Cardinality::OneToMany,
                    "customers".into()
                ),
                (
                    "transfers_by_destination".into(),
                    Cardinality::OneToMany,
                    "transfers".into()
                ),
                (
                    "transfers_by_origin".into(),
                    Cardinality::OneToMany,
                    "transfers".into()
                ),
            ]
        );
    }

    #[test]
    fn a_table_the_role_cannot_read_is_a_table_and_no_subject() {
        let catalog = sample();
        assert!(catalog.subject("payouts").is_none());
        let payouts = catalog.tables().iter().find(|t| t.name() == "payouts");
        assert!(!payouts.unwrap().is_subject());
    }

    #[test]
    fn a_relation_name_a_field_holds_is_the_constraints() {
        let raw = Raw {
            tables: vec![
                RawTable {
                    id: 1,
                    schema: "public".into(),
                    name: "a".into(),
                    description: None,
                    readable: true,
                },
                RawTable {
                    id: 2,
                    schema: "public".into(),
                    name: "b".into(),
                    description: None,
                    readable: true,
                },
            ],
            columns: ["id", "b_id", "b", "a_b_fkey"]
                .into_iter()
                .map(|name| RawColumn {
                    table: 1,
                    name: name.into(),
                    nullable: true,
                    description: Some("   ".into()),
                    readable: true,
                    ty: FieldType::Integer,
                })
                .chain(std::iter::once(RawColumn {
                    table: 2,
                    name: "id".into(),
                    nullable: false,
                    description: None,
                    readable: true,
                    ty: FieldType::Integer,
                }))
                .collect(),
            foreign_keys: vec![RawForeignKey {
                name: "a_b_fkey".into(),
                table: 1,
                target: 2,
                columns: vec!["b_id".into()],
                target_columns: vec!["id".into()],
                description: None,
                indexed: false,
            }],
            triggers: Vec::new(),
        };
        let catalog = build("r", raw).unwrap();
        let a = catalog.subject("a").unwrap();
        assert_eq!(a.relations()[0].name(), "a_b_fkey_2");
        assert_eq!(a.field("b").unwrap().description(), None);
    }

    #[test]
    fn two_readable_tables_of_one_name_are_refused() {
        let raw = Raw {
            tables: ["one", "two"]
                .into_iter()
                .enumerate()
                .map(|(i, schema)| RawTable {
                    id: i as i64,
                    schema: schema.into(),
                    name: "orders".into(),
                    description: None,
                    readable: true,
                })
                .collect(),
            ..Raw::default()
        };
        let err = build("r", raw).unwrap_err();
        assert_eq!(
            err.to_string(),
            "two readable tables are named orders, in the schemas one and two: introspect one of them"
        );
    }
}
