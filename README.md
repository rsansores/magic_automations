# magic_automations

A Rust engine and a Vue 3 editor that let the people who use your app
write their own automations — *when something becomes true, do this* —
safely, over your own PostgreSQL data.

**▶ [Try the editor live](https://rsansores.github.io/magic_automations/)**
— a made-up invoicing app. It runs entirely in your browser: nothing is
saved or sent. (The look in the demo and the screenshots is the demo's own
stylesheet; the editor itself ships unstyled.)

![Editing a rule: the condition changes from a balance over $500 to one over $2,000, the sentence the rule reads as follows, and testing it against the last 30 days now finds 11 firings instead of 30](https://raw.githubusercontent.com/rsansores/magic_automations/main/docs/demo.gif)

Every app with a database ends up with requests like *"when an invoice is
three days overdue and the customer owes more than $500, send them a
WhatsApp reminder; if they still haven't paid two days later, tell their
account manager."* You can hard-code each one, or let your users build
them. This project is the second option, done carefully:

- **`magic_automations`**, a Rust crate: it reads what can be automated
  from your database's own schema, checks every rule against it when it is
  saved, and runs the rules — on events, on a schedule, or on demand —
  with limits, durable actions, a log of every run, and a test against the
  past.
- **[`magic_automations_vue`](vue/README.md)**, on npm: the editor your
  users see. The list of rules; a rule built step by step — **when** →
  **only if** → **ask the AI** → **do this** → **limits**; the plain
  sentence it reads as; what it would have done last month; and what one
  run did. It ships without a look of its own, so it takes your app's.

The two are released together, at one version.

## Why it is different

- **A rule is checked, not guessed.** The condition a user builds is a
  [CEL](https://cel.dev) expression over your columns —
  `status == "sent" && days_overdue >= 3 && customer.balance > 500.0` — and
  it is checked against your schema before it is saved: a column that is
  not there, or a comparison of the wrong types, is refused and says where.
  The same facts always get the same answer, and anyone can read why a
  rule fired.
- **The AI only where words are needed.** A rule may ask an AI a yes-or-no
  question (*"is this customer still silent about when they will pay?"*),
  but only for the rows that already match the condition and that no limit
  holds back. It is told only the facts the rule lists: a question that
  quotes any other is refused when the rule is saved. Its answer, its
  confidence and what it cost are in the log.
- **Or say it in words.** A person writes what the rule should do, and an
  AI drafts the steps from your schema — never from your rows. The draft is
  checked exactly as a saved rule is: what the AI made up is taken out, and
  what the description leaves open (*which account manager?*) is marked for
  the person to fill. Nothing is saved until they do.
- **Test it before you switch it on.** A backtest replays a rule over the
  past — *it would have fired 30 times, for these 30 invoices, last month*
  — and does nothing. It reads the rows as they were when your app keeps
  their history (the `History` trait), and as they are now when it does
  not; for a rule that asks the AI, it counts the rows the AI would have
  been asked about.
- **Nothing runs twice, nothing floods.** Each action is a durable job that
  never runs twice for one firing, is retried when a provider fails for a
  while, and is set aside when it fails for good. A cooldown per row, at
  most so many firings an hour and a run, quiet hours during which messages
  wait, and a kill switch per rule or for all of them.
- **It sees only what your database lets it see.** A rule can look only at
  the tables and columns one database role may read, and only at the rows
  your row-level security lets that role see. A role that bypasses
  row-level security is refused.
- **Nothing is declared twice.** The facts are your tables, columns,
  comments and foreign keys. A linter, run in your own test suite, says
  what keeps the schema from serving automations.

<p>
  <img src="https://raw.githubusercontent.com/rsansores/magic_automations/main/docs/rules.png" alt="The list of rules: each one's name, whether it asks the AI, when it runs, how often it would have fired in the last 30 days, and whether it is active, halted or inactive" width="49%">
  <img src="https://raw.githubusercontent.com/rsansores/magic_automations/main/docs/run-log.png" alt="One run's log: for each invoice, the facts read, whether the condition held, the AI's answer and confidence, and what became of each action" width="49%">
</p>

## How a rule runs

1. **Something sets it off**: an event your app hands it (or that it reads
   from NATS JetStream, with the `jetstream` feature), a schedule
   (`daily 09:00`, `every 15m`), or a request from your app.
2. **It reads the facts** of the rows concerned, in one SQL statement, as
   the automations' role. On a schedule, those are the rows that changed
   since the last time and those whose time came, where your tables say what
   changes in them ([What a sweep reads](#what-a-sweep-reads)).
3. **The condition decides.** On a schedule, a rule fires by default when
   its condition *becomes* true of a row, not at every sweep it stays true;
   one that fires at every run (`fires: EveryRun`) fires at every sweep the
   condition holds of the row.
4. **The limits apply**: the cooldown, the most per hour and per run. A row
   they hold back costs no call to the AI.
5. **The AI is asked**, if the rule says so — only about the rows left.
6. **Its actions run as jobs**: notify, send a message (email, WhatsApp or
   chat, through [magic_channels](https://github.com/rsansores/magic_channels)),
   run one of your app's operations, generate a document, ask the AI, look
   again later, or wait for someone's approval — each with what runs after
   it. During quiet hours a message waits, rather than goes.
7. **Every step is logged**, by run, for the editor to show.

What your app provides: the database role, and small traits for what only
it can do — the AI, its writes, its notices, its documents, its message
channels, and its past, for backtests. Rules are stored in your database,
in a schema of the crate's own (`magic_automations`), one version per edit.

## Getting started

```toml
[dependencies]
magic_automations = "0.5"
```

1. Create the role automations read as, and grant it what users may
   automate over ([Security](#security)).
2. Read the facts: `Catalog::introspect` ([The catalogue](#the-catalogue)),
   and keep your schema fit for them with the [linter](#the-linter).
3. Install the engine's tables, save rules and start it
   ([The engine](#the-engine)).
4. Serve its JSON from your own handlers, behind your own authorization,
   and put the editor on a page ([A front end](#a-front-end),
   [`vue/README.md`](vue/README.md)).

[`examples/`](#examples) runs against a small shop schema.

## Concepts

- **A subject is a table or view the automations' role can read.**
  `SELECT` on it or on some of its columns, and `USAGE` on its schema.
  What the role is not granted is not in the catalogue, so what an
  automation can see is what the database says it can. Which rows it sees
  is still row-level security's to decide, when a fact is read — so the
  role must be one it holds ([Security](#security)).
- **A field is a column the role can read**, typed in a small closed set —
  text, integer, decimal, boolean, timestamp, date, uuid, json, an enum and
  its values, or *other* for the rest — and described by the column's
  comment. A domain is the type it is over.
- **A relation is a foreign key, walked either way.** From the table that
  holds it, many-to-one (`orders.customer`); from the table it references,
  one-to-many (`customers.orders_by_customer`). A relation to a table the
  role cannot read is not there. A view has no foreign key: the
  application declares its keys ([Views](#views)).
- **A fact path** walks relations to a field — `customer.district.name` from
  an order — and resolves to the typed, described field, or is refused with
  the segment that is not there.
- **A schema linter** says what keeps the schema from serving its
  automations: an audited table that emits no event, a table that emits and
  that no subject reaches, a column without a comment, a foreign key without
  an index, a view that does not keep the tenant boundary, a table swept
  that does not say what changes in it — and a name a
  fact path cannot say. It runs as a test of the
  application's own suite.
- **The engine** runs rules kept as data, each edit a version: on events
  (NATS JetStream, with the `jetstream` feature), on sweeps that fire when a
  condition becomes true of a row, and on demand; it asks the AI only about
  the rows the condition holds of, applies guards, runs each action as a
  durable job that never runs twice, logs every run, and tests a rule
  against the past. The AI, the application's writes, its notices and its
  documents come through traits; messages through
  [magic_channels](https://github.com/rsansores/magic_channels).
- **An editor for Vue 3**, [`magic_automations_vue`](vue/README.md), on
  npm: the list of rules, a rule edited step by step — when, only if, ask
  the AI, do this, limits — the sentence it reads as, its backtest, a run's
  log and the facts, over what the engine serializes; and a box that
  drafts a rule from a description, through the host.

## The catalogue

Take a shop (the whole schema is
[`examples/schema.sql`](examples/schema.sql)):

```sql
CREATE TYPE order_status AS ENUM ('open', 'paid', 'shipped');

CREATE TABLE districts (id bigint PRIMARY KEY, name text NOT NULL);
CREATE TABLE customers (
    id          bigint PRIMARY KEY,
    district_id bigint NOT NULL REFERENCES districts (id),
    name        text NOT NULL
);
CREATE TABLE orders (
    id            uuid PRIMARY KEY,
    customer_id   bigint NOT NULL REFERENCES customers (id),
    status        order_status NOT NULL,
    internal_note text
);
COMMENT ON COLUMN districts.name IS 'What the district is called.';

GRANT SELECT ON districts, customers TO automations_reader;
GRANT SELECT (id, customer_id, status) ON orders TO automations_reader;
```

The role `automations_reader` sees three subjects; of the orders, three
fields — not the internal note — and two relations: `customer`, and from
the customers, `orders_by_customer`.

```rust,no_run
use magic_automations::{Cardinality, Catalog, FieldType};

async fn facts(pool: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let catalog = Catalog::introspect(&pool, "automations_reader").await?;

    let orders = catalog.subject("orders").expect("granted");
    assert!(orders.field("internal_note").is_none());
    assert!(matches!(orders.field("status").unwrap().ty(), FieldType::Enum { .. }));

    let fact = catalog.resolve("orders", "customer.district.name")?;
    assert_eq!(fact.field().ty(), &FieldType::Text);
    assert_eq!(fact.field().description(), Some("What the district is called."));

    // From a district, its customers' orders: any number of them.
    let statuses = catalog.resolve("districts", "customers_by_district.orders_by_customer.status")?;
    assert!(statuses.is_many());
    assert_eq!(statuses.hops()[0].cardinality(), Cardinality::OneToMany);

    // A path that is not there says where.
    let err = catalog.resolve("orders", "customer.region.name").unwrap_err();
    assert_eq!(
        err.to_string(),
        "`customer.region.name`: `customers` has no field or relation `region`"
    );
    Ok(())
}
```

`Catalog::introspect` reads the schema `public`; `Catalog::introspect_in`
takes the schemas, and refuses one that does not exist;
`Catalog::introspect_with` takes an `Introspection`, the schemas and the
keys of the views ([Views](#views)). A subject is named by its table or
view, so the role may not read two of one name in two of them. Tables and
views an extension owns, partitions (a partition is read through its
table) and materialized views are left out. Each subject has its primary
key, when the role can read all of it: what names the row an event is
about.

### Names

A fact path is names joined by dots, and a name is an identifier a
condition can use: an ASCII letter or `_`, then letters, digits and `_`,
and none of the words CEL reserves (`in`, `null`, `package`…). A table,
column or relation named otherwise is left out of the catalogue, and the
linter says so.

A relation's name comes from its own foreign key:

- many-to-one: its column without `_id` (`customer_id` → `customer`). A
  column the key shares by name with the table it references is not
  counted: a tenant's, which a composite key carries — `FOREIGN KEY
  (tenant_id, responsible_user_id) REFERENCES users (tenant_id, id)` is
  `responsible_user`. Where every column is shared — `(tenant_id,
  user_id)` to `accounts (tenant_id, user_id)` — the tenant's alone is not
  counted, when `Introspection::tenant_column` names it. A key that leaves
  not one such column is named after its constraint (name a composite
  key's constraint for the relation: `CONSTRAINT line FOREIGN KEY
  (product_id, order_id) REFERENCES order_lines (product_id, order_id)`);
- one-to-many, back: `<the table holding the key>_by_<that name>`
  (`customers.orders_by_customer`, `districts.transfers_by_origin`,
  `users.agents_by_responsible_user`).

Each of the two is named on its own subject. A name a field or another
relation of its subject has too — a column `customer` beside
`customer_id`, or two keys of one table that both read as `customer` — is
taken: each relation that wanted it is named after its constraint instead
(`orders_customer_id_fkey`; `orders_by_customer` back keeps its name,
unless it is taken on its side too, as
`orders_by_orders_customer_id_fkey`), and the linter reports the name. So
is a name no fact path can say (`in_id` → `in`). A relation whose
constraint's name is taken too, or is no name, is left out. So a column
added, or granted, under a relation's name renames the relation the paths
walk, and the lint of the schema says so before they break.

### Views

A view the role can read is a subject, as a table is: the columns it is
granted are its fields, described by their comments (`COMMENT ON COLUMN
view.column`), and nullable, as PostgreSQL holds no `NOT NULL` of a
view's column.
It has no constraint, so its keys are declared — its primary key, which
names the row a rule is about, and its references to other subjects, each
a relation both ways named as a foreign key's is. A view that declares
nothing is a subject with neither: a rule cannot be about one of its rows,
and no aggregation reaches it.

```sql
-- Every tenant's reports, without row-level security, and a view of the
-- session's tenant's, which is all the role is granted.
CREATE TABLE device_reports (
    tenant_id int NOT NULL, device_id int NOT NULL,
    event_type_id text NOT NULL, reported_at timestamptz NOT NULL
);
CREATE VIEW device_events WITH (security_barrier) AS
SELECT tenant_id, device_id, event_type_id, reported_at
  FROM device_reports
 WHERE tenant_id = NULLIF(current_setting('app.tenant', true), '')::int;
GRANT SELECT ON device_events TO automations_reader;
```

```rust,no_run
use magic_automations::{Aggregation, Catalog, Facts, Introspection, View, Window};

async fn events(pool: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let options = Introspection::new().view(
        View::new("device_events")
            .references(&["tenant_id", "device_id"], "devices", &["tenant_id", "id"]),
    );
    let mut facts = Facts::new(Catalog::introspect_with(&pool, "automations_reader", &options).await?);
    // A device's alarms of the last 24 hours: one grouped subquery of the
    // statement that reads the devices.
    facts.define(
        "devices",
        "alarms_24h",
        Aggregation::count("device_events_by_device")
            .filter("event_type_id in ['a', 'b', 'c']")
            .within(Window::Hours(24))
            .by("reported_at")
            .into(),
    )?;
    Ok(())
}
```

A reference names a key of the target — a table's primary key or one of
its unique keys, as a foreign key may, or the primary key a view target
declares — and its constraint is `<view>_<its columns>_fkey`. A
declaration of what is no view the role can read, of a column it cannot
read, of a target it cannot read or by other columns than a key, is
`Error::InvalidView`. Nothing declared is checked against the rows, so a
view's key must name one row, as a constraint would make it. The index a
walk to the view's rows uses is its table's, which the linter cannot see
through the view.

PostgreSQL runs no trigger for a view's rows, so a rule that reads one reads
every row at every tick, unless the view says which table its rows are
([What a sweep reads](#what-a-sweep-reads)):

```rust
use magic_automations::View;

let device_events = View::new("device_events")
    .primary_key(&["tenant_id", "event_id"])
    // One row for one of `device_reports`; `happened_at` is its `reported_at`.
    .over("public", "device_reports", &[("happened_at", "reported_at")])
    // The table's index is (event_id, tenant_id).
    .walked_by(&["event_id", "tenant_id"]);
```

`View::over` is for a view that shows rows of one table, leaving some out:
one that joins or groups is over no table, and says nothing. A column named
as the table's is that column, and the key is of the table's columns.

A view keeps the tenant boundary itself ([Security](#security)). A
materialized view is never a subject: no row-level security applies to
one, and it cannot filter by the session that reads it. A TimescaleDB
continuous aggregate is a view to PostgreSQL over every tenant's rows,
and is read as one, and reported (`unguarded-view`): grant the role a
`security_barrier` view of it that filters by tenant, not the aggregate.

## The linter

Some of its findings need what the database cannot tell: which tables the
application audits, which emit events, and which its automations sweep. The
application says, by
implementing `Conventions` — a table's triggers are on hand, for a
convention a trigger declares. An event raised from code, such as
[magic_events](https://github.com/rsansores/magic_events)' `emit` in the
writing transaction, names its type and subject, and nothing ties it to the
table it is about, so the application names those tables itself, next to
its events.

```rust,no_run
use magic_automations::{Catalog, Conventions, Table};

struct Shop;

impl Conventions for Shop {
    fn is_audited(&self, table: &Table) -> bool {
        table.triggers().iter().any(|t| t.function() == "audit_row")
    }

    fn emits(&self, table: &Table) -> bool {
        [("public", "orders"), ("public", "payouts")].contains(&(table.schema(), table.name()))
    }

    // None, unless told: here every table and view a rule may be about.
    fn is_swept(&self, table: &Table) -> bool {
        table.is_subject()
    }
}

// In the application's test suite.
async fn the_schema_serves_its_automations(pool: sqlx::PgPool) {
    let catalog = Catalog::introspect(&pool, "automations_reader").await.unwrap();
    catalog
        .lint(&Shop)
        .accept([
            // Audited for the accountants; nothing reacts to the products.
            "audited-without-event:public.products",
        ])
        .assert_clean();
}
```

| Finding | Key | When |
|---|---|---|
| `AuditedWithoutEvent` | `audited-without-event:<schema>.<table>` | the table is audited and emits nothing: a change worth a record no automation can react to |
| `UnreachableEmitter` | `unreachable-emitter:<schema>.<table>` | the table emits and is no subject: no condition can look at the row an event is about |
| `UndescribedColumn` | `undescribed-column:<schema>.<table>.<column>` | a field — a column the role can read — has no comment, so its fact has no description |
| `UnindexedForeignKey` | `unindexed-foreign-key:<schema>.<table>.<constraint>` | a key between subjects that no valid, whole B-tree index of its table leads with (or hash index, for one column): every walk of the one-to-many relation scans the table |
| `InvalidName` | `invalid-name:<schema>.<table>.<name>` | a readable table, column or relation whose name a fact path cannot say: the catalogue leaves it out, or names the relation after its constraint |
| `NameTaken` | `name-taken:<schema>.<table>.<name>` | two fields or relations of a subject share a name: the catalogue names the relations after their constraints, or leaves out one whose constraint's name is taken too |
| `UnguardedView` | `unguarded-view:<schema>.<view>` | a view the role can read is neither `security_barrier` nor `security_invoker`: the rows it hides may not be hidden from an automation ([Security](#security)) |
| `UnwatchedTable` | `unwatched-table:<schema>.<table>` | a subject automations sweep does not note its changes: a rule that reads it reads every row at every tick ([What a sweep reads](#what-a-sweep-reads)) |
| `UnindexedWalk` | `unindexed-walk:<schema>.<table>` | it notes them, and no index leads with its owner's column and its key: a page of a small owner's rows reads the others' |
| `UntoldVisibility` | `untold-visibility:<schema>.<table>` | it notes them, and a policy of it, or the view itself, reads another table, the time, or a function the application did not announce: a rule that reads it reads every row at every tick |

A finding the application lives with is accepted by its key. An accepted
key that no longer names a finding is reported too — the thing was fixed,
and the key comes off the list — so the list never outlives its reasons.
`assert_clean` panics listing every finding with its key, ready to paste.

## Conditions

A condition is a [CEL](https://cel.dev) expression about a row of a
subject. A name is a fact path from it — a field, through many-to-one
relations, or a fact defined on a subject it reaches — and `now` is the
moment it is read at (a condition that says `now` about a subject that has
a fact of that name is refused: it could not say which). `Facts::check`
checks one against the facts, so a condition that is saved is one that can
be evaluated: its syntax, every path, every operator's types, a string
compared with an enum field being one of its values, and every constant.

```rust,no_run
use magic_automations::{Catalog, Cause, Facts};

async fn check(pool: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let facts = Facts::new(Catalog::introspect(&pool, "automations_reader").await?);

    facts.check("orders", "status == 'paid' && placed_at > now - duration('24h')")?;

    let err = facts.check("orders", "total > 10.0 && customer.colour == 'red'").unwrap_err();
    assert_eq!((err.position().line(), err.position().column()), (1, 25));
    assert!(matches!(err.cause(), Cause::Path(_)));
    assert_eq!(
        err.to_string(),
        "1:25: `customer.colour`: `customers` has no field or relation `colour`"
    );
    Ok(())
}
```

A field is a CEL value: text, a uuid and an enum are strings, an integer
an `int`, a decimal a `double` (NaN is null), a boolean a `bool`, a
timestamp a `timestamp` to the microsecond (`infinity` the latest moment,
`-infinity` the earliest; one without time zone a time of the read's time
zone), and a date midnight UTC. A JSON field, or one of another type, is no
fact a condition can use, and neither is a path that walks a one-to-many
relation: a list is asked about through a calculated fact. A condition
calls the operators, `in` over a list of constants, `size`, `startsWith`,
`endsWith`, `contains`, and the conversions `int`, `double`, `string`,
`timestamp` and `duration`; no macro over a list, no map.

## Calculated facts

A calculated fact is a name on a subject, beside its fields, whose value
is a `Formula`: aggregations over the subject's related lists, the row's
own fields (`Formula::field`, a column of the subject, no path), numbers,
and `+ - * /` between them, a division by zero null. It is data, stored as
JSON, and `Facts::define` checks it against the catalogue when it is
saved: a field that is no column of the row, or one that is no number
where arithmetic takes it, is refused at its part
(`.formula.subtract[1].field`).

```rust,no_run
use magic_automations::{Aggregation, Catalog, Facts, Formula, Window};

async fn define(pool: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
    let mut facts = Facts::new(Catalog::introspect(&pool, "automations_reader").await?);
    let orders = "orders_by_customer";

    // What a customer spent in the last 30 days, and how many of those orders were paid.
    let month = |a: Aggregation| a.within(Window::Days(30)).by("placed_at");
    facts.define("customers", "spent_30d", month(Aggregation::sum(orders, "total")).into())?;
    facts.define(
        "customers",
        "paid_30d",
        month(Aggregation::count(orders).filter("status == 'paid'")).into(),
    )?;
    // Today's orders against the average of the same weekday in the last four weeks.
    let today = Aggregation::count(orders).within(Window::Days(0)).by("placed_at");
    let weekday = Aggregation::count(orders).within(Window::SameWeekday(4)).by("placed_at");
    facts.define(
        "customers",
        "weekday_ratio",
        Formula::from(today) / (Formula::from(weekday) / 4.0),
    )?;
    // Two columns of an order's own row (a `charged` beside its `total`): what it was
    // charged over what it totals, as `difference > 500.0` reads it.
    facts.define("orders", "difference", Formula::field("charged") - Formula::field("total"))?;

    // A calculated fact is a fact like a field: from an order, through its customer.
    facts.check("orders", "customer.spent_30d > 1000.0 && customer.paid_30d >= 2")?;
    Ok(())
}
```

| Function | Of | Value; over no rows |
|---|---|---|
| `count` | the rows | `int`; 0 |
| `sum` | an integer or decimal field | `int` over an integer, `double` otherwise; 0 |
| `avg` | an integer or decimal field | `double`; null |
| `min`, `max` | a field (a string by its code points) | the field's type; null |
| `last` | a field, of the latest row by a time field | the field's type; null |

The list is a path of relations from the subject that walks a one-to-many
relation (`orders_by_customer`, `customers_by_district.orders_by_customer`);
the field, the time (`by`) and the filter are about a row of it, through
its many-to-one relations. A filter is a condition the database computes,
so it compares fields and constants. The time is the timestamp or date
field that dates a row: a window is over it, and `last` goes by it. An
aggregation with a time reads nothing dated after the moment of the read,
so a read of the past sees what was known then; one without a time reads
every row, as a field reads its value now. A count or a sum through a
relation that leads nowhere is null:

| Window | Written | Holds |
|---|---|---|
| `Window::Hours(n)` | `24h` | the last `n` hours, up to 876 000 |
| `Window::Days(n)` | `30d` | today so far and the `n` calendar days before it (`0d`: today), up to 36 500 |
| `Window::SameWeekday(n)` | `4sw` | today's weekday in each of the `n` weeks before, whole days, up to 5 200 |

Days are counted in the read's time zone (`At::in_time_zone`: a zone name,
or an ISO 8601 offset such as `-06` or `-06:00`), UTC unless it says. A
calculation no aggregation makes is registered as a Rust function of other
facts of the subject, read in the same statement:

```rust,no_run
use magic_automations::{DefinitionError, Facts, Value, ValueType};

fn register(facts: &mut Facts) -> Result<(), DefinitionError> {
    facts.register_fact("customers", "tier", ValueType::String, &["spent_30d"], |args| {
        match args[0] {
            Value::Double(spent) if spent >= 1000.0 => Value::from("gold"),
            Value::Double(_) => Value::from("standard"),
            _ => Value::Null,
        }
    })
}
```

A rule has calculated facts of its own too (`Definition::facts`, each a
`CalculatedFact`: a name and a formula): facts of its subject for that rule
alone, which its condition, its questions to the AI and its texts name as
any other, checked when the rule is (`facts[0].formula.aggregate.list`
names the part refused) and read in the same statement. The editor builds
them; the app's own facts are unchanged by them.

```rust
use magic_automations::engine::{Action, CalculatedFact, Definition, Trigger};
use magic_automations::{Aggregation, Window};

// Devices with five events of these types or more in the last 24 hours.
let events = Aggregation::count("events_by_device")
    .filter(r#"type in ["A", "B", "C"]"#)
    .within(Window::Hours(24))
    .by("recorded_at");
let rule = Definition::new("devices", Trigger::Manual)
    .fact(CalculatedFact::new("events_24h", events.into()))
    .condition("events_24h >= 5")
    .action(Action::notify("operations", "{{name}}: {{events_24h}} events in 24 hours", "-"));
# let _ = rule;
```

### Shared facts

A calculated fact made in a rule can also be its owner's, for every rule of
the owner to name as a field: a `SharedFact`, a subject, a name and a
formula. The application keeps its owners' shared facts — a table of its
own, beside whatever else it keeps of them — and hands them to the engine
through `SharedFacts`; the crate checks them, reads each rule with its
owner's, and finds and renames them in a rule.

```sql
CREATE TABLE shared_facts (
    owner       text NOT NULL,
    name        text NOT NULL,
    subject     text NOT NULL,
    formula     jsonb NOT NULL,       -- a Formula, as it serializes
    description text,
    PRIMARY KEY (owner, name)         -- unique among an owner's shared facts
);
```

```rust,no_run
use async_trait::async_trait;
use magic_automations::engine::{Failure, SharedFact, SharedFacts};
use magic_automations::Formula;

struct Kept;

#[async_trait]
impl SharedFacts for Kept {
    // `conn` is the engine's: the transaction that saves a rule, when one is.
    async fn shared(&self, conn: &mut sqlx::PgConnection, owner: &str) -> Result<Vec<SharedFact>, Failure> {
        let rows: Vec<(String, String, sqlx::types::Json<Formula>, Option<String>)> = sqlx::query_as(
            "SELECT subject, name, formula, description FROM shared_facts WHERE owner = $1",
        )
        .bind(owner)
        .fetch_all(conn)
        .await
        .map_err(|e| Failure::transient(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(subject, name, formula, description)| {
                let fact = SharedFact::new(subject, name, formula.0);
                match description {
                    Some(d) => fact.description(d),
                    None => fact,
                }
            })
            .collect())
    }
}
// Engine::builder(pool, facts).shared_facts(Kept).build()
```

The engine asks for an owner's shared facts when it saves one of its rules
and every time one runs, and evaluates the formula it is given then. So a
shared fact changed changes every rule that names it from its next run,
with no new version of any rule — no follow-up or approval of theirs
cancelled, and no baseline recorded: the rows a sweep's condition comes to
hold of by it fire at the next sweep — and a backtest tests the past with the facts as they are now:
it says what the rule as it now reads would have done. What a run read is
in its log, value by value, whatever the formula was then. A shared fact
that no longer checks is none: a rule that names it fails its runs, saying
so.

Inside a rule, a fact of the rule's own takes the place of a shared fact
of its subject and name: it is the one read. A shared fact's name is unique
among its owner's and no field, relation or fact of its subject has it; a
fact of a rule's own has none of those names either, nor a shared fact's —
unless the version the rule follows had it before the shared one came.

What the editor saves is a `Saving`: the rule, the shared facts it creates
(a fact made in the rule and ticked to be shared, or one of its own shared
later) and those it changes (a shared fact edited from inside the rule).
`Engine::check_saving` checks it whole — each shared fact
(`Engine::check_shared`; a changed one keeps its subject), then the rule
with the shared facts as they will be — and answers them. The application
stores what the saving makes and changes and saves the rule in one
transaction of its own, `Engine::create_in` or `Engine::edit_in` checking
the rule against those facts rather than what `SharedFacts` says before the
transaction commits: a refusal of either stores neither. It reads the
owner's shared facts in that transaction once it holds the owner
(`Engine::lock_owner`), which every save and rename of the owner's rules
holds too: no rename comes between what it read and what it saves.

```rust,no_run
use magic_automations::engine::{Definition, Engine, Error, RuleId, Saving, SharedFact};

# async fn stored(tx: &mut sqlx::PgConnection, owner: &str) -> Vec<SharedFact> { Vec::new() }
async fn save(
    engine: &Engine,
    pool: &sqlx::PgPool,
    owner: &str,
    editing: Option<(RuleId, &Definition)>,
    saving: Saving,
) -> Result<RuleId, Error> {
    let mut tx = pool.begin().await?;
    engine.lock_owner(&mut tx, owner).await?;
    let shared = stored(&mut tx, owner).await; // the owner's, as kept
    let owned = engine.owner_facts(&mut tx, owner).await?; // see "Facts an owner declares"
    let after = engine.check_saving(&saving, &shared, &owned, editing.map(|(_, previous)| previous))?;
    // The application's own: `saving.create` inserted and `saving.update`
    // updated in its shared facts, in `tx`.
    let id = match editing {
        Some((id, _)) => {
            engine.edit_in(&mut tx, id, saving.definition, &after, None).await?;
            id
        }
        None => engine.create_in(&mut tx, owner, "name", saving.definition, &after, None).await?,
    };
    tx.commit().await?;
    Ok(id)
}
```

A shared fact changed changes the other rules that name it too: before
storing the change, the application may check each of them with
`Engine::check_with(definition, &after, &owned, Some(definition))`, and refuse a
change that would break one.

The rest is the application's, over two functions: `Definition::shared_uses`
says which shared facts a rule names — so how many rules use one (the
editor's `SharedFact::rules`, which is never stored), which, and whether
one may be archived — and `Definition::rename_shared` renames one in a
rule. Whatever changes or removes an owner's shared facts holds the owner
first, and decides once it does: an archive counts the rules that use the
fact while it holds it. A rename is the shared fact and every rule that
names it, in one transaction holding the owner: the application renames
its shared fact, and `Engine::rename_shared_in` renames it in every rule of
the owner. A rename changes nothing that runs: each version of each rule
is renamed where it is and keeps its number, so its follow-ups and
approvals that wait still wait — renamed in what they say and what they
were filled with — and what the application tied to the version stays
tied to it; the version lists what was renamed in it, when and by whom
(`Version::renamed`). A run that read a rule before the rename fires
nothing more (`RunOutcome::Superseded`), as one that read a version since
replaced. It refuses a name that does not check, and a rule whose own fact
has the new name or that would not check renamed (`Error::Renaming`,
naming the rule).

A rule's own facts are in its definition, so they are archived and
restored with it. `Engine::describe` is told the owner's shared facts
(`Vocabulary::shared`): a fact the AI drafts is the rule's own, unless a
shared one computes the same, which the draft names instead.

### Facts an owner declares

An application may let each of its owners — a tenant — add fields of its
own to its records, kept as rows rather than columns: a table of
definitions (a field's name, kind of record and type) and a table of
values, a row per record and field, which no foreign key ties to the
record it is of. Each such field is a fact of its subject for that owner
alone: an `OwnerFact`, a subject, a name and a `KeyedValue` — the value
of the row of a related list whose key column holds the field's key, read
as the type declared. The application declares an owner's through
`OwnerFacts`, and the engine asks for them wherever it checks, saves, runs,
sweeps, backtests, describes or lists for that owner: no other owner's
rule, listing or draft knows them, and two owners may each have a field of
one name and another type.

The values are read by the rule's session, under the policies of the role
it reads as: a view per kind of record, its rows the session's tenant's and
not archived, its reference to the record declared, is what the list walks.

```sql
CREATE VIEW customer_values WITH (security_barrier) AS
SELECT id, entity_id AS customer_id, field_id, value FROM custom_values
 WHERE entity_kind = 'customer' AND archived_at IS NULL
   AND tenant_id = NULLIF(current_setting('app.tenant', true), '')::int;
GRANT SELECT ON customer_values TO automations_reader;
```

```rust,no_run
use async_trait::async_trait;
use magic_automations::engine::{Failure, OwnerFact, OwnerFacts};
use magic_automations::{Introspection, KeyedType, KeyedValue, View};

// The view's reference, which the database does not hold: from a customer,
// its values are the list `customer_values_by_customer`.
let declared = Introspection::new().view(
    View::new("customer_values")
        .primary_key(&["id"])
        .references(&["customer_id"], "customers", &["id"]),
);
# let _ = declared;

struct Fields;

#[async_trait]
impl OwnerFacts for Fields {
    async fn facts(&self, conn: &mut sqlx::PgConnection, owner: &str) -> Result<Vec<OwnerFact>, Failure> {
        let rows: Vec<(i64, String, String, Vec<String>, Option<String>)> = sqlx::query_as(
            "SELECT id, name, type, options, description FROM custom_fields \
             WHERE tenant = $1 AND entity_kind = 'customer' AND archived_at IS NULL ORDER BY id",
        )
        .bind(owner)
        .fetch_all(conn)
        .await
        .map_err(|e| Failure::transient(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(id, name, ty, options, description)| {
                let ty = match ty.as_str() {
                    "integer" => KeyedType::Integer,
                    "float" => KeyedType::Decimal,
                    "boolean" => KeyedType::Boolean,
                    "date" => KeyedType::Date,
                    "list" => KeyedType::List(options),
                    _ => KeyedType::Text,
                };
                let mut value = KeyedValue::new("customer_values_by_customer", "field_id", id.to_string(), "value", ty);
                value.description = description;
                OwnerFact::new("customers", name, value)
            })
            .collect())
    }
}
// Engine::builder(pool, facts).owner_facts(Fields).build()
```

Its list is many-to-one relations, if any, then one one-to-many relation:
the subject's own rows of values, or those of a row it leads to. It is
nullable — a record may have no row for the field.

A rule names one as it names a field — `color == "red"`,
`customer.color` from an order — in its condition, an aggregation's field
or filter (`count` of the orders whose `express` is true), a question to
the AI and its texts; a list's options are the values it compares with.
It is read in SQL, a subquery of the list by the key: a condition over it
is computed in the database. The stored text is read as the type declared,
and a text that is not one of it — `four` for an integer, `2023-02-30` for
a date — is null, never an error of the statement; a sweep goes on over
the other rows. An integer is `[+-]digits`, a decimal a number with an
exponent of two digits at most, a boolean `true`/`false`, `t`/`f`,
`yes`/`no`, `y`/`n`, `on`/`off` or `1`/`0`, a date `YYYY-MM-DD`.

A field archived is no longer declared, and no longer a fact: a rule that
names it is refused when it is saved (`condition`, naming it), and fails its
runs, saying so, without a retry; declared again, it runs as it did.

An owner's fact has no field's, relation's or defined fact's name of its
subject: one that has is none, and the field of that name is read. Of two
of one subject and name, the first the application gives is read.
`Engine::check_owner_fact` says so — and refuses another of the owner's
facts' name of its subject, and a shared fact's — for an application to
ask before it keeps a field. Where an owner's fact and a shared fact of its
subject share a name — the shared one came first — the shared one is read,
and no shared fact is made with an owner's fact's name. A fact of a rule's
own takes the place of either, and is not saved with an owner's fact's
name unless the version it follows had it before the owner's came. A fact
whose formula reads a name another took the place of reads what took it:
a filter by `express` that a shared fact `express` took the place of is a
filter by a calculated fact, which no filter reads, so that fact is none
and what names it is refused, saying so.

`Engine::listing(owner)` is what an editor lists for an owner: the
catalogue's facts and the owner's, each of kind `keyed`, typed as declared
and described, a list's options its values. `Engine::facts_for(&owned)` is
the facts an owner's rules are read with, for `Definition::shared_uses`,
`Definition::rename_shared` and `Definition::owner_uses` — the owner's facts
a rule reads, wherever it names them and in the fields and filters of the
aggregations of the facts of its own and the shared facts it names, so an
application can say which of its values a rule's runs must be able to read;
`Engine::check_saving` and
`Engine::check_with` take the owner's facts as they take its shared ones,
read in the transaction that saves (`Engine::owner_facts`). An application
whose records keep such values for all its owners alike declares them once,
`Facts::define_keyed`.

A table whose value column already holds the type — a number in a
`numeric`, a day in a `date` — is read as it is, with no text parsed:
`KeyedValue::native()`, its column's type checked against the fact's when
it is defined. Besides text, integer, decimal, boolean, date and a list, a
keyed value is read as a moment (`KeyedType::Timestamp`, from a
`timestamptz` and only natively), a choice (`KeyedType::Choice`: options
compared by value and listed with their labels, `ListedFact::labels`), or
whether the record has a row of the key at all (`KeyedType::Present`: a
boolean, never null).

### Fields of `magic_fields`

With the `magic_fields` feature, an application that keeps its owners'
fields with [`magic_fields`](https://docs.rs/magic_fields) — a table of
values `magic_fields_create_values` created, a column per type — has each
of them as a fact of the owner's with nothing of its own but saying which
fields each owner has: `fields::OwnerFields`, a field (`magic_fields::Field`)
of a subject and the list of the subject's rows of values, its words
(`OwnerField::description`, `OwnerField::label` of an option); and
`fields::FieldFacts` is the `OwnerFacts` the engine is handed. A fact is
named by the field's key and read from the column of its type, each
record's value found by its owner and field through the table's primary
key — the typed columns' own indexes serve a search for a value, which a
condition, read record by record, is not. A key that is not a fact's name
(`plate-number`, `in`) makes no fact unless `OwnerField::name` gives one.
A number the fact's type cannot hold (a fraction as an integer) is null:

| Field | Fact | Read from | A condition says |
|---|---|---|---|
| text, email, phone | text | `value_text` | `plate == 'ABC-123'` |
| integer | integer | `value_num` | `visits >= 4` |
| decimal | decimal | `value_num` | `score > 1.5` |
| yes or no | boolean | `value_bool` | `vip` |
| date | date, as midnight UTC | `value_date` | `joined < timestamp('2025-01-01T00:00:00Z')` |
| moment | timestamp | `value_ts` | `seen > now - duration('24h')` |
| choice | one of its options, by id; listed by label | `value_option_id` | `tier == '<the option's id>'` |
| multiple choice | whether it holds any option, `<key>`; per option, whether it holds it, `<key>_<the option's id in hex>` | `value_option_id` | `colors`, `colors_019b2a6f1b0c7c1e9b3a0d2e4f6a8b9c` |
| reference | whether it is set | `value_<kind>_id` | `manager` |
| multiple reference | whether it holds any | `value_<kind>_id` | `photos` |

A field of a type the version does not know is no fact. A backtest reads a
field's past value where the application keeps one: `History::table_at`
of the table of values' subject, a `SELECT` with its columns as they were.

```rust,no_run
# #[cfg(feature = "magic_fields")]
# mod example {
use async_trait::async_trait;
use magic_automations::engine::{Engine, Failure};
use magic_automations::fields::{FieldFacts, OwnerField, OwnerFields};
use magic_automations::{Catalog, Facts};
use magic_fields::{Field, Rules};
use sqlx::PgConnection;
use uuid::Uuid;

/// Each tenant's fields of its customers: texts, for the example's sake.
struct Fields;

#[async_trait]
impl OwnerFields for Fields {
    async fn fields(&self, conn: &mut PgConnection, owner: &str) -> Result<Vec<OwnerField>, Failure> {
        let rows: Vec<(Uuid, String, String)> =
            sqlx::query_as("SELECT id, key, name FROM fields WHERE tenant = $1 ORDER BY id")
                .bind(owner)
                .fetch_all(conn)
                .await
                .map_err(|e| Failure::transient(e.to_string()))?;
        Ok(rows
            .into_iter()
            .map(|(id, key, name)| {
                let field = Field::new(id, key, Rules::text(100));
                OwnerField::new("customers", "customer_values_by_owner", field).description(name)
            })
            .collect())
    }
}

async fn engine(pool: sqlx::PgPool, catalog: Catalog) -> Engine {
    Engine::builder(pool, Facts::new(catalog))
        .owner_facts(FieldFacts::new(Fields))
        .build()
}
# }
```

## Reading facts

A `Query` reads facts of the rows of a subject — every row the role sees,
a sweep, or the rows of some keys, such as the row an event is about — in
one SQL statement however many rows and aggregations it reads. Every value
it holds is a bound parameter, and every identifier the catalogue's.

```rust,no_run
use magic_automations::{At, Facts, Scope};
use std::time::SystemTime;

async fn sweep(pool: sqlx::PgPool, facts: &Facts) -> Result<(), Box<dyn std::error::Error>> {
    let query = facts
        .query("customers")?
        .select("name")?
        .filter("spent_30d > 1000.0 && tier == 'gold'")?;
    assert_eq!(query.in_database(), ["spent_30d > 1000.0"]);
    assert_eq!(query.in_memory(), ["tier == 'gold'"]);

    let mut tx = pool.begin().await?;
    sqlx::query("SET LOCAL ROLE automations_reader").execute(&mut *tx).await?;
    for row in query.fetch(&mut *tx, &Scope::All, &At::new(SystemTime::now())).await? {
        if row.holds() {
            println!("{:?}: {:?}", row.key(), row.facts());
        }
    }
    Ok(())
}
```

The database computes the conditions joined by `&&` that compare facts and
constants — `==` and `!=` as CEL has them for null, strings by their code
points whatever the column's collation, a column an index serves compared
bare — or test strings. Arithmetic, a conversion, `?:`, an equality over an
operation that can fail, a NaN, a timestamp or duration finer than the
database's microsecond, and a registered fact are evaluated in memory, on
the rows the statement returns. A condition that has an error
for a row — a null compared with `<` — does not hold of it, in the database
as in memory.

Which rows the statement reads, of the subject and of every list an
aggregation runs over, is row-level security's to decide: run it in a
transaction as the automations' role. `Query::fetch` runs on the executor
it is given, as whatever role that is: a role that bypasses row-level
security reads every row ([Security](#security)). `Query::explain` runs
`EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` over that same compiled,
parameterized statement and returns PostgreSQL's raw JSON plan array for
query-cost diagnostics.

## The engine

The engine runs rules over the facts. Its tables are in the schema
`magic_automations`: `engine::install` makes them, or a migration of the
application runs `engine::migration(n)` for each step. Where TimescaleDB is
installed, the run log is a hypertable kept 12 months and compressed; the
crate never needs it.

A rule is a `Definition`, kept as JSON: a subject, a trigger, a condition,
an optional question to the AI, guards, actions and a time zone. Saving one
checks it against the facts — the condition, every `{{fact}}` its actions
use, the operations it writes — and editing one saves a version: each run
logs the version that ran.

```rust,no_run
use magic_automations::engine::{
    self, Action, Channel, Content, Definition, Engine, Existing, Guards, Interval, QuietHours,
    Trigger,
};
use magic_automations::{Catalog, Facts};

async fn rules(pool: sqlx::PgPool) -> Result<(), Box<dyn std::error::Error>> {
    engine::install(&pool).await?;
    let facts = Facts::new(Catalog::introspect(&pool, "automations_reader").await?);
    let engine = Engine::builder(pool, facts).build();

    let overdue = Definition::new("customers", Trigger::sweep("daily 09:00".parse()?))
        .condition("days_overdue > 0")
        .guards(
            Guards::default()
                .cooldown(Interval::days(7))
                .max_per_run(500)
                .quiet_hours(QuietHours { from: "21:00".parse()?, to: "08:00".parse()? }),
        )
        .action(Action::Send {
            channel: Channel::WhatsApp,
            to: "{{phone}}".into(),
            content: Content::Text { subject: None, text: "{{name}}, your account is overdue.".into(), html: None },
        })
        .action(Action::FollowUp {
            after: Interval::days(3),
            recheck: None,
            then: vec![Action::notify("collections", "{{name}} still owes", "{{days_overdue}} days overdue")],
        })
        .time_zone("America/Mexico_City");
    let rule = engine.create("acme", "Overdue accounts", overdue, Some("ann")).await?;
    engine.activate(rule.id, Existing::Skip).await?;

    let running = engine.start().await?;
    // …
    running.stop().await;
    Ok(())
}
```

### Triggers

| Trigger | Runs | Fires for |
|---|---|---|
| `Event { types, key }` | each event of those types of the rule's owner (`Event::owner`), handed to `Engine::handle` | the rows its subject (`ce-subject`) or a JSON pointer of its body names, that the condition holds of — once per event however often it comes |
| `Sweep { schedule, fires }` | at each tick: `every 15m`, `daily 09:00 18:30`, `daily mon wed fri 09:00` (on those days alone), in the rule's time zone, once in however many processes | the rows the condition became true of since the last sweep — since the rule was activated, for the first ([A sweep's baseline](#a-sweeps-baseline)): once each time a row enters the state, not at every sweep it stays in it; with `fires: EveryRun` (`"fires": "every_run"`), every row it holds of, at every sweep, except a row whose earlier firing has not finished yet (a message waiting for quiet hours, a wait, an approval): it fires again once that has (its run logs `repeated`). `Trigger::sweep(schedule)` and `Trigger::sweep_every_run(schedule)` make one |
| `Manual` | only when asked | — |

Any active rule runs when asked, too: `Engine::run(rule, keys, request,
by)`, once per request id.

An event is its owner's: `Event::new(owner, id, ty, body)`, and
`Engine::handle` runs only that owner's rules for it — another owner's
neither run nor log it.

An application holds an owner's rules back with `Builder::owners`: its
`Owners::run(owner)` says whether they run now (a tenant whose subscription
to the automations lapsed, say). The engine asks before an event runs an
owner's rules — only when one listens to it — and before a due sweep does,
once per owner each pass, so it answers from memory. Held back, nothing of
the owner's runs or is logged, and its rules, jobs and log stay as they are;
a sweep rule stays due, and once the owner runs again it is swept once, at
its latest tick, while an event handed meanwhile is not run later. A
`Failure` fails the event, to be handed again, and leaves the sweeps due. A
rule run or swept on request (`Engine::run`, `Engine::sweep`) and the jobs
of firings already made are not asked about: refusing a request is the
application's.

With the `jetstream` feature, `engine::jetstream::Listener` hands the
engine the events of a stream — CloudEvents in binary mode, as a
[magic_events](https://github.com/rsansores/magic_events) relay publishes
them — through a stream of its own that sources it: interest retention, so a
message stays until the engine has handled it, and a `max_age`. An event the
engine failed on comes again, unless it is given up for rows that always take
too long ([what a sweep reads](#what-a-sweep-reads)); what fired for it does
not fire again. Each
event names its owner in the extension attribute `owner`, the header
`ce-owner` (`jetstream::OWNER_HEADER`), or where `Listener::owner` reads
it — a token of the subject, for a magic_events relay, which writes no
`ce-owner`: `subject = "customers.{tenant}.{id}.paid"` is published as
`shop_events.customers.<tenant>.<id>.paid`, the relay's prefix a token of
its own. An event with no owner is acknowledged, logged, and runs no rule.
`Listener::source` adds another stream — the business events of an
application beside its changes, say — and the engine hears both.

An application registers the event types it emits with the engine —
`Engine::builder(..).event(EventType::new("order.delivered.v1",
Some("orders")).key(EventKey::Body("/ids".into())).owner(OwnerAt::Body("/tenant".into())))`
— and a rule listening to one reads its rows where its type says, whatever
key it stored, and the listener its owner there (`OwnerAt::Attribute` is
`ce-owner`); a rule about another subject is refused when saved and, saved
before the type was registered, each such event, in its log. `Engine::events` lists them, for an editor's catalogue, whose event
types take the same `key` and `owner`; the AI is told neither.

### What a sweep reads

A sweep asks which rows are in a state now. Reading them all to answer costs
what the table holds, at every tick of every rule. So a table can say what
changes in it, and a sweep then reads the rows that changed, those related
to one that did, and those whose time came. In a migration of the
application, after the engine's own:

```sql
-- The column that holds what the application gives as a rule's owner.
SELECT magic_automations.watch_table('customers', 'tenant_id');
SELECT magic_automations.watch_table('orders', 'tenant_id');
-- None: a catalogue every owner's rules share.
SELECT magic_automations.watch_table('districts');
```

It is run by the table's owner, who needs `USAGE` on the schema
`magic_automations` and `EXECUTE` on its functions, which are granted to
nobody. The triggers it makes write a note of each changed row in the
transaction that changes it: only of the columns an active sweep reads, and
nothing at all when no rule reads the table or no engine has run for an hour.
There are two exceptions, whether or not a rule reads the table or an engine
runs: a `TRUNCATE`, and a transaction under `REPEATABLE READ` or
`SERIALIZABLE`, whose snapshot may be too old to tell. Each leaves one note of
each table it changes, and they stay until an engine runs: where none will
again, take the triggers off. A write waits for no engine.
`magic_automations.unwatch_table` takes them off; a table renamed is watched
again.

A rule is read by its changes once every table it reads says them: the
subject, those its facts walk to, and the lists its calculated facts run over.
Until the engine is certain that no change can be missed, and whenever that is
in doubt, it reads every row of the subject instead: a page of 500 keys at a
time, each page a transaction of its own, resting between them, and going on
at the next run where one stopped. Nothing is decided differently: what
fires is what would have with every row read at every tick.

| What | A sweep reads |
|---|---|
| a column of the row or of a related one, a calculated fact over a list, an owner's fact | the rows a change reached |
| a comparison of a date with `now`, moved by a constant; a window of hours, days or weeks | those, and each row at the moment its answer may change |
| a registered fact | the rows a change of its inputs reached, with `Builder::revision`; every row at every tick without |
| `now` in an aggregation's filter, or in another form than those | every row, at every tick |
| a window of hours or days, or a time and no window, over a `timestamp` without time zone in a named zone | every row, at every tick |
| a view that joins, groups or says no table ([Views](#views)), a continuous aggregate, a table not watched | every row, at every tick |
| an activation, an edit of the condition or the subject, a shared or owner's fact it reads defined anew, a `TRUNCATE` | every row, once |
| a related row that over 50,000 hang from, or over 50,000 changes waiting for the rule | every row, once |
| half an hour or more with no engine running | every row, once |

Reading a row costs what its facts do: a count over its whole history reads
that history each time the row is read.

**What a rule may see** can change with no change to any row it reads. A
column its row-level security policies compare is noted as its own are. What
a function decides is not, so a rule over a table whose policy asks one is
read whole at every tick — unless the application announces the function, and
so undertakes to tell the engine whenever its answer changes:

```rust,no_run
use magic_automations::{engine::{Engine, Error}, Introspection};

// The policies ask `app.may_see(node_id)`.
fn options() -> Introspection {
    Introspection::new().announces(&["app.may_see"])
}

// In the transaction that changes a permission, or who a rule reads as.
async fn permissions_changed(
    engine: &Engine,
    tx: &mut sqlx::PgConnection,
    owner: &str,
) -> Result<(), Error> {
    engine.recheck_in(tx, owner).await
}
```

Or the table that decides it says so, by a statement trigger for each event,
naming the owner's column and, for an update, the columns that count:

```sql
CREATE TRIGGER permissions_given AFTER INSERT ON permissions
    REFERENCING NEW TABLE AS new_rows FOR EACH STATEMENT
    EXECUTE FUNCTION magic_automations.note_recheck('tenant_id');
CREATE TRIGGER permissions_changed AFTER UPDATE ON permissions
    REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows FOR EACH STATEMENT
    EXECUTE FUNCTION magic_automations.note_recheck('tenant_id', 'user_id', 'action');
CREATE TRIGGER permissions_taken AFTER DELETE ON permissions
    REFERENCING OLD TABLE AS old_rows FOR EACH STATEMENT
    EXECUTE FUNCTION magic_automations.note_recheck('tenant_id');
```

Either has each sweep of that owner read every row once, by pages, at its
next tick. A function announced whose change is not told leaves rules that
miss it.

The rest is for an application to set up as it needs:

- **`Builder::revision(text)`** is what the application's own code that
  decides rows is at — a registered fact's function, a function a policy
  asks. Another one has every rule read whole once. The same in every
  process of a release.
- **`Builder::review_every(duration)`** has each sweep read every row once
  that passed since it last did. Triggers do not see TimescaleDB's
  `drop_chunks`, a session in replica mode, a disabled trigger, nor a
  statement on a partition rather than its table: this finds what they
  missed, or `Engine::recheck_in` right after.
- **`Session::begin_keys`** sets the transaction up to list the keys of an
  owner's rows, seen by the rule or not, for a rule that sees few rows of many:
  listed as the rule reads, a page of them reads far. Rows whose owner's column
  is null are every owner's, and are listed too: the role it sets must see
  them as well, or those a rule may see are never walked. They are only keys:
  each row is then read as `Session::begin` says, and one the rule does not see
  is never told of. It is asked of a subject watched with an owner's column.
- **An index** that leads with the owner's column and the key serves the
  pages, and one that leads with each foreign key a list is walked by; the
  [linter](#the-linter) names those missing.
- **`Engine::backlog`** counts the changes that wait to be told to the
  rules, up to 100,000: near none while an engine runs.

`Engine::start` sweeps the rules side by side, a page of each owner's at a
time, on half of the pool's connections and four of them at most. A statement
that reads a rule's rows is given 5 seconds; one that takes longer, or fails
for a value of some row, is made again of fewer rows until the row is found.
That one is logged with its error (`Entry::Evaluated`) and read again later,
after a wait that grows up to an hour, and the rest are decided. A run that
finds 20 such ends there. A sweep logs a row that took too long with no key
(`LogEntry::key` is `None`), unless this version of the rule fired for it: a
read may be slow whatever the row, and the rule may not see that one. Its key
is in a warning of `tracing`.

The rows an event names, or a request (`Engine::run`), are read the same way,
and one that cannot be read is always logged by its key, which whoever named
it knows. The others are decided; when there is none, the run ends
`RunOutcome::Failed`. `Engine::handle` fails, for the event to be handed
again, while any of its rows took too long: what fired does not fire again. An
event handed 5 times or more, over an hour or more, whose rows still take too
long is given up, so that it does not hold back those after it:
`Engine::handle` answers `Ok`, and its run ends `RunOutcome::Failed` with the
reason. The `jetstream` listener hands such an event again after a minute,
then after twice the wait each time, up to half an hour: about seven times in
all. One that failed for anything else waits from a second to a minute, as
ever.

### A sweep's baseline

A sweep that fires on entering a state fires for what enters it from its
activation on, not for what was in it already: a rule over a year of overdue
accounts says nothing of them the minute it is switched on. Activating it
(`Engine::activate(rule, Existing::Skip)`, the default) leaves it waiting
for its baseline: the engine reads the rows its condition holds of and
records them as in the state, and fires nothing. A row recorded fires once
it left the state and entered it again. No date is involved, so an event of
last week a device sends today fires, and so does a condition over a state
no column dates.

`Existing::Include` asks for those rows too: the first sweep fires for every
row the condition holds of, those the rule fired for before it was
deactivated among them, within the rule's cooldown and its other limits.
`Engine::count_holding(rule)` says how many they are, read as a sweep reads
them, for the application to say before anyone chooses.

An edit of the condition of an active rule waits for a baseline too: the
rows the new condition holds of and the one before did not are recorded, and
fire nothing. Those the one before held of already, as the baseline is read,
and which waited for the next sweep, still fire — unless the condition
before could not be read three times over, as too slow, refused by the
database or naming a fact there is no longer: which rows it held of is not
known then, and every row is recorded, as its log says. A database that was
lost or busy meanwhile counts for none of the three. What a condition reads
is its text, the time zone and the rule's own facts whose name is in it, or
in a formula of theirs; an edit of anything else — a text, a recipient, the
schedule, a limit — records nothing. An edit of the subject, or one that
makes a sweep of a rule that was none, records every row, as an activation
does.

`Engine::start` records what waits at every poll, apart from its sweeps, in
one process however many run: a second or so after the activation, never at
the schedule's next tick. It reads the rows a page at a time, as a sweep
does, so a row that enters the state between the commit of the activation and
the moment its page is read is recorded with the rest, and does not fire; what
enters after it, before the first tick, fires at the first tick. Four are
read at once at most, on half the pool's connections at most — the pool
needs two or more, for one to be renewed as it is read —, and a slow one
delays the others only when all of them are. A row whose condition cannot be
computed is recorded as in the state, so that it does not fire for having
been unreadable, and is read again later; a baseline that finds 20 such, or
could read no other row, fails. While a rule waits
(`Rule::awaits_baseline`), no sweep of it runs: a tick that comes due runs
once it is recorded, and `Engine::sweep` is refused with
`Error::BaselinePending`. A baseline that fails is logged and tried again,
each time after twice the wait, up to five minutes: a rule whose condition
can never be read is never swept, and its log says why. One that is long to
read renews its
lease, and one its process did not finish is taken by another once the lease
runs out, in two minutes at most. None ever fires.
An edit, a deactivation or an archive meanwhile cuts the read short, and an
engine that stops leaves it to the next. An application that calls
`Engine::sweep_due` itself, without `Engine::start`, calls
`Engine::take_baselines` too, in a task of its own: it ends once every rule
that waited was tried. `Engine::take_baseline(rule)` records it at once —
what a test calls after it activates, and an application before it sweeps a
rule on request while `Owners` holds its owner back — and
`Engine::take_baselines` every one that waits.

Its run logs what asked for it (`Cause::Baseline`) and how many rows it
recorded (`RunOutcome::Recorded`), and is listed among the rule's
(`Engine::rule_runs`). It makes no firing and no job, counts for no limit
and asks the AI nothing.

A rule active before the schema's version 8 keeps what it held: the upgrade
records nothing of it. An event rule, a rule run only when asked and a sweep
with `fires: EveryRun` have no baseline; each sweep of the last settles which
rows are in the state, those it did not fire for among them — a limit
reached, an engine stopped —, so that an edit to firing on entering fires
for none of them. And only the rule's own edits are compared: when a shared
fact its condition names changes, in the save that edits the rule or in
another, or an owner's fact, the rows the condition holds of from then on
enter the state, and fire at the next sweep.

### Evaluation

For each row a trigger names, the engine reads the facts the rule uses in
one statement, as its `Session` sets the transaction up — the role, and
whatever its row-level security reads — so a rule sees what its identity
may. A row an event or a request names that the read does not return —
its role may not see it, or it is gone — is logged as such
(`Entry::NotReadable`) and counted apart on the run's end
(`Entry::Finished::not_readable`), not as a row the condition does not
hold of: a keyed read computes the condition beside the facts rather than
filtering by it, so a row it reads and the condition is false of is logged
with its facts. A follow-up that cannot read its row again says so
(`Outcome::NotReadable`). The condition decides; for the rows it holds of, and only those, the
AI condition (`AiCondition`: a question, the facts the AI is told, the
fields it extracts, a least confidence) asks the application's `Ai`, whose
yes or no, confidence, fields and cost are logged; a yes of less than the
least confidence does not fire. That threshold is a confidence from 0 to 1,
or from what the application allows: `Engine::builder(..).thresholds(0.5..=0.99)`
refuses a rule saved with any other at `ask.threshold`
(`InvalidCode::Threshold`), while one saved before the range was narrowed
still runs, and is saved again — edited, or a shared fact it names
renamed — as long as it keeps that threshold. The AI is told the
facts the condition lists and no other: a `{{fact}}` its question quotes
must be one of them, or the rule is refused (`ask.question`), and the
question is filled with those alone. An `Ask` action is held to its own
`facts` the same way. Then the guards: a
cooldown per row, a most per hour and a most per run (the rows of a sweep
they defer fire at the next one), and quiet hours, during which a message
waits rather than goes. A firing whose every job died told nobody: the
cooldown and the most per hour do not count it — until one of its jobs is
retried by hand — though its event, handed again, still fires once. One sweep of a rule runs at a time, start to end
(another is refused, `Error::Sweeping`, and a due tick waits for it), and
a row is decided under its rule's lock, so an entry fires once; sweeps of
other rules, the same owner's among them, go on meanwhile, be it the AI that
one waits for; a rule
deactivated, archived or edited while it runs fires no more of that run. `Engine::halt` turns a rule's kill switch on, `Engine::halt_all`
every rule's: nothing fires and no job runs until it is off.

### Actions

| Action | Does | What runs after it has |
|---|---|---|
| `Notify` | a notice, by the application's `Notifier`, written as a message is | — |
| `Send` | a message through `magic_channels`, by the owner's `Channels` | — |
| `Execute` | a write of the application, by its `ActionExecutor` | — |
| `Document` | a document, by its `Documents` | `{{document.name}}`, `{{document.url}}` |
| `Ask` | a question to the `Ai` | `{{ai.answer}}` |
| `FollowUp` | waits, then reads the row again | runs only if the condition still holds |
| `Approval` | asks people (`Engine::approve_in`, `Engine::reject_in`) | runs once approved; expires unanswered |

What a message says (`Content`) is a provider's template and its
variables, a text (`Content::Text`, with an optional HTML version), or
blocks (`Content::Blocks`): a heading, a paragraph, a table of a label and
its value per row, a button to an `https://`, `http://` or `mailto:` link
(a `{{…}}` it starts with is the link itself; one inside it is a part of
it, percent-encoded). An email gets blocks as HTML of one column that reads on a phone — every
style inline, tables as wide as the screen, no image and no script, every
value filled in escaped — with their text beside it, a fragment the
application puts in its own frame; any other channel gets the text. A
notice (`Notify`) says what a message says, written, never a template
(`NoticeContent`, text or blocks): its subject is the notice's title, and
it has one; `Notice::html` carries the HTML. A notice stored with a
`title` and a `body` reads as a text of that subject.

```rust
use magic_automations::engine::{Action, Block, Channel, Content, Row};

let receipt = Action::Send {
    channel: Channel::Email,
    to: "{{customer.email}}".into(),
    content: Content::Blocks {
        subject: Some("Your order {{id}}".into()),
        body: vec![
            Block::Heading { text: "Thank you, {{customer.name}}".into() },
            Block::Table { rows: vec![Row::new("Total", "{{total | money}}")] },
            Block::Button { label: "See your order".into(), url: "https://example.com/orders/{{id}}".into() },
        ],
    },
};
# let _ = receipt;
```

Each action of a firing is a job, its idempotency key the rule's version,
the row, the window (the event, the sweep's tick, the request) and its
place in the rule: it runs once. A job that fails for a while
(`Failure::transient`, a provider's 5xx or 429) runs again after a growing
wait, as often as allowed; one that fails for good — a refusal, a timeout,
which may have sent — is dead at once, and runs again only by
`Engine::retry`. A job whose process stopped while it ran is dead, never
run twice. An approval is answered in the application's transaction
(`Engine::approve_in`, `Engine::reject_in`; `approve` and `reject` in one
of their own), and refused once answered, expired or cancelled; what an
owner has waiting, across its rules, is `Engine::waiting_approvals`, each
with its rule, version, row and what its notice said, a page at a time.
A new version cancels the follow-ups and approvals that wait;
deactivating a rule cancels every job it has not run — and a job running
as it is deactivated leaves nothing to run after it, nor a retry. The log
says why each was cancelled as a `CancelCause` (`new_version`,
`deactivated`, `archived`), for a front end to word in its language.

### Delivery statuses

Each message an action sends through `Channels` — email, WhatsApp, chat —
carries its job's reference as its `magic_channels` `Message::reference`:
`automations:job:` and the job's id (`JobId::reference`), the same however
often the job runs, one job's alone, and short enough for any provider.
A `Notifier` or an `ActionExecutor` that sends a message of its own is
given it too, as `Origin::reference`, to set on it.

A provider hands the reference back in each status it posts of the
message. The application's webhook reads them (`magic_channels`'
`DeliveryWebhook`) and hands each to `Engine::record_delivery(owner,
update)`: the job's `Job::delivery` becomes its status, and the run log
says so — an `Entry::Delivery` of the job's run, with the provider's id
of the message and why it failed. A status never goes back: sent, failed,
delivered, read, in that order, each replacing only those before it, so a
read posted before the delivery keeps the message read, and a status
posted twice is logged once — and an email bounced after its server took
it stays delivered. A reference names one message: a notifier that tells
several people gives one of them the job's reference, or each its own,
for the statuses of messages that share one are taken as one message's.
The provider's moment, where it gives one, is the entry's `at`; a
retried job sends a new message, and forgets its last one's status — a
status of the last message that arrives after the retry is taken as the
new one's, its `message_id` telling them apart in the log.
`record_delivery` says whether it recorded
the status: not one of another owner's job, of a job `Engine::prune`
deleted, nor one whose reference `JobId::from_reference` does not read —
a message of the application's own. `Engine::job(owner, job)` reads the
job a reference names: its run, rule, version, row, step and status.

```rust,no_run
use magic_automations::engine::Engine;
use magic_channels::{DeliveryWebhook, WebhookRequest};

/// The statuses `owner`'s provider posted in `request`.
async fn statuses(
    engine: &Engine,
    webhook: &dyn DeliveryWebhook,
    owner: &str,
    request: &WebhookRequest<'_>,
) -> Result<(), Box<dyn std::error::Error>> {
    for update in webhook.parse_status(request)? {
        if !engine.record_delivery(owner, &update).await? {
            // A message of the application's own, or a status no further
            // than the one the job has.
        }
    }
    Ok(())
}
```

The provider's id of a message is known only from its statuses: a
`magic_channels` 0.4 send answers nothing but whether it was taken.

### Formats

A fact in a text is written as it reads — `{{balance}}` is `48320.5` — or,
as `{{balance | money}}`, as the application writes money: the currency,
the separators and the language are the application's, never the crate's.

| Format | Of a fact of type | `Neutral` writes |
|---|---|---|
| `number` | `int`, `double` | `48320.5` |
| `money` | `int`, `double` | `48320.50` |
| `percent` | `int`, `double`, a fraction | `15.5%`, of `0.155` |
| `date` | `timestamp` | `2026-12-07`, the day in the rule's time zone |
| `datetime` | `timestamp` | `2026-12-07T09:30:00-06:00`, there |

A format that is none of these is refused when the rule is saved
(`InvalidCode::UnknownFormat`), and so is one asked of a fact it does not
write — money of a name, a date of a count, any format of what the AI said
(`InvalidCode::FormatType`) — at the part that says it: a formatted text
never fails at run time for its format. A null fact is written as nothing.

The application writes them by a `Formatter`, given to the builder
(`Builder::formatter`) as it gives its `Notifier` or its `Channels`: asked,
for each formatted placeholder of an action or a question to the AI, with
the rule's owner, the format and the value, and — for a timestamp — the
offset of the rule's time zone at that moment, so it needs no time zone
data of its own. A date field is its own day whatever the zone: its offset
is 0. Unless it gives one, the engine's is `Neutral`, which writes for no
locale, as the table says; a formatter that writes some formats its own way
hands the others to it.

`Grouped` writes them as the application sets it up, with no code of its
own: a currency sign before the amount, the thousands and decimal
separators, and a `strftime` pattern for a date and for a moment
(`Grouped::new().currency("$").date("%d/%m/%Y")?`) — `$48,320.50`,
`48,320.5`, `07/12/2026` — and `Neutral`'s way for the rest.

```rust,no_run
use magic_automations::engine::{Engine, Failure, Format, Formatter, Formatting, Neutral};
use magic_automations::{Facts, Value};

/// Each owner's currency, as the application keeps it.
struct Money;

#[async_trait::async_trait]
impl Formatter for Money {
    async fn format(&self, formatting: &Formatting) -> Result<String, Failure> {
        match (formatting.format, &formatting.value) {
            (Format::Money, Value::Double(amount)) => {
                Ok(format!("{} {amount:.2}", currency_of(&formatting.owner)))
            }
            _ => Neutral.format(formatting).await,
        }
    }
}

fn currency_of(owner: &str) -> &'static str {
    if owner == "acme" { "MXN" } else { "USD" }
}

fn engine(pool: sqlx::PgPool, facts: Facts) -> Engine {
    Engine::builder(pool, facts).formatter(Money).build()
}
```

### Switches in the application's transaction

`Engine::activate_in` and `Engine::deactivate_in` take the application's
transaction, so that the record it keeps of the change — an audit row —
and the rule's state commit together or not at all (`Engine::activate` and
`Engine::deactivate` are the same, each in a transaction of its own).

A rule is archived (`Engine::archive_in`) rather than deleted: it is
inactive; every job it has not run — follow-ups, approvals that wait,
retries — is cancelled (`CancelCause::Archived`); a sweep of it under way
loses its lease and fires nothing more; no event, sweep, request, follow-up
or approval runs it; and its name is free, so the owner may make another
rule of it. `Engine::rules(owner, RuleStatus::Archived)` lists the archived
apart from the live ones, and `Rule::archived_at` says when. Restoring one
(`Engine::restore_in`) brings it back inactive, refused with
`Error::NameTaken` when a live rule has its name meanwhile. Archiving an
archived rule is refused with `Error::Archived` — as are activating,
running and editing one — and restoring a live one with
`Error::NotArchived`: the application answers both as a conflict. Both hold
the owner (`Engine::lock_owner`), so a create or another restore of the
same name waits for them.

`Engine::rename_in` renames a rule in the application's transaction, and
answers it renamed. The name is checked as a create checks it; another live
rule of the owner's with that name is `Error::NameTaken`, and an archived
rule is `Error::Archived`, restored first. A rename saves no version and
cancels nothing: the rule stays active, and what waits of it still waits.
It holds the owner too, so a create of the same name waits for it, or it
for the create.

A shared fact a rule names may be archived while the rule is: restoring
the rule restores the archived shared facts it names, in the same
transaction. `Engine::restore_in` answers the rule restored, and its
definition says which shared facts it names — given the owner's shared
facts live and archived, so the application keeps a live shared fact from
taking an archived one's name. A shared fact renamed is renamed in the
archived rules that name it too, unchecked, so restoring one does not
revive an old name — but for an archived rule whose own fact has the new
name, which keeps the old one, and fails its runs saying so until it is
edited, or a shared fact of that name is made again:

```rust,no_run
use magic_automations::engine::{Engine, Error, RuleId, SharedFact};

# async fn all_shared(tx: &mut sqlx::PgConnection, owner: &str) -> Vec<SharedFact> { Vec::new() }
# async fn unarchive(tx: &mut sqlx::PgConnection, owner: &str, names: &[String]) {}
# async fn audit(tx: &mut sqlx::PgConnection, what: &str, rule: RuleId) {}
async fn restore(engine: &Engine, pool: &sqlx::PgPool, rule: RuleId) -> Result<(), Error> {
    let mut tx = pool.begin().await?;
    // Holds the owner; `NotArchived` and `NameTaken` are the application's 409.
    let restored = engine.restore_in(&mut tx, rule).await?;
    let owner = &restored.owner;
    // The application's own: the owner's shared facts, live and archived.
    let shared = all_shared(&mut tx, owner).await;
    let owned = engine.owner_facts(&mut tx, owner).await?;
    let names = restored.definition.shared_uses(&engine.facts_for(&owned), &shared);
    // The application's own: those of `names` that are archived, restored.
    unarchive(&mut tx, owner, &names).await;
    audit(&mut tx, "restored", rule).await;
    tx.commit().await?;
    Ok(())
}
```

### Describing a rule in words

`Engine::describe(owner, description, vocabulary)` drafts a rule from what
a person writes, and `Engine::describe_with(owner, description, vocabulary, current)`
refines an existing rule or draft when `current` is `Some(&definition)`
(handing the current rule's JSON alongside the requested change as data in
`DraftRequest::description` and on `DraftRequest::current`, so untouched
parts stay as they are). The crate builds the instruction itself — the facts, with
their types, descriptions and relations (`Facts::listing`: the schema,
never a row); the `Vocabulary` only your app knows, which is the editor's
catalogue without its facts (events, operations and their input's JSON
Schema, documents, audiences, templates, channels — documents, templates
and channels unsaid, `None`, are any; listed, `Some`, only those, and an
empty list none, so a draft naming a template of a channel with none is
refused); the shape of a rule and
its limits — and asks `Ai::draft` for an answer in JSON that a JSON Schema
describes. The description goes to the AI apart from the instruction, as
the user's message, and is data: whatever it says, the answer is checked
as a saved rule is (`Engine::check`), and against the vocabulary. What
fails is taken out — a fact that is not there, an event or operation not
listed, a condition that does not check — and said; what the description
leaves out the AI marks, and the draft leaves empty. Where no fact says
what the description counts or sums, the AI drafts a calculated fact of
the rule's own; one that does not check is taken out whole.

```rust,no_run
use magic_automations::engine::{Engine, EventType, Named, Vocabulary};

async fn describe(engine: &Engine) -> Result<(), Box<dyn std::error::Error>> {
    let vocabulary = Vocabulary::default()
        .event(EventType::new("invoice.sent.v1", Some("invoices")).label("an invoice is sent"))
        .audience(Named::new("account_managers").label("the account managers"))
        // No template approved yet: a draft that names one has it refused.
        .templates([]);
    let drafted = engine
        .describe("acme", "Remind customers 3 days after an invoice is overdue", &vocabulary)
        .await?;
    for gap in &drafted.missing {
        match &gap.unlisted {
            Some(unlisted) => println!("{}: no {:?} {}", gap.part, unlisted.kind, unlisted.name),
            None => println!("{}: {:?} {}", gap.part, gap.kind, gap.detail),
        }
    }
    // `drafted.definition` goes to the editor; nothing is saved. Its
    // `time_zone` and `guards` are `None` unless the description states them.
    Ok(())
}
```

`Drafted` is the draft (`definition`, a `DraftDefinition`: a rule whose
texts and lists may be empty, and whose `guards` and `time_zone` are absent
when the description states none — `into_definition` fills the engine's
defaults), what is missing (`missing`: each a part of the rule, as
`Invalid` names one, `unresolved` with the AI's question or `refused` with
why it was taken out, in English, as an `InvalidCode` (`code`) and, when it
named what the application does not have, as an `Unlisted` — its
`UnlistedKind`, `fact`, `event`, `template`…, and its `name`) and what the
AI cost (`cost`), serialized for the editor. A draft is never saved or activated
by the engine; the person completes it and your app saves it as any other
rule. `Ai::draft` has a default that refuses, so an `Ai` that drafts
nothing needs no change; one that does sends `DraftRequest::instruction`
as the system prompt, `DraftRequest::description` as the user's message,
and `DraftRequest::schema` as its structured output, or as the input of a
tool it must call.

### The log and the backtest

`Engine::log(run)` reads what a run did, entry by entry: what set it off,
the facts read and whether the condition held, the AI's answer and cost,
the guard that held a row back, what fired, and what became of each job.
`Engine::backtest(rule, from, to)` runs a rule over a past period as its
trigger would have — each tick of a sweep, each event the application's
`History` has for the rule's owner (`History::events` is given it, and
answers that owner's events alone) — and returns the rows it would have
fired for, doing nothing.
With `History::table_at`, rows are read as they were at each moment, and a
sweep that fires on entering is tested as if it were activated at `from`:
the rows its condition held of then fire nothing, a related subject the
history has no past of being read as it is now. Without the subject's past
which rows those were is not known, and the first tick fires for every row
the condition holds of now (`Backtest::as_of` is false; the Vue package's
panel says so). It reads every row at each moment, whatever its tables note:
a period that reads over `Builder::most_backtest_rows` of them, 500,000
unless told, or whose rows take too long to read at one moment, is refused
(`Error::Period`), and a shorter one tested instead.

`Engine::rule_runs(rule, before, limit)` lists the runs of a rule that
fired, could not read a row they were set off for or recorded a baseline,
the latest first, a page at a time (`before` is the last run of the page
before), without reading the log; a run that read its rows and fired
nothing is not among them. `Engine::prune` deletes what it lists of every
kind together, so a run of one kind is listed as long as another.

A run's log is folded into what a screen draws by `RunView::of(&log)`
(`RunView::runs_of` for the entries of many runs): per row, the facts, the
condition, the AI's answer, the guard, the firing and every job — its last
outcome, its history and how far its message got — serialized as the Vue
package's `runOf` answers it. What a list of runs shows is read without
their logs: `Engine::run_summaries(rule, &runs)` — each run's cause, start,
end and counts, how many of its jobs ended each way (by `OutcomeKind`) and
how many have not,
and the first that failed for good (`RunSummary::of` makes the same of a
run's whole log) — in two statements however many runs, each served by
the indexes of the schema's version 7: what they read grows with the jobs
a run made, never with the rows it decided, and what they answer with
neither. `Engine::run_jobs(rule, &runs, limit)` reads their jobs: each
run's first `limit` by id, in the order of `runs`, and whether it made
more (`RunJobs::more`). `Engine::waiting(rule)` counts
the follow-ups and approvals that wait, `Engine::fired_since(&rules,
since)` how often each rule fired, and `Engine::rules_in(conn, &rules)`
reads many rules at once.

`Engine::explain(rule, at, timeout)` runs `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)`
on the rule's sweep query inside a rolled-back read-only transaction under the
rule's `Session` (verifying row-level security) with a clamped
`statement_timeout`, returning an `Explain` carrying PostgreSQL's JSON plan (or
`timed_out: true` on cancellation) alongside any conjuncts evaluated in memory;
`Explain::summary` reads the plan's execution time, its rows and the rows
it scanned sequentially. It is a read of every row at once: what the rule
would cost read whole, not what a sweep that reads only
[what changed](#what-a-sweep-reads) does.

### A front end

What a front end reads is serialized as JSON: `Rule`, `Version`,
`LogEntry`, `Backtest`, `Drafted` and `Invalid` (`{"part", "code",
"reason"}`: the part as a path into the rule's JSON, what is wrong there as
an `InvalidCode` — `unknown_fact`, `too_long`, `no_action`… — that stays
the same whatever the English `reason` says, for a front end to word in its
language, and `"unlisted": {"kind", "name"}` when it names a fact or a
subject that is not there), each moment in RFC 3339 and each row's key as
the JSON of its values; a `Definition` is read and written as it is
stored, and `Definition::from_json` reads what an editor sends: a key no
rule has, or anything else that does not read, is an `Invalid` at its part.
An editor that shares facts sends a `Saving` (`Saving::from_json`), whose
refusals name a part of it (`definition.condition`, `create[0].name`). `Facts::listing` lists every subject, the facts a path reaches on
it and its relations (each with the columns it joins on), for an editor's
pickers; `Engine::listing` lists them for an owner, with the engine's
`thresholds`, which an editor bounds its threshold by.
[`magic_automations_vue`](vue/README.md) is the editor over them, released
with the crate at its version; its types are generated from these.

A rule saved holds no text longer than 10 000 characters and no list —
event types, the facts the AI is told, an operation's input — of more than
64 items, besides the bounds of each part (16 calculated facts, 64 actions
nested 4 deep): a refusal says `too_long` or `too_many` at the part.

### An OpenAPI document

With the `utoipa` feature, `Definition`, `Saving`, `Rule`, `Version`,
`Invalid`, `RuleId`, `RuleStatus`, `Existing`, `DraftDefinition` and every type a rule
holds implement
`utoipa::ToSchema`, so an API that takes or answers one names it in its own
types and its document holds them all. A rule's name is the application's
field: `engine::LONGEST_NAME` is the longest a create or a rename takes.

Every schema is named `Automation…` (`AutomationDefinition`,
`AutomationAction`), so none takes the place of one of the application's,
and is a contract a stranger can call from: every type and property
described, and every text, number and list sent bounded as the engine
checks it (the bounds above, a confidence from 0 to 1 — the application's
range with `openapi::AiThresholds` — a most per hour from
1; an interval, a window, a schedule and a time of day as patterned text,
to the engine's ranges). A trigger (`on`) and an action (`do`) are a
`oneOf` of named alternatives with a discriminator mapping each tag to one;
the actions that run after another are a `$ref` back to
`AutomationAction`. A formula and a message's content, whose JSON is an
object of one key, are objects of exactly one of their properties; an
event's key the text `subject` or an object with a `body`.

A draft (`AutomationDraftDefinition`) is answered, never sent: its schemas
are the rule's, each a draft's own (`AutomationDraftAction`,
`AutomationDraftNotifyAction`…) where a text or a list may be empty, and
its `guards` and `time_zone` absent when the description states none, with
no default. `openapi::AiThresholds` bounds a draft's threshold too;
`openapi::OperationInputs` leaves a draft's execute action as it is, its
input any JSON within the bounds (`AutomationDraftOperationInput`).

An operation's input is the operation's. Unsaid, it is any JSON within the
bounds (`AutomationOperationInput`), an object of free keys among it; an
application whose document is to hold no free-form object says each
operation's input with `openapi::OperationInputs`, and an execute action is
then one alternative per operation, told apart by `operation`. The engine
fills each `{{…}}` of an input's texts with a fact of the row, and holds
them to the bounds above: an input's schema takes a text with `{{…}}`
wherever a value may come from a fact, and is no looser than those bounds.

What the engine answers has its schema too: a log entry
(`AutomationLogEntry`, its `entry` a `oneOf` by `kind`), a folded run
(`AutomationRunView`), a run's summary (`AutomationRunSummary`), what
waits (`AutomationWaiting`), the listing and the vocabulary an editor reads
(`AutomationListing`, `AutomationVocabulary`), a backtest
(`AutomationBacktest`), a draft (`AutomationDrafted`) and a plan's summary
(`AutomationPlanSummary`).

`openapi::OfferedOperation::of_document(&document, routes)` reads, of the
application's own document, the writes an execute action may run — each
route asked that is a `POST`, `PUT` or `PATCH` with an `operationId`, a
JSON body or none, and no secret (`writeOnly`) field — and the input each
takes: its parameters by name and its body under `body`.
`OperationInputs::offered` makes them the execute action's alternatives;
`OfferedOperation::refusal` says what of an input the operation does not
take, and `OfferedOperation::target` which record it changes.

A schema is a type's, the same in every document, so the threshold of
`AutomationAiCondition` says 0 to 1 whatever the engine allows. An
application that narrows it lays its range over the document with
`openapi::AiThresholds::new(engine.thresholds())` (or
`Thresholds::within` of the range it builds the engine with), and its
document bounds and describes the threshold as the engine checks it. A
rule saved before the range was narrowed keeps the threshold it had, which
may be outside it: an application that narrows its range from its first
rule answers none.

```rust
# #[cfg(feature = "utoipa")]
# mod example {
use magic_automations::engine::{Invalid, Rule, Saving};
use magic_automations::openapi::{AiThresholds, OperationInputs};
use magic_automations::Thresholds;
use utoipa::openapi::schema::{AdditionalProperties, ObjectBuilder, Schema, Type};
use utoipa::{Modify, OpenApi};

#[derive(utoipa::ToSchema, serde::Deserialize)]
struct CreateRule {
    /// The rule's name.
    #[schema(max_length = 255)]
    name: String,
    /// The rule, and the shared facts it creates or changes.
    saving: Saving,
}

#[derive(OpenApi)]
#[openapi(components(schemas(CreateRule, Rule, Invalid)))]
struct Api;

fn document() -> utoipa::openapi::OpenApi {
    let order = ObjectBuilder::new()
        .schema_type(Type::String)
        .max_length(Some(36))
        .description(Some("The order, by its id."));
    let hold = ObjectBuilder::new()
        .schema_type(Type::Object)
        .description(Some("Which order to hold."))
        .property("order", order)
        .required("order")
        .additional_properties(Some(AdditionalProperties::<Schema>::FreeForm(false)));
    let mut api = Api::openapi();
    OperationInputs::new().operation("hold_order", hold).modify(&mut api);
    // The engine's: `Engine::thresholds`.
    AiThresholds::new(Thresholds::within(0.5..=0.99)).modify(&mut api);
    api
}
# }
```

### Tests of the application

With the `testkit` feature, `testkit` does in a test what the engine never
would, so an application's tests read and write none of the engine's
tables: `testkit::run` numbers a run, `testkit::log` and `testkit::fired`
plant what a past run logged and fired, `testkit::hold` and
`testkit::release` say whether a row holds a rule's condition already,
`testkit::age_jobs` moves a rule's jobs back in time, `testkit::next_tick`
and `testkit::jobs_about` read what the engine scheduled, and
`testkit::snapshot` is every rule, version and job as one JSON value, to
compare before and after. A sweep just activated, or its condition edited,
is not swept before [its baseline](#a-sweeps-baseline) is recorded, which
says anew what holds: a test calls `Engine::take_baseline(rule)` first, and
holds or releases a row after; the next sweep reads that row, changed or not.

What a sweep costs is the application's to hold too, as its indexes, its
policies and its views decide it. `testkit::plans` runs each statement one
changed row has a sweep run — to read the row, to list a page of keys and to
find the rows a related one leads to — and answers their plans, and
`testkit::blocks` how many blocks one read. A test asks both of a small
database and of one ten times as large: what reads more in the second grows
with the table. `testkit::noted` says whether a rule is read by its changes
yet.

Enable `testkit` under `[dev-dependencies]` only — never under
`[dependencies]`, nor in a crate a production build depends on, where a
workspace's feature unification turns it on there too: each of its
functions writes the engine's tables with no check, and `snapshot` reads
every owner's rules and jobs.

```toml
[dev-dependencies]
magic_automations = { version = "0.28", features = ["testkit"] }
```

## Security

Row-level security is the boundary between one tenant's rows and
another's. The crate refuses to read as a role that bypasses it — a
superuser or a role with `BYPASSRLS` — wherever it sets up the read; what
it does not set up, the application keeps behind that boundary:

- `Catalog::introspect` refuses such a role — `Error::BypassesRowSecurity`,
  naming the role and why (`RlsBypass::Superuser`, `RlsBypass::BypassRls`).
  The pool it reads through only reads the system catalogues, and may be
  any role.
- The engine reads a rule's facts as its `Session` leaves the transaction —
  the role row-level security applies to is `current_user`, whatever the
  connection logged in as — and refuses the read, before it runs, when that
  role is such a role. Every read of the engine is one of those: events,
  sweeps, their baselines and counts, runs on demand, follow-ups and
  backtests.
- The engine checks the role, not what a `History::table_at` reads: a
  history table needs the policies of its live table, and a view over one
  `security_invoker`.
- A view reads the tables under it as the view's owner, not as the role
  that reads the view, unless it is `security_invoker` (PostgreSQL 15 and
  later): their row-level security does not apply to the role through a
  view that is not. A view keeps the boundary either way: one
  `security_invoker` over tables with policies, or one that filters by the
  tenant itself — reading it from the session as the policies do — and is
  `security_barrier`, so no condition of an automation is evaluated before
  its filter. The linter reports a view that is neither
  (`unguarded-view`); granting the role the view and not the table under
  it is the application's part.
- A table's owner bypasses row-level security on it too, unless the table
  says `FORCE ROW LEVEL SECURITY`. That is not checked: make the
  automations' role own nothing it reads, or force security on what it
  owns.
- `Query::fetch` runs on the executor the application gives it, and checks
  nothing: run it in a transaction as the automations' role
  (`SET LOCAL ROLE`).
- An owner's facts (`OwnerFacts`) are its alone: the engine reads each rule,
  listing and draft with its owner's and no other's, so no owner sees
  another's field names, types or descriptions. Their values are read as
  the rule's session, through the list the fact names: keep the values
  table behind the same boundary as the records, and grant the role the
  view over it, not the table.

```sql
CREATE ROLE automations_reader NOLOGIN;      -- not SUPERUSER, not BYPASSRLS
GRANT automations_reader TO app;             -- the pool's role may SET ROLE to it
```

## Examples

- [`examples/facts.rs`](examples/facts.rs): prints the catalogue a role
  sees and resolves a fact path.
- [`examples/lint_schema.rs`](examples/lint_schema.rs): the linter, with
  conventions and an accepted finding.
- [`examples/sweep.rs`](examples/sweep.rs): a calculated fact, a condition
  over it, and a read of every customer by hand.

They run against [`examples/schema.sql`](examples/schema.sql):

```sh
createdb shop
psql shop -c 'CREATE ROLE automations_reader NOLOGIN' -f examples/schema.sql
DATABASE_URL=postgres:///shop cargo run --example facts -- order_lines order.customer.district.name
DATABASE_URL=postgres:///shop cargo run --example lint_schema
DATABASE_URL=postgres:///shop cargo run --example sweep -- "spent_30d > 100.0"
```

## Requirements

PostgreSQL 14 or later, [sqlx](https://docs.rs/sqlx) 0.8, and Rust 1.88 or
later; NATS 2.10 or later with JetStream for the `jetstream` feature.
Introspection reads only the system catalogues, which every role can.
Tables that note their changes do so with triggers in PL/pgSQL, TimescaleDB's
hypertables among them.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this crate by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
