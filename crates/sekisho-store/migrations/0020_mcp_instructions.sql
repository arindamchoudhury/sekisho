-- What a remote MCP server says in its `instructions` (D296, D297), kept for
-- the servers whose entries say `instructions: keep`: per person for a
-- server they signed in to, and with `user_id` null for one that needs no
-- sign-in. `text` is empty when the server said nothing usable: too long,
-- or with hidden characters (D302), or not read yet. The row is also what
-- makes a server's first read of the 10 minutes: `read_at`.
create table mcp_instructions (
    id uuid primary key default uuidv7(),
    user_id uuid references users (id) on delete cascade,
    entry_id uuid not null references catalog_entries (id) on delete cascade,
    url text not null,
    text text not null default '',
    read_at timestamptz not null default now(),
    unique nulls not distinct (user_id, entry_id, url)
);
create index mcp_instructions_entry on mcp_instructions (entry_id);

-- Whether the task a conversation holds is waiting for the person's next
-- message (`input-required`): only then does the next message continue the
-- task, else it starts a new one in the same context.
alter table agent_conversations add column task_awaiting boolean not null default false;
