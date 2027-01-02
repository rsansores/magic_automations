//! What a sweep costs as its tables grow: every statement it reads a changed
//! row with, for each way a condition reaches its facts, over 1,000
//! customers and over 10,000, in a database `#[sqlx::test]` makes from
//! `DATABASE_URL`. The shared blocks are compared, never the time: each
//! customer has as many orders in both, so a statement whose index is there
//! reads about as many blocks, and one that reads a table whole ten times
//! more.

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use magic_automations::engine::{
    self, Action, CalculatedFact, Definition, Engine, Entry, Existing, Rule, RuleId, RunOutcome,
    Session, Trigger,
};
use magic_automations::{
    testkit, Aggregation, At, Catalog, Facts, Introspection, KeyedType, KeyedValue, Scope, Value,
    View, Window,
};
use sqlx::{PgConnection, PgPool};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const ROLE: &str = "automations_reader";

/// Who lists the keys of an owner's rows for a rule that may not see them.
const LISTER: &str = "automations_lister";

/// How many customers there are, before and after.
const FEW: i64 = 1_000;
const MANY: i64 = 10_000;

/// How many times the blocks of the few a statement may read of the many.
/// With its indexes one reads at most three times as many, for an index of
/// one more level; without one of them, nine.
const MOST: u64 = 4;

/// The customer whose row is read: there before the table grows, as its
/// orders, its district and the one that is within are.
const CUSTOMER: i64 = 500;

/// Wednesday, 2 December 2026, noon UTC.
fn noon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
}

/// What the example's schema lacks to be watched whole: the index each
/// foreign key is climbed by, whose each customer is, a table of values by
/// key, and one of two columns' key read through a view that is a security
/// barrier, inside which the database looks up little by itself.
const SETUP: &str = "
ALTER TABLE customers ADD COLUMN tenant text NOT NULL DEFAULT 'acme';
CREATE INDEX customers_walk ON customers (tenant, id);
CREATE INDEX ON order_lines (product_id);
CREATE TABLE customer_values (
    customer_id bigint NOT NULL REFERENCES customers (id),
    field_id    bigint NOT NULL,
    value       text,
    PRIMARY KEY (customer_id, field_id)
);
GRANT SELECT ON customer_values TO automations_reader;
CREATE TABLE calls (
    id          bigint NOT NULL,
    made_at     timestamptz NOT NULL,
    tenant      text NOT NULL DEFAULT 'acme',
    customer_id bigint NOT NULL REFERENCES customers (id),
    minutes     int NOT NULL,
    answered    boolean NOT NULL,
    PRIMARY KEY (id, made_at)
);
CREATE INDEX ON calls (tenant, id, made_at);
CREATE INDEX ON calls (customer_id);
CREATE VIEW answered_calls WITH (security_barrier) AS
    SELECT id, made_at, customer_id, minutes FROM calls WHERE answered;
GRANT SELECT ON answered_calls TO automations_reader;
GRANT SELECT (id, made_at, tenant) ON calls TO automations_reader;
ALTER TABLE orders DISABLE TRIGGER audit;
ALTER TABLE products DISABLE TRIGGER audit;
SELECT magic_automations.watch_table('customers', 'tenant'),
       magic_automations.watch_table('districts'),
       magic_automations.watch_table('orders'),
       magic_automations.watch_table('order_lines'),
       magic_automations.watch_table('products'),
       magic_automations.watch_table('customer_values'),
       magic_automations.watch_table('calls', 'tenant');
";

/// A role of the whole server, made once.
async fn role(pool: &PgPool, name: &str) {
    sqlx::raw_sql(&format!(
        "DO $$ BEGIN
             CREATE ROLE {name} NOLOGIN;
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$"
    ))
    .execute(pool)
    .await
    .unwrap();
}

/// The shop with its tables watched, and nobody in it.
async fn shop(pool: &PgPool) {
    role(pool, ROLE).await;
    sqlx::raw_sql(include_str!("../examples/schema.sql"))
        .execute(pool)
        .await
        .unwrap();
    engine::install(pool).await.unwrap();
    sqlx::raw_sql(SETUP).execute(pool).await.unwrap();
}

