### Task 14: Sekisho's MCP server: agents and connecting

**Files:**
- Create: `crates/sekisho-a2a/src/client.rs`,
  `crates/sekisho-mcp/src/{tools,check}.rs`,
  `crates/sekisho-store/migrations/0019_mcp_instructions.sql`,
  `crates/sekisho-store/src/mcp/instructions.rs`
- Modify: `crates/sekisho-mcp/src/{services,lib}.rs`,
  `crates/sekisho-hooks/src/authz.rs`,
  `crates/sekisho-outbound/src/lib.rs` (`open`),
  `crates/sekisho-store/src/mcp/agents.rs`,
  `crates/sekisho-server/src/main.rs` (the shutdown grace)
- Test: `crates/sekisho-a2a/tests/client.rs`,
  `crates/sekisho-mcp/tests/tools.rs`,
  `crates/sekisho-hooks/tests/authz.rs`,
  `crates/sekisho-e2e/tests/{a2a,mcp}.rs`
- Docs: `docs/{a2a-agents,mcp,catalogs}.md`

**Interfaces:**
- Consumes: `a2a::admit` and `card::interface` from Task 13, and
  `connect_link` from Task 8.
- Produces: `POST /mcp/{env}` on the services listener. It is stateless
  and speaks both protocols. The only identity it accepts is a valid
  subject token for the same environment, in `x-sekisho-subject`.
- Tools, which clients see with the `sekisho_` prefix:
  - `ask_<agent>(message, conversation_id?)`, one per agent, named by
    its target name (`names::targets`, so already `<name>-<source>` on a
    clash; entry names hold only lowercase letters, digits and hyphens).
    Its description starts with "Agent: " and comes from the pinned
    card: the agent's description, then its skills, at most 2,000
    characters. Clients see `sekisho_ask_<agent>` and often prefix the
    server too (`mcp__sekisho-<env>__…`), which can pass a provider's
    64-character function-name limit; Task 17 records the longest name
    each tool accepts, and the docs say so;
  - `agent_result(conversation_id)`, when there is an agent;
  - `connect(server?)`, when a server needs a person's sign-in. Without
    an argument it lists those servers and their state. With one, it
    returns a link. A caller using a key gets neither, with or without
    `personal_connections`.
- The store: `conversation(id, user, entry, env)`, which answers only
  when all four match, plus `save_conversation`. They last 30 days from
  their last use.
- **Checking connections (D289): Sekisho checks a connection itself,**
  in `sekisho_mcp::check`:

  ```rust
  /// Called when Sekisho's server gets `initialize`, `server/discover`
  /// or `tools/list`; returns at once and checks in the background.
  pub fn check_connections(s: &McpState, caller: &Caller, env: &EnvName);
  ```

  Every session's start and tool list fans out to Sekisho's own target
  too, so it learns who is starting one. For each of the caller's
  `connected` connections in that environment (a key's owner's, with
  `personal_connections`), at most once per connection every 10 minutes
  across replicas (a `checked_at` column, set in the same update that
  claims the check), Sekisho asks the server `tools/list` itself, with
  `upstream_token` and the protocol the probe found, through
  `sekisho-outbound` with the source's `allow_private_network`. A 401
  sets `needs_sign_in` (as Task 12's refusal does, notifying
  `McpConnections`); a 403 `insufficient_scope` saves the wanted scopes
  within the cap; anything else, a timeout (10 s) included, changes
  nothing. Then `extAuthz` stops listing that server, the condition set
  changes, and the client's next request opens a new session in which
  the `connect` tool names the server with a link. The column is
  `mcp_connections.checked_at` (migration 0017).
