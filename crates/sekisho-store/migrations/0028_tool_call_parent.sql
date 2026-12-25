-- Sekisho plan 6, Task 7: what a record of an MCP or agent call points at
-- (D365, D373).

-- An agent call made for an MCP tool call (an agent used as a tool) names
-- that call's request ID here and keeps an ID of its own in `request_id`.
-- NULL for every other call, those made for `tasks/get` and `tasks/cancel`
-- included.
ALTER TABLE tool_calls ADD COLUMN parent_request_id text;
CREATE INDEX tool_calls_parent ON tool_calls (parent_request_id)
    WHERE parent_request_id IS NOT NULL;

-- A grant had no ID, only its agent, entry and tool, so `tool_calls.grant_id`
-- had nothing to name. The default keeps a replica that doesn't know the
-- column writing grants during an upgrade. A tool asked for again keeps its
-- grant's ID; `definition_sha256` says which definition was approved.
ALTER TABLE agent_tool_grants ADD COLUMN id uuid NOT NULL DEFAULT uuidv7();
CREATE UNIQUE INDEX agent_tool_grants_id ON agent_tool_grants (id);