/// Adds the customers after `from` up to `to`, ten to a district and ten
/// districts to another, each with three orders of two lines, three values
/// and three calls, two of them answered, and as many products, each in six
/// lines.
async fn grow(pool: &PgPool, from: i64, to: i64) {
    sqlx::raw_sql(&format!(
        "INSERT INTO districts (id, name, parent_id) OVERRIDING SYSTEM VALUE
         SELECT d, 'D' || d, NULLIF((d - 1) / 10, 0)
           FROM generate_series({from} / 10 + 1, {to} / 10) d;
         INSERT INTO customers (id, district_id, name, created_at) OVERRIDING SYSTEM VALUE
         SELECT c, (c - 1) / 10 + 1, 'C' || c, '2026-10-01Z'
           FROM generate_series({from} + 1, {to}) c;
         INSERT INTO customer_values (customer_id, field_id, value)
         SELECT c, f, (c % 10)::text
           FROM generate_series({from} + 1, {to}) c, generate_series(1, 3) f;
         INSERT INTO calls (id, made_at, customer_id, minutes, answered)
         SELECT 3 * c + k, timestamptz '2026-11-20Z' + make_interval(days => k::int), c, 5, k < 2
           FROM generate_series({from} + 1, {to}) c, generate_series(0, 2) k;
         INSERT INTO products (id, name, price)
         SELECT md5('p' || p)::uuid, 'P' || p, 20
           FROM generate_series({from} + 1, {to}) p;
         INSERT INTO orders (id, customer_id, status, total, placed_at)
         SELECT md5('o' || c || '-' || k)::uuid, c, 'paid', 10 * k,
                timestamptz '2026-11-20Z' + make_interval(days => k::int)
           FROM generate_series({from} + 1, {to}) c, generate_series(1, 3) k;
         INSERT INTO order_lines (order_id, product_id, quantity)
         SELECT md5('o' || c || '-' || k)::uuid,
                md5('p' || ({from} + 1
                    + ((c - {from} - 1) * 6 + (k - 1) * 2 + l) % ({to} - {from})))::uuid, 1
           FROM generate_series({from} + 1, {to}) c, generate_series(1, 3) k,
                generate_series(0, 1) l;"
    ))
    .execute(pool)
    .await
    .unwrap();
    settle(pool).await;
}

/// Has the planner know the tables as they are, and every row of them seen
/// by all: one that is not has a read of an index visit the table.
async fn settle(pool: &PgPool) {
    sqlx::query("VACUUM ANALYZE").execute(pool).await.unwrap();
}

/// The facts of the shop's catalogue, and one defined for each way a
/// calculated one is read.
async fn facts(pool: &PgPool) -> Facts {
    let calls = View::new("answered_calls")
        .primary_key(&["id", "made_at"])
        .references(&["customer_id"], "customers", &["id"])
        .over("public", "calls", &[]);
    let options = Introspection::new().view(calls);
    let catalog = Catalog::introspect_with(pool, ROLE, &options);
    let mut facts = Facts::new(catalog.await.unwrap());
    let calculated = [
        ("customers", "orders_30d", orders_30d()),
        (
            "customers",
            "last_total",
            Aggregation::last("orders_by_customer", "total").by("placed_at"),
        ),
        (
            "orders",
            "dear_lines",
            Aggregation::count("order_lines_by_order").filter("product.price > 10.0"),
        ),
        (
            "customers",
            "long_calls",
            Aggregation::count("answered_calls_by_customer").filter("minutes > 3"),
        ),
    ];
    for (subject, name, aggregation) in calculated {
        facts.define(subject, name, aggregation.into()).unwrap();
    }
    let visits = KeyedValue::new(
        "customer_values_by_customer",
        "field_id",
        "2",
        "value",
        KeyedType::Integer,
    );
    facts.define_keyed("customers", "visits", visits).unwrap();
    facts
}

fn orders_30d() -> Aggregation {
    Aggregation::count("orders_by_customer")
        .within(Window::Days(30))
        .by("placed_at")
}

/// A condition read a way of its own.
struct Construct {
    name: &'static str,
    subject: &'static str,
    condition: &'static str,
    /// Whether what it says changes with time.
    dated: bool,
    /// How a change is followed to the subject's rows.
    lifts: &'static [&'static str],
}

