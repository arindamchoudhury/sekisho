### Task 13: A2A routes

**Files:**
- Create: `crates/sekisho-a2a/src/{lib,rules,card}.rs`,
  `crates/sekisho-core/src/caller_token.rs`,
  `crates/sekisho-hooks/src/a2a.rs`,
  `crates/sekisho-gateway/src/render/a2a.rs`,
  `crates/sekisho-store/migrations/0018_a2a.sql`,
  `crates/sekisho-store/src/mcp/agents.rs`,
  `crates/sekisho-testkit/src/a2a_agent.rs`,
  `crates/sekisho-e2e/tests/a2a.rs`
- Modify: `crates/sekisho-hooks/src/{authz,cache,extproc}.rs`,
  `crates/sekisho-gateway/src/{snapshot.rs,render/mod.rs}`,
  `crates/sekisho-server/src/api/catalog_entries.rs`
- Test: `crates/sekisho-a2a/tests/{rules,card}.rs`, the hooks, render
  and API tests
- Docs: `docs/a2a-agents.md` (new), `docs/{README,api,gateway,catalogs}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_a2a::rules
  pub enum A2aVersion { V03, V10 }
  pub struct A2aCall { pub version: A2aVersion, pub method: String, pub streaming: bool }
  pub enum A2aRefusal { NotJson, Batch, DuplicateKey, MethodNotAllowed, PushNotifications, ListTasks }
  pub fn check(body: &[u8], caller_identity: bool) -> Result<A2aCall, A2aRefusal>;
  // sekisho_a2a::card
  pub fn served_card(pinned: &PinnedCard, route_url: &str, issuer: &str) -> Result<Value, NoInterface>;
  /// The interface both the route and Task 14's client use.
  pub fn interface(pinned: &PinnedCard, entry_url: &str) -> Result<Interface, NoInterface>;
  pub struct Interface { pub url: String, pub version: A2aVersion }

  // sekisho_core::caller_token: typ "sekisho-caller+jwt", signed with the session keys
  pub struct CallerClaims { iss, sub, aud, env, key: Option<String>, iat, exp, jti }

  // sekisho_hooks::a2a: the route and the tool both call this one function
  pub async fn admit(h: &HooksState, caller: &Caller, env: &EnvName, agent: &EntryName,
      body: &[u8]) -> Result<Admitted, A2aDenied>;
  pub struct Admitted { pub entry: EntryKey, pub caller_token: Option<String> }
  pub enum A2aDenied { NotFound, NoAccess, Refused(A2aRefusal), UnknownTask, Unavailable }
  /// D290: record the task and context IDs an agent's answer names, for
  /// this caller, before that answer reaches them.
  pub async fn remember_ids(h: &HooksState, caller: &Caller, env: &EnvName,
      entry: &EntryKey, ids: &TaskIds) -> Result<(), StoreError>;
  // sekisho_a2a::rules
  pub struct TaskIds { pub tasks: Vec<String>, pub contexts: Vec<String> }
  /// The IDs a request names: `params.id` (or `name`) of the task
  /// methods, and `params.message.taskId` / `contextId` of the sends.
  pub fn named_ids(call: &A2aCall, body: &Value) -> TaskIds;
  /// The IDs an answer names: a JSON result, or one SSE event.
  pub fn answer_ids(version: A2aVersion, value: &Value) -> TaskIds;
  ```

  `Caller` is Task 12's. `NoInterface` says why, for the entry's page.

- Migration 0018: `a2a_agent_credentials(entry_id primary key, header,
  value_ciphertext)`; `agent_conversations(id, user_id, entry_id,
  environment_id, context_id, task_id, created_at, expires_at)` for
  Task 14; and `a2a_ids(entry_id, environment_id, kind task|context,
  id_sha256, user_id, expires_at, primary key (entry_id, kind,
  id_sha256))` for D290, kept 30 days from last use and purged hourly.
  An ID first recorded for one person never moves to another.
- API, for admins (D267): `PUT` and `DELETE
  /api/v1/catalog/a2a-agents/{source}/{name}/credential` with
  `{"header", "value"}`. The value is never returned. The header can't
  be `host`, `cookie`, a hop-by-hop header or `x-sekisho-*`.

Rules:
- **One interface (D265):** JSON-RPC, v1.0 before v0.3. Its URL must have
  the same origin as the entry's `url`, because a card is the agent's
  word and must not be able to send a credential elsewhere. An agent
  without one, or at one of Sekisho's own addresses, gets neither route
  nor tool, and its entry says why.
- **Requests.** `extAuthz` gets the body, up to the limit Task 2's row
  21 found (2 MiB if it can be set); a larger one gets 413 or a clean
  refusal, never a partial check, tested just under and just over it. Strict parsing
  refuses a repeated key at any depth, more than 64 levels, a batch, and
  anything that isn't an object. The methods allowed are:
  - v1.0: `SendMessage`, `SendStreamingMessage`, `GetTask`, `CancelTask`
    and `SubscribeToTask`;
  - v0.3: `message/send`, `message/stream`, `tasks/get`, `tasks/cancel`
    and `tasks/resubscribe`;
  - `ListTasks` and `tasks/list` only with `caller_identity` (D247).

  Everything else is refused, including the push and extended-card
  methods. For the send methods, any key under `params.configuration` is
  refused if, in lower case and without `_`, it contains
  `pushnotification` (D248). Other parts of the message can hold any
  keys. A refusal is 403 JSON with `error: "a2a_refused"` and a `reason`.
  A method of the other version than the interface's (a v0.3 method on a
  v1.0 interface, or the reverse) is refused too.
