//! A sweep that reads only what changed fires for what one that reads every
//! row does: the notes an application's tables leave (`watch_table`), and
//! every way a row enters a state with no change of its own, in a database
//! `#[sqlx::test]` makes from `DATABASE_URL`. Customers of a tenant, in a
//! tree of regions, with their orders, behind row-level security that hides
//! what is archived.
//!
//! A rule counts on the notes once every transaction older than its watch
//! ended, in any database of the cluster: a test that needs it so sweeps
//! until it is ([`Shop::noted`]).

use async_trait::async_trait;
use chrono::{DateTime, Duration as Days, TimeZone, Utc};
use magic_automations::engine::{
    self, Action, CalculatedFact, Definition, Engine, Entry, Error, Event, EventKey, Existing,
    Failure, Guards, LogEntry, Rule, RuleId, RunOutcome, Session, SharedFact, SharedFacts, Trigger,
};
use magic_automations::{
    testkit, Aggregation, Catalog, Facts, Formula, Introspection, Value, ValueType, View, Window,
};
use serde_json::json;
use sqlx::postgres::PgPoolCopyExt;
use sqlx::{PgConnection, PgPool};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

const ROLE: &str = "automations_reader";

/// Who lists the keys of a tenant's rows for a rule that may not read some.
const LISTER: &str = "automations_lister";

/// Wednesday, 2 December 2026, noon UTC.
fn noon() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
}

/// Two regions, two in each, and one in each of those, 7 to 10; twelve
/// customers of `a` in those, each of whom bought once on 25 November and
/// paid 50 in three times, and one of `b`. The payments have no key.
const SCHEMA: &str = "
CREATE TABLE regions (
    id          bigint PRIMARY KEY,
    tenant      text NOT NULL DEFAULT 'a',
    name        text NOT NULL,
    parent_id   bigint REFERENCES regions (id),
    archived_at timestamptz
);
CREATE INDEX ON regions (parent_id);
CREATE TABLE customers (
    id          bigint PRIMARY KEY,
    tenant      text NOT NULL DEFAULT 'a',
    region_id   bigint NOT NULL REFERENCES regions (id),
    name        text NOT NULL,
    agent       text NOT NULL DEFAULT 'ann',
    balance     int NOT NULL DEFAULT 0,
    due_at      timestamptz,
    comment     text,
    archived_at timestamptz
);
CREATE INDEX ON customers (tenant, id);
CREATE INDEX ON customers (region_id);
CREATE TABLE orders (
    id          bigint PRIMARY KEY,
    tenant      text NOT NULL DEFAULT 'a',
    customer_id bigint NOT NULL REFERENCES customers (id) ON DELETE CASCADE,
    status      text NOT NULL DEFAULT 'open',
    total       int NOT NULL,
    placed_at   timestamptz NOT NULL
);
CREATE INDEX ON orders (customer_id);
CREATE TABLE payments (
    n           int NOT NULL,
    tenant      text NOT NULL DEFAULT 'a',
    customer_id bigint NOT NULL REFERENCES customers (id) ON DELETE CASCADE,
    amount      int NOT NULL
);
CREATE INDEX ON payments (customer_id);

ALTER TABLE regions ENABLE ROW LEVEL SECURITY;
ALTER TABLE customers ENABLE ROW LEVEL SECURITY;
ALTER TABLE orders ENABLE ROW LEVEL SECURITY;
ALTER TABLE payments ENABLE ROW LEVEL SECURITY;
CREATE POLICY seen ON regions TO automations_reader
    USING (tenant = current_setting('app.tenant', true) AND archived_at IS NULL);
CREATE POLICY seen ON customers TO automations_reader
    USING (tenant = current_setting('app.tenant', true) AND archived_at IS NULL
           AND (current_setting('app.agent', true) = ''
                OR agent = current_setting('app.agent', true)));
CREATE POLICY seen ON orders TO automations_reader
    USING (tenant = current_setting('app.tenant', true));
CREATE POLICY seen ON payments TO automations_reader
    USING (tenant = current_setting('app.tenant', true));
CREATE POLICY listed ON customers TO automations_lister
    USING (tenant = current_setting('app.tenant', true));
GRANT SELECT ON regions, customers, orders, payments TO automations_reader;
GRANT SELECT (id, tenant) ON customers TO automations_lister;

INSERT INTO regions (id, name, parent_id) VALUES
    (1, 'North', NULL), (2, 'South', NULL),
    (3, 'N1', 1), (4, 'N2', 1), (5, 'S1', 2), (6, 'S2', 2),
    (7, 'R7', 3), (8, 'R8', 4), (9, 'R9', 5), (10, 'R10', 6);
INSERT INTO customers (id, region_id, name) SELECT c, 7 + c % 4, 'C' || c FROM generate_series(1, 12) c;
INSERT INTO customers (id, tenant, region_id, name) VALUES (90, 'b', 7, 'Dee');
INSERT INTO orders (id, customer_id, status, total, placed_at)
SELECT c, c, 'paid', 10, '2026-11-25Z' FROM generate_series(1, 12) c;
INSERT INTO payments (n, customer_id, amount)
SELECT n, c, CASE n WHEN 1 THEN 10 ELSE 20 END
  FROM generate_series(1, 12) c, generate_series(1, 3) n;

SELECT magic_automations.watch_table('regions', 'tenant'),
       magic_automations.watch_table('customers', 'tenant'),
       magic_automations.watch_table('orders', 'tenant'),
       magic_automations.watch_table('payments', 'tenant');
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

/// Each rule read for its owner's tenant, as an agent sees it.
#[derive(Clone, Default)]
struct Tenant {
    /// Whose customers it sees; every agent's when it is none.
    agent: Arc<Mutex<String>>,
    /// Whether it lists the keys apart.
    lists: bool,
    /// How many transactions it read in.
    reads: Arc<AtomicUsize>,
    /// The one of them that fails, from 1; none when 0.
    fails: Arc<AtomicUsize>,
    /// Whoever locks it has each of them wait as it begins.
    gate: Arc<tokio::sync::Mutex<()>>,
}

impl Tenant {
    async fn set(
        &self,
        conn: &mut PgConnection,
        role: &str,
        rule: &Rule,
    ) -> Result<(), sqlx::Error> {
        let agent = self.agent.lock().unwrap().clone();
        sqlx::query(&format!("SET LOCAL ROLE {role}"))
            .execute(&mut *conn)
            .await?;
        sqlx::query("SELECT set_config('app.tenant', $1, true), set_config('app.agent', $2, true)")
            .bind(&rule.owner)
            .bind(agent)
            .execute(conn)
            .await
            .map(drop)
    }
}

#[async_trait]
impl Session for Tenant {
    async fn begin(&self, conn: &mut PgConnection, rule: &Rule) -> Result<(), sqlx::Error> {
        let read = self.reads.fetch_add(1, Ordering::SeqCst) + 1;
        if read == self.fails.load(Ordering::SeqCst) {
            return Err(sqlx::Error::Protocol("the connection was lost".into()));
        }
        drop(self.gate.lock().await);
        self.set(conn, ROLE, rule).await
    }

    async fn begin_keys(&self, conn: &mut PgConnection, rule: &Rule) -> Result<bool, sqlx::Error> {
        if self.lists {
            self.set(conn, LISTER, rule).await?;
        }
        Ok(self.lists)
    }
}

/// The facts the rules share, as the application keeps them.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<SharedFact>>>);

#[async_trait]
impl SharedFacts for Shared {
    async fn shared(&self, _: &mut PgConnection, _: &str) -> Result<Vec<SharedFact>, Failure> {
        Ok(self.0.lock().unwrap().clone())
    }
}

struct Shop {
    pool: PgPool,
    engine: Engine,
    clock: Arc<Mutex<SystemTime>>,
    session: Tenant,
    shared: Shared,
    /// The functions of its policies it tells of.
    announced: Vec<&'static str>,
    views: Vec<View>,
    rules: AtomicUsize,
}

impl Shop {
    /// The shop, with `more` made before its catalogue is read.
    async fn with(pool: PgPool, more: &str) -> Shop {
        role(&pool, ROLE).await;
        role(&pool, LISTER).await;
        engine::install(&pool).await.unwrap();
        sqlx::raw_sql(SCHEMA).execute(&pool).await.unwrap();
        sqlx::raw_sql(more).execute(&pool).await.unwrap();
        let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
        let mut shop = Shop {
            engine: Engine::builder(pool.clone(), Facts::new(catalog)).build(),
            pool,
            clock: Arc::new(Mutex::new(noon().into())),
            session: Tenant::default(),
            shared: Shared::default(),
            announced: Vec::new(),
            views: Vec::new(),
            rules: AtomicUsize::new(0),
        };
        shop.again().await;
        shop
    }

    async fn of(pool: PgPool) -> Shop {
        Shop::with(pool, "SELECT 1").await
    }

    /// Its facts: the catalogue's, and those defined for every rule.
    async fn facts(&self) -> Facts {
        let options = Introspection::new().announces(&self.announced);
        let options = self
            .views
            .iter()
            .cloned()
            .fold(options, Introspection::view);
        let catalog = Catalog::introspect_with(&self.pool, ROLE, &options)
            .await
            .unwrap();
        let mut facts = Facts::new(catalog);
        let orders = "orders_by_customer";
        for (subject, name, aggregation) in [
            (
                "customers",
                "orders_30d",
                Aggregation::count(orders)
                    .within(Window::Days(30))
                    .by("placed_at"),
            ),
            (
                "customers",
                "open_total",
                Aggregation::sum(orders, "total").filter("status == 'open'"),
            ),
            (
                "customers",
                "last_status",
                Aggregation::last(orders, "status").by("placed_at"),
            ),
            (
                "customers",
                "paid",
                Aggregation::sum("payments_by_customer", "amount"),
            ),
            (
                "regions",
                "headcount",
                Aggregation::count("customers_by_region"),
            ),
        ] {
            facts.define(subject, name, aggregation.into()).unwrap();
        }
        facts
    }

    /// Another engine of the shop, another process, over `facts`.
    fn builder(&self, facts: Facts) -> engine::Builder {
        let clock = Arc::clone(&self.clock);
        Engine::builder(self.pool.clone(), facts)
            .session(self.session.clone())
            .shared_facts(self.shared.clone())
            .clock(move || *clock.lock().unwrap())
    }

    /// Starts its engine again, its catalogue read anew.
    async fn again(&mut self) {
        self.engine = self.builder(self.facts().await).build();
    }

    async fn sql(&self, sql: &str) {
        sqlx::raw_sql(sql).execute(&self.pool).await.unwrap();
    }

    /// Runs `sql` with no trigger of the application's: a change that is
    /// not noted.
    async fn unnoted(&self, sql: &str) {
        let sql = format!("BEGIN; SET LOCAL session_replication_role = replica; {sql}; COMMIT");
        self.sql(&sql).await;
    }

    fn now(&self) -> DateTime<Utc> {
        (*self.clock.lock().unwrap()).into()
    }

    /// Sets the clock to a day of December, an hour and a minute.
    fn set(&self, (day, hour, minute): (u32, u32, u32)) {
        let at = Utc.with_ymd_and_hms(2026, 12, day, hour, minute, 0);
        *self.clock.lock().unwrap() = at.unwrap().into();
    }

    fn advance(&self, by: Duration) {
        *self.clock.lock().unwrap() += by;
    }

    /// A rule of `a`, active, that fires for the rows in its state already.
    async fn rule(&self, definition: Definition) -> RuleId {
        let name = format!("Rule {}", self.rules.fetch_add(1, Ordering::SeqCst));
        let rule = self.engine.create("a", &name, definition, None).await;
        let rule = rule.unwrap().id;
        self.engine.activate(rule, Existing::Include).await.unwrap();
        rule
    }

    /// The same, as it is activated unless told otherwise, the rows in its
    /// state already recorded: and how many they were.
    async fn recorded(&self, definition: Definition) -> (RuleId, u64) {
        let name = format!("Rule {}", self.rules.fetch_add(1, Ordering::SeqCst));
        let rule = self.engine.create("a", &name, definition, None).await;
        let rule = rule.unwrap().id;
        let skip = Existing::default();
        self.engine.activate(rule, skip).await.unwrap();
        (rule, self.baseline(rule).await)
    }

    /// How many rows the baseline `rule` waits for records.
    async fn baseline(&self, rule: RuleId) -> u64 {
        let run = self.engine.take_baseline(rule).await.unwrap();
        let log = self.engine.log(run.expect("a baseline")).await.unwrap();
        match log.last().map(|e| &e.entry) {
            Some(Entry::Finished {
                outcome: RunOutcome::Recorded { rows, unread: None },
                ..
            }) => *rows,
            other => panic!("{other:?}"),
        }
    }

