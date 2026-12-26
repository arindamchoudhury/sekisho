# Gateway race fix: judgment

Judged by reading the code at `ac3c24da` plus the uncommitted diff. Nothing was compiled or run. Paths are under
`crates/agentgateway/src/` unless they say otherwise.

**Verdict: approve after fixes.** 0 Critical, 2 Important, 4 Minor to fix in this patch; the rest is left or rejected.
The approach (read each held target again, by name, in `serve`) is right. No point needs the owner's decision.

## Findings

| # | Finding (reviews) | Ruling | Grade | Now? |
|---|---|---|---|---|
| J1 | Dropping a target can send its call to another server (design 1, correctness M1) | Upheld | Important | Fix: refuse |
| J2 | Group looked up by `namespace/name`, not its store key (design 4, correctness I1, tests I1) | Upheld | Important | Fix: carry the key |
| J3 | An added target staying hidden isn't tested (tests I2) | Reduced | Minor | Fix |
| J4 | What happens to the other targets on a removal isn't tested (design 5, tests I3) | Reduced | Minor | Fix, for refusal |
| J5 | Refusals aren't asserted (tests M2) | Upheld | Minor | Fix |
| J6 | The comment gives a wrong reason, and is long (tests M3) | Upheld | Minor | Fix |
| J7 | "Every target removed" check is untested (tests M1) | Moot | - | J1 removes the check |
| J8 | A changed target is checked with the old inline rules (design 2) | Upheld, accepted | Minor | Leave |
| J9 | `should_passthrough` still mixes two configs (design 3, correctness M2, tests M4) | Upheld | Minor | Leave |
| J10 | An unnamed route's group key is positional (correctness M3) | Upheld | Minor | Leave |
| J11 | Sekisho's docs say "three fixes" (tests M5) | Upheld | Minor | With the pin bump, not here |
| J12 | `progress.md` line 201 overstates a removal (design, last paragraph) | Upheld | Minor | Fix the note, not the patch |
| J13 | Sessions outlive a move (design, "older behaviour") | Not this patch | - | Leave |

### J1. Refuse, don't drop

Tried to disprove it; it holds. `UpstreamGroup::new_for_request` takes `is_multiplexing` and `default_target_name` from the
number of targets it is given (`mcp/upstream/mod.rs:561-563`). With `conditional` (the default, `types/agent.rs:1950`), two
held targets reduced to one set a default target, and `parse_resource_name` then returns that target with the whole name,
unchecked (`mcp/handler.rs:485-486`). Route policies had seen the removed target (`proxy/httpproxy.rs:119`, held backend).
`never` has the same problem at any size, since the owner is found by listing the targets that are left.

Correctness M1 says old local config "also reached `three`, by position". That is wrong for a plain removal: positions shrink,
so the last held reference is missing, `resolve_simple_backend_with_binds` returns `ServiceNotFound` (`proxy/mod.rs:1015-1020`)
and `serve`'s `collect::<Result<_>>` refuses the whole request. So dropping adds a misroute that local config didn't have.

Sekisho isn't exposed (`prefixMode: always`), but the patch must not break other uses. For Sekisho the choice is:

- **Dropping** gains one thing: a call to a surviving server, in flight in the moment of a removal, succeeds.
- **Refusing** costs one 500 in that moment, which is what happens today: Sekisho's targets are all inline hosts, so any net removal
  already refuses the request. The window on the inner route is the body read only; no policy there waits on the network.
- `failOpen` is about a server that can't be reached, not about a config that changed, and it never covered this case.

Dropping only when it is safe (`always`, or `conditional` with two or more left) needs a second rule and more tests. Refusing is
less code, makes the "every target removed" case disappear, and leaves the held names and the resolved names the same set.
One cost for XDS: a request to a group whose targets are Services used to go through after another target's removal, and now gets
one 500. Accepted. This changes the brief's "a removed target is dropped"; it is our call, not the owner's.

### J2. Carry the store key

Upheld. XDS stores a backend under `raw.key` (`store/binds.rs:2082-2084`). An MCP `XBackend` has the key
`gateway.networking.x-k8s.io/XBackend/<ns>/<name>` (`controller/pkg/syncer/backend/xbackend.go:84`; golden file `xbackend-mcp.yaml`),
and `Display` for `ResourceName` leaves the kind out (`types/agent.rs`). So with no config change every request to it gets 500,
or reaches a same-named `AgentgatewayBackend`. Design 4 calls the bundled controller safe; it missed `xbackend.go`.
Not Critical: `EnableXBackend` is off by default and Sekisho uses local config.

Alternatives rejected:

