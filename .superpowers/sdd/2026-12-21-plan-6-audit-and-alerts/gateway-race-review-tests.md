# Review of the gateway race fix: tests and comments

Read only; nothing was compiled or run. Every "passes" or "fails" below is worked out from the code.
Paths are under `agentgateway-sekisho/crates/agentgateway/src` unless they say otherwise.

**0 Critical, 3 Important, 5 Minor.**

## Does the config change at the right moment?

Yes, every time, in all five tests.

- The backend is resolved at `proxy/httpproxy.rs:1076`. extAuthz runs after it, inside
  `apply_request_policies` (`:1107`, `:235`). `App::serve` is called later still (`:2895`).
- The mock's `check` removes the old backends and inserts the new ones under one write lock, and only then
  answers "allow" (`mcp/mcp_tests.rs`, `ChangeConfig`). So `serve` can't read the old config, and no reader
  sees half a change. No sleeps or timing are involved: the tests are deterministic.
- A shared mistake in the helper (wrong key, tool name, protocol header, extAuthz not reached) would fail
  `unchanged_config_reaches_the_target`, which uses the same helper and needs exactly one upstream request.
  That test is what makes the "nothing was received" assertions worth something. Keep it.
- Exactly one upstream request is right: with `stateful: false` and version `2026-07-28` the gateway sends no
  `initialize` of its own (`mcp/streamablehttp.rs`, `serve_stateless`), and wiremock's 404 isn't retried.

## What each test catches

| Test | Before the fix | The mistake it catches |
|---|---|---|
| `moves_a_target_as_a_whole` | fails (`/old` with `for-new`) | The path is taken from the held target |
| `never_swaps_targets` | fails (`added` gets `/two` with `for-added`) | A held reference is resolved in the new config; targets matched by position, not name |
| `drops_a_removed_target` | **passes** (see I3) | A target missing from the new config falls back to the held one (`three` would get `/two`) |
| `refuses_a_removed_group` | fails (`two` is called) | A missing group falls back to the held one |
| `unchanged_config_reaches_the_target` | passes | The fix refuses or changes a normal request (local-style keys only, see I1) |

Mistakes that no test catches: I1, I2, I3 and M1 below.

## Important

### I1. The group's store key is assumed to be `namespace/name`; for an XDS XBackend it isn't, and no test has such a key

`mcp/router.rs:259` looks the group up with `format!("{group}")`, which is `namespace/name`
(`types/agent.rs:1033`). Under XDS the store key is the resource's own `key`, not its name
(`store/binds.rs:2077-2084`). `store/binds.rs:2297` says so about keying by name: "This is appropriate for
local case only".

For an `XBackend` with `protocol: MCP` the two differ. The controller sends the key
`gateway.networking.x-k8s.io/XBackend/default/external-mcp` with the name `default/external-mcp`
(`controller/pkg/syncer/backend/xbackend.go:84-86`, and the expected output in
`controller/pkg/agentgateway/translator/testdata/backends/xbackend-mcp.yaml`).

**Failure:** every MCP request to such a backend gets `ServiceNotFound` (500) with no config change at all. If
an `AgentgatewayBackend` has the same namespace and name, that one is looked up instead. This breaks the
brief's "with no config change, nothing behaves differently, under local config or XDS". Sekisho uses local
config, where the key is the name, so Sekisho isn't affected; XBackend support is also behind a setting.

**Fix:** look the group up by the key the route used (its `BackendReference::Backend`), or, if the patch
is meant for local config only, say so and keep the held targets when the name isn't the key. Add an
unchanged-config test whose group is stored under a key that differs from its name.

### I2. "An added target isn't shown" is not tested

`never_swaps_targets` adds a target but calls only `two_echo`. A call to one target never contacts another, so
`received(&added) == []` holds whether or not the added target is visible to the request.

**Failure:** replace the loop in `current_targets` with `Ok(current.targets.clone())`, the obvious
simplification. All five tests still pass, and a request whose group policies are older than `added` can now
call it.

**Fix:** let the helper take the tool name, and call `added_echo` across the same change: `added` must receive
nothing. With the mutation above it receives `("/added", "for-added")`.

### I3. "A removed target is dropped" is not tested, and that test passes without the fix

In `drops_a_removed_target`, `three` moves from position 1 to 0 and key `1` is gone. Before the fix the held
`three` fails to resolve (`proxy/mod.rs:1015-1020`), the whole request ends with `ServiceNotFound`, and both
servers receive nothing. That is exactly what the test asserts.

