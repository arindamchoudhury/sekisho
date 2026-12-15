-- Sekisho plan 5b: agents (D334, D335).
--
-- An agent is a service account: a users row of kind 'agent' plus an agents
-- row. Keys, groups, budgets, spend and the hooks' payer work on the users
-- row unchanged. What an agent must never be is checked here as far as one
-- table can: it has no Dex identity, is not a local account, is not an admin
-- and has no email. The rest (owning an environment, a catalog entry or a
-- source; holding access to an agent; being a new owner) spans tables and is
-- refused by the store.

ALTER TABLE users
    ADD COLUMN kind text NOT NULL DEFAULT 'person'
    CONSTRAINT users_kind_check CHECK (kind IN ('person', 'agent'));

ALTER TABLE users
    ADD CONSTRAINT users_agent_is_no_person CHECK (
        kind = 'person'
        OR (dex_subject IS NULL
            AND dex_connector IS NULL
            AND NOT local
            AND local_dex_user_id IS NULL
            AND NOT admin
            AND email = ''
            AND cardinality(idp_groups) = 0)
    );

-- An agent's name, description and A2A address. id is the users row's.
CREATE TABLE agents (
    id          uuid PRIMARY KEY REFERENCES users (id),
    name        text NOT NULL UNIQUE
                CHECK (name ~ '^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$'),
    description text NOT NULL DEFAULT '',
    -- The A2A catalog entry that is the agent's address, when it has one.
    -- One entry belongs to one agent.
    entry_id    uuid UNIQUE REFERENCES catalog_entries (id),
    -- Users are disabled, never deleted.
    created_by  uuid NOT NULL REFERENCES users (id),
    created_at  timestamptz NOT NULL DEFAULT now()
);

-- Who may Run, Call and Manage an agent: a person, or a group by name (a
-- Sekisho group, or <connector>/<group> for an identity provider's).
CREATE TABLE agent_access (
    id         uuid PRIMARY KEY DEFAULT uuidv7(),
    agent_id   uuid NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    level      text NOT NULL CHECK (level IN ('run', 'call', 'manage')),
    user_id    uuid REFERENCES users (id),
    group_name text CHECK (group_name <> ''),
    granted_by uuid NOT NULL REFERENCES users (id),
    granted_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((user_id IS NULL) <> (group_name IS NULL))
);
CREATE UNIQUE INDEX agent_access_user
    ON agent_access (agent_id, level, user_id) WHERE user_id IS NOT NULL;
CREATE UNIQUE INDEX agent_access_group
    ON agent_access (agent_id, level, group_name) WHERE group_name IS NOT NULL;
CREATE INDEX agent_access_user_id ON agent_access (user_id) WHERE user_id IS NOT NULL;
