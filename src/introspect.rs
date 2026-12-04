use crate::catalog::{build, Raw, RawColumn, RawForeignKey, RawTable, RawTrigger};
use crate::model::FieldType;
use crate::options::declare;
use crate::role::holds_row_security;
use crate::{Catalog, Error, Introspection};
use sqlx::types::Json;
use sqlx::PgPool;

/// The ordinary and partitioned tables and the views of the schemas —
/// partitions left out, a partition is read through its table, and an
/// extension's tables and views, which are the extension's and not the
/// application's — with their primary keys, the columns of each of their
/// unique keys a foreign key may reference (whole, valid, not deferrable,
/// of columns), and whether a view is
/// `security_barrier` or `security_invoker`. A materialized view is left
/// out: no row-level security applies to one, and it cannot filter by the
/// session reading it. A privilege function answers NULL for a table
/// dropped since the transaction began: that table is no subject.
const TABLES: &str = "
SELECT c.oid::int8, n.nspname::text, c.relname::text, obj_description(c.oid, 'pg_class'),
       COALESCE(has_schema_privilege($1, n.oid, 'USAGE')
                AND (has_table_privilege($1, c.oid, 'SELECT')
                     OR has_any_column_privilege($1, c.oid, 'SELECT')), false),
       ARRAY(SELECT a.attname::text
               FROM pg_constraint pk
              CROSS JOIN LATERAL unnest(pk.conkey) WITH ORDINALITY k(attnum, i)
               JOIN pg_attribute a ON a.attrelid = pk.conrelid AND a.attnum = k.attnum
              WHERE pk.conrelid = c.oid AND pk.contype = 'p'
              ORDER BY k.i),
       COALESCE((SELECT json_agg(ARRAY(SELECT a.attname::text
                                         FROM unnest(i.indkey) WITH ORDINALITY k(attnum, o)
                                         JOIN pg_attribute a
                                           ON a.attrelid = i.indrelid AND a.attnum = k.attnum
                                        WHERE k.o <= i.indnkeyatts
                                        ORDER BY k.o))
                   FROM pg_index i
                  WHERE i.indrelid = c.oid AND i.indisunique AND i.indisvalid AND i.indimmediate
                    AND i.indpred IS NULL AND i.indexprs IS NULL), '[]'::json),
       c.relkind = 'v',
       EXISTS (SELECT 1 FROM pg_options_to_table(c.reloptions)
                WHERE CASE WHEN option_name IN ('security_barrier', 'security_invoker')
                           THEN option_value::bool END)
  FROM pg_class c
  JOIN pg_namespace n ON n.oid = c.relnamespace
 WHERE n.nspname = ANY($2) AND c.relkind IN ('r', 'p', 'v') AND NOT c.relispartition
   AND NOT EXISTS (SELECT 1 FROM pg_depend d
                    WHERE d.classid = 'pg_class'::regclass AND d.objid = c.oid AND d.deptype = 'e')";

/// Each column with the type it is, a domain followed down to the type it
/// is over, and whether the column itself compares as its value does in a
/// condition: an integer, a boolean, a `timestamptz`, or a `text` or
/// `varchar` of a deterministic collation — the ones a condition compares
/// with an index's help.
const COLUMNS: &str = "
WITH RECURSIVE columns AS (
    SELECT a.attrelid, a.attnum, a.attname, a.attnotnull, a.atttypid, a.atttypmod, a.attcollation
      FROM pg_attribute a
      JOIN pg_class c ON c.oid = a.attrelid
      JOIN pg_namespace n ON n.oid = c.relnamespace
     WHERE n.nspname = ANY($2) AND c.relkind IN ('r', 'p', 'v') AND NOT c.relispartition
       AND a.attnum > 0 AND NOT a.attisdropped
), base(start, oid) AS (
    SELECT DISTINCT atttypid, atttypid FROM columns
    UNION ALL
    SELECT b.start, t.typbasetype FROM base b JOIN pg_type t ON t.oid = b.oid WHERE t.typtype = 'd'
)
SELECT a.attrelid::int8, a.attname::text, NOT a.attnotnull, col_description(a.attrelid, a.attnum),
       COALESCE(has_column_privilege($1, a.attrelid, a.attnum, 'SELECT'), false),
       t.typname::text, t.typnamespace = 'pg_catalog'::regnamespace, t.typtype = 'e',
       ARRAY(SELECT e.enumlabel::text FROM pg_enum e WHERE e.enumtypid = t.oid ORDER BY e.enumsortorder),
       format_type(a.atttypid, a.atttypmod),
       t.typnamespace = 'pg_catalog'::regnamespace
         AND (t.typname IN ('int2', 'int4', 'int8', 'bool', 'timestamptz')
              OR (t.typname IN ('text', 'varchar')
                  AND COALESCE((SELECT co.collisdeterministic FROM pg_collation co
                                 WHERE co.oid = a.attcollation), true)))
  FROM columns a
  JOIN base b ON b.start = a.atttypid
  JOIN pg_type t ON t.oid = b.oid AND t.typtype <> 'd'
 ORDER BY a.attrelid, a.attnum";