**Failure:** make `current_targets` refuse the request when any held target is missing. All five tests pass,
yet removing one server now fails a request for every other server in the group, as before the fix.

**Fix:** also call `three_echo` across this change and expect `reached("/three", "for-three")`. It fails on
the old code and on that mutation. Keep the `two_echo` call: it catches the fallback to the held target.

## Minor

### M1. The check for "every target was removed" can be deleted unnoticed

No test empties the group: the removed-target test keeps `three`, and the removed-group test stops at
`ok_or`. Without `mcp/router.rs:269-271`, a `failClosed` group is still refused later (`NoBackends`,
`mcp/upstream/mod.rs:584-594`), but a `failOpen` one is accepted with no targets, so a list answers 200 and
empty instead of being refused. Sekisho's groups are `failOpen`, though they always hold Sekisho's own target
(`sekisho-gateway/src/render/mcp.rs`, `inner_route`), so they can't get there.

### M2. The refusals are never asserted

`call_across_config_change` logs the status at debug level and drops it. The two "refuse" tests therefore show
only that nothing was called, not that the caller was refused, and a failure gives no hint why. Return the
status; assert 500 for the removed group and an error status for the removed target. The `tracing::debug!`
can then go.

### M3. The comment on `current_targets` gives two reasons that aren't always true

`mcp/router.rs:250-252`:

- "this request's group policies ... were read before it existed" is true of inline policies, which is where
  local config puts a route's `mcpAuthorization` (`types/local.rs:5752`). Policies attached to the backend by
  target are read at `proxy/httpproxy.rs:1130`, after the route policies ran, so possibly from the new config.
- "since the policies that guard them are gone too" is wrong for the same inline policies: the request still
  holds them when the group is gone.

It is also 12 lines for a 22-line function. Shorter and true:

> The targets of `held`, as `binds` has them now. The config can change between selecting the route and
> here, and a target's backend is a reference that local config keys by position, so a held target could
> resolve to another server. Targets added since are left out, as this request's inline group policies are
> older than them. If the group, or every target, is gone, the request is refused.

The tests' comments are true and short.

### M4. One path still resolves a held reference, untested

`should_passthrough` (`mcp/router.rs:43`) returns the held first target's reference, and
`proxy/httpproxy.rs:2649-2668` resolves it from the store after the route policies.

**Failure:** a group with one target and no `mcpAuthentication` gets a new target at position 0 during a `GET`
on a well-known path: the request goes to the new server with that server's policies. This is the brief's
second defect, for OAuth discovery requests only. Sekisho isn't affected: its own target is always first, and
its routes match only `/env/<id>/mcp`. Fix it the same way, or note it as left out.

### M5. Sekisho's docs count the fork's fixes, and this is a fourth

Wrong once the pinned image carries this fix:

- `docs/running.md:16`: "v1.8.1 with three fixes", the list of them, and the tag `1.8.1-2`;
- `docs/README.md:106`: "with three fixes of its own";
- `README.md`, architecture section: "agentgateway v1.8.1 with three fixes".

All three link to the branch, so they are out of date as soon as it is pushed. Change them in the commit that
moves the pin, with `.claude/CLAUDE.md`, the `working-with-agentgateway` skill and `e2e/docker-compose.yml`.

Nothing else in `docs/` becomes wrong. "Only for that server's current URL, so a gateway on an old
configuration gets nothing" (`docs/running.md:135`) still holds, and so does "in the moment between a change
and the gateway taking it" (`docs/gateway.md`, "While a request runs"): a gateway that hasn't loaded the
change yet still calls the removed server.

## Do the test backends match local config?

Closely enough. Local config keys a target's backend `mcp/<group>/<idx>` and gives it the target's policies as
inline policies (`types/local.rs:1858`, `make_mcp_backend`); the helper does the same with a header modifier.
The real key has an extra slash (`/mcp//<group>/<idx>`, as the group's name is written with its empty
namespace), which changes nothing here. `prefixMode: always` is what Sekisho sets.

Sekisho's groups differ in being stateful and `failOpen`, and their credential comes from a token exchange, not
a header. All of these use the same `current_targets` result, so I don't ask for tests of them; Sekisho's
e2e test `a_gateway_on_an_old_config_gets_no_token_for_a_server_that_moved` covers the exchange.

## Size and style

About 200 lines of tests for a 30-line fix, all appended at the end of the file, so rebasing is easy. The
helpers earn their place. The asked-for calls (I2, I3) add a few lines once the helper takes a tool name.
