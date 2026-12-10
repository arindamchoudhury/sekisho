-- A2A agents' routes: the credential an admin gives an agent (D267), who owns
-- each task and context ID (D290), and Sekisho's own conversations with
-- agents (Task 14).

-- One header, sealed with SecretBox, sent to the agent on every call. The
-- value is never returned.
create table a2a_agent_credentials (
    entry_id uuid primary key references catalog_entries (id) on delete cascade,
    header text not null,
    value_ciphertext bytea not null,
    updated_at timestamptz not null default now()
);

-- The person a task or context ID belongs to, for one agent. The first
-- person recorded keeps it: an ID never moves to another. Kept 30 days from
-- last use. Only the SHA-256 of an ID is kept, so a leaked table holds no ID
-- an agent would accept.
create table a2a_ids (
    entry_id uuid not null references catalog_entries (id) on delete cascade,
    -- The environment it was first recorded in, for people reading the table.
    environment_id uuid not null references environments (id) on delete cascade,
    kind text not null check (kind in ('task', 'context')),
    id_sha256 bytea not null,
    user_id uuid not null references users (id) on delete cascade,
    expires_at timestamptz not null,
    primary key (entry_id, kind, id_sha256)
);
create index a2a_ids_expires on a2a_ids (expires_at);
create index a2a_ids_user on a2a_ids (user_id);

-- A person's conversation with an agent through its MCP tool.
create table agent_conversations (
    id uuid primary key default uuidv7(),
    user_id uuid not null references users (id) on delete cascade,
    entry_id uuid not null references catalog_entries (id) on delete cascade,
    environment_id uuid not null references environments (id) on delete cascade,
    context_id text,
    task_id text,
    created_at timestamptz not null default now(),
    expires_at timestamptz not null
);
create index agent_conversations_user on agent_conversations (user_id, entry_id);
create index agent_conversations_expires on agent_conversations (expires_at);