    async fn count(&self, sql: &str) -> i64 {
        let count = sqlx::query_scalar::<_, i64>(sql).fetch_one(&self.pool);
        count.await.unwrap()
    }

    /// The customers a sweep of `rule`, a minute on, fires for.
    async fn sweep(&self, rule: RuleId) -> Vec<i64> {
        self.advance(Duration::from_secs(60));
        fired(&swept(&self.engine, rule).await)
    }

    async fn is_noted(&self, rule: RuleId) -> bool {
        testkit::noted(&mut self.pool.acquire().await.unwrap(), rule)
            .await
            .unwrap()
    }

    /// Sweeps `rule` until its sweeps read only what changes, and says what
    /// it fired for meanwhile.
    async fn noted(&self, rule: RuleId) -> Vec<i64> {
        let mut all = Vec::new();
        for _ in 0..300 {
            all.extend(self.sweep(rule).await);
            if self.is_noted(rule).await {
                all.sort_unstable();
                return all;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("its sweeps still read every row");
    }

    /// Has the engine tell the rules what was noted for every owner's, as it
    /// does at each poll: no rule is due.
    async fn tell(&self) {
        assert_eq!(self.engine.sweep_due().await.unwrap(), []);
    }

    /// Waits until a statement waits for what another transaction holds.
    async fn blocked(&self) {
        let waits = "SELECT count(*) FROM pg_stat_activity
                      WHERE datname = current_database() AND wait_event_type = 'Lock'";
        for _ in 0..200 {
            if self.count(waits).await > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("nothing waits");
    }

    /// Whether the tables of `rule` are watched at all.
    async fn is_watched(&self, rule: RuleId) -> bool {
        sqlx::query_scalar("SELECT plan IS NOT NULL FROM magic_automations.rules WHERE id = $1")
            .bind(rule.0)
            .fetch_one(&self.pool)
            .await
            .unwrap()
    }

    /// The rows `rule` made a job for, in the order it did.
    async fn acted(&self, rule: RuleId) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT subject FROM magic_automations.jobs WHERE rule_id = $1 ORDER BY id",
        )
        .bind(rule.0)
        .fetch_all(&self.pool)
        .await
        .unwrap()
    }

    /// The customers in the state of `rule`, as it remembers them.
    async fn held(&self, rule: RuleId) -> BTreeSet<String> {
        sqlx::query_scalar("SELECT subject FROM magic_automations.holding WHERE rule_id = $1")
            .bind(rule.0)
            .fetch_all(&self.pool)
            .await
            .unwrap()
            .into_iter()
            .collect()
    }

    /// What was noted since it was last asked: whose, of which table, and
    /// what its rows are reached by.
    async fn notes(&self) -> Vec<Note> {
        let taken = "DELETE FROM magic_automations.pending RETURNING owner, source, link";
        let notes = sqlx::query_as::<_, Note>(taken).fetch_all(&self.pool);
        let mut notes = notes.await.unwrap();
        notes.sort();
        notes
    }
}

type Note = (String, String, Option<Vec<String>>);

/// A note of `a` about the rows of `table` reached by `link`.
fn note(table: &str, link: &str) -> Note {
    (
        "a".into(),
        format!("public.{table}"),
        Some(vec![link.into()]),
    )
}

/// The log of a sweep of `rule` by `engine`, now.
async fn swept(engine: &Engine, rule: RuleId) -> Vec<LogEntry> {
    let run = engine.sweep(rule).await.unwrap();
    engine.log(run).await.unwrap()
}

/// The customers a run fired for, one that ended well.
fn fired(log: &[LogEntry]) -> Vec<i64> {
    let ended = log.iter().find_map(|e| match &e.entry {
        Entry::Finished { outcome, .. } => Some(outcome),
        _ => None,
    });
    assert!(
        matches!(
            ended,
            Some(RunOutcome::Completed | RunOutcome::LimitReached)
        ),
        "{ended:?}"
    );
    let mut fired: Vec<i64> = log
        .iter()
        .filter(|e| matches!(e.entry, Entry::Fired { .. }))
        .map(|e| match e.key.as_deref() {
            Some([Value::Int(id)]) => *id,
            other => panic!("{other:?}"),
        })
        .collect();
    fired.sort_unstable();
    fired
}

fn held(ids: &[i64]) -> BTreeSet<String> {
    ids.iter().map(|id| format!("[{id}]")).collect()
}

/// Customers `condition` becomes true of, swept every morning.
fn when(condition: &str) -> Definition {
    of("customers", condition)
}

fn of(subject: &str, condition: &str) -> Definition {
    Definition::new(subject, Trigger::sweep("daily 09:00".parse().unwrap()))
        .condition(condition)
        .action(Action::notify("sales", "Look", "-"))
}

/// The same, fired at every run for each row in the state.
fn at_every_run(condition: &str) -> Definition {
    let mut definition = when(condition);
    definition.trigger = Trigger::sweep_every_run("daily 09:00".parse().unwrap());
    definition
}

/// The customers an event of theirs names that `condition` holds of.
fn when_told(condition: &str) -> Definition {
    let mut definition = when(condition);
    definition.trigger = Trigger::Event {
        types: vec!["customer.owes.v1".into()],
        key: EventKey::Body("/id".into()),
    };
    definition
}

/// The entries of the rows a run could not read, each with its key.
fn unread(log: &[LogEntry]) -> Vec<Option<&[Value]>> {
    let failed = |e: &&LogEntry| match &e.entry {
        Entry::Evaluated { error, .. } => error.is_some(),
        _ => false,
    };
    log.iter()
        .filter(failed)
        .map(|e| e.key.as_deref())
        .collect()
}

// The acceptance: a rule read whole and one told of what changed.

/// A die whose throws are the same at every run of a test.
struct Dice(u64);

impl Dice {
    /// From 0 up to `sides`, not among them.
    fn roll(&mut self, sides: u64) -> i64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        i64::try_from((z ^ (z >> 31)) % sides).unwrap()
    }

    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        let i = self.roll(all.len() as u64);
        all[usize::try_from(i).unwrap()]
    }

    /// Something an application writes at `now`, `order` being the next
    /// order's id.
    fn write(&mut self, now: DateTime<Utc>, order: &mut i64) -> String {
        let customer = 1 + self.roll(14);
        let region = 1 + self.roll(10);
        let some = 1 + self.roll(order.unsigned_abs());
        let amount = self.roll(100);
        let status = self.of(&["open", "paid", "late"]);
        match self.roll(21) {
            0..=2 => format!("UPDATE customers SET balance = {amount} WHERE id = {customer}"),
            3 => {
                let due = now + Days::minutes(self.roll(14_400) - 7_200);
                let due = due.to_rfc3339();
                format!("UPDATE customers SET due_at = '{due}' WHERE id = {customer}")
            }
            4 => format!("UPDATE customers SET due_at = NULL WHERE id = {customer}"),
            5 | 6 => {
                // Of the two months before, or the two days after.
                let placed = now + Days::minutes(2_880 - self.roll(89_280));
                let placed = placed.to_rfc3339();
                let id = *order;
                *order += 1;
                format!(
                    "INSERT INTO orders (id, customer_id, status, total, placed_at)
                     SELECT {id}, id, '{status}', {amount}, '{placed}'
                       FROM customers WHERE id = {customer}"
                )
            }
            7 => format!(
                "UPDATE orders SET customer_id = {customer}
                  WHERE id = {some} AND EXISTS (SELECT FROM customers WHERE id = {customer})"
            ),
            8 => format!("UPDATE orders SET status = '{status}' WHERE id = {some}"),
            9 => format!("UPDATE orders SET total = {amount} WHERE customer_id = {customer}"),
            10 => format!("DELETE FROM orders WHERE id = {some}"),
            11 => {
                let name = self.of(&["N1", "N2", "S1"]);
                format!("UPDATE regions SET name = '{name}' WHERE id = {region}")
            }
            12 => {
                let (region, parent) = (7 + self.roll(4), 3 + self.roll(4));
                format!("UPDATE regions SET parent_id = {parent} WHERE id = {region}")
            }
            13 => format!(
                "UPDATE customers SET region_id = {} WHERE id = {customer}",
                7 + self.roll(4)
            ),
            14 => format!(
                "UPDATE regions SET archived_at = CASE WHEN archived_at IS NULL THEN now() END
                  WHERE id = {region}"
            ),
            15 => format!(
                "UPDATE customers SET archived_at = CASE WHEN archived_at IS NULL THEN now() END
                  WHERE id = {customer}"
            ),
            16 => format!("DELETE FROM customers WHERE id = {customer}"),
            17 => format!(
                "INSERT INTO customers (id, region_id, name, balance)
                 VALUES ({customer}, 8, 'New', {amount})
                 ON CONFLICT (id) DO UPDATE SET balance = excluded.balance"
            ),
            18 => format!(
                "UPDATE customers SET tenant = CASE tenant WHEN 'a' THEN 'b' ELSE 'a' END
                  WHERE id = {customer}"
            ),
            19 => {
                // Of two amounts, so that one often becomes another there is.
                let (n, amount) = (1 + self.roll(3), 10 + 10 * self.roll(2));
                format!(
                    "UPDATE payments SET amount = CASE n WHEN {n} THEN {amount} ELSE amount END
                      WHERE customer_id = {customer}"
                )
            }
            _ => format!("UPDATE customers SET balance = balance + 5, comment = '{status}'"),
        }
    }
}

/// One random history, and each rule twice: one whose every sweep reads
/// every row, and one whose sweeps read what was noted. Both keep the same
/// rows in the state and fire for the same ones at every tick.
async fn twins(pool: PgPool, seed: u64) {
    let shop = Shop::of(pool).await;
    // Overdue for a walk as soon as it walked.
    let whole = shop.builder(shop.facts().await);
    let whole = whole.review_every(Duration::ZERO).build();
    let mut dice = Dice(seed);
    let mut order = 13;

    let edited = [when("balance > 50"), when("balance > 20")];
    let limited = when("balance > 30").guards(Guards::default().max_per_run(1));
    let definitions = [
        edited[0].clone(),
        when("due_at < now && balance > 0"),
        when("orders_30d == 0"),
        when("open_total > 100"),
        when("last_status == 'late'"),
        when("paid > 45"),
        when("region.parent.name == 'N1'"),
        when("region.headcount > 3 && region.parent.parent.name == 'North'"),
        at_every_run("balance > 50 && orders_30d > 0"),
        limited,
    ];
    let last = definitions.len() - 1;
    let mut pairs = Vec::new();
    for definition in definitions {
        let pair = (
            shop.rule(definition.clone()).await,
            shop.rule(definition).await,
        );
        shop.noted(pair.1).await;
        swept(&whole, pair.0).await;
        pairs.push(pair);
    }

    for tick in 0..40_usize {
        let mut wrote = Vec::new();
        for _ in 0..=dice.roll(4) {
            let write = dice.write(shop.now(), &mut order);
            shop.sql(&write).await;
            wrote.push(write);
        }
        if dice.roll(8) == 0 {
            let definition = &edited[tick % 2];
            for (engine, rule) in [(&whole, pairs[0].0), (&shop.engine, pairs[0].1)] {
                engine.edit(rule, definition.clone(), None).await.unwrap();
                engine.take_baseline(rule).await.unwrap();
            }
            wrote.push("edited".into());
        }
        if dice.roll(8) == 0 {
            for (engine, rule) in [(&whole, pairs[2].0), (&shop.engine, pairs[2].1)] {
                engine.deactivate(rule).await.unwrap();
                engine.activate(rule, Existing::Include).await.unwrap();
            }
            wrote.push("activated anew".into());
        }
        let minutes = match dice.roll(4) {
            0 => 1 + dice.roll(4_320),
            _ => 1 + dice.roll(60),
        };
        shop.advance(Duration::from_secs(60 * minutes.unsigned_abs()));
        for (i, &(read_whole, told)) in pairs.iter().enumerate() {
            let fires = fired(&swept(&whole, read_whole).await);
            let fires_too = fired(&swept(&shop.engine, told).await);
            // One a run, each has an order of its own.
            if i != last {
                let at = format!("rule {i} at tick {tick}, after {wrote:#?}");
                assert_eq!(fires, fires_too, "{at}");
                assert_eq!(shop.held(read_whole).await, shop.held(told).await, "{at}");
            }
        }
    }

    // Once neither has one left to fire for, they are the same too.
    let (read_whole, told) = pairs[last];
    for _ in 0..30 {
        shop.advance(Duration::from_secs(60));
        swept(&whole, read_whole).await;
        swept(&shop.engine, told).await;
    }
    assert_eq!(shop.sweep(told).await, [0; 0]);
    assert_eq!(shop.held(read_whole).await, shop.held(told).await);
    for (_, told) in pairs {
        shop.noted(told).await;
    }
}

