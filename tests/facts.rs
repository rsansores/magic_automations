//! Conditions and calculated facts read from `examples/schema.sql`, with
//! rows of its own, in a database `#[sqlx::test]` makes from
//! `DATABASE_URL`.

use chrono::{DateTime, Duration, TimeZone, Utc};
use futures_core::future::BoxFuture;
use futures_core::stream::BoxStream;
use magic_automations::{
    Aggregation, At, Catalog, Facts, Formula, Query, Row, Scope, Value, ValueType, Window,
};
use sqlx::postgres::{PgQueryResult, PgRow, PgStatement, PgTypeInfo};
use sqlx::{Describe, Either, Execute, Executor, PgConnection, PgPool, Postgres};
use std::sync::atomic::{AtomicUsize, Ordering};

const ROLE: &str = "automations_reader";

/// Wednesday, 2 December 2026, noon UTC.
fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
}

fn at() -> At {
    At::new(now().into())
}

/// The shop, its role, and three customers: Ann and Bob in the North, Cid
/// in the South.
async fn shop(pool: &PgPool) {
    sqlx::raw_sql(
        "DO $$ BEGIN
             CREATE ROLE automations_reader NOLOGIN;
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$",
    )
    .execute(pool)
    .await
    .unwrap();
    sqlx::raw_sql(include_str!("../examples/schema.sql"))
        .execute(pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO districts (name) VALUES ('North'), ('South');
         INSERT INTO customers (district_id, name) VALUES (1, 'Ann'), (1, 'Bob'), (2, 'Cid');",
    )
    .execute(pool)
    .await
    .unwrap();
}

async fn order(pool: &PgPool, customer: i64, total: f64, status: &str, placed_at: DateTime<Utc>) {
    sqlx::query(
        "INSERT INTO orders (id, customer_id, status, total, placed_at)
         VALUES (gen_random_uuid(), $1, $2::order_status, $3, $4)",
    )
    .bind(customer)
    .bind(status)
    .bind(total)
    .bind(placed_at)
    .execute(pool)
    .await
    .unwrap();
}

async fn facts(pool: &PgPool) -> Facts {
    Facts::new(Catalog::introspect(pool, ROLE).await.unwrap())
}

/// The value of the calculated fact `name` of each customer, in key order.
async fn values(pool: &PgPool, facts: &Facts, name: &str, at: &At) -> Vec<Value> {
    let query = facts.query("customers").unwrap().select(name).unwrap();
    query
        .fetch(pool, &Scope::All, at)
        .await
        .unwrap()
        .iter()
        .map(|r| r.fact(name).unwrap().clone())
        .collect()
}

fn days(n: i64) -> DateTime<Utc> {
    now() - Duration::days(n)
}

const ORDERS: &str = "orders_by_customer";

#[sqlx::test(migrations = false)]
async fn each_function_over_a_customers_orders(pool: PgPool) {
    shop(&pool).await;
    order(&pool, 1, 100.0, "paid", days(3)).await;
    order(&pool, 1, 50.0, "paid", days(1)).await;
    let mut facts = facts(&pool).await;
    let month = |a: Aggregation| Formula::from(a.within(Window::Days(30), "placed_at"));
    for (name, formula) in [
        ("count", month(Aggregation::count(ORDERS))),
        ("sum", month(Aggregation::sum(ORDERS, "total"))),
        ("avg", month(Aggregation::avg(ORDERS, "total"))),
        ("min", month(Aggregation::min(ORDERS, "total"))),
        ("max", month(Aggregation::max(ORDERS, "total"))),
        (
            "last",
            Aggregation::last(ORDERS, "total", "placed_at").into(),
        ),
        ("first_status", Aggregation::min(ORDERS, "status").into()),
        ("latest_at", Aggregation::max(ORDERS, "placed_at").into()),
        (
            "average_by_hand",
            month(Aggregation::sum(ORDERS, "total")) / month(Aggregation::count(ORDERS)),
        ),
    ] {
        facts.define("customers", name, formula).unwrap();
    }
    let value = |name: &'static str| {
        let (pool, facts) = (&pool, &facts);
        async move { values(pool, facts, name, &at()).await }
    };
    assert_eq!(
        value("count").await,
        [Value::Int(2), Value::Int(0), Value::Int(0)]
    );
    assert_eq!(
        value("sum").await,
        [Value::Double(150.0), Value::Double(0.0), Value::Double(0.0)]
    );
    assert_eq!(
        value("avg").await,
        [Value::Double(75.0), Value::Null, Value::Null]
    );
    assert_eq!(value("min").await[0], Value::Double(50.0));
    assert_eq!(value("max").await[0], Value::Double(100.0));
    assert_eq!(
        value("last").await,
        [Value::Double(50.0), Value::Null, Value::Null]
    );
    assert_eq!(value("first_status").await[0], Value::from("paid"));
    assert_eq!(
        value("latest_at").await[0],
        Value::Timestamp(days(1).into())
    );
    assert_eq!(
        value("average_by_hand").await,
        [Value::Double(75.0), Value::Null, Value::Null]
    );
}

