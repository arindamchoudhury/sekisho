-- Sekisho plan 6, Task 13b: the auditor role and audit keys (D382, D383).

-- An auditor reads the whole audit and changes nothing. Like the admin mark,
-- it is for people: an agent is never one.
ALTER TABLE users ADD COLUMN auditor boolean NOT NULL DEFAULT false;

ALTER TABLE users
    DROP CONSTRAINT users_agent_is_no_person,
    ADD CONSTRAINT users_agent_is_no_person CHECK (
        kind = 'person'
        OR (dex_subject IS NULL
            AND dex_connector IS NULL
            AND NOT local
            AND local_dex_user_id IS NULL
            AND NOT admin
            AND NOT auditor
            AND email = ''
            AND cardinality(idp_groups) = 0)
    );

-- Keys that read the audit, for programs such as a SIEM, and nothing else.
-- The token is shown once and only its secret's hash is here. Nothing deletes
-- a row, since records name its ID. The name isn't unique: a key is replaced
-- by another of the same name while the old one still works.
CREATE TABLE audit_keys (
    id            text PRIMARY KEY,
    name          text NOT NULL,
    secret_sha256 bytea NOT NULL CHECK (octet_length(secret_sha256) = 32),
    -- Users are disabled, never deleted.
    created_by    uuid NOT NULL REFERENCES users (id),
    created_at    timestamptz NOT NULL DEFAULT now(),
    expires_at    timestamptz NOT NULL,
    revoked_at    timestamptz
);

-- An audit key acts in a record, and is what it was made with. In one ALTER
-- TABLE, so that every partition's rows are read once for both. `tool_calls`
-- stays as it is: an audit key makes no call.
ALTER TABLE audit_events
    DROP CONSTRAINT audit_events_actor_kind_check,
    DROP CONSTRAINT audit_events_credential_kind_check,
    ADD CONSTRAINT audit_events_actor_kind_check
        CHECK (actor_kind IN ('person', 'agent', 'anonymous', 'system', 'audit_key')),
    ADD CONSTRAINT audit_events_credential_kind_check
        CHECK (credential_kind IN
            ('key', 'session', 'delegated', 'caller', 'mcp_token', 'audit_key'));
