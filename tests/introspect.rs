//! The catalogue of `examples/schema.sql`, read from a database of its own
//! that `#[sqlx::test]` makes from `DATABASE_URL`.

use magic_automations::{
    engine, Cardinality, Catalog, Conventions, Error, FieldType, Finding, RlsBypass, Table,
};
use sqlx::PgPool;

const ROLE: &str = "automations_reader";

/// The sample schema, and its role. A role belongs to the whole server, so
/// every test's database shares it: made once, by whichever test gets there
/// first.
async fn shop(pool: &PgPool) {
    role(pool, ROLE, "").await;
    sqlx::raw_sql(include_str!("../examples/schema.sql"))
        .execute(pool)
        .await
        .unwrap();
}

fn subject_names(catalog: &Catalog) -> Vec<&str> {
    catalog.subjects().iter().map(|s| s.name()).collect()
}

#[sqlx::test(migrations = false)]
async fn the_subjects_are_the_tables_the_role_can_read(pool: PgPool) {
    shop(&pool).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    assert_eq!(catalog.role(), ROLE);
    assert_eq!(
        subject_names(&catalog),
        [
            "customers",
            "districts",
            "order_lines",
            "orders",
            "products",
            "shipments",
            "transfers"
        ]
    );
    let tables: Vec<(&str, bool)> = catalog
        .tables()
        .iter()
        .map(|t| (t.name(), t.is_subject()))
        .collect();
    assert_eq!(
        tables,
        [
            ("changes", false),
            ("customers", true),
            ("districts", true),
            ("order_lines", true),
            ("orders", true),
            ("payouts", false),
            ("products", true),
            ("shipments", true),
            ("transfers", true),
        ]
    );
    assert_eq!(
        catalog.subject("customers").unwrap().description(),
        Some("Someone who buys.")
    );
}

#[sqlx::test(migrations = false)]
async fn a_field_is_a_readable_column_typed_and_described(pool: PgPool) {
    shop(&pool).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();

    let orders = catalog.subject("orders").unwrap();
    let names: Vec<&str> = orders.fields().iter().map(|f| f.name()).collect();
    assert_eq!(names, ["id", "customer_id", "status", "total", "placed_at"]);
    let status = orders.field("status").unwrap();
    assert_eq!(
        status.ty(),
        &FieldType::Enum {
            name: "order_status".into(),
            values: vec!["open".into(), "paid".into(), "shipped".into()],
        }
    );
    assert_eq!(status.description(), Some("How far along it is."));
    assert!(!status.nullable());

    let ty = |subject: &str, field: &str| {
        catalog
            .subject(subject)
            .unwrap()
            .field(field)
            .unwrap()
            .ty()
            .clone()
    };
    assert_eq!(ty("orders", "id"), FieldType::Uuid);
    assert_eq!(ty("orders", "total"), FieldType::Decimal);
    assert_eq!(ty("orders", "placed_at"), FieldType::Timestamp);
    assert_eq!(ty("customers", "id"), FieldType::Integer);
    assert_eq!(ty("customers", "name"), FieldType::Text);
    assert_eq!(ty("customers", "birthday"), FieldType::Date);
    assert_eq!(ty("customers", "tags"), FieldType::Other("text[]".into()));
    assert_eq!(ty("products", "price"), FieldType::Decimal);
    assert_eq!(ty("products", "active"), FieldType::Boolean);
    assert_eq!(ty("products", "attributes"), FieldType::Json);
    assert_eq!(ty("order_lines", "quantity"), FieldType::Integer);

    let customers = catalog.subject("customers").unwrap();
    assert!(customers.field("birthday").unwrap().nullable());
    assert_eq!(customers.field("notes").unwrap().description(), None);
}

