//! Views in the catalogue, and the names of relations over keys that carry
//! a tenant, read from a database `#[sqlx::test]` makes from
//! `DATABASE_URL`: devices and their sites behind row-level security, and
//! the devices' reports in a table without it — a hypertable where the
//! server has TimescaleDB — read through a view that filters by tenant.

use chrono::{DateTime, Duration, TimeZone, Utc};
use magic_automations::{
    engine, Aggregation, At, Catalog, Conventions, Error, Facts, Finding, Introspection, Scope,
    Table, Value, View, Window,
};
use sqlx::{Connection, PgConnection, PgPool};

const ROLE: &str = "automations_reader";

/// Wednesday, 2 December 2026, noon UTC.
fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 12, 0, 0).unwrap()
}

fn at() -> At {
    At::new(now().into())
}

const SCHEMA: &str = "
CREATE TABLE sites (
    tenant_id int NOT NULL,
    id        int NOT NULL,
    name      text NOT NULL,
    PRIMARY KEY (tenant_id, id)
);
CREATE TABLE devices (
    tenant_id int NOT NULL,
    id        int NOT NULL,
    site_id   int NOT NULL,
    name      text NOT NULL,
    PRIMARY KEY (tenant_id, id),
    FOREIGN KEY (tenant_id, site_id) REFERENCES sites (tenant_id, id)
);
CREATE INDEX ON devices (tenant_id, site_id);
ALTER TABLE sites ENABLE ROW LEVEL SECURITY;
ALTER TABLE devices ENABLE ROW LEVEL SECURITY;
CREATE POLICY tenant ON sites USING (tenant_id = NULLIF(current_setting('app.tenant', true), '')::int);
CREATE POLICY tenant ON devices USING (tenant_id = NULLIF(current_setting('app.tenant', true), '')::int);

-- Every tenant's reports, without row-level security: the role is granted
-- only the view.
CREATE TABLE device_reports (
    tenant_id     int NOT NULL,
    device_id     int NOT NULL,
    event_type_id text NOT NULL,
    reported_at   timestamptz NOT NULL
);
CREATE INDEX ON device_reports (tenant_id, device_id, reported_at);
CREATE VIEW device_events WITH (security_barrier) AS
SELECT tenant_id, device_id, event_type_id, reported_at
  FROM device_reports
 WHERE tenant_id = NULLIF(current_setting('app.tenant', true), '')::int;
COMMENT ON VIEW device_events IS 'What a device reported.';
COMMENT ON COLUMN device_events.event_type_id IS 'What happened.';
COMMENT ON COLUMN device_events.reported_at IS 'When it was reported.';

GRANT SELECT ON sites, devices, device_events TO automations_reader;

INSERT INTO sites VALUES (1, 1, 'Depot'), (2, 1, 'Yard');
INSERT INTO devices VALUES (1, 1, 1, 'Pump'), (1, 2, 1, 'Valve'), (2, 1, 1, 'Meter');
";

/// The schema and its role, the reports a hypertable where the server has
/// TimescaleDB; whether they are one.
async fn telemetry(pool: &PgPool) -> bool {
    sqlx::raw_sql(&format!(
        "DO $$ BEGIN
             CREATE ROLE {ROLE} NOLOGIN;
         EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL;
         END $$"
    ))
    .execute(pool)
    .await
    .unwrap();
    let available: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_available_extensions WHERE name = 'timescaledb')",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let required = std::env::var("MAGIC_AUTOMATIONS_TIMESCALEDB").is_ok_and(|v| v == "1");
    assert!(
        available || !required,
        "TimescaleDB is required, and not installed"
    );
    if available {
        // TimescaleDB is created as the first command of its session.
        let mut fresh = PgConnection::connect_with(&pool.connect_options())
            .await
            .unwrap();
        sqlx::raw_sql("CREATE EXTENSION IF NOT EXISTS timescaledb")
            .execute(&mut fresh)
            .await
            .unwrap();
    }
    sqlx::raw_sql(SCHEMA).execute(pool).await.unwrap();
    if available {
        sqlx::query("SELECT create_hypertable('device_reports', 'reported_at')")
            .execute(pool)
            .await
            .unwrap();
    }
    available
}

async fn report(pool: &PgPool, tenant: i32, device: i32, event: &str, hours_ago: i64) {
    sqlx::query("INSERT INTO device_reports VALUES ($1, $2, $3, $4)")
        .bind(tenant)
        .bind(device)
        .bind(event)
        .bind(now() - Duration::hours(hours_ago))
        .execute(pool)
        .await
        .unwrap();
}