const CONSTRUCTS: &[Construct] = &[
    Construct {
        name: "a column of its own",
        subject: "customers",
        condition: "name == 'nobody'",
        dated: false,
        lifts: &[],
    },
    Construct {
        name: "a column of its own, by the time",
        subject: "customers",
        condition: "created_at < now - duration('720h')",
        dated: true,
        lifts: &[],
    },
    Construct {
        name: "a field of its parent",
        subject: "customers",
        condition: "district.name == 'D50'",
        dated: false,
        lifts: &["lift districts to customers"],
    },
    Construct {
        name: "a value by its key",
        subject: "customers",
        condition: "visits > 3",
        dated: false,
        lifts: &["lift customer_values to customers"],
    },
    Construct {
        name: "a count over thirty days",
        subject: "customers",
        condition: "orders_30d > 1",
        dated: true,
        lifts: &["lift orders to customers"],
    },
    Construct {
        name: "the last of its orders",
        subject: "customers",
        condition: "last_total > 10.0",
        dated: true,
        lifts: &["lift orders to customers"],
    },
    Construct {
        name: "two relations away",
        subject: "customers",
        condition: "district.parent.name == 'D4'",
        dated: false,
        lifts: &["lift districts to customers", "lift districts to districts"],
    },
    Construct {
        name: "a list filtered by a parent of its rows",
        subject: "orders",
        condition: "dear_lines > 1",
        dated: false,
        lifts: &["lift order_lines to orders", "lift products to order_lines"],
    },
    Construct {
        name: "a row of two columns' key behind a barrier, and its parent",
        subject: "answered_calls",
        condition: "minutes > 9 && customer.name == 'nobody'",
        dated: false,
        lifts: &["lift customers to answered_calls"],
    },
    Construct {
        name: "a count behind a barrier",
        subject: "customers",
        condition: "long_calls > 1",
        dated: false,
        lifts: &["lift answered_calls to customers"],
    },
];

/// The blocks each statement of `construct` reads, by its name. Each that
/// follows a change finds a row: one that found none would read little.
async fn blocks_of(pool: &PgPool, facts: &Facts, construct: &Construct) -> Vec<(String, u64)> {
    let key = match construct.subject {
        "orders" => {
            let id: String = sqlx::query_scalar("SELECT md5('o' || $1::int8 || '-1')::uuid::text")
                .bind(CUSTOMER)
                .fetch_one(pool)
                .await
                .unwrap();
            vec![Value::String(id)]
        }
        // The first of the customer's calls.
        "answered_calls" => {
            let made = Utc.with_ymd_and_hms(2026, 11, 20, 0, 0, 0).unwrap();
            vec![Value::Int(3 * CUSTOMER), Value::Timestamp(made.into())]
        }
        _ => vec![Value::Int(CUSTOMER)],
    };
    let reads = format!("SET TRANSACTION READ ONLY; SET LOCAL ROLE {ROLE}");
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(&reads).execute(&mut *tx).await.unwrap();
    let plans = testkit::plans(
        &mut tx,
        facts,
        construct.subject,
        construct.condition,
        Some("acme"),
        &key,
        &At::new(noon().into()),
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    plans
        .into_iter()
        .map(|(name, plan)| {
            if name.starts_with("lift ") {
                let rows = plan[0]["Plan"]["Actual Rows"].as_f64();
                let rows = rows.expect("the rows it found");
                assert!(rows > 0.0, "{}, {name}: none", construct.name);
            }
            (name, testkit::blocks(&plan))
        })
        .collect()
}

/// The blocks a page of `owner`'s keys reads, `session` having set up who
/// lists them.
async fn page_of(pool: &PgPool, facts: &Facts, owner: Option<&str>, session: &str) -> u64 {
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql(session).execute(&mut *tx).await.unwrap();
    let plans = testkit::plans(
        &mut tx,
        facts,
        "customers",
        "name == 'nobody'",
        owner,
        &[Value::Int(CUSTOMER)],
        &At::new(noon().into()),
    )
    .await
    .unwrap();
    tx.rollback().await.unwrap();
    let page = plans.iter().find(|(name, _)| name == "page");
    testkit::blocks(&page.expect("a page").1)
}

/// The row of a customer, or of an order, costs what it cost with a tenth
/// of them, and so does finding it from what changed, and a page of keys.
#[sqlx::test]
async fn no_read_of_one_row_grows_with_its_table(pool: PgPool) {
    shop(&pool).await;
    let facts = facts(&pool).await;
    grow(&pool, 0, FEW).await;
    let mut before = Vec::new();
    for construct in CONSTRUCTS {
        let blocks = blocks_of(&pool, &facts, construct).await;
        let mut names: Vec<&str> = blocks.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names.pop(), Some("page"), "{}", construct.name);
        let dated = construct.dated.then_some("row and its next date");
        let expected: Vec<&str> = ["row"]
            .into_iter()
            .chain(dated)
            .chain(construct.lifts.iter().copied())
            .collect();
        assert_eq!(names, expected, "{}", construct.name);
        before.push(blocks);
    }

    grow(&pool, FEW, MANY).await;
    let mut grew = Vec::new();
    for (construct, few) in CONSTRUCTS.iter().zip(before) {
        let many = blocks_of(&pool, &facts, construct).await;
        for ((statement, few), (again, many)) in few.into_iter().zip(many) {
            assert_eq!(statement, again, "{}", construct.name);
            assert!(few > 0, "{}, {statement}: it read nothing", construct.name);
            if many > MOST * few {
                let name = construct.name;
                grew.push(format!("{name}, {statement}: {few} blocks, then {many}"));
            }
        }
    }
    assert!(grew.is_empty(), "{grew:#?}");
}