- **Kept servers' instructions (D296, D297).** For a server whose entry
  says `instructions: keep`, the check also keeps the `instructions` of
  the answer that starts its own session (`initialize`, or
  `server/discover` on the new protocol), per person and server:
  `mcp_instructions(user, entry, url, text, read_at)`, migration 0019.
  A kept server without sign-in is read the same way with no token, at
  most once every 10 minutes per server, with `user` null. Text over
  4,096 characters (D302), or with hidden characters (`sekisho_catalog`'s check), is kept
  as none, with a warning. Disconnecting, an applied update that moves
  the URL or drops `keep`, and offboarding delete the rows. `extAuthz`,
  on an MCP request whose body's method is `initialize` or
  `server/discover`, reads the caller's rows for the kept servers in its
  `x-sekisho-mcp` set, writes each under a `[<target>]` heading in
  target order up to 4,096 characters in all, counted in UTF-16 code
  units with the headings (D302): a server whose text doesn't fit whole
  is left out and named in a last line, `[<target>] left out: over
  Sekisho's 4,096-character limit`, which the limit leaves room for, and
  answers it base64-encoded
  as `x-sekisho-instructions`, left out when empty. A person's first
  session after connecting has none until the check has run.

Rules (D105–D108, D268, D269):
- **The tool makes the route's checks.** It builds the A2A request, calls
  `admit` with those exact bytes, and sends them. The admin's credential
  and the caller token are added only for that agent. Each request goes
  through the address check; a private address needs the source's
  `allow_private_network`.
- **Reading answers:** text parts become text, and data parts become
  JSON text and `structuredContent`. Small files (up to 256 KiB) are
  embedded, and files given as `https` URLs become resource links. Any
  other URL is named in the text but not linked. Without a status
  message, the artifacts are the answer (ACH's #159). Chunks of one
  artifact (`append`) are joined by its ID, not returned as separate
  artifacts. The total is at
  most 1 MiB, and anything cut off is noted.
- `input-required` is a normal answer with the conversation ID.
  `failed`, `canceled`, `rejected` and `auth-required` are tool errors
  that give the agent's own words.
- **Conversations** use Sekisho's own ID, bound to the person, agent and
  environment. The agent's `contextId` and `taskId` are never shown. An
  ID that isn't the caller's gets the same error as an unknown one.
- **Progress** is sent when the agent reports any, and at least every
  20 s otherwise, which is inside Kilo CLI's and Pi's 60 s limit and
  D107's 30 s. None is sent when the client gave no progress token.
- **Long plain calls** stop waiting after 270 s, before Codex's limit of
  300 s. The result isn't an error: it says the agent is still working
  and to call `agent_result` with the conversation ID. That tool also
  waits up to 270 s. If no task ID has arrived by then, the call fails
  and says that its answer can't be fetched later. The message is never
  sent twice.
- **A dropped stream:** resubscribe once, then poll `GetTask`, waiting
  2 s and then up to 10 s between polls, still within 270 s. A failed
  poll is tried again, but "task not found" and other permanent errors
  end it at once. This works
  from any replica, because everything it needs is in the conversation.
- If the client cancels, Sekisho stops waiting but doesn't cancel the
  agent's task; the conversation ID still works. If the person loses
  access or the agent is quarantined, the call ends within 2 s. On
  shutdown, calls end as after 270 s.

- [ ] **Step 1:** Write the failing client tests, for both versions:
  messages, tasks, streams, artifacts only, one artifact sent in three
  chunks, every final state, a permanent polling error, no progress token, an error
  object, an answer for another id, over 1 MiB in one event, malformed
  SSE, and a server that never answers. A stream cut before the task ID,
  after it, and after the final state. The sent-message count is always
  exactly one.
- [ ] **Step 2:** Write the failing tool tests, with a fake clock:
  - the list for each kind of caller, with no agents, no servers and no
    `x-sekisho-subject` (401). A subject for another environment is 403;
  - `admit` gets exactly the bytes the agent receives, and its refusal
    reaches the model as a tool error. No request is made then;
  - progress at 20 s and 40 s; at 270 s the answer names `agent_result`,
    which then returns the finished answer on another replica;
  - Ben can't continue or fetch Ana's conversation, or use it with
    another agent or environment. All of these look like an unknown ID;
  - file URLs: `https` is linked; `http`, `file:`, `javascript:` and
    `data:` aren't;
  - a quarantine ends a running call, and a cancelled call sends no
    `CancelTask`;
  - hidden characters never reach a tool's description, because the card
    check already refuses them;
  - **checking connections (D289, Review Focus 7):** a connected server
    whose token the mock now refuses is marked `needs_sign_in` after a
    `tools/list` to Sekisho's server, and `connect` then names it; a
    second `tools/list` within 10 minutes, on another replica too, sends
    no check; a 403 `insufficient_scope` saves the scopes; a timeout and
    a 500 change nothing; a key without `personal_connections` causes no
    check; no check ever sends a token to a server at an address its
    source doesn't allow;
  - **kept instructions (D297, Review Focus 9):** after a check, a kept
    server's text is in `extAuthz`'s answer for `initialize` and
    `server/discover` only, and a dropped server's never is; a dropped
    server whose text holds `[github]` changes nothing the client gets;
    4,096 characters plus one, and a hidden character, keep none; two
    kept servers of 3,000 characters each give the first whole and name
    the second, never cutting text, and the answer is never over 4,096
    characters, counting a non-ASCII text in UTF-16 units; another
    person's rows are never used; disconnecting removes them.
- [ ] **Step 3:** Run both and expect FAIL. Implement and expect PASS.
- [ ] **Step 4:** Add e2e tests with an `rmcp` client on both protocols:
  ask, continue and fetch a result; the caller token at the agent with
  the opt-in, and never without it; the same refusals as the A2A route;
  and the `connect` tool, followed by the new server's tools; the mock
  revokes a connected token, and the next session's `connect` names the
  server; a kept server's marker in the next session's `instructions`,
  and never a dropped server's. Run `a2a` and `mcp` once and expect PASS.
- [ ] **Step 5: Docs.** The tools as the model sees them, long calls,
  conversations, what comes back from agents, what isn't cancelled, how
  Sekisho notices a connection that stopped working (and how often), and
  the tool-name length limit. Which servers' instructions reach the
  model, and when (D296, D297).
- [ ] **Step 6:** Ask, then commit:
  `feat(mcp): A2A agents and account connections as MCP tools`

**Also (D309):** Sekisho's MCP server refuses a request that carries no
subject token, with a test.

