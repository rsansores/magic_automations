# magic_automations

The facts a PostgreSQL application can automate over, read from the
database itself.

An automation is a trigger, a condition and an action: when an event says a
row changed, if a condition over facts holds, do something. This crate is
the facts. It reads them from the schema the application already has —
nothing is declared twice:

- **A subject is a table the automations' role can read.** `SELECT` on the
  table or on some of its columns, and `USAGE` on its schema. What the role
  is not granted is not in the catalogue, so what an automation can see is
  what the database says it can. Which rows it sees is still row-level
  security's to decide, when a fact is read — so the role must be one it
  holds: not a superuser, not `BYPASSRLS`, not the tables' owner unless
  security is forced on it.
- **A field is a column the role can read**, typed in a small closed set —
  text, integer, decimal, boolean, timestamp, date, uuid, json, an enum and
  its values, or *other* for the rest — and described by the column's
  comment. A domain is the type it is over.
- **A relation is a foreign key, walked either way.** From the table that
  holds it, many-to-one (`orders.customer`); from the table it references,
  one-to-many (`customers.orders_by_customer`). A relation to a table the
  role cannot read is not there.
- **A fact path** walks relations to a field — `customer.district.name` from
  an order — and resolves to the typed, described field, or is refused with
  the segment that is not there.
- **A schema linter** says what keeps the schema from serving its
  automations: an audited table that emits no event, a table that emits and
  that no subject reaches, a column without a comment, a foreign key without
  an index — and a name a fact path cannot say. It runs as a test of the
  application's own suite.

```toml
[dependencies]
magic_automations = "0.1"
```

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
takes the schemas, and refuses one that does not exist. A subject is named
by its table, so the role may not read two tables of one name in two of
them. Tables an extension owns and partitions (a partition is read through
its table) are left out. Each subject has its primary key, when the role
can read all of it: what names the row an event is about.

### Names

A fact path is names joined by dots, and a name is an identifier a
condition can use: an ASCII letter or `_`, then letters, digits and `_`,
and none of the words CEL reserves (`in`, `null`, `package`…). A table,
column or relation named otherwise is left out of the catalogue, and the
linter says so.

A relation's name comes from its own foreign key alone, so a change
elsewhere in the schema never renames it:

- many-to-one: its column without `_id` (`customer_id` → `customer`), or
  its constraint's name when the key is not one such column (name a
  composite key's constraint for the relation: `CONSTRAINT line FOREIGN KEY
  (product_id, order_id) …`);
- one-to-many, back: `<the table holding the key>_by_<that name>`
  (`customers.orders_by_customer`, `districts.transfers_by_origin`,
  `districts.transfers_by_destination`).

A relation whose name a field or another relation of its subject has too
— a column `customer` beside `customer_id` — is left out rather than
renamed, and the linter reports it. So a column added, or granted, under a
relation's name takes the relation away from the paths that walk it, and
the lint of the schema says so before they break.

## The linter

Two of its findings need what the database cannot tell: which tables the
application audits, and which emit events. The application says, by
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
| `InvalidName` | `invalid-name:<schema>.<table>.<name>` | a readable table, column or relation whose name a fact path cannot say: the catalogue leaves it out |
| `NameTaken` | `name-taken:<schema>.<table>.<name>` | two fields or relations of a subject share a name: the catalogue leaves the relations out |

A finding the application lives with is accepted by its key. An accepted
key that no longer names a finding is reported too — the thing was fixed,
and the key comes off the list — so the list never outlives its reasons.
`assert_clean` panics listing every finding with its key, ready to paste.

## Examples

- [`examples/facts.rs`](examples/facts.rs): prints the catalogue a role
  sees and resolves a fact path.
- [`examples/lint_schema.rs`](examples/lint_schema.rs): the linter, with
  conventions and an accepted finding.

Both run against [`examples/schema.sql`](examples/schema.sql):

```sh
createdb shop
psql shop -c 'CREATE ROLE automations_reader NOLOGIN' -f examples/schema.sql
DATABASE_URL=postgres:///shop cargo run --example facts -- order_lines order.customer.district.name
DATABASE_URL=postgres:///shop cargo run --example lint_schema
```

## Requirements

PostgreSQL 14 or later, and [sqlx](https://docs.rs/sqlx) 0.8. The pool's
role reads only the system catalogues, which every role can.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this crate by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
