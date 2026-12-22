### Task 3: The audit store and its writer (D357, D358, D359)

**Files:**
- Create: `crates/sekisho-core/src/{audit,semconv,coding_tool}.rs`
  (`coding_tool` holds only the types here; Task 4 adds the logic),
  `crates/sekisho-store/migrations/0026_audit.sql`,
  `crates/sekisho-store/src/audit/{mod,partitions,writer}.rs`
- Modify: `crates/sekisho-core/src/lib.rs`, `crates/sekisho-store/src/lib.rs`,
  `crates/sekisho-server/src/app.rs` (start the writer; partitions at start
  and daily; `audit.started`), `crates/sekisho-hooks/src/lib.rs`
  (`HooksState` holds the writer)
- Test: `crates/sekisho-core/tests/audit.rs`, `crates/sekisho-store/tests/audit.rs`
- Docs: none; nothing can be read until Task 13.

**Interfaces:**
- Produces, in `sekisho_core::audit`: `enum Outcome { Success, Failure,
  Unknown }`; `enum ActorKind { Person, Agent, Anonymous, System }`;
  `struct Actor { kind, id: Option<Uuid>, name: Option<String>,
  on_behalf_of: Option<(Uuid, String)> }` (the person in `act.sub`, or an
  agent key's creator); `enum CredentialKind { Key, Session, Delegated,
  Caller, McpToken }`; `struct Credential { kind, id: String }` (a key's
  public `<id>`, a session ID or a `jti`; never a secret); `struct EnvRef
  { id: Uuid, name: String }`; `struct Target { kind: &'static str, id:
  Option<String>, name: Option<String> }`; `struct AuditEvent { name:
  &'static str, outcome, reason: Option<&'static str>, occurred_at, actor,
  credential: Option<Credential>, environment: Option<EnvRef>,
  client_address: Option<IpAddr>, user_agent: Option<String>, tool:
  Option<ToolInfo>, request_id: Option<String>, trace_id: Option<String>,
  route: Option<&'static str>, target: Option<Target>, before:
  Option<Value>, after: Option<Value>, details: Value }` with
  `AuditEvent::new(name, outcome, actor, now)` and `with_*` setters;
  `struct AuditContext { actor: Actor, client_address: Option<IpAddr>,
  user_agent: Option<String>, request_id: Option<String> }` (built only
  from a verified caller); `const EVENTS: &[&str]`, `const REASONS:
  &[&str]` (closed lists; a name or reason not in them is a test failure).
- Produces, in `sekisho_core::coding_tool`: `enum ToolName`, `struct
  ToolInfo { name, version: Option<String>, session: Option<String> }`
  (Task 4).
- Produces, in `sekisho_core::semconv`: `const SCHEMA_VERSION: u16 = 1`,
  `const SEMCONV: &str = "1.46.0"`, `const SEMCONV_GENAI: &str = "0.1.0"`,
  `fn field_name(column: &str) -> &'static str`: `client_address` →
  `client.address`, `user_agent` → `user_agent.original`, `tool_name`
  (coding tool) → `user_agent.name`, `tool_version` → `user_agent.version`
  (D229), `model` → `gen_ai.request.model`, `provider` →
  `gen_ai.provider.name`, `input_tokens` → `gen_ai.usage.input_tokens`,
  `output_tokens` → `gen_ai.usage.output_tokens`, `cache_read_tokens` →
  `gen_ai.usage.cache_read.input_tokens`, `cache_write_tokens` →
  `gen_ai.usage.cache_write.input_tokens`, `mcp_method` →
  `mcp.method.name`, `mcp_tool` → `gen_ai.tool.name`, `agent_id` →
  `gen_ai.agent.id`, `error_type` → `error.type`, `tool_session` →
  `gen_ai.conversation.id`, `trace_id` → `trace_id`; costs →
  `sekisho.cost.<part>_usd`; everything else `sekisho.<column>`. The only
  place names live; exports carry `schema_version`.
