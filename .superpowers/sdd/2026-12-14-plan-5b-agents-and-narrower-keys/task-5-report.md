# Task 5 report: the agents API, access, budgets and the CLI

Status: DONE_WITH_CONCERNS (concerns below are small; nothing failed).
Nothing is committed or staged (hard rule). Cargo.lock is unchanged; no dependency added.

## Files

Created:
- `crates/sekisho-server/src/api/agents.rs` (`Standing`, `levels()`, create/list/mine/get/patch/disable/enable/give/take/create_budget/delete_budget, audit events)
- `crates/sekisho-server/src/api/agent_keys.rs` (list/create/act: suspend, resume, revoke, rotate)
- `crates/sekisho-server/tests/agents.rs` (17 tests)
- `crates/sekisho-server/tests/common/audit.rs` (audit-event capture, copied from the store tests' helper)
- `crates/sekisho-cli/src/commands/agents.rs`, `crates/sekisho-cli/tests/agents.rs` (6 tests)
- `docs/agents.md`

Modified: `api/mod.rs` (routes; new `ApiError::Denied`), `api/groups.rs` (admin-group refusal), `api/budgets.rs` (`limit_and_window` shared, `calendar_by_default` pub(super)), `api/keys.rs` (`labelled` pub(super)), `api/me.rs` (`not_usable` pub(super)), `sekisho-cli/src/commands.rs` and `commands/keys.rs` (exports; `KeyAction::as_str/done` pub(super)), `sekisho-server/src/main.rs`, `tests/common/mod.rs`, docs: `README.md`, `api.md`, `budgets-and-spend.md`, `cli.md`, `environments-and-keys.md`, `people-and-sign-in.md`.

Beyond the brief's list (with reason): `main.rs` (the clap commands live there, not in the CLI crate); `tests/common/{mod,audit}.rs` (audit capture); `api/keys.rs`, `api/me.rs`, `api/budgets.rs` (visibility of shared helpers, no behaviour change); `commands/keys.rs` (`KeyAction` helpers); `environments-and-keys.md` (a sentence said no route makes agent keys). `api/me.rs` and `api/users.rs` needed no behaviour change: `/me/agents` is in `agents.rs`, and the users routes already 404 agents.

## RED

Tests were written first. The server test file did not compile against the tree until the handler modules existed (the router named `agents::*` and `agent_keys::*`, which were missing), so RED was a build failure, not 404s. I did not run it against stub handlers. The CLI tests were written after the CLI code (the CLI commands and the tests went in the same pass), so there is no RED run for them. Said plainly: strict red-green was done for the server only, and only as a compile failure.

## GREEN (WSL2 Ubuntu, rsync of the checkout, DOCKER_CONFIG with `{}`)

- `cargo test -p sekisho-server --test agents --locked`: 17 passed.
- `cargo test -p sekisho-cli --test agents --locked`: 6 passed.
- `cargo fmt --all --check`: clean (after running `cargo fmt --all` in WSL and copying the formatted files back).
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- `cargo test --workspace --locked --no-fail-fast` (once, at the end): 78 test binaries, 842 passed, 0 failed, 144 ignored (e2e and other `#[ignore]`). No flaky test failed in this run. I did not run the e2e suites.
- The separate `cargo test -p sekisho-server -p sekisho-cli` run was covered by the workspace run (not run twice).

## Rulings and choices (our call)

1. New `ApiError::Denied(String)`: 403 `forbidden` with the missing level named. The existing `Forbidden` says "only admins may do this", which would be wrong for level failures.
2. `levels(state, caller, name)` is the one helper. A bad slug, a missing agent and "no level" all give the same 404 (`NotFound`), so there is no existence oracle. An admin holds all levels through `held`.
3. Create/rotate check Run before the store is called. An environment the caller can't use (store `NotFound`, or Validation on `creator`) gets the same 422 on `environment` as a missing one; a Validation on `agent` (the agent can't use it, or it is disabled) passes through.
4. `expires_at` left out on create/rotate: server clock plus 90 days. The CLI omits it when `--expires` is absent and refuses more than 90 days before sending; the server enforces too.
5. suspend/resume: admin callers use `set_suspended`, others `set_suspended_by_owner` (409 when an admin suspended it).
6. Rotate parses its JSON body by hand (`Bytes`) because the `ApiJson` extractor can't be optional.
7. Access PUT/DELETE: exactly one of `user`/`group` else 422; level not run/call/manage is 404; grants audit only when the grant was not already held (take: only when it was).
8. Extras: `GET /agents/{name}` shows `grants`, `groups`, `budgets` to Manage holders and admins; audit events also for `agent.created`, link and description changes, agent budgets and key suspend/resume.
9. The groups route refuses an agent in a `SEKISHO_ADMIN_GROUPS` group with 422 on `user`.
10. Spend accounting is unchanged. `a_budget_on_an_agent_stops_its_model_calls` checks at store level that a person budget on the agent is among `applicable_budgets` for a key the agent owns, and that charges reach it.

## Concerns

