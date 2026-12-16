-- Sekisho plan 5b: keys narrower than their environment (D337, D338).
--
-- A key may list the models, MCP servers and A2A agents it reaches, and the
-- tools of a server. NULL is no limit; an empty list is nothing, never "all".
-- Fixed when the key is made: a rotation copies them.
ALTER TABLE env_keys ADD COLUMN models text[];

-- MCP server and A2A agent catalog entries, by ID, never by the name they
-- have in an environment: a removed entry matches nothing, and another entry
-- later given its name doesn't inherit the limit.
ALTER TABLE env_keys ADD COLUMN entries uuid[];

-- The entries whose tools the key limits. NULL: no entry's tools are
-- limited. An entry listed here with no row in env_key_tools reaches no
-- tools.
ALTER TABLE env_keys ADD COLUMN tools_limited uuid[];

-- The server's own tool names, never the prefixed names the endpoint shows.
-- Names are kept to the MCP specification's safe set, which holds neither `,`
-- nor `/`: they are written between those in a header.
CREATE TABLE env_key_tools (
    key_id   text NOT NULL REFERENCES env_keys (id) ON DELETE CASCADE,
    entry_id uuid NOT NULL,
    tool     text NOT NULL CHECK (tool ~ '^[A-Za-z0-9_.-]{1,128}$'),
    PRIMARY KEY (key_id, entry_id, tool)
);