#[sqlx::test(migrations = false)]
async fn a_foreign_key_is_a_relation_both_ways(pool: PgPool) {
    shop(&pool).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let relations = |subject: &str| -> Vec<(String, Cardinality, String)> {
        catalog
            .subject(subject)
            .unwrap()
            .relations()
            .iter()
            .map(|r| (r.name().into(), r.cardinality(), r.target().into()))
            .collect()
    };
    use Cardinality::{ManyToOne, OneToMany};
    let r =
        |name: &str, cardinality, target: &str| (name.to_owned(), cardinality, target.to_owned());
    assert_eq!(
        relations("orders"),
        [
            r("customer", ManyToOne, "customers"),
            r("order_lines_by_order", OneToMany, "order_lines"),
        ]
    );
    // The payouts are out of sight, and so is the way to them.
    assert_eq!(
        relations("customers"),
        [
            r("district", ManyToOne, "districts"),
            r("orders_by_customer", OneToMany, "orders"),
        ]
    );
    assert_eq!(
        relations("districts"),
        [
            r("customers_by_district", OneToMany, "customers"),
            r("districts_by_parent", OneToMany, "districts"),
            r("parent", ManyToOne, "districts"),
            r("transfers_by_destination", OneToMany, "transfers"),
            r("transfers_by_origin", OneToMany, "transfers"),
        ]
    );

    let customer = catalog
        .subject("orders")
        .unwrap()
        .relation("customer")
        .unwrap();
    assert_eq!(customer.columns(), ["customer_id"]);
    assert_eq!(customer.target_columns(), ["id"]);
    assert_eq!(customer.constraint(), "orders_customer_id_fkey");
    assert_eq!(
        customer.description(),
        Some("The customer who placed the order.")
    );
    let orders = catalog
        .subject("customers")
        .unwrap()
        .relation("orders_by_customer")
        .unwrap();
    assert_eq!(orders.columns(), ["id"]);
    assert_eq!(orders.target_columns(), ["customer_id"]);
}

#[sqlx::test(migrations = false)]
async fn a_composite_key_on_a_partitioned_table_keeps_its_order(pool: PgPool) {
    shop(&pool).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let line = catalog
        .subject("shipments")
        .unwrap()
        .relation("line")
        .unwrap();
    assert_eq!(line.target(), "order_lines");
    assert_eq!(line.columns(), ["product_id", "order_id"]);
    assert_eq!(line.target_columns(), ["product_id", "order_id"]);
    let back = catalog
        .subject("order_lines")
        .unwrap()
        .relation("shipments_by_line")
        .unwrap();
    assert_eq!(back.columns(), ["product_id", "order_id"]);
    assert_eq!(back.target_columns(), ["product_id", "order_id"]);
    // The partition's copy of the key is not a key of its own.
    let keys = catalog
        .subjects()
        .iter()
        .flat_map(|s| s.relations())
        .filter(|r| r.constraint() == "line")
        .count();
    assert_eq!(keys, 2);
}

