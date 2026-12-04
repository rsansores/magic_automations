//! Facts each owner declares of its own, read from a table of values by
//! record and field behind row-level security, through a view per kind of
//! record that names its record — no foreign key — in a database
//! `#[sqlx::test]` makes from `DATABASE_URL`. Two tenants, `a` and `b`,
//! each with its customers, their orders and fields of their own.

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use magic_automations::engine::{
    self, Action, Ai, CalculatedFact, Cost, Decision, Definition, DraftReply, DraftRequest, Engine,
    Entry, Error, Failure, OwnerFact, OwnerFacts, Question, Reply, Rule, RunOutcome, Saving,
    Session, SharedFact, SharedFacts, Trigger, Vocabulary,
};
use magic_automations::{
    Aggregation, At, Catalog, DefinitionError, FactKind, Facts, Introspection, KeyedType,
    KeyedValue, Scope, Value, View,
};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

const ROLE: &str = "automations_reader";

/// Wednesday, 2 December 2026, noon UTC.
fn noon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
}

const SCHEMA: &str = "
CREATE TABLE customers (
    id     bigint PRIMARY KEY,
    tenant text NOT NULL,
    name   text NOT NULL
);
CREATE TABLE orders (
    id          bigint PRIMARY KEY,
    tenant      text NOT NULL,
    customer_id bigint NOT NULL REFERENCES customers (id),
    total       numeric NOT NULL,
    placed_at   timestamptz NOT NULL
);
CREATE INDEX ON orders (customer_id);

-- The application's: what each tenant adds to its records. The role reads
-- none of it.
CREATE TABLE field_definitions (
    id          bigint PRIMARY KEY,
    tenant      text NOT NULL,
    entity_kind text NOT NULL,
    name        text NOT NULL,
    type        text NOT NULL,
    options     text[] NOT NULL DEFAULT '{}',
    description text,
    archived    boolean NOT NULL DEFAULT false
);
-- Every value of every kind of record, by record and field: no foreign key
-- to the record.
CREATE TABLE custom_values (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    tenant      text NOT NULL,
    entity_kind text NOT NULL,
    entity_id   bigint NOT NULL,
    field_id    bigint NOT NULL,
    value       text,
    archived_at timestamptz
);
CREATE INDEX ON custom_values (entity_kind, entity_id, field_id);

ALTER TABLE customers ENABLE ROW LEVEL SECURITY;
ALTER TABLE orders ENABLE ROW LEVEL SECURITY;
ALTER TABLE custom_values ENABLE ROW LEVEL SECURITY;
CREATE POLICY tenant ON customers USING (tenant = current_setting('app.tenant', true));
CREATE POLICY tenant ON orders USING (tenant = current_setting('app.tenant', true));
CREATE POLICY tenant ON custom_values USING (tenant = current_setting('app.tenant', true));

-- The values of one kind of record, as the role reads them: its tenant's,
-- and not archived.
CREATE VIEW customer_values WITH (security_barrier) AS
SELECT id, entity_id AS customer_id, field_id, value FROM custom_values
 WHERE entity_kind = 'customer' AND archived_at IS NULL
   AND tenant = current_setting('app.tenant', true);
CREATE VIEW order_values WITH (security_barrier) AS
SELECT id, entity_id AS order_id, field_id, value FROM custom_values
 WHERE entity_kind = 'order' AND archived_at IS NULL
   AND tenant = current_setting('app.tenant', true);

GRANT SELECT ON customers, orders, customer_values, order_values TO automations_reader;

INSERT INTO customers VALUES (1, 'a', 'Ann'), (2, 'a', 'Bob'), (3, 'b', 'Cid'), (4, 'b', 'Dee');
INSERT INTO orders VALUES
    (1, 'a', 1, 10, '2026-12-01 08:00Z'),
    (2, 'a', 1, 20, '2026-12-01 09:00Z'),
    (3, 'a', 2, 30, '2026-12-01 10:00Z');

