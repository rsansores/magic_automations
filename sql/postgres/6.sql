-- magic_automations, schema version 6: the runs that could not read a row
-- they were set off for, kept beside the firings and pruned with them, so
-- `Engine::rule_runs` lists both — each found by its rule, the latest run
-- first — for as long as the other. A run is recorded once, however many
-- rows it could not read; the runs of a database of an earlier version
-- are found in its log.

CREATE TABLE magic_automations.unread (
    rule_id bigint NOT NULL REFERENCES magic_automations.rules (id),
    version int NOT NULL,
    run     bigint NOT NULL,
    at      timestamptz NOT NULL,
    PRIMARY KEY (rule_id, run)
);
CREATE INDEX unread_pruned ON magic_automations.unread (at);

-- A run's moment is that of its first row not read, as a run records it,
-- whether or not the run finished.
INSERT INTO magic_automations.unread (rule_id, version, run, at)
SELECT rule_id, min(version), run, min(at)
  FROM magic_automations.log
 WHERE entry->>'kind' = 'not_readable'
 GROUP BY rule_id, run
ON CONFLICT (rule_id, run) DO NOTHING;

-- The firings of a rule, the latest run first. Built last: it locks
-- `fired` against writes until the step commits.
CREATE INDEX fired_run ON magic_automations.fired (rule_id, run DESC);
