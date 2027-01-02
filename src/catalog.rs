use crate::model::{
    Cardinality, Field, FieldType, Relation, Subject, Table, Trigger, Visible, Watch,
};
use crate::{Error, Finding};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The facts an application offers its automations: every table and view
/// of the introspected schemas, and the subjects among them — the ones the
/// role can read, with the columns it can read and the relations between
/// them.
///
/// Built by [`Catalog::introspect`] from the database itself: its tables,
/// views, columns, types, comments, foreign keys and what the role is
/// granted; a view's keys, which the database does not hold, are declared
/// ([`Catalog::introspect_with`], [`View`](crate::View)).
/// Which rows the role sees of a subject is row-level security's to decide,
/// when a fact is read; the catalogue says what can be asked, not of whom.
/// A table, column or relation whose name a fact path cannot say is left
/// out, and [`Catalog::lint`] reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalog {
    pub(crate) role: String,
    pub(crate) tables: Vec<Table>,
    pub(crate) subjects: Vec<Subject>,
    pub(crate) findings: Vec<Finding>,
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

    /// The subject named `name`, if the role can read a table or view so
    /// named.
    pub fn subject(&self, name: &str) -> Option<&Subject> {
        self.subjects
            .binary_search_by(|s| s.name.as_str().cmp(name))
            .ok()
            .map(|i| &self.subjects[i])
    }

    /// Every table and view of the introspected schemas, subjects or not, in
    /// schema and name order.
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
    /// The column that names a row's tenant, if one was said.
    pub(crate) tenant: Option<String>,
    /// What a sweep needs to know of each table and view, by its id.
    pub(crate) details: HashMap<i64, RawDetail>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RawDetail {
    /// Each column's type as a cast names it, if the role may.
    pub(crate) types: BTreeMap<String, String>,
    pub(crate) watch: Option<Watch>,
    pub(crate) walk: Option<Vec<String>>,
    pub(crate) visible: Visible,
    /// The columns of each whole, valid B-tree index of the table — of the
    /// one under a view — in order, as far as it orders them one way.
    pub(crate) indexes: Vec<Vec<String>>,
}

#[derive(Debug)]
pub(crate) struct RawTable {
    pub(crate) id: i64,
    pub(crate) schema: String,
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) readable: bool,
    pub(crate) primary_key: Vec<String>,
    /// The columns of each unique key, the primary key's among them.
    pub(crate) unique_keys: Vec<Vec<String>>,
    pub(crate) view: bool,
    /// A view that is `security_barrier` or `security_invoker`.
    pub(crate) guarded: bool,
}

#[derive(Debug)]
pub(crate) struct RawColumn {
    pub(crate) table: i64,
    pub(crate) name: String,
    pub(crate) nullable: bool,
    pub(crate) description: Option<String>,
    pub(crate) readable: bool,
    pub(crate) ty: FieldType,
    pub(crate) naive: bool,
    pub(crate) plain: bool,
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

/// The words CEL reserves: a name that is one cannot be a condition's
/// identifier.
pub(crate) const RESERVED: &[&str] = &[
    "as",
    "break",
    "const",
    "continue",
    "else",
    "false",
    "for",
    "function",
    "if",
    "import",
    "in",
    "let",
    "loop",
    "namespace",
    "null",
    "package",
    "return",
    "true",
    "var",
    "void",
    "while",
];

/// Whether `name` can be a segment of a fact path, and an identifier of a
/// condition: an ASCII letter or `_`, then letters, digits and `_`, and no
/// reserved word.
pub(crate) fn is_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !RESERVED.contains(&name)
}

fn described(comment: Option<String>) -> Option<String> {
    comment.filter(|c| !c.trim().is_empty())
}

/// A relation and the name it falls back to when its own is taken.
struct Candidate {
    subject: i64,
    fallback: String,
    relation: Relation,
}