-- The same name, `level`, an integer for a and a list for b.
INSERT INTO field_definitions (id, tenant, entity_kind, name, type, options, description) VALUES
    (1, 'a', 'customer', 'level', 'integer', '{}', 'How loyal the customer is, 1 to 5'),
    (2, 'a', 'customer', 'joined', 'date', '{}', NULL),
    (3, 'a', 'order', 'express', 'boolean', '{}', 'Whether it goes the same day'),
    (4, 'b', 'customer', 'level', 'list', '{low,high}', 'How much the customer buys'),
    (5, 'b', 'customer', 'region_code', 'text', '{}', NULL);
INSERT INTO custom_values (tenant, entity_kind, entity_id, field_id, value) VALUES
    ('a', 'customer', 1, 1, '4'),
    ('a', 'customer', 2, 1, 'four'),
    ('a', 'customer', 1, 2, '2024-02-29'),
    ('a', 'customer', 2, 2, '2023-02-29'),
    ('a', 'order', 1, 3, 'true'),
    ('a', 'order', 2, 3, 'false'),
    ('a', 'order', 3, 3, 'yes'),
    ('b', 'customer', 3, 4, 'high'),
    ('b', 'customer', 4, 4, 'low'),
    ('b', 'customer', 3, 5, 'N-1');
";

/// The application's fields, declared as each tenant has them.
#[derive(Clone)]
struct Fields;

#[async_trait]
impl OwnerFacts for Fields {
    async fn facts(&self, conn: &mut PgConnection, owner: &str) -> Result<Vec<OwnerFact>, Failure> {
        let rows: Vec<(i64, String, String, String, Vec<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, entity_kind, name, type, options, description FROM field_definitions \
                 WHERE tenant = $1 AND NOT archived ORDER BY id",
        )
        .bind(owner)
        .fetch_all(conn)
        .await
        .map_err(|e| Failure::transient(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(id, kind, name, ty, options, description)| {
                let ty = match ty.as_str() {
                    "integer" => KeyedType::Integer,
                    "float" => KeyedType::Decimal,
                    "boolean" => KeyedType::Boolean,
                    "date" => KeyedType::Date,
                    "list" => KeyedType::List(options),
                    _ => KeyedType::Text,
                };
                let (subject, list) = match kind.as_str() {
                    "order" => ("orders", "order_values_by_order"),
                    _ => ("customers", "customer_values_by_customer"),
                };
                let mut value = KeyedValue::new(list, "field_id", id.to_string(), "value", ty);
                value.description = description;
                OwnerFact::new(subject, name, value)
            })
            .collect())
    }
}

/// Each rule read as the role, for its owner's tenant.
struct Tenant;

#[async_trait]
impl Session for Tenant {
    async fn begin(&self, conn: &mut PgConnection, rule: &Rule) -> Result<(), sqlx::Error> {
        sqlx::query(&format!("SET LOCAL ROLE {ROLE}"))
            .execute(&mut *conn)
            .await?;
        sqlx::query("SELECT set_config('app.tenant', $1, true)")
            .bind(&rule.owner)
            .execute(conn)
            .await
            .map(drop)
    }
}

/// The AI, asked only to draft: what it was told is kept.
#[derive(Clone, Default)]
struct Drafts(Arc<Mutex<Vec<DraftRequest>>>);

#[async_trait]
impl Ai for Drafts {
    async fn decide(&self, _: &Question) -> Result<Decision, Failure> {
        Err(Failure::permanent("not asked"))
    }

    async fn answer(&self, _: &Question) -> Result<Reply, Failure> {
        Err(Failure::permanent("not asked"))
    }

    async fn draft(&self, request: &DraftRequest) -> Result<DraftReply, Failure> {
        self.0.lock().unwrap().push(request.clone());
        Ok(DraftReply::new(
            json!({"definition": {}, "unresolved": []}),
            Cost::default(),
        ))
    }
}

/// The shared facts of each owner.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<BTreeMap<String, Vec<SharedFact>>>>);

#[async_trait]
impl SharedFacts for Shared {
    async fn shared(&self, _: &mut PgConnection, owner: &str) -> Result<Vec<SharedFact>, Failure> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .get(owner)
            .cloned()
            .unwrap_or_default())
    }
}

struct Shop {
    pool: PgPool,
    engine: Engine,
    drafts: Drafts,
    shared: Shared,
}

