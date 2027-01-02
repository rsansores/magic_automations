use crate::catalog::{build, Raw, RawColumn, RawForeignKey, RawTable, RawTrigger};
use crate::model::{FieldType, Visible, Watch};
use crate::options::{declare, subject};
use crate::role::holds_row_security;
use crate::{Catalog, Error, Introspection};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use std::collections::{BTreeMap, HashMap};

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

/// The table a view is said to be over, whatever its schema.
const UNDER: &str = "
SELECT c.oid::int8
  FROM pg_class c
  JOIN pg_namespace n ON n.oid = c.relnamespace
 WHERE n.nspname = $1 AND c.relname = $2 AND c.relkind IN ('r', 'p')";

/// The type of each column as a cast names it, always quoted and with no
/// modifier, and whether the role may: it may use the type's schema.
const TYPES: &str = r#"
SELECT a.attrelid::int8, a.attname::text,
       '"' || replace(n.nspname::text, '"', '""') || '"."'
           || replace(t.typname::text, '"', '""') || '"',
       COALESCE(has_schema_privilege($1, n.oid, 'USAGE'), false)
  FROM pg_attribute a
  JOIN pg_type t ON t.oid = a.atttypid
  JOIN pg_namespace n ON n.oid = t.typnamespace
 WHERE a.attrelid = ANY($2::int8[]::oid[]) AND a.attnum > 0 AND NOT a.attisdropped"#;

/// The triggers that note the changes of a table, that run as the
/// application writes — not those disabled or for a replica only — and for
/// every row: no `WHEN`, no list of columns.
const NOTES: &str = "
SELECT t.tgrelid::int8, p.proname::text, t.tgtype::int4, t.tgargs
  FROM pg_trigger t
  JOIN pg_proc p ON p.oid = t.tgfoid
  JOIN pg_namespace n ON n.oid = p.pronamespace
 WHERE t.tgrelid = ANY($1::int8[]::oid[]) AND NOT t.tgisinternal
   AND t.tgenabled IN ('O', 'A') AND t.tgqual IS NULL AND cardinality(t.tgattr::int2[]) = 0
   AND n.nspname = 'magic_automations'
   AND p.proname IN ('note_changes', 'note_deleted', 'note_truncated')";

/// The columns of each whole, valid B-tree index of columns, in order, up to
/// the first that turns the other way than the second: past the owner's, a
/// walk reads an index forwards or backwards, and not both.
const INDEXES: &str = "
SELECT i.indrelid::int8,
       ARRAY(SELECT a.attname::text
               FROM unnest(i.indkey) WITH ORDINALITY k(attnum, o)
               JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = k.attnum
              WHERE k.o <= i.indnkeyatts
                AND NOT EXISTS (SELECT 1 FROM unnest(i.indoption) WITH ORDINALITY d(turn, o)
                                 WHERE d.o > 2 AND d.o <= k.o AND d.turn <> i.indoption[1])
              ORDER BY k.o)
  FROM pg_index i
  JOIN pg_class c ON c.oid = i.indexrelid
  JOIN pg_am am ON am.oid = c.relam
 WHERE i.indrelid = ANY($1::int8[]::oid[]) AND am.amname = 'btree' AND i.indisvalid
   AND i.indpred IS NULL AND i.indexprs IS NULL
 ORDER BY i.indrelid, i.indexrelid";

