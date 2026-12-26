# Gateway race fix: review of intent and design

Reviewed: the uncommitted change on `ac3c24da` in `agentgateway-sekisho` (`mcp/router.rs`, `mcp/mcp_tests.rs`),
by reading only. Nothing was built or run. Paths are under `crates/agentgateway/src/` unless they start with `crates/sekisho-`.

**0 Critical, 1 Important, 4 Minor.** For what Sekisho renders, the fix closes the defect in the brief.
The Important one can't be reached from Sekisho's config; it is about dropping against refusing.

## Findings

### 1. Important: dropping a target can send its call to another server

`current_targets` (`mcp/router.rs:264-272`) returns a shorter list, and the list's length decides how names are read:

- `mcp/upstream/mod.rs:561-563`: with one target left and `prefixMode` not `always`, `default_target_name` is that target.
- `mcp/handler.rs:485-486` (and `:646`, `:277`): every tool, resource and task name then goes to it, whole, with no check.

Failure: a group with the default `prefixMode` (`conditional`, `types/agent.rs:1950-1952`) holds `two` and `three`. A call to
`two_echo` is waiting on extAuthz when `two` is removed. Route policies saw target `two`, tool `echo`
(`mcp/mod.rs:863-885`, from the held backend). `serve` then sends tool `two_echo`, with the arguments meant for `two`, to
`three`, with `three`'s credential. `mcpAuthorization` runs later, on target `three`, so a rule that allows all of `three` lets it through.
With `prefixMode: never`, a tool only `two` had is sent to `three` under its own name.

This is new. Before the fix, local config refused the request: when the group shrinks, the last held position no longer
exists, `resolve_simple_backend_with_binds` gives `ServiceNotFound` (`proxy/mod.rs:1016-1020`) and `serve` returned it for the
whole request. (Exceptions: a last target that is stdio or names a shared backend.)

The existing code avoids this trap for conditions: it reads `is_multiplexing` before it drops conditioned-out targets
(`mcp/upstream/mod.rs:561-570`).

Sekisho isn't affected: it renders `prefixMode: always` (`crates/sekisho-gateway/src/render/mcp.rs:330`), so an unknown
prefix is refused (`mcp/handler.rs:488-498`), and its own target is always in the group (`render/mcp.rs:311`).

Fix: refuse when any held target is gone. It is smaller than the current code, and the "every target removed" case goes away:

```rust
held.targets.iter()
    .map(|t| current.find(&t.name).ok_or(ProxyError::ServiceNotFound))
    .collect()
```

Cost: a request in flight for a surviving server gets one 500, as it does today. If dropping is kept for that reason, keep
the held group's naming mode, or refuse when the drop leaves one target and `prefix_mode` isn't `Always`.

### 2. Minor: a changed target is still checked with the old group rules

The doc comment (`mcp/router.rs:250-252`) leaves added targets out because the group's rules are older than they are. The same is
true of a target that changed under the same name, and that one is used. In local config `mcpAuthorization` is copied onto the
route's backend reference (`types/local.rs:5751-5754`) and held from route selection.

Failure in Sekisho: one sync moves `github` to a new URL and adds `tools: [read]`. A `github_delete` call that chose its route
just before goes to the new URL, with the new token, under the old rules, which allow every tool (`render/mcp.rs:296-300`).
Neither config allows that call. It happened before the fix too, needs both edits at once, and the window on Sekisho's inner
route is short: no policy there waits on the network, only the request body does (`proxy/httpproxy.rs`, `set_protocol_cel_context`).

Suggested: accept it, and say so in the comment. Closing it means holding one snapshot of the whole group from route selection.

### 3. Minor: `should_passthrough` still has the defect

`mcp/router.rs:68-72` returns the held target's reference, and `make_backend_call` looks it up in the current store
(`proxy/httpproxy.rs:2650-2661`).

Failure: a group has one target, `two`, and no `mcpAuthentication`. A GET of `/.well-known/oauth-protected-resource` is waiting on
extAuthz when `one` is added ahead of `two`. Position 0 is now `one`, so the client gets `one`'s metadata, fetched with `one`'s
policies, and may sign in at the wrong authorization server. Address and credential still match each other, so no credential
goes to the wrong host.