- Fall back to the held backend on a miss: reopens the removed group, and doesn't help the same-name case.
- Search the store for a matching `ResourceName`: a scan of every backend, per request, under the read lock.
- Build the key from the kind: copies a controller's format into the data plane.
- Put the key in `McpBackend` or `BackendWithPolicies`: many literals, and it changes a type with a schema.
- Say "local config only" in the comment: leaves the fork broken for XBackend users.

What carrying it touches: one field on `RouteBackend`, one parameter on `make_backend_call`, one on `serve`. `RouteBackend` has one
constructor (`proxy/httpproxy.rs:1735`). `make_backend_call` has two callers (`:1641`, `:5608`). `serve` has one (`:2909`).

No working path lacks a key. A `Backend::MCP` can only come from `BackendReference::Backend(key)`: a Service, an inline backend and
`Invalid` build other kinds (`proxy/mod.rs:925-955`). The model router resolves through the same `resolve_backend`
(`proxy/httpproxy.rs:2624`), so its key must replace the router's. The caller at `:5608` passes no log, and the MCP arm already
refuses that (`:2900`), so `None` there changes nothing.

Watch for: both futures have compile-time size limits (`MAKE_BACKEND_CALL_FUTURE_SIZE`, `MCP_SERVE_FUTURE_SIZE`,
`core/src/assertions.rs`). The key adds one pointer-sized value to each. The headroom isn't known from reading; the build shows it.

### J3-J5. Tests

- J3: true that `Ok(current.targets.clone())` passes all five tests. Minor, not Important: the code is right, only unguarded.
- J4: true that the removal test passes before the fix. Under refusal it stays a guard, not a reproduction. Calling the surviving
  target catches both mistakes that matter: dropping (it arrives) and falling back to the held target (it also arrives).
- J5: `ServiceNotFound` is 500 (`proxy/mod.rs:519`), and nothing converts it on this path: `maybe_convert_mcp_error` runs on route
  policies only (`proxy/httpproxy.rs:1115`).

### J6. The comment

"Since the policies that guard them are gone too" is false: inline route policies are copied onto the route's backend reference
(`types/local.rs:5751-5754`) and are still held.

### Left out, and why

- J8: needs one snapshot of group and rules from route selection, too big for a carried patch. In Sekisho it needs one sync that both
  moves a server and narrows its tools. Address, path and token still agree, which is what D292 asks.
- J9: older, only GET and OPTIONS on well-known paths of a one-target group. Sekisho's routes match `/env/<name>/mcp` exactly
  (`crates/sekisho-gateway/src/render/mcp.rs:131`). Say in the commit message that it isn't covered.
- J10: older; Sekisho names its routes (`mcp-<env>-inner`).
- J11: change `README.md:14` and `:362`, `docs/README.md:106`, `docs/running.md:16`, and the pin's other places, in the commit that
  moves the pin.

## Fixes

### F1 (J2). `types/agent.rs`, `RouteBackend`: add after `backend`

```rust
	/// The key `backend` is stored under, which isn't always its name. None if it isn't stored.
	#[serde(skip)]
	pub key: Option<BackendKey>,
```

### F2 (J2). `proxy/httpproxy.rs`

`resolve_backend`, after `let backend = super::resolve_backend(&backend_ref, pi)?;`:

```rust
	let key = match backend_ref {
		BackendReference::Backend(key) => Some(key),
		_ => None,
	};
```

and add `key,` to the `RouteBackend` literal.

`make_backend_call`: add the parameter `mut backend_key: Option<BackendKey>,` after `backend: &Backend,`. In the `LLMRouter` branch, just
before `resolved_backend = Box::new(...)`, add `backend_key = selected_backend.key;`.

Callers: `attempt_upstream` passes `selected_backend.key.clone(),`; `internal_call_with_policies` passes `None,`.

The `Backend::MCP(name, backend)` arm, after the `let Some(log)` check:

```rust
			let backend_key = backend_key.ok_or(ProxyError::InvalidBackendType)?;
```

and call `.serve(inputs, backend_key, name, backend, policies.as_ref().clone(), req, log)`.

### F3 (J1, J2, J6). `mcp/router.rs`

Remove `use agent_core::strng;` (nothing else needs it) and import `BackendKey` from `crate::types::agent`. Give `serve` the parameter
`backend_key: BackendKey,` after `pi`, and call `current_targets(&binds, &backend_key, &backend)?`. Replace the function and its comment:

