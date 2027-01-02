-- magic_automations, schema version 9: a sweep reads the rows that changed
-- rather than the whole table. The application's tables note what changes in
-- them (`watch_table`), in the transaction that changes it, and only what an
-- active sweep reads; the engine finds the rows of each rule from there.
--
-- A rule active before this version is read whole, a page at a time, until
-- the engine has watched its tables and walked it once: what `holding` keeps
-- of it stands, and nothing fires for the upgrade.

-- When an engine last said it runs. With none for an hour nothing is noted:
-- the one that comes back watches every rule anew.
ALTER TABLE magic_automations.engine ADD COLUMN beat_at timestamptz;

-- The columns some active sweep reaches a table's rows by, and the columns
-- whose change any of them minds. `source` is the name the table's triggers say.
CREATE TABLE magic_automations.links (
    id       int GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    source   text   NOT NULL,
    columns  text[] NOT NULL CHECK (cardinality(columns) > 0),
    compared text[] NOT NULL,
    UNIQUE (source, columns)
);

-- The places of each active sweep's condition that read a link. `id` is new
-- each time a rule is watched anew: what names an old one is dropped.
CREATE TABLE magic_automations.watching (
    id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    rule_id  bigint NOT NULL REFERENCES magic_automations.rules (id),
    node     int    NOT NULL,
    link_id  int    NOT NULL REFERENCES magic_automations.links (id),
    owner    text   NOT NULL,
    compared text[] NOT NULL,             -- its own part of the link's
    UNIQUE (rule_id, node)
);
CREATE INDEX watching_link ON magic_automations.watching (link_id, owner);
CREATE INDEX watching_owner ON magic_automations.watching (owner);

-- What changed, appended by the application's own transactions. No unique
-- key but its identity and no foreign key: a write waits for no other, nor
-- for the engine. Consumed by DELETE; `id` is never a cursor, for a
-- transaction may commit after another that drew a later one.
CREATE TABLE magic_automations.pending (
    owner   text   NOT NULL,              -- '': any owner's
    id      bigint GENERATED ALWAYS AS IDENTITY,
    source  text   NOT NULL,              -- '': every table (`recheck_in`)
    link_id int,                          -- null: any row of it may have changed
    link    text[],
    seen    xid8,                         -- null, or: only the rules watched from here on
    PRIMARY KEY (owner, id),
    CHECK ((link_id IS NULL) = (link IS NULL))
) WITH (autovacuum_vacuum_scale_factor = 0, autovacuum_vacuum_threshold = 5000,
        autovacuum_vacuum_insert_scale_factor = 0.2);

-- Changed rows a rule's own rows are still to be found from. `place` is a
-- `watching.id`; 0, with an empty link, is every row of the rule's subject.
-- `times` grows each time it is noted again.
CREATE TABLE magic_automations.spread (
    rule_id bigint NOT NULL,
    place   bigint NOT NULL,
    link    text[] NOT NULL,
    times   bigint NOT NULL DEFAULT 1,
    PRIMARY KEY (rule_id, place, link)
) WITH (autovacuum_vacuum_scale_factor = 0.02);

-- The rows of a rule to read again at the first tick from `at` on. Written by
-- whoever holds the rule's sweep lease, and nobody else.
CREATE TABLE magic_automations.due (
    rule_id bigint      NOT NULL,
    subject text        NOT NULL,         -- as in `holding`
    at      timestamptz NOT NULL,         -- of a row owed: since when
    owed    boolean     NOT NULL DEFAULT false, -- it holds, and is still to fire
    tries   int         NOT NULL DEFAULT 0,     -- how often it could not be read
    PRIMARY KEY (rule_id, subject)
) WITH (autovacuum_vacuum_scale_factor = 0.02);
CREATE INDEX due_next ON magic_automations.due (rule_id, owed, at, subject);

ALTER TABLE magic_automations.rules
    -- What its tables are watched for; null: they are not.
    ADD COLUMN plan        text,
    -- Once every transaction before this one ended, no change goes unnoted.
    ADD COLUMN watch_since xid8,
    ADD COLUMN watch_on    boolean NOT NULL DEFAULT false,
    -- Whether what changes is all there is to read.
    ADD COLUMN noted       boolean NOT NULL DEFAULT false,
    ADD COLUMN walked_at   timestamptz,
    -- The walk in hand, {"after": <subject or null>, "sure": <boolean>}: a
    -- run that ended before its last page leaves the next one the rest.
    ADD COLUMN walk        jsonb,
    ADD CONSTRAINT rules_noted
        CHECK (NOT noted OR (active AND watch_on AND plan IS NOT NULL));

