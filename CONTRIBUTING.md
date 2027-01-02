# Contributing

Issues and pull requests are welcome.

## The tests

The suite needs a PostgreSQL (14 or later, with ICU) whose user is a
superuser, and a NATS server with JetStream: each test of `tests/` gets a
database of its own from `#[sqlx::test]`, loads
[`examples/schema.sql`](examples/schema.sql) into it, and reads it as the
role `automations_reader`, which the first test to run creates (`NOLOGIN`,
neither superuser nor `BYPASSRLS`, owner of nothing it reads) and every
later run reuses. The tests of the refusal of a role that bypasses
row-level security, in `tests/introspect.rs` and `tests/engine.rs`, make
the roles `automations_superuser`, `automations_bypass` and
`automations_both`, which only a superuser may. `tests/facts.rs` adds rows
of its own, and checks that what the database computes of a condition
holds of the rows memory would have it hold of. `tests/views.rs` loads a
schema of its own instead: devices behind row-level security, and their
reports in a table without it read through a view that filters by tenant.
`tests/engine.rs` runs the engine, the application played by recorders;
`tests/growth.rs` and `tests/incremental.rs` (the `testkit` feature: a plain
`cargo test` leaves them out) hold what a sweep reads to the same figure in
a small database and in one ten times larger, and a sweep that reads what
changed to fire what one that reads every row does; they make one more
role that stays in the server, `automations_lister`, as `automations_reader`
is made.
`tests/jetstream.rs` (the `jetstream` feature) relays events through
[magic_events](https://github.com/rsansores/magic_events) to streams of its
own on the server at `NATS_URL`.

```sh
docker run -d -p 4222:4222 nats:2.15.1 -js
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres
export NATS_URL=nats://localhost:4222
cargo test --all-features
```

Where the server has TimescaleDB, the schema test installs it in its
database and checks that the run log is a hypertable, and the tests of
`tests/views.rs` make the reports one; `MAGIC_AUTOMATIONS_TIMESCALEDB=1`
fails those tests on a server without it.

The unit tests (`src/`) build catalogues by hand and need no database: the
relation names, the fact paths, the linter's findings, the checking of
conditions and formulas, what of a condition is computed in the database,
and the statements a query writes are tested there.
With the `utoipa` feature, `src/openapi/tests.rs` holds the schemas to the
contract an API owes a stranger, and to what the engine reads: a rule with
every part validates, what it refuses does not, and each pattern takes what
it parses; no database either.
The README's Rust blocks are doctests (`ReadmeDoctests` in `src/lib.rs`),
so an example that no longer compiles fails the suite.

## The Vue package

`vue/` is `magic_automations_vue`, built with [pnpm](https://pnpm.io):

```sh
cd vue
pnpm install
pnpm format:check && pnpm lint && pnpm type-check && pnpm knip && pnpm test
pnpm check:pack
```

Its types (`vue/src/core/contract/types.ts`) are generated from the
crate's, and its fixtures (`vue/src/core/contract/fixtures/`) are what the
crate serializes of known values, by the unit tests of
`src/engine/contract_tests.rs`, which fail when either is not what the
crate makes; `UPDATE_CONTRACT=1 cargo test --lib contract` writes them
anew. Read the difference before committing it: the package's type-check
holds every fixture to its type, and its tests read them.

## The public API

What a caller can name is listed in `public-api/all-features.txt`, and CI
fails when the crate's API is not that list. A change to the API is a
change to the list, made on purpose:

```sh
rustup toolchain install nightly-2026-10-10 --profile minimal
cargo install cargo-public-api --version 0.52.0 --locked
cargo +nightly-2026-10-10 public-api --all-features -s > public-api/all-features.txt
```

## The README

`scripts/check-links.sh` checks every link the documents and the rustdoc
comments make into the repository, anchors included, against the tree, with
no network; it needs [lychee](https://lychee.cli.rs).

## What CI checks

`.github/workflows/ci.yml`, on every pull request and every push to main:

- **lint** — `cargo fmt --check`; `cargo clippy -D warnings`; the docs with
  `-D warnings`.
- **dependencies** — `cargo deny check` (advisories, licenses, sources and
  unmaintained crates anywhere in the graph; `deny.toml`); **unused** —
  `cargo machete`. A scheduled workflow (`advisories.yml`) runs the
  advisories check daily, on days nothing is pushed, and Dependabot proposes
  the new versions of the actions and the crates.
- **workflows** — zizmor over `.github/`: every action pinned to a commit,
  no token left behind by a checkout, no expression injected into a script.
- **test** — the suite, against PostgreSQL 14 and 18 with a NATS server,
  and against PostgreSQL with TimescaleDB, the run log a hypertable.
- **no-features** — clippy and the unit tests with no feature on, so
  that what `utoipa` or `jetstream` adds is never what the rest needs.
- **public-api** — the API against `public-api/`.
- **msrv** — the crate builds on Rust 1.88.
- **links** — every link into the repository resolves.
- **vue** — the Vue package formatted, linted, type-checked against the
  crate's fixtures, every export used (knip), tested, and its tarball
  checked as npm and TypeScript read it.
- **package** — `cargo package`, the tarball built as crates.io will; and
  one version, Cargo.toml's and `vue/package.json`'s.