Older behaviour, and unreachable in Sekisho: its MCP routes match exactly `/env/<name>/mcp` (`render/mcp.rs:131-133`), never a
well-known path. Leave it out of this patch, but don't describe the patch as covering the whole MCP path.

### 4. Minor: the lookup assumes an XDS backend's key is `namespace/name`

`mcp/router.rs:258-260` builds the key from the resource name. That is how local config stores backends
(`store/binds.rs`, `sync_local`), but XDS stores them under the message's own `key` (`store/binds.rs:2082-2084`), which the proto
keeps apart from `name` (`crates/protos/proto/resource.proto:187-191`).

Failure: a control plane that sends an MCP backend with another key gets a 500 on every MCP request, with no config change. The
bundled controller is safe: it uses `namespace/name` for MCP (`controller/pkg/syncer/backend/backend_plugin.go:425`), though not for
its model backends (`controller/pkg/agentgateway/translator/model_collections.go:614`). Sekisho uses local config only.
One line in the comment is enough.

### 5. Minor: no test shows that a removed target is dropped

`config_change_during_a_request_drops_a_removed_target` calls the removed target and checks that nothing arrives. It would pass
just the same if the whole request were refused. If dropping stays, add a call to `three` that must arrive with `for-three`,
and one with `prefixMode: conditional` (finding 1). If finding 1's fix is taken, rename this test.

## Does each intent hold?

| Intent | Holds? |
|---|---|
| Path, address and policies from one config | Yes. `spec`, the backend and `sub_backend_policies` are read under one lock guard (`mcp/router.rs:86-113`), and one reload is one write lock (`store/binds.rs`, `sync_local`). The token exchange's `resource` is part of those policies, so it matches the address called |
| Removed target dropped | Yes, with finding 1 |
| Group or every target removed: refused | Yes, with a 500 (`proxy/mod.rs:519`) |
| Added target not shown | Yes for a change after the backend was read. Between choosing the route and reading its backend (`proxy/httpproxy.rs:1014`, then `:1076`) an added target can still be held with older rules. Sekisho's rules only allow named targets, so it is refused there |
| No change, no difference | Yes for local config and the bundled controller; finding 4 otherwise |
| Small | Yes; finding 1's fix makes it smaller |

## What Sekisho renders

Covered. Targets are inline hosts sorted by name (`render/mcp.rs:90`), so they are keyed by position and could swap; matching by
name fixes that, and agentgateway refuses duplicate names (`types/local.rs`, "duplicate mcp target name"). The group's own key
comes from the route's name, `mcp-<env>-inner` (`render/mcp.rs:314`), not its position, so one environment's group can't become
another's. The group settings still taken from the held backend (`stateful`, `prefix_mode`, `failure_mode`, `sse_keep_alive`) are
constants in Sekisho. Holding them is right in general too: route policies already read the names by the held `prefix_mode`.

## Separate, older behaviour (not this patch)

- **Sessions outlive a move.** Session state is matched by target name only (`mcp/handler.rs`, `set_sessions`; `adopt` in
  `mcp/upstream/streamablehttp.rs:40-43`), so after a move the old server's session ID is sent to the new server, on any later
  request, race or not. For a target that is a `Service`, the pinned address is kept as well (`mcp/upstream/client.rs:57-67`), so
  by reading, the new policies' credential can go to the old address. Sekisho's targets are plain hosts, which are never pinned
  (`mcp/upstream/client.rs:81-88`); only the session ID crosses.
- **The hop from the public route to the inner one.** The hook's answer can be older than the inner route's config. That is by
  design (D309), and the exchange checks the URL again (D292).

## A simpler or safer design?

- **Hold everything from route selection** (addresses and policies too). Safest: one config for rules and targets, and D292's
  exchange refuses an old URL's token. But it has to carry resolved targets through `make_backend_call`: too large for a patch
  carried on a fork.
- **Key local targets by name instead of position.** Stops swaps, but a moved target still mixes old path and new address. Not enough alone.
- **Read again by name in `serve`** (this fix). The right size and place. Refusing instead of dropping makes it both simpler and safer.

A correction for `progress.md`: it says a server removed mid-request can turn a held target into another server. A removal alone was
refused, as finding 1 explains. A swap needs an added target too, or a last target that isn't keyed by position.