fn declared() -> Introspection {
    Introspection::new().view(View::new("device_events").references(
        &["tenant_id", "device_id"],
        "devices",
        &["tenant_id", "id"],
    ))
}

/// The keys of the rows `condition` holds of, read as the role for
/// `tenant` (none when `None`).
async fn holding(
    pool: &PgPool,
    facts: &Facts,
    condition: &str,
    tenant: Option<&str>,
) -> Vec<(Vec<Value>, Value)> {
    let query = facts
        .query("devices")
        .unwrap()
        .select("alarms_24h")
        .unwrap()
        .filter(condition)
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(&format!("SET LOCAL ROLE {ROLE}"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT set_config('app.tenant', $1, true)")
        .bind(tenant.unwrap_or(""))
        .execute(&mut *tx)
        .await
        .unwrap();
    let rows = query.fetch(&mut *tx, &Scope::All, &at()).await.unwrap();
    tx.rollback().await.unwrap();
    rows.into_iter()
        .filter(|r| r.holds())
        .map(|r| (r.key().to_vec(), r.fact("alarms_24h").unwrap().clone()))
        .collect()
}

#[sqlx::test(migrations = false)]
async fn a_count_in_a_window_over_a_barrier_view_keeps_to_the_tenant(pool: PgPool) {
    let hypertable = telemetry(&pool).await;
    for (tenant, device, event, hours_ago) in [
        (1, 1, "a", 1),
        (1, 1, "b", 2),
        (1, 1, "c", 3),
        (1, 1, "a", 20),
        (1, 1, "b", 23),
        (1, 1, "z", 4),
        (1, 1, "a", 30),
        (1, 2, "a", 1),
        (1, 2, "c", 2),
        (2, 1, "a", 1),
        (2, 1, "a", 2),
        (2, 1, "b", 3),
        (2, 1, "c", 4),
        (2, 1, "a", 5),
        (2, 1, "a", 6),
    ] {
        report(&pool, tenant, device, event, hours_ago).await;
    }
    if hypertable {
        let is: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM timescaledb_information.hypertables \
             WHERE hypertable_name = 'device_reports')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(is);
    }

    let catalog = Catalog::introspect_with(&pool, ROLE, &declared())
        .await
        .unwrap();
    let events = catalog.subject("device_events").unwrap();
    assert_eq!(events.primary_key(), None);
    assert_eq!(events.description(), Some("What a device reported."));
    let mut facts = Facts::new(catalog);
    facts
        .define(
            "devices",
            "alarms_24h",
            Aggregation::count("device_events_by_device")
                .filter("event_type_id in ['a', 'b', 'c']")
                .within(Window::Hours(24))
                .by("reported_at")
                .into(),
        )
        .unwrap();

    // One statement, the view read once, grouped by device.
    let query = facts
        .query("devices")
        .unwrap()
        .select("alarms_24h")
        .unwrap()
        .filter("alarms_24h >= 5")
        .unwrap();
    let statement = query.statement(&Scope::All, &at()).unwrap();
    assert_eq!(
        statement
            .sql()
            .matches("\"public\".\"device_events\"")
            .count(),
        1,
        "{}",
        statement.sql()
    );
    assert!(statement.sql().contains("GROUP BY"), "{}", statement.sql());

    let key = |tenant: i64, id: i64| vec![Value::Int(tenant), Value::Int(id)];
    assert_eq!(
        holding(&pool, &facts, "alarms_24h >= 5", Some("1")).await,
        [(key(1, 1), Value::Int(5))]
    );
    assert_eq!(
        holding(&pool, &facts, "alarms_24h >= 0", Some("1")).await,
        [(key(1, 1), Value::Int(5)), (key(1, 2), Value::Int(2))]
    );
    // Tenant 2's device 1 is another device, with reports of its own.
    assert_eq!(
        holding(&pool, &facts, "alarms_24h >= 5", Some("2")).await,
        [(key(2, 1), Value::Int(6))]
    );
    assert!(holding(&pool, &facts, "alarms_24h >= 0", None)
        .await
        .is_empty());

    // The role reads the reports only through the view, and the view only
    // the session's tenant's.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(&format!("SET LOCAL ROLE {ROLE}"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT set_config('app.tenant', '1', true)")
        .execute(&mut *tx)
        .await
        .unwrap();
    let seen: (i64, i64) =
        sqlx::query_as("SELECT count(*), count(DISTINCT tenant_id) FROM device_events")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(seen, (9, 1));
    let err = sqlx::query("SELECT count(*) FROM device_reports")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("permission denied"), "{err}");
}