#[sqlx::test(migrations = false)]
async fn a_rule_told_of_what_changed_fires_as_one_that_reads_every_row(pool: PgPool) {
    twins(pool, 56_427).await;
}

#[sqlx::test(migrations = false)]
async fn a_rule_told_of_what_changed_fires_as_one_that_reads_every_row_again(pool: PgPool) {
    twins(pool, 1_789).await;
}

// What the application's tables note.

/// Each statement notes the rows it changed in a way some rule minds, once
/// each, by what they are reached by before and after; and no other.
#[sqlx::test(migrations = false)]
async fn a_statement_notes_the_rows_it_changed_that_a_rule_minds(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql("UPDATE customers SET balance = 1 WHERE id = 1")
        .await;
    assert_eq!(shop.notes().await, [], "no rule minds it yet");
    let rule = shop.rule(when("balance > 50 && orders_30d > 0")).await;
    shop.noted(rule).await;
    assert_eq!(shop.notes().await, []);

    let customer = |id: &str| note("customers", id);
    let orders_of = |id: &str| note("orders", id);
    let every_order = (String::new(), "public.orders".to_owned(), None);
    let cases: [(&str, Vec<Note>); 18] = [
        (
            "UPDATE customers SET balance = 2 WHERE id = 1",
            vec![customer("1")],
        ),
        ("UPDATE customers SET balance = 2 WHERE id = 1", vec![]),
        ("UPDATE customers SET comment = 'x'", vec![]),
        (
            "INSERT INTO customers (id, region_id, name) VALUES (100, 7, 'Eve')",
            vec![customer("100")],
        ),
        (
            "UPDATE customers SET id = 101 WHERE id = 100",
            vec![customer("100"), customer("101")],
        ),
        (
            "INSERT INTO customers (id, region_id, name) VALUES (101, 7, 'Eve'), (102, 7, 'Flo')
             ON CONFLICT (id) DO UPDATE SET balance = 7",
            vec![customer("101"), customer("102")],
        ),
        (
            "UPDATE customers SET tenant = 'b' WHERE id = 102",
            vec![customer("102")],
        ),
        ("UPDATE customers SET balance = 3 WHERE id = 102", vec![]),
        ("UPDATE orders SET status = 'late'", vec![]),
        (
            "UPDATE orders SET customer_id = 4 WHERE id = 3",
            vec![orders_of("3"), orders_of("4")],
        ),
        (
            "UPDATE orders SET placed_at = placed_at - interval '1 day' WHERE customer_id = 4",
            vec![orders_of("4")],
        ),
        ("DELETE FROM orders WHERE id = 3", vec![orders_of("4")]),
        (
            "DELETE FROM customers WHERE id = 2",
            vec![customer("2"), orders_of("2")],
        ),
        ("UPDATE regions SET name = 'Nowhere'", vec![]),
        ("BEGIN; UPDATE customers SET balance = 9; ROLLBACK", vec![]),
        (
            "BEGIN; SAVEPOINT s; UPDATE customers SET balance = 9 WHERE id = 1; ROLLBACK TO s;
             UPDATE customers SET balance = 9 WHERE id = 3; COMMIT",
            vec![customer("3")],
        ),
        ("TRUNCATE orders", vec![every_order]),
        ("UPDATE customers SET balance = 9 WHERE false", vec![]),
    ];
    for (sql, expected) in cases {
        shop.sql(sql).await;
        assert_eq!(shop.notes().await, expected, "{sql}");
    }

    let copy = "COPY orders (id, customer_id, total, placed_at) FROM STDIN";
    let mut copied = shop.pool.copy_in_raw(copy).await.unwrap();
    let rows = "50\t5\t1\t2026-12-01Z\n51\t5\t1\t2026-12-01Z\n52\t6\t1\t2026-12-01Z\n";
    copied.send(rows.as_bytes()).await.unwrap();
    assert_eq!(copied.finish().await.unwrap(), 3);
    assert_eq!(shop.notes().await, [orders_of("5"), orders_of("6")]);

    let version: i32 = sqlx::query_scalar("SELECT current_setting('server_version_num')::int")
        .fetch_one(&shop.pool)
        .await
        .unwrap();
    if version >= 150_000 {
        shop.sql(
            "MERGE INTO orders o USING (VALUES (50, 7), (51, 0), (60, 8)) AS v (id, customer)
                ON o.id = v.id
              WHEN MATCHED AND v.customer = 0 THEN DELETE
              WHEN MATCHED THEN UPDATE SET customer_id = v.customer
              WHEN NOT MATCHED THEN INSERT (id, customer_id, total, placed_at)
                   VALUES (v.id, v.customer, 1, now())",
        )
        .await;
        let moved = ["5", "5", "7", "8"].map(orders_of);
        // Each of its three statements' triggers notes its own rows.
        assert_eq!(shop.notes().await, moved);
    }
}

/// Rows with no key to tell them apart by: when one of three amounts becomes
/// another of them, in a statement that writes all three, there are fewer of
/// one and more of the other, and the same two as before.
#[sqlx::test(migrations = false)]
async fn a_change_among_rows_that_are_alike_is_noted(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("paid < 45")).await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    let swap = |customer: i64| {
        format!(
            "UPDATE payments SET amount = CASE n WHEN 2 THEN 10 ELSE amount END
              WHERE customer_id = {customer}"
        )
    };
    shop.sql(&swap(1)).await;
    assert_eq!(shop.notes().await, [note("payments", "1")]);
    shop.sql(&swap(2)).await;
    assert_eq!(shop.sweep(rule).await, [2]);
    assert!(shop.is_noted(rule).await);
}

/// A rule with no condition minds the key of its rows and what decides which
/// it sees. Were there no column to compare, a statement would note the
/// rows that are reached by another key, and not fail.
#[sqlx::test(migrations = false)]
async fn a_rule_that_compares_nothing_has_few_changes_noted(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let every = Definition::new("customers", Trigger::sweep("daily 09:00".parse().unwrap()))
        .action(Action::notify("sales", "Look", "-"));
    let rule = shop.rule(every).await;
    let all: Vec<i64> = (1..=12).collect();
    assert_eq!(shop.noted(rule).await, all);
    shop.sql("UPDATE customers SET balance = 1 WHERE id = 1")
        .await;
    assert_eq!(shop.notes().await, []);
    shop.sql("UPDATE customers SET archived_at = now() WHERE id = 1")
        .await;
    assert_eq!(shop.notes().await, [note("customers", "1")]);

    shop.sql("UPDATE magic_automations.links SET compared = '{}'")
        .await;
    shop.sql("UPDATE customers SET archived_at = NULL").await;
    assert_eq!(shop.notes().await, []);
    shop.sql("INSERT INTO customers (id, region_id, name) VALUES (100, 7, 'Eve')")
        .await;
    assert_eq!(shop.notes().await, [note("customers", "100")]);
    shop.sql("UPDATE customers SET id = 101 WHERE id = 100")
        .await;
    let both = [note("customers", "100"), note("customers", "101")];
    assert_eq!(shop.notes().await, both);
}