/// Without the index the orders of a customer are found by, the test above
/// fails: it would see one that is missing.
#[sqlx::test]
async fn a_missing_index_is_seen_to_grow(pool: PgPool) {
    grows_without(
        &pool,
        "orders_customer_id_placed_at_idx",
        "orders_30d > 1",
        &["row", "row and its next date"],
    )
    .await;
}

/// Nor is one missed that only what follows a change reads: a customer is
/// found with no index of its district, and the customers of one are not.
#[sqlx::test]
async fn a_missing_index_of_what_is_followed_is_seen_to_grow(pool: PgPool) {
    grows_without(
        &pool,
        "customers_district_id_idx",
        "district.name == 'D50'",
        &["lift districts to customers"],
    )
    .await;
}

/// Each of `statements` of the construct of `condition` reads more the more
/// rows there are, once `index` is dropped.
async fn grows_without(pool: &PgPool, index: &str, condition: &str, statements: &[&str]) {
    shop(pool).await;
    sqlx::raw_sql(&format!("DROP INDEX {index}"))
        .execute(pool)
        .await
        .unwrap();
    let facts = facts(pool).await;
    let construct = CONSTRUCTS.iter().find(|c| c.condition == condition);
    let construct = construct.expect("a construct");
    grow(pool, 0, FEW).await;
    let few = blocks_of(pool, &facts, construct).await;
    grow(pool, FEW, MANY).await;
    let many = blocks_of(pool, &facts, construct).await;
    for statement in statements {
        let read = |blocks: &[(String, u64)]| {
            let found = blocks.iter().find(|(name, _)| name == statement);
            found.expect("its statement").1
        };
        let (few, many) = (read(&few), read(&many));
        assert!(many > MOST * few, "{statement}: {few} blocks, then {many}");
    }
}

/// So does a read of every row, which is what a sweep was.
#[sqlx::test]
async fn a_read_of_every_row_is_seen_to_grow(pool: PgPool) {
    shop(&pool).await;
    let facts = facts(&pool).await;
    let query = facts
        .query("customers")
        .unwrap()
        .filter("orders_30d > 1")
        .unwrap();
    let mut read = Vec::new();
    for (from, to) in [(0, FEW), (FEW, MANY)] {
        grow(&pool, from, to).await;
        let plan = query
            .explain(&pool, &Scope::All, &At::new(noon().into()))
            .await
            .unwrap();
        read.push(testkit::blocks(&plan));
    }
    assert!(read[1] > MOST * read[0], "{read:?}");
}

/// A page of the keys of an owner with few rows among many of others' reads
/// its own.
#[sqlx::test]
async fn a_page_of_a_small_owner_does_not_grow_with_the_others(pool: PgPool) {
    shop(&pool).await;
    let facts = facts(&pool).await;
    let reader = format!("SET LOCAL ROLE {ROLE}");
    grow(&pool, 0, FEW).await;
    sqlx::query("UPDATE customers SET tenant = 'small' WHERE id % 100 = 0")
        .execute(&pool)
        .await
        .unwrap();
    settle(&pool).await;
    let few = page_of(&pool, &facts, Some("small"), &reader).await;
    grow(&pool, FEW, MANY).await;
    let many = page_of(&pool, &facts, Some("small"), &reader).await;
    assert!(few > 0);
    assert!(many <= MOST * few, "{few} blocks, then {many}");
}

