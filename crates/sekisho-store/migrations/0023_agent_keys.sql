-- Sekisho plan 5b: agent keys (D336).
--
-- An agent's keys are environment keys it owns, each recording the person who
-- made it. The hooks refuse the key while that person lacks Run on the agent,
-- can't use the key's environment or is disabled; offboarding the person
-- revokes it. NULL for a person's own keys.
ALTER TABLE env_keys ADD COLUMN created_by uuid REFERENCES users (id);

-- An agent key always expires, within 90 days of the day it was made, and
-- never uses personal connections. That the owner is an agent is the store's
-- to keep: one table can't say it.
ALTER TABLE env_keys ADD CONSTRAINT env_keys_agent_key_rules CHECK (
    created_by IS NULL
    OR (expires_at IS NOT NULL
        AND expires_at <= created_at + interval '90 days'
        AND NOT personal_connections)
);

CREATE INDEX env_keys_created_by ON env_keys (created_by) WHERE created_by IS NOT NULL;
