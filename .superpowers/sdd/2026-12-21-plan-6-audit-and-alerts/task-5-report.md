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

## Gaps round (quarantine, IPv6, tests)

Model: `claude-sonnet-5-6`. Base `aa1849a`. Nothing committed or staged. The
four modified files under `.claude/`, `.private/` and `.superpowers/` (other
than this report) are not this round's work.

### 1. Quarantine is recorded as `server_quarantined`

**Change**

- New `crates/sekisho-store/src/mcp/quarantine.rs`: `QuarantinedTargets`
  (two name sets per environment), read by `auth_snapshot` in the same
  transaction as the listed servers and agents. One query; no request path
  touches the database for it. An entry is held when it, or every toolkit
  that delivers it, is quarantined.
- `AuthSnapshot.quarantined`, `AuthCache::mcp_quarantined` and
  `a2a_quarantined`. No allow decision reads them: listed servers, agents and
  routes are built as before.
- A2A: a `NotFound` for a held agent (call or card) is recorded as
  `server_quarantined`. The answer is unchanged.
- MCP: the guard sees each call's target; a held one sets the record and
  passes the request on, so agentgateway still gives the answer.
- A running stream cut by a quarantine is recorded too.

**Matching.** A held entry matches `name` or `name-source`, since an unlisted
entry has no target of its own. A name that means a listed target, a listed
entry's bare name, or `sekisho` is never matched. Where two listed names
clash, the environment gets no held names.

**Cannot be told apart** (both listed in `docs/audit.md`): a quarantined
agent called as a tool on Sekisho's own MCP endpoint; a quarantine in an
environment with clashing names. Also listed: an idle MCP stream cut by the
quarantine of a server no call on it was for.

**Tests**

- store `mcp::the_auth_snapshot_names_what_quarantine_keeps_out`, and
  `a2a::a_quarantined_agent_is_not_listed` extended.
- hooks `a2a::a_call_to_a_quarantined_agent_is_answered_as_before_and_recorded_so`,
  `a2a::the_guard_records_a_quarantined_agent`,
  `mcp_guard::a_call_to_a_quarantined_server_is_recorded_and_left_to_the_gateway`,
  `mcp_guard::a_running_call_cut_by_a_quarantine_is_recorded`.
- e2e `mcp::quarantine_stops_a_server_in_running_sessions` and
  `a2a::a_quarantined_agents_card_and_route_go_within_five_seconds` now wait
  for the row.

**Red first:** the two hooks `a2a` tests failed before the change. The two
`mcp_guard` tests and the store tests were not seen failing (cargo stopped at
the failing `a2a` binary; the store tests came after the store code).

### 2. IPv6 collapses by /64

In `audit/writer.rs` only the collapse key changes (`one_client`): IPv4-mapped
addresses become IPv4, IPv6 keeps its first 64 bits. The row keeps the first
refusal's full address. Tests, both failing before the change: store
`audit::ipv6_addresses_collapse_by_their_64_prefix` and
`ipv4_addresses_stay_apart_mapped_or_not`. This amends D359; the design is
not edited here.

### 3. Row tests

All assert the stored event, reason, actor, credential and that nothing
presented is in the row. They test existing behaviour and passed on the first
run; they found no bug.

| Reason | Test |
|---|---|
| expired, suspended, invalid (keys) | hooks `refusals::an_expired_a_suspended_and_an_invalid_key_are_recorded` |
| api_not_served | hooks `refusals::an_api_the_model_cant_be_reached_through_is_recorded` |
| unavailable, budget check | hooks `refusals::a_budget_that_cant_be_checked_is_recorded_as_unavailable` |
| unavailable, caller unreadable | hooks `refusals::a_caller_who_cant_be_read_is_recorded_as_unavailable` |
| bad_origin (actor and credential added) | hooks `refusals::an_mcp_route_refusal_is_recorded` |
| limits_too_large | hooks `limits` (the 64 KiB test, extended) |
| agent_tools_too_many | hooks `readonly::an_agent_whose_tool_list_would_pass_64_kib_is_refused_never_cut` |
| not_json, batch, duplicate_key, push_notifications, list_tasks, too_large | hooks `a2a::each_reason_a_call_is_not_passed_on_for_is_recorded` |
| unauthorized_client, device expired and user_disabled | auth `device::refused_device_codes_are_recorded` |
| refresh: invalid_grant (unknown, other client), invalid_target, unavailable, idp_refused, user_disabled, session_expired | auth `oauth::each_refused_refresh_is_recorded_with_its_reason` |
| code redemption: invalid_target, user_disabled | auth `oauth::each_refused_code_redemption_is_recorded_with_its_reason` |
| no_access at code redemption and at refresh | auth `mcp_sign_in::losing_access_ends_it_at_the_exchange_and_at_a_refresh` |
| exchange: invalid_token, session_ended, user_disabled, token_expired | auth `oauth::each_refused_subject_token_is_recorded_with_its_reason` |

