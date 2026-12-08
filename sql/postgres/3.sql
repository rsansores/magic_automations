-- magic_automations, schema version 3: a shared fact renamed in the rules
-- that name it renames it in each version of theirs, which keeps its
-- number; each version says what was renamed in it, when and by whom.

ALTER TABLE magic_automations.versions
    ADD COLUMN renamed jsonb NOT NULL DEFAULT '[]';
