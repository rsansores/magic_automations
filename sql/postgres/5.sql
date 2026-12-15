-- magic_automations, schema version 5: the jobs of a rule's row that have
-- not finished yet, found by the rule and the row, so a sweep that fires at
-- every run asks each row once without reading the rule's whole queue.

CREATE INDEX jobs_unfinished ON magic_automations.jobs (rule_id, subject)
    WHERE state IN ('pending', 'running', 'waiting');