#[sqlx::test(migrations = false)]
async fn thirty_days_are_the_last_thirty_calendar_days_in_the_time_zone(pool: PgPool) {
    shop(&pool).await;
    // Ann's is thirty days ago, Bob's thirty-one.
    order(&pool, 1, 100.0, "paid", days(30)).await;
    order(&pool, 2, 100.0, "paid", days(31)).await;
    // Cid's is at 05:00 UTC thirty days ago: 23:00 of the day before, in
    // Mexico City.
    order(&pool, 3, 100.0, "paid", days(30) - Duration::hours(7)).await;
    let mut facts = facts(&pool).await;
    facts
        .define(
            "customers",
            "spent_30d",
            Aggregation::sum(ORDERS, "total")
                .within(Window::Days(30), "placed_at")
                .into(),
        )
        .unwrap();
    assert_eq!(
        values(&pool, &facts, "spent_30d", &at()).await,
        [
            Value::Double(100.0),
            Value::Double(0.0),
            Value::Double(100.0)
        ]
    );
    let mexico = at().in_time_zone("America/Mexico_City");
    assert_eq!(
        values(&pool, &facts, "spent_30d", &mexico).await,
        [Value::Double(100.0), Value::Double(0.0), Value::Double(0.0)]
    );
    // Nothing after the moment of the read.
    let before = At::new((days(30) - Duration::minutes(1)).into());
    assert_eq!(
        values(&pool, &facts, "spent_30d", &before).await,
        [
            Value::Double(0.0),
            Value::Double(100.0),
            Value::Double(100.0)
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn twenty_four_hours_roll_to_the_moment(pool: PgPool) {
    shop(&pool).await;
    order(&pool, 1, 1.0, "open", now() - Duration::hours(23)).await;
    order(&pool, 1, 1.0, "open", now() - Duration::hours(25)).await;
    order(&pool, 1, 1.0, "open", now() + Duration::hours(1)).await;
    let mut facts = facts(&pool).await;
    facts
        .define(
            "customers",
            "orders_24h",
            Aggregation::count(ORDERS)
                .within(Window::Hours(24), "placed_at")
                .into(),
        )
        .unwrap();
    assert_eq!(
        values(&pool, &facts, "orders_24h", &at()).await[0],
        Value::Int(1)
    );
}

#[sqlx::test(migrations = false)]
async fn the_same_weekday_of_the_last_weeks(pool: PgPool) {
    shop(&pool).await;
    // 2 December 2026 is a Wednesday.
    for (day, counted) in [
        (7, true),
        (14, true),
        (28, true),
        (35, false),
        (6, false),
        (0, false),
    ] {
        let total = if counted { 10.0 } else { 1000.0 };
        order(&pool, 1, total, "paid", days(day) - Duration::hours(4)).await;
    }
    let mut facts = facts(&pool).await;
    let weekday = Aggregation::sum(ORDERS, "total").within(Window::SameWeekday(4), "placed_at");
    facts
        .define("customers", "weekday_average", Formula::from(weekday) / 4.0)
        .unwrap();
    assert_eq!(
        values(&pool, &facts, "weekday_average", &at()).await[0],
        Value::Double(7.5)
    );
}

#[sqlx::test(migrations = false)]
async fn a_window_over_a_date_and_a_list_of_a_composite_key(pool: PgPool) {
    shop(&pool).await;
    sqlx::raw_sql(
        "INSERT INTO products (id, name, price) VALUES ('00000000-0000-0000-0000-000000000001', 'Tea', 3);
         INSERT INTO orders (id, customer_id, total) VALUES ('00000000-0000-0000-0000-00000000000a', 1, 3);
         INSERT INTO order_lines VALUES ('00000000-0000-0000-0000-00000000000a', '00000000-0000-0000-0000-000000000001', 1);
         INSERT INTO shipments VALUES
             ('00000000-0000-0000-0000-00000000000a', '00000000-0000-0000-0000-000000000001', '2026-12-02'),
             ('00000000-0000-0000-0000-00000000000a', '00000000-0000-0000-0000-000000000001', '2026-11-25'),
             ('00000000-0000-0000-0000-00000000000a', '00000000-0000-0000-0000-000000000001', '2026-11-24');",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut facts = facts(&pool).await;
    facts
        .define(
            "order_lines",
            "shipped_week",
            Aggregation::count("shipments_by_line")
                .within(Window::Days(7), "shipped_on")
                .into(),
        )
        .unwrap();
    let query = facts
        .query("order_lines")
        .unwrap()
        .select("shipped_week")
        .unwrap();
    let key = vec![
        Value::from("00000000-0000-0000-0000-00000000000a"),
        Value::from("00000000-0000-0000-0000-000000000001"),
    ];
    let rows = query
        .fetch(&pool, &Scope::Keys(vec![key.clone()]), &at())
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].key(), key);
    assert_eq!(rows[0].fact("shipped_week"), Some(&Value::Int(2)));
}

#[sqlx::test(migrations = false)]
async fn a_filter_keeps_the_rows_it_holds_of(pool: PgPool) {
    shop(&pool).await;
    order(&pool, 1, 10.0, "paid", days(1)).await;
    order(&pool, 1, 10.0, "open", days(1)).await;
    order(&pool, 1, 10.0, "shipped", days(1)).await;
    let mut facts = facts(&pool).await;
    facts
        .define(
            "customers",
            "settled",
            Aggregation::count(ORDERS)
                .filter("status in ['paid', 'shipped'] && customer.name != 'Bob'")
                .into(),
        )
        .unwrap();
    facts
        .define(
            "districts",
            "settled_here",
            Aggregation::sum("customers_by_district.orders_by_customer", "total")
                .filter("status != 'open'")
                .into(),
        )
        .unwrap();
    assert_eq!(
        values(&pool, &facts, "settled", &at()).await[0],
        Value::Int(2)
    );
    let query = facts
        .query("districts")
        .unwrap()
        .select("settled_here")
        .unwrap();
    let rows = query.fetch(&pool, &Scope::All, &at()).await.unwrap();
    let sums: Vec<&Value> = rows
        .iter()
        .map(|r| r.fact("settled_here").unwrap())
        .collect();
    assert_eq!(sums, [&Value::Double(20.0), &Value::Double(0.0)]);
}

/// An executor that counts the statements it runs.
#[derive(Debug)]
struct Counting<'c> {
    connection: &'c mut PgConnection,
    statements: &'c AtomicUsize,
}

impl<'c> Executor<'c> for Counting<'c> {
    type Database = Postgres;

    fn fetch_many<'e, 'q: 'e, E>(
        self,
        query: E,
    ) -> BoxStream<'e, Result<Either<PgQueryResult, PgRow>, sqlx::Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        self.statements.fetch_add(1, Ordering::SeqCst);
        self.connection.fetch_many(query)
    }

    fn fetch_optional<'e, 'q: 'e, E>(
        self,
        query: E,
    ) -> BoxFuture<'e, Result<Option<PgRow>, sqlx::Error>>
    where
        'c: 'e,
        E: 'q + Execute<'q, Postgres>,
    {
        self.statements.fetch_add(1, Ordering::SeqCst);
        self.connection.fetch_optional(query)
    }

    fn prepare_with<'e, 'q: 'e>(
        self,
        sql: &'q str,
        parameters: &'e [PgTypeInfo],
    ) -> BoxFuture<'e, Result<PgStatement<'q>, sqlx::Error>>
    where
        'c: 'e,
    {
        self.statements.fetch_add(1, Ordering::SeqCst);
        self.connection.prepare_with(sql, parameters)
    }

    fn describe<'e, 'q: 'e>(
        self,
        sql: &'q str,
    ) -> BoxFuture<'e, Result<Describe<Postgres>, sqlx::Error>>
    where
        'c: 'e,
    {
        self.statements.fetch_add(1, Ordering::SeqCst);
        self.connection.describe(sql)
    }
}