/// The policies that decide which rows of a subject are read, each with its
/// text: those of its table — of the one under a view — for a read by the
/// role, or by the view's owner when the view reads as its owner does; none
/// where row-level security is off or does not hold whoever reads. Security
/// with no policy, which shows no row, is a text of its own.
const POLICIES: &str = "
WITH reads AS (
    SELECT w.subject, c.oid AS relation, c.relowner, c.relforcerowsecurity,
           CASE WHEN s.relkind = 'v'
                 AND NOT EXISTS (SELECT 1 FROM pg_options_to_table(s.reloptions)
                                  WHERE CASE WHEN option_name = 'security_invoker'
                                             THEN option_value::bool END)
                THEN s.relowner ELSE me.oid END AS reader
      FROM unnest($2::int8[], $3::int8[]) w(subject, relation)
      JOIN pg_class s ON s.oid = w.subject::oid
      JOIN pg_class c ON c.oid = w.relation::oid
      JOIN pg_roles me ON me.rolname = $1
     WHERE c.relrowsecurity
)
SELECT r.subject, p.oid::int8,
       CASE WHEN p.oid IS NULL THEN 'no policy'
            WHEN p.polpermissive THEN COALESCE(pg_get_expr(p.polqual, p.polrelid), '')
            ELSE 'RESTRICTIVE ' || COALESCE(pg_get_expr(p.polqual, p.polrelid), '') END
  FROM reads r
  JOIN pg_roles o ON o.oid = r.reader AND NOT o.rolsuper AND NOT o.rolbypassrls
  LEFT JOIN pg_policy p
    ON p.polrelid = r.relation AND p.polcmd IN ('r', '*')
   AND EXISTS (SELECT 1 FROM unnest(p.polroles) m(oid)
                WHERE m.oid = 0 OR pg_has_role(r.reader, m.oid, 'USAGE'))
 WHERE r.relforcerowsecurity OR NOT pg_has_role(r.reader, r.relowner, 'USAGE')
 ORDER BY r.subject, p.polname";

/// What each view is.
const VIEWS: &str = "
SELECT c.oid::int8, COALESCE(pg_get_viewdef(c.oid), '')
  FROM pg_class c
 WHERE c.oid = ANY($1::int8[]::oid[])";

/// What the policies `$1`, and the views `$2` over the tables `$3`, ask, as
/// their dependencies say: a column of the table, another relation, or a
/// function — one an operator runs too, unless it is immutable. What
/// PostgreSQL itself brings has no dependency: [`Asks`] looks for it in the
/// text.
const ASKED: &str = "
WITH rules AS (
    SELECT false AS view, p.oid::int8 AS key, 'pg_policy'::regclass::oid AS class, p.oid AS id,
           p.polrelid AS relation, p.polrelid AS own
      FROM pg_policy p
     WHERE p.oid = ANY($1::int8[]::oid[])
    UNION ALL
    SELECT true, w.view, 'pg_rewrite'::regclass::oid, r.oid, w.relation::oid, r.ev_class
      FROM unnest($2::int8[], $3::int8[]) w(view, relation)
      JOIN pg_rewrite r ON r.ev_class = w.view::oid AND r.rulename = '_RETURN'
), asked AS (
    SELECT r.view, r.key, r.relation, r.own, d.refclassid, d.refobjid, d.refobjsubid
      FROM rules r
      JOIN pg_depend d ON d.classid = r.class AND d.objid = r.id
)
SELECT q.view, q.key, 'column'::text, a.attname::text COLLATE \"C\"
  FROM asked q
  JOIN pg_attribute a ON a.attrelid = q.refobjid AND a.attnum = q.refobjsubid
 WHERE q.refclassid = 'pg_class'::regclass AND q.refobjid = q.relation AND q.refobjsubid <> 0
UNION
SELECT q.view, q.key, 'relation', (n.nspname || '.' || c.relname) COLLATE \"C\"
  FROM asked q
  JOIN pg_class c ON c.oid = q.refobjid
  JOIN pg_namespace n ON n.oid = c.relnamespace
 WHERE q.refclassid = 'pg_class'::regclass AND q.refobjid NOT IN (q.relation, q.own)
UNION
SELECT q.view, q.key, 'function', (n.nspname || '.' || p.proname) COLLATE \"C\"
  FROM asked q
  LEFT JOIN pg_operator o ON q.refclassid = 'pg_operator'::regclass AND o.oid = q.refobjid
  JOIN pg_proc p ON p.oid = COALESCE(o.oprcode::oid, q.refobjid)
  JOIN pg_namespace n ON n.oid = p.pronamespace
 WHERE q.refclassid = 'pg_proc'::regclass
    OR (q.refclassid = 'pg_operator'::regclass AND p.provolatile <> 'i')
 ORDER BY 1, 2, 3, 4";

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

