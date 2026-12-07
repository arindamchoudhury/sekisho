-- Sekisho plan 5: MCP clients sign in to Sekisho (D252-D254).

-- Clients that registered themselves (RFC 7591). All are public. One that
-- never got a session goes after 24 hours, one that did 30 days after its
-- last.
CREATE TABLE oauth_clients (
    id            text PRIMARY KEY,
    name          text NOT NULL,
    redirect_uris text[] NOT NULL CHECK (cardinality(redirect_uris) BETWEEN 1 AND 10),
    created_at    timestamptz NOT NULL,
    last_used_at  timestamptz
);

-- The one MCP endpoint a sign-in is for (RFC 8707); null for the CLI.
ALTER TABLE auth_requests ADD COLUMN resource text;
ALTER TABLE auth_codes ADD COLUMN resource text;
ALTER TABLE sessions ADD COLUMN resource text;

-- A signed-in person who has yet to approve a client, or has and is
-- connecting servers. Not yet approved while approved_at is null.
CREATE TABLE consents (
    id_sha256      bytea PRIMARY KEY CHECK (length(id_sha256) = 32),
    user_id        uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    client_id      text NOT NULL,
    client_name    text NOT NULL,
    redirect_uri   text NOT NULL,
    client_state   text,
    code_challenge text NOT NULL,
    resource       text NOT NULL,
    browser_sha256 bytea NOT NULL CHECK (length(browser_sha256) = 32),
    approved_at    timestamptz,
    expires_at     timestamptz NOT NULL
);
