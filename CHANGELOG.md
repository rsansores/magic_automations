# Changelog

## 0.1.0 — unreleased

The first release: the catalogue, fact paths and the schema linter.

- **The catalogue.** `Catalog::introspect` (the schema `public`) and
  `Catalog::introspect_in` (the schemas given) read, for a role, in one
  snapshot: every ordinary and partitioned table (`Table`, with its
  comment and its triggers), partitions and an extension's tables left
  out; the subjects among them, the tables the role can read (`Subject`);
  their fields, the columns it can read, typed (`FieldType`: text,
  integer, decimal, boolean, timestamp, date, uuid, json, an enum and its
  values, or `Other`) and described by their comments (`Field`); and the
  foreign keys between subjects, as a relation each way (`Relation`,
  many-to-one and one-to-many), named after their column, their holder or
  their constraint. `Error` refuses a role that does not exist and two
  readable tables of one name.
- **Fact paths.** `Catalog::resolve` walks a path of relation names to a
  field, from a subject, to a `Fact`: the hops, the field, and whether it
  is many. `PathError` names the segment that is missing, a field the path
  goes on past, or a relation it ends on.
- **The linter.** `Catalog::lint`, with the application's `Conventions` for
  what is audited and what emits, reports a `Finding` for an audited table
  that emits nothing, a table that emits and is no subject, a field without
  a comment, and a foreign key between subjects no index leads with. A
  `Report` accepts known findings by key, reports an accepted key that
  names nothing, and asserts itself clean in a test.
