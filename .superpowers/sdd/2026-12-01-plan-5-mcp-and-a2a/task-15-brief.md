### Task 15: Long agent calls as MCP tasks

Only if Task 2's row 13 passed. If it didn't, record that, skip to
Task 16 and say so in the docs. Plain calls already cover every tool.
**Risk 14 also needs Claude Code itself before the task path is built,**
as the design says: Step 0 checks it by hand against Task 2's mock.

**Files:**
- Create: `crates/sekisho-mcp/src/tasks.rs`
- Modify: `crates/sekisho-mcp/src/{tools,services}.rs`,
  `crates/sekisho-store/src/mcp/agents.rs`
- Test: `crates/sekisho-mcp/tests/tasks.rs`, `crates/sekisho-e2e/tests/a2a.rs`
- Docs: `docs/a2a-agents.md`

**Interfaces:**
- Produces: `tasks/get`, `tasks/update` (refused: there's no input to
  answer) and `tasks/cancel` for conversations. The MCP task ID is the
  conversation ID, so nothing new is stored.

Rules (D107, D268): a task is returned only to a client that declares
`io.modelcontextprotocol/tasks` **on that request**, and only when the
agent gave a task ID but no final answer within 10 s. `pollIntervalMs` is
5000, and `ttlMs` is the conversation's remaining life. `tasks/get` calls
`GetTask` and maps the result as a plain call would. Each task request
goes through `admit` again with its A2A body. `tasks/cancel` sends
`CancelTask`, since the person asked for that. An agent that needs input
ends the MCP task with a normal result that asks for it, as a plain call
does.

- [ ] **Step 0:** Before any code: with the e2e stack up, point Claude
  Code's terminal app (the version in `e2e/tools.Dockerfile`) at an
  endpoint whose servers are Sekisho's and the mock's `task` tool beside
  another target. Check that it declares the tasks extension, gets the
  task through agentgateway as `<target>+<id>`, polls it and shows the
  answer. If the user can't run it, or it fails, record why, skip to
  Task 16, and keep risk 14 in the docs' "not yet proven" list.
- [ ] **Step 1:** Write the failing tests: declared or not, per request;
  an answer before 10 s; an agent with no task ID; every A2A state, as
  an MCP status; cancel, and a failed cancel; Ben using Ana's ID (the
  same error as an unknown one); a lost access or a quarantine between
  polls; and the poll reaching another replica.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Add e2e tests through agentgateway, beside another
  server, for a finished task and a cancelled one. Then check it by hand
  in Claude Code's terminal app (tasks don't work with `claude -p`): a
  six-minute agent call goes to the background and its answer comes back.
  Record the Claude Code version. If the user can't do this check, keep
  it in the docs' "not yet proven" list.
- [ ] **Step 4: Docs.** When a call becomes a task, for which clients,
  and what was checked by hand.
- [ ] **Step 5:** Ask, then commit:
  `feat(mcp): long agent calls as MCP tasks for clients that support them`

