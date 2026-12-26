# Review: config change during an MCP request (correctness and regressions)

Reviewed: the uncommitted diff on `sekisho/v1.8.1` (base `ac3c24da`), by reading only. Nothing was built or
run, so whether it compiles and whether the five new tests pass is not checked here. Rust paths are under
`crates/agentgateway/src/`, Go paths under `controller/pkg/`.

**Counts: 0 Critical, 1 Important, 3 Minor.**

For Sekisho's own use (local config, named routes, `prefixMode: always`) the fix is correct and I found no
regression. The Important finding is under XDS, which the brief covers ("under local config or XDS").

## Important

### I1. An MCP `XBackend` is stored under another key: every request is refused, or goes to another backend

`current_targets` looks the group up as `"{namespace}/{name}"` (`mcp/router.rs:259`). XDS stores a backend
under the key the controller sends, not under its name (`store/binds.rs:2082`). For most backends the two are
equal (`syncer/backend/backend_plugin.go:424`: `be.Namespace + "/" + be.Name`), but not for an `XBackend`:

- `syncer/backend/xbackend.go:84`: the key is `InternalTypedBackendKey(group, kind, ns, name)`, that is
  `gateway.networking.x-k8s.io/XBackend/default/external-mcp`, and the name is `default/external-mcp` with
  kind `XBackend`. The golden file `agentgateway/translator/testdata/backends/xbackend-mcp.yaml` shows both.
- `ResourceName`'s `Display` leaves the kind out (`types/agent.rs`, `impl Display for ResourceName`).

Failures, with no config change at all:

1. `XBackend default/external-mcp`, protocol MCP: the lookup misses, so every request reaching `serve` gets
   `ServiceNotFound` (500). It worked before, since the route's reference uses the full key
   (`agentgateway/plugins/reference_indexes.go:402`).
2. An `AgentgatewayBackend` (MCP) with the same namespace and name: the lookup finds that one instead. An
   XBackend's only target is named after the XBackend (`xbackend.go:88`), so if the other backend has a target
   of that name, the XBackend's route calls the other backend's server, with that target's inline policies
   (credentials included), under the XBackend's group policies. If it has none: 500. The controller keeps such
   pairs apart on purpose (`testdata/backends/xbackend-key-collision.yaml`, hosts `victim` and `attacker`).

Scope: `EnableXBackend` is off by default (`controller/api/settings/settings.go:184`) and Sekisho uses local
config, so Sekisho isn't hit. It would be Critical for a fork whose users enable XBackend.

Fix: look up by the key the route resolved, not by a name rebuilt from the backend. The key is at hand in
`proxy/httpproxy.rs` `resolve_backend` (`BackendReference::Backend(key)`); carry it on `RouteBackend` to
`serve`. Falling back to the held backend on a miss is not a fix: it reopens the removed-group case and
doesn't help failure 2. If the smaller patch is kept on purpose, say in the comment that it holds for local
config only.

## Minor

### M1. Two targets, one removed, default prefix mode: the call goes to the target that is left

`UpstreamGroup::new_for_request` derives multiplexing from the number of targets it is given
(`mcp/upstream/mod.rs:561-563`), now the number after the drop. With `prefixMode: conditional` (the default),
going from two targets to one sets `default_target_name`, and `parse_resource_name` then sends any name to
that target without checking a prefix (`mcp/handler.rs:485`; same for resource URIs at 646 and task IDs at 277).

Failure: targets `two` and `three`, a `tools/call` for `two_echo`, `two` removed while extAuthz answers.
Server `three` receives a call to tool `two_echo` with the arguments meant for `two`. Route policies saw
`mcp.tool.target == "two"`, because their MCP context comes from the held targets (`httpproxy.rs:119`).
Under XDS this is new: before, the request was refused (a static `two`, its backend gone) or still went to `two`
(a Service). Under local config the old
code also reached `three`, by position.

Minor because the same stale call sent just after the change does the same, `mcpAuthorization` is evaluated
again against the new target, and Sekisho always prefixes (`crates/sekisho-gateway/src/render/mcp.rs:330`).
The removal test uses `McpPrefixMode::Always`, so it doesn't show this. Fix if wanted: refuse when the drop
takes a group from several targets to one in conditional mode.

### M2. The well-known passthrough still mixes two configs

`httpproxy.rs:2649-2670` runs before `serve`. `should_passthrough` returns the held single target's backend
reference, which is then resolved in the current store.

Failure: a local group with one target `two` (`mcp/<group>/0`), no `mcpAuthentication`; during route policies
the config becomes `[added, two]`. A `GET /.well-known/oauth-protected-resource` now goes to `added`, with
`added`'s inline policies and credential, and its metadata is returned as `two`'s. Not a regression, and only
well-known GET and OPTIONS requests are affected. In Sekisho the first target is always its own server, so
position 0 doesn't move. The brief's "path, address and policies from one config" doesn't hold here.

### M3. A group's own key can be positional too

An inline route backend is stored as `<listener>/<ns>/<route name>/backend<idx>` (`types/local.rs:5664`,
`5699`), and an unnamed route is called `route<idx>` (`5662`).

Failure: two unnamed routes, each with an MCP backend holding a target named `github`; a route is inserted
before them while a request to the first is in extAuthz. The first route's old key now names another group,
`current.find("github")` succeeds, and the request goes to that group's server with its credential, under the
first route's authorization. Not a regression (the old code mixed the same way), and Sekisho names its routes
(`mcp-<env>-inner`), so it isn't hit. The doc comment on `current_targets` should say it relies on the
group's key being stable.

## Checked, no finding

- **Local keys.** `sync_local` stores every backend under `Backend::name()`, which is `"{namespace}/{name}"`,
  the same string as `Display`. That covers top-level backends, inline route backends, listener routes, route
  groups, the simplified `mcp:` section (`/mcp`) and its endpoints (`/mcp:<path>`). Names holding `/` agree too.
- **Unstored backends.** None can be MCP: inline references become `Opaque`, `SimpleBackend` has no MCP
  variant, tunnels refuse MCP, and `serve` has one caller (`httpproxy.rs:2909`).
- **Other XDS backends.** An `AgentgatewayBackend`'s key equals its name.
- **Locks.** One binds read guard, passed down (`resolve_simple_backend_with_binds(.., Some(&binds))`), so no
  re-entrant read; `BindStore::backend` takes no lock; the guard is dropped at the end of its block, before
  any await. Taking the discovery lock inside it is not new.
- **Atomic updates.** `sync_local` holds one write guard from the first insert to the last removal, and the
  XDS `handle` holds one for the whole batch. A request never sees a half-applied local config. Services are a
  separate store and a separate write, as before.
- **Conditions and CEL.** The condition comes from the current target and is registered before the body is
  buffered, so a new condition that reads the body works. `all_targets_conditioned_out` is unaffected.
- **Empty groups.** An empty held group stays allowed and reaches the existing `failOpen`/`NoBackends` logic.
- **Duplicate names.** Local config refuses them (`types/local.rs:1852`) and the controller removes them
  (`dedupeMCPTargets`), so `find` returning the first match changes nothing.
- **Errors.** `ServiceNotFound` and `InvalidBackendType` both give 500, the statuses the resolve step already
  used for a missing backend.
- **Cost.** One key allocation and one map lookup per request, plus a name search per target, quadratic in the
  targets of one group and under the read lock; negligible for tens of targets.
- **No config change.** Apart from I1, the same `Arc<McpTarget>`s come back in the same order, so nothing
  differs.