/// Nothing is noted for a rule that is not active, nor while no engine runs;
/// and the one that comes back reads every row once, so that what was
/// missed fires.
#[sqlx::test(migrations = false)]
async fn what_changed_while_no_engine_ran_fires_when_one_is_back(pool: PgPool) {
    let mut shop = Shop::of(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    shop.sql("UPDATE magic_automations.engine SET beat_at = now() - interval '2 hours'")
        .await;
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 3")
        .await;
    assert_eq!(shop.notes().await, []);
    shop.again().await;
    assert_eq!(shop.sweep(rule).await, [3]);
    assert_eq!(shop.noted(rule).await, [0; 0]);

    shop.engine.deactivate(rule).await.unwrap();
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 4")
        .await;
    assert_eq!(shop.notes().await, []);
    shop.engine.activate(rule, Existing::Include).await.unwrap();
    assert_eq!(shop.noted(rule).await, [3, 4], "both were there");
}

/// A column a rule reads is renamed: the application's writes go on, and
/// once it is back the rule reads every row.
#[sqlx::test(migrations = false)]
async fn a_write_goes_on_when_a_column_a_rule_reads_is_gone(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    shop.sql("ALTER TABLE customers RENAME COLUMN balance TO owed")
        .await;
    shop.sql("UPDATE customers SET owed = 60 WHERE id = 3")
        .await;
    assert_eq!(shop.engine.backlog().await.unwrap(), 1);
    shop.sql("ALTER TABLE customers RENAME COLUMN owed TO balance")
        .await;
    assert_eq!(shop.sweep(rule).await, [3]);
    shop.tell().await;
    assert_eq!(shop.engine.backlog().await.unwrap(), 0);
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

/// A table of a key of two collations, which have none in common to compare
/// by; and then its owner's column is renamed, which no rule compares: its
/// writes go on, and every rule that reads it is told.
#[sqlx::test(migrations = false)]
async fn a_write_goes_on_whatever_its_collations_and_its_owners_column(pool: PgPool) {
    let shop = Shop::with(
        pool,
        r#"
        CREATE TABLE shelves (
            aisle  text COLLATE "POSIX",
            level  text COLLATE "und-x-icu",
            tenant text NOT NULL,
            stock  int NOT NULL,
            PRIMARY KEY (aisle, level)
        );
        INSERT INTO shelves VALUES ('A', 'top', 'a', 9), ('B', 'top', 'a', 9);
        GRANT SELECT ON shelves TO automations_reader;
        SELECT magic_automations.watch_table('shelves', 'tenant');
        "#,
    )
    .await;
    let rule = shop.rule(of("shelves", "stock < 5")).await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    let shelf = |aisle: &str| {
        let link = vec![aisle.to_owned(), "top".to_owned()];
        ("a".to_owned(), "public.shelves".to_owned(), Some(link))
    };
    shop.sql("UPDATE shelves SET stock = 1 WHERE aisle = 'A'")
        .await;
    assert_eq!(shop.notes().await, [shelf("A")]);
    shop.sql("UPDATE shelves SET aisle = 'C' WHERE aisle = 'B'")
        .await;
    assert_eq!(shop.notes().await, [shelf("B"), shelf("C")]);

    shop.sql("ALTER TABLE shelves RENAME COLUMN tenant TO company")
        .await;
    let any: Note = (String::new(), "public.shelves".to_owned(), None);
    for sql in [
        "INSERT INTO shelves VALUES ('D', 'top', 'a', 9)",
        "UPDATE shelves SET stock = 1 WHERE aisle = 'C'",
        "DELETE FROM shelves WHERE aisle = 'C'",
    ] {
        shop.sql(sql).await;
        assert_eq!(shop.notes().await, std::slice::from_ref(&any), "{sql}");
    }
}

/// A row that moves to another partition; a table that is written in quotes,
/// whose owner's column is in no plain ASCII; and one whose name is not
/// either, which is no subject but may be what a view's rows are of.
#[sqlx::test(migrations = false)]
async fn a_partitioned_table_and_one_of_any_name_are_watched(pool: PgPool) {
    let shop = Shop::with(
        pool,
        r#"
        CREATE TABLE readings (
            customer_id bigint NOT NULL REFERENCES customers (id),
            day         date NOT NULL,
            tenant      text NOT NULL DEFAULT 'a',
            PRIMARY KEY (customer_id, day)
        ) PARTITION BY RANGE (day);
        CREATE TABLE readings_11 PARTITION OF readings FOR VALUES FROM ('2026-11-01') TO ('2026-12-01');
        CREATE TABLE readings_12 PARTITION OF readings FOR VALUES FROM ('2026-12-01') TO ('2027-01-01');
        INSERT INTO readings (customer_id, day) VALUES (3, '2026-11-05');
        CREATE TABLE "Almacen" (id bigint PRIMARY KEY, "dueño" text NOT NULL, stock int NOT NULL);
        INSERT INTO "Almacen" VALUES (1, 'a', 9), (2, 'a', 9), (3, 'b', 9);
        CREATE TABLE "Almacén Ñ" (LIKE "Almacen" INCLUDING ALL);
        INSERT INTO "Almacén Ñ" SELECT * FROM "Almacen";
        GRANT SELECT ON readings, "Almacen" TO automations_reader;
        SELECT magic_automations.watch_table('readings', 'tenant'),
               magic_automations.watch_table('"Almacen"', 'dueño'),
               magic_automations.watch_table('"Almacén Ñ"', 'dueño');
        "#,
    )
    .await;
    let recent = Aggregation::count("readings_by_customer")
        .within(Window::Days(10))
        .by("day");
    let read = when("recent > 0").fact(CalculatedFact::new("recent", recent.into()));
    let read = shop.rule(read).await;
    assert_eq!(shop.noted(read).await, [0; 0]);
    shop.sql("UPDATE readings SET day = '2026-12-01' WHERE customer_id = 3")
        .await;
    assert_eq!(shop.sweep(read).await, [3]);
    assert!(shop.is_noted(read).await);

    let low = shop.rule(of("Almacen", "stock < 5")).await;
    assert_eq!(shop.noted(low).await, [0; 0]);
    shop.sql(r#"UPDATE "Almacen" SET stock = 1 WHERE id = 2"#)
        .await;
    assert_eq!(shop.sweep(low).await, [2]);
    assert!(shop.is_noted(low).await);

    // Watched as if a place of the rule read it.
    shop.sql(&format!(
        r#"WITH link AS (
               INSERT INTO magic_automations.links (source, columns, compared)
               VALUES ('public."Almacén Ñ"', '{{id}}', '{{stock}}') RETURNING id
           )
           INSERT INTO magic_automations.watching (rule_id, node, link_id, owner, compared)
           SELECT {low}, 99, id, 'a', '{{stock}}' FROM link"#
    ))
    .await;
    shop.sql(r#"UPDATE "Almacén Ñ" SET stock = 1"#).await;
    assert_eq!(
        shop.notes().await,
        [note("\"Almacén Ñ\"", "1"), note("\"Almacén Ñ\"", "2")]
    );
}

// Writers beside a sweep.

/// What is committed last is not skipped, though others that began after it
/// were read before; and a sweep waits for no writer.
#[sqlx::test(migrations = false)]
async fn a_change_committed_late_fires_once(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    let mut late = shop.pool.begin().await.unwrap();
    sqlx::query("UPDATE customers SET balance = 60 WHERE id = 7")
        .execute(&mut *late)
        .await
        .unwrap();
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 8")
        .await;
    let swept = tokio::time::timeout(Duration::from_secs(20), shop.sweep(rule));
    assert_eq!(swept.await.expect("it waits for no writer"), [8]);
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    late.commit().await.unwrap();
    assert_eq!(shop.sweep(rule).await, [7]);
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    assert!(shop.is_noted(rule).await);
}

/// A writer that began before the rule was watched wrote no note of what it
/// changed: the rule reads every row until it ended.
#[sqlx::test(migrations = false)]
async fn a_rule_counts_on_the_notes_only_once_older_writers_ended(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let mut old = shop.pool.begin().await.unwrap();
    sqlx::query("UPDATE customers SET balance = 60 WHERE id = 5")
        .execute(&mut *old)
        .await
        .unwrap();
    let rule = shop.rule(when("balance > 50")).await;
    for _ in 0..3 {
        assert_eq!(shop.sweep(rule).await, [0; 0]);
        assert!(!shop.is_noted(rule).await);
    }
    old.commit().await.unwrap();
    assert_eq!(shop.sweep(rule).await, [5]);
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

/// A writer that began while the watch was being written, and wrote before it
/// was there to be seen, is one of those older ones, though its transaction
/// is later than the watch's own.
#[sqlx::test(migrations = false)]
async fn a_writer_that_began_while_a_rule_was_being_watched_is_not_missed(pool: PgPool) {
    let shop = Shop::of(pool).await;
    // What one watches by is there already, for the other to wait for.
    let first = shop.rule(when("balance > 70")).await;
    shop.noted(first).await;
    shop.engine.deactivate(first).await.unwrap();
    let links = "SELECT count(*) FROM magic_automations.links";
    assert_eq!(shop.count(links).await, 1);
    let rule = shop.rule(when("balance > 50")).await;
    let mut held = shop.pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM magic_automations.links FOR UPDATE")
        .execute(&mut *held)
        .await
        .unwrap();

    let (fires, late) = tokio::join!(shop.sweep(rule), async {
        shop.blocked().await;
        let mut late = shop.pool.begin().await.unwrap();
        sqlx::query("UPDATE customers SET balance = 60 WHERE id = 5")
            .execute(&mut *late)
            .await
            .unwrap();
        held.commit().await.unwrap();
        late
    });
    assert_eq!(fires, [0; 0]);
    assert!(shop.is_watched(rule).await);
    for _ in 0..2 {
        assert!(!shop.is_noted(rule).await);
        assert_eq!(shop.sweep(rule).await, [0; 0]);
    }
    late.commit().await.unwrap();
    assert_eq!(shop.notes().await, [], "it did not see that it is watched");
    assert_eq!(shop.sweep(rule).await, [5]);
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

/// What is noted again while a sweep follows it is not taken away with what
/// the sweep read: it is followed once more by the next.
#[sqlx::test(migrations = false)]
async fn a_change_noted_while_another_of_its_row_is_followed_is_kept(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("region.name == 'West'")).await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    shop.sql("UPDATE regions SET name = 'Wes' WHERE id = 9")
        .await;
    let reads = &shop.session.reads;
    reads.store(0, Ordering::SeqCst);
    let gate = shop.session.gate.lock().await;
    let (fires, ()) = tokio::join!(shop.sweep(rule), async {
        // It read what waits, and is about to find the customers there.
        for _ in 0..200 {
            if reads.load(Ordering::SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        shop.sql("UPDATE regions SET name = 'West' WHERE id = 9")
            .await;
        shop.tell().await;
        assert_eq!(shop.engine.backlog().await.unwrap(), 0);
        drop(gate);
    });
    assert_eq!(fires, [2, 6, 10]);
    let waiting = "SELECT count(*) FROM magic_automations.spread";
    assert_eq!(shop.count(waiting).await, 1, "the second change of it");
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    assert_eq!(shop.count(waiting).await, 0);
    assert!(shop.is_noted(rule).await);
}

/// One that reads as of a moment before the rule was watched cannot see that
/// it is: it says so, and the rule reads every row.
#[sqlx::test(migrations = false)]
async fn a_writer_of_an_older_snapshot_is_not_missed(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let mut old = shop.pool.begin().await.unwrap();
    for sql in [
        "SET TRANSACTION ISOLATION LEVEL REPEATABLE READ",
        "SELECT count(*) FROM customers",
    ] {
        sqlx::query(sql).execute(&mut *old).await.unwrap();
    }
    let rule = shop.rule(when("balance > 50")).await;
    assert_eq!(shop.noted(rule).await, [0; 0], "it has written nothing yet");
    sqlx::query("UPDATE customers SET balance = 60 WHERE id = 5")
        .execute(&mut *old)
        .await
        .unwrap();
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    old.commit().await.unwrap();
    assert_eq!(shop.sweep(rule).await, [5]);
    shop.tell().await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

/// The application's write waits for nothing the engine holds.
#[sqlx::test(migrations = false)]
async fn a_write_does_not_wait_for_the_engine(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    // Every row the engine may hold while it edits, watches, moves the
    // notes or settles a page.
    let mut engine = shop.pool.begin().await.unwrap();
    for table in ["rules", "links", "watching", "spread", "due", "holding"] {
        let held = format!("SELECT 1 FROM magic_automations.{table} FOR UPDATE");
        sqlx::query(&held).execute(&mut *engine).await.unwrap();
    }
    sqlx::query("DELETE FROM magic_automations.pending")
        .execute(&mut *engine)
        .await
        .unwrap();
    sqlx::query("UPDATE magic_automations.engine SET beat_at = now()")
        .execute(&mut *engine)
        .await
        .unwrap();
    shop.sql(
        "BEGIN; SET LOCAL lock_timeout = '2s';
         UPDATE customers SET balance = 60 WHERE id = 3; COMMIT",
    )
    .await;
    engine.commit().await.unwrap();
    assert_eq!(shop.sweep(rule).await, [3]);
}

// What enters a state.

/// Each tick fires for its most; the rest are owed, and one that leaves the
/// state before its turn is let go.
#[sqlx::test(migrations = false)]
async fn the_rows_past_the_most_per_run_are_owed(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let limited = when("balance > 50").guards(Guards::default().max_per_run(1));
    let rule = shop.rule(limited).await;
    shop.noted(rule).await;
    shop.sql("UPDATE customers SET balance = 60 WHERE id IN (3, 4, 5, 6)")
        .await;
    assert_eq!(shop.sweep(rule).await, [3]);
    shop.sql("UPDATE customers SET balance = 0 WHERE id = 4")
        .await;
    assert_eq!(shop.sweep(rule).await, [5]);
    assert_eq!(shop.sweep(rule).await, [6]);
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    assert_eq!(shop.held(rule).await, held(&[3, 5, 6]));
    assert!(shop.is_noted(rule).await);
}

/// A rule set off by an event and one by a sweep, over one table, fire once
/// each for one change.
#[sqlx::test(migrations = false)]
async fn an_event_and_a_sweep_over_one_table_fire_once_each(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let swept = shop.rule(when("balance > 50")).await;
    shop.noted(swept).await;
    shop.rule(when_told("balance > 50")).await;
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 3")
        .await;
    let event = Event::new("a", "e1", "customer.owes.v1", json!({"id": 3}));
    let runs = shop.engine.handle(&event).await.unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(fired(&shop.engine.log(runs[0]).await.unwrap()), [3]);
    assert_eq!(shop.sweep(swept).await, [3]);
    assert_eq!(shop.sweep(swept).await, [0; 0]);
}

/// Time alone has a row enter a state: a date that comes, a purchase that
/// falls out of a window.
#[sqlx::test(migrations = false)]
async fn a_row_enters_a_state_when_its_date_comes(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql("UPDATE customers SET due_at = '2026-12-04 10:00Z', balance = 5 WHERE id = 3")
        .await;
    let due = shop.rule(when("due_at < now && balance > 0")).await;
    let idle = shop.rule(when("orders_30d == 0")).await;
    assert_eq!(shop.noted(due).await, [0; 0]);
    assert_eq!(shop.noted(idle).await, [0; 0]);

    shop.set((4, 9, 58));
    assert_eq!(shop.sweep(due).await, [0; 0]);
    assert_eq!(shop.sweep(due).await, [0; 0], "on the dot, it is not past");
    assert_eq!(shop.sweep(due).await, [3]);
    assert_eq!(shop.sweep(due).await, [0; 0]);

    // The thirty days before the 25th of December begin on the 25th of
    // November, when each of them bought.
    shop.set((25, 23, 57));
    assert_eq!(shop.sweep(idle).await, [0; 0]);
    shop.sql("UPDATE orders SET placed_at = '2026-12-20Z' WHERE customer_id = 2")
        .await;
    shop.advance(Duration::from_secs(60 * 60));
    let all: Vec<i64> = (1..=12).filter(|id| *id != 2).collect();
    assert_eq!(shop.sweep(idle).await, all);
    assert!(shop.is_noted(due).await && shop.is_noted(idle).await);
}

/// What customers did, and when: as a moment, by a clock on the wall, and the
/// day alone.
const VISITS: &str = "
CREATE TABLE visits (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    tenant      text NOT NULL DEFAULT 'a',
    customer_id bigint NOT NULL REFERENCES customers (id),
    made_at     timestamptz NOT NULL,
    wall        timestamp NOT NULL,
    day         date NOT NULL
);
CREATE INDEX ON visits (customer_id);
GRANT SELECT ON visits TO automations_reader;
SELECT magic_automations.watch_table('visits', 'tenant');";

/// Whom a window of each kind holds, by each kind of time, in `zone`, about
/// the moment `change` its clock changes at: a rule told when to read each
/// row again has in its state, half an hour after half an hour, those that
/// one which reads every row does. Each customer came about then, the last a
/// day later, and every other one a week after too, so that most come in and
/// leave twice.
async fn windows(pool: PgPool, zone: &str, change: DateTime<Utc>) {
    /// The minutes from the change each customer came at.
    const CAME: [i64; 12] = [-1500, -1440, -91, -60, -31, -1, 0, 1, 30, 59, 61, 1500];
    /// The days after it on which some window lets somebody in, or out.
    const DAYS: [i64; 8] = [0, 1, 2, 7, 8, 9, 30, 31];
    const WINDOWS: [Option<Window>; 5] = [
        None,
        Some(Window::Hours(2)),
        Some(Window::Days(1)),
        Some(Window::Days(30)),
        Some(Window::SameWeekday(2)),
    ];
    let shop = Shop::with(pool, VISITS).await;
    let offset = zone.starts_with(['+', '-']);
    // PostgreSQL reads the text of an offset the other way round.
    let local = match offset {
        true => format!("interval '{zone}'"),
        false => format!("'{zone}'"),
    };
    for (customer, minutes) in (1_i64..).zip(CAME) {
        let first = (change + Days::minutes(minutes)).to_rfc3339();
        shop.sql(&format!(
            "INSERT INTO visits (customer_id, made_at, wall, day)
             SELECT {customer}, v, v AT TIME ZONE {local}, (v AT TIME ZONE {local})::date
               FROM generate_series(0, {customer} % 2) AS w (n),
                    LATERAL (SELECT timestamptz '{first}' + w.n * interval '168 hours') AS t (v)"
        ))
        .await;
    }
    let recent = |column: &str, window: Option<Window>| {
        let visits = Aggregation::count("visits_by_customer").by(column);
        let visits = match window {
            Some(window) => visits.within(window),
            None => visits,
        };
        when("recent > 0")
            .time_zone(zone)
            .fact(CalculatedFact::new("recent", visits.into()))
    };

    *shop.clock.lock().unwrap() = (change - Days::days(6)).into();
    let whole = shop.builder(shop.facts().await);
    let whole = whole.review_every(Duration::ZERO).build();
    let columns: &[&str] = match offset {
        true => &["made_at", "day", "wall"],
        false => &["made_at", "day"],
    };
    let mut pairs = Vec::new();
    for column in columns {
        for window in WINDOWS {
            let definition = recent(column, window);
            let told = shop.rule(definition.clone()).await;
            shop.noted(told).await;
            let read_whole = shop.rule(definition).await;
            let name = window.map_or("no window".to_owned(), |w| w.to_string());
            // By the day and with no window nobody leaves, and those of one
            // day come in together: here they came on two days at least.
            let least = match *column == "day" && window.is_none() {
                true => 2,
                false => 3,
            };
            pairs.push((format!("{column}, {name}"), least, read_whole, told));
        }
    }
    let mut changes = vec![0; pairs.len()];
    let mut before = vec![BTreeSet::new(); pairs.len()];
    for day in DAYS {
        for half in -4..=4 {
            let now = change + Days::days(day) + Days::minutes(30 * half);
            *shop.clock.lock().unwrap() = now.into();
            for (i, (name, _, read_whole, told)) in pairs.iter().enumerate() {
                let fires = fired(&swept(&whole, *read_whole).await);
                let fires_too = fired(&swept(&shop.engine, *told).await);
                assert_eq!(fires, fires_too, "{zone}, {name}, at {now}");
                let holds = shop.held(*read_whole).await;
                assert_eq!(holds, shop.held(*told).await, "{zone}, {name}, at {now}");
                changes[i] += usize::from(holds != before[i]);
                before[i] = holds;
            }
        }
    }
    for ((name, least, _, told), changes) in pairs.iter().zip(changes) {
        assert!(changes >= *least, "{zone}, {name}: {changes}");
        assert!(shop.is_noted(*told).await, "{zone}, {name}");
    }

    // A clock on the wall that goes back says no moment: nobody can tell when
    // a row leaves, and every one is read.
    if !offset {
        for window in [None, Some(Window::Hours(2)), Some(Window::Days(1))] {
            let rule = shop.rule(recent("wall", window)).await;
            for _ in 0..3 {
                shop.sweep(rule).await;
            }
            assert!(!shop.is_watched(rule).await, "{zone}, {window:?}");
        }
    }
}

/// A moment of 2026, in UTC.
fn moment(month: u32, day: u32, hour: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, month, day, hour, 0, 0).unwrap()
}

/// At midnight, where the clock changes no more.
#[sqlx::test(migrations = false)]
async fn a_window_lets_rows_out_in_time_in_mexico_city(pool: PgPool) {
    windows(pool, "America/Mexico_City", moment(11, 1, 6)).await;
}

/// At midnight, by an offset.
#[sqlx::test(migrations = false)]
async fn a_window_lets_rows_out_in_time_by_an_offset(pool: PgPool) {
    windows(pool, "-06:00", moment(11, 1, 6)).await;
}

/// Two in the morning is one again.
#[sqlx::test(migrations = false)]
async fn a_window_lets_rows_out_in_time_in_new_york(pool: PgPool) {
    windows(pool, "America/New_York", moment(11, 1, 6)).await;
}

/// One in the morning is midnight again.
#[sqlx::test(migrations = false)]
async fn a_window_lets_rows_out_in_time_in_havana(pool: PgPool) {
    windows(pool, "America/Havana", moment(11, 1, 5)).await;
}

/// Midnight is one in the morning: the day has none.
#[sqlx::test(migrations = false)]
async fn a_window_lets_rows_out_in_time_in_havana_in_march(pool: PgPool) {
    windows(pool, "America/Havana", moment(3, 8, 5)).await;
}

/// One in the morning is midnight again, close to UTC.
#[sqlx::test(migrations = false)]
async fn a_window_lets_rows_out_in_time_in_the_azores(pool: PgPool) {
    windows(pool, "Atlantic/Azores", moment(10, 25, 1)).await;
}

/// Two in the morning is half past one, of the same day.
#[sqlx::test(migrations = false)]
async fn a_window_lets_rows_out_in_time_in_lord_howe(pool: PgPool) {
    windows(pool, "Australia/Lord_Howe", moment(4, 4, 15)).await;
}

/// A row of a view that is a security barrier, whose key is of two columns,
/// one a moment: its own change, one of its parent, and one that hides it.
#[sqlx::test(migrations = false)]
async fn a_row_of_a_view_is_found_by_a_key_with_a_moment(pool: PgPool) {
    let mut shop = Shop::with(
        pool,
        "CREATE TABLE calls (
             id          bigint NOT NULL,
             made_at     timestamptz NOT NULL,
             tenant      text NOT NULL DEFAULT 'a',
             customer_id bigint NOT NULL REFERENCES customers (id),
             minutes     int NOT NULL,
             answered    boolean NOT NULL DEFAULT true,
             PRIMARY KEY (id, made_at)
         );
         CREATE INDEX ON calls (customer_id);
         INSERT INTO calls (id, made_at, customer_id, minutes)
         SELECT c, '2026-11-30 10:20:30.123456Z', c, 1 FROM generate_series(1, 12) c;
         CREATE VIEW answered_calls WITH (security_barrier) AS
             SELECT id, made_at, customer_id, minutes FROM calls
              WHERE answered AND tenant = current_setting('app.tenant', true);
         GRANT SELECT ON answered_calls TO automations_reader;
         SELECT magic_automations.watch_table('calls', 'tenant');",
    )
    .await;
    let calls = View::new("answered_calls")
        .primary_key(&["id", "made_at"])
        .references(&["customer_id"], "customers", &["id"])
        .over("public", "calls", &[]);
    shop.views.push(calls);
    shop.again().await;
    let long = of("answered_calls", "minutes > 50 || customer.balance > 50");
    let rule = shop.rule(long).await;
    let talked = Aggregation::sum("answered_calls_by_customer", "minutes");
    let talks = when("talked > 50").fact(CalculatedFact::new("talked", talked.into()));
    let talks = shop.rule(talks).await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    assert_eq!(shop.noted(talks).await, [0; 0]);

    for sql in [
        "UPDATE calls SET minutes = 60 WHERE id = 3",
        "UPDATE customers SET balance = 60 WHERE id = 4",
        "UPDATE calls SET answered = false WHERE id = 3",
        "UPDATE calls SET answered = true WHERE id = 3",
    ] {
        shop.sql(sql).await;
        shop.advance(Duration::from_secs(60));
        swept(&shop.engine, rule).await;
        swept(&shop.engine, talks).await;
    }
    let call = |id: i64| format!("[{id},\"2026-11-30T10:20:30.123456Z\"]");
    assert_eq!(shop.acted(rule).await, [call(3), call(4), call(3)]);
    assert_eq!(shop.held(rule).await, BTreeSet::from([call(3), call(4)]));
    assert_eq!(shop.acted(talks).await, ["[3]", "[3]"]);
    assert!(shop.is_noted(rule).await && shop.is_noted(talks).await);
}

/// A change of a row another is joined to is one of that other: its parent,
/// that one's parent, and a row of its list that goes to another.
#[sqlx::test(migrations = false)]
async fn a_row_enters_a_state_by_what_it_is_related_to(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let west = shop.rule(when("region.parent.name == 'West'")).await;
    let east = shop.rule(when("region.parent.parent.name == 'East'")).await;
    let owes = shop.rule(when("open_total > 100")).await;
    for rule in [west, east, owes] {
        assert_eq!(shop.noted(rule).await, [0; 0]);
    }
    shop.sql("UPDATE regions SET name = 'West' WHERE id = 3")
        .await;
    assert_eq!(shop.sweep(west).await, [4, 8, 12]);
    shop.sql("UPDATE regions SET parent_id = 3 WHERE id = 8")
        .await;
    assert_eq!(shop.sweep(west).await, [1, 5, 9], "a region moved there");
    shop.sql("UPDATE regions SET name = 'East' WHERE id = 1")
        .await;
    assert_eq!(shop.sweep(east).await, [1, 4, 5, 8, 9, 12]);

    shop.sql("INSERT INTO orders VALUES (50, 'a', 1, 'open', 200, '2026-12-01Z')")
        .await;
    assert_eq!(shop.sweep(owes).await, [1]);
    shop.sql("UPDATE orders SET customer_id = 2 WHERE id = 50")
        .await;
    assert_eq!(shop.sweep(owes).await, [2]);
    assert_eq!(shop.held(owes).await, held(&[2]), "and left the first");
    shop.sql("DELETE FROM orders WHERE id = 50").await;
    assert_eq!(shop.sweep(owes).await, [0; 0]);
    assert_eq!(shop.held(owes).await, held(&[]));
    for rule in [west, east, owes] {
        assert!(shop.is_noted(rule).await);
    }
}

// What a rule may see.

/// A row hidden by a column only its policy reads leaves the state, and
/// enters it again when it is seen again: itself, its parent, or given to
/// another tenant.
#[sqlx::test(migrations = false)]
async fn a_row_that_is_hidden_leaves_the_state(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 3")
        .await;
    let owes = shop.rule(when("balance > 50")).await;
    let there = shop.rule(when("region.name == 'R9'")).await;
    assert_eq!(shop.noted(owes).await, [3]);
    assert_eq!(shop.noted(there).await, [2, 6, 10]);
    for (hide, show) in [
        ("archived_at = now()", "archived_at = NULL"),
        ("tenant = 'b'", "tenant = 'a'"),
    ] {
        for (rule, table, id, rows) in [
            (owes, "customers", 3, &[3_i64][..]),
            (there, "regions", 9, &[2_i64, 6, 10][..]),
        ] {
            let set = |to: &str| format!("UPDATE {table} SET {to} WHERE id = {id}");
            shop.sql(&set(hide)).await;
            assert_eq!(shop.sweep(rule).await, [0; 0], "{hide}");
            assert_eq!(shop.held(rule).await, held(&[]), "{hide}");
            shop.sql(&set(show)).await;
            assert_eq!(shop.sweep(rule).await, rows, "{show}");
        }
    }
    assert!(shop.is_noted(owes).await && shop.is_noted(there).await);
}

/// Who a rule reads as changes, which no row says: the application does, and
/// the rule reads every row as its new agent.
#[sqlx::test(migrations = false)]
async fn a_rule_reads_every_row_again_when_told_to(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql(
        "UPDATE customers SET agent = 'bob' WHERE id % 2 = 0;
         UPDATE customers SET balance = 60 WHERE id IN (2, 3)",
    )
    .await;
    *shop.session.agent.lock().unwrap() = "ann".into();
    let rule = shop.rule(when("balance > 50")).await;
    assert_eq!(shop.noted(rule).await, [3]);

    for (agent, sees) in [("bob", [2]), ("ann", [3])] {
        let mut tx = shop.pool.begin().await.unwrap();
        *shop.session.agent.lock().unwrap() = agent.into();
        shop.engine.recheck_in(&mut tx, "b").await.unwrap();
        shop.engine.recheck_in(&mut tx, "a").await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(shop.sweep(rule).await, sees);
        assert_eq!(shop.held(rule).await, held(&sees));
        assert_eq!(shop.noted(rule).await, [0; 0]);
    }

    // A customer given to another agent is a change of its own.
    shop.sql("UPDATE customers SET agent = 'ann' WHERE id = 2")
        .await;
    assert_eq!(shop.sweep(rule).await, [2]);
    assert!(shop.is_noted(rule).await);
}

/// A table that decides what rules see says by itself that it changed, and
/// only of the columns it was told count.
#[sqlx::test(migrations = false)]
async fn a_table_of_permissions_has_its_owners_rules_read_again(pool: PgPool) {
    let mut shop = Shop::with(
        pool,
        "CREATE TABLE members (tenant text, agent text, seen_at timestamptz, trusted boolean NOT NULL);
         INSERT INTO members VALUES ('a', 'ann', NULL, false), ('b', 'bob', NULL, false);
         CREATE FUNCTION is_trusted(text, text) RETURNS boolean LANGUAGE sql STABLE SECURITY DEFINER AS
             'SELECT EXISTS (SELECT FROM public.members WHERE tenant = $1 AND agent = $2 AND trusted)';
         CREATE POLICY trusted ON customers AS RESTRICTIVE TO automations_reader
             USING (is_trusted(tenant, agent));
         CREATE TRIGGER told AFTER UPDATE ON members
             REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows
             FOR EACH STATEMENT EXECUTE FUNCTION magic_automations.note_recheck('tenant', 'trusted');
         UPDATE customers SET balance = 60 WHERE id = 3;",
    )
    .await;
    let rule = shop.rule(when("balance > 50")).await;
    for _ in 0..3 {
        assert_eq!(shop.sweep(rule).await, [0; 0]);
    }
    assert!(
        !shop.is_watched(rule).await,
        "its policy asks a function nobody tells of"
    );

    shop.announced.push("public.is_trusted");
    shop.again().await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    shop.sql("UPDATE members SET seen_at = now()").await;
    shop.sql("UPDATE members SET trusted = true WHERE tenant = 'b'")
        .await;
    assert_eq!(shop.notes().await, [], "no rule of b is swept");
    shop.sql("UPDATE members SET trusted = true").await;
    assert_eq!(shop.sweep(rule).await, [3]);
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

// When every row is read all the same.

/// What was not noted is found by the walk a rule is asked for every so
/// often.
#[sqlx::test(migrations = false)]
async fn a_rule_is_reviewed_every_so_often(pool: PgPool) {
    let mut shop = Shop::of(pool).await;
    let often = Duration::from_secs(6 * 60 * 60);
    let reviewed = shop.builder(shop.facts().await).review_every(often);
    shop.engine = reviewed.build();
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    shop.unnoted("UPDATE customers SET balance = 60 WHERE id = 3")
        .await;
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    shop.advance(often);
    assert_eq!(shop.sweep(rule).await, [3]);
}

/// A fact the application computes is told of by the revision of its code:
/// with none, its rules read every row; with another, they do once.
#[sqlx::test(migrations = false)]
async fn a_fact_of_the_applications_code_is_read_anew_when_its_revision_is(pool: PgPool) {
    let mut shop = Shop::of(pool).await;
    shop.sql("UPDATE customers SET balance = 30 WHERE id = 4")
        .await;
    let (none, first) = (shop.owing(50).await, shop.owing(50).await);
    let second = shop.owing(20).await;
    shop.engine = none.build();
    let rule = shop.rule(when("owes_much")).await;
    for _ in 0..3 {
        assert_eq!(shop.sweep(rule).await, [0; 0]);
    }
    assert!(!shop.is_watched(rule).await);

    shop.engine = first.revision("1").build();
    assert_eq!(shop.noted(rule).await, [0; 0]);
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 3")
        .await;
    assert_eq!(shop.sweep(rule).await, [3]);
    shop.engine = second.revision("2").build();
    assert_eq!(shop.sweep(rule).await, [4]);
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

impl Shop {
    /// An engine whose code says who owes much: more than `least`.
    async fn owing(&self, least: i64) -> engine::Builder {
        let mut facts = self.facts().await;
        let much = move |args: &[Value]| match args[0] {
            Value::Int(balance) => Value::Bool(balance > least),
            _ => Value::Null,
        };
        facts
            .register_fact(
                "customers",
                "owes_much",
                ValueType::Bool,
                &["balance"],
                much,
            )
            .unwrap();
        self.builder(facts)
    }
}

/// A shared fact defined anew changes which rows a rule holds of, and no
/// row.
#[sqlx::test(migrations = false)]
async fn a_shared_fact_defined_anew_has_every_row_read(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql("UPDATE customers SET balance = 500 WHERE id = 6")
        .await;
    let worth = |formula: Formula| vec![SharedFact::new("customers", "worth", formula)];
    let bought = Aggregation::sum("orders_by_customer", "total");
    *shop.shared.0.lock().unwrap() = worth(bought.into());
    let rule = shop.rule(when("worth > 100")).await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    *shop.shared.0.lock().unwrap() = worth(Formula::field("balance"));
    assert_eq!(shop.sweep(rule).await, [6]);
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

/// A rule with more changes waiting than are worth following reads every
/// row, once.
#[sqlx::test(migrations = false)]
async fn a_rule_with_too_much_to_follow_reads_every_row(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    sqlx::query(
        "INSERT INTO magic_automations.spread (rule_id, place, link) \
         SELECT w.rule_id, w.id, ARRAY[(1000000 + n)::text] \
           FROM magic_automations.watching w, generate_series(1, 50001) n \
          WHERE w.rule_id = $1",
    )
    .bind(rule.0)
    .execute(&shop.pool)
    .await
    .unwrap();
    // Which only a read of every row finds.
    shop.unnoted("UPDATE customers SET balance = 60 WHERE id = 3")
        .await;
    assert_eq!(shop.sweep(rule).await, [3]);
    assert_eq!(shop.noted(rule).await, [0; 0]);
    let waiting = "SELECT count(*) FROM magic_automations.spread";
    assert_eq!(shop.count(waiting).await, 0);
}

/// Notes of more changes than are worth following are not all kept for their
/// rule, though it runs no more: they are counted as they are moved, each time
/// as many were as may wait, and past that it is to be read whole.
#[sqlx::test(migrations = false)]
async fn what_waits_for_a_halted_rule_does_not_grow_without_end(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    shop.engine.halt(rule).await.unwrap();
    sqlx::query(
        "INSERT INTO magic_automations.pending (owner, source, link_id, link) \
         SELECT 'a', k.source, k.id, ARRAY[(1000000 + n)::text] \
           FROM magic_automations.watching w \
           JOIN magic_automations.links k ON k.id = w.link_id, \
                generate_series(1, 200000) n \
          WHERE w.rule_id = $1",
    )
    .bind(rule.0)
    .execute(&shop.pool)
    .await
    .unwrap();
    shop.tell().await;
    assert_eq!(shop.engine.backlog().await.unwrap(), 0);
    let whole = "SELECT count(*) FROM magic_automations.spread WHERE place = 0";
    assert_eq!(shop.count(whole).await, 1);
    let waiting = "SELECT count(*) FROM magic_automations.spread";
    let kept = shop.count(waiting).await;
    assert!(kept < 110_000, "{kept} of 200000");

    // Which only a read of every row finds.
    shop.unnoted("UPDATE customers SET balance = 60 WHERE id = 3")
        .await;
    shop.engine.resume(rule).await.unwrap();
    assert_eq!(shop.sweep(rule).await, [3]);
    assert_eq!(shop.noted(rule).await, [0; 0]);
    assert_eq!(shop.count(waiting).await, 0);
}

/// Rows that cannot be read keep no other from firing, nor their rule from
/// counting on what is noted; and each is read again at its date.
#[sqlx::test(migrations = false)]
async fn a_row_that_cannot_be_read_is_tried_again_by_itself(pool: PgPool) {
    let shop = Shop::broken(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.advance(Duration::from_secs(60));
    let log = swept(&shop.engine, rule).await;
    assert_eq!(fired(&log), [12]);
    let (first, second) = ([Value::Int(1)], [Value::Int(2)]);
    assert_eq!(unread(&log), [Some(&first[..]), Some(&second[..])]);
    assert_eq!(shop.noted(rule).await, [0; 0]);

    shop.sql("UPDATE customers SET balance = 60 WHERE id = 7")
        .await;
    assert_eq!(shop.sweep(rule).await, [7]);
    shop.sql("DELETE FROM broken").await;
    shop.advance(Duration::from_secs(2 * 60 * 60));
    assert_eq!(shop.sweep(rule).await, [2]);
    assert!(shop.is_noted(rule).await);
}

/// A row that took too long is read again by itself too. Its key is not in
/// the log of a rule that never fired for it: it may be one it does not see.
#[sqlx::test(migrations = false)]
async fn a_row_that_takes_too_long_is_logged_with_no_key(pool: PgPool) {
    let shop = Shop::broken(pool).await;
    shop.sql(TOO_LONG).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.advance(Duration::from_secs(60));
    let log = swept(&shop.engine, rule).await;
    assert_eq!(fired(&log), [12]);
    assert_eq!(unread(&log), [None, None]);

    shop.sql("DELETE FROM broken").await;
    shop.advance(Duration::from_secs(2 * 60 * 60));
    assert_eq!(shop.sweep(rule).await, [2]);
}

/// Nor is that of one held for a baseline that could not read it: the rule
/// was never seen to read it either.
#[sqlx::test(migrations = false)]
async fn a_row_a_baseline_could_not_read_is_logged_with_no_key(pool: PgPool) {
    let shop = Shop::broken(pool).await;
    shop.sql(TOO_LONG).await;
    let (rule, rows) = shop.recorded(when("balance > 50")).await;
    assert_eq!(rows, 3);
    assert_eq!(shop.held(rule).await, held(&[1, 2, 12]));

    shop.sql("UPDATE customers SET balance = 60 WHERE id = 7")
        .await;
    shop.advance(Duration::from_secs(2 * 60 * 60));
    let log = swept(&shop.engine, rule).await;
    assert_eq!(fired(&log), [7]);
    assert_eq!(unread(&log), [None, None]);
}

/// Of the rows an event names, one a value of which cannot be computed with
/// is logged, by its key, and keeps none of the others from being decided:
/// the event is done with.
#[sqlx::test(migrations = false)]
async fn an_event_goes_on_past_a_row_that_cannot_be_read(pool: PgPool) {
    let shop = Shop::broken(pool).await;
    let rule = shop.rule(when_told("balance > 50")).await;
    let event = Event::new("a", "e1", "customer.owes.v1", json!({"id": [2, 3, 12]}));
    let runs = shop.engine.handle(&event).await.unwrap();
    let log = shop.engine.log(runs[0]).await.unwrap();
    assert_eq!(fired(&log), [12]);
    assert_eq!(unread(&log), [Some(&[Value::Int(2)][..])]);
    assert_eq!(shop.acted(rule).await, ["[12]"]);
}

/// An event is handed again while a row it names takes too long to read:
/// those read are decided, once, and the other as soon as it can be.
#[sqlx::test(migrations = false)]
async fn an_event_is_handed_again_for_a_row_that_takes_too_long(pool: PgPool) {
    let shop = Shop::broken(pool).await;
    shop.sql(TOO_LONG).await;
    let rule = shop.rule(when_told("balance > 50")).await;
    let event = Event::new("a", "e1", "customer.owes.v1", json!({"id": [2, 12]}));
    for _ in 0..3 {
        assert!(shop.engine.handle(&event).await.is_err());
        assert_eq!(shop.acted(rule).await, ["[12]"]);
    }
    shop.sql("DELETE FROM broken").await;
    shop.engine.handle(&event).await.unwrap();
    assert_eq!(shop.acted(rule).await, ["[12]", "[2]"]);
}

/// Handed for an hour, five times or more, it is given up, for those after
/// it: its run says so, and decides the rows it could read all the same. One
/// handed as often in less time is not, nor is another event.
#[sqlx::test(migrations = false)]
async fn an_event_whose_row_always_takes_too_long_is_given_up(pool: PgPool) {
    let shop = Shop::broken(pool).await;
    shop.sql(TOO_LONG).await;
    let rule = shop.rule(when_told("balance > 50")).await;
    let event = |id: &str| Event::new("a", id, "customer.owes.v1", json!({"id": [2, 12]}));
    let (first, second) = (event("e1"), event("e2"));
    for time in 1..=12 {
        assert!(shop.engine.handle(&first).await.is_err(), "time {time}");
        shop.advance(Duration::from_secs(5 * 60));
    }
    shop.advance(Duration::from_secs(60));
    assert!(shop.engine.handle(&second).await.is_err());
    let runs = shop.engine.handle(&first).await.unwrap();
    let log = shop.engine.log(runs[0]).await.unwrap();
    let ended = log.last().map(|e| &e.entry);
    let Some(Entry::Finished { outcome, .. }) = ended else {
        panic!("{log:?}");
    };
    assert!(matches!(outcome, RunOutcome::Failed { .. }), "{outcome:?}");
    assert_eq!(unread(&log), [Some(&[Value::Int(2)][..])]);
    assert!(shop.engine.handle(&second).await.is_err());
    assert_eq!(shop.acted(rule).await, ["[12]", "[12]"], "once an event");
}

/// Has the customers of [`Shop::broken`] take too long to read instead: what
/// the database refuses a statement with that does.
const TOO_LONG: &str = "UPDATE broken SET code = '57014'";

impl Shop {
    /// The shop, two of whose customers cannot be read, 1 and 2; 2 and 12
    /// owe.
    async fn broken(pool: PgPool) -> Shop {
        let mut shop = Shop::with(
            pool,
            "CREATE TABLE broken (id bigint PRIMARY KEY, code text NOT NULL DEFAULT '22012');
             INSERT INTO broken VALUES (1), (2);
             -- Cheaper than any comparison, so that it is asked of every row
             -- and not only of those the condition holds of.
             CREATE FUNCTION readable(p_id bigint) RETURNS boolean
             LANGUAGE plpgsql STABLE SECURITY DEFINER COST 0.1 AS $$
             DECLARE
                 v_code text := (SELECT code FROM public.broken WHERE id = p_id);
             BEGIN
                 IF v_code IS NOT NULL THEN
                     RAISE EXCEPTION 'row % cannot be read', p_id USING ERRCODE = v_code;
                 END IF;
                 RETURN true;
             END
             $$;
             CREATE POLICY readable ON customers AS RESTRICTIVE TO automations_reader
                 USING (readable(id));
             UPDATE customers SET balance = 60 WHERE id IN (2, 12);
             -- Known to be small, it is read whole for the key of any row.
             ANALYZE customers;",
        )
        .await;
        shop.announced.push("public.readable");
        shop.session.lists = true;
        shop.again().await;
        shop
    }
}

/// Two processes that sweep a rule at once fire for a change once.
#[sqlx::test(migrations = false)]
async fn two_engines_fire_for_a_change_once(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let other = shop.builder(shop.facts().await).build();
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    let mut all = Vec::new();
    for id in 1..=6 {
        let owes = format!("UPDATE customers SET balance = 60 WHERE id = {id}");
        shop.sql(&owes).await;
        shop.advance(Duration::from_secs(60));
        let (one, two) = tokio::join!(shop.engine.sweep(rule), other.sweep(rule));
        for (engine, run) in [(&shop.engine, one), (&other, two)] {
            match run {
                Ok(run) => all.extend(fired(&engine.log(run).await.unwrap())),
                Err(Error::Sweeping(_)) => {}
                Err(e) => panic!("{e}"),
            }
        }
    }
    all.extend(shop.sweep(rule).await);
    assert_eq!(all, [1, 2, 3, 4, 5, 6]);
}

/// Sweeps `rule` in a process of its own, which stops `after` so long,
/// wherever it is: its tasks end and its connections close. Whether the
/// sweep had ended.
async fn stopped(shop: &Shop, facts: Facts, rule: RuleId, after: Duration) -> bool {
    let options = (*shop.pool.connect_options()).clone();
    let (session, shared) = (shop.session.clone(), shop.shared.clone());
    let clock = Arc::clone(&shop.clock);
    let process = move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let pool = sqlx::postgres::PgPoolOptions::new()
                .max_connections(3)
                .connect_with(options)
                .await
                .unwrap();
            let engine = Engine::builder(pool, facts)
                .session(session)
                .shared_facts(shared)
                .clock(move || *clock.lock().unwrap())
                .build();
            let swept = tokio::time::timeout(after, engine.sweep(rule)).await;
            swept.map(Result::unwrap).is_ok()
        })
    };
    tokio::task::spawn_blocking(process).await.unwrap()
}

/// A process that stops wherever it may while it sweeps a rule loses no row
/// and has none fire twice: the next sweep does what it left. So when the
/// rule reads what was noted, and, `whole`, when it reads every row.
async fn stopped_anywhere(pool: PgPool, whole: bool) {
    let shop = Shop::of(pool).await;
    let facts = shop.facts().await;
    let rule = shop.rule(when("balance > 50")).await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    let (mut acted, mut cut) = (0, 0);
    for step in 0..1_000 {
        let after = Duration::from_micros(250 * step);
        shop.sql("UPDATE customers SET balance = 60 WHERE id IN (3, 7, 12)")
            .await;
        if whole {
            let mut conn = shop.pool.acquire().await.unwrap();
            shop.engine.recheck_in(&mut conn, "a").await.unwrap();
        }
        shop.advance(Duration::from_secs(60));
        let ended = stopped(&shop, facts.clone(), rule, after).await;
        // What it had asked of the database may still be done after it.
        let mut left = false;
        for _ in 0..100 {
            shop.sql(
                "UPDATE magic_automations.rules SET sweep_until = '-infinity' \
                  WHERE sweep_until IS NOT NULL",
            )
            .await;
            match shop.engine.sweep(rule).await {
                Ok(_) => left = true,
                Err(Error::Sweeping(_)) => {}
                Err(e) => panic!("stopped after {after:?}: {e}"),
            }
            if left {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(left, "stopped after {after:?}: nobody sweeps it");
        let mut fired = shop.acted(rule).await.split_off(acted);
        acted += fired.len();
        fired.sort();
        assert_eq!(fired, ["[12]", "[3]", "[7]"], "stopped after {after:?}");
        assert_eq!(shop.held(rule).await, held(&[3, 7, 12]), "{after:?}");

        shop.sql("UPDATE customers SET balance = 0 WHERE id IN (3, 7, 12)")
            .await;
        assert_eq!(shop.sweep(rule).await, [0; 0], "{after:?}");
        assert_eq!(shop.held(rule).await, held(&[]), "{after:?}");
        if ended {
            assert!(cut > 10, "it was stopped {cut} times only");
            return;
        }
        cut += 1;
    }
    panic!("a sweep never ended");
}

#[sqlx::test(migrations = false)]
async fn a_process_that_stops_as_it_reads_what_changed_loses_nothing(pool: PgPool) {
    stopped_anywhere(pool, false).await;
}

#[sqlx::test(migrations = false)]
async fn a_process_that_stops_as_it_reads_every_row_loses_nothing(pool: PgPool) {
    stopped_anywhere(pool, true).await;
}

/// Seventeen hundred customers more: some pages of them.
const CROWD: &str = "
INSERT INTO customers (id, region_id, name) SELECT c, 7, 'C' || c FROM generate_series(1001, 2700) c";

/// A run cut short leaves the next one what it had not read.
#[sqlx::test(migrations = false)]
async fn a_walk_goes_on_from_where_the_last_run_left_it(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql(CROWD).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    let (reads, fails) = (&shop.session.reads, &shop.session.fails);
    let recheck = || async {
        let mut conn = shop.pool.acquire().await.unwrap();
        shop.engine.recheck_in(&mut conn, "a").await.unwrap();
        reads.store(0, Ordering::SeqCst);
    };
    recheck().await;
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    let whole = reads.load(Ordering::SeqCst);
    assert_eq!(whole, 4, "1712 rows, five hundred at a time");

    shop.unnoted("UPDATE customers SET balance = 60 WHERE id IN (2000, 2700)")
        .await;
    recheck().await;
    fails.store(3, Ordering::SeqCst);
    shop.advance(Duration::from_secs(60));
    assert!(shop.engine.sweep(rule).await.is_err());
    assert!(!shop.is_noted(rule).await);
    fails.store(0, Ordering::SeqCst);
    reads.store(0, Ordering::SeqCst);
    assert_eq!(shop.sweep(rule).await, [2000, 2700]);
    assert_eq!(reads.load(Ordering::SeqCst), 3, "not the first page again");
    assert!(shop.is_noted(rule).await);
}

/// A rule that was told of what changes, and was asked to read every row, is
/// read whole at every tick from a release on: what waited for it is taken
/// away, or each walk of it would begin again at the first row.
#[sqlx::test(migrations = false)]
async fn a_rule_no_longer_told_of_what_changes_ends_its_walks(pool: PgPool) {
    let mut shop = Shop::of(pool).await;
    shop.sql(CROWD).await;
    let (told, whole) = (shop.owing(50).await, shop.owing(50).await);
    shop.engine = told.revision("1").build();
    let rule = shop.rule(when("owes_much")).await;
    assert_eq!(shop.noted(rule).await, [0; 0]);
    shop.unnoted("UPDATE customers SET balance = 60 WHERE id IN (2000, 2700)")
        .await;
    let mut conn = shop.pool.acquire().await.unwrap();
    shop.engine.recheck_in(&mut conn, "a").await.unwrap();
    drop(conn);
    shop.tell().await;
    let waiting = "SELECT count(*) FROM magic_automations.spread WHERE place = 0";
    assert_eq!(shop.count(waiting).await, 1);

    // With no revision, nobody says when its fact's code changes.
    shop.engine = whole.build();
    let (reads, fails) = (&shop.session.reads, &shop.session.fails);
    reads.store(0, Ordering::SeqCst);
    fails.store(3, Ordering::SeqCst);
    shop.advance(Duration::from_secs(60));
    assert!(shop.engine.sweep(rule).await.is_err());
    assert!(!shop.is_watched(rule).await);
    assert_eq!(shop.count(waiting).await, 0);

    // As a process that ended between the two would have left it.
    shop.sql(&format!(
        "INSERT INTO magic_automations.spread (rule_id, place, link) VALUES ({rule}, 0, '{{}}')"
    ))
    .await;
    fails.store(0, Ordering::SeqCst);
    reads.store(0, Ordering::SeqCst);
    assert_eq!(shop.sweep(rule).await, [2000, 2700]);
    assert_eq!(reads.load(Ordering::SeqCst), 3, "not the first page again");
    assert_eq!(shop.count(waiting).await, 0);
}

/// Tools of `a`, of `b` and of nobody, in turn; those of nobody every tenant
/// sees, and so does who lists the keys: `a` sees twelve hundred. A few of
/// each are worn, at both ends and about where a page ends.
const TOOLS: &str = "
CREATE TABLE tools (
    id     bigint PRIMARY KEY,
    tenant text,
    worn   int NOT NULL DEFAULT 0
);
CREATE INDEX ON tools (tenant, id);
ALTER TABLE tools ENABLE ROW LEVEL SECURITY;
CREATE POLICY seen ON tools TO automations_reader, automations_lister
    USING (tenant IS NULL OR tenant = current_setting('app.tenant', true));
GRANT SELECT ON tools TO automations_reader;
GRANT SELECT (id, tenant) ON tools TO automations_lister;
INSERT INTO tools (id, tenant) SELECT n, (ARRAY['a', NULL, 'b'])[1 + n % 3] FROM generate_series(1, 1800) n;
UPDATE tools SET worn = 60 WHERE id IN (1, 2, 3, 748, 749, 750, 751, 1500, 1501, 1798, 1799, 1800);
SELECT magic_automations.watch_table('tools', 'tenant');";

/// The rows of nobody are in the pages of an owner's keys listed apart, each
/// in its place among the owner's: a walk fires for them, a baseline records
/// them, and a change of one is told.
#[sqlx::test(migrations = false)]
async fn the_rows_of_nobody_are_listed_with_an_owners(pool: PgPool) {
    let mut shop = Shop::with(pool, TOOLS).await;
    shop.session.lists = true;
    shop.again().await;
    let worn = of("tools", "worn > 50");
    let rule = shop.rule(worn.clone()).await;
    let all = [1, 3, 748, 750, 751, 1500, 1501, 1798, 1800];
    assert_eq!(shop.sweep(rule).await, all);
    assert_eq!(shop.noted(rule).await, [0; 0]);
    shop.sql("UPDATE tools SET worn = 60 WHERE id IN (4, 5)")
        .await;
    assert_eq!(shop.sweep(rule).await, [4]);

    let (recorded, rows) = shop.recorded(worn).await;
    assert_eq!(rows, 10);
    assert_eq!(shop.held(recorded).await, shop.held(rule).await);
    let (_, rows) = shop.recorded(of("tools", "worn >= 0")).await;
    assert_eq!(rows, 1_200, "every one of them");
}

// What is recorded as a rule is activated or edited.

/// The rows in the state already are read a page at a time, and the rule is
/// then told of what changes: its first sweep reads no more than that.
#[sqlx::test(migrations = false)]
async fn a_baseline_is_all_a_rule_needs_to_be_told_of_what_changes(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql(CROWD).await;
    shop.sql("UPDATE customers SET balance = 60 WHERE id IN (3, 1500, 2700)")
        .await;
    // A transaction open in another database keeps one from counting on it.
    let mut found = None;
    for _ in 0..300 {
        let (rule, rows) = shop.recorded(when("balance > 50")).await;
        assert_eq!(rows, 3);
        if shop.is_noted(rule).await {
            found = Some(rule);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let rule = found.expect("one that left its rule told of what changes");
    assert_eq!(shop.held(rule).await, held(&[3, 1500, 2700]));
    shop.session.reads.store(0, Ordering::SeqCst);
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    assert_eq!(shop.session.reads.load(Ordering::SeqCst), 0);
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 2000")
        .await;
    assert_eq!(shop.sweep(rule).await, [2000]);
    assert!(shop.is_noted(rule).await);
}

/// A row a baseline cannot read is taken for one in the state, and keeps no
/// other from being recorded; read at last, it is what it is, and does not
/// fire for it.
#[sqlx::test(migrations = false)]
async fn a_baseline_goes_on_past_a_row_it_cannot_read(pool: PgPool) {
    let shop = Shop::broken(pool).await;
    let (rule, rows) = shop.recorded(when("balance > 50")).await;
    assert_eq!(rows, 3);
    assert_eq!(shop.held(rule).await, held(&[1, 2, 12]));
    shop.sql("DELETE FROM broken").await;
    assert_eq!(shop.sweep(rule).await, [0; 0]);
    assert_eq!(shop.held(rule).await, held(&[2, 12]));
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

/// A row that waited for the next sweep as the condition was edited is still
/// owed, and fires; one that only the new condition holds of is recorded.
#[sqlx::test(migrations = false)]
async fn a_row_that_waited_for_a_sweep_is_owed_past_an_edit(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql(
        "UPDATE customers SET balance = 60 WHERE id = 3;
         UPDATE customers SET balance = 30 WHERE id = 4",
    )
    .await;
    let rule = shop.rule(when("balance > 50")).await;
    assert_eq!(shop.noted(rule).await, [3]);
    shop.sql("UPDATE customers SET balance = 60 WHERE id = 5")
        .await;
    let wider = when("balance > 20");
    shop.engine.edit(rule, wider, None).await.unwrap();
    assert_eq!(shop.baseline(rule).await, 1);
    assert_eq!(shop.held(rule).await, held(&[3, 4]));
    let owed = "SELECT count(*) FROM magic_automations.due WHERE owed";
    assert_eq!(shop.count(owed).await, 1);
    assert_eq!(shop.sweep(rule).await, [5]);
    assert_eq!(shop.count(owed).await, 0);
    assert_eq!(shop.noted(rule).await, [0; 0]);
}

/// A rule edited to run on an event is told of no change.
#[sqlx::test(migrations = false)]
async fn a_sweep_edited_to_run_on_an_event_is_watched_no_more(pool: PgPool) {
    let shop = Shop::of(pool).await;
    let rule = shop.rule(when("balance > 50")).await;
    shop.noted(rule).await;
    assert!(shop.is_watched(rule).await);
    let told = when_told("balance > 50");
    shop.engine.edit(rule, told, None).await.unwrap();
    assert!(!shop.is_watched(rule).await);
    let watching = "SELECT count(*) FROM magic_automations.watching";
    assert_eq!(shop.count(watching).await, 0);
    shop.sql("UPDATE customers SET balance = 60").await;
    assert_eq!(shop.notes().await, []);
}

/// Pruning takes away what is kept for sweeps that run no more, and nothing
/// of one that does.
#[sqlx::test(migrations = false)]
async fn pruning_takes_away_what_a_sweep_that_runs_no_more_read(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql("UPDATE customers SET due_at = '2026-12-20Z' WHERE id = 3")
        .await;
    let late = when("region.name == 'R10' && due_at < now");
    let gone = shop.rule(late).await;
    let live = shop.rule(when("orders_30d == 0")).await;
    for rule in [gone, live] {
        assert_eq!(shop.noted(rule).await, [0; 0]);
    }
    shop.engine.deactivate(gone).await.unwrap();
    shop.sql(&format!(
        "INSERT INTO magic_automations.spread (rule_id, place, link)
         VALUES ({gone}, 0, '{{}}'), ({live}, 1000000, '{{7}}')"
    ))
    .await;
    let (links, spread) = (
        "SELECT count(*) FROM magic_automations.links",
        "SELECT count(*) FROM magic_automations.spread",
    );
    let due =
        |rule: RuleId| format!("SELECT count(*) FROM magic_automations.due WHERE rule_id = {rule}");
    assert_eq!(shop.count(links).await, 3, "customers, regions and orders");
    assert!(shop.count(&due(gone)).await > 0);
    let kept = shop.count(&due(live)).await;
    assert!(kept > 0);

    let pruned = shop.engine.prune(shop.now().into()).await.unwrap();
    assert_eq!(pruned, 0, "nothing of it fired");
    assert_eq!(shop.count(links).await, 2);
    assert_eq!(shop.count(spread).await, 0);
    assert_eq!(shop.count(&due(gone)).await, 0);
    assert_eq!(shop.count(&due(live)).await, kept);
    assert!(shop.is_noted(live).await);
}

/// A backtest reads the rows of each moment a page at a time, and no more
/// over all of them than it may.
#[sqlx::test(migrations = false)]
async fn a_backtest_reads_no_more_rows_than_it_may(pool: PgPool) {
    let shop = Shop::of(pool).await;
    shop.sql(CROWD).await;
    shop.sql("UPDATE customers SET balance = 60 WHERE id IN (3, 2000)")
        .await;
    let rule = shop.rule(when("balance > 50")).await;
    // Two mornings, of 1712 customers each.
    let to = shop.now();
    let (from, to) = ((to - Days::days(2)).into(), to.into());
    let most = shop.builder(shop.facts().await).most_backtest_rows(3_500);
    let test = most.build().backtest(rule, from, to).await.unwrap();
    assert_eq!(test.moments, 2);
    let keys: Vec<&[Value]> = test.firings.iter().map(|f| f.key.as_slice()).collect();
    assert_eq!(keys, [[Value::Int(3)], [Value::Int(2000)]]);

    let fewer = shop.builder(shop.facts().await).most_backtest_rows(3_400);
    let refused = fewer.build().backtest(rule, from, to).await;
    assert!(matches!(refused, Err(Error::Period(_))), "{refused:?}");
}

/// A policy's function that `body` is of, asked of every row a rule reads.
fn asked_of_rows(body: &str) -> String {
    format!(
        "CREATE FUNCTION asked(p_id bigint) RETURNS boolean
         LANGUAGE plpgsql STABLE SECURITY DEFINER AS $$ BEGIN {body} RETURN true; END $$;
         CREATE POLICY asked ON customers AS RESTRICTIVE TO automations_reader
             USING (asked(id));
         UPDATE customers SET balance = 60 WHERE id = 3;"
    )
}

/// Every way a rule's rows are read holds the database to a few seconds a
/// statement, and to one of its processors.
#[sqlx::test(migrations = false)]
async fn whatever_reads_rows_is_held_to_its_time_and_to_one_processor(pool: PgPool) {
    let held = asked_of_rows(
        "IF current_setting('max_parallel_workers_per_gather') <> '0'
            OR (SELECT setting::int NOT BETWEEN 1 AND 5000 FROM pg_settings
                 WHERE name = 'statement_timeout') THEN
             RAISE EXCEPTION 'nothing holds this read' USING ERRCODE = '22012';
         END IF;",
    );
    let shop = Shop::with(pool, &held).await;
    let engine = &shop.engine;
    let (_, recorded) = shop.recorded(when("balance > 50")).await;
    assert_eq!(recorded, 1, "a baseline");

    let sweep = shop.rule(when("balance > 50")).await;
    assert_eq!(shop.sweep(sweep).await, [3], "a sweep");
    assert_eq!(engine.count_holding(sweep).await.unwrap(), 1, "a count");
    let (from, to) = (shop.now() - Days::days(3), shop.now());
    let test = engine.backtest(sweep, from.into(), to.into()).await;
    assert_eq!(test.unwrap().firings.len(), 1, "a test");
    let longest = Duration::from_secs(5);
    let explained = engine.explain(sweep, shop.now().into(), longest).await;
    assert!(explained.unwrap().plan.is_some(), "a plan");

    let told = when_told("balance > 50").action(Action::FollowUp {
        after: engine::Interval::days(1),
        recheck: None,
        then: vec![Action::notify("sales", "Look again", "-")],
    });
    let told = shop.rule(told).await;
    let event = Event::new("a", "e1", "customer.owes.v1", json!({"id": 3}));
    let runs = engine.handle(&event).await.unwrap();
    let log = engine.log(runs[0]).await.unwrap();
    assert_eq!(fired(&log), [3], "an event");
    let run = engine
        .run(told, vec![vec![Value::Int(3)]], "r1", None)
        .await;
    let log = engine.log(run.unwrap()).await.unwrap();
    assert_eq!(fired(&log), [3], "a request");

    shop.advance(Duration::from_secs(25 * 60 * 60));
    while engine.work().await.unwrap() > 0 {}
    let log = engine.rule_log(told, None, 100).await.unwrap();
    let still = log.iter().filter(|e| {
        matches!(&e.entry, Entry::Action { outcome, .. } if *outcome == engine::Outcome::StillHolds)
    });
    assert_eq!(still.count(), 2, "a follow-up: {log:?}");
}

/// However much an owner asks for at once, by whatever way, the database
/// reads two things for it at most: a page, and the rows something names. Its
/// baselines are not among them: a slow one holds back none of the others.
#[sqlx::test(migrations = false)]
async fn an_owner_has_two_reads_at_once_whatever_it_asks_for(pool: PgPool) {
    let mut shop = Shop::with(pool, &asked_of_rows("PERFORM pg_sleep(0.01);")).await;
    let apart = (*shop.pool.connect_options()).clone();
    let many = sqlx::postgres::PgPoolOptions::new().max_connections(16);
    shop.pool = many.connect_with(apart.clone()).await.unwrap();
    shop.again().await;
    let told = shop.rule(when_told("balance > 50")).await;
    let mut swept = Vec::new();
    for _ in 0..3 {
        swept.push(shop.rule(when("balance > 50")).await);
    }
    let (from, to) = (shop.now() - Days::days(2), shop.now());
    let mut asked = tokio::task::JoinSet::new();
    for n in 0..8 {
        let (engine, rule) = (shop.engine.clone(), swept[n % 3]);
        asked.spawn(async move {
            let ids: Vec<_> = (1..=12).collect();
            let event = Event::new("a", format!("e{n}"), "customer.owes.v1", json!({"id": ids}));
            let keys = ids.iter().map(|id| vec![Value::Int(*id)]).collect();
            let request = format!("r{n}");
            let longest = Duration::from_secs(5);
            let (event, run, count, test, plan, sweep) = tokio::join!(
                engine.handle(&event),
                engine.run(told, keys, &request, None),
                engine.count_holding(rule),
                engine.backtest(rule, from.into(), to.into()),
                engine.explain(rule, to.into(), longest),
                engine.sweep(rule),
            );
            event.unwrap();
            run.unwrap();
            count.unwrap();
            test.unwrap();
            plan.unwrap();
            assert!(
                matches!(sweep, Ok(_) | Err(Error::Sweeping(_))),
                "{sweep:?}"
            );
        });
    }
    let mut look = <PgConnection as sqlx::Connection>::connect_with(&apart)
        .await
        .unwrap();
    let (mut most, mut looks) = (0, 0);
    while !asked.is_empty() {
        let reading: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity
              WHERE datname = current_database() AND wait_event = 'PgSleep'",
        )
        .fetch_one(&mut look)
        .await
        .unwrap();
        (most, looks) = (most.max(reading), looks + 1);
        while let Some(done) = asked.try_join_next() {
            done.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
    assert_eq!(most, 2, "in {looks} looks");
}

/// A row that would take the database ten minutes to read is given up after
/// a few seconds, and nothing goes on reading it.
#[sqlx::test(migrations = false)]
async fn a_read_that_never_ends_is_cut_short(pool: PgPool) {
    let body = "IF p_id = 3 THEN PERFORM pg_sleep(600); END IF;";
    let shop = Shop::with(pool, &asked_of_rows(body)).await;
    let told = shop.rule(when_told("balance > 50")).await;
    let event = Event::new("a", "e1", "customer.owes.v1", json!({"id": 3}));
    let began = std::time::Instant::now();
    assert!(shop.engine.handle(&event).await.is_err());
    // It is read twice: once alone, for another may have been what failed.
    let took = began.elapsed();
    assert!(took < Duration::from_secs(20), "{took:?}");
    assert_eq!(shop.acted(told).await, [""; 0]);
    let goes_on = "SELECT count(*) FROM pg_stat_activity
                    WHERE datname = current_database() AND wait_event = 'PgSleep'";
    assert_eq!(shop.count(goes_on).await, 0);
}