#[sqlx::test(migrations = false)]
async fn a_primary_key_is_its_columns_when_the_role_reads_them_all(pool: PgPool) {
    shop(&pool).await;
    sqlx::raw_sql(
        "CREATE TABLE notes (a int, b int, body text, PRIMARY KEY (b, a));
         GRANT SELECT (a, body) ON notes TO automations_reader;
         CREATE TABLE pairs (a int, b int, PRIMARY KEY (b, a));
         GRANT SELECT ON pairs TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let key = |s: &str| {
        catalog
            .subject(s)
            .unwrap()
            .primary_key()
            .map(<[String]>::to_vec)
    };
    assert_eq!(key("orders"), Some(vec!["id".to_owned()]));
    assert_eq!(
        key("order_lines"),
        Some(vec!["order_id".to_owned(), "product_id".to_owned()])
    );
    assert_eq!(key("shipments"), None);
    assert_eq!(key("notes"), None);
    assert_eq!(key("pairs"), Some(vec!["b".to_owned(), "a".to_owned()]));
}

#[sqlx::test(migrations = false)]
async fn a_fact_path_walks_the_relations_read(pool: PgPool) {
    shop(&pool).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let fact = catalog
        .resolve("order_lines", "order.customer.district.name")
        .unwrap();
    assert_eq!(fact.field().ty(), &FieldType::Text);
    assert_eq!(
        fact.field().description(),
        Some("What the district is called.")
    );
    let total = catalog
        .resolve("customers", "orders_by_customer.total")
        .unwrap();
    assert!(total.is_many());
    assert_eq!(
        catalog
            .resolve("orders", "internal_note")
            .unwrap_err()
            .to_string(),
        "`internal_note`: `orders` has no field or relation `internal_note`"
    );
}

#[sqlx::test(migrations = false)]
async fn a_schema_counts_only_with_its_usage(pool: PgPool) {
    shop(&pool).await;
    let catalog = Catalog::introspect_in(&pool, ROLE, &["public", "ledger"])
        .await
        .unwrap();
    let entries = catalog
        .tables()
        .iter()
        .find(|t| t.schema() == "ledger")
        .unwrap();
    assert_eq!((entries.name(), entries.is_subject()), ("entries", false));

    sqlx::query("GRANT USAGE ON SCHEMA ledger TO automations_reader")
        .execute(&pool)
        .await
        .unwrap();
    let catalog = Catalog::introspect_in(&pool, ROLE, &["public", "ledger"])
        .await
        .unwrap();
    let entries = catalog.subject("entries").unwrap();
    assert_eq!(entries.schema(), "ledger");
    assert_eq!(entries.relation("customer").unwrap().target(), "customers");
    let back = catalog
        .subject("customers")
        .unwrap()
        .relation("entries_by_customer")
        .unwrap();
    assert_eq!(back.cardinality(), Cardinality::OneToMany);

    assert!(Catalog::introspect(&pool, ROLE)
        .await
        .unwrap()
        .subject("entries")
        .is_none());
}

#[sqlx::test(migrations = false)]
async fn an_unknown_role_is_refused(pool: PgPool) {
    shop(&pool).await;
    let err = Catalog::introspect(&pool, "no_such_role_anywhere")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::UnknownRole(ref r) if r == "no_such_role_anywhere"));
}

/// A role of the whole server with `attributes`, made once.
async fn role(pool: &PgPool, name: &str, attributes: &str) {
    sqlx::raw_sql(&format!(
        "DO $$ BEGIN
             CREATE ROLE {name} NOLOGIN {attributes};
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$"
    ))
    .execute(pool)
    .await
    .unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_role_that_bypasses_row_level_security_is_refused(pool: PgPool) {
    shop(&pool).await;
    role(&pool, "automations_superuser", "SUPERUSER").await;
    role(&pool, "automations_bypass", "BYPASSRLS").await;
    role(&pool, "automations_both", "SUPERUSER BYPASSRLS").await;
    for (name, why) in [
        ("automations_superuser", RlsBypass::Superuser),
        ("automations_bypass", RlsBypass::BypassRls),
        ("automations_both", RlsBypass::Superuser),
    ] {
        let err = Catalog::introspect(&pool, name).await.unwrap_err();
        assert!(
            matches!(err, Error::BypassesRowSecurity { ref role, reason } if role == name && reason == why),
            "{name}: {err}"
        );
        let err = Catalog::introspect_in(&pool, name, &["public"])
            .await
            .unwrap_err();
        assert!(matches!(err, Error::BypassesRowSecurity { .. }), "{err}");
    }
    assert_eq!(
        Catalog::introspect(&pool, "automations_bypass")
            .await
            .unwrap_err()
            .to_string(),
        "`automations_bypass` bypasses row-level security (BYPASSRLS), \
         and automations read only as a role it holds"
    );
}

/// The role the catalogue is for is what is checked, not the pool's own: a
/// superuser's pool builds the catalogue of a role row-level security holds.
#[sqlx::test(migrations = false)]
async fn an_ordinary_role_is_accepted_through_a_superusers_pool(pool: PgPool) {
    shop(&pool).await;
    let attributes = |name: Option<&'static str>| {
        sqlx::query_as::<_, (bool, bool)>(
            "SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = COALESCE($1, current_user)",
        )
        .bind(name)
        .fetch_one(&pool)
    };
    assert!(
        attributes(None).await.unwrap().0,
        "the suite's user is a superuser"
    );
    assert_eq!(attributes(Some(ROLE)).await.unwrap(), (false, false));
    assert_eq!(Catalog::introspect(&pool, ROLE).await.unwrap().role(), ROLE);
}