/// Reads `query` through an executor that counts the statements.
async fn counted(pool: &PgPool, query: &Query<'_>, scope: &Scope) -> (Vec<Row>, usize) {
    let mut connection = pool.acquire().await.unwrap();
    let statements = AtomicUsize::new(0);
    let executor = Counting {
        connection: &mut connection,
        statements: &statements,
    };
    let rows = query.fetch(executor, scope, &at()).await.unwrap();
    (rows, statements.load(Ordering::SeqCst))
}

#[sqlx::test(migrations = false)]
async fn a_sweep_over_many_subjects_with_aggregations_is_one_statement(pool: PgPool) {
    shop(&pool).await;
    sqlx::query("INSERT INTO customers (district_id, name) SELECT 1 + i % 2, 'C' || i FROM generate_series(1, 197) i")
        .execute(&pool)
        .await
        .unwrap();
    for (customer, total, status, day) in [
        (1, 400.0, "paid", 2),
        (1, 700.0, "paid", 5),
        (2, 50.0, "paid", 1),
        (3, 900.0, "open", 3),
        (3, 900.0, "paid", 40),
    ] {
        order(&pool, customer, total, status, days(day)).await;
    }
    let mut facts = facts(&pool).await;
    let month = |a: Aggregation| a.within(Window::Days(30), "placed_at");
    facts
        .define(
            "customers",
            "spent_30d",
            month(Aggregation::sum(ORDERS, "total")).into(),
        )
        .unwrap();
    facts
        .define(
            "customers",
            "paid_30d",
            month(Aggregation::count(ORDERS).filter("status == 'paid'")).into(),
        )
        .unwrap();
    facts
        .define(
            "customers",
            "last_total",
            Aggregation::last(ORDERS, "total", "placed_at").into(),
        )
        .unwrap();
    let query = facts
        .query("customers")
        .unwrap()
        .select("district.name")
        .unwrap()
        .filter("spent_30d > 100.0 && paid_30d >= 1 && last_total * 1.0 > 0.0")
        .unwrap();
    assert_eq!(query.in_memory(), ["last_total * 1.0 > 0.0"]);

    let (rows, statements) = counted(&pool, &query, &Scope::All).await;
    assert_eq!(statements, 1);
    let held: Vec<(&[Value], Option<&Value>)> = rows
        .iter()
        .filter(|r| r.holds())
        .map(|r| (r.key(), r.fact("spent_30d")))
        .collect();
    assert_eq!(held, [(&[Value::Int(1)][..], Some(&Value::Double(1100.0)))]);
    assert_eq!(rows[0].fact("district.name"), Some(&Value::from("North")));
    assert_eq!(rows[0].fact("paid_30d"), Some(&Value::Int(2)));

    let (rows, statements) = counted(&pool, &query, &Scope::keys([2_i64, 3])).await;
    assert_eq!(statements, 1);
    assert!(rows.is_empty(), "neither holds: {rows:?}");
}

