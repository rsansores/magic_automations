//! The `magic_fields` feature: the fields a tenant adds to its customers,
//! kept in a table of values `magic_fields_create_values` created — a
//! column per type — each a fact of the tenant's, in a database
//! `#[sqlx::test]` makes from `DATABASE_URL`.

#![cfg(feature = "magic_fields")]

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use magic_automations::engine::{
    self, Action, Definition, Engine, Entry, Error, Event, Failure, History, Rule, RunOutcome,
    Session, Trigger,
};
use magic_automations::fields::{FieldFacts, OwnerField, OwnerFields};
use magic_automations::{
    At, Catalog, FactKind, Facts, FieldKind, Introspection, Scope, Subject, Value,
};
use magic_fields::{Choice, Field, Rules};
use serde_json::json;
use sqlx::{PgConnection, PgPool};
use std::time::SystemTime;
use uuid::Uuid;

const ROLE: &str = "automations_reader";

/// Wednesday, 2 December 2026, noon UTC.
fn noon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
}

/// The id `n`.
fn id(n: u32) -> Uuid {
    Uuid::from_u128((u128::from(n) << 96) | 0x4000_8000_0000_0000)
}

const SCHEMA: &str = "
CREATE TABLE customers (
    id     bigint PRIMARY KEY,
    tenant text NOT NULL,
    name   text NOT NULL
);
-- The application's definitions and options: the role reads neither.
CREATE TABLE fields (
    id     uuid PRIMARY KEY,
    tenant text NOT NULL,
    key    text NOT NULL,
    type   text NOT NULL,
    label  text NOT NULL
);
CREATE TABLE options (
    id       uuid PRIMARY KEY,
    field_id uuid NOT NULL REFERENCES fields (id),
    position int NOT NULL,
    label    text NOT NULL
);
CREATE TABLE users (id uuid PRIMARY KEY);
SELECT magic_fields_create_values('customer_values', 'customers', 'fields', 'options', '{\"user\": \"users\"}');

-- The values as they were: a row per value and the period it held.
CREATE TABLE customer_values_history (LIKE customer_values);
ALTER TABLE customer_values_history
    ADD COLUMN valid_from timestamptz NOT NULL,
    ADD COLUMN valid_to timestamptz;

GRANT SELECT ON customers, customer_values, customer_values_history TO automations_reader;
";

/// A field of tenant `a`: its id, key, type and label.
const FIELDS: [(u32, &str, &str, &str); 10] = [
    (1, "plate", "text", "Plate"),
    (2, "visits", "integer", "Visits"),
    (3, "score", "decimal", "Score"),
    (4, "vip", "boolean", "VIP"),
    (5, "joined", "date", "Joined"),
    (6, "seen", "datetime", "Last seen"),
    (7, "tier", "choice", "Tier"),
    (8, "colors", "multi_choice", "Colours"),
    (9, "manager", "user", "Manager"),
    (10, "reviewers", "users", "Reviewers"),
];

/// Options: gold and silver of the tier, red and blue of the colours.
const OPTIONS: [(u32, u32, &str); 4] = [
    (101, 7, "Gold"),
    (102, 7, "Silver"),
    (103, 8, "Red"),
    (104, 8, "Blue"),
];