/// Each foreign key with its columns in the key's order, and whether a
/// B-tree index of its table — or a hash index, for a key of one column —
/// leads with exactly those columns, in any order, whole and valid: so a
/// walk from the referenced row finds its rows without a scan.
const FOREIGN_KEYS: &str = "
SELECT con.conname::text, con.conrelid::int8, con.confrelid::int8,
       ARRAY(SELECT a.attname::text FROM unnest(con.conkey) WITH ORDINALITY k(attnum, i)
               JOIN pg_attribute a ON a.attrelid = con.conrelid AND a.attnum = k.attnum
              ORDER BY k.i),
       ARRAY(SELECT a.attname::text FROM unnest(con.confkey) WITH ORDINALITY k(attnum, i)
               JOIN pg_attribute a ON a.attrelid = con.confrelid AND a.attnum = k.attnum
              ORDER BY k.i),
       obj_description(con.oid, 'pg_constraint'),
       EXISTS (
           SELECT 1
             FROM pg_index i
             JOIN pg_class ic ON ic.oid = i.indexrelid
             JOIN pg_am am ON am.oid = ic.relam
             CROSS JOIN LATERAL (
                 SELECT array_agg(k.attnum) AS lead
                   FROM unnest(i.indkey) WITH ORDINALITY k(attnum, o)
                  WHERE k.o <= cardinality(con.conkey)
             ) l
            WHERE i.indrelid = con.conrelid AND i.indisvalid AND i.indpred IS NULL
              AND i.indnkeyatts >= cardinality(con.conkey)
              AND (am.amname = 'btree' OR (am.amname = 'hash' AND cardinality(con.conkey) = 1))
              AND l.lead @> con.conkey AND l.lead <@ con.conkey
       )
  FROM pg_constraint con
  JOIN pg_class c ON c.oid = con.conrelid
  JOIN pg_namespace n ON n.oid = c.relnamespace
 WHERE con.contype = 'f' AND con.conparentid = 0
   AND n.nspname = ANY($1) AND NOT c.relispartition";

const TRIGGERS: &str = "
SELECT t.tgrelid::int8, t.tgname::text, pn.nspname::text, p.proname::text
  FROM pg_trigger t
  JOIN pg_proc p ON p.oid = t.tgfoid
  JOIN pg_namespace pn ON pn.oid = p.pronamespace
  JOIN pg_class c ON c.oid = t.tgrelid
  JOIN pg_namespace n ON n.oid = c.relnamespace
 WHERE NOT t.tgisinternal AND n.nspname = ANY($1) AND NOT c.relispartition
 ORDER BY t.tgrelid, t.tgname";

type TableRow = (
    i64,
    String,
    String,
    Option<String>,
    bool,
    Vec<String>,
    Json<Vec<Vec<String>>>,
    bool,
    bool,
);

type ForeignKeyRow = (
    String,
    i64,
    i64,
    Vec<String>,
    Vec<String>,
    Option<String>,
    bool,
);

