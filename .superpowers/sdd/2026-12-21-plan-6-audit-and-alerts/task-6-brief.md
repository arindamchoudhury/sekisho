### Task 6: Model calls: one row per request, which charges the budgets (D364)

**Left by Task 2:** "Task 2's default" means every new descriptor entry is
written `default(<expr>, "")` (`user_agent`, `session`, `tool_version`) and
`tool` as `default(extauthz.tool, "unknown")`, fed by the hook's `metadata`
mapping. `request.headers["x-sekisho-tool"]` can't be used: the existing
transformation removes it before descriptors are built. Without a default
the descriptor, and its charge, is silently dropped (D228).

**Left by Task 4:** the `user_agent` entry must not read
`request.headers["user-agent"]`: a client that sends two `User-Agent`
lines makes it a list, which `default` keeps, the descriptor is dropped
and the request isn't charged. Read the hook's cleaned value through
`extauthz.*` (as `tool_version` and `session` do), or at least
`default(request.headers.join()["user-agent"], "")`, and test that a
request with two `User-Agent` lines is charged.

**Left by Task 3:** add `model_calls` to `PARTITIONED` in
`crates/sekisho-store/src/audit/mod.rs` (the list `ensure_partitions` and
`ensure_partition_for` walk), and use `record_*`-style client-side ids
(`now_v7`, `on conflict (occurred_at, id) do nothing`) as Task 3's writer
does, so a retry can't double a charge row. Cost columns are named
`cost_<part>`, exported as `sekisho.cost.<part>_usd`.

**Files:**
- Create: `crates/sekisho-store/migrations/0027_model_calls.sql`,
  `crates/sekisho-store/src/model_calls.rs`
- Modify: `crates/sekisho-hooks/src/ratelimit.rs` (`charge_unreported`,
  `report`, `estimate`, `charge_budgets` write through
  `record_model_call`; the "spend not recorded" and "no price" warnings
  become the row's `priced_by` and `estimated`),
  `crates/sekisho-store/src/budgets.rs` (`charge` becomes a helper inside
  the transaction and reports crossings), `crates/sekisho-hooks/src/cache.rs`
  (an environment's labels, if not cached yet),
  `crates/sekisho-gateway/src/render/mod.rs` (descriptor entries `tool`,
  `tool_version`, `session`, `user_agent`, each with Task 2's default)
- Test: `crates/sekisho-store/tests/model_calls.rs`,
  `crates/sekisho-hooks/tests/ratelimit.rs`, e2e `spend`
- Docs: `docs/budgets-and-spend.md` (a request is charged once even when
  its report is repeated; what is kept per call; "no figure", never 0, for
  providers without cache counts), `docs/audit.md` (model calls)

**Interfaces:**
- Produces, in `sekisho_store::model_calls`: `struct ModelCall {
  request_id: String, occurred_at, actor: Actor, key_id: Option<String>,
  environment: EnvRef, labels: Value, provider: String, model: String,
  tokens: Tokens, spend: PartSpend, total: MicroUsd, priced_by: PricedBy,
  estimated: bool, status: Option<u16>, tool: ToolInfo, user_agent:
  Option<String>, trace_id: Option<String> }`; `struct Tokens { input:
  u64, output: u64, cache_read: Option<u64>, cache_write: Option<u64> }`
  (input without cache tokens, as `pricing.rs` already counts it); `struct
  PartSpend` with the same four parts in `MicroUsd`; `enum PricedBy {
  Admin, Catalog, Unpriced }`; `Store::record_model_call(&self, call:
  &ModelCall, budgets: &[Uuid], now) -> Result<Charged>`; `struct Charged
  { new: bool, crossings: Vec<Crossing> }`; `struct Crossing { budget:
  Uuid, window_start, threshold_percent: u8, before: MicroUsd, after:
  MicroUsd, limit: MicroUsd }` (Task 15 turns them into alerts in the
  same transaction).
- Migration `0027_model_calls.sql`: `model_call_ids (request_id text
  PRIMARY KEY, occurred_at timestamptz NOT NULL)`, the uniqueness a
  partitioned table can't hold alone; `model_calls` (Usage class,
  partitioned by month, primary key `(occurred_at, id)`, the struct's
  columns flattened, `user_agent` ≤ 256, no client address (D357), no
  foreign keys, the append-only trigger, indexes `(actor_id, occurred_at,
  id)`, `(on_behalf_of_id, …)`, `(environment_id, …)`, `(key_id, …)`,
  `(model, …)`, `(tool_name, …)`, `(request_id)`, `(recorded_at, id)`);
  `spend_daily` (Spend class: `day date`, payer, environment, key, model,
  tool name, `labels_sha256`, `labels`, `calls`, the four counts and
  spends, `total`; primary key on the first seven; not partitioned,
  upserted, so not append-only).
- `occurred_at` is the request's start as `record_start` saw it, else the
  charge's time.

- [ ] **Step 1: Write the failing tests:**
  `a_repeated_charge_changes_nothing` (the same request ID twice → one
  row, each budget charged once, `spend_daily.calls` 1, `new` false the
  second time); `an_estimate_then_a_late_report_is_one_charge` (plan 1c's
  rule, now held by the database across replicas);
  `cache_counts_are_null_when_the_provider_gives_none`;
  `labels_are_kept_as_they_were` (relabel the environment after the call);
  `crossings_are_reported_once` (79 % → 81 % reports 80; 81 % → 82 %
  reports none); `an_agent_key_call_names_the_agent_and_its_creator`;
  `a_delegated_call_names_the_person`.
- [ ] **Step 2: Run** them. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** One transaction: insert into `model_call_ids`
  `ON CONFLICT DO NOTHING`; no row → return `new: false`; else insert the
  call, upsert `spend_daily`, charge each budget (the existing upsert) and
  collect crossings of 50, 80 and 100 % (Task 15 makes thresholds
  settable). `ratelimit.rs`'s retries stay; they are now safe.
- [ ] **Step 4: Run** the tests, `cargo test -p sekisho-hooks`, e2e
  `spend` once. PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(spend): one
  model-call record per request, charged once (D364)`.

---

