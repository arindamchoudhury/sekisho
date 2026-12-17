-- Sekisho plan 5b: agents start read-only (D339, D340, D346).
--
-- What Sekisho's own probes saw of each MCP server's tools, and the tools
-- each agent is granted beyond the read-only default, one at a time.

-- One row per tool of a server that needs no sign-in, as the last successful
-- probe saw it. Never keyed by the server's URL or its name in an
-- environment: a tool once seen not read-only stays out of the default
-- whatever the server later says or wherever it moves.
CREATE TABLE mcp_tools (
    entry_id           uuid NOT NULL REFERENCES catalog_entries (id) ON DELETE CASCADE,
    -- The server's own name for it.
    tool               text NOT NULL CHECK (length(tool) BETWEEN 1 AND 256),
    -- SHA-256 of the canonical JSON of its name, description, input schema
    -- and annotations: the definition a grant is approved for.
    digest             bytea NOT NULL CHECK (length(digest) = 32),
    -- Read-only as the last probe saw it: readOnlyHint true and
    -- destructiveHint not true. Missing annotations are not read-only.
    read_only          boolean NOT NULL,
    -- The ratchet: seen not read-only at least once. Never cleared; a tool
    -- with this set is never in the default.
    ever_not_read_only boolean NOT NULL,
    -- The last probe listed it. A tool that vanished is kept and is
    -- reached by no one until a probe lists it again.
    present            boolean NOT NULL DEFAULT true,
    -- What it said it does, with control characters removed, shown to those
    -- who approve a grant. Not trusted for anything else.
    description        text NOT NULL DEFAULT '',
    first_seen_at      timestamptz NOT NULL,
    seen_at            timestamptz NOT NULL,
    PRIMARY KEY (entry_id, tool)
);

-- The probe that wrote an entry's rows: which URL they were read at (a
-- server that moved has no tools until it is probed again) and when. Also the
-- claim that lets one replica probe a server at a time.
CREATE TABLE mcp_tool_probes (
    entry_id   uuid PRIMARY KEY REFERENCES catalog_entries (id) ON DELETE CASCADE,
    -- Where the rows of mcp_tools were read; NULL until a probe succeeded.
    url        text,
    -- The last time a replica claimed the probe, successful or not.
    claimed_at timestamptz NOT NULL,
    -- The last time one succeeded.
    probed_at  timestamptz,
    -- Probes that failed since the last one that succeeded: a server that
    -- moved is asked again after a minute, then two, doubling up to the
    -- usual interval.
    failures   integer NOT NULL DEFAULT 0
);

-- A tool of an MCP server, or for an A2A agent the literal '*', granted to an
-- agent. Every grant needs the approval of the entry's owner or an admin, and
-- is tied to the definition approved: the tool's digest, or for an A2A agent
-- the digest of its applied revision. A later definition stops it working
-- until it is approved again.
CREATE TABLE agent_tool_grants (
    agent_id        uuid NOT NULL REFERENCES agents (id) ON DELETE CASCADE,
    entry_id        uuid NOT NULL REFERENCES catalog_entries (id) ON DELETE CASCADE,
    tool            text NOT NULL
                    CHECK (tool = '*' OR tool ~ '^[A-Za-z0-9_.-]{1,128}$'),
    requested_by    uuid NOT NULL REFERENCES users (id),
    requested_at    timestamptz NOT NULL DEFAULT now(),
    approved_by     uuid REFERENCES users (id),
    approved_at     timestamptz,
    approved_digest bytea CHECK (approved_digest IS NULL OR length(approved_digest) = 32),
    state           text NOT NULL CHECK (state IN ('requested', 'approved', 'refused')),
    PRIMARY KEY (agent_id, entry_id, tool),
    CHECK ((state = 'approved') = (approved_digest IS NOT NULL)),
    CHECK ((state = 'approved') = (approved_by IS NOT NULL))
);
CREATE INDEX agent_tool_grants_entry_id ON agent_tool_grants (entry_id);