-- A rule switched on or off is watched anew, whichever build switches it.
CREATE FUNCTION magic_automations.forget_watch() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    IF NEW.active IS DISTINCT FROM OLD.active THEN
        NEW.plan := NULL;
        NEW.watch_since := NULL;
        NEW.watch_on := false;
        NEW.noted := false;
        NEW.walked_at := NULL;
        NEW.walk := NULL;
        DELETE FROM magic_automations.watching WHERE rule_id = NEW.id;
    END IF;
    RETURN NEW;
END
$$;
CREATE TRIGGER rules_forget_watch BEFORE UPDATE OF active ON magic_automations.rules
    FOR EACH ROW EXECUTE FUNCTION magic_automations.forget_watch();

-- Whether notes are of any use: an engine said it runs within the hour. By
-- the start of the transaction, which is never later than what it can see.
CREATE FUNCTION magic_automations.is_heard() RETURNS boolean
LANGUAGE sql STABLE SET search_path = pg_catalog, pg_temp AS $$
    SELECT EXISTS (SELECT FROM magic_automations.engine e
                    WHERE e.id = 1 AND e.beat_at > now() - interval '1 hour')
$$;

-- A transaction on an older snapshot may not see a rule watched since: says
-- so once of each table, for the engine to walk those rules. Answers whether
-- the transaction is one.
CREATE FUNCTION magic_automations.note_older(p_source text) RETURNS boolean
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    v_said text := 'magic_automations.s' || md5(p_source);
BEGIN
    IF current_setting('transaction_isolation') NOT IN ('repeatable read', 'serializable') THEN
        RETURN false;
    END IF;
    -- Undone with the note by a rollback to a savepoint.
    IF current_setting(v_said, true) IS DISTINCT FROM 'on' THEN
        INSERT INTO magic_automations.pending (owner, source, seen)
        VALUES ('', p_source, pg_snapshot_xmin(pg_current_snapshot()));
        PERFORM set_config(v_said, 'on', true);
    END IF;
    RETURN true;
END
$$;

