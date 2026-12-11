# Notes: agentgateway MCP `Host` header with local config (not posted)

Gathered 2026-12-08. **These are facts to write from, not issue text.**
agentgateway's CODE_OF_CONDUCT.md (Generative AI Policy) says not to
generate issues, comments or PR descriptions with AI, and its issue
template has a box confirming a human wrote them. Write it yourself, and
mention the AI help with the investigation if you think it non-trivial.

## What was seen (v1.8.1, local file config, e2e stack)

| Target `mcp.host` | `Host` the server got | Expected |
|---|---|---|
| `http://mock-model:8000/mcp/…` | `mock-model` | `mock-model:8000` |
| `http://172.19.0.4:8000/mcp/…` | `127.0.0.1:3000`, the client's | `172.19.0.4:8000` |

## Smallest reproduction

A local config with two MCP targets pointing at one server that echoes
request headers, once by hostname and once by IP, both on port 8000; call
a tool on each and compare `Host`. (Not run standalone: seen through
Sekisho's two-route config. Run the standalone one before posting.)

## From the code (v1.8.1; `main` 15c85f54 has the same `apply_auto_hostname`)

- `mcp/upstream/mod.rs`, `IncomingRequestContext::apply`: copies incoming
  headers and puts the incoming authority on the upstream URI.
- `proxy/httpproxy.rs`, `apply_auto_hostname`: replaces it with
  `Target::Hostname`'s name, without the port; for an address target it
  leaves the incoming one.
- Explicit `hostRewrite: Auto` keeps the target's own authority (PR 1864),
  but `TrafficPolicy::HostRewrite` is only built from xDS
  (`types/agent_xds.rs`): local config can't set it. That explicit mode
  keeping the port is read from the code, not tested.

## Earlier reports

- Issue 1851, MCP upstream propagating the incoming `Host` (closed).
- PR 1852 (closed) and PR 1864 (merged 2026-05-19), the hostRewrite fix.
- Issue 1860, `hostRewrite: None` for MCP (closed).
- No open issue found for the local-config or port case (keyword search).

## Possible asks

Either honour the target's authority by default for MCP targets (port
included, addresses too), or let local config set `hostRewrite`.
