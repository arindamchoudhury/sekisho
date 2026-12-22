-- Sekisho plan 6: the audit store (D351, D357, D358, D359).
--
-- Two tables, each partitioned by month on the time a thing happened:
--   audit_events  Security class (365 days): refusals, sign-in and account
--                 events, admin changes, the log of the log.
--   tool_calls    Usage class (90 days): MCP tool calls and agent calls.
-- `model_calls` and `spend_daily` follow in 0027.
--
-- No foreign keys, ever: a record names a person, an environment or a key
-- as it was, by copy, and outlives what it names (D357). Offboarding and
-- every delete elsewhere leave these tables alone.
--
-- Append-only (D358): a trigger refuses UPDATE and DELETE, and another
-- TRUNCATE. Retention drops whole monthly partitions (DETACH and DROP do not
-- fire these triggers), which is the only way a record leaves. A row-level
-- trigger on a partitioned table is cloned onto every partition, also those
-- attached later by `ensure_partitions`; a statement-level one (TRUNCATE) is
-- not, so `ensure_partitions` creates it on each partition too. There is no
-- default partition: a record for a month without one fails to insert, which
-- the writer counts as lost and reports rather than hiding it in a catch-all.
--
-- The monthly partitions themselves are made by the server (`serve` and
-- `migrate` call `ensure_partitions`: the current month and two ahead).

CREATE FUNCTION sekisho_audit_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'audit records are append-only';
END;
$$;

CREATE TABLE audit_events (
    id                uuid        NOT NULL DEFAULT uuidv7(),
    -- When it happened, UTC. Decides the partition.
    occurred_at       timestamptz NOT NULL,
    -- When this row was written. A row can be written late (the writer
    -- retries for 30 s), so a SIEM pulls by (recorded_at, id).
    recorded_at       timestamptz NOT NULL DEFAULT clock_timestamp(),
    schema_version    smallint    NOT NULL,
    -- A name from `sekisho_core::audit::EVENTS`, such as `access.refused`.
    event             text        NOT NULL CHECK (length(event) BETWEEN 1 AND 64),
    outcome           text        NOT NULL CHECK (outcome IN ('success', 'failure', 'unknown')),
    -- A code from `sekisho_core::audit::REASONS`.
    reason            text        CHECK (length(reason) <= 64),
    actor_kind        text        NOT NULL CHECK (actor_kind IN ('person', 'agent', 'anonymous', 'system')),
    actor_id          uuid,
    actor_name        text,
    -- The person in `act.sub`, or an agent key's creator.
    on_behalf_of_id   uuid,
    on_behalf_of_name text,
    credential_kind   text        CHECK (credential_kind IN ('key', 'session', 'delegated', 'caller', 'mcp_token')),
    -- A key's public id, a session's id or a token's jti: never a secret.
    credential_id     text,
    environment_id    uuid,
    environment_name  text,
    client_address    inet,
    user_agent        text        CHECK (length(user_agent) <= 256),
    -- The coding tool, as the hooks read it (D228).
    tool_name         text,
    tool_version      text,
    tool_session      text,
    request_id        text,
    trace_id          text,
    route             text,
    target_kind       text,
    target_id         text,
    target_name       text,
    -- The target's public view before and after an admin change.
    before            jsonb,
    after             jsonb,
    details           jsonb       NOT NULL DEFAULT '{}'::jsonb
                                  CHECK (pg_column_size(details) <= 8192),
    -- Identical refusals within 60 s on one replica are one row (D359).
    count             integer     NOT NULL DEFAULT 1 CHECK (count >= 1),
    first_seen        timestamptz NOT NULL,
    last_seen         timestamptz NOT NULL,
    PRIMARY KEY (occurred_at, id)
) PARTITION BY RANGE (occurred_at);