/// A rule whose policies hide every row from it reads them all for a page
/// of none, unless its session lists the keys apart
/// (`Session::begin_keys`): then a page is a page.
#[sqlx::test]
async fn a_page_of_a_rule_that_sees_nothing_does_not_grow_when_its_keys_are_listed_apart(
    pool: PgPool,
) {
    shop(&pool).await;
    role(&pool, LISTER).await;
    sqlx::raw_sql(&format!(
        "ALTER TABLE customers ADD COLUMN agent text NOT NULL DEFAULT 'ann';
         ALTER TABLE customers ENABLE ROW LEVEL SECURITY;
         CREATE POLICY seen ON customers TO {ROLE}
             USING (agent = current_setting('app.agent', true));
         CREATE POLICY listed ON customers TO {LISTER} USING (true);
         GRANT SELECT ON ALL TABLES IN SCHEMA public TO {LISTER};"
    ))
    .execute(&pool)
    .await
    .unwrap();
    let facts = facts(&pool).await;
    let reads = format!("SET LOCAL ROLE {ROLE}; SET LOCAL app.agent = 'nobody'");
    let lists = format!("SET LOCAL ROLE {LISTER}");
    let (mut seen, mut listed) = (Vec::new(), Vec::new());
    for (from, to) in [(0, FEW), (FEW, MANY)] {
        grow(&pool, from, to).await;
        seen.push(page_of(&pool, &facts, None, &reads).await);
        listed.push(page_of(&pool, &facts, Some("acme"), &lists).await);
    }
    assert!(seen[1] > MOST * seen[0], "{seen:?}");
    assert!(listed[1] <= MOST * listed[0], "{listed:?}");
}

/// A rule that reads as the role, and lists its keys as it too.
struct Reader;

#[async_trait]
impl Session for Reader {
    async fn begin(&self, conn: &mut PgConnection, _: &Rule) -> Result<(), sqlx::Error> {
        sqlx::query(&format!("SET LOCAL ROLE {ROLE}"))
            .execute(conn)
            .await
            .map(drop)
    }

    async fn begin_keys(&self, conn: &mut PgConnection, rule: &Rule) -> Result<bool, sqlx::Error> {
        self.begin(conn, rule).await?;
        Ok(true)
    }
}

/// How many times each of `tables` was read whole, once every connection
/// has told: each tells when it closes, and the pool closes its idle ones
/// after a second.
async fn whole_reads(pool: &PgPool, tables: &[&str]) -> Vec<i64> {
    tokio::time::sleep(Duration::from_secs(3)).await;
    let mut reads = Vec::new();
    for table in tables {
        let read: i64 = sqlx::query_scalar(
            "SELECT seq_scan FROM pg_stat_user_tables \
             WHERE schemaname = 'public' AND relname = $1",
        )
        .bind(table)
        .fetch_one(pool)
        .await
        .unwrap();
        reads.push(read);
    }
    reads
}

/// How a sweep of `rule` ended: how many rows it decided, and fired for.
async fn swept(engine: &Engine, rule: RuleId) -> (u64, u64) {
    let run = engine.sweep(rule).await.unwrap();
    let log = engine.log(run).await.unwrap();
    let ended = log.iter().find_map(|e| match &e.entry {
        Entry::Finished {
            evaluated,
            fired,
            outcome,
            ..
        } => Some((*evaluated, *fired, outcome.clone())),
        _ => None,
    });
    let (evaluated, fired, outcome) = ended.expect("a finished run");
    assert_eq!(outcome, RunOutcome::Completed);
    (evaluated, fired)
}

/// An engine of the shop, and its clock: noon, to begin with.
async fn engine_of(pool: &PgPool) -> (Engine, Arc<Mutex<SystemTime>>) {
    let clock = Arc::new(Mutex::new(SystemTime::from(noon())));
    let ticks = Arc::clone(&clock);
    let catalog = Catalog::introspect(pool, ROLE).await.unwrap();
    let engine = Engine::builder(pool.clone(), Facts::new(catalog))
        .session(Reader)
        .clock(move || *ticks.lock().unwrap())
        .build();
    (engine, clock)
}

