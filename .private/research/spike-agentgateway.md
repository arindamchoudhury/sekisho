# Spike: can Sekisho drive agentgateway?

**Date:** 2026-11-08. **agentgateway:** v1.7.0 (`cr.agentgateway.dev/agentgateway:v1.7.0`,
git `26f5aeb`), Docker Desktop on Windows.

This was a throwaway spike. The mock services were small Python scripts, not
Sekisho code, and none of them are kept in the repo. Only the findings are.

## Set-up

- **Mock model:** OpenAI-compatible, streams one chunk per second, reports
  usage at the end (1,000 input tokens plus one output token per chunk).
- **Mock Sekisho, HTTP:** answered agentgateway's `extAuthz` calls (allow or
  deny a key) and had an admin endpoint to revoke keys.
- **Mock Sekisho, gRPC:** an Envoy rate-limit service counting dollars per user,
  and an Envoy `ext_proc` service watching response streams. Both were built
  from agentgateway's own protos.
- **agentgateway:** configured by a local YAML file in a Docker volume, written
  the way Sekisho would write it, with model prices in an inline catalog
  ($3 per million input tokens, $15 per million output).

## Results

| # | Question | Result |
|---|---|---|
| 1 | Do new environment routes go live without a restart? | **Yes.** A new `/env/ml-team` route served traffic 1.1 s after the file changed; agentgateway reloaded 25 ms after the write |
| 1b | Does a reload disturb streams already running? | **No.** An unrelated change, and even removing the stream's own route, let in-flight streams finish. New requests to a removed route got 404 at once |
| 2a | Does revoking a key end a running session with `extAuthz` alone? | **No.** The next request was refused within 1 s (403), but the running stream continued 10 s to completion |
| 2b | Can Sekisho cut a running stream with `ext_proc`? | **Yes.** About 1 s after revocation the client's stream stopped (chunk 7 of 15). The client still saw HTTP 200 (headers were already sent) and no `[DONE]` marker. agentgateway also closed the upstream connection, so the model stopped generating |
| 3 | Dollar budgets for a user, computed from agentgateway's price catalog? | **Yes.** With a `remoteRateLimit` descriptor of `type: tokens` and `cost: int(llm.cost.total * 1000000.0)`, agentgateway calls the rate-limit service twice per request: before (cost 0, a pre-check) and after (the real cost). Charges were exact ($0.003045 and $0.0045). After $0.0135 of a $0.01 budget, the next request got 429; another user was unaffected. Streaming requests were charged too |
| 4 | How much latency do Sekisho's hooks add? | **Little.** Median per request: mock direct 1.1 ms, agentgateway alone 1.3 ms, plus `extAuthz` 1.9 ms, plus rate limit 2.0 ms, both 2.6 ms. So about 1.3 ms for both hooks, with naive Python mocks |

## What this means for the design

- **Keys:** use `extAuthz` for every request (keys, environment access, budget
  pre-check), and add `ext_proc` on streaming routes to end sessions within
  about a second of a revocation. Config reloads can't do this.
- **Budgets:** Sekisho implements the Envoy rate-limit service and receives
  exact USD costs from agentgateway's own price catalog. That covers per
  person, per environment (a second descriptor) and per key, all in dollars,
  which closes the gap with Obot.
- **Budget overshoot:** the request that crosses a budget is allowed, because
  it is charged after it finishes. Overshoot is bounded by one request per
  concurrent stream. Document it, or add an estimate-based pre-charge later.
- **Error messages:** the 429 from an exceeded budget had an empty body. Sekisho
  should make agentgateway return a useful message (check what the rate-limit
  response can carry, or use `extAuthz` for the budget refusal instead).
- **Config file is enough for a first release.** Reloads are fast and safe.
  xDS can wait until Sekisho manages many gateways.
- **Set `SESSION_KEY`.** Without it, agentgateway tries to write a generated
  session key back into its own config file (and failed here, read-only).

## Problems found

- **Stale upstream IPs in Docker (agentgateway v1.7.0).** After the mock model's
  container restarted on a new IP, agentgateway kept connecting to the old one
  (`Connection refused`, 503) for at least a minute, until agentgateway itself
  was restarted. This is upstream issue
  [#2810](https://github.com/agentgateway/agentgateway/issues/2810) (closed); the
  related change "Disable Hickory DNS cache" (#4302) merged on 2026-11-04,
  after v1.7.0. Sekisho's Docker mode should require the first release that
  includes the fix, and should be re-tested then. Kubernetes Services have
  stable IPs, so this is mainly a Docker issue.
- **`ext_proc` costs a round trip per chunk.** In `fullDuplexStreamed` mode
  Sekisho sees and echoes every chunk. Latency per chunk wasn't measured; a real
  Sekisho would answer from an in-memory revocation set, not a lookup per chunk.

## Not tested

- xDS control plane (config file only)
- Signed-in users (JWT) instead of bearer keys; the mechanism is the same, keyed
  on `jwt.sub`
- Per-environment pooled budgets (one more descriptor; same mechanism)
- The MCP hook (`ext_mcp`), credential provider, and token exchange
- Behaviour with several gateway replicas
- A real model provider and a real coding agent (Claude Code)