async fn shop(pool: PgPool) -> Shop {
    sqlx::raw_sql(&format!(
        "DO $$ BEGIN
             CREATE ROLE {ROLE} NOLOGIN;
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$"
    ))
    .execute(&pool)
    .await
    .unwrap();
    sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
    engine::install(&pool).await.unwrap();
    let declared = Introspection::new()
        .view(
            View::new("customer_values")
                .primary_key(&["id"])
                .references(&["customer_id"], "customers", &["id"]),
        )
        .view(View::new("order_values").primary_key(&["id"]).references(
            &["order_id"],
            "orders",
            &["id"],
        ));
    let catalog = Catalog::introspect_with(&pool, ROLE, &declared)
        .await
        .unwrap();
    let drafts = Drafts::default();
    let shared = Shared::default();
    let engine = Engine::builder(pool.clone(), Facts::new(catalog))
        .session(Tenant)
        .owner_facts(Fields)
        .shared_facts(shared.clone())
        .ai(drafts.clone())
        .clock(|| noon().into())
        .build();
    Shop {
        pool,
        engine,
        drafts,
        shared,
    }
}

fn notify(title: &str) -> Action {
    Action::Notify {
        audience: "sales".into(),
        title: title.into(),
        body: "-".into(),
    }
}

fn on_customers(condition: &str) -> Definition {
    Definition::new("customers", Trigger::Manual)
        .condition(condition)
        .action(notify("{{name}}"))
}

async fn active(shop: &Shop, owner: &str, definition: Definition) -> Rule {
    let rule = shop
        .engine
        .create(owner, &format!("Rule {}", keys_seen()), definition, None)
        .await
        .unwrap();
    shop.engine.activate(rule.id).await.unwrap();
    rule
}

/// The keys of the rows a run of `rule` over `keys` fired for, and how it
/// ended.
async fn fired(shop: &Shop, rule: &Rule, keys: &[i64], request: &str) -> (Vec<i64>, RunOutcome) {
    let run = shop
        .engine
        .run(
            rule.id,
            keys.iter().map(|k| vec![Value::Int(*k)]).collect(),
            request,
            None,
        )
        .await
        .unwrap();
    let log = shop.engine.log(run).await.unwrap();
    let mut keys = Vec::new();
    let mut outcome = None;
    for entry in &log {
        match &entry.entry {
            Entry::Fired { .. } => match entry.key.as_deref() {
                Some([Value::Int(k)]) => keys.push(*k),
                other => panic!("{other:?}"),
            },
            Entry::Finished { outcome: o, .. } => outcome = Some(o.clone()),
            _ => {}
        }
    }
    (keys, outcome.expect("a finished run"))
}

fn refused_at(result: Result<Rule, Error>) -> String {
    match result {
        Err(Error::Invalid(invalid)) => format!("{}: {}", invalid.part(), invalid.reason()),
        other => panic!("{other:?}"),
    }
}

#[sqlx::test(migrations = false)]
async fn two_owners_each_read_their_own_fact_of_one_name_and_type(pool: PgPool) {
    let shop = shop(pool).await;
    let a = active(&shop, "a", on_customers("level >= 4")).await;
    let b = active(&shop, "b", on_customers("level == 'high'")).await;
    // Bob's `four` is no integer: null, and the run goes on.
    assert_eq!(
        fired(&shop, &a, &[1, 2], "a-1").await,
        (vec![1], RunOutcome::Completed)
    );
    assert_eq!(
        fired(&shop, &b, &[3, 4], "b-1").await,
        (vec![3], RunOutcome::Completed)
    );
    // Each owner's fact is of its type, and the other's is no fact.
    let level_text = refused_at(
        shop.engine
            .create("a", "Text", on_customers("level == 'high'"), None)
            .await,
    );
    assert!(level_text.starts_with("condition: "), "{level_text}");
    let level_number = refused_at(
        shop.engine
            .create("b", "Number", on_customers("level > 2"), None)
            .await,
    );
    assert!(level_number.starts_with("condition: "), "{level_number}");
    let region = refused_at(
        shop.engine
            .create("a", "Region", on_customers("region_code == 'N-1'"), None)
            .await,
    );
    assert!(region.contains("region_code"), "{region}");
    // A list compares with its options alone.
    let option = refused_at(
        shop.engine
            .create("b", "Mid", on_customers("level == 'mid'"), None)
            .await,
    );
    assert!(
        option.contains("`mid` is not a value of `level`"),
        "{option}"
    );
    // Another tenant's rows are not read, whatever the key.
    assert_eq!(
        fired(&shop, &a, &[3], "a-2").await,
        (vec![], RunOutcome::Completed)
    );
}

