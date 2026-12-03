# Contributing

Issues and pull requests are welcome.

## The tests

The suite needs a PostgreSQL (14 or later, with ICU) whose user may create
databases and roles: each test of `tests/introspect.rs` and
`tests/facts.rs` gets a database of its own from `#[sqlx::test]`, loads
[`examples/schema.sql`](examples/schema.sql) into it, and reads it as the
role `automations_reader`, which the first test to run creates (`NOLOGIN`)
and every later run reuses. `tests/facts.rs` adds rows of its own, and
checks that what the database computes of a condition holds of the rows
memory would have it hold of.

```sh
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres
cargo test
```

The unit tests (`src/`) build catalogues by hand and need no database: the
relation names, the fact paths, the linter's findings, the checking of
conditions and formulas, what of a condition is computed in the database,
and the statements a query writes are tested there.
The README's Rust blocks are doctests (`ReadmeDoctests` in `src/lib.rs`),
so an example that no longer compiles fails the suite.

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
- **test** — the suite, against PostgreSQL 14 and 18.
- **public-api** — the API against `public-api/`.
- **msrv** — the crate builds on Rust 1.86.
- **links** — every link into the repository resolves.
- **package** — `cargo package`, the tarball built as crates.io will.