- `GET /me/spend` called with an agent's key does not list the agent's own person budgets (it uses `budgets_counting(None, [env], [key])` for keys). Documented in `budgets-and-spend.md`; not changed because spend accounting must not change.
- `held()` returns nothing for an IdP-refused person even if `caller.admin` is true, so such an admin passes admin-only routes but gets 404 on level-gated ones. Fail-closed; I left it.
- The route for a Call-only holder listing keys answers 403 (they see the agent, not its keys).
- Agents are named by slug in the CLI path; the CLI refuses names with characters outside `[A-Za-z0-9._-]` before any request.
- Docs say Call is "reserved: nothing reads it yet" (true until Task 6); `--as` and narrower keys are not documented (Tasks 7-9).

## Fix round 1 (2026-12-15/16)

Ruling D347 (owner): a Manager may set or clear the A2A link; PATCH `entry` is unchanged (Manage or admin). Nothing here is committed or staged.

### Done

- Important 2: `PATCH entry` 409 names no agent to a non-admin ("that entry is already an agent's address"); admins still get the holder's name (`link_refused` in `api/agents.rs`). The 422 (no such entry) vs 200/409 difference still lets a Manager learn which A2A entries exist: fixing that would change D347's behaviour, so I kept it and documented it in `docs/agents.md`.
- Important 3: `POST /agents/{name}/budgets` with `environment`, for non-admins: only an environment whose access groups include one of the agent's groups; every other case (missing too) is the same 422 as `me::not_usable`. Admins unchanged.
- Minor 2: `agent_group.joined` / `agent_group.left` audit events in `groups::add_member`/`remove_member` (actor, group, agent, agent_name), only when membership changed and only for agents; people produce none.
- Minor 3: `groups.rs` no longer treats any store error as "not an agent": only NotFound passes on to the store.
- Minor 4: PATCH validates the entry's shape and the description before any write (new `sekisho_store::validate_description`, exported from the store; a small store change beyond the brief's list); false comment fixed.
- Minor 5: `agent.linked`, `agent.unlinked`, `agent.described`, `agent_key.suspended`/`resumed` only when the value changed.
- Minor 6: the CLI's `segment()` accepts only what `AgentName` accepts, so `.`, `..`, `%2e%2e` are refused.
- Minor 7: `--expires 90d` is omitted from the request (the server counts its own 90 days), so a client clock ahead of the server's no longer fails; more than 90d is still refused client-side.
- Minor 10: the "other agent's key" case now exists (a key of agent `other` and a person's key: suspend, resume, revoke and rotate all 404, and both keys are unchanged afterwards).
- Minor 12: `docs/budgets-and-spend.md` says plainly that `/me/spend` with an agent's key does not list the agent's person budgets (no "yet").
- Docs (`docs/agents.md`): the A2A link paragraph (a Manager who clears it makes the entry callable by anyone who can use its environments; give Manage only to people trusted with the link), the 409 wording and entry-existence note, the budget environment rule, "a Manager can delete a budget an admin set", "a Run holder sees environment names they may not use", and the extended audit list.
- Not changed, as told: minors 9, 11, 13.

### Files touched in this round

`crates/sekisho-server/src/api/{agents,agent_keys,groups}.rs`, `crates/sekisho-store/src/{agents,lib}.rs` (validate_description), `crates/sekisho-cli/src/commands/agents.rs`, `crates/sekisho-server/tests/agents.rs`, `crates/sekisho-cli/tests/agents.rs`, `docs/agents.md`, `docs/budgets-and-spend.md`.

### Tests added

Server (`tests/agents.rs`, now 20): `a_refused_edit_changes_nothing_and_only_a_change_is_an_event`, `an_agent_joining_or_leaving_a_group_is_audited_once`, `a_manager_learns_no_environment_or_agent_from_a_budget_or_a_link` (missing vs agent-cannot-use environment indistinguishable for a Manager, an admin may use the existing one and still gets 422 for a missing one; 409 names no agent to a Manager, names it to an admin); the key-routes test extended with the other-agent and person key ids. CLI: dot names in the integration and unit tests, and the clock-ahead `90d` case (create and rotate; 91d still refused). I did not run the new tests against the old code, so there is no RED run for them.

### Results (WSL2, Ubuntu; Docker Desktop had stopped and I started it)

- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- `cargo test -p sekisho-server -p sekisho-cli --locked --no-fail-fast`: 35 test binaries, 372 passed, 0 failed (server `agents` 20, CLI `agents` 6, CLI lib 38).
- `cargo test --workspace --locked --no-fail-fast` once: 123 binaries (doc-tests included), 1465 passed, 1 failed, 231 ignored. The one failure is the known flaky `git_mode_applies_the_repository` (`git_mode.rs:155`, sync report read before it is stored): re-run alone, it failed once and passed twice, with the same code. I did not look further.
- Cargo.lock unchanged; no dependency added; e2e not run.

### Concerns

- A Manager can still tell which A2A entries exist (422 vs 200/409), by D347's design.
- `validate_description` touches the store crate, which the brief did not list.