async fn seed(pool: &PgPool) {
    sqlx::raw_sql(&format!(
        "DO $$ BEGIN
             CREATE ROLE {ROLE} NOLOGIN;
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$"
    ))
    .execute(pool)
    .await
    .unwrap();
    let mut conn = pool.acquire().await.unwrap();
    magic_fields::install(&mut conn).await.unwrap();
    sqlx::raw_sql(SCHEMA).execute(&mut *conn).await.unwrap();
    sqlx::raw_sql("INSERT INTO customers VALUES (1, 'a', 'Ann'), (2, 'a', 'Bob'), (3, 'b', 'Cid')")
        .execute(&mut *conn)
        .await
        .unwrap();
    for (n, key, ty, label) in FIELDS {
        sqlx::query("INSERT INTO fields VALUES ($1, 'a', $2, $3, $4)")
            .bind(id(n))
            .bind(key)
            .bind(ty)
            .bind(label)
            .execute(&mut *conn)
            .await
            .unwrap();
    }
    for (position, (n, field, label)) in OPTIONS.into_iter().enumerate() {
        sqlx::query("INSERT INTO options VALUES ($1, $2, $3, $4)")
            .bind(id(n))
            .bind(id(field))
            .bind(i32::try_from(position).unwrap())
            .bind(label)
            .execute(&mut *conn)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO users VALUES ($1), ($2)")
        .bind(id(201))
        .bind(id(202))
        .execute(&mut *conn)
        .await
        .unwrap();
    // Ann: every field; Bob: some, and another tier and colour.
    let values = format!(
        "INSERT INTO customer_values (owner_id, field_id, ordinal, value_text, value_num, value_date, \
             value_ts, value_bool, value_option_id, value_user_id) VALUES
         (1, '{f1}', 0, 'ABC-123', NULL, NULL, NULL, NULL, NULL, NULL),
         (1, '{f2}', 0, NULL, 5, NULL, NULL, NULL, NULL, NULL),
         (1, '{f3}', 0, NULL, 2.5, NULL, NULL, NULL, NULL, NULL),
         (1, '{f4}', 0, NULL, NULL, NULL, NULL, true, NULL, NULL),
         (1, '{f5}', 0, NULL, NULL, '2024-02-29', NULL, NULL, NULL, NULL),
         (1, '{f6}', 0, NULL, NULL, NULL, '2026-12-01 10:00Z', NULL, NULL, NULL),
         (1, '{f7}', 0, NULL, NULL, NULL, NULL, NULL, '{gold}', NULL),
         (1, '{f8}', 0, NULL, NULL, NULL, NULL, NULL, '{red}', NULL),
         (1, '{f8}', 1, NULL, NULL, NULL, NULL, NULL, '{blue}', NULL),
         (1, '{f9}', 0, NULL, NULL, NULL, NULL, NULL, NULL, '{user}'),
         (1, '{f10}', 0, NULL, NULL, NULL, NULL, NULL, NULL, '{user}'),
         (1, '{f10}', 1, NULL, NULL, NULL, NULL, NULL, NULL, '{other}'),
         (2, '{f1}', 0, 'XYZ-9', NULL, NULL, NULL, NULL, NULL, NULL),
         (2, '{f2}', 0, NULL, 2, NULL, NULL, NULL, NULL, NULL),
         (2, '{f3}', 0, NULL, 1, NULL, NULL, NULL, NULL, NULL),
         (2, '{f4}', 0, NULL, NULL, NULL, NULL, false, NULL, NULL),
         (2, '{f5}', 0, NULL, NULL, '2025-06-01', NULL, NULL, NULL, NULL),
         (2, '{f6}', 0, NULL, NULL, NULL, '2026-11-01 10:00Z', NULL, NULL, NULL),
         (2, '{f7}', 0, NULL, NULL, NULL, NULL, NULL, '{silver}', NULL),
         (2, '{f8}', 0, NULL, NULL, NULL, NULL, NULL, '{blue}', NULL)",
        f1 = id(1),
        f2 = id(2),
        f3 = id(3),
        f4 = id(4),
        f5 = id(5),
        f6 = id(6),
        f7 = id(7),
        f8 = id(8),
        f9 = id(9),
        f10 = id(10),
        gold = id(101),
        silver = id(102),
        red = id(103),
        blue = id(104),
        user = id(201),
        other = id(202),
    );
    sqlx::raw_sql(&values).execute(&mut *conn).await.unwrap();
}

/// The application's fields, as tenant `a` defined them: the whole of what
/// it writes to make them facts.
struct Fields;

#[async_trait]
impl OwnerFields for Fields {
    async fn fields(
        &self,
        conn: &mut PgConnection,
        owner: &str,
    ) -> Result<Vec<OwnerField>, Failure> {
        let failed = |e: sqlx::Error| Failure::transient(e.to_string());
        let fields: Vec<(Uuid, String, String, String)> = sqlx::query_as(
            "SELECT id, key, type, label FROM fields WHERE tenant = $1 ORDER BY key",
        )
        .bind(owner)
        .fetch_all(&mut *conn)
        .await
        .map_err(failed)?;
        let options: Vec<(Uuid, Uuid, String)> =
            sqlx::query_as("SELECT field_id, id, label FROM options ORDER BY position")
                .fetch_all(&mut *conn)
                .await
                .map_err(failed)?;
        Ok(fields
            .into_iter()
            .map(|(field, key, ty, label)| {
                let mine = options.iter().filter(|(f, _, _)| *f == field);
                let choices = mine.clone().map(|(_, o, _)| Choice::new(*o)).collect();
                let rules = match ty.as_str() {
                    "integer" => Rules::integer(),
                    "decimal" => Rules::decimal(),
                    "boolean" => Rules::Boolean,
                    "date" => Rules::Date {
                        min: None,
                        max: None,
                    },
                    "datetime" => Rules::DateTime {
                        min: None,
                        max: None,
                    },
                    "choice" => Rules::Choice { options: choices },
                    "multi_choice" => Rules::MultiChoice {
                        options: choices,
                        min: None,
                        max: None,
                    },
                    "user" => Rules::Reference {
                        kind: "user".into(),
                    },
                    "users" => Rules::MultiReference {
                        kind: "user".into(),
                        min: None,
                        max: Some(10),
                    },
                    _ => Rules::text(100),
                };
                mine.fold(
                    OwnerField::new(
                        "customers",
                        "customer_values_by_owner",
                        Field::new(field, key, rules),
                    )
                    .description(label),
                    |f, (_, option, label)| f.label(*option, label),
                )
            })
            .collect())
    }
}

/// Each rule read as the role.
struct Reader;

#[async_trait]
impl Session for Reader {
    async fn begin(&self, conn: &mut PgConnection, _: &Rule) -> Result<(), sqlx::Error> {
        sqlx::query(&format!("SET LOCAL ROLE {ROLE}"))
            .execute(conn)
            .await
            .map(drop)
    }
}

/// The values as they were at the moment of the read, from their history.
struct Past;

#[async_trait]
impl History for Past {
    fn table_at(&self, subject: &Subject) -> Option<String> {
        (subject.name() == "customer_values").then(|| {
            "SELECT owner_id, field_id, ordinal, value_text, value_num, value_date, value_ts, \
                    value_bool, value_option_id, value_user_id \
             FROM customer_values_history \
             WHERE valid_from <= current_setting('magic_automations.at')::timestamptz \
               AND (valid_to IS NULL OR valid_to > current_setting('magic_automations.at')::timestamptz)"
                .to_owned()
        })
    }

    async fn events(
        &self,
        _: &str,
        _: &[String],
        _: SystemTime,
        _: SystemTime,
    ) -> Result<Vec<Event>, Failure> {
        Ok(Vec::new())
    }
}

async fn catalog(pool: &PgPool) -> Catalog {
    Catalog::introspect_with(pool, ROLE, &Introspection::new())
        .await
        .unwrap()
}

async fn engine(pool: PgPool, history: bool) -> Engine {
    seed(&pool).await;
    engine::install(&pool).await.unwrap();
    let catalog = catalog(&pool).await;
    let builder = Engine::builder(pool, Facts::new(catalog))
        .session(Reader)
        .owner_facts(FieldFacts::new(Fields))
        .clock(|| noon().into());
    if history {
        builder.history(Past).build()
    } else {
        builder.build()
    }
}

fn on_customers(condition: &str) -> Definition {
    Definition::new("customers", Trigger::Manual)
        .condition(condition)
        .action(Action::notify("sales", "{{name}}", "-"))
}

/// The customers of 1 and 2 a manual run of a rule of `a`'s over
/// `condition` fires for.
async fn fired(engine: &Engine, condition: &str) -> Vec<i64> {
    let rule = engine
        .create("a", condition, on_customers(condition), None)
        .await
        .unwrap_or_else(|e| panic!("{condition}: {e:?}"));
    engine.activate(rule.id).await.unwrap();
    let keys = vec![vec![Value::Int(1)], vec![Value::Int(2)]];
    let run = engine.run(rule.id, keys, condition, None).await.unwrap();
    let mut fired = Vec::new();
    let mut outcome = None;
    for entry in engine.log(run).await.unwrap() {
        match &entry.entry {
            Entry::Fired { .. } => match entry.key.as_deref() {
                Some([Value::Int(k)]) => fired.push(*k),
                other => panic!("{other:?}"),
            },
            Entry::Finished { outcome: o, .. } => outcome = Some(o.clone()),
            _ => {}
        }
    }
    assert_eq!(outcome, Some(RunOutcome::Completed), "{condition}");
    fired
}

fn hex(n: u32) -> String {
    id(n).simple().to_string()
}

#[sqlx::test(migrations = false)]
async fn every_field_is_a_fact_of_its_type(pool: PgPool) {
    let engine = engine(pool, false).await;
    let gold = id(101);
    let (red, blue) = (hex(103), hex(104));
    let cases = [
        ("plate == 'ABC-123'".to_owned(), vec![1]),
        ("visits >= 4".to_owned(), vec![1]),
        ("score > 1.5".to_owned(), vec![1]),
        ("vip".to_owned(), vec![1]),
        ("!vip".to_owned(), vec![2]),
        (
            "joined < timestamp('2025-01-01T00:00:00Z')".to_owned(),
            vec![1],
        ),
        (
            "seen > timestamp('2026-11-15T00:00:00Z')".to_owned(),
            vec![1],
        ),
        (format!("tier == '{gold}'"), vec![1]),
        (format!("colors_{red}"), vec![1]),
        (format!("colors_{blue}"), vec![1, 2]),
        (format!("colors_{red} || colors_{blue}"), vec![1, 2]),
        ("colors".to_owned(), vec![1, 2]),
        ("!colors".to_owned(), vec![]),
        ("manager".to_owned(), vec![1]),
        ("!manager".to_owned(), vec![2]),
        ("reviewers".to_owned(), vec![1]),
        ("!reviewers".to_owned(), vec![2]),
    ];
    for (condition, expected) in cases {
        assert_eq!(fired(&engine, &condition).await, expected, "{condition}");
    }
    // A choice compares with its options' ids alone.
    let label = engine
        .create("a", "Gold", on_customers("tier == 'Gold'"), None)
        .await;
    assert!(
        matches!(&label, Err(Error::Invalid(i)) if i.reason().contains("`Gold` is not a value of `tier`")),
        "{label:?}"
    );
    // Another tenant has none of them.
    let other = engine
        .create("b", "Visits", on_customers("visits >= 4"), None)
        .await;
    assert!(matches!(other, Err(Error::Invalid(_))), "{other:?}");
}

#[sqlx::test(migrations = false)]
async fn a_multiple_choice_that_holds_no_option_is_none(pool: PgPool) {
    let engine = engine(pool.clone(), false).await;
    sqlx::query("DELETE FROM customer_values WHERE owner_id = 2 AND field_id = $1")
        .bind(id(8))
        .execute(&pool)
        .await
        .unwrap();
    let blue = hex(104);
    for (condition, expected) in [
        ("colors".to_owned(), vec![1]),
        ("!colors".to_owned(), vec![2]),
        (format!("colors_{blue}"), vec![1]),
        (format!("!colors_{blue}"), vec![2]),
    ] {
        assert_eq!(fired(&engine, &condition).await, expected, "{condition}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_field_is_listed_with_its_type_and_its_options_labels(pool: PgPool) {
    let engine = engine(pool, false).await;
    let listing = engine.listing("a").await.unwrap();
    let customers = listing
        .subjects
        .iter()
        .find(|s| s.name == "customers")
        .unwrap();
    let fact = |name: &str| {
        customers
            .facts
            .iter()
            .find(|f| f.name == name && f.kind == FactKind::Keyed)
            .unwrap_or_else(|| panic!("{name}"))
    };
    let tier = fact("tier");
    assert_eq!(tier.field_type, Some(FieldKind::Enum));
    assert_eq!(tier.values, [id(101).to_string(), id(102).to_string()]);
    assert_eq!(tier.labels, ["Gold", "Silver"]);
    assert_eq!(tier.description.as_deref(), Some("Tier"));
    let blue = fact(&format!("colors_{}", hex(104)));
    assert_eq!(blue.field_type, Some(FieldKind::Boolean));
    assert!(!blue.nullable);
    assert_eq!(blue.description.as_deref(), Some("Colours: Blue"));
    assert_eq!(fact("seen").field_type, Some(FieldKind::Timestamp));
    assert_eq!(fact("joined").field_type, Some(FieldKind::Date));
    assert_eq!(fact("score").field_type, Some(FieldKind::Decimal));
    assert_eq!(fact("visits").field_type, Some(FieldKind::Integer));
    assert!(fact("visits").labels.is_empty());
    assert_eq!(fact("manager").field_type, Some(FieldKind::Boolean));
    assert_eq!(fact("reviewers").field_type, Some(FieldKind::Boolean));
}

/// The plan's nodes that read `relation`: the index each reads it through,
/// or its type where it reads none.
fn reads(plan: &serde_json::Value, relation: &str, found: &mut Vec<String>) {
    match plan {
        serde_json::Value::Object(node) => {
            if node.get("Relation Name") == Some(&json!(relation)) {
                let by = node.get("Index Name").unwrap_or(&node["Node Type"]);
                found.push(by.as_str().unwrap().to_owned());
            }
            node.values().for_each(|v| reads(v, relation, found));
        }
        serde_json::Value::Array(nodes) => nodes.iter().for_each(|v| reads(v, relation, found)),
        _ => {}
    }
}

#[sqlx::test(migrations = false)]
async fn a_condition_reads_the_typed_column_found_by_the_primary_key(pool: PgPool) {
    seed(&pool).await;
    let mut facts = Facts::new(catalog(&pool).await);
    let fields = {
        let mut conn = pool.acquire().await.unwrap();
        Fields.fields(&mut conn, "a").await.unwrap()
    };
    for fact in fields.iter().flat_map(OwnerField::facts) {
        facts
            .define_keyed(&fact.subject, &fact.name, fact.value)
            .unwrap();
    }
    let at = At::new(noon().into());
    for (condition, read) in [
        (
            "visits >= 4",
            "THEN \"v0h0\".\"value_num\"::int8 END AS \"t\"",
        ),
        (
            "score > 1.5",
            "THEN \"v0h0\".\"value_num\"::float8 END AS \"t\"",
        ),
        (
            "joined < timestamp('2025-01-01T00:00:00Z')",
            "(\"v0h0\".\"value_date\"::timestamp AT TIME ZONE 'UTC') AS \"t\"",
        ),
    ] {
        let query = facts.query("customers").unwrap().filter(condition).unwrap();
        assert_eq!(query.in_database(), [condition]);
        let sql = query.statement(&Scope::All, &at).unwrap().sql().to_owned();
        assert!(sql.contains(read), "{condition}: {sql}");
        // Nothing parsed: no pattern a text is matched against, no btrim.
        assert!(!sql.contains(" ~ '") && !sql.contains("btrim"), "{sql}");

        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL enable_seqscan = off")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(&format!("SET LOCAL ROLE {ROLE}"))
            .execute(&mut *tx)
            .await
            .unwrap();
        let plan = query.explain(&mut *tx, &Scope::All, &at).await.unwrap();
        let mut found = Vec::new();
        reads(&plan, "customer_values", &mut found);
        assert!(!found.is_empty(), "{plan}");
        // Each record's value is found by its owner and field: the typed
        // column's own index would serve a sweep for the value, which a
        // condition read per record is not.
        assert!(
            found.iter().all(|n| n == "customer_values_pkey"),
            "{condition}: {found:?}"
        );
        let rows = query.fetch(&mut *tx, &Scope::All, &at).await.unwrap();
        let held: Vec<&[Value]> = rows.iter().filter(|r| r.holds()).map(|r| r.key()).collect();
        assert_eq!(held, [[Value::Int(1)].as_slice()], "{condition}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_number_its_type_cannot_hold_is_null_not_an_error(pool: PgPool) {
    let engine = engine(pool.clone(), false).await;
    // Past what `magic_fields` writes: a fraction as an integer, and an
    // integer past int8 and a decimal past a double.
    sqlx::query("UPDATE customer_values SET value_num = 2.5 WHERE owner_id = 2 AND field_id = $1")
        .bind(id(2))
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(fired(&engine, "visits >= 0").await, vec![1]);
    // A decimal anywhere in a double's range, subnormal included, is read.
    for (value, condition) in [
        ("5e305", "score > 1.0e300"),
        ("1e-310", "score > 0.0 && score < 1.0e-300"),
    ] {
        sqlx::query(&format!(
            "UPDATE customer_values SET value_num = {value} WHERE owner_id = 2 AND field_id = $1"
        ))
        .bind(id(3))
        .execute(&pool)
        .await
        .unwrap();
        assert_eq!(fired(&engine, condition).await, vec![2], "{value}");
    }
    sqlx::query(
        "UPDATE customer_values SET value_num = 1e400 WHERE owner_id = 2 AND field_id IN ($1, $2)",
    )
    .bind(id(2))
    .bind(id(3))
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(fired(&engine, "visits >= 0 || score >= 0.0").await, vec![1]);
}

#[sqlx::test(migrations = false)]
async fn a_backtest_reads_a_fields_past_value(pool: PgPool) {
    let engine = engine(pool.clone(), true).await;
    // Bob had one visit until 15 November, six until the 20th, two since:
    // the condition held for him in between, and holds now for Ann alone.
    sqlx::raw_sql(&format!(
        "INSERT INTO customer_values_history (owner_id, field_id, ordinal, value_num, valid_from, valid_to) VALUES
             (1, '{visits}', 0, 5, '2026-01-01Z', NULL),
             (2, '{visits}', 0, 1, '2026-01-01Z', '2026-11-15Z'),
             (2, '{visits}', 0, 6, '2026-11-15Z', '2026-11-20Z'),
             (2, '{visits}', 0, 2, '2026-11-20Z', NULL)",
        visits = id(2)
    ))
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(fired(&engine, "visits >= 4").await, [1]);
    let swept = Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
        .condition("visits >= 4")
        .action(Action::notify("sales", "{{name}}", "-"));
    let rule = engine.create("a", "Loyal", swept, None).await.unwrap();
    engine.activate(rule.id).await.unwrap();
    let from = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap().into();
    let to = Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap().into();
    let test = engine.backtest(rule.id, from, to).await.unwrap();
    // The customers themselves are read as they are now: their values are
    // what the history keeps.
    assert!(!test.as_of);
    let firings: Vec<(DateTime<Utc>, Vec<Value>, Option<&Value>)> = test
        .firings
        .iter()
        .map(|f| (f.at.into(), f.key.clone(), f.facts.get("visits")))
        .collect();
    assert_eq!(
        firings,
        [
            (
                Utc.with_ymd_and_hms(2026, 11, 1, 9, 0, 0).unwrap(),
                vec![Value::Int(1)],
                Some(&Value::Int(5))
            ),
            (
                Utc.with_ymd_and_hms(2026, 11, 15, 9, 0, 0).unwrap(),
                vec![Value::Int(2)],
                Some(&Value::Int(6))
            ),
        ]
    );
}
