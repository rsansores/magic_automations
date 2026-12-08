-- magic_automations, schema version 3: a shared fact renamed in the rules
-- that name it renames it in each version of theirs, which keeps its
-- number; each version says what was renamed in it, when and by whom, and
-- each rule how many times one was.

ALTER TABLE magic_automations.versions
    ADD COLUMN renamed jsonb NOT NULL DEFAULT '[]';

-- How many times a shared fact was renamed in the rule: a run that read it
-- before fires nothing more, as one that read a version since replaced.
ALTER TABLE magic_automations.rules
    ADD COLUMN renames int NOT NULL DEFAULT 0;
