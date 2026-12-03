-- magic_automations, schema version 1: the engine's rules, their versions,
-- what fired, the jobs of its actions, the state its sweeps keep, and the
-- run log.

CREATE SCHEMA magic_automations;

CREATE TABLE magic_automations.version (
    id      int PRIMARY KEY CHECK (id = 1),
    version int NOT NULL
);

-- The kill switch of every rule at once.
CREATE TABLE magic_automations.engine (
    id     int PRIMARY KEY CHECK (id = 1),
    halted boolean NOT NULL DEFAULT false
);
INSERT INTO magic_automations.engine (id) VALUES (1);

CREATE TABLE magic_automations.rules (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    owner        text NOT NULL,
    name         text NOT NULL,
    -- The current version.
    version      int NOT NULL,
    active       boolean NOT NULL DEFAULT false,
    -- Its kill switch: nothing fires and no job runs while it is on.
    halted       boolean NOT NULL DEFAULT false,
    activated_at timestamptz,
    -- A sweep rule's next tick, claimed by one process.
    next_tick    timestamptz,
    -- The sweep that holds the rule, and until when by the database's
    -- clock: one sweep of a rule runs at a time, start to end.
    sweep_run    bigint,
    sweep_until  timestamptz,
    CHECK ((sweep_run IS NULL) = (sweep_until IS NULL)),
    created_at   timestamptz NOT NULL,
    UNIQUE (owner, name)
);
CREATE INDEX rules_due ON magic_automations.rules (next_tick) WHERE active AND NOT halted;

CREATE TABLE magic_automations.versions (
    rule_id     bigint NOT NULL REFERENCES magic_automations.rules (id),
    version     int NOT NULL,
    definition  jsonb NOT NULL,
    -- From the definition, for the engine to find a rule by its trigger.
    trigger     text NOT NULL CHECK (trigger IN ('event', 'sweep', 'manual')),
    event_types text[] NOT NULL DEFAULT '{}',
    created_by  text,
    created_at  timestamptz NOT NULL,
    PRIMARY KEY (rule_id, version)
);
CREATE INDEX versions_event_types ON magic_automations.versions USING gin (event_types);

-- Each firing, once: the idempotency key of its actions.
CREATE TABLE magic_automations.fired (
    rule_id    bigint NOT NULL REFERENCES magic_automations.rules (id),
    version    int NOT NULL,
    subject    text NOT NULL,
    window_key text NOT NULL,
    run        bigint NOT NULL,
    at         timestamptz NOT NULL,
    PRIMARY KEY (rule_id, version, subject, window_key)
);
-- The cooldown's read, and the most per hour's.
CREATE INDEX fired_subject ON magic_automations.fired (rule_id, subject, at DESC);
CREATE INDEX fired_at ON magic_automations.fired (rule_id, at);
CREATE INDEX fired_pruned ON magic_automations.fired (at);

-- What the AI answered of a row in a window: a run handed again asks it
-- once.
CREATE TABLE magic_automations.decisions (
    rule_id    bigint NOT NULL REFERENCES magic_automations.rules (id),
    version    int NOT NULL,
    subject    text NOT NULL,
    window_key text NOT NULL,
    holds      boolean NOT NULL,
    fields     jsonb NOT NULL,
    at         timestamptz NOT NULL,
    PRIMARY KEY (rule_id, version, subject, window_key)
);
CREATE INDEX decisions_at ON magic_automations.decisions (at);

-- The rows a sweep rule's condition held of at its last sweep.
CREATE TABLE magic_automations.holding (
    rule_id bigint NOT NULL REFERENCES magic_automations.rules (id),
    subject text NOT NULL,
    PRIMARY KEY (rule_id, subject)
);

CREATE TABLE magic_automations.jobs (
    id           bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    rule_id      bigint NOT NULL REFERENCES magic_automations.rules (id),
    version      int NOT NULL,
    subject      text NOT NULL,
    window_key   text NOT NULL,
    -- The action's place in the rule: `0`, and `0.1` for the second of
    -- what the first runs after.
    step         text NOT NULL,
    run          bigint NOT NULL,
    kind         text NOT NULL,
    action       jsonb NOT NULL,
    variables    jsonb NOT NULL,
    state        text NOT NULL
        CHECK (state IN ('pending', 'running', 'waiting', 'done', 'dead', 'cancelled')),
    attempts     int NOT NULL DEFAULT 0,
    run_at       timestamptz NOT NULL,
    locked_until timestamptz,
    error        text,
    created_at   timestamptz NOT NULL,
    finished_at  timestamptz,
    UNIQUE (rule_id, version, subject, window_key, step)
);
CREATE INDEX jobs_due ON magic_automations.jobs (run_at) WHERE state = 'pending';
CREATE INDEX jobs_running ON magic_automations.jobs (locked_until) WHERE state = 'running';
CREATE INDEX jobs_waiting ON magic_automations.jobs (run_at) WHERE state = 'waiting';
CREATE INDEX jobs_rule ON magic_automations.jobs (rule_id, state);
CREATE INDEX jobs_finished ON magic_automations.jobs (finished_at)
    WHERE state IN ('done', 'cancelled');

CREATE SEQUENCE magic_automations.runs AS bigint;

-- What each run did, entry by entry: appended, never updated.
CREATE TABLE magic_automations.log (
    -- The order entries were written in.
    id      bigint GENERATED ALWAYS AS IDENTITY,
    at      timestamptz NOT NULL,
    run     bigint NOT NULL,
    rule_id bigint NOT NULL,
    version int NOT NULL,
    subject text,
    entry   jsonb NOT NULL
);
CREATE INDEX log_run ON magic_automations.log (run, id);
CREATE INDEX log_rule ON magic_automations.log (rule_id, at DESC, id DESC);

-- With TimescaleDB, the log is a hypertable kept 12 months and compressed
-- after a week; without it, a plain table.
DO $$
BEGIN
    IF EXISTS (SELECT 1 FROM pg_extension WHERE extname = 'timescaledb') THEN
        PERFORM create_hypertable('magic_automations.log', 'at',
            chunk_time_interval => INTERVAL '7 days');
        ALTER TABLE magic_automations.log SET (
            timescaledb.compress,
            timescaledb.compress_segmentby = 'rule_id',
            timescaledb.compress_orderby = 'at DESC, id DESC'
        );
        PERFORM add_compression_policy('magic_automations.log', INTERVAL '7 days');
        PERFORM add_retention_policy('magic_automations.log', INTERVAL '12 months');
    END IF;
END
$$;