- **Task and context IDs belong to the person (D290),** for every agent.
  `admit` refuses a request whose `named_ids` include a task or context
  ID recorded for someone else, or a task ID never recorded at all, for
  this entry and environment. The caller gets the A2A error for an
  unknown task (`-32001` `TaskNotFound`, with the request's id), and the
  agent receives nothing. A new message with no `taskId` and a
  `contextId` nobody holds is allowed, and its context becomes the
  caller's. **Answers are read** by the route's `ext_proc`: a JSON answer
  in full, and each SSE event as it passes; `answer_ids` are recorded
  through `remember_ids` before that answer or event is released, so a
  `GetTask` can never race it. Task 14's client calls `remember_ids` the
  same way. A recording that fails ends the answer with an error rather
  than releasing an ID nobody owns.
- **The route fails closed (D293):** `extAuthz` `deny`, no `cache`, and
  `extProc` `failClosed`, whatever the fail-open settings say.
- **The route** is POST only, at exactly `/env/<env>/a2a/<agent>`. Its
  authorization rule also needs `has(extauthz.person)`. It removes the
  credential headers, rewrites the path to the interface's, adds the
  admin's credential, and adds `x-sekisho-caller` only when
  `caller_identity` is on. It has `a2a: {}` and the `ext_proc` stream
  check. Agents are named as servers are (`names::targets`).
- **The card** is a static `directResponse` behind the same `extAuthz`,
  so reading one needs access. Only `name`, `description`, `version`,
  `provider`, `skills`, `defaultInputModes`, `defaultOutputModes`,
  `documentationUrl` and `iconUrl` are copied. Then come Sekisho's one
  interface, `capabilities` with only `streaming`, and Sekisho's own
  bearer security scheme. There are no signatures, extensions or
  per-skill security, and the pinned card's version decides the shape.
- **The caller token (D266)** lasts 120 s. Its `aud` is the entry's
  `url`. It holds the user ID and the environment, plus the key's ID for
  a key, but no email, name or groups. The signing key is cached for 30 s
  and never signs after it retires. Agents check it against Sekisho's
  JWKS and must check `typ` and `aud`.

- [ ] **Step 1:** Write the failing tests:
  - `rules`: every method on both versions, allowed or refused.
    **Push hidden** as `pushNotificationConfig`,
    `task_push_notification_config` or
    `TASKPUSHNOTIFICATIONCONFIG`, with `configuration` itself given
    twice, with the key written with `\u0070` escapes, and nested more
    deeply in `configuration`. The same words in a message's data part
    are allowed. Also 65 levels, invalid UTF-8, trailing data after the
    object, and an empty body; and a v0.3 method on a v1.0 interface and
    the reverse;
  - `named_ids` and `answer_ids` for each method and answer shape on both
    versions (a task, a message, a status-update and an artifact event);
  - **task IDs (D290, Review Focus 8):** Ben's `GetTask`, `CancelTask`
    and resubscribe with Ana's task ID, and his message continuing her
    `taskId` or `contextId`, each get `TaskNotFound` while the mock
    agent receives nothing; a task ID never recorded gets the same; Ana
    still can. The same with `caller_identity` on. Two first sends
    racing for one new `contextId` leave it with exactly one person;
  - `card`: golden files for v1.0 and v0.3; an interface on another
    origin, an agent at Sekisho's public or gateway URL, only REST and gRPC, and a skill with its own security. The
    served card never contains the agent's URL, security or signatures,
    except inside the plain-text fields copied above;
  - `caller_token`: the exact claims. Sekisho's `verify` and
    `verify_for_resource` refuse one, **even when the agent's URL equals
    an MCP resource URL**;
  - hooks: each refusal and its reason; an unknown agent, a quarantined
    one and another environment's all get the same 404; without a
    credential all answers are identical; `x-sekisho-caller` is there only
    with the opt-in; **an MCP endpoint's token is refused on the A2A
    route and its card (design 9.1)**, as is the CLI's;
  - render: route names are stable, every credential is removed, the
    card and route are rendered together or not at all, and with every
    `fail_open_*` option on they still fail closed;
  - the admin's credential is sealed, never returned, and its header
    rules hold.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Add mock agents for v1.0 and v0.3 that record headers,
  keep tasks and can drop a stream. Add e2e tests for a call and a stream
  on each version; what headers the agent got with and without the
  opt-in, and that its token verifies against the JWKS; every refusal,
  with the mock receiving nothing; a stream cut within 2 s of a
  revocation; a quarantined agent's card and route gone within 5 s; a
  served card that still works when the agent is down; and Ben using
  Ana's task ID from a stream's first event, through the gateway, with
  the mock receiving nothing. Run `a2a` once and expect PASS. Run the
  workspace tests.
- [ ] **Step 4: Docs.** The route and card, the methods and why others
  are refused, push, `caller_identity` (what the agent learns, and how to
  check the token, with a worked example), agent credentials, and that
  task and context IDs work only for the person who started them.
  Correct the pages that say agents can't be called yet.
- [ ] **Step 5:** Ask, then commit:
  `feat(a2a): governed agent routes, reviewed cards and caller tokens`

