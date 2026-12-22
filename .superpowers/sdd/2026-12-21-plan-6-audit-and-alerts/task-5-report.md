# Plan 6, Task 5 report: every refusal recorded, with its reason

Model ID: `claude-sonnet-5-6`. BASE `25dcff0`. Nothing is committed or staged.
Status: DONE_WITH_CONCERNS.

## What was built

- The record of a refusal is made in `sekisho_hooks::authz::refusal` and sent
  with `AuditWriter::refused` (an `info` line, target `audit`, with event,
  reason and request ID where there is one, then `submit`, which never waits).
- `extAuthz` (`authz.rs`), the `ext_proc` guard (`extproc.rs`,
  `mcp_guard.rs`), the sign-in token routes (new `sekisho-auth/src/refusals.rs`,
  `tokens.rs`, `device.rs`, `exchange.rs`), the admin API (`sekisho-server`
  `auth.rs`, `api/mod.rs`) and the MCP scope cap (`sekisho-mcp` `refusals.rs`).
- The access log fix (left by Task 4): the rendered config sets
  `frontendPolicies.accessLog.add."http.path"` to
  `default(metadata.sekisho_path, request.path)`; the model and A2A call routes,
  which rewrite the path, keep the client's path in `sekisho_path`.
- New `REASONS`: `not_found`, `forbidden`, `invalid_client`,
  `unauthorized_client`.
- `ext_proc` refusals on the model route carry the request ID once the guard has
  given one (a cut stream). Refusals as a stream opens, `extAuthz` refusals and
  MCP/A2A refusals have none, and none is invented.

## Refusal paths and their tests

| Path | Event, reason | Test |
|---|---|---|
| extAuthz, revoked key | auth.refused revoked | hooks `refusals::a_revoked_key_is_recorded` |
| unknown or wrong-secret key | auth.refused unknown_key | `an_unknown_key_names_no_one` |
| no credential | auth.refused no_credential | `no_credential_is_anonymous` |
| not a bearer / not a token | auth.refused malformed_credential | `a_malformed_credential_is_recorded` |
| expired delegated token; hostile `kid` | auth.refused token_expired / invalid_token | `an_expired_delegated_token_names_only_its_key`, `a_hostile_kid_is_bounded_and_the_row_survives` |
| delegated token refused | access.refused delegation_refused | `a_delegation_refused_names_the_agent_and_who_acts` |
| other environment's key; unknown environment | access.refused wrong_environment | `a_key_on_another_environment_is_recorded`, `an_environment_that_is_none_is_not_recorded` |
| model outside limits; not listed | access.refused model_not_allowed / model_not_found | `a_model_outside_the_keys_limits_is_recorded`, `a_model_that_is_not_listed_is_not_recorded_by_name` |
| no access; ended session | access.refused no_access; auth.refused session_ended | `a_session_without_access_is_recorded`, `an_ended_session_names_its_person` |
| budget used up | access.refused budget_exhausted | `a_used_up_budget_is_recorded_by_name` |
| MCP route | as above, route mcp | `an_mcp_route_refusal_is_recorded` |
| storm; allowed requests | one row with count; nothing | `a_refusal_storm_is_one_row_with_a_count`, `an_allowed_request_records_nothing` |
| A2A route refusals | respelled_key, method_not_allowed, not_found | hooks `a2a::a_refused_call_is_recorded` |
| stream cut; refused as it opens | auth.refused revoked (with request ID) / unknown_key | hooks `extproc::a_cut_stream_and_a_refused_one_are_recorded` |
| MCP session used by someone else | access.refused wrong_person | hooks `mcp_guard::anyone_else_using_a_session_id_gets_not_found` |
| refresh token reused, then ended | token.refresh_refused | auth `oauth::a_reused_refresh_token_is_recorded` |
| authorisation code used twice | auth.refused invalid_grant | auth `oauth::a_code_used_twice_is_recorded` |
| unknown client; bad device code | auth.refused invalid_client / invalid_grant | auth `oauth::an_unknown_client_and_a_bad_device_code_are_recorded` |
| exchange refused; delegation refused | token.exchange_refused no_access / delegation_refused | auth `oauth::a_refused_exchange_is_recorded`, `exchange_agent::a_refused_delegation_is_recorded` |
| API: not admin, handler 403, presented 401, gateway token | access.refused not_admin / forbidden; auth.refused | server `api_refusals` (3 tests) |
| API: write refused for a key's limits | access.refused key_limits | server `api::refusal_tests` (the mark on the response) and the code asserted in store `key_limits`; no test reads the row |
| scope beyond the cap | mcp.scope_beyond_cap | mcp `refusals::a_scope_beyond_the_cap_is_recorded` |
| access log holds no `?key=` | | gateway `render`, `render_a2a`; e2e `audit::a_key_in_the_query_is_not_logged` |