Every reason the code records now has a row test. In `REASONS` but recorded
nowhere yet: `tool_not_granted` (Task 7) and `invalid_credentials` (sign-in
pages, Task 8). Some second record sites of a tested reason still have no row
test: the server API's own key and session refusals other than `revoked` and
`invalid_token` (`unknown_key`, `expired`, `suspended`, `invalid`,
`session_ended`, `user_disabled`, `token_expired`,
`malformed_credential`), and refresh refusals found only after Dex answers.

### Checks (all in WSL2, 2026-12-23)

- `cargo fmt --check` on the changed files: ok. `cargo clippy --workspace
  --all-targets -- -D warnings` and `-p sekisho-server --all-targets
  --features e2e`: clean.
- `cargo test --workspace --no-fail-fast`: 1733 passed, 0 failed, 254
  ignored. (The run stopped on 2026-12-22 was discarded; before it was
  stopped, the known flaky `git_mode_applies_the_repository` had failed.)
- e2e on a fresh stack: `audit` 2 passed, `refusals_keep_the_hook_fast` alone
  1 passed (median without hooks 961 us, refused 929 us), `mcp` 30 passed,
  `a2a` 18 passed. Stack removed with `down -v`.

### Concerns

1. `server_quarantined` is recorded for any caller of the environment whose
   credential passed, even one whose grants or key limits would not have
   reached the entry: an unlisted entry has no grants to ask.
2. A matched name is recorded for either form (`name`, `name-source`),
   whichever the caller would have used.
3. The snapshot's new query was not measured at scale. It should read little
   with nothing quarantined, but the 3,000-environment change time was
   already at its target.

### Review minors (2026-12-23)

- New tests looked for `4711` in a whole row as JSON, which holds random UUIDs
  and timestamps. The assertions this round added now use `zq4711`.
- `docs/audit.md`, `server_quarantined`: also covers an entry the environment
  gets only through quarantined toolkits (checked in `catalogs_in` and
  `quarantined_in`); the record names neither server nor agent.
- `docs/audit.md` and the `one_client` comment: refusals that name nobody from
  one /64 can become one row that counts several machines and shows one address.
- WSL2: fmt check and clippy `-D warnings` (workspace, server `e2e`) clean;
  `--lib` of store, hooks and auth, store `a2a` and `audit`, hooks `a2a` and
  `mcp_guard`, auth `device` and `oauth`: 222 passed, 0 failed. No e2e: no
  behaviour changed.
- Same flaw in Task 5's committed tests (auth `oauth`, hooks `a2a` and `extproc`, server `api_refusals`): markers are now `zq4711`/`zq4712`; the IPv6 comment in store `audit.rs` matches `writer.rs`. WSL2: fmt and clippy clean, those files and both `audit`/store `a2a`: 127 passed, 0 failed.

## Round 2 (2026-12-23)

Not committed. Tests first for each behaviour change; all runs in WSL2.

### 1. An agent's tool on Sekisho's own MCP endpoint

- `ask_<agent>` for a quarantined agent now records `access.refused` /
  `server_quarantined`, route `mcp`, with the caller, the credential and the
  environment. The answer is unchanged: the one for a tool that never was.
  The check is the auth cache's `a2a_quarantined`, in memory, asked only when
  the tool is not there or a call ended unanswered. No database query.
- A running call a quarantine ends is recorded too: the watch sees it, or the
  next post to the agent is refused. Beyond the item's words, to match "also
  recorded when a quarantine cuts a running call".
- Callers who would not have been offered the tool anyway (no Call grant, a
  key list without it) are recorded as well. The A2A route and the MCP guard
  do the same (quarantine is seen before grants), and the record names no
  agent.
- A delegated caller's credential is recorded as `session` with the person's
  session ID: `Subject` carries no `jti`.
- `authz::actor` and `authz::QUARANTINED` are now public.

### 2. An idle MCP stream

`McpStream::quarantined` (was `quarantined_call`) also looks at the servers
the stream began with. A stream cut because a server was removed or changed
still records nothing.

### 3. The false record

agentgateway v1.8.1, read at the tag (`mcp/handler.rs`, `mcp/session.rs`,
`mcp/mod.rs`; the clone's checkout untouched), answers a tool of a target it
doesn't have with HTTP 400 and JSON-RPC -32602 "unknown service <t>" to a
2026-07-28 client, and HTTP 500, -32603 "failed to send message", to an older
one; an `mcpAuthorization` deny is 400 "unknown resource".

Chosen: decide at response time. `request_body` only notes that the call asked
for a quarantined server; `response_headers` records it unless the status is
2xx. Refusing in the guard was rejected: it would have to copy two answers,
one holding the name, plus whatever the gateway checks first. No answer to the
client changes and there is no new allow path. e2e
`quarantine_stops_a_server_in_running_sessions` shows the row against the real
gateway. A call with no response headers at all is not recorded.

Mirror cases and what is left:

- Refused by the gateway before Sekisho's cache knows: not recorded (in
  `docs/audit.md`).
- A server the gateway still had that itself answers with an error status is
  recorded as `server_quarantined`: the call was not answered, though the
  quarantine was not yet why.
- A quarantine that cuts a stream after the call's result event was relayed
  but before the server closed the stream still records. Not changed; it would
  need the guard to match result events to the call's ID.

