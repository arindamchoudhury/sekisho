# Shrinking the gateway config (research, 2026-12-09)

Question: at 3,000 environments a change is live after 4.9-7.2 s (median
5.2 s), over the 5 s design target (design risk 9). How could the rendered
config shrink? Done by an Opus subagent at high effort; the numbers are its,
spot-checked by Claude (repo unchanged, validate() runs at
`sekisho-server/src/app.rs:456` and `sekisho-gateway/src/agent.rs:108`, one
provider per model name at `snapshot.rs:165-197`, bench logs match).
Scratch: `C:\Users\arind\AppData\Local\Temp\agwshrink\` (`variants.rs`,
`bench.sh`, `bench1.log`, `bench2.log`, `shrink_breakdown.rs`); may be gone.

**Status: not planned.** The user asked "do we really need this" (2026-12-09)
and the answer was no for release 1: the old config keeps serving while a new
one loads, so a slow load delays a change and breaks nothing; docs/running.md
says changes can take longer than 5 s past about 1,500 environments. Revisit
if an install nears 1,500 environments, or when MCP servers are common (the
case below that is worse).

## Findings

- Size is not the cost. Compact JSON is 15% smaller and loads no faster
  (2.5 s either way). Dropping `id` and `requestHeaders` saves 1.4 MB, about
  60 ms. YAML anchors don't help (each alias is deserialised again).
- Cost is per object and per CEL expression. agentgateway compiles every CEL
  expression from scratch while parsing the YAML, with no cache
  (`crates/policy-core/src/expression.rs:47-56, 152-171`): about 25 µs for a
  short one, 45 µs for a long one. Each environment carries 13 (7 on the
  public MCP route, 6 on the inner one), and each remote server adds 6.
- Each model entry becomes its own backend with its own policies
  (`types/local.rs:4963-5191`): 15,000 entries take about 1.2 s; the same
  models as one entry each take 0.32 s. An https `baseUrl` adds per-entry
  TLS setup (~0.19 s for 3,000). `tokenize: true` on every provider
  (`render/mod.rs:320`) may start a blocking task per backend.
- "loaded config" is logged before routes and backends are stored
  (`state_manager.rs:261` vs `265-279`), so the e2e "3.4 s" leaves out a
  further 0.1-0.6 s. Route storage is quadratic per reload but minor
  (0.1-0.2 s at 6,000 routes).
- Sekisho validates the config twice before it reaches the gateway, about
  0.9 s each in a release build.

## Bytes per environment (3,000 environments x 5 models, block YAML)

5 model entries 1,272 B (matches 98, requestHeaders 56, provider 38, id 35,
name 27 each); public MCP route 1,138 B; inner route 1,200 B with no
servers, 4,377 B with two; shared parts 7.1 KB in all. Whole file 10.84 MB
(no servers), 20.37 MB (two servers); gzip 166 KB / 280 KB.

## Measured load (agentgateway alone, median of 3, includes the 250 ms watch delay)

| Config, 3,000 environments | Live after |
|---|---|
| empty | 0.27 s |
| model entries only (15,000) | 1.24 s |
| one entry per model | 0.32 s |
| MCP routes only, 0 servers | 1.50 s (0.53 s without CEL) |
| MCP routes only, 2 servers | 4.4-4.8 s (1.1 s without CEL) |
| whole config today, 0 servers | 2.5-2.7 s |
| whole config today, 2 servers | 5.9-6.6 s |

The e2e stack ran about 1.6x slower than agentgateway alone.

## Options

| | Change | Saves | Risk, decisions |
|---|---|---|---|
| A | One model entry per model, `matches` listing every environment that lists it | 2.5 MB; 2.65 -> 1.62 s | Low. Each model has one provider. The gateway still refuses an unlisted model. Drops the `<env>/<model>` id (nothing reads it). Unmeasured: request-time cost of a 3,000-entry `matches` list. D120/D110 (our call) |
| B | One public MCP route for all environments (path regex, environment from the path) | 3.4 MB; 1.62 -> 1.12 s with A | Medium-low. Regex vs `/env` precedence read at `agent.rs:2591-2608`, not tested; unknown environments reach the hook. D54 (our call) |
| C | Validate once (on the JSON value before writing YAML); the agent doesn't validate again | ~0.7 s on Sekisho's side | Low. Design 9.4 |
| D | MCP rules that don't name servers (4 per environment) | 2.0 MB at 2 servers; 4.1 -> 3.3 s | Medium: allow rules from different sets are OR'd (`http/authorization.rs` ~226-273), so servers with a tool allow-list need their own. D258 |
| E | Rules and the instructions transform as two top-level policies on the `inner` gateway, compiled once | 2.9 MB; 3.3 -> 1.64 s (2 servers) | High until tested: if they don't reach MCP backends, no rules means everything is allowed (`mcp/rbac.rs:53-56`). Needs an e2e test that an unlisted tool is refused. D258, D309 |
| F | Patch the fork to cache compiled CEL by text during a load | Most of the CEL cost (estimate) | Low in behaviour; one more patch (D310, the owner's) |

Rejected: compact JSON, anchors, dropping `id`/`requestHeaders`, shorter
names (about 0); one inner route for all environments, or a second gateway
sharded by environment (Sekisho's own target URL, the exchange audience
`urn:sekisho:mcp:<env>:<server>` and fixed route names are per environment;
D292, D257, D309).

Estimate, not measured end to end: A + B + C bring a change at 3,000
environments from 5.2 s to about 2-2.5 s. A, B, D and E each change an
"our call" decision and would need a new decision in design section 14.
