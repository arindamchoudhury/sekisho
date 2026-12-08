-- The OAuth scopes an environment narrows an MCP server to (D271).
ALTER TABLE environment_entries ADD COLUMN scopes text[];

-- Whether a key may use its owner's connected accounts. Set at creation only.
ALTER TABLE env_keys ADD COLUMN personal_connections boolean NOT NULL DEFAULT false;