### The clash bullet in `docs/audit.md`

Read from the code, not run: a kind whose listed names clash is left out of
the gateway config and the auth cache, and has no held names. A call to an MCP
server's tool there is let through and refused by agentgateway as unknown:
nothing is recorded. A request to an agent's address falls to the `/env` block,
where `extAuthz` finds no agent: `not_found`. Bullet reworded; no defect found.

Also added to "What isn't recorded": `agent_result` and a task's `tasks/get`
and `tasks/cancel` for a quarantined agent (answered as for an agent that is
gone). The comment in `quarantine.rs` on clashes was made exact.

### 4. `quarantined_in` at 3,000 environments

PostgreSQL 18 (testkit container, `fsync=off`, default `shared_buffers`),
release build, after `ANALYZE`. Each environment: 5 open servers, 2 agents, a
toolkit of 3 open servers, the server and the toolkit (3 servers) that get
quarantined; 63 entries in 2 sources. No keys, models or sessions, so a real
snapshot is larger and this query's share smaller. 9 runs per `EXPLAIN`, 2 x 9
snapshots with and 2 x 9 without the call. Also running: one idle container of
another project and the desktop (Windows 11, Docker Desktop, 16 CPUs, 7.8 GiB
in WSL); 1-minute load 7.3 at the start, from the build.

| | nothing quarantined | 1 server + 1 toolkit, used by all |
|---|---|---|
| `EXPLAIN` execution | 0.14 ms | 17.1 ms (12,000 rows) |
| `EXPLAIN` planning + execution, median (min-max) | 5.5 ms (5.4-7.4) | 21.2 ms (20.3-22.6) |
| the call inside `auth_snapshot` (query, decode, names) | 1-7 ms | 38-43 ms |
| `auth_snapshot` with the call, medians | 323, 320 ms | 295, 288 ms |
| `auth_snapshot` without it, medians | 317, 324 ms | 253, 252 ms |

Under 50 ms in both. With nothing quarantined the plan reads 18 buffers and
never touches `environment_entries`; with entries held it reaches that table by
its `entry_id` index, and the only sequential scans are of the small catalog
tables. Nothing changed. The seeding was a throwaway test and a temporary edit
of `keys.rs`, both only in the WSL copy, both removed.

### Checks (all in WSL2)

- `cargo fmt --check` on the changed files: ok. `cargo clippy --workspace
  --all-targets -- -D warnings` and `-p sekisho-server --all-targets
  --features e2e`: clean.
- `cargo test --workspace`: 1739 passed, 0 failed, 254 ignored.
- e2e on one fresh stack: `audit` 3 passed, `mcp` 30 passed, `a2a` 18 passed.
  Stack removed with `down -v`.

### Fix round from the review of Round 2

Review: 0 Critical, 1 Important, the rest minor. Who gets a record is unchanged,
and the older gaps the reviewer listed (`subscriptions/listen` streams, calls in
the window never watched, methods `target_of` misses) were left alone.

- Important. `docs/audit.md` now says which records hold less. Checked against the
  code: both `record_quarantine` (`sekisho-mcp/src/tools.rs`) and
  `scope_beyond_cap` (`sekisho-mcp/src/refusals.rs`) build `AuditEvent::new`
  (every optional field `None`) and add only reason, route, credential and
  environment, so neither has a client address, `User-Agent`, coding tool, tool
  session, trace ID or request ID. `scope_beyond_cap` also records a credential
  only for a key caller and never who was behind an agent; both are in the docs.
  One correction to the review's wording: `mcp.scope_beyond_cap` is recorded by
  the refusal handler behind the MCP guard, for calls to upstream servers, not by
  Sekisho's own MCP server, so the docs name the two kinds separately.
  "Identical refusals are one record" now says such records merge across machines.
- Minor 1. Docs say a person acting as an agent has credential `session` on the
  agent-tool record. No code change.
- Minor 2. The window bullet in "What isn't recorded" covers a quarantined
  agent's tool too.
- Minor 3. The `server_quarantined` bullet says the record is written on an HTTP
  error status, which can be the server's own error in the window.
- Minor 4. Comments in `mcp_guard.rs` and its test reworded. Verified at v1.8.1:
  the inner route's `mcpAuthorization` reads `x-sekisho-mcp` (400 `unknown
  resource`), an unknown target is 400 to a 2026-07-28 client and 500 to an older
  one, and an older client's session from before the change is 404 `session not
  found` (`set_sessions` refuses a changed target set).
- Item 5. One read of the cache now decides both the cut and the quarantine:
  `AuthCache::mcp_gone` and `a2a_agent_or_held`, both `ended` methods return
  `Option<Cut>`, and `extproc::cut` replaces `recorded_stop`. No test was added:
  the old defect needed a reload between two reads inside one synchronous step,
  which no test can force. The existing cut tests (running call, idle stream,
  removal not recorded, A2A cuts) pass unchanged.

Correction (2026-12-23): the Minor 4 note credits the 400 to `mcpAuthorization` (`unknown resource`). The target's
`condition` drops a quarantined server first, so the answer is `unknown service`; the code comments say this.