#[sqlx::test(migrations = false)]
async fn a_view_that_declares_nothing_is_a_subject_without_key_or_relation(pool: PgPool) {
    telemetry(&pool).await;
    report(&pool, 1, 1, "a", 1).await;
    report(&pool, 2, 1, "a", 1).await;
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let events = catalog.subject("device_events").unwrap();
    assert_eq!(events.primary_key(), None);
    assert!(events.relations().is_empty());
    assert!(catalog
        .subject("devices")
        .unwrap()
        .relation("device_events_by_device")
        .is_none());
    let table = catalog
        .tables()
        .iter()
        .find(|t| t.name() == "device_events")
        .unwrap();
    assert!(table.is_view() && table.is_subject());
    assert!(!catalog
        .tables()
        .iter()
        .find(|t| t.name() == "devices")
        .unwrap()
        .is_view());
    // The reports are no subject: the role is not granted them.
    assert!(catalog.subject("device_reports").is_none());

    // A query of it reads every row the view shows.
    let facts = Facts::new(catalog);
    let query = facts
        .query("device_events")
        .unwrap()
        .select("tenant_id")
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(&format!("SET LOCAL ROLE {ROLE}"))
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT set_config('app.tenant', '2', true)")
        .execute(&mut *tx)
        .await
        .unwrap();
    let rows = query.fetch(&mut *tx, &Scope::All, &at()).await.unwrap();
    let tenants: Vec<&Value> = rows.iter().map(|r| r.fact("tenant_id").unwrap()).collect();
    assert_eq!(tenants, [&Value::Int(2)]);
    let err = query.fetch(&mut *tx, &Scope::keys([1_i64]), &at()).await;
    assert!(matches!(err, Err(Error::NoPrimaryKey(ref s)) if s == "device_events"));
}

#[sqlx::test(migrations = false)]
async fn a_view_declares_a_primary_key_and_a_reference_to_another_view(pool: PgPool) {
    telemetry(&pool).await;
    sqlx::raw_sql(
        "CREATE VIEW kinds WITH (security_barrier) AS
         SELECT DISTINCT event_type_id AS code FROM device_events;
         GRANT SELECT ON kinds TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    // One view, one declaration.
    let options = declared().view(View::new("device_events").primary_key(&["device_id"]));
    let err = Catalog::introspect_with(&pool, ROLE, &options)
        .await
        .unwrap_err();
    assert_eq!(
        err.to_string(),
        "the keys declared of the view `device_events`: it is declared twice"
    );

    let options = Introspection::new()
        .view(View::new("kinds").primary_key(&["code"]))
        .view(
            View::new("device_events")
                .references(&["tenant_id", "device_id"], "devices", &["tenant_id", "id"])
                .references(&["event_type_id"], "kinds", &["code"]),
        );
    let catalog = Catalog::introspect_with(&pool, ROLE, &options)
        .await
        .unwrap();
    assert_eq!(
        catalog.subject("kinds").unwrap().primary_key(),
        Some(&["code".to_owned()][..])
    );
    let events = catalog.subject("device_events").unwrap();
    let kind = events.relation("event_type").unwrap();
    assert_eq!(kind.target(), "kinds");
    assert_eq!(kind.constraint(), "device_events_event_type_id_fkey");
    assert!(catalog.resolve("device_events", "device.site.name").is_ok());
    assert!(catalog
        .walk("kinds", "device_events_by_event_type")
        .unwrap()
        .is_many());

    // A unique key is referenced as a foreign key would reference it: whole,
    // valid, immediate, of columns.
    sqlx::raw_sql(
        "CREATE TABLE machines (
             id        int PRIMARY KEY,
             tenant_id int NOT NULL,
             serial    int,
             code      text,
             batch     int,
             UNIQUE (tenant_id, id),
             CONSTRAINT deferred UNIQUE (code, batch) DEFERRABLE
         );
         CREATE UNIQUE INDEX ON machines (serial) WHERE tenant_id > 0;
         CREATE UNIQUE INDEX ON machines (lower(code));
         CREATE UNIQUE INDEX ON machines (batch) INCLUDE (tenant_id);
         CREATE TABLE parts (k int NOT NULL) PARTITION BY RANGE (k);
         CREATE TABLE parts_low PARTITION OF parts FOR VALUES FROM (0) TO (10);
         CREATE UNIQUE INDEX ON ONLY parts (k);
         CREATE VIEW machine_events WITH (security_barrier) AS
         SELECT tenant_id, device_id AS machine_id, event_type_id FROM device_events;
         GRANT SELECT ON machines, parts, machine_events TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let machine = |target: &str, columns: &[&str]| {
        let from: &[&str] = if columns.len() == 1 {
            &["machine_id"]
        } else {
            &["tenant_id", "machine_id"]
        };
        Introspection::new().view(View::new("machine_events").references(from, target, columns))
    };
    for (target, columns) in [
        ("machines", &["tenant_id", "id"][..]),
        ("machines", &["batch"]),
    ] {
        let catalog = Catalog::introspect_with(&pool, ROLE, &machine(target, columns))
            .await
            .unwrap();
        let relation = catalog
            .subject("machine_events")
            .unwrap()
            .relation("machine")
            .unwrap();
        assert_eq!(relation.target_columns(), columns);
    }
    for (target, columns) in [
        ("machines", &["tenant_id"][..]),
        ("machines", &["serial"]),
        ("machines", &["code"]),
        ("machines", &["batch", "tenant_id"]),
        ("machines", &["code", "batch"]),
        ("parts", &["k"]),
    ] {
        let err = Catalog::introspect_with(&pool, ROLE, &machine(target, columns))
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "the keys declared of the view `machine_events`: it references ({}) of `{target}`, \
                 which are not its primary key nor a unique key",
                columns.join(", ")
            )
        );
    }

    let err = Catalog::introspect_with(
        &pool,
        ROLE,
        &Introspection::new().view(View::new("devices").primary_key(&["id"])),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "the keys declared of the view `devices`: it is a table, whose keys are its constraints"
    );
}