/// The customers a condition holds of.
async fn holding(pool: &PgPool, facts: &Facts, condition: &str) -> Vec<Value> {
    let query = facts
        .query("orders")
        .unwrap()
        .select("id")
        .unwrap()
        .filter(condition)
        .unwrap();
    let rows = query.fetch(pool, &Scope::All, &at()).await.unwrap();
    rows.into_iter()
        .filter(Row::holds)
        .map(|r| r.fact("id").unwrap().clone())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn the_database_computes_what_it_is_given_as_memory_would(pool: PgPool) {
    shop(&pool).await;
    // Names compared case-insensitively by the column's collation, and by
    // their code points by a condition.
    sqlx::raw_sql(
        "INSERT INTO customers (district_id, name, birthday) VALUES (2, 'Éve', '1990-05-01'), (2, 'zed', NULL);
         CREATE COLLATION folded (provider = icu, locale = 'und-u-ks-level2', deterministic = false);
         ALTER TABLE customers ALTER COLUMN name SET DATA TYPE text COLLATE folded;",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (customer, total, status, day) in [
        (1, 10.0, "open", 1),
        (2, 250.5, "paid", 2),
        (3, 99.0, "shipped", 3),
        (4, 0.0, "paid", 40),
        (5, 1.0, "open", 0),
    ] {
        order(&pool, customer, total, status, days(day)).await;
    }
    let mut facts = facts(&pool).await;
    facts
        .define(
            "customers",
            "orders_30d",
            Aggregation::count(ORDERS)
                .within(Window::Days(30), "placed_at")
                .into(),
        )
        .unwrap();
    for condition in [
        "total > 50",
        "total > 50.5 || status == 'open'",
        "!(status in ['paid', 'shipped'])",
        "status != 'paid'",
        "customer.birthday == null",
        "customer.birthday != null",
        "customer.birthday < timestamp('2000-01-01T00:00:00Z')",
        "!(customer.birthday < timestamp('2000-01-01T00:00:00Z'))",
        "customer.name < 'a'",
        "customer.name >= 'Z'",
        "customer.name == 'ann'",
        "customer.name.startsWith('B') || customer.name.endsWith('d')",
        "customer.name.contains('v') || size(customer.name) == 4",
        "placed_at > now - duration('48h')",
        "placed_at <= now - duration('48h')",
        "customer.district.name in []",
        "customer.orders_30d == 1",
        "customer.orders_30d != 1 && total >= 1",
        "customer.district.parent_id == null && !(total < 1)",
    ] {
        let memory = format!("({condition}) ? true : false");
        let query = facts.query("orders").unwrap().filter(condition).unwrap();
        assert!(query.in_memory().is_empty(), "{condition}");
        assert_eq!(
            holding(&pool, &facts, condition).await,
            holding(&pool, &facts, &memory).await,
            "{condition}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn a_registered_fact_is_computed_from_facts_read_in_the_same_statement(pool: PgPool) {
    shop(&pool).await;
    order(&pool, 1, 1500.0, "paid", days(1)).await;
    order(&pool, 2, 20.0, "paid", days(1)).await;
    let mut facts = facts(&pool).await;
    facts
        .define(
            "customers",
            "spent",
            Aggregation::sum(ORDERS, "total").into(),
        )
        .unwrap();
    facts
        .register_fact(
            "customers",
            "band",
            ValueType::String,
            &["spent", "district.name"],
            |args| match (&args[0], &args[1]) {
                (Value::Double(spent), Value::String(district)) if *spent >= 1000.0 => {
                    Value::String(format!("{district}: high"))
                }
                (Value::Double(_), Value::String(district)) => {
                    Value::String(format!("{district}: low"))
                }
                _ => Value::Null,
            },
        )
        .unwrap();
    let query = facts
        .query("orders")
        .unwrap()
        .filter("customer.band.endsWith('high')")
        .unwrap();
    let (rows, statements) = counted(&pool, &query, &Scope::All).await;
    assert_eq!(statements, 1);
    let mut bands: Vec<(bool, Value)> = rows
        .iter()
        .map(|r| (r.holds(), r.fact("customer.band").unwrap().clone()))
        .collect();
    bands.sort_by_key(|(holds, _)| !holds);
    assert_eq!(
        bands,
        [
            (true, Value::from("North: high")),
            (false, Value::from("North: low"))
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn row_level_security_decides_the_rows_every_aggregation_reads(pool: PgPool) {
    shop(&pool).await;
    order(&pool, 1, 10.0, "paid", days(1)).await;
    order(&pool, 1, 5000.0, "paid", days(1)).await;
    sqlx::raw_sql(
        "ALTER TABLE orders ENABLE ROW LEVEL SECURITY;
         CREATE POLICY small ON orders FOR SELECT TO automations_reader USING (total < 1000);",
    )
    .execute(&pool)
    .await
    .unwrap();
    let mut facts = facts(&pool).await;
    facts
        .define(
            "customers",
            "spent",
            Aggregation::sum(ORDERS, "total").into(),
        )
        .unwrap();
    let query = facts.query("customers").unwrap().select("spent").unwrap();

    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL ROLE automations_reader")
        .execute(&mut *tx)
        .await
        .unwrap();
    let rows = query
        .fetch(&mut *tx, &Scope::keys([1_i64]), &at())
        .await
        .unwrap();
    assert_eq!(rows[0].fact("spent"), Some(&Value::Double(10.0)));
    tx.rollback().await.unwrap();

    let rows = query
        .fetch(&pool, &Scope::keys([1_i64]), &at())
        .await
        .unwrap();
    assert_eq!(rows[0].fact("spent"), Some(&Value::Double(5010.0)));
}