/// What the triggers that note a table's changes say of it — the name they
/// call it by, and its owner's column or nothing — when together they note
/// every change: each of an insert, an update, a deletion and a truncation,
/// by the function for it, with the same two arguments. `notes` are each
/// trigger's function, `tgtype` and `tgargs`.
fn noted(notes: &[(String, i32, Vec<u8>)]) -> Option<(String, String)> {
    const ROW: i32 = 1;
    const INSERT: i32 = 4;
    const DELETE: i32 = 8;
    const UPDATE: i32 = 16;
    const TRUNCATE: i32 = 32;
    let mut said: BTreeMap<(String, String), i32> = BTreeMap::new();
    for (function, ty, args) in notes {
        let event = match (function.as_str(), *ty) {
            ("note_changes", INSERT | UPDATE | DELETE) | ("note_truncated", TRUNCATE) => *ty,
            ("note_deleted", ty) if ty == ROW | DELETE => DELETE,
            _ => continue,
        };
        if let Some(arguments) = arguments(args) {
            *said.entry(arguments).or_default() |= event;
        }
    }
    said.into_iter()
        .find(|(_, events)| *events == INSERT | UPDATE | DELETE | TRUNCATE)
        .map(|(arguments, _)| arguments)
}

/// A trigger's two arguments, each ended by a zero byte; none when they are
/// not two, or no UTF-8.
fn arguments(args: &[u8]) -> Option<(String, String)> {
    let mut each = std::str::from_utf8(args)
        .ok()?
        .strip_suffix('\0')?
        .split('\0');
    let two = (each.next()?.to_owned(), each.next()?.to_owned());
    each.next().is_none().then_some(two)
}