#[sqlx::test(migrations = false)]
async fn a_schema_that_is_not_there_is_refused(pool: PgPool) {
    shop(&pool).await;
    let err = Catalog::introspect_in(&pool, ROLE, &["public", "pubilc"])
        .await
        .unwrap_err();
    assert!(matches!(err, Error::UnknownSchema(ref s) if s == "pubilc"));
    let err = Catalog::introspect_in(&pool, ROLE, &[]).await.unwrap_err();
    assert!(matches!(err, Error::NoSchemas));
}

/// The sample's conventions: a table is audited when a trigger runs
/// `audit_row`, and the orders and the payouts emit.
struct Shop;

impl Conventions for Shop {
    fn is_audited(&self, table: &Table) -> bool {
        table.triggers().iter().any(|t| t.function() == "audit_row")
    }
    fn emits(&self, table: &Table) -> bool {
        table.schema() == "public" && ["orders", "payouts"].contains(&table.name())
    }
}

#[sqlx::test(migrations = false)]
async fn the_linter_finds_each_of_its_four_findings(pool: PgPool) {
    shop(&pool).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let report = catalog.lint(&Shop);
    let s = |v: &str| v.to_owned();
    assert_eq!(
        report.findings(),
        [
            Finding::AuditedWithoutEvent {
                schema: s("public"),
                table: s("products"),
            },
            Finding::UnreachableEmitter {
                schema: s("public"),
                table: s("payouts"),
            },
            Finding::UndescribedColumn {
                schema: s("public"),
                table: s("customers"),
                column: s("notes"),
            },
            Finding::UnindexedForeignKey {
                schema: s("public"),
                table: s("order_lines"),
                constraint: s("order_lines_product_id_fkey"),
                columns: vec![s("product_id")],
            },
        ]
    );

    report
        .accept([
            "audited-without-event:public.products",
            "unreachable-emitter:public.payouts",
            "undescribed-column:public.customers.notes",
            "unindexed-foreign-key:public.order_lines.order_lines_product_id_fkey",
        ])
        .assert_clean();
}

/// Automations sweep the customers, the orders and the payouts, which the
/// role cannot read.
struct Swept;

impl Conventions for Swept {
    fn is_audited(&self, _: &Table) -> bool {
        false
    }
    fn emits(&self, _: &Table) -> bool {
        false
    }
    fn is_swept(&self, table: &Table) -> bool {
        ["customers", "orders", "payouts"].contains(&table.name())
    }
}

/// The tables whose changes are noted, and the ones swept that the linter
/// says do not.
async fn watched(pool: &PgPool) -> (Vec<String>, Vec<String>) {
    let catalog = Catalog::introspect(pool, ROLE).await.unwrap();
    let watched = catalog
        .tables()
        .iter()
        .filter(|t| t.is_watched())
        .map(|t| t.name().to_owned())
        .collect();
    let report = catalog.lint(&Swept);
    let unwatched = report
        .findings()
        .iter()
        .filter_map(|f| match f {
            Finding::UnwatchedTable { table, .. } => Some(table.clone()),
            _ => None,
        })
        .collect();
    (watched, unwatched)
}