```rust
/// The targets of `held`, read again from `binds` by name.
///
/// The config can change between route selection and here. A target's backend is a reference,
/// which local config keys by position, so a held target could get another server's address and
/// credential. Reading the whole target from `binds` keeps its path, address and policies together.
///
/// If the group or any held target is gone, the request is refused: with fewer targets, a name
/// could resolve to a target that the route's policies didn't see. Targets added since are left
/// out, as the request's inline group policies are older than they are.
fn current_targets(
	binds: &BindStore,
	key: &BackendKey,
	held: &McpBackend,
) -> Result<Vec<Arc<crate::types::agent::McpTarget>>, ProxyError> {
	let group = binds.backend(key).ok_or(ProxyError::ServiceNotFound)?;
	let Backend::MCP(_, current) = &group.backend else {
		return Err(ProxyError::InvalidBackendType);
	};
	held
		.targets
		.iter()
		.map(|t| current.find(&t.name).ok_or(ProxyError::ServiceNotFound))
		.collect()
}
```

### F4 (J2-J5). `mcp/mcp_tests.rs`: four tests

Helpers:

- Store the group under a key that isn't its name, in every test: `const RELOADED_GROUP_KEY: &str = "example.com/Group/reloaded";`, with
  a comment that XDS can do this. The file's other MCP tests already cover a key that is the name (`with_raw_backend`). So a
  lookup by name fails F4's tests 1 and 2, and no separate test is needed.
- `mcp_group_at_positions` returns `Vec<(strng::Strng, BackendWithPolicies)>`: each target's backend under `backend.name()`, the group
  under `RELOADED_GROUP_KEY`. `call_across_config_change` and `ChangeConfig` take and insert those pairs; the first config is inserted with
  `t.inputs().stores.binds.write().insert_backend(key, backend)`; the route is `basic_named_route(RELOADED_GROUP_KEY.into())`.
- `call_across_config_change` takes `tool: &str` (body `name` and `mcp-name` header) and returns the `reqwest::StatusCode`. Remove the
  `tracing::debug!`.

Tests:

| Test | Calls | Asserts | Catches |
|---|---|---|---|
| `..._moves_a_target_as_a_whole` (keep) | `two_echo` | `reached("/new", "for-new")` | a held path; a lookup by name |
| `..._never_swaps_targets` (extend) | `two_echo`, then `added_echo` across the same change | `two` got `reached("/two", "for-two")` only; `added` got nothing | resolving a held reference; matching by position; showing an added target |
| `..._refuses_a_removed_target` (rename from `drops_a_removed_target`) | `three_echo`, the target that stays | status 500; neither server got anything | dropping; falling back to the held target |
| `..._refuses_a_removed_group` (keep) | `two_echo` | status 500; `two` got nothing | falling back to the held group |

Remove `unchanged_config_reaches_the_target`. Its use was to show that the helper reaches a server; tests 1 and 2 show that with the same
helper, and the file's other MCP tests cover an unchanged config.

Not needed: a `conditional` test (refusing is the same in every prefix mode), a test that empties the group (the same rule), and one for the
model router.

### F5 (J12). Sekisho's `progress.md`, line 201

Correct it: a removal alone was refused before the fix; a held target became another server when a target was added before it, or one
was removed and another added in the same change. Also say that a removed target is now refused, not dropped, and update the brief's
second intent the same way.

### Commit message

Say what is left: OAuth discovery passthrough for one-target groups (J9), and that a changed target is still checked with the group rules
read at route selection (J8).

## After the fixes

Build (the two size limits), the four tests, the whole `mcp` and `proxy` test modules, and clippy, in WSL2. Tests 1, 2 and 4 must fail with
`router.rs` as it was before the patch; test 3 passes there, by design. The diff grows by about 15 lines outside `mcp/`, and the function and
tests get shorter.

## Fix check (2026-12-26)

Read against the uncommitted diff on `ac3c24da`: four files, +256/-6. The test and clippy results are the coordinator's; I ran nothing.

| Fix | Verdict |
|---|---|
| F1, `RouteBackend.key` | Matches; the comment is worded differently and is true |
| F2, `proxy/httpproxy.rs` | Matches: set in `resolve_backend`, replaced in the `LLMRouter` branch, passed by `attempt_upstream`, `None` from `internal_call_with_policies`, checked after the log check in the MCP arm |
| F3, `mcp/router.rs` | Matches, comment included; the `strng` import is gone |
| F4, tests | Matches: four tests, group key differs from its name, tool passed in, status returned; both refusals assert 500 |
| F5, notes | Matches: `progress.md` line 201 and the brief's second intent are corrected |

Nothing else changed. The size limits hold, since clippy compiled them (coordinator's run). With the old lookup, three tests fail and
`refuses_a_removed_target` passes, as expected.

**Approved.** Nothing left to fix. The commit message should name J8 and J9 as left out.