/// A piece of the SQL PostgreSQL writes of a policy or of a view: a keyword
/// is in capitals, and a name that could be taken for one is quoted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'t> {
    Word(&'t str),
    /// A name in quotes: none that is looked for.
    Quoted,
    /// What a text in quotes says, in two pieces where a quote is within it.
    Text(&'t str),
    Mark(char),
}

/// The pieces of `sql`.
fn tokens(sql: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut rest = sql;
    while let Some(first) = rest.chars().next() {
        let length = if first == '\'' || first == '"' {
            // A quote within is doubled: two pieces, one after the other.
            let within = rest[1..].split(first).next().unwrap_or_default();
            tokens.push(match first {
                '"' => Token::Quoted,
                _ => Token::Text(within),
            });
            (within.len() + 2).min(rest.len())
        } else if first.is_alphanumeric() || first == '_' {
            let length = rest
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
                .unwrap_or(rest.len());
            tokens.push(Token::Word(&rest[..length]));
            length
        } else {
            if !first.is_whitespace() {
                tokens.push(Token::Mark(first));
            }
            first.len_utf8()
        };
        rest = &rest[length..];
    }
    tokens
}

/// The words that answer by the time.
const CLOCKS: &[&str] = &[
    "CURRENT_DATE",
    "CURRENT_TIME",
    "CURRENT_TIMESTAMP",
    "LOCALTIME",
    "LOCALTIMESTAMP",
];

/// The functions of PostgreSQL that answer by the time, or by chance.
const UNSTEADY: &[&str] = &[
    "now",
    "clock_timestamp",
    "statement_timestamp",
    "transaction_timestamp",
    "timeofday",
    "age",
    "random",
];

/// The texts PostgreSQL reads as a date or a time by the time it is.
const RELATIVE: &[&str] = &["now", "today", "tomorrow", "yesterday"];

/// Whether `text` is one of [`RELATIVE`], in capitals or not, an hour beside
/// it or none: `today 08:00`.
fn relative(text: &str) -> bool {
    let word = text.trim_matches(|c: char| !c.is_alphabetic());
    RELATIVE.iter().any(|r| r.eq_ignore_ascii_case(word))
}

/// The words that end the list of what a query reads.
const AFTER_FROM: &[&str] = &[
    "WHERE",
    "GROUP",
    "HAVING",
    "WINDOW",
    "ORDER",
    "LIMIT",
    "OFFSET",
    "FETCH",
    "UNION",
    "INTERSECT",
    "EXCEPT",
];

/// What the text of a policy or of a view asks that no dependency says.
#[derive(Debug, Default, PartialEq, Eq)]
struct Asks {
    /// What answers by the time, or by chance.
    time: Option<String>,
    /// A whole row, whose columns are then not told.
    row: bool,
    /// How many times it reads the rows of a relation, rather than those a
    /// function answers.
    reads: usize,
}

impl Asks {
    fn of(sql: &str) -> Asks {
        /// What a parenthesis holds: an expression or a name's arguments, a
        /// query, or a query where it lists what it reads.
        #[derive(Clone, Copy, PartialEq)]
        enum Within {
            Expression,
            Query,
            From,
        }
        let tokens = tokens(sql);
        let mut asks = Asks::default();
        let mut open = vec![Within::Expression];
        // Whether what comes next is an item a query reads.
        let mut item = false;
        for (i, token) in tokens.iter().enumerate() {
            let is = |at: usize, mark: char| tokens.get(at) == Some(&Token::Mark(mark));
            let within = open.last().copied().unwrap_or(Within::Expression);
            let mut now = within;
            match *token {
                Token::Mark('(') => {
                    open.push(match item {
                        true => Within::From,
                        false => Within::Expression,
                    });
                    continue;
                }
                Token::Mark(')') => {
                    open.pop();
                    item = false;
                    continue;
                }
                Token::Mark(',') => item = within == Within::From,
                Token::Mark('.') if is(i + 1, '*') => asks.row = true,
                Token::Mark(_) => {}
                Token::Word("SELECT" | "VALUES") => {
                    now = Within::Query;
                    item = false;
                }
                // `EXTRACT(year FROM at)` and `a IS DISTINCT FROM b` read nothing.
                Token::Word("FROM")
                    if within != Within::Expression
                        && (i == 0 || tokens[i - 1] != Token::Word("DISTINCT")) =>
                {
                    now = Within::From;
                    item = true;
                }
                Token::Word("JOIN") if within == Within::From => item = true,
                Token::Word("LATERAL" | "ONLY") if item => {}
                Token::Word(word) if within == Within::From && AFTER_FROM.contains(&word) => {
                    now = Within::Query;
                }
                // Before the items: `FROM now() n(n)` is one of them.
                Token::Word(word) if UNSTEADY.contains(&word) && is(i + 1, '(') => {
                    asks.time = Some(format!("{word}()"));
                    item = false;
                }
                Token::Word(_) | Token::Quoted if item => {
                    let mut end = i + 1;
                    while is(end, '.') {
                        end += 2;
                    }
                    if !is(end, '(') {
                        asks.reads += 1;
                    }
                    item = false;
                }
                Token::Word("ROW") if is(i + 1, '(') => asks.row = true,
                Token::Word(word) if CLOCKS.contains(&word) => asks.time = Some(word.to_owned()),
                // `('now'::text)::date`, as PostgreSQL before 10 wrote
                // `CURRENT_DATE`, is read anew each time. A text that is only
                // compared is taken for one too: its rules are read whole.
                Token::Text(text) if is(i + 1, ':') && is(i + 2, ':') && relative(text) => {
                    asks.time = Some(format!("'{text}'"));
                }
                Token::Word(_) | Token::Quoted | Token::Text(_) => {}
            }
            if let Some(last) = open.last_mut() {
                *last = now;
            }
        }
        asks
    }
}

/// A policy, or a view's query, that decides which rows of a subject are
/// seen.
struct Rule<'r> {
    view: bool,
    text: &'r str,
    /// What it asks ([`ASKED`]): `column`, `relation` or `function`, and its
    /// name.
    asked: &'r [(String, String)],
}

