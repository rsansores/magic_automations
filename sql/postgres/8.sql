-- magic_automations, schema version 8: what a sweep that fires on entering
-- finds already in the state when its rule is activated, or its condition
-- edited, is recorded in `holding` before it sweeps, and fires nothing.
--
-- `holding_of`: the version whose condition `holding` keeps the rows of,
-- when it is not the current one's; 0 for none, a rule just activated.
-- `baseline_at`: when the engine next records them, until which no sweep of
-- the rule runs. `baseline_error`: why the last attempt failed, so that
-- one that fails the same again is not logged again. `baseline_tries`: how
-- many failed since, each waited longer after; `baseline_unread`: how many
-- of them for the condition before the edit, which is given up on.
--
-- A rule active before this version waits for none: what `holding`
-- keeps of it stands, and it sweeps as it did. Of a sweep that fires at
-- every run it kept those that fired, not every row in the state: what it
-- holds is no version's until it is swept.

ALTER TABLE magic_automations.rules
    ADD COLUMN holding_of     int CHECK (holding_of >= 0),
    ADD COLUMN baseline_at    timestamptz,
    ADD COLUMN baseline_error text,
    ADD COLUMN baseline_tries int NOT NULL DEFAULT 0,
    ADD COLUMN baseline_unread int NOT NULL DEFAULT 0,
    ADD CONSTRAINT rules_baseline
        CHECK (baseline_at IS NULL OR (active AND holding_of IS NOT NULL));
UPDATE magic_automations.rules r SET holding_of = 0
  FROM magic_automations.versions v
 WHERE v.rule_id = r.id AND v.version = r.version AND r.active
   AND v.definition -> 'trigger' ->> 'fires' = 'every_run';
CREATE INDEX rules_baseline_due ON magic_automations.rules (baseline_at)
    WHERE baseline_at IS NOT NULL;

-- The runs a rule's list shows though they fired nothing: those that could
-- not read a row and, from this version, those that recorded a baseline.
ALTER TABLE magic_automations.unread RENAME TO listed;
ALTER TABLE magic_automations.listed RENAME CONSTRAINT unread_pkey TO listed_pkey;
ALTER TABLE magic_automations.listed
    RENAME CONSTRAINT unread_rule_id_fkey TO listed_rule_id_fkey;
ALTER INDEX magic_automations.unread_pruned RENAME TO listed_pruned;
