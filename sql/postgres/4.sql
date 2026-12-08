-- magic_automations, schema version 4: how far the message a job sent has
-- got, as its provider tells it — sent, failed, delivered, read — never
-- going back. Null until a status is recorded; no table is rewritten.

ALTER TABLE magic_automations.jobs
    ADD COLUMN delivery text
        CHECK (delivery IN ('sent', 'failed', 'delivered', 'read'));