/// What `rules` decide by, the functions `announced` told of by the
/// application.
fn visible(rules: &[Rule<'_>], announced: &[String]) -> Visible {
    let mut visible = Visible::default();
    for rule in rules {
        let who = if rule.view { "the view" } else { "a policy" };
        let asks = Asks::of(rule.text);
        let mut untold = Vec::new();
        for (kind, name) in rule.asked {
            match kind.as_str() {
                "column" => {
                    visible.columns.insert(name.clone());
                }
                "function" if announced.contains(name) => {}
                "function" => untold.push(format!("{who} asks {name}, which is not announced")),
                _ => untold.push(format!("{who} reads {name}")),
            }
        }
        // A view reads the table it is over, once.
        if asks.reads > usize::from(rule.view) {
            untold.push(format!("{who} reads rows by a query of its own"));
        }
        if let Some(time) = asks.time {
            untold.push(format!("{who} asks {time}"));
        }
        if asks.row {
            untold.push(format!("{who} takes a whole row"));
        }
        visible.rules.push(rule.text.to_owned());
        visible.untold = visible.untold.or(untold.into_iter().next());
    }
    visible
}

/// Reads what a sweep needs to know of each table and view of `raw`, whose
/// views are declared: how its changes are noted, what its keys are walked
/// by, what decides which of its rows `role` sees, and its columns' types.
async fn detail(
    conn: &mut PgConnection,
    role: &str,
    raw: &mut Raw,
    options: &Introspection,
) -> Result<(), Error> {
    // The table under each view that is over one, by the view's id.
    let mut over = HashMap::new();
    for view in &options.views {
        let Some(table) = &view.over else { continue };
        let id = subject(raw, &view.name).map_err(|r| view.invalid(r))?.id;
        let under: Option<i64> = sqlx::query_scalar(UNDER)
            .bind(&table.schema)
            .bind(&table.table)
            .fetch_optional(&mut *conn)
            .await?;
        let under = under.ok_or_else(|| {
            view.invalid(format!(
                "it is over `{}.{}`, which is no table",
                table.schema, table.table
            ))
        })?;
        over.insert(id, (under, view, table));
    }
    // Each subject, and the table its rows are of.
    let (subjects, relations): (Vec<i64>, Vec<i64>) = raw
        .tables
        .iter()
        .filter_map(|t| {
            let relation = if t.view { over.get(&t.id)?.0 } else { t.id };
            Some((t.id, relation))
        })
        .unzip();
    let ids: Vec<i64> = raw
        .tables
        .iter()
        .map(|t| t.id)
        .chain(over.values().map(|(under, ..)| *under))
        .collect();

    let rows: Vec<(i64, String, String, bool)> = sqlx::query_as(TYPES)
        .bind(role)
        .bind(&ids)
        .fetch_all(&mut *conn)
        .await?;
    let mut types: HashMap<i64, BTreeMap<String, (String, bool)>> = HashMap::new();
    for (table, column, ty, usable) in rows {
        types.entry(table).or_default().insert(column, (ty, usable));
    }
    let rows: Vec<(i64, String, i32, Vec<u8>)> = sqlx::query_as(NOTES)
        .bind(&relations)
        .fetch_all(&mut *conn)
        .await?;
    let mut notes: HashMap<i64, Vec<(String, i32, Vec<u8>)>> = HashMap::new();
    for (table, function, ty, args) in rows {
        notes.entry(table).or_default().push((function, ty, args));
    }
    let rows: Vec<(i64, Vec<String>)> = sqlx::query_as(INDEXES)
        .bind(&relations)
        .fetch_all(&mut *conn)
        .await?;
    let mut indexes: HashMap<i64, Vec<Vec<String>>> = HashMap::new();
    for (table, columns) in rows {
        indexes.entry(table).or_default().push(columns);
    }

    let policies: Vec<(i64, Option<i64>, String)> = sqlx::query_as(POLICIES)
        .bind(role)
        .bind(&subjects)
        .bind(&relations)
        .fetch_all(&mut *conn)
        .await?;
    let (views, unders): (Vec<i64>, Vec<i64>) = over
        .iter()
        .map(|(view, (under, ..))| (*view, *under))
        .unzip();
    let texts: Vec<(i64, String)> = sqlx::query_as(VIEWS)
        .bind(&views)
        .fetch_all(&mut *conn)
        .await?;
    let texts: HashMap<i64, String> = texts.into_iter().collect();
    let asking: Vec<i64> = policies.iter().filter_map(|(_, id, _)| *id).collect();
    let rows: Vec<(bool, i64, String, String)> = sqlx::query_as(ASKED)
        .bind(&asking)
        .bind(&views)
        .bind(&unders)
        .fetch_all(&mut *conn)
        .await?;
    let mut asked: HashMap<(bool, i64), Vec<(String, String)>> = HashMap::new();
    for (view, id, kind, name) in rows {
        asked.entry((view, id)).or_default().push((kind, name));
    }
    let asked = |view: bool, id: i64| -> &[(String, String)] {
        asked
            .get(&(view, id))
            .map(Vec::as_slice)
            .unwrap_or_default()
    };

    for t in &raw.tables {
        let detail = raw.details.entry(t.id).or_default();
        let own = types.get(&t.id);
        detail.types = own
            .into_iter()
            .flatten()
            .filter(|(_, (_, usable))| *usable)
            .map(|(column, (ty, _))| (column.clone(), ty.clone()))
            .collect();
        let mut rules = Vec::new();
        let (relation, schema, table, columns) = match over.get(&t.id) {
            Some((under, view, table)) => {
                let named: Vec<&str> = own
                    .into_iter()
                    .flatten()
                    .map(|(column, _)| column.as_str())
                    .collect();
                let columns = view
                    .under(table, &named, |c| {
                        types.get(under).is_some_and(|t| t.contains_key(c))
                    })
                    .map_err(|r| view.invalid(r))?;
                rules.push(Rule {
                    view: true,
                    text: texts.get(&t.id).map_or("", String::as_str),
                    asked: asked(true, t.id),
                });
                (*under, &table.schema, &table.table, columns)
            }
            None if t.view => continue,
            None => (t.id, &t.schema, &t.name, BTreeMap::new()),
        };
        rules.extend(
            policies
                .iter()
                .filter(|(subject, ..)| *subject == t.id)
                .map(|(_, id, text)| Rule {
                    view: false,
                    text,
                    asked: id.map(|id| asked(false, id)).unwrap_or_default(),
                }),
        );
        detail.visible = visible(&rules, &options.announced);
        detail.indexes = indexes.get(&relation).cloned().unwrap_or_default();
        let said = notes.get(&relation).and_then(|notes| noted(notes));
        detail.watch = said.and_then(|(source, owner)| {
            let owner = if owner.is_empty() {
                None
            } else {
                // A column that is not there: its triggers fail every write.
                let (ty, _) = types.get(&relation)?.get(&owner)?;
                Some((owner, ty.clone()))
            };
            Some(Watch {
                source,
                schema: schema.clone(),
                table: table.clone(),
                owner,
                columns,
            })
        });
    }
    Ok(())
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
    /// What a sweep needs to know of each is read with it: whether its
    /// changes are noted ([`Table::is_watched`](crate::Table::is_watched)),
    /// and what its row-level security policies ask.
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
    /// by other columns than a key of it, or when the table it is over
    /// ([`View::over`](crate::View::over)) is not there, or has not the
    /// columns said or those of its primary key, or when the order it is
    /// walked by ([`View::walked_by`](crate::View::walked_by)) is not of its
    /// primary key's columns;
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
            details: HashMap::new(),
        };
        declare(&mut raw, &options.views)?;
        detail(&mut tx, role, &mut raw, options).await?;
        tx.commit().await?;
        build(role, raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn notes(each: &[(&str, i32, &str)]) -> Option<(String, String)> {
        let notes: Vec<(String, i32, Vec<u8>)> = each
            .iter()
            .map(|(function, ty, args)| ((*function).to_owned(), *ty, args.as_bytes().to_vec()))
            .collect();
        noted(&notes)
    }

    #[test]
    fn a_table_is_watched_by_four_triggers_that_say_the_same() {
        let args = "public.\u{e1}rboles\0due\u{f1}o\0";
        let said = Some(("public.\u{e1}rboles".to_owned(), "due\u{f1}o".to_owned()));
        let all = [
            ("note_changes", 4, args),
            ("note_changes", 16, args),
            ("note_changes", 8, args),
            ("note_truncated", 32, args),
        ];
        assert_eq!(notes(&all), said);
        // A hypertable's deletions, row by row.
        let mut by_row = all;
        by_row[2] = ("note_deleted", 9, args);
        assert_eq!(notes(&by_row), said);
        for missing in 0..all.len() {
            let mut three = all.to_vec();
            three.remove(missing);
            assert_eq!(notes(&three), None, "{missing}");
        }
        // Another name, a function that is not the event's, and one before.
        for other in [
            ("note_changes", 8, "public.b\0due\u{f1}o\0"),
            ("note_changes", 8, "public.\u{e1}rboles\0\0"),
            ("note_changes", 9, args),
            ("note_deleted", 8, args),
            ("note_changes", 10, args),
        ] {
            let mut three = all;
            three[2] = other;
            assert_eq!(notes(&three), None, "{other:?}");
        }
    }

    #[test]
    fn a_triggers_arguments_are_split_at_each_zero() {
        let two = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        let said = two("public.a", "tenant_id");
        assert_eq!(arguments(b"public.a\0tenant_id\0"), said);
        assert_eq!(arguments(b"public.a\0\0"), two("public.a", ""));
        assert_eq!(arguments(b""), None);
        assert_eq!(arguments(b"public.a\0"), None);
        assert_eq!(arguments(b"a\0b\0c\0"), None);
        assert_eq!(arguments(b"\xe1\0b\0"), None);
    }

    fn asks(time: Option<&str>, row: bool, reads: usize) -> Asks {
        Asks {
            time: time.map(str::to_owned),
            row,
            reads,
        }
    }

    #[test]
    fn a_text_says_the_time_the_rows_and_the_queries_it_asks() {
        for quiet in [
            "",
            "(tenant_id = (NULLIF(current_setting('app.tenant'::text, true), ''::text))::integer)",
            "((archived_at IS NULL) OR (CURRENT_USER = 'x'::name))",
            // A text, a quoted name, a column and a function of another name.
            "((a = 'it''s now() ROW( d.* FROM x'::text) AND (\"now\" = 1) AND (age > 3) AND know(b))",
            "((a = 'nowhere'::text) OR (a = 'see you tomorrow'::text))",
            "(EXTRACT(year FROM placed_at) > (2020)::numeric)",
            "(a IS DISTINCT FROM b)",
            "( SELECT holds('a'::text, 'b'::text) AS holds)",
            "(district_id IN ( SELECT d.a IS DISTINCT FROM d.b))",
            "((id IS NULL) AND (EXISTS ( SELECT 1\n   FROM reach('d'::text, 't'::text) reach(district_id))))",
            "( SELECT 1\n   FROM public.\"Reach\"('a'::text) r(a, b), LATERAL f(r.a) g\n  WHERE (r.a = 1))",
        ] {
            assert_eq!(Asks::of(quiet), Asks::default(), "{quiet}");
        }
        for (sql, time) in [
            ("(ends_at > now())", "now()"),
            ("(born < CURRENT_DATE)", "CURRENT_DATE"),
            ("(at < LOCALTIMESTAMP(0))", "LOCALTIMESTAMP"),
            (
                "(age((at)::timestamp with time zone) > '1 day'::interval)",
                "age()",
            ),
            ("(random() < 0.5)", "random()"),
            ("(ends_on >= ('now'::text)::date)", "'now'"),
            ("(at > ('Today 08:00'::text)::timestamp)", "'Today 08:00'"),
        ] {
            assert_eq!(Asks::of(sql), asks(Some(time), false, 0), "{sql}");
        }
        // So does a function read as an item of `FROM`, which is no relation.
        for (sql, time, reads) in [
            ("(at <= ( SELECT n.n\n   FROM now() n(n)))", "now()", 0),
            (
                " SELECT t.a\n   FROM t\n     CROSS JOIN now() n(n)\n  WHERE (t.at <= n.n);",
                "now()",
                1,
            ),
            (" SELECT t.a\n   FROM random() r(r),\n    t;", "random()", 1),
        ] {
            assert_eq!(Asks::of(sql), asks(Some(time), false, reads), "{sql}");
        }
        for row in ["sees(devices.*)", "(ROW(a, b) = ROW(1, 2))"] {
            assert_eq!(Asks::of(row), asks(None, true, 0), "{row}");
        }
        for (sql, reads) in [
            (
                " SELECT a,\n    b\n   FROM t\n  WHERE (a = ANY (ARRAY[1, 2]));",
                1,
            ),
            (
                "(EXISTS ( SELECT 1\n   FROM devices d\n  WHERE (d.id = devices.parent_id)))",
                1,
            ),
            ("(a IN ( SELECT x.a\n   FROM ONLY \"Odd\".x))", 1),
            (
                " SELECT f.a\n   FROM f(1) f(a),\n    t\n  ORDER BY f.a, f.b;",
                1,
            ),
            (" SELECT t.a\n   FROM (t\n     JOIN u ON ((t.a = u.a)));", 2),
            (
                " SELECT x.a\n   FROM ( SELECT t.a, t.b\n           FROM t) x;",
                1,
            ),
            (" SELECT t.a\n   FROM t\nUNION\n SELECT u.a\n   FROM u;", 2),
        ] {
            assert_eq!(Asks::of(sql), asks(None, false, reads), "{sql}");
        }
    }

    #[test]
    fn what_is_seen_is_told_by_the_columns_and_the_functions_announced() {
        let asked = |each: &[(&str, &str)]| -> Vec<(String, String)> {
            each.iter()
                .map(|(kind, name)| ((*kind).to_owned(), (*name).to_owned()))
                .collect()
        };
        let archived = asked(&[("column", "archived_at")]);
        let held = asked(&[("column", "district_id"), ("function", "public.holds")]);
        let rules = [
            Rule {
                view: true,
                text: " SELECT a\n   FROM t\n  WHERE holds(district_id);",
                asked: &held,
            },
            Rule {
                view: false,
                text: "(archived_at IS NULL)",
                asked: &archived,
            },
        ];
        let told = visible(&rules, &["public.holds".to_owned()]);
        assert_eq!(
            told.columns,
            BTreeSet::from(["archived_at".to_owned(), "district_id".to_owned()])
        );
        assert_eq!(told.rules, [rules[0].text, rules[1].text]);
        assert_eq!(told.untold, None);
        // Its columns stand, whatever else it asks.
        let untold = visible(&rules, &[]);
        assert_eq!(untold.columns, told.columns);
        assert_eq!(
            untold.untold.as_deref(),
            Some("the view asks public.holds, which is not announced")
        );

        let why = |view: bool, text: &str, each: &[(&str, &str)]| {
            let asked = asked(each);
            let rule = Rule {
                view,
                text,
                asked: &asked,
            };
            visible(&[rule], &[]).untold
        };
        assert_eq!(
            why(false, "(b > 0)", &[("relation", "public.orders")]).as_deref(),
            Some("a policy reads public.orders")
        );
        assert_eq!(
            why(false, "(ends_at > now())", &[]).as_deref(),
            Some("a policy asks now()")
        );
        assert_eq!(
            why(false, "sees(devices.*)", &[]).as_deref(),
            Some("a policy takes a whole row")
        );
        let itself = "(EXISTS ( SELECT 1\n   FROM t x\n  WHERE (x.a = t.b)))";
        assert_eq!(
            why(false, itself, &[]).as_deref(),
            Some("a policy reads rows by a query of its own")
        );
        assert_eq!(why(true, " SELECT a\n   FROM t;", &[]), None);
        assert_eq!(
            why(true, " SELECT t.a\n   FROM t,\n    t u;", &[]).as_deref(),
            Some("the view reads rows by a query of its own")
        );
    }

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