CREATE INDEX audit_events_actor ON audit_events (actor_id, occurred_at, id);
CREATE INDEX audit_events_on_behalf_of ON audit_events (on_behalf_of_id, occurred_at, id);
CREATE INDEX audit_events_environment ON audit_events (environment_id, occurred_at, id);
CREATE INDEX audit_events_credential ON audit_events (credential_id, occurred_at, id);
CREATE INDEX audit_events_request ON audit_events (request_id);
CREATE INDEX audit_events_recorded ON audit_events (recorded_at, id);

CREATE TRIGGER audit_events_append_only
    BEFORE UPDATE OR DELETE ON audit_events
    FOR EACH ROW EXECUTE FUNCTION sekisho_audit_append_only();
CREATE TRIGGER audit_events_no_truncate
    BEFORE TRUNCATE ON audit_events
    FOR EACH STATEMENT EXECUTE FUNCTION sekisho_audit_append_only();

-- One row per MCP tool call or agent call (plan 6, Task 7 writes them).
-- Column names follow `sekisho_core::semconv`: `mcp_method` and `mcp_tool`
-- are OpenTelemetry's `mcp.method.name` and `gen_ai.tool.name`; `tool_name`,
-- `tool_version` and `tool_session` are the coding tool, as in audit_events.
-- No client address (D357).
CREATE TABLE tool_calls (
    id                uuid        NOT NULL DEFAULT uuidv7(),
    occurred_at       timestamptz NOT NULL,
    recorded_at       timestamptz NOT NULL DEFAULT clock_timestamp(),
    schema_version    smallint    NOT NULL,
    kind              text        NOT NULL CHECK (kind IN ('mcp', 'agent')),
    request_id        text,
    actor_kind        text        NOT NULL CHECK (actor_kind IN ('person', 'agent', 'anonymous', 'system')),
    actor_id          uuid,
    actor_name        text,
    on_behalf_of_id   uuid,
    on_behalf_of_name text,
    credential_kind   text        CHECK (credential_kind IN ('key', 'session', 'delegated', 'caller', 'mcp_token')),
    credential_id     text,
    environment_id    uuid        NOT NULL,
    environment_name  text        NOT NULL,
    -- The catalog entry called: the server or the agent.
    target_kind       text,
    target_id         text,
    target_name       text,
    -- The MCP method (`tools/call`) or the A2A method (`message/send`).
    mcp_method        text,
    a2a_method        text,
    -- The MCP tool called.
    mcp_tool          text,
    -- What the client was told, and what the server said (D262, D365).
    client_status     smallint,
    upstream_status   smallint,
    jsonrpc_code      bigint,
    tool_error        boolean     NOT NULL DEFAULT false,
    outcome           text        NOT NULL CHECK (outcome IN ('success', 'failure', 'unknown')),
    error_type        text,
    duration_ms       integer,
    a2a_task_id       text,
    grant_id          uuid,
    definition_sha256 bytea       CHECK (length(definition_sha256) = 32),
    tool_name         text,
    tool_version      text,
    tool_session      text,
    user_agent        text        CHECK (length(user_agent) <= 256),
    trace_id          text,
    PRIMARY KEY (occurred_at, id)
) PARTITION BY RANGE (occurred_at);

CREATE INDEX tool_calls_actor ON tool_calls (actor_id, occurred_at, id);
CREATE INDEX tool_calls_on_behalf_of ON tool_calls (on_behalf_of_id, occurred_at, id);
CREATE INDEX tool_calls_environment ON tool_calls (environment_id, occurred_at, id);
CREATE INDEX tool_calls_credential ON tool_calls (credential_id, occurred_at, id);
CREATE INDEX tool_calls_request ON tool_calls (request_id);
CREATE INDEX tool_calls_recorded ON tool_calls (recorded_at, id);

CREATE TRIGGER tool_calls_append_only
    BEFORE UPDATE OR DELETE ON tool_calls
    FOR EACH ROW EXECUTE FUNCTION sekisho_audit_append_only();
CREATE TRIGGER tool_calls_no_truncate
    BEFORE TRUNCATE ON tool_calls
    FOR EACH STATEMENT EXECUTE FUNCTION sekisho_audit_append_only();