#[sqlx::test(migrations = false)]
async fn a_key_that_carries_the_tenant_is_named_after_its_other_column(pool: PgPool) {
    telemetry(&pool).await;
    sqlx::raw_sql(
        "CREATE TABLE users (tenant_id int, id int, PRIMARY KEY (tenant_id, id));
         CREATE TABLE agents (
             tenant_id           int,
             id                  int,
             responsible_user_id int NOT NULL,
             PRIMARY KEY (tenant_id, id),
             FOREIGN KEY (tenant_id, responsible_user_id) REFERENCES users (tenant_id, id)
         );
         CREATE TABLE notes (
             tenant_id int,
             id        int,
             device_id int NOT NULL,
             device    text,
             PRIMARY KEY (tenant_id, id),
             FOREIGN KEY (tenant_id, device_id) REFERENCES devices (tenant_id, id)
         );
         CREATE TABLE owners (owner_id int PRIMARY KEY);
         CREATE TABLE pets (id int PRIMARY KEY, owner_id int REFERENCES owners (owner_id));
         CREATE TABLE accounts (tenant_id int, user_id int, PRIMARY KEY (tenant_id, user_id));
         CREATE TABLE memberships (
             tenant_id int,
             id        int,
             user_id   int,
             PRIMARY KEY (tenant_id, id),
             FOREIGN KEY (tenant_id, user_id) REFERENCES accounts (tenant_id, user_id)
         );
         GRANT SELECT ON users, agents, notes, owners, pets, accounts, memberships
            TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let said = Catalog::introspect_with(
        &pool,
        ROLE,
        &Introspection::new().tenant_column("tenant_id"),
    )
    .await
    .unwrap();
    assert!(said
        .subject("memberships")
        .unwrap()
        .relation("user")
        .is_some());
    assert!(said
        .subject("accounts")
        .unwrap()
        .relation("memberships_by_user")
        .is_some());
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let names = |subject: &str| -> Vec<String> {
        catalog
            .subject(subject)
            .unwrap()
            .relations()
            .iter()
            .map(|r| r.name().to_owned())
            .collect()
    };
    assert_eq!(names("agents"), ["responsible_user"]);
    assert_eq!(names("users"), ["agents_by_responsible_user"]);
    assert_eq!(names("devices"), ["notes_by_device", "site"]);
    assert_eq!(names("sites"), ["devices_by_site"]);
    // One column, shared by name with the one it references.
    assert_eq!(names("pets"), ["owner"]);
    // Every column shared, and no tenant's said: the constraint's.
    assert_eq!(names("memberships"), ["memberships_tenant_id_user_id_fkey"]);
    // A column takes the name: the relation is its constraint's.
    assert_eq!(names("notes"), ["notes_tenant_id_device_id_fkey"]);
    let responsible = catalog
        .subject("agents")
        .unwrap()
        .relation("responsible_user")
        .unwrap();
    assert_eq!(
        responsible.constraint(),
        "agents_tenant_id_responsible_user_id_fkey"
    );
    assert_eq!(responsible.columns(), ["tenant_id", "responsible_user_id"]);
    assert!(catalog
        .resolve("notes", "notes_tenant_id_device_id_fkey.site.name")
        .is_ok());
    let report = catalog.lint(&Nothing);
    assert!(report
        .findings()
        .iter()
        .any(|f| f.key() == "name-taken:public.notes.device"));
}

/// No table is audited, none emits.
struct Nothing;

impl Conventions for Nothing {
    fn is_audited(&self, _: &Table) -> bool {
        false
    }
    fn emits(&self, _: &Table) -> bool {
        false
    }
}

/// Automations sweep everything.
struct Swept;

impl Conventions for Swept {
    fn is_audited(&self, _: &Table) -> bool {
        false
    }
    fn emits(&self, _: &Table) -> bool {
        false
    }
    fn is_swept(&self, _: &Table) -> bool {
        true
    }
}

/// What the linter says of `table` for the sweeps that read it.
async fn swept(pool: &PgPool, options: &Introspection, table: &str) -> Vec<Finding> {
    let catalog = Catalog::introspect_with(pool, ROLE, options).await.unwrap();
    let keys = ["unwatched-table", "unindexed-walk", "untold-visibility"]
        .map(|k| format!("{k}:public.{table}"));
    let report = catalog.lint(&Swept);
    report
        .findings()
        .iter()
        .filter(|f| keys.contains(&f.key()))
        .cloned()
        .collect()
}

/// The functions and the policies of a test, made once the sample is there.
async fn run(pool: &PgPool, sql: &str) {
    sqlx::raw_sql(sql).execute(pool).await.unwrap();
}

fn untold(table: &str, why: &str) -> Vec<Finding> {
    vec![Finding::UntoldVisibility {
        schema: "public".into(),
        table: table.into(),
        why: why.into(),
    }]
}

#[sqlx::test(migrations = false)]
async fn what_a_policy_asks_is_told_by_its_rows_or_by_the_application(pool: PgPool) {
    telemetry(&pool).await;
    engine::install(&pool).await.unwrap();
    let plain = Introspection::new();
    run(
        &pool,
        "SELECT magic_automations.watch_table('devices', 'tenant_id');
         CREATE FUNCTION held(site int) RETURNS boolean LANGUAGE sql STABLE AS 'SELECT true';",
    )
    .await;
    // The tenant is the session's, and the key serves the walk.
    assert!(swept(&pool, &plain, "devices").await.is_empty());

    // A function is, when the application tells of it.
    run(
        &pool,
        "CREATE POLICY asked ON devices AS RESTRICTIVE FOR SELECT USING ((SELECT held(site_id)))",
    )
    .await;
    assert_eq!(
        swept(&pool, &plain, "devices").await,
        untold(
            "devices",
            "a policy asks public.held, which is not announced"
        )
    );
    let announced = Introspection::new().announces(&["public.held"]);
    assert!(swept(&pool, &announced, "devices").await.is_empty());

    // Another table, the table's own other rows, the time: never.
    for (policy, why) in [
        (
            "EXISTS (SELECT 1 FROM sites s WHERE s.id = site_id)",
            "a policy reads public.sites",
        ),
        ("name <> now()::text", "a policy asks now()"),
        ("length(devices::text) > 0", "a policy takes a whole row"),
    ] {
        run(
            &pool,
            &format!("CREATE POLICY other ON devices AS RESTRICTIVE USING ({policy})"),
        )
        .await;
        assert_eq!(
            swept(&pool, &announced, "devices").await,
            untold("devices", why)
        );
        run(&pool, "DROP POLICY other ON devices").await;
    }

    // A policy that is not for this role, or for no read, decides nothing.
    run(
        &pool,
        "CREATE POLICY writes ON devices FOR UPDATE USING (name <> now()::text);
         CREATE POLICY others ON devices FOR SELECT TO pg_monitor USING (name <> now()::text);",
    )
    .await;
    assert!(swept(&pool, &announced, "devices").await.is_empty());
    // Nor does any, with row-level security off.
    run(&pool, "ALTER TABLE devices DISABLE ROW LEVEL SECURITY").await;
    assert!(swept(&pool, &plain, "devices").await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn a_view_is_watched_when_the_table_it_is_over_is(pool: PgPool) {
    telemetry(&pool).await;
    engine::install(&pool).await.unwrap();
    let events = || View::new("device_events").primary_key(&["device_id", "reported_at"]);
    let over = || events().over("public", "device_reports", &[]);
    let with = |view: View| Introspection::new().view(view);
    let unwatched = [Finding::UnwatchedTable {
        schema: "public".into(),
        table: "device_events".into(),
    }];
    let viewed = with(over());
    assert_eq!(swept(&pool, &viewed, "device_events").await, unwatched);

    run(
        &pool,
        "SELECT magic_automations.watch_table('device_reports', 'tenant_id')",
    )
    .await;
    assert!(swept(&pool, &viewed, "device_events").await.is_empty());
    // One that does not say which table it is over is read whole.
    assert_eq!(
        swept(&pool, &with(events()), "device_events").await,
        unwatched
    );
    let catalog = Catalog::introspect_with(&pool, ROLE, &viewed)
        .await
        .unwrap();
    let watched = |name: &str| {
        let table = catalog.tables().iter().find(|t| t.name() == name).unwrap();
        table.is_watched()
    };
    assert!(watched("device_events") && watched("device_reports"));
    assert!(!watched("devices"));

    // Walked in another order, no index serves it until there is one.
    let walked = with(over().walked_by(&["reported_at", "device_id"]));
    assert_eq!(
        swept(&pool, &walked, "device_events").await,
        [Finding::UnindexedWalk {
            schema: "public".into(),
            table: "device_events".into(),
            columns: ["tenant_id", "reported_at", "device_id"]
                .map(str::to_owned)
                .to_vec(),
        }]
    );
    run(
        &pool,
        "CREATE INDEX ON device_reports (tenant_id, reported_at DESC, device_id)",
    )
    .await;
    assert_eq!(swept(&pool, &walked, "device_events").await.len(), 1);
    run(
        &pool,
        "CREATE INDEX ON device_reports (tenant_id, reported_at DESC, device_id DESC)",
    )
    .await;
    assert!(swept(&pool, &walked, "device_events").await.is_empty());

    // The table's columns are found by the names the view says they have,
    // and what the view itself asks is its too.
    run(
        &pool,
        "CREATE VIEW alarms WITH (security_barrier) AS
         SELECT tenant_id, device_id AS device, reported_at AS at, upper(event_type_id) AS kind
           FROM device_reports WHERE reported_at > now() - interval '1 day';
         GRANT SELECT ON alarms TO automations_reader;",
    )
    .await;
    let alarms = |columns: &[(&str, &str)]| {
        with(View::new("alarms").primary_key(&["device", "at"]).over(
            "public",
            "device_reports",
            columns,
        ))
    };
    let named = alarms(&[("device", "device_id"), ("at", "reported_at")]);
    assert_eq!(
        swept(&pool, &named, "alarms").await,
        untold("alarms", "the view asks now()")
    );
    for (options, reason) in [
        (
            alarms(&[("device", "device_id")]),
            "`at`, of its primary key, is not said to be any column of `public.device_reports`",
        ),
        (
            alarms(&[("device", "serial")]),
            "it is over `public.device_reports`, which has no column `serial`",
        ),
        (
            with(events().over("public", "alarms", &[])),
            "it is over `public.alarms`, which is no table",
        ),
    ] {
        let err = Catalog::introspect_with(&pool, ROLE, &options)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::InvalidView { reason: ref r, .. } if r == reason),
            "{err}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn the_linter_finds_a_view_neither_barrier_nor_invoker(pool: PgPool) {
    let hypertable = telemetry(&pool).await;
    let version: i32 = sqlx::query_scalar("SELECT current_setting('server_version_num')::int")
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        "CREATE VIEW open_devices AS SELECT * FROM devices;
         CREATE VIEW barred_devices WITH (security_barrier = on) AS SELECT * FROM devices;
         CREATE VIEW unbarred_devices WITH (security_barrier = false) AS SELECT * FROM devices;
         CREATE VIEW hidden_devices AS SELECT * FROM devices;
         CREATE VIEW checked_devices WITH (check_option = local, security_barrier)
             AS SELECT * FROM devices;
         CREATE VIEW named_devices WITH (security_barrier) AS SELECT tenant_id, id, name FROM devices;
         CREATE VIEW extension_view AS SELECT 1 AS x;
         ALTER EXTENSION plpgsql ADD VIEW extension_view;
         CREATE MATERIALIZED VIEW device_counts AS SELECT tenant_id, count(*) FROM devices GROUP BY 1;
         GRANT SELECT ON open_devices, barred_devices, unbarred_devices, checked_devices,
                         extension_view, device_counts
            TO automations_reader;
         GRANT SELECT (tenant_id, id) ON named_devices TO automations_reader;
         CREATE SCHEMA other;
         CREATE VIEW other.devices WITH (security_barrier) AS SELECT 1 AS x;
         GRANT USAGE ON SCHEMA other TO automations_reader;
         GRANT SELECT ON other.devices TO automations_reader;",
    )
    .execute(&pool)
    .await
    .unwrap();
    if version >= 150_000 {
        sqlx::raw_sql(
            "CREATE VIEW invoked_devices WITH (security_invoker) AS SELECT * FROM devices;
             GRANT SELECT ON invoked_devices TO automations_reader;",
        )
        .execute(&pool)
        .await
        .unwrap();
    }
    // A TimescaleDB continuous aggregate is a view to PostgreSQL, over
    // every tenant's rows.
    if hypertable {
        sqlx::query(
            "CREATE MATERIALIZED VIEW hourly_reports WITH (timescaledb.continuous) AS
             SELECT tenant_id, time_bucket('1 hour', reported_at) AS hour, count(*)
               FROM device_reports GROUP BY 1, 2 WITH NO DATA",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("GRANT SELECT ON hourly_reports TO automations_reader")
            .execute(&pool)
            .await
            .unwrap();
    }
    let catalog = Catalog::introspect(&pool, ROLE).await.unwrap();
    let views: Vec<String> = catalog
        .lint(&Nothing)
        .findings()
        .iter()
        .filter_map(|f| match f {
            Finding::UnguardedView { schema, view } => Some(format!("{schema}.{view}")),
            _ => None,
        })
        .collect();
    let mut unguarded = vec!["public.open_devices", "public.unbarred_devices"];
    if hypertable {
        unguarded.insert(0, "public.hourly_reports");
        assert!(catalog.subject("hourly_reports").is_some());
    }
    assert_eq!(views, unguarded);
    assert_eq!(
        Finding::UnguardedView {
            schema: "public".into(),
            view: "open_devices".into()
        }
        .key(),
        "unguarded-view:public.open_devices"
    );
    if version >= 150_000 {
        assert!(catalog.subject("invoked_devices").is_some());
    }
    // A materialized view is neither a subject nor a table of the catalogue.
    assert!(catalog.tables().iter().all(|t| t.name() != "device_counts"));
    let err = Catalog::introspect_with(
        &pool,
        ROLE,
        &Introspection::new().view(View::new("device_counts")),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, Error::InvalidView { ref view, .. } if view == "device_counts"));

    // An extension's view is the extension's.
    assert!(catalog
        .tables()
        .iter()
        .all(|t| t.name() != "extension_view"));
    // A view's fields are the columns the role is granted, and a key is
    // declared only of those.
    let named = catalog.subject("named_devices").unwrap();
    let fields: Vec<&str> = named.fields().iter().map(|f| f.name()).collect();
    assert_eq!(fields, ["tenant_id", "id"]);
    let err = Catalog::introspect_with(
        &pool,
        ROLE,
        &Introspection::new().view(View::new("named_devices").primary_key(&["tenant_id", "name"])),
    )
    .await
    .unwrap_err();
    assert_eq!(
        err.to_string(),
        "the keys declared of the view `named_devices`: \
         `named_devices` has no column `name` the role can read"
    );
    // A view is named by its name alone, as a table is.
    let err = Catalog::introspect_in(&pool, ROLE, &["public", "other"])
        .await
        .unwrap_err();
    assert!(matches!(err, Error::DuplicateSubject { ref name, .. } if name == "devices"));
}
