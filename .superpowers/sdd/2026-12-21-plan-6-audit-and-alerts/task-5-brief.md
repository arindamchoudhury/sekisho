### Task 5: Every refusal recorded (M3; D354, D359)

**Left by Task 4:** agentgateway's access log writes each request's path
and query (`http.path`), so a key sent as `?key=sek_...` is logged in full
although Sekisho refuses it. That exists today and breaks D357's rule that
no token is written to a log line. As a step of this task, render
`frontendPolicies.accessLog` to drop or replace `http.path` (a field named
in `add` replaces the built-in one, `telemetry/log.rs`; check whether
`request.path` at log time is the original or the rewritten path), with an
e2e check that the gateway's log holds no key.

**Files:**
- Modify: `crates/sekisho-hooks/src/{authz,a2a,mcp_guard,credential}.rs`
  (the `debug!` at `authz.rs:194` and every other refusal path,
  `key_limits.refused` at `authz.rs:510, 521`, the budget check failure at
  `authz.rs:798`), `crates/sekisho-store/src/key_limits.rs` (its
  `key_limits.refused` lines), `crates/sekisho-auth/src/{tokens,exchange,device}.rs`
  (refused refresh, code reuse, refused exchange including
  `delegation_refused`), `crates/sekisho-server/src/api/mod.rs` (the
  caller extractor: a presented credential refused with 401, and every
  403), `crates/sekisho-mcp/src/refusals.rs` (`warn_beyond`: a step-up
  beyond a scope cap, D179)
- Test: `crates/sekisho-hooks/tests/refusals.rs` (new),
  `crates/sekisho-auth/tests/oauth.rs`,
  `crates/sekisho-server/tests/api_refusals.rs` (new), e2e
  `crates/sekisho-e2e/tests/audit.rs` (new)
- Docs: `docs/audit.md` (new: what is recorded and why, the event and
  reason lists, collapsing; linked from `docs/README.md`), `docs/gateway.md`
  (refusals are recorded)

**Interfaces:**
- Consumes: `AuditWriter::submit`, `RequestContext`.
- Produces: `fn refusal(event: &'static str, reason: &'static str, ctx:
  &RequestContext, credential: Option<Credential>, actor: Actor,
  environment: Option<EnvRef>, now) -> AuditEvent` in
  `sekisho_hooks::authz`. Events: `auth.refused` (a credential that
  didn't authenticate: unknown, revoked, expired or suspended key;
  invalid, expired or ended token; a respelled key, D332),
  `access.refused` (an authenticated caller refused: `wrong_environment`,
  `no_access`, `model_not_allowed`, `key_limits`, `budget_exhausted`,
  `server_quarantined`, `tool_not_granted`, `delegation_refused`, …),
  `token.refresh_refused` (`session_expired`, `session_ended`,
  `refresh_reused`, `idp_refused`), `token.exchange_refused`,
  `mcp.scope_beyond_cap`. Reasons are the `error.code` strings the
  answers already carry; each new one joins `REASONS`.
- A request with no credential at all is `auth.refused` `no_credential`,
  actor `anonymous`, collapsed by address and route. The claims of a token
  that failed verification are never recorded as an identity: only its
  `kid` in `details`, and the reason.

- [ ] **Step 1: Write the failing tests:** one per path above (hooks: a
  revoked key, an expired delegated token, `delegation_refused`,
  `wrong_environment`, a model outside a key's limits, a respelled key;
  auth: a reused refresh token, a refused exchange; API: a non-admin's
  403), each asserting the row's event, reason, credential ID and actor,
  and that **the presented secret appears nowhere in the row's text**.
  `a_refusal_storm_is_one_row_with_a_count` (1,000 refused requests in 2 s
  → one row, `count` 1,000). `refusals_keep_the_hook_fast`: the
  `hooks_add_under_5ms_median` loop with every request refused, run alone
  in WSL2.
- [ ] **Step 2: Run** them. Expected: FAIL (no rows).
- [ ] **Step 3: Implement.** Each refusal also logs at `info`, target
  `audit`: event, reason, request ID; never a token.
- [ ] **Step 4: Run** the tests and e2e `audit` once. PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(audit): record
  every refusal with its reason (M3, D359)`.

---