-- Notes what a statement changed. Arguments: the table's name, always the
-- same for it (a row trigger of a hypertable is told the chunk's), and the
-- column of its owner, '' for none. It never sorts: the planner takes a
-- statement's rows for a few, and would sort a hundred thousand of them where
-- a hash costs a sixth.
CREATE FUNCTION magic_automations.note_changes() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER
SET search_path = pg_catalog, pg_temp SET timezone = 'UTC' SET datestyle = 'ISO, YMD'
SET enable_sort = off AS $$
DECLARE
    v_side  text;
    v_links text;
    v_gone  boolean;
    v_any   boolean;
BEGIN
    IF current_setting('transaction_isolation') IN ('repeatable read', 'serializable') THEN
        EXECUTE format('SELECT EXISTS (SELECT FROM %I)',
                       CASE TG_OP WHEN 'DELETE' THEN 'old_rows' ELSE 'new_rows' END) INTO v_any;
        IF v_any THEN
            PERFORM magic_automations.note_older(TG_ARGV[0]);
        END IF;
    END IF;
    IF NOT magic_automations.is_heard() THEN
        RETURN NULL;
    END IF;
    -- Every link watched is a row of one list, for one statement to note them
    -- all: to plan one is most of what a write of one row costs. One
    -- collation for all: columns of two would have none to compare by.
    SELECT string_agg(format('(%s, ARRAY[%s], ARRAY[%s]::text[])', k.id,
               (SELECT string_agg(format('r.%I::text COLLATE "C"', u.c), ', ' ORDER BY u.n)
                  FROM unnest(k.columns) WITH ORDINALITY u (c, n)),
               CASE TG_OP WHEN 'UPDATE' THEN
                   (SELECT string_agg(format('r.%I::text COLLATE "C"', u.c), ', ' ORDER BY u.n)
                      FROM unnest(k.compared) WITH ORDINALITY u (c, n)) END), ', '),
           bool_or(EXISTS (
               SELECT FROM unnest(array_append(k.columns || k.compared, TG_ARGV[1])) u (c)
                WHERE u.c <> ''
                  AND NOT EXISTS (SELECT FROM pg_attribute a
                                   WHERE a.attrelid = TG_RELID AND a.attname = u.c::name
                                     AND a.attnum > 0 AND NOT a.attisdropped)))
      INTO v_links, v_gone
      FROM magic_automations.links k
     WHERE k.source = TG_ARGV[0]
       AND EXISTS (SELECT FROM magic_automations.watching w WHERE w.link_id = k.id);
    IF v_links IS NULL THEN
        RETURN NULL;
    END IF;
    -- A column dropped since, its owner's too: the application's write goes
    -- on, and the rules that read the table are walked.
    IF v_gone THEN
        INSERT INTO magic_automations.pending (owner, source) VALUES ('', TG_ARGV[0]);
        RETURN NULL;
    END IF;
    v_side := 'SELECT ' || CASE TG_ARGV[1] WHEN '' THEN '''''::text'
                                ELSE format('coalesce(r.%I::text, '''')', TG_ARGV[1]) END
        || ' AS o, l.id, l.v, l.s FROM new_rows r CROSS JOIN LATERAL (VALUES '
        || v_links || ') l (id, v, s)';
    IF TG_OP = 'DELETE' THEN
        v_side := replace(v_side, ' FROM new_rows r ', ' FROM old_rows r ');
    ELSIF TG_OP = 'UPDATE' THEN
        -- What there were not as many of before as after: of multisets,
        -- (c, 10), (c, 20), (c, 20) is not (c, 10), (c, 10), (c, 20).
        v_side := 'SELECT e.o, e.id, e.v FROM (SELECT a.*, 1 AS n FROM (' || v_side
            || ') a UNION ALL SELECT b.*, -1 FROM ('
            || replace(v_side, ' FROM new_rows r ', ' FROM old_rows r ')
            || ') b) e GROUP BY e.o, e.id, e.v, e.s HAVING sum(e.n) <> 0';
    END IF;
    EXECUTE 'INSERT INTO magic_automations.pending (owner, source, link_id, link) '
            'SELECT DISTINCT x.o, $1, x.id, x.v FROM (' || v_side || ') x '
            'WHERE array_position(x.v, NULL) IS NULL AND (x.o = '''' OR EXISTS ('
            'SELECT FROM magic_automations.watching w WHERE w.link_id = x.id AND w.owner = x.o))'
    USING TG_ARGV[0];
    RETURN NULL;
END
$$;

-- The same for one row deleted: a hypertable with a columnstore refuses a
-- DELETE trigger that reads transition tables.
CREATE FUNCTION magic_automations.note_deleted() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER
SET search_path = pg_catalog, pg_temp SET timezone = 'UTC' SET datestyle = 'ISO, YMD' AS $$
DECLARE
    v_was   jsonb;
    v_owner text;
BEGIN
    PERFORM magic_automations.note_older(TG_ARGV[0]);
    IF NOT magic_automations.is_heard()
       OR NOT EXISTS (SELECT FROM magic_automations.links k
                        JOIN magic_automations.watching w ON w.link_id = k.id
                       WHERE k.source = TG_ARGV[0]) THEN
        RETURN NULL;
    END IF;
    v_was := to_jsonb(OLD);
    v_owner := CASE TG_ARGV[1] WHEN '' THEN '' ELSE coalesce(v_was ->> TG_ARGV[1], '') END;
    INSERT INTO magic_automations.pending (owner, source, link_id, link)
    SELECT v_owner, TG_ARGV[0], k.id, l.link
      FROM magic_automations.links k
     CROSS JOIN LATERAL (SELECT array_agg(v_was ->> u.c ORDER BY u.n) AS link
                           FROM unnest(k.columns) WITH ORDINALITY u (c, n)) l
     WHERE k.source = TG_ARGV[0] AND array_position(l.link, NULL) IS NULL
       AND EXISTS (SELECT FROM magic_automations.watching w
                    WHERE w.link_id = k.id AND (v_owner = '' OR w.owner = v_owner));
    RETURN NULL;
END
$$;

CREATE FUNCTION magic_automations.note_truncated() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    INSERT INTO magic_automations.pending (owner, source) VALUES ('', TG_ARGV[0]);
    RETURN NULL;
END
$$;

-- For a table that decides what the rules may see (a permission, a member of
-- a group, where a node hangs): has the sweeps of the owners whose rows a
-- statement changed read every row again. Arguments: the owner's column,
-- then the columns whose update counts, any when none is said. A statement
-- trigger AFTER one of INSERT, UPDATE or DELETE, with the transition tables
-- `new_rows` and `old_rows` the event has.
CREATE FUNCTION magic_automations.note_recheck() RETURNS trigger
LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    v_side    text := format('SELECT coalesce(r.%I::text, '''') AS o', TG_ARGV[0]);
    v_changed text;
BEGIN
    IF TG_OP = 'UPDATE' THEN
        v_side := v_side || CASE TG_NARGS WHEN 1 THEN ', to_jsonb(r) AS s' ELSE
            format(', ARRAY[%s] AS s',
                (SELECT string_agg(format('r.%I::text COLLATE "C"', TG_ARGV[n]), ', ' ORDER BY n)
                   FROM generate_series(1, TG_NARGS - 1) n)) END;
        v_changed := format(
            '(%1$s FROM old_rows r EXCEPT ALL %1$s FROM new_rows r) UNION ALL '
            '(%1$s FROM new_rows r EXCEPT ALL %1$s FROM old_rows r)', v_side);
    ELSE
        v_changed := v_side || CASE TG_OP WHEN 'DELETE' THEN ' FROM old_rows r'
                                          ELSE ' FROM new_rows r' END;
    END IF;
    EXECUTE format(
        'INSERT INTO magic_automations.pending (owner, source) '
        'SELECT DISTINCT x.o, '''' FROM (%s) x WHERE $1 OR x.o = '''' OR EXISTS ('
        'SELECT FROM magic_automations.watching w WHERE w.owner = x.o)', v_changed)
    USING current_setting('transaction_isolation') IN ('repeatable read', 'serializable');
    RETURN NULL;