**Recorded but without a test of their own** (same code path as a tested
neighbour): `limits_too_large`, `agent_tools_too_many`, `unavailable` (budget or
store check failure), `bad_origin`, `unauthorized_client`,
device `expired` and `user_disabled`, code redemption `invalid_target`,
`no_access` and `user_disabled`, the refresh reasons other than reuse and ended,
and the A2A reasons `not_json`, `batch`, `duplicate_key`, `push_notifications`,
`list_tasks`, `too_large`. The brief asks for an assertion per path; this is
short of that.

## TDD evidence

RED, before the implementation (WSL2):

- `test -p sekisho-hooks --test refusals --no-fail-fast`: 1 passed
  (`an_allowed_request_records_nothing`), 16 failed (`left: 0 right: 1` rows).
- `test -p sekisho-hooks --test refusals --test a2a a_refused`:
  `a_refused_call_is_recorded` FAILED.
- `test -p sekisho-gateway --test render --test render_a2a access_log`: both new
  tests FAILED.
- `test -p sekisho-auth -p sekisho-server --no-run`: compile errors (no
  `with_audit`, `AuthState.audit` or sixth `AppState::new` argument).

Written after their code, so no RED: the `ext_proc` request-ID test, the
`wrong_person` assertion, the code-reuse, unknown-client and delegation tests,
the `key_limits` code assertions and the server unit test.

GREEN: see below.

## Checks (all in WSL2)