type ColumnRow = (
    i64,
    String,
    bool,
    Option<String>,
    bool,
    String,
    bool,
    bool,
    Vec<String>,
    String,
    bool,
);

fn field_type(
    name: String,
    builtin: bool,
    is_enum: bool,
    values: Vec<String>,
    declared: String,
) -> FieldType {
    if is_enum {
        return FieldType::Enum { name, values };
    }
    match (builtin, name.as_str()) {
        (true, "text" | "varchar" | "bpchar" | "char" | "name") | (_, "citext") => FieldType::Text,
        (true, "int2" | "int4" | "int8") => FieldType::Integer,
        (true, "numeric" | "float4" | "float8" | "money") => FieldType::Decimal,
        (true, "bool") => FieldType::Boolean,
        (true, "timestamp" | "timestamptz") => FieldType::Timestamp,
        (true, "date") => FieldType::Date,
        (true, "uuid") => FieldType::Uuid,
        (true, "json" | "jsonb") => FieldType::Json,
        _ => FieldType::Other(declared),
    }
}

impl Catalog {
    /// The catalogue of the schema `public`, for `role`: see
    /// [`Catalog::introspect_in`].
    ///
    /// # Errors
    ///
    /// As [`Catalog::introspect_in`].
    pub async fn introspect(pool: &PgPool, role: &str) -> Result<Catalog, Error> {
        Catalog::introspect_in(pool, role, &["public"]).await
    }

    /// The catalogue of `schemas` for `role`, no view's keys declared: see
    /// [`Catalog::introspect_with`].
    ///
    /// # Errors
    ///
    /// As [`Catalog::introspect_with`].
    pub async fn introspect_in(
        pool: &PgPool,
        role: &str,
        schemas: &[&str],
    ) -> Result<Catalog, Error> {
        Catalog::introspect_with(pool, role, &Introspection::new().schemas(schemas)).await
    }

    /// Reads the catalogue of the schemas `options` name for `role`, the
    /// role automations read the application's data as: its subjects are
    /// the tables and views it can read (`SELECT` on the table, or on some
    /// of its columns, and `USAGE` on its schema), each with the columns it
    /// can read and the foreign keys between them, both ways, and the keys
    /// `options` declare of the views ([`View`](crate::View)); its tables,
    /// every ordinary and partitioned table and view of the schemas but an
    /// extension's. A materialized view is none: no row-level security
    /// applies to one. A TimescaleDB continuous aggregate is a view to
    /// PostgreSQL, over every tenant's rows, and is read as one: grant the
    /// role a view of it that filters by tenant, not the aggregate.
    /// Everything is read in one read-only transaction.
    ///
    /// The pool's own role needs only to see the system catalogues, which
    /// every role does.
    ///
    /// Which rows of a subject an automation sees is row-level security's to
    /// decide — the boundary between tenants — so `role` must be one it
    /// holds: a superuser or a role with `BYPASSRLS` is refused. The
    /// tables' owner bypasses it too, where security is not forced on them
    /// (`FORCE ROW LEVEL SECURITY`); that is not checked, and keeping
    /// `role` from owning what it reads is the application's part.
    ///
    /// A view keeps the boundary itself. The row-level security of the
    /// tables under it applies as the view's owner, not as `role`, unless
    /// the view is `security_invoker` (PostgreSQL 15 and later); a view
    /// over a table without it filters by the tenant itself — reading the
    /// tenant from the session as the policies do — and is
    /// `security_barrier`, so no condition is evaluated before its filter.
    /// The linter reports a view that is neither
    /// ([`Finding::UnguardedView`](crate::Finding::UnguardedView)).
    ///
    /// # Errors
    ///
    /// [`Error::NoSchemas`] when no schema is named, and
    /// [`Error::UnknownSchema`] when one of them does not exist;
    /// [`Error::UnknownRole`] when no role is named `role`;
    /// [`Error::BypassesRowSecurity`] when it is a superuser or has
    /// `BYPASSRLS`;
    /// [`Error::InvalidView`] when a view's keys are declared of what is no
    /// view the role can read, or name a column it cannot read, or a target
    /// by other columns than a key of it;
    /// [`Error::DuplicateSubject`] when it can read two tables or views of
    /// one name in two of the schemas; [`Error::Database`] when a query
    /// fails.
    pub async fn introspect_with(
        pool: &PgPool,
        role: &str,
        options: &Introspection,
    ) -> Result<Catalog, Error> {
        let schemas = &options.schemas;
        if schemas.is_empty() {
            return Err(Error::NoSchemas);
        }
        let mut tx = pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;

        holds_row_security(&mut tx, Some(role)).await?;
        let missing: Option<String> = sqlx::query_scalar(
            "SELECT s FROM unnest($1::text[]) s
              WHERE NOT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = s)
              ORDER BY s LIMIT 1",
        )
        .bind(schemas)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(schema) = missing {
            return Err(Error::UnknownSchema(schema));
        }

