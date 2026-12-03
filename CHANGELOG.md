# Changelog

## 0.2.0 — unreleased

Conditions in CEL, checked against the facts; calculated facts kept as
data; and one SQL statement that reads the facts of any number of rows.
What the catalogue reads and what the linter finds are unchanged.

- **Facts.** `Facts` wraps a `Catalog` with the facts defined on its
  subjects, which a path reaches as it reaches a field
  (`customer.spent_30d`): `Facts::define` a calculated fact, a `Formula` of
  `Aggregation`s (`Function`: count, sum, avg, min, max, last over a
  related list, of a field, with a CEL filter the database computes and a
  `Window` over the time that dates a row, `Aggregation::by`), numbers and
  `+ - * /`;
  `Facts::register_fact` a Rust function of other facts of the subject.
  Both are checked when defined, and refused with a `DefinitionError`
  naming the part: the list, the field, its type, the time, the window,
  the filter, the name.
- **Windows.** `Window::Hours` (`24h`), `Window::Days` (`30d`, calendar
  days in the read's time zone, today included; `0d` is today) and
  `Window::SameWeekday` (`4sw`, today's weekday in each of the weeks
  before), `FromStr` and `Display` in that form (`WindowError`). An
  aggregation with a time reads nothing dated after the moment of the
  read, window or not; one without a time reads every row. A count or a
  sum through a relation that leads nowhere is null, not 0.
- **Conditions.** `Facts::check` checks a CEL condition about a row of a
  subject — syntax, paths, operator types, enum values, constants — and
  `ExpressionError` names its `Position` (offset, line, column, in
  characters) and its `Cause`. `now` is the moment of the read, and no
  fact may be defined by that name. A string constant holding a NUL
  character is refused, as no text the database holds is one. No macro over a list, no map, no
  function but `size`, `startsWith`, `endsWith`, `contains` and the
  conversions.
- **Queries.** `Facts::query` reads the facts of a subject's rows
  (`Query::select`) a condition holds of (`Query::filter`), for every row
  or some keys (`Scope`), at a moment and in a time zone (`At`), in one
  statement (`Query::statement`, `Statement`) run on any sqlx executor
  (`Query::fetch`), each aggregation a grouped subquery. The conditions
  joined by `&&` the database computes as CEL would are its `WHERE`
  (`Query::in_database`) — a timestamp or duration constant finer than a
  microsecond, which the database cannot hold, is not; the rest is
  evaluated in memory
  (`Query::in_memory`) and a `Row` says whether it holds, and why a
  registered fact has no value (`Row::fault`). Every value is a bound
  parameter. A time zone is a name or an ISO 8601 offset (`-06`,
  `-06:00`); `At::in_time_zone` refuses POSIX's `UTC-6`, whose sign is
  the other (`TimeZoneError`).
- **Values.** `Value` and `ValueType`: what a fact is in a condition. A
  moment is a `std::time::SystemTime`, to the microsecond, of any year
  PostgreSQL holds; `infinity` and `-infinity` are the latest and
  earliest. A decimal NaN is null. A timestamp without time zone is a
  time of the read's time zone, whatever the session's; as a key, it is
  read in UTC, so a key is the same whatever the zone of the read, and a
  keyed read compares the key column as it is, for its index.
- **Paths.** `Catalog::walk` resolves a path of relations alone, to the
  subject it reaches (`Walk`) — an aggregation's list.
  `PathError::NotARelation` says "the path walks relations there" rather
  than "a path walks only relations before its last name", which a walk's
  last name is not.
- **Errors.** `Error::NoPrimaryKey` and `Error::KeyLength`, for a query
  scoped to keys its subject cannot be read by.
- **The `serde` feature** stores a `Formula`, an `Aggregation`, a
  `Function`, a `Window` (as `30d`), a `Value` (a timestamp in RFC 3339)
  and a `ValueType`.
- **Rust 1.86** or later, as [cel](https://docs.rs/cel) 0.16 asks. cel
  brings chrono and chrono-tz, both reported unmaintained (RUSTSEC-2026-0543,
  RUSTSEC-2026-0555, accepted in `deny.toml`); neither is in the API.

## 0.1.0 — 2026-12-03

The first release: the catalogue, fact paths and the schema linter.

- **The catalogue.** `Catalog::introspect` (the schema `public`) and
  `Catalog::introspect_in` (the schemas given) read, for a role, in one
  read-only transaction: every ordinary and partitioned table (`Table`, with its
  comment and its triggers), partitions and an extension's tables left
  out; the subjects among them, the tables the role can read (`Subject`,
  with its primary key);
  their fields, the columns it can read, typed (`FieldType`: text,
  integer, decimal, boolean, timestamp, date, uuid, json, an enum and its
  values, or `Other`) and described by their comments (`Field`); and the
  foreign keys between subjects, as a relation each way (`Relation`,
  many-to-one and one-to-many), each named after its own key alone so that
  no other change to the schema renames it. A name a fact path cannot say,
  or one two fields or relations share, is left out. `Error` refuses no
  schema, a schema or a role that does not exist, and two readable tables
  of one name.
- **Fact paths.** `Catalog::resolve` walks a path of relation names to a
  field, from a subject, to a `Fact`: the hops, the field, and whether it
  is many. `PathError` names the segment that is missing, a field the path
  goes on past, or a relation it ends on.
- **The linter.** `Catalog::lint`, with the application's `Conventions` for
  what is audited and what emits, reports a `Finding` for an audited table
  that emits nothing, a table that emits and is no subject, a field without
  a comment, a foreign key between subjects no B-tree index leads with, and
  what the catalogue left out for its name. A `Report` accepts known
  findings by key, reports an accepted key that names nothing, and asserts
  itself clean in a test.