#[sqlx::test(migrations = false)]
async fn an_owners_facts_are_listed_and_described_to_it_alone(pool: PgPool) {
    let shop = shop(pool).await;
    let names = |listing: &magic_automations::Listing| {
        listing
            .subjects
            .iter()
            .flat_map(|s| {
                s.facts
                    .iter()
                    .filter(|f| f.kind == FactKind::Keyed)
                    .map(move |f| {
                        (
                            s.name.clone(),
                            f.name.clone(),
                            f.field_type,
                            f.values.clone(),
                        )
                    })
            })
            .collect::<Vec<_>>()
    };
    let a = shop.engine.listing("a").await.unwrap();
    assert_eq!(
        names(&a),
        [
            (
                "customers".into(),
                "joined".into(),
                Some(magic_automations::FieldKind::Date),
                vec![]
            ),
            (
                "customers".into(),
                "level".into(),
                Some(magic_automations::FieldKind::Integer),
                vec![]
            ),
            (
                "orders".into(),
                "express".into(),
                Some(magic_automations::FieldKind::Boolean),
                vec![]
            ),
        ]
    );
    let b = shop.engine.listing("b").await.unwrap();
    assert_eq!(
        names(&b),
        [
            (
                "customers".into(),
                "level".into(),
                Some(magic_automations::FieldKind::Enum),
                vec!["low".to_owned(), "high".to_owned()]
            ),
            (
                "customers".into(),
                "region_code".into(),
                Some(magic_automations::FieldKind::Text),
                vec![]
            ),
        ]
    );
    let json = serde_json::to_string(&a).unwrap();
    assert!(json.contains("How loyal the customer is"), "{json}");
    assert!(!json.contains("region_code") && !json.contains("How much the customer buys"));

    shop.engine
        .describe(
            "a",
            "Tell me when a loyal customer orders",
            &Vocabulary::default(),
        )
        .await
        .unwrap();
    shop.engine
        .describe(
            "b",
            "Tell me when a big buyer orders",
            &Vocabulary::default(),
        )
        .await
        .unwrap();
    let drafts = shop.drafts.0.lock().unwrap().clone();
    assert!(drafts[0].instruction.contains("How loyal the customer is"));
    assert!(drafts[0].instruction.contains("\"express\""));
    assert!(!drafts[0].instruction.contains("region_code"));
    assert!(!drafts[0].instruction.contains("How much the customer buys"));
    assert!(drafts[1].instruction.contains("region_code"));
    assert!(drafts[1]
        .instruction
        .contains("\"values\":[\"low\",\"high\"]"));
    assert!(!drafts[1].instruction.contains("How loyal the customer is"));
    assert!(!drafts[1].instruction.contains("\"express\""));
}