/// A rule that holds of no row, active and swept until its sweeps read only
/// what changes.
async fn noted(
    pool: &PgPool,
    engine: &Engine,
    clock: &Mutex<SystemTime>,
    definition: Definition,
) -> RuleId {
    let rule = engine.create("acme", "Call", definition, None).await;
    let rule = rule.unwrap().id;
    engine.activate(rule, Existing::Include).await.unwrap();
    // Another database of the cluster with a transaction open keeps the
    // rule from counting on what is noted.
    for _ in 0..100 {
        *clock.lock().unwrap() += Duration::from_secs(1);
        assert_eq!(swept(engine, rule).await, (0, 0));
        let mut conn = pool.acquire().await.unwrap();
        if testkit::noted(&mut conn, rule).await.unwrap() {
            return rule;
        }
        drop(conn);
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("its sweeps still read every row");
}

/// How many times `magic_automations.due` was read, and how many of its rows
/// were: each connection tells when it closes, as of [`whole_reads`].
async fn due_reads(pool: &PgPool) -> (i64, i64) {
    tokio::time::sleep(Duration::from_secs(3)).await;
    sqlx::query_as(
        "SELECT (t.seq_scan + sum(i.idx_scan))::int8, \
                (t.seq_tup_read + sum(i.idx_tup_read))::int8 \
           FROM pg_stat_user_tables t JOIN pg_stat_user_indexes i USING (relid) \
          WHERE t.schemaname = 'magic_automations' AND t.relname = 'due' \
          GROUP BY t.seq_scan, t.seq_tup_read",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

/// Each row of a rule by the time keeps the date it is read again at: a
/// sweep before any of them comes goes through none, however many there are,
/// and one after reads those that came.
#[sqlx::test]
async fn a_sweep_reads_no_row_whose_date_is_ahead(pool: PgPool) {
    const SINCE: &str = "UPDATE customers SET created_at = '2026-11-20Z'";
    shop(&pool).await;
    grow(&pool, 0, FEW).await;
    sqlx::raw_sql(SINCE).execute(&pool).await.unwrap();
    let (engine, clock) = engine_of(&pool).await;
    let definition = Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
        .condition("created_at < now - duration('720h')")
        .action(Action::notify("sales", "Call {{name}}", "-"));
    let rule = noted(&pool, &engine, &clock, definition).await;
    for (from, to) in [(FEW, FEW), (FEW, MANY)] {
        if from < to {
            grow(&pool, from, to).await;
            sqlx::raw_sql(SINCE).execute(&pool).await.unwrap();
            assert_eq!(swept(&engine, rule).await, (0, 0));
        }
        let ahead: i64 = sqlx::query_scalar("SELECT count(*) FROM magic_automations.due")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(ahead, to, "each has its date");
        settle(&pool).await;
        let before = due_reads(&pool).await;
        assert_eq!(swept(&engine, rule).await, (0, 0));
        let after = due_reads(&pool).await;
        assert!(after.0 > before.0, "the sweep looked for those that came");
        let read = after.1 - before.1;
        assert!(read < 10, "{read} of {to} rows whose date is ahead");
    }

    sqlx::query("UPDATE customers SET created_at = '2026-11-02 13:00Z' WHERE id = $1")
        .bind(CUSTOMER)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(swept(&engine, rule).await, (0, 0), "its date is nearer");
    *clock.lock().unwrap() += Duration::from_secs(2 * 60 * 60);
    assert_eq!(swept(&engine, rule).await, (1, 1));
}

/// One of ten thousand rows changes: the sweep decides that one, and reads
/// neither its table nor its orders' whole.
#[sqlx::test]
async fn a_sweep_reads_the_row_that_changed_and_no_table_whole(pool: PgPool) {
    shop(&pool).await;
    grow(&pool, 0, MANY).await;
    let (engine, clock) = engine_of(&pool).await;
    let definition = Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
        .fact(CalculatedFact::new("orders_30d", orders_30d().into()))
        .condition("notes == 'call' && orders_30d > 1")
        .action(Action::notify("sales", "Call {{name}}", "-"));
    let rule = noted(&pool, &engine, &clock, definition).await;

    let tables = ["customers", "orders"];
    let before = whole_reads(&pool, &tables).await;
    sqlx::query("UPDATE customers SET notes = 'call' WHERE id = $1")
        .bind(CUSTOMER)
        .execute(&pool)
        .await
        .unwrap();
    *clock.lock().unwrap() += Duration::from_secs(60);
    assert_eq!(swept(&engine, rule).await, (1, 1));
    *clock.lock().unwrap() += Duration::from_secs(60);
    assert_eq!(swept(&engine, rule).await, (0, 0), "it stays");
    assert_eq!(whole_reads(&pool, &tables).await, before);
}