| Check | Result |
|---|---|
| `cargo test --workspace --no-fail-fast` | 1709 passed, 0 failed, 254 ignored |
| tests added after that run (auth `oauth` 31, `exchange_agent` 10; store `key_limits` 18; server lib 26, `api_refusals` 3) | pass |
| `cargo fmt --all --check` | ok |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| the server with `--features e2e` | clean |
| `validate.sh` on the golden config, schema read from tag `v1.8.1` | VALID |
| e2e `audit`, first fresh stack | 0 of 2: two wrong expectations in the new test (below) |
| e2e `audit`, second fresh stack | 2 of 2 |
| e2e `refusals_keep_the_hook_fast`, alone | pass: median bare 1.0399 ms, refused 1.0397 ms |
| e2e `a2a`, third fresh stack (its route's rendering changed) | 18 of 18 |

The stacks were brought down with `down -v`.

The two first-run failures were the test's, not the product's:

- A request let in by `extAuthz` just before the revocation reached the cache
  was cut by the guard, so there were two rows for the revoked key, one without
  a client address; the test expected an address on every row, and filtered by
  credential alone (which also matched the warm-up's `model_not_found`).
- agentgateway's own authorization rule refuses any query but `?beta=true` and
  `?alt=sse`, so a model request with `?key=` is 403, never 200.

## Where else the query string reaches the gateway's logs

Read at tag `v1.8.1` (nothing run or checked out):

- The access log's `http.path` is the client's path **and query**
  (`telemetry/log.rs`, `proxy/httpproxy.rs`); a field named in `add` replaces
  the built-in one. Fixed.
- Error lines don't carry the query (the e2e test finds the secret in no line
  of the gateway's log, the 403 `error` line included).
- At DEBUG the client logs `uri.path()` only. **At TRACE the whole request is
  logged**, query included: not covered by this fix.
- Trace spans add `url.query` only when tracing is configured. Sekisho
  configures none today; **the tracing task (Task 16) must handle it.**
- Sekisho's own hooks log `uri.path()` only.

## Files

- New: `crates/sekisho-auth/src/refusals.rs`,
  `crates/sekisho-e2e/tests/audit.rs`, `crates/sekisho-hooks/tests/refusals.rs`,
  `crates/sekisho-server/tests/api_refusals.rs`,
  `crates/sekisho-testkit/src/audit.rs`, `docs/audit.md`.
- Changed: `sekisho-auth` (`lib`, `tokens`, `device`, `exchange`, tests),
  `sekisho-hooks` (`authz`, `extproc`, `mcp_guard`, `credential`, `cache`,
  tests), `sekisho-gateway` (`render/mod.rs`, `render/a2a.rs`, golden, tests),
  `sekisho-server` (`app`, `auth`, `api/mod.rs`, `main`, test helper),
  `sekisho-mcp` (`lib`, `refusals`, test), `sekisho-store` (`audit/writer`,
  `error`, `key_limits`, `environments`, `catalog/entries`, `keys`, `users`,
  `sessions`, `oauth_state`, tests), `sekisho-core` (`audit`, `session_token`),
  `sekisho-testkit` (`lib`), `sekisho-cli` (test helper).

## Docs

New `docs/audit.md`, linked from `docs/README.md`. Updated `docs/README.md`
(what is proven), `README.md`, `gateway.md`, `agents.md`,
`environments-and-keys.md`, `a2a-agents.md`, `mcp.md`,
`people-and-sign-in.md`. They say there is no way to read the records yet.

## Self-review

- No record field holds a token or secret. A token that didn't verify gives
  only its `kid`, printable ASCII and cut to 128 characters. A key ID Sekisho
  never issued is not kept.
- An allowed request does no new work. A refused one on the sign-in and admin
  routes may read the person's name from the database before answering; if that
  fails the record is anonymous and the answer is unchanged.

## What a client can vary, and filling the queue

The collapse key is (event, reason, credential ID, address, route).

- Unknown key IDs, `kid`, model, environment and agent names are not in the key,
  so varying them makes no new rows. An unauthenticated client can vary only its
  source address (and `X-Forwarded-For` behind a trusted range that also holds
  clients, D277).
- Someone who can sign in can mint new sessions or delegated `jti`s, each a new
  group.
- With the database away, a flood of distinct groups fills the queue; records
  are then dropped, counted and reported, and requests are unaffected.

## Concerns

1. **The collapse key has no actor (D359).** Refusals with no credential and no
   address merge whoever they are from: most visibly `mcp.scope_beyond_cap` for
   people who came with a session (everyone's becomes one row that names the
   first), also the device and code refusals from one address. Adding the actor
   to the key would fix it; it is a change to a decided design, so it wasn't
   made.
2. **`respelled_key`** is a JSON key in an A2A body spelled another way (D332),
   not an API key, yet the brief files it under `auth.refused`. Followed as
   written; `access.refused` would read better.
3. **`server_quarantined` and `tool_not_granted` are never recorded**: Sekisho's
   hooks don't refuse for them (the gateway's rule or an unlisted target does).
4. **Not recorded:** 404s for what a caller may not see; API requests with no
   credential; device denial; the sign-in, consent and connect pages (their
   events are a later task's); the services listener; agentgateway's own
   refusals; catalog-sync key-cap refusals; streams cut because an MCP server or
   agent was removed or changed (`agent_removed` also covers a caller who lost
   Call mid-stream, which is arguably a refusal).
5. `wrong_person` also covers a made-up `mcp-session-id`.
6. Stream-guard refusals have no client address (`ext_proc` is told none).
7. A `?check` dry run of an environment that is over a key's cap is recorded
   too, as is a refresh refused because Dex is down (`unavailable`).
8. The untested reasons listed above.

## Fix round 1 (Opus review: 0 Critical, 3 Important)

Model: `claude-sonnet-5-6`. Nothing committed or staged. All runs in WSL2
through `target/run-wsl.sh`.

### 1. A collapsed row could name the wrong person

- `crates/sekisho-store/src/audit/writer.rs`: `Key` now holds the actor's
  kind and ID; module doc updated. `docs/audit.md` "Identical refusals"
  rewritten.
- Test: `a_collapsed_record_names_only_its_own_person`
  (`crates/sekisho-store/tests/audit.rs`): two people and an anonymous storm at
  one address.
- `test -p sekisho-store --test audit a_collapsed_record_names_only_its_own_person`
  before the fix: `left: [("person", .., "ada", 12)]`, FAILED.
  After, `test -p sekisho-store --test audit`: `19 passed; 0 failed`.

### 2. Docs claimed more than is recorded

- `README.md`, `docs/audit.md` (first paragraph), `docs/gateway.md`: say which
  refusals are recorded and link to `audit.md#what-isnt-recorded`.

### 3. `tool_not_granted` and `server_quarantined`

- `tool_not_granted`: nothing done (Task 7). `docs/audit.md` says a refused tool
  isn't recorded yet.
- `server_quarantined`: **not recorded; the hooks can't tell.** The hooks' cache
  never holds a quarantined entry: `env_servers_in`
  (`crates/sekisho-store/src/mcp/servers.rs`) filters quarantined servers and
  `agents_in` (`mcp/agents.rs`) skips `d.quarantined`, so a quarantined entry
  and an unlisted one look the same. Changing that means carrying quarantined
  names through the cache, and a quarantined entry's former target can't be
  read off it reliably: targets are named over the listed entries only
  (`name`, or `name-source` on a clash). For MCP the refusal of a quarantined
  server's tool is agentgateway's, not the hooks'.
- `docs/audit.md` lists it: a call to a quarantined agent is recorded as
  `not_found`; a quarantined server's tool call isn't recorded.
- Checked on the running stack that a request for an agent with no route still
  reaches the hook (it has no agentgateway route, but the `llm` block's `/env`
  prefix does): `POST /env/<env>/a2a/nope-4711` without a credential gave 401
  and the row `auth.refused|no_credential|a2a`.

### Repeated `mcp-session-id` had no record

- `crates/sekisho-hooks/src/mcp_guard.rs`: records `access.refused`,
  `invalid_request` (our call: it is neither a wrong person nor a JSON key).
  The answer is the same 404.
- Test: `a_repeated_session_id_is_recorded` (`tests/mcp_guard.rs`). Before:
  `left: 0, right: 1` rows. After, `test -p sekisho-hooks --test mcp_guard`:
  `26 passed; 0 failed`.

### Early `invalid_target` in the exchange had no record

- `crates/sekisho-auth/src/exchange.rs`: `no_such_endpoint` records
  `token.exchange_refused` / `invalid_target`, naming nobody (the subject token
  isn't read yet, and reading it first would change the answer). Reason added to
  the docs table.
- Test: `an_exchange_for_no_endpoint_is_recorded` (`tests/oauth.rs`). Before:
  0 rows. After, `test -p sekisho-auth --test oauth --test exchange_agent`:
  `32 passed` and `10 passed`.

### Approval past a key's limits, and a `key_limits` row from an API write

- `crates/sekisho-store/src/tool_grants.rs`: the approval's error is coded
  `key_limits`; same 422 and message.
- Tests: `an_approval_past_a_keys_limits_is_recorded`
  (`crates/sekisho-server/tests/agent_grants.rs`: event, reason, actor,
  credential, route) and a code assertion in
  `a_grant_that_would_make_a_key_s_tool_list_too_long_is_refused`
  (`crates/sekisho-store/tests/tool_grants.rs`). Both failed before. After:
  server `agent_grants` `12 passed`, store `tool_grants` `23 passed`.

### Doc claims

- "Writing a record never delays a request" (names may be read first), and the
  matching comment on `Recorder` in `crates/sekisho-server/src/auth.rs`.
- Route `a2a_card` listed (checked against `authz.rs` `check`).
- The token sentence now covers records and Sekisho's `audit` lines;
  agentgateway at `TRACE` writes whole requests.
- `x-api-key` / `x-goog-api-key` only gives `no_credential`: the extAuthz
  `includeRequestHeaders` carries `authorization` alone of the credential
  headers, and on the running stack an `x-api-key`-only model request gave 401
  and `auth.refused|no_credential|model`.
- `wrong_person` also covers a made-up `mcp-session-id`.
- Two related one-liners: `docs/agents.md` (the 422 on approval is recorded),
  `docs/environments-and-keys.md` ("a request to the API", since the approver
  may not be an admin). "What isn't recorded" also lists malformed token
  requests.

### Whole-change checks

- `cargo fmt --all --check`: ok. `cargo clippy --workspace --all-targets -- -D
  warnings` and `-p sekisho-server --all-targets --features e2e`: clean.
- `cargo test --workspace --no-fail-fast`: 1716 passed, 1 failed, 254 ignored.
  The failure is the known flaky `a_verified_token_is_not_verified_twice`;
  `test -p sekisho-hooks --test authz` alone then gave `40 passed; 0 failed`.
- e2e `audit` on a fresh stack: `2 passed`; `refusals_keep_the_hook_fast` alone:
  `1 passed` (median without hooks 947 us, refused 935 us). Stack removed with
  `down -v`.