        let tables: Vec<TableRow> = sqlx::query_as(TABLES)
            .bind(role)
            .bind(schemas)
            .fetch_all(&mut *tx)
            .await?;
        let columns: Vec<ColumnRow> = sqlx::query_as(COLUMNS)
            .bind(role)
            .bind(schemas)
            .fetch_all(&mut *tx)
            .await?;
        let foreign_keys: Vec<ForeignKeyRow> = sqlx::query_as(FOREIGN_KEYS)
            .bind(schemas)
            .fetch_all(&mut *tx)
            .await?;
        let triggers: Vec<(i64, String, String, String)> = sqlx::query_as(TRIGGERS)
            .bind(schemas)
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;

        let mut raw = Raw {
            tables: tables
                .into_iter()
                .map(
                    |(
                        id,
                        schema,
                        name,
                        description,
                        readable,
                        primary_key,
                        Json(unique_keys),
                        view,
                        guarded,
                    )| RawTable {
                        id,
                        schema,
                        name,
                        description,
                        readable,
                        primary_key,
                        unique_keys,
                        view,
                        guarded,
                    },
                )
                .collect(),
            columns: columns
                .into_iter()
                .map(
                    |(
                        table,
                        name,
                        nullable,
                        description,
                        readable,
                        ty,
                        builtin,
                        is_enum,
                        values,
                        declared,
                        plain,
                    )| RawColumn {
                        table,
                        name,
                        nullable,
                        description,
                        readable,
                        naive: builtin && ty == "timestamp",
                        plain,
                        ty: field_type(ty, builtin, is_enum, values, declared),
                    },
                )
                .collect(),
            foreign_keys: foreign_keys
                .into_iter()
                .map(
                    |(name, table, target, columns, target_columns, description, indexed)| {
                        RawForeignKey {
                            name,
                            table,
                            target,
                            columns,
                            target_columns,
                            description,
                            indexed,
                        }
                    },
                )
                .collect(),
            triggers: triggers
                .into_iter()
                .map(|(table, name, function_schema, function)| RawTrigger {
                    table,
                    name,
                    function_schema,
                    function,
                })
                .collect(),
            tenant: options.tenant.clone(),
        };
        declare(&mut raw, &options.views)?;
        build(role, raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_builtin_type_is_its_kind_and_any_other_is_named_as_declared() {
        let ty = |name: &str, builtin| {
            field_type(
                name.into(),
                builtin,
                false,
                Vec::new(),
                format!("decl {name}"),
            )
        };
        assert_eq!(ty("int8", true), FieldType::Integer);
        assert_eq!(ty("citext", false), FieldType::Text);
        assert_eq!(ty("timestamptz", true), FieldType::Timestamp);
        assert_eq!(ty("uuid", false), FieldType::Other("decl uuid".into()));
        assert_eq!(ty("_text", true), FieldType::Other("decl _text".into()));
        assert_eq!(
            field_type(
                "status".into(),
                false,
                true,
                vec!["open".into()],
                "status".into()
            ),
            FieldType::Enum {
                name: "status".into(),
                values: vec!["open".into()],
            }
        );
    }
}