#[sqlx::test(migrations = false)]
async fn an_owners_fact_is_read_in_aggregations_their_filters_sweeps_and_backtests(pool: PgPool) {
    let shop = shop(pool).await;
    // The orders that go the same day, a rule's own fact: Ann's first, and
    // Bob's `yes`.
    let express = Definition::new(
        "customers",
        Trigger::Sweep {
            schedule: "every 15m".parse().unwrap(),
        },
    )
    .fact(CalculatedFact::new(
        "same_day",
        Aggregation::count("orders_by_customer")
            .filter("express")
            .into(),
    ))
    .condition("same_day >= 1 && joined < now")
    .action(notify("{{name}} since {{joined}}"));
    let rule = active(&shop, "a", express).await;
    // Bob joined on a day no calendar has: null, which no `<` holds of.
    assert_eq!(
        fired(&shop, &rule, &[1, 2], "s-1").await,
        (vec![1], RunOutcome::Completed)
    );
    let run = shop.engine.sweep(rule.id).await.unwrap();
    let log = shop.engine.log(run).await.unwrap();
    let read: Vec<_> = log
        .iter()
        .filter_map(|e| match &e.entry {
            Entry::Evaluated { facts, .. } => Some(facts.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(read.len(), 1, "{log:?}");
    assert_eq!(read[0].get("same_day"), Some(&json!(1)));
    assert_eq!(read[0].get("joined"), Some(&json!("2024-02-29T00:00:00Z")));
    let from = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap().into();
    let to = Utc.with_ymd_and_hms(2026, 12, 1, 2, 0, 0).unwrap().into();
    let backtest = shop.engine.backtest(rule.id, from, to).await.unwrap();
    assert_eq!(backtest.firings.len(), 1);
    assert_eq!(backtest.firings[0].key, [Value::Int(1)]);
}

#[sqlx::test(migrations = false)]
async fn a_rule_that_names_a_fact_no_longer_declared_is_refused_and_fails_its_runs(pool: PgPool) {
    let shop = shop(pool).await;
    let rule = active(&shop, "a", on_customers("level >= 4")).await;
    sqlx::query("UPDATE field_definitions SET archived = true WHERE id = 1")
        .execute(&shop.pool)
        .await
        .unwrap();
    let edited = shop
        .engine
        .edit(rule.id, on_customers("level >= 3"), None)
        .await
        .unwrap_err();
    match edited {
        Error::Invalid(invalid) => {
            assert_eq!(invalid.part(), "condition");
            assert!(invalid.reason().contains("`level`"), "{invalid}");
        }
        other => panic!("{other:?}"),
    }
    let (keys, outcome) = fired(&shop, &rule, &[1], "r-1").await;
    assert!(keys.is_empty());
    match outcome {
        RunOutcome::Failed { reason } => assert!(reason.contains("`level`"), "{reason}"),
        other => panic!("{other:?}"),
    }
    // Declared again, the rule runs as it did.
    sqlx::query("UPDATE field_definitions SET archived = false WHERE id = 1")
        .execute(&shop.pool)
        .await
        .unwrap();
    assert_eq!(
        fired(&shop, &rule, &[1], "r-2").await,
        (vec![1], RunOutcome::Completed)
    );
}

#[sqlx::test(migrations = false)]
async fn an_owners_fact_gives_way_to_a_shared_fact_and_a_rules_own_and_to_no_column(pool: PgPool) {
    let shop = shop(pool).await;
    let mut tx = shop.pool.begin().await.unwrap();
    let owned = shop.engine.owner_facts(&mut tx, "a").await.unwrap();
    tx.rollback().await.unwrap();
    let level = owned.iter().find(|f| f.name == "level").unwrap().clone();

    // A field's name is no owner's fact.
    let mut named = level.clone();
    named.name = "name".into();
    let refused = shop.engine.check_owner_fact(&named, &[], &[]).unwrap_err();
    assert_eq!(refused.part(), "name");
    let mut listed = level.clone();
    listed.value.list = "orders_by_customer".into();
    let refused = shop.engine.check_owner_fact(&listed, &[], &[]).unwrap_err();
    assert_eq!(refused.part(), "value.value_column");
    // Nor another of the owner's of its subject, whatever its type.
    let mut twice = level.clone();
    twice.value.ty = KeyedType::Text;
    let refused = shop
        .engine
        .check_owner_fact(&twice, &owned, &[])
        .unwrap_err();
    assert_eq!(
        (refused.part(), refused.reason()),
        (
            "name",
            "another fact of the owner's is named `level` already"
        )
    );
    let count = Aggregation::count("orders_by_customer");
    let shared_level = SharedFact::new("customers", "level", count.clone().into());
    let refused = shop
        .engine
        .check_owner_fact(&level, &[], std::slice::from_ref(&shared_level))
        .unwrap_err();
    assert_eq!(refused.part(), "name");
    let others: Vec<OwnerFact> = owned
        .iter()
        .filter(|f| f.name != "level")
        .cloned()
        .collect();
    assert!(shop.engine.check_owner_fact(&level, &others, &[]).is_ok());

    // No shared fact is made of its name, and no fact of a rule's own.
    let saving = Saving::new(on_customers("level > 1")).create(shared_level.clone());
    let refused = shop
        .engine
        .check_saving(&saving, &[], &owned, None)
        .unwrap_err();
    assert_eq!(refused.part(), "create[0].name");
    let own = on_customers("level > 1").fact(CalculatedFact::new("level", count.into()));
    assert_eq!(
        refused_at(shop.engine.create("a", "Own", own.clone(), None).await),
        "facts[0].name: a fact of the owner's is named `level` already: a fact of the rule's own \
         has another name"
    );
    // A shared fact that was there before takes its place: the count of
    // orders, Ann's 2.
    shop.shared
        .0
        .lock()
        .unwrap()
        .insert("a".into(), vec![shared_level.clone()]);
    let rule = active(&shop, "a", on_customers("level == 2")).await;
    assert_eq!(
        fired(&shop, &rule, &[1, 2], "r-1").await,
        (vec![1], RunOutcome::Completed)
    );
    let listing = shop.engine.listing("a").await.unwrap();
    let customers = listing
        .subjects
        .iter()
        .find(|s| s.name == "customers")
        .unwrap();
    assert!(!customers.facts.iter().any(|f| f.name == "level"));
    // And so does a fact of a rule's own it had before the owner's.
    let mut previous = on_customers("level == 2");
    previous.facts.push(CalculatedFact::new(
        "level",
        Aggregation::count("orders_by_customer").into(),
    ));
    let refused = shop
        .engine
        .check_with(&previous, &[], &owned, None)
        .unwrap_err();
    assert_eq!(refused.part(), "facts[0].name");
    assert!(shop
        .engine
        .check_with(&previous, &[], &owned, Some(&previous))
        .is_ok());
}

#[sqlx::test(migrations = false)]
async fn a_stored_text_not_of_the_type_is_null_and_never_an_error(pool: PgPool) {
    let shop = shop(pool).await;
    let cases: &[(KeyedType, &str, Value)] = &[
        (KeyedType::Integer, " -42 ", Value::Int(-42)),
        (
            KeyedType::Integer,
            "9223372036854775807",
            Value::Int(i64::MAX),
        ),
        (KeyedType::Integer, "9223372036854775808", Value::Null),
        (KeyedType::Integer, "1.5", Value::Null),
        (KeyedType::Integer, "", Value::Null),
        (KeyedType::Decimal, "2.5e3", Value::Double(2500.0)),
        (KeyedType::Decimal, ".5", Value::Double(0.5)),
        (KeyedType::Decimal, "1e999", Value::Null),
        (KeyedType::Decimal, "NaN", Value::Null),
        (KeyedType::Decimal, "1,5", Value::Null),
        (KeyedType::Boolean, "TRUE", Value::Bool(true)),
        (KeyedType::Boolean, "off", Value::Bool(false)),
        (KeyedType::Boolean, "maybe", Value::Null),
        (
            KeyedType::Date,
            "2024-02-29",
            Value::Timestamp(Utc.with_ymd_and_hms(2024, 2, 29, 0, 0, 0).unwrap().into()),
        ),
        (KeyedType::Date, "2100-02-29", Value::Null),
        (KeyedType::Date, "2026-04-31", Value::Null),
        (KeyedType::Date, "0000-01-01", Value::Null),
        (KeyedType::Date, "2026-13-01", Value::Null),
        (KeyedType::Date, "today", Value::Null),
        (KeyedType::Text, " as is ", Value::String(" as is ".into())),
    ];
    for (i, (ty, text, expected)) in cases.iter().enumerate() {
        let field = 100 + i64::try_from(i).unwrap();
        sqlx::query(
            "INSERT INTO custom_values (tenant, entity_kind, entity_id, field_id, value) \
             VALUES ('a', 'customer', 1, $1, $2)",
        )
        .bind(field)
        .bind(text)
        .execute(&shop.pool)
        .await
        .unwrap();
        let mut facts = (*shop.engine.facts()).clone();
        let value = KeyedValue::new(
            "customer_values_by_customer",
            "field_id",
            field.to_string(),
            "value",
            ty.clone(),
        );
        facts.define_keyed("customers", "x", value).unwrap();
        let query = facts.query("customers").unwrap().select("x").unwrap();
        let mut tx = shop.pool.begin().await.unwrap();
        sqlx::raw_sql(&format!(
            "SET LOCAL ROLE {ROLE}; SELECT set_config('app.tenant', 'a', true);"
        ))
        .execute(&mut *tx)
        .await
        .unwrap();
        let at = At::new(SystemTime::from(noon()));
        let rows = query
            .fetch(&mut *tx, &Scope::keys([1_i64]), &at)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        assert_eq!(rows[0].fact("x"), Some(expected), "{ty:?} {text:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_fact_that_reads_an_owners_fact_another_takes_the_place_of_reads_what_takes_it(
    pool: PgPool,
) {
    let shop = shop(pool).await;
    let mut tx = shop.pool.begin().await.unwrap();
    let owned = shop.engine.owner_facts(&mut tx, "a").await.unwrap();
    tx.rollback().await.unwrap();
    // The orders that go the same day, shared while `express` is the
    // owner's.
    let same_day = SharedFact::new(
        "customers",
        "same_day",
        Aggregation::count("orders_by_customer")
            .filter("express")
            .into(),
    );
    let after = shop
        .engine
        .check_saving(
            &Saving::new(on_customers("same_day > 0")).create(same_day),
            &[],
            &owned,
            None,
        )
        .unwrap();
    shop.shared.0.lock().unwrap().insert("a".into(), after);
    let reads = active(&shop, "a", on_customers("same_day > 0")).await;
    assert_eq!(
        fired(&shop, &reads, &[1, 2], "r-1").await,
        (vec![1, 2], RunOutcome::Completed)
    );

    // A rule of orders with a fact of its own named `express`, kept since
    // before the owner's came: in it, `express` is its own, which no
    // filter reads, so the shared fact that filters by it is none there.
    sqlx::query("UPDATE field_definitions SET archived = true WHERE id = 3")
        .execute(&shop.pool)
        .await
        .unwrap();
    let own = Definition::new("orders", Trigger::Manual)
        .fact(CalculatedFact::new(
            "express",
            Aggregation::count("order_values_by_order").into(),
        ))
        .condition("express >= 0")
        .action(notify("{{id}}"));
    let rule = active(&shop, "a", own.clone()).await;
    sqlx::query("UPDATE field_definitions SET archived = false WHERE id = 3")
        .execute(&shop.pool)
        .await
        .unwrap();
    let mut both = own.clone();
    both.condition = Some("customer.same_day > 0 && express >= 0".into());
    match shop.engine.edit(rule.id, both.clone(), None).await {
        Err(Error::Invalid(invalid)) => {
            assert_eq!(invalid.part(), "condition");
            assert!(invalid.reason().contains("same_day"), "{invalid}");
        }
        other => panic!("{other:?}"),
    }
    // Every other rule still reads the owner's.
    assert_eq!(
        fired(&shop, &reads, &[1, 2], "r-2").await,
        (vec![1, 2], RunOutcome::Completed)
    );
    // A shared fact of that name takes its place for every rule, whichever
    // is listed first: the fact that filters by it is none, and the run
    // fails.
    let express = SharedFact::new(
        "orders",
        "express",
        Aggregation::count("order_values_by_order").into(),
    );
    let shared = shop.shared.0.lock().unwrap().get("a").cloned().unwrap();
    // Checked, it is refused as it would be read.
    let refused = shop
        .engine
        .check_shared(&shared[0], std::slice::from_ref(&express), &owned)
        .unwrap_err();
    assert_eq!(refused.part(), "formula.aggregate.filter");
    for order in [
        vec![shared[0].clone(), express.clone()],
        vec![express.clone(), shared[0].clone()],
    ] {
        shop.shared.0.lock().unwrap().insert("a".into(), order);
        let (keys, outcome) = fired(&shop, &reads, &[1], &format!("r-{}", keys_seen())).await;
        assert!(keys.is_empty());
        assert!(matches!(outcome, RunOutcome::Failed { .. }), "{outcome:?}");
    }
}

/// A number no rule or run of the test used yet.
fn keys_seen() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEEN: AtomicU64 = AtomicU64::new(10);
    SEEN.fetch_add(1, Ordering::Relaxed)
}

#[sqlx::test(migrations = false)]
async fn a_key_of_each_type_finds_its_row_and_a_list_reaches_the_values_of_a_row_it_leads_to(
    pool: PgPool,
) {
    let shop = shop(pool).await;
    sqlx::raw_sql(
        "CREATE TABLE tags (
             id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
             customer_id bigint NOT NULL REFERENCES customers (id),
             by_uuid     uuid,
             by_text     text,
             by_bool     boolean,
             by_day      date,
             value       text
         );
         GRANT SELECT ON tags TO automations_reader;
         INSERT INTO tags (customer_id, by_uuid, by_text, by_bool, by_day, value) VALUES
             (1, '6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c', NULL, NULL, NULL, 'uuid'),
             (1, NULL, 'k', NULL, NULL, 'text'),
             (1, NULL, NULL, true, NULL, 'bool'),
             (1, NULL, NULL, NULL, '2026-12-01', 'day'),
             (2, NULL, 'k', NULL, NULL, 'Bob''s');",
    )
    .execute(&shop.pool)
    .await
    .unwrap();
    let catalog = Catalog::introspect(&shop.pool, ROLE).await.unwrap();
    let mut facts = Facts::new(catalog);
    for (name, column, key) in [
        ("u", "by_uuid", "6f1b0c2e-8a7d-4c1e-9b3a-0d2e4f6a8b9c"),
        ("t", "by_text", "k"),
        ("b", "by_bool", "true"),
        ("d", "by_day", "2026-12-01"),
    ] {
        let value = KeyedValue::new("tags_by_customer", column, key, "value", KeyedType::Text);
        facts.define_keyed("customers", name, value).unwrap();
    }
    // From an order, its customer's: many-to-one, then one-to-many.
    facts
        .define_keyed(
            "orders",
            "customer_t",
            KeyedValue::new(
                "customer.tags_by_customer",
                "by_text",
                "k",
                "value",
                KeyedType::Text,
            ),
        )
        .unwrap();
    // Two lists, or a list that ends on one row, are no row's own values.
    for list in [
        "orders_by_customer.customer.tags_by_customer",
        "orders_by_customer.customer",
    ] {
        let value = KeyedValue::new(list, "by_text", "k", "value", KeyedType::Text);
        assert_eq!(
            facts.clone().define_keyed("customers", "x", value),
            Err(DefinitionError::NotOwnList(list.into())),
        );
    }

    let read = |subject: &'static str, paths: &'static [&'static str], key: i64, condition| {
        let facts = facts.clone();
        let pool = shop.pool.clone();
        async move {
            let mut query = facts.query(subject).unwrap();
            for path in paths {
                query = query.select(path).unwrap();
            }
            let query = query.filter(condition).unwrap();
            let mut tx = pool.begin().await.unwrap();
            sqlx::raw_sql(&format!(
                "SET LOCAL ROLE {ROLE}; SELECT set_config('app.tenant', 'a', true);"
            ))
            .execute(&mut *tx)
            .await
            .unwrap();
            let rows = query
                .fetch(&mut *tx, &Scope::keys([key]), &At::new(noon().into()))
                .await
                .unwrap();
            tx.rollback().await.unwrap();
            (
                query
                    .in_memory()
                    .iter()
                    .map(|c| (*c).to_owned())
                    .collect::<Vec<_>>(),
                rows.into_iter()
                    .map(|r| (r.holds(), r.facts().values().cloned().collect::<Vec<_>>()))
                    .collect::<Vec<_>>(),
            )
        }
    };
    let (_, rows) = read("customers", &["u", "t", "b", "d"], 1, "u == 'uuid'").await;
    assert_eq!(
        rows,
        [(
            true,
            ["bool", "day", "text", "uuid"].map(Value::from).to_vec()
        )]
    );
    // A keyed value in what memory evaluates: the database reads it, CEL
    // decides.
    let (memory, rows) = read("orders", &["customer_t"], 3, "size(customer_t) != 4").await;
    assert_eq!(memory, ["size(customer_t) != 4"]);
    assert_eq!(rows, [(true, vec![Value::from("Bob's")])]);
    let (_, rows) = read("orders", &[], 1, "size(customer_t) != 4").await;
    assert_eq!(rows, [(false, vec![Value::from("text")])]);
}
