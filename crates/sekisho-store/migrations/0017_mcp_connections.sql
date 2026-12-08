-- People's connections to remote MCP servers (D260), what Sekisho knows
-- about each server's sign-in, and the links that start one (D259).
-- Tokens and client secrets are sealed with SecretBox.

create table mcp_server_sign_in (
    entry_id uuid not null references catalog_entries (id) on delete cascade,
    url text not null,
    mode text not null check (mode in ('unknown', 'none', 'oauth', 'unsupported')),
    metadata jsonb,
    checked_at timestamptz,
    next_check_at timestamptz,
    primary key (entry_id, url)
);

create table mcp_oauth_clients (
    id uuid primary key default uuidv7(),
    entry_id uuid not null references catalog_entries (id) on delete cascade,
    issuer text not null,
    kind text not null check (kind in ('admin', 'cimd', 'dynamic')),
    client_id text not null,
    secret_ciphertext bytea,
    replaced_at timestamptz
);
create unique index mcp_oauth_clients_current
    on mcp_oauth_clients (entry_id, issuer, kind) where replaced_at is null;

create table mcp_connections (
    id uuid primary key default uuidv7(),
    user_id uuid not null references users (id) on delete cascade,
    entry_id uuid not null references catalog_entries (id) on delete cascade,
    url text not null,
    -- Of the cap as JSON; null (uncapped) and empty differ.
    cap_sha256 bytea not null,
    cap text[],
    status text not null check (status in ('connected', 'needs_sign_in')),
    access_ciphertext bytea not null,
    refresh_ciphertext bytea,
    expires_at timestamptz,
    scopes text[] not null,
    wanted_scopes text[] not null default '{}',
    oauth_client_id uuid references mcp_oauth_clients (id) on delete cascade,
    issuer text,
    token_endpoint text,
    revocation_endpoint text,
    generation bigint not null,
    checked_at timestamptz,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now(),
    unique (user_id, entry_id, url, cap_sha256)
);

-- Tokens of deleted connections, still to be revoked at their server. Each
-- carries its client, which may be gone by then.
create table mcp_revocations (
    id uuid primary key default uuidv7(),
    client uuid not null,
    client_id text not null,
    secret_ciphertext bytea,
    issuer text not null,
    token_endpoint text not null,
    revocation_endpoint text not null,
    access_ciphertext bytea not null,
    refresh_ciphertext bytea
);

create table mcp_connect_links (
    token_sha256 bytea primary key,
    user_id uuid not null references users (id) on delete cascade,
    entry_id uuid not null references catalog_entries (id) on delete cascade,
    environment_id uuid not null references environments (id) on delete cascade,
    wanted_scopes text[] not null,
    expires_at timestamptz not null,
    used_at timestamptz
);

create table mcp_connect_flows (
    state_sha256 bytea primary key,
    link_sha256 bytea not null
        references mcp_connect_links (token_sha256) on delete cascade,
    browser_sha256 bytea not null,
    verifier_ciphertext bytea not null,
    issuer text not null,
    redirect_uri text not null,
    consent_sha256 bytea,
    -- The connection's generation when the flow started.
    generation bigint not null,
    expires_at timestamptz not null
);