#[sqlx::test(migrations = false)]
async fn a_table_is_watched_while_its_four_triggers_run(pool: PgPool) {
    shop(&pool).await;
    engine::install(&pool).await.unwrap();
    let run = |sql: &'static str| sqlx::raw_sql(sql).execute(&pool);
    let none: [&str; 0] = [];

    let (noting, unwatched) = watched(&pool).await;
    assert_eq!(noting, none);
    assert_eq!(unwatched, ["customers", "orders"]);

    run(
        "SELECT magic_automations.watch_table('customers', 'district_id');
         SELECT magic_automations.watch_table('orders');",
    )
    .await
    .unwrap();
    let (noting, unwatched) = watched(&pool).await;
    assert_eq!(noting, ["customers", "orders"]);
    assert_eq!(unwatched, none);

    // One that does not run as the application writes notes nothing.
    for off in ["DISABLE", "ENABLE REPLICA"] {
        run("SELECT magic_automations.watch_table('orders')")
            .await
            .unwrap();
        sqlx::raw_sql(&format!(
            "ALTER TABLE orders {off} TRIGGER magic_automations_delete"
        ))
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(watched(&pool).await.1, ["orders"], "{off}");
    }
    run("ALTER TABLE orders ENABLE ALWAYS TRIGGER magic_automations_delete")
        .await
        .unwrap();
    assert_eq!(watched(&pool).await.1, none);

    // Nor does a table with one of the four missing, or that says another
    // name in it.
    run("DROP TRIGGER magic_automations_truncate ON orders")
        .await
        .unwrap();
    assert_eq!(watched(&pool).await.1, ["orders"]);
    run(
        "CREATE TRIGGER magic_automations_truncate AFTER TRUNCATE ON orders
            FOR EACH STATEMENT
            EXECUTE FUNCTION magic_automations.note_truncated('public.order', '')",
    )
    .await
    .unwrap();
    assert_eq!(watched(&pool).await.1, ["orders"]);
    run("SELECT magic_automations.unwatch_table('customers')")
        .await
        .unwrap();
    assert_eq!(watched(&pool).await.1, ["customers", "orders"]);
}

#[sqlx::test(migrations = false)]
async fn a_finding_fixed_in_the_schema_is_gone(pool: PgPool) {
    shop(&pool).await;
    sqlx::raw_sql(
        "COMMENT ON COLUMN customers.notes IS 'Anything worth remembering.';
         CREATE INDEX ON order_lines (product_id, order_id);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let report = Catalog::introspect(&pool, ROLE).await.unwrap().lint(&Shop);
    let keys: Vec<String> = report.findings().iter().map(Finding::key).collect();
    assert_eq!(
        keys,
        [
            "audited-without-event:public.products",
            "unreachable-emitter:public.payouts"
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn only_an_index_that_leads_with_the_key_supports_it(pool: PgPool) {
    shop(&pool).await;
    sqlx::raw_sql(
        "CREATE INDEX ON order_lines (quantity, product_id);
         CREATE INDEX ON order_lines (product_id) WHERE quantity > 1;
         CREATE INDEX ON order_lines (order_id) INCLUDE (product_id);
         CREATE INDEX ON order_lines USING brin (product_id);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let unindexed = "unindexed-foreign-key:public.order_lines.order_lines_product_id_fkey";
    let report = Catalog::introspect(&pool, ROLE).await.unwrap().lint(&Shop);
    assert!(report.findings().iter().any(|f| f.key() == unindexed));

    sqlx::query("CREATE INDEX ON order_lines USING hash (product_id)")
        .execute(&pool)
        .await
        .unwrap();
    let report = Catalog::introspect(&pool, ROLE).await.unwrap().lint(&Shop);
    assert!(report.findings().iter().all(|f| f.key() != unindexed));
}

#[sqlx::test(migrations = false)]
async fn a_partition_and_an_extensions_table_are_not_the_applications(pool: PgPool) {
    shop(&pool).await;
    sqlx::raw_sql(
        "CREATE TABLE visits (at date NOT NULL, page text) PARTITION BY RANGE (at);
         CREATE TABLE visits_2026 PARTITION OF visits FOR VALUES FROM ('2026-01-01') TO ('2027-01-01');
         CREATE TABLE extension_state (id int);
         ALTER EXTENSION plpgsql ADD TABLE extension_state;
         GRANT SELECT ON visits, visits_2026, extension_state TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    assert!(catalog.subject("visits").is_some());
    assert!(catalog.subject("visits_2026").is_none());
    assert!(catalog
        .tables()
        .iter()
        .all(|t| t.name() != "extension_state"));
}
