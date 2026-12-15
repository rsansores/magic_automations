-- magic_automations, schema version 5: the sends of a rule's row that have
-- not gone out yet, found by the rule and the row, so a sweep that fires at
-- every run asks each row once without reading the rule's whole queue.

CREATE INDEX jobs_unsent ON magic_automations.jobs (rule_id, subject)
    WHERE kind = 'send' AND state IN ('pending', 'running');
