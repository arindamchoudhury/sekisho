# Brief: a config change during an MCP request (the fork)

Repository: `C:\Users\arind\Projects\agentgateway-sekisho`, branch `sekisho/v1.8.1`, base `ac3c24da`,
uncommitted. Diff: `gateway-race-package.diff` beside this file. Changed: `crates/agentgateway/src/mcp/router.rs`
and `mcp/mcp_tests.rs`.

## The defect

`proxy/httpproxy.rs` clones a route's `McpBackend` when it selects the route. Route policies then run
(extAuthz and others wait on the network). `App::serve` afterwards reads the store again and resolves, from
the config of that moment, each held target's address (by reference) and its policies, token exchange
included. If the config changed in between, a held target mixes two configs:

- its path is old and its address and token are new (seen in Sekisho's e2e
  `a_gateway_on_an_old_config_gets_no_token_for_a_server_that_moved`, which D292 rules out);
- local config keys a target's backend by position (`mcp/<group>/<idx>`), so a target added in the middle
  makes a held target resolve to another server, with that server's credential. Sekisho sorts targets by name;
- a group removed mid-request still gets the call.

## The fix's intent

- Path, address and policies of each target come from one config, the one read in `serve`.
- A removed target or group: the request is refused (fail closed; first "dropped", changed by the judge).
- An added target isn't shown to this request: its group policies (`mcpAuthorization`) are older than it.
- With no config change, nothing behaves differently, under local config or XDS.
- As small as it can be: this is a patch carried on a fork of v1.8.1.