- Produces, in `sekisho_store::audit`: `async fn record(conn: &mut
  PgConnection, event: &AuditEvent) -> Result<Uuid>` (inside a caller's
  transaction); `Store::ensure_partitions(&self, now) -> Result<()>` (the
  current month and two ahead for every partitioned audit table, `create
  table if not exists … partition of …`, safe on several replicas);
  `AuditWriter::start(store: Store, capacity: usize) -> (AuditWriter,
  JoinHandle<()>)`; `submit(&self, AuditEvent)` (never blocks);
  `submit_call(&self, ToolCall)` (Task 7); `lost(&self) -> u64`;
  `flush(&self)` (async; tests and shutdown).
- Migration `0026_audit.sql`: `audit_events` (Security class) and
  `tool_calls` (Usage class, its columns as Task 7's `ToolCall`, created
  here), `PARTITION BY RANGE (occurred_at)`, primary key `(occurred_at,
  id)`, `id uuid DEFAULT uuidv7()`, `recorded_at timestamptz NOT NULL
  DEFAULT clock_timestamp()`, `schema_version smallint NOT NULL`, the
  columns of `AuditEvent` flattened (`actor_kind`, `actor_id`,
  `actor_name`, `on_behalf_of_id`, `on_behalf_of_name`,
  `credential_kind`, `credential_id`, `environment_id`,
  `environment_name`, `client_address inet`, `user_agent text CHECK
  (length(user_agent) <= 256)`, `tool_name`, `tool_version`,
  `tool_session`, `request_id`, `trace_id`, `route`, `target_kind`,
  `target_id`, `target_name`, `before jsonb`, `after jsonb`, `details jsonb
  CHECK (pg_column_size(details) <= 8192)`, `count integer NOT NULL
  DEFAULT 1`, `first_seen`, `last_seen`); **no foreign keys**; indexes
  `(actor_id, occurred_at, id)`, `(on_behalf_of_id, occurred_at, id)`,
  `(environment_id, occurred_at, id)`, `(credential_id, occurred_at,
  id)`, `(request_id)`, `(recorded_at, id)`; function
  `sekisho_audit_append_only()` raising `audit records are append-only`,
  attached `BEFORE UPDATE OR DELETE FOR EACH ROW` to both tables (so to
  every partition). No default partition.

- [ ] **Step 1: Write the failing tests.** Core:
  `every_event_and_reason_is_listed_once`,
  `field_names_are_otel_where_otel_has_one` (the mapping above). Store:
  `a_recorded_event_reads_back_whole`;
  `audit_rows_refuse_update_and_delete` (both error with the trigger's
  message, also on a partition directly);
  `month_edges_land_in_the_right_partition` (23:59:59.999999 on the 31st
  and 00:00 on the 1st, UTC); `ensure_partitions_is_idempotent_and_safe_
  at_once` (two concurrent calls); `the_writer_collapses_identical_
  refusals` (100 `access.refused` with the same reason, credential,
  address and route within 60 s → one row, `count` 100, `first_seen` and
  `last_seen` right; another address → a second row; a success is never
  collapsed); `the_writer_never_blocks_and_counts_losses` (database
  stopped: `submit` returns at once; after 30 s of failures a full queue
  drops and `lost()` counts; when the database is back an
  `audit.records_lost` event with the count is written);
  `a_record_in_a_rolled_back_transaction_is_gone`.
- [ ] **Step 2: Run** `cargo test -p sekisho-core -p sekisho-store --test
  audit` in WSL2. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The writer: a bounded `tokio::sync::mpsc`
  queue (10,000), batches of up to 500 in one multi-row insert, retries
  with backoff up to 30 s, then drops the batch and counts it. Collapsing
  is per replica, keyed `(name, reason, credential id, client address,
  route)`, flushed 60 s after `first_seen` or on `flush`. `serve` calls
  `ensure_partitions` before it listens (refusing to start, with the
  database's error, when the current month's partition can't be made) and
  every 24 h; starts the writer; records `audit.started` (version,
  replica ID); flushes within the existing SIGTERM drain.
- [ ] **Step 4: Run** the tests. Expected: PASS. `cargo fmt --check`,
  clippy.
- [ ] **Step 5:** Ask, then commit `feat(audit): append-only audit tables
  and a writer that never drops silently (D357, D358, D359)`.

---

