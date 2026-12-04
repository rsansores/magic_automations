-- magic_automations, schema version 2: a rule can be archived. An archived
-- rule is inactive and nothing runs it; its name is free for another rule
-- of its owner, so no two rules of an owner that are not archived have one
-- name.

ALTER TABLE magic_automations.rules
    ADD COLUMN archived_at timestamptz,
    ADD COLUMN archived_by text,
    ADD CONSTRAINT rules_archived_inactive CHECK (archived_at IS NULL OR NOT active),
    ADD CONSTRAINT rules_archived_by CHECK (archived_at IS NOT NULL OR archived_by IS NULL),
    DROP CONSTRAINT rules_owner_name_key;
CREATE UNIQUE INDEX rules_live_name ON magic_automations.rules (owner, name)
    WHERE archived_at IS NULL;
CREATE INDEX rules_archived ON magic_automations.rules (owner, name, archived_at DESC)
    WHERE archived_at IS NOT NULL;