END
$$;

-- Makes a table note its changes: for a migration, run by the table's owner.
-- Run again, it makes the triggers again. `p_owner` is the column that holds
-- what a rule's owner is; none: every owner's rules mind every row, which is
-- for a catalogue they share.
CREATE FUNCTION magic_automations.watch_table(p_table regclass, p_owner text DEFAULT NULL)
RETURNS void LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    v_schema text;
    v_name   text;
    v_kind   "char";
    v_source text;
    v_hyper  boolean := false;
BEGIN
    SELECT n.nspname, c.relname, c.relkind INTO STRICT v_schema, v_name, v_kind
      FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE c.oid = p_table;
    IF v_kind NOT IN ('r', 'p') THEN
        RAISE EXCEPTION 'watch_table: % is no table: watch the one under it', p_table;
    END IF;
    IF p_owner IS NOT NULL AND NOT EXISTS (
        SELECT FROM pg_attribute a WHERE a.attrelid = p_table AND a.attname = p_owner
           AND a.attnum > 0 AND NOT a.attisdropped) THEN
        RAISE EXCEPTION 'watch_table: % has no column %', p_table, p_owner;
    END IF;
    v_source := format('%I.%I', v_schema, v_name);
    IF to_regclass('timescaledb_information.hypertables') IS NOT NULL THEN
        EXECUTE 'SELECT EXISTS (SELECT FROM timescaledb_information.hypertables '
                'WHERE hypertable_schema = $1 AND hypertable_name = $2)'
           INTO v_hyper USING v_schema, v_name;
    END IF;
    PERFORM magic_automations.unwatch_table(p_table);
    EXECUTE format('CREATE TRIGGER magic_automations_insert AFTER INSERT ON %s '
        'REFERENCING NEW TABLE AS new_rows FOR EACH STATEMENT '
        'EXECUTE FUNCTION magic_automations.note_changes(%L, %L)',
        p_table, v_source, coalesce(p_owner, ''));
    EXECUTE format('CREATE TRIGGER magic_automations_update AFTER UPDATE ON %s '
        'REFERENCING OLD TABLE AS old_rows NEW TABLE AS new_rows FOR EACH STATEMENT '
        'EXECUTE FUNCTION magic_automations.note_changes(%L, %L)',
        p_table, v_source, coalesce(p_owner, ''));
    -- Every hypertable, for its columnstore may be enabled later.
    EXECUTE format(CASE WHEN v_hyper THEN
        'CREATE TRIGGER magic_automations_delete AFTER DELETE ON %s FOR EACH ROW '
        'EXECUTE FUNCTION magic_automations.note_deleted(%L, %L)'
        ELSE
        'CREATE TRIGGER magic_automations_delete AFTER DELETE ON %s '
        'REFERENCING OLD TABLE AS old_rows FOR EACH STATEMENT '
        'EXECUTE FUNCTION magic_automations.note_changes(%L, %L)' END,
        p_table, v_source, coalesce(p_owner, ''));
    EXECUTE format('CREATE TRIGGER magic_automations_truncate AFTER TRUNCATE ON %s '
        'FOR EACH STATEMENT EXECUTE FUNCTION magic_automations.note_truncated(%L, %L)',
        p_table, v_source, coalesce(p_owner, ''));
END
$$;

-- Takes the triggers of `watch_table` off.
CREATE FUNCTION magic_automations.unwatch_table(p_table regclass) RETURNS void
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
DECLARE
    v_name text;
BEGIN
    FOR v_name IN SELECT t.tgname FROM pg_trigger t
                   WHERE t.tgrelid = p_table AND NOT t.tgisinternal
                     AND t.tgname IN ('magic_automations_insert', 'magic_automations_update',
                                      'magic_automations_delete', 'magic_automations_truncate')
    LOOP
        EXECUTE format('DROP TRIGGER %I ON %s', v_name, p_table);
    END LOOP;
END
$$;

REVOKE ALL ON FUNCTION magic_automations.is_heard(), magic_automations.note_older(text),
    magic_automations.note_changes(), magic_automations.note_deleted(),
    magic_automations.note_truncated(), magic_automations.note_recheck(),
    magic_automations.watch_table(regclass, text), magic_automations.unwatch_table(regclass) FROM PUBLIC;