/// The name a foreign key's many-to-one relation reads as: its one column
/// without `_id`, a column the key shares by name with the table it
/// references — a tenant's, carried by a composite key — not counted, or
/// where every column is shared, the tenant's alone. None when that leaves
/// not one such column.
fn readable_name<'k>(key: &'k RawForeignKey, tenant: Option<&str>) -> Option<&'k str> {
    let pairs = || key.columns.iter().zip(&key.target_columns);
    let mut own: Vec<&String> = pairs().filter(|(c, t)| c != t).map(|(c, _)| c).collect();
    if own.is_empty() {
        own = pairs()
            .filter(|(c, _)| Some(c.as_str()) != tenant)
            .map(|(c, _)| c)
            .collect();
    }
    if own.is_empty() {
        own = key.columns.iter().collect();
    }
    match own.as_slice() {
        [column] => column.strip_suffix("_id").filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// What the linter says of `subject` where automations sweep it: that its
/// changes are not noted; or, when they are, that no index serves a walk of
/// one owner's keys, and that which of its rows are seen cannot be told.
fn unswept(subject: &Subject, indexes: &[Vec<String>]) -> Vec<Finding> {
    let (schema, table) = (subject.schema.clone(), subject.name.clone());
    let Some(watch) = &subject.watch else {
        return vec![Finding::UnwatchedTable { schema, table }];
    };
    let mut findings = Vec::new();
    if let Some(key) = subject.walk.as_ref().or(subject.primary_key.as_ref()) {
        let owner = watch.owner.as_ref().map(|(column, _)| column.as_str());
        let columns: Vec<String> = owner
            .into_iter()
            .chain(
                key.iter()
                    .map(|c| watch.column(c))
                    .filter(|c| Some(*c) != owner),
            )
            .map(str::to_owned)
            .collect();
        if !indexes.iter().any(|i| i.starts_with(&columns)) {
            findings.push(Finding::UnindexedWalk {
                schema: schema.clone(),
                table: table.clone(),
                columns,
            });
        }
    }
    if let Some(why) = subject.visible.untold.clone() {
        findings.push(Finding::UntoldVisibility { schema, table, why });
    }
    findings
}

pub(crate) fn build(role: &str, raw: Raw) -> Result<Catalog, Error> {
    let mut findings = BTreeSet::new();
    let mut details = raw.details;
    let invalid = |schema: &str, table: &str, name: &str| Finding::InvalidName {
        schema: schema.to_owned(),
        table: table.to_owned(),
        name: name.to_owned(),
    };

    let mut subjects: BTreeMap<i64, Subject> = BTreeMap::new();
    let mut names: HashMap<&str, &RawTable> = HashMap::new();
    for t in raw.tables.iter().filter(|t| t.readable) {
        if !is_name(&t.name) {
            findings.insert(invalid(&t.schema, &t.name, &t.name));
            continue;
        }
        if let Some(first) = names.insert(&t.name, t) {
            return Err(Error::DuplicateSubject {
                name: t.name.clone(),
                schemas: [first.schema.clone(), t.schema.clone()],
            });
        }
        if t.view && !t.guarded {
            findings.insert(Finding::UnguardedView {
                schema: t.schema.clone(),
                view: t.name.clone(),
            });
        }
        subjects.insert(
            t.id,
            Subject {
                schema: t.schema.clone(),
                name: t.name.clone(),
                description: described(t.description.clone()),
                primary_key: None,
                fields: Vec::new(),
                relations: Vec::new(),
                watch: None,
                walk: None,
                visible: Visible::default(),
            },
        );
    }

    let mut readable: HashMap<i64, HashSet<String>> = HashMap::new();
    for c in raw.columns.into_iter().filter(|c| c.readable) {
        let Some(subject) = subjects.get_mut(&c.table) else {
            continue;
        };
        readable.entry(c.table).or_default().insert(c.name.clone());
        if !is_name(&c.name) {
            findings.insert(invalid(&subject.schema, &subject.name, &c.name));
            continue;
        }
        let description = described(c.description);
        if description.is_none() {
            findings.insert(Finding::UndescribedColumn {
                schema: subject.schema.clone(),
                table: subject.name.clone(),
                column: c.name.clone(),
            });
        }
        let declared = details
            .get_mut(&c.table)
            .and_then(|d| d.types.remove(&c.name));
        subject.fields.push(Field {
            name: c.name,
            ty: c.ty,
            nullable: c.nullable,
            description,
            naive: c.naive,
            plain: c.plain,
            declared,
        });
    }

    let reads = |table: i64, columns: &[String]| {
        readable
            .get(&table)
            .is_some_and(|r| columns.iter().all(|c| r.contains(c)))
    };
    let mut said: HashMap<i64, Vec<Finding>> = HashMap::new();
    for t in &raw.tables {
        if let Some(subject) = subjects.get_mut(&t.id) {
            let detail = details.entry(t.id).or_default();
            if !t.primary_key.is_empty() && reads(t.id, &t.primary_key) {
                subject.primary_key = Some(t.primary_key.clone());
                subject.walk = detail.walk.clone();
            }
            subject.watch = detail.watch.clone();
            subject.visible = detail.visible.clone();
            said.insert(t.id, unswept(subject, &detail.indexes));
        }
    }

    let mut candidates: Vec<Candidate> = Vec::new();
    for k in raw
        .foreign_keys
        .iter()
        .filter(|k| reads(k.table, &k.columns) && reads(k.target, &k.target_columns))
    {
        let (holder, target) = (&subjects[&k.table], &subjects[&k.target]);
        if !k.indexed {
            findings.insert(Finding::UnindexedForeignKey {
                schema: holder.schema.clone(),
                table: holder.name.clone(),
                constraint: k.name.clone(),
                columns: k.columns.clone(),
            });
        }
        let forward = readable_name(k, raw.tenant.as_deref()).unwrap_or(&k.name);
        let description = described(k.description.clone());
        candidates.push(Candidate {
            subject: k.target,
            fallback: format!("{}_by_{}", holder.name, k.name),
            relation: Relation {
                name: format!("{}_by_{forward}", holder.name),
                cardinality: Cardinality::OneToMany,
                target: holder.name.clone(),
                columns: k.target_columns.clone(),
                target_columns: k.columns.clone(),
                constraint: k.name.clone(),
                description: description.clone(),
            },
        });
        candidates.push(Candidate {
            subject: k.table,
            fallback: k.name.clone(),
            relation: Relation {
                name: forward.to_owned(),
                cardinality: Cardinality::ManyToOne,
                target: target.name.clone(),
                columns: k.columns.clone(),
                target_columns: k.target_columns.clone(),
                constraint: k.name.clone(),
                description,
            },
        });
    }

    // A relation takes its readable name when no field or other relation of
    // its subject has it, and else its constraint's; one that has neither
    // to itself is left out. A readable name kept is never displaced by a
    // constraint's.
    let fields: HashSet<(i64, &str)> = subjects
        .iter()
        .flat_map(|(id, s)| s.fields.iter().map(move |f| (*id, f.name.as_str())))
        .collect();
    let mut uses: HashMap<(i64, String), usize> = HashMap::new();
    for c in &candidates {
        *uses
            .entry((c.subject, c.relation.name.clone()))
            .or_default() += 1;
    }
    let free = |id: i64, name: &str, uses: &HashMap<(i64, String), usize>| {
        !fields.contains(&(id, name)) && uses[&(id, name.to_owned())] == 1
    };
    let mut kept: Vec<(i64, Relation)> = Vec::with_capacity(candidates.len());
    let mut fallbacks: Vec<Candidate> = Vec::new();
    for c in candidates {
        let subject = &subjects[&c.subject];
        let name = &c.relation.name;
        if !is_name(name) {
            findings.insert(invalid(&subject.schema, &subject.name, name));
        } else if free(c.subject, name, &uses) {
            kept.push((c.subject, c.relation));
            continue;
        } else {
            findings.insert(Finding::NameTaken {
                schema: subject.schema.clone(),
                table: subject.name.clone(),
                name: name.clone(),
            });
        }
        if c.fallback != c.relation.name {
            fallbacks.push(c);
        }
    }
    let mut uses: HashMap<(i64, String), usize> = HashMap::new();
    for (id, r) in &kept {
        *uses.entry((*id, r.name.clone())).or_default() += 1;
    }
    for c in &fallbacks {
        *uses.entry((c.subject, c.fallback.clone())).or_default() += 1;
    }
    for mut c in fallbacks {
        let subject = &subjects[&c.subject];
        if !is_name(&c.fallback) {
            findings.insert(invalid(&subject.schema, &subject.name, &c.fallback));
        } else if free(c.subject, &c.fallback, &uses) {
            c.relation.name = c.fallback;
            kept.push((c.subject, c.relation));
        } else {
            findings.insert(Finding::NameTaken {
                schema: subject.schema.clone(),
                table: subject.name.clone(),
                name: c.fallback,
            });
        }
    }
    for (id, r) in kept {
        subjects.get_mut(&id).expect("a subject").relations.push(r);
    }

    let mut subjects: Vec<Subject> = subjects.into_values().collect();
    for s in &mut subjects {
        s.relations.sort_by(|a, b| a.name.cmp(&b.name));
    }
    subjects.sort_by(|a, b| a.name.cmp(&b.name));

    let mut triggers: HashMap<i64, Vec<Trigger>> = HashMap::new();
    for t in raw.triggers {
        triggers.entry(t.table).or_default().push(Trigger {
            name: t.name,
            function_schema: t.function_schema,
            function: t.function,
        });
    }
    let mut tables: Vec<Table> = raw
        .tables
        .iter()
        .map(|t| Table {
            schema: t.schema.clone(),
            name: t.name.clone(),
            description: described(t.description.clone()),
            triggers: triggers.remove(&t.id).unwrap_or_default(),
            subject: t.readable && is_name(&t.name),
            view: t.view,
            watched: details.get(&t.id).is_some_and(|d| d.watch.is_some()),
            unswept: said.remove(&t.id).unwrap_or_default(),
        })
        .collect();
    tables.sort_by(|a, b| (&a.schema, &a.name).cmp(&(&b.schema, &b.name)));

    Ok(Catalog {
        role: role.to_owned(),
        tables,
        subjects,
        findings: findings.into_iter().collect(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn table(id: i64, name: &str, readable: bool) -> RawTable {
        RawTable {
            id,
            schema: "public".into(),
            name: name.into(),
            description: Some(format!("The {name}.")),
            readable,
            primary_key: vec!["id".into()],
            unique_keys: vec![vec!["id".into()]],
            view: false,
            guarded: false,
        }
    }

    fn column(table: i64, name: &str, ty: FieldType) -> RawColumn {
        RawColumn {
            table,
            name: name.into(),
            nullable: false,
            description: Some(format!("The {name}.")),
            readable: true,
            naive: false,
            plain: matches!(ty, FieldType::Integer | FieldType::Boolean),
            ty,
        }
    }

    fn key(name: &str, table: i64, target: i64, column: &str) -> RawForeignKey {
        RawForeignKey {
            name: name.into(),
            table,
            target,
            columns: vec![column.into()],
            target_columns: vec!["id".into()],
            description: None,
            indexed: true,
        }
    }

    /// A small schema, as introspection would read it: districts, their
    /// customers, the customers' orders and the transfers between two
    /// districts; `payouts` the role cannot read. A customer's notes are
    /// JSON and its tags an array, which no condition can use.
    pub(crate) fn sample() -> Catalog {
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
                column(2, "birthday", FieldType::Date),
                column(2, "vip", FieldType::Boolean),
                column(2, "notes", FieldType::Json),
                column(2, "tags", FieldType::Other("text[]".into())),
                column(3, "id", FieldType::Uuid),
                column(3, "customer_id", FieldType::Integer),
                column(3, "total", FieldType::Decimal),
                column(
                    3,
                    "status",
                    FieldType::Enum {
                        name: "order_status".into(),
                        values: vec!["open".into(), "paid".into(), "shipped".into()],
                    },
                ),
                column(3, "placed_at", FieldType::Timestamp),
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
            tenant: None,
            details: HashMap::new(),
        };
        build("automations", raw).expect("a catalogue")
    }

    /// [`sample`], and the values of the fields the customers' and the
    /// orders' owners add, a row per record and field.
    pub(crate) fn with_values() -> Catalog {
        let raw = Raw {
            tables: vec![
                table(1, "districts", true),
                table(2, "customers", true),
                table(3, "orders", true),
                table(6, "customer_values", true),
                table(7, "order_values", true),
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
                column(3, "placed_at", FieldType::Timestamp),
                column(6, "id", FieldType::Integer),
                column(6, "customer_id", FieldType::Integer),
                column(6, "field_id", FieldType::Uuid),
                column(6, "value", FieldType::Text),
                column(7, "id", FieldType::Integer),
                column(7, "order_id", FieldType::Uuid),
                column(7, "field_id", FieldType::Integer),
                column(7, "value", FieldType::Text),
            ],
            foreign_keys: vec![
                key("customers_district_id_fkey", 2, 1, "district_id"),
                key("orders_customer_id_fkey", 3, 2, "customer_id"),
                key("customer_values_customer_id_fkey", 6, 2, "customer_id"),
                key("order_values_order_id_fkey", 7, 3, "order_id"),
            ],
            triggers: Vec::new(),
            tenant: None,
            details: HashMap::new(),
        };
        build("automations", raw).expect("a catalogue")
    }

    /// A table `a` of `tenant_id` and `id`, its key `id`, with what a sweep
    /// needs to know of it.
    pub(crate) fn swept(detail: RawDetail) -> Catalog {
        let raw = Raw {
            tables: vec![table(1, "a", true)],
            columns: vec![
                column(1, "tenant_id", FieldType::Integer),
                column(1, "id", FieldType::Integer),
            ],
            details: HashMap::from([(1, detail)]),
            ..Raw::default()
        };
        build("automations", raw).expect("a catalogue")
    }

    /// How the changes of `base.a` are noted, an owner's by `tenant_id`.
    pub(crate) fn watch() -> Watch {
        Watch {
            source: "base.a".into(),
            schema: "base".into(),
            table: "a".into(),
            owner: Some(("tenant_id".into(), "\"pg_catalog\".\"int4\"".into())),
            columns: BTreeMap::new(),
        }
    }

    fn indexed(indexes: &[&[&str]]) -> Vec<Vec<String>> {
        indexes
            .iter()
            .map(|i| i.iter().map(|c| (*c).to_owned()).collect())
            .collect()
    }

    fn said(catalog: &Catalog) -> Vec<String> {
        catalog.tables()[0]
            .unswept
            .iter()
            .map(Finding::key)
            .collect()
    }

    #[test]
    fn a_subject_keeps_how_it_is_swept_and_its_columns_types() {
        let visible = Visible {
            columns: BTreeSet::from(["archived_at".to_owned()]),
            rules: vec!["(archived_at IS NULL)".into()],
            untold: None,
        };
        let catalog = swept(RawDetail {
            types: BTreeMap::from([("id".into(), "\"pg_catalog\".\"int8\"".into())]),
            watch: Some(watch()),
            walk: Some(vec!["id".into()]),
            visible: visible.clone(),
            indexes: Vec::new(),
        });
        let a = catalog.subject("a").unwrap();
        assert_eq!(a.watch, Some(watch()));
        assert_eq!(a.walk, Some(vec!["id".to_owned()]));
        assert_eq!(a.visible, visible);
        assert_eq!(
            a.field("id").unwrap().declared.as_deref(),
            Some("\"pg_catalog\".\"int8\"")
        );
        // The role may not name this one.
        assert_eq!(a.field("tenant_id").unwrap().declared, None);
        assert!(catalog.tables()[0].is_watched());
    }

    #[test]
    fn a_table_nothing_notes_is_said_so_and_nothing_else() {
        let catalog = swept(RawDetail {
            visible: Visible {
                untold: Some("a policy asks the time".into()),
                ..Visible::default()
            },
            ..RawDetail::default()
        });
        assert!(!catalog.tables()[0].is_watched());
        assert_eq!(said(&catalog), ["unwatched-table:public.a"]);
        // Of no interest until the application says it is swept.
        assert!(catalog.findings.is_empty());
    }

    #[test]
    fn a_walk_is_indexed_by_the_owner_and_then_the_key_in_its_order() {
        let watched = |owner: bool, indexes: &[&[&str]]| {
            let mut watch = watch();
            if !owner {
                watch.owner = None;
            }
            said(&swept(RawDetail {
                watch: Some(watch),
                indexes: indexed(indexes),
                ..RawDetail::default()
            }))
        };
        let unindexed = ["unindexed-walk:public.a"];
        assert_eq!(watched(true, &[&["id"], &["id", "tenant_id"]]), unindexed);
        assert_eq!(watched(true, &[&["tenant_id"]]), unindexed);
        assert!(watched(true, &[&["id"], &["tenant_id", "id", "x"]]).is_empty());
        assert_eq!(watched(false, &[&["tenant_id", "id"]]), unindexed);
        assert!(watched(false, &[&["id"]]).is_empty());
    }

    #[test]
    fn a_walk_is_of_the_columns_under_a_view_the_owners_named_once() {
        let mut watch = watch();
        watch.columns = BTreeMap::from([("id".into(), "uid".into()), ("sum".into(), "".into())]);
        assert_eq!(watch.column("id"), "uid");
        assert_eq!(watch.column("tenant_id"), "tenant_id");
        assert_eq!(watch.column("sum"), "");
        let detail = |walk: &[&str]| RawDetail {
            watch: Some(watch.clone()),
            walk: Some(walk.iter().map(|c| (*c).to_owned()).collect()),
            ..RawDetail::default()
        };
        let columns = |walk: &[&str]| match swept(detail(walk)).tables()[0].unswept.as_slice() {
            [Finding::UnindexedWalk { columns, .. }] => columns.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(columns(&["id"]), ["tenant_id", "uid"]);
        assert_eq!(columns(&["id", "tenant_id"]), ["tenant_id", "uid"]);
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

    fn relation(
        name: &str,
        cardinality: Cardinality,
        target: &str,
    ) -> (String, Cardinality, String) {
        (name.into(), cardinality, target.into())
    }

    #[test]
    fn a_key_is_a_relation_each_way_named_after_its_column_and_its_holder() {
        use Cardinality::{ManyToOne, OneToMany};
        let catalog = sample();
        assert_eq!(
            relations(&catalog, "customers"),
            [
                relation("district", ManyToOne, "districts"),
                relation("orders_by_customer", OneToMany, "orders"),
            ]
        );
        assert_eq!(
            relations(&catalog, "districts"),
            [
                relation("customers_by_district", OneToMany, "customers"),
                relation("transfers_by_destination", OneToMany, "transfers"),
                relation("transfers_by_origin", OneToMany, "transfers"),
            ]
        );
        assert_eq!(
            catalog.subject("orders").unwrap().primary_key(),
            Some(&["id".to_owned()][..])
        );
    }

    #[test]
    fn a_table_the_role_cannot_read_is_a_table_and_no_subject() {
        let catalog = sample();
        assert!(catalog.subject("payouts").is_none());
        let payouts = catalog.tables().iter().find(|t| t.name() == "payouts");
        assert!(!payouts.unwrap().is_subject());
    }

    /// Two tables, `a` holding `b_id` to `b`, with the columns of `a` given.
    fn pair(columns: &[&str], extra: Vec<RawForeignKey>) -> Raw {
        let mut foreign_keys = vec![key("a_b_id_fkey", 1, 2, "b_id")];
        foreign_keys.extend(extra);
        Raw {
            tables: vec![table(1, "a", true), table(2, "b", true)],
            columns: columns
                .iter()
                .map(|c| column(1, c, FieldType::Integer))
                .chain([column(2, "id", FieldType::Integer)])
                .collect(),
            foreign_keys,
            triggers: Vec::new(),
            tenant: None,
            details: HashMap::new(),
        }
    }

    #[test]
    fn a_relation_keeps_its_name_whatever_else_the_schema_gains() {
        let before = build("r", pair(&["id", "b_id"], Vec::new())).unwrap();
        let after = build(
            "r",
            pair(
                &["id", "b_id", "other_b_id"],
                vec![key("a_other_b_id_fkey", 1, 2, "other_b_id")],
            ),
        )
        .unwrap();
        for catalog in [&before, &after] {
            assert!(catalog.resolve("a", "b.id").is_ok());
            assert!(catalog.resolve("b", "a_by_b.id").is_ok());
        }
        assert!(after.resolve("b", "a_by_other_b.id").is_ok());
    }

    #[test]
    fn a_relation_whose_name_a_field_has_is_named_after_its_constraint_and_found() {
        let catalog = build("r", pair(&["id", "b_id", "b"], Vec::new())).unwrap();
        let a = catalog.subject("a").unwrap();
        assert!(a.relation("b").is_none());
        assert!(a.field("b").is_some());
        assert_eq!(a.relation("a_b_id_fkey").unwrap().target(), "b");
        assert!(catalog.subject("b").unwrap().relation("a_by_b").is_some());
        assert_eq!(
            catalog.findings,
            [Finding::NameTaken {
                schema: "public".into(),
                table: "a".into(),
                name: "b".into(),
            }]
        );
    }

    /// `agents` refers to `users` by a key that carries the tenant.
    fn tenanted(keys: Vec<RawForeignKey>, agent_columns: &[&str]) -> Raw {
        Raw {
            tables: vec![table(1, "agents", true), table(2, "users", true)],
            columns: agent_columns
                .iter()
                .map(|c| column(1, c, FieldType::Integer))
                .chain(["tenant_id", "id", "user_id"].map(|c| column(2, c, FieldType::Integer)))
                .collect(),
            foreign_keys: keys,
            triggers: Vec::new(),
            tenant: None,
            details: HashMap::new(),
        }
    }

    fn composite(name: &str, columns: &[&str], target_columns: &[&str]) -> RawForeignKey {
        RawForeignKey {
            columns: columns.iter().map(|c| (*c).to_owned()).collect(),
            target_columns: target_columns.iter().map(|c| (*c).to_owned()).collect(),
            ..key(name, 1, 2, "")
        }
    }

    #[test]
    fn a_composite_key_is_named_after_its_column_the_target_does_not_share() {
        use Cardinality::{ManyToOne, OneToMany};
        let keys = vec![
            composite(
                "agents_responsible_user_id_fkey",
                &["tenant_id", "responsible_user_id"],
                &["tenant_id", "id"],
            ),
            composite(
                "agents_user_ref",
                &["user_id", "tenant_id"],
                &["user_id", "tenant_id"],
            ),
        ];
        let columns = ["tenant_id", "id", "responsible_user_id", "user_id"];
        let catalog = build("r", tenanted(keys, &columns)).unwrap();
        assert_eq!(
            relations(&catalog, "agents"),
            [
                relation("agents_user_ref", ManyToOne, "users"),
                relation("responsible_user", ManyToOne, "users"),
            ]
        );
        assert_eq!(
            relations(&catalog, "users"),
            [
                relation("agents_by_agents_user_ref", OneToMany, "agents"),
                relation("agents_by_responsible_user", OneToMany, "agents"),
            ]
        );
        assert!(catalog.findings.is_empty(), "{:?}", catalog.findings);
    }

    #[test]
    fn two_relations_of_one_name_are_both_named_after_their_constraints() {
        let keys = vec![
            composite(
                "agents_tenant_id_user_id_fkey",
                &["tenant_id", "user_id"],
                &["tenant_id", "id"],
            ),
            composite("agents_user_id_fkey", &["user_id"], &["id"]),
        ];
        let catalog = build("r", tenanted(keys, &["tenant_id", "id", "user_id"])).unwrap();
        let names =
            |s: &str| -> Vec<String> { relations(&catalog, s).into_iter().map(|r| r.0).collect() };
        assert_eq!(
            names("agents"),
            ["agents_tenant_id_user_id_fkey", "agents_user_id_fkey"]
        );
        assert_eq!(
            names("users"),
            [
                "agents_by_agents_tenant_id_user_id_fkey",
                "agents_by_agents_user_id_fkey"
            ]
        );
        let keys: Vec<String> = catalog.findings.iter().map(Finding::key).collect();
        assert_eq!(
            keys,
            [
                "name-taken:public.agents.user",
                "name-taken:public.users.agents_by_user"
            ]
        );
    }

    #[test]
    fn a_relation_whose_constraints_name_is_taken_too_is_left_out() {
        let keys = vec![composite("agents_user_id_fkey", &["user_id"], &["id"])];
        let columns = ["id", "user_id", "user", "agents_user_id_fkey"];
        let catalog = build("r", tenanted(keys, &columns)).unwrap();
        assert!(catalog.subject("agents").unwrap().relations().is_empty());
        assert!(catalog
            .subject("users")
            .unwrap()
            .relation("agents_by_user")
            .is_some());
        let keys: Vec<String> = catalog.findings.iter().map(Finding::key).collect();
        assert_eq!(
            keys,
            [
                "name-taken:public.agents.agents_user_id_fkey",
                "name-taken:public.agents.user"
            ]
        );
    }

    #[test]
    fn a_readable_view_neither_barrier_nor_invoker_is_found() {
        let view = |id, name: &str, guarded| RawTable {
            view: true,
            guarded,
            primary_key: Vec::new(),
            ..table(id, name, true)
        };
        let raw = Raw {
            tables: vec![
                view(1, "guarded", true),
                view(2, "open", false),
                RawTable {
                    readable: false,
                    ..view(3, "hidden", false)
                },
            ],
            ..Raw::default()
        };
        let catalog = build("r", raw).unwrap();
        assert_eq!(
            catalog.findings,
            [Finding::UnguardedView {
                schema: "public".into(),
                view: "open".into(),
            }]
        );
        assert!(catalog.tables().iter().all(Table::is_view));
        assert_eq!(catalog.subject("open").unwrap().primary_key(), None);
    }

    #[test]
    fn a_name_no_path_can_say_is_left_out_and_found() {
        let mut raw = pair(&["id", "b_id", "x.y", "in"], Vec::new());
        raw.tables.push(table(3, "Order-Lines", true));
        raw.foreign_keys[0].columns = vec!["x.y".into()];
        raw.foreign_keys[0].name = "a.to.b".into();
        let catalog = build("r", raw).unwrap();
        let a = catalog.subject("a").unwrap();
        let fields: Vec<&str> = a.fields().iter().map(|f| f.name()).collect();
        assert_eq!(fields, ["id", "b_id"]);
        assert!(a.relations().is_empty());
        assert!(catalog.subject("Order-Lines").is_none());
        let invalid: Vec<String> = catalog.findings.iter().map(Finding::key).collect();
        assert_eq!(
            invalid,
            [
                "invalid-name:public.Order-Lines.Order-Lines",
                "invalid-name:public.a.a.to.b",
                "invalid-name:public.a.in",
                "invalid-name:public.a.x.y",
                "invalid-name:public.b.a_by_a.to.b",
            ]
        );
    }

    #[test]
    fn a_name_is_an_identifier_and_no_reserved_word() {
        for name in ["a", "_a", "customer_id", "Order2"] {
            assert!(is_name(name), "{name}");
        }
        for name in ["", "2a", "a.b", "a-b", "año", "in", "null", "package"] {
            assert!(!is_name(name), "{name}");
        }
    }

    #[test]
    fn two_readable_tables_of_one_name_are_refused() {
        let raw = Raw {
            tables: ["one", "two"]
                .into_iter()
                .enumerate()
                .map(|(i, schema)| RawTable {
                    schema: schema.into(),
                    ..table(i as i64, "orders", true)
                })
                .collect(),
            ..Raw::default()
        };
        let err = build("r", raw).unwrap_err();
        assert_eq!(
            err.to_string(),
            "two readable tables or views are named orders, in the schemas one and two: introspect one of them"
        );
    }

    #[test]
    fn a_key_whose_columns_are_all_shared_counts_all_but_the_tenants() {
        let keys = || {
            vec![composite(
                "agents_tenant_id_user_id_fkey",
                &["tenant_id", "user_id"],
                &["tenant_id", "user_id"],
            )]
        };
        let columns = ["tenant_id", "id", "user_id"];
        let names = |catalog: &Catalog| -> Vec<String> {
            relations(catalog, "agents")
                .into_iter()
                .map(|r| r.0)
                .collect()
        };
        let unsaid = build("r", tenanted(keys(), &columns)).unwrap();
        assert_eq!(names(&unsaid), ["agents_tenant_id_user_id_fkey"]);
        let raw = Raw {
            tenant: Some("tenant_id".into()),
            ..tenanted(keys(), &columns)
        };
        assert_eq!(names(&build("r", raw).unwrap()), ["user"]);
    }

    #[test]
    fn a_readable_name_no_path_can_say_falls_back_to_the_constraint() {
        let keys = vec![composite("agents_in_fkey", &["in_id"], &["id"])];
        let catalog = build("r", tenanted(keys, &["id", "in_id"])).unwrap();
        let agents = catalog.subject("agents").unwrap();
        assert_eq!(agents.relation("agents_in_fkey").unwrap().target(), "users");
        assert!(catalog
            .subject("users")
            .unwrap()
            .relation("agents_by_in")
            .is_some());
        let keys: Vec<String> = catalog.findings.iter().map(Finding::key).collect();
        assert_eq!(keys, ["invalid-name:public.agents.in"]);
    }
}
