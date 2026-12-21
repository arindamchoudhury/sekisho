# Plan 6, task 2 report: spike on request IDs, the hook's headers and the trace channel

Status: DONE. No blocking finding: `policies.backendAuth` reaches the trace channel, so Q3 was not stopped.
Pinned gateway `agentgateway-sekisho:1.8.1-2@sha256:60c48ac6…1de5`, tested in WSL2. Nothing committed.
Full detail: `.private/research/spike-plan-6.md`.

## Answers

### Q1: request ID (`extproc.sekisho_request`)

| Route | ID present | Same as other hop | Sees the server's real status |
|---|---|---|---|
| Model `internal/llm:request` | yes (span attribute; every descriptor of both RLS calls) | n/a | n/a |
| MCP public `default/mcp-<env>` | yes, distinct per request | inner has none | yes (ext_proc response phase shows 401, D262) |
| MCP inner `default/mcp-<env>-inner` | no (no ext_proc there) | no | no guard (span status shows 401) |
| A2A call `default/a2a.<env>.<agent>` | yes | n/a | n/a |
| A2A card `...card` | no (directResponse, no ext_proc) | n/a | n/a |

Both MCP hops are one trace (inner span: same trace ID, parent = the public hop's outbound `Http`
span; named after the MCP method; no `sekisho.request_id`). extAuthz's answers are span attributes
too (`extauthz.person`, `extauthz.subject`), on every route except the inner hop.
Code reading: today's real hooks (`sekisho-hooks/src/extproc.rs`) set `sekisho_request` on the model
route only.

### Q2: headers to extAuthz

- The hook receives all six (`user-agent`, `x-sekisho-tool`, `x-claude-code-session-id`,
  `session-id`, `x-forwarded-for`, `traceparent`) on the model, MCP public and A2A call routes.
- `x-sekisho-peer` from `source.address` is the connection IP (no port) and overwrites a client's
  copy for the hook.
- Absent header: the whole descriptor is dropped (D228 holds). Defaults that work:
  `default(request.headers["x"], "")`, `"x" in request.headers ? request.headers["x"] : ""`,
  `default(extauthz.tool, "unknown")`, `default(request.headers["x-forwarded-for"], source.address)`.
- `x-sekisho-tool` is removed by the existing transformation before descriptors, so
  `request.headers["x-sekisho-tool"]` always drops; the tool must come from the hook's answer
  (`metadata: tool: response.headers["x-sekisho-tool"]`, read as `extauthz.tool`).

Strings that passed `validate.sh` (rendered as `$$` in the file):

```
addRequestHeaders: {"x-sekisho-env": "request.path.split(\"/\")[2]",
  "x-sekisho-model": "llm.requestModel", "x-sekisho-peer": "source.address"}
metadata: {key: response.headers["x-sekisho-key"], person: response.headers["x-sekisho-person"],
  tool: response.headers["x-sekisho-tool"]}
includeRequestHeaders: ["authorization","origin","user-agent","x-sekisho-tool",
  "x-claude-code-session-id","session-id","x-forwarded-for","traceparent"]
```

### Q3: trace channel

- `backendAuth.key` arrives as `authorization: Bearer <key>` on gRPC and HTTP (`/v1/traces`).
- One request span per request, also with client `traceparent …-00` (`parentNotSampled: true`;
  hooks then get `-01`), with `sekisho.request_id` on every model and MCP-public span.
- Hooks' traceparent has the span's trace ID (span ID differs).
- Child spans `ExtAuthz`, `Llm`, `Http`, `Mcp` flush with the request span; `ExtProc` and the
  end-of-request `RateLimit` are mostly missing (race). Export batches about 5 s. The exporter sends
  uncompressed protobuf. Unrouted requests also get a span (`unknown`).
- Rendered block: `frontendPolicies.tracing {host, protocol, path, policies.backendAuth.key,
  randomSampling: true, parentNotSampled: true, attributes {sekisho.request_id:
  extproc.sekisho_request}}`; passes `validate.sh` (also proven to reject an unknown field).

## Differences from the plan, and corrections

**Task 4** (render). The plan's e2e step "a client's forged `x-sekisho-peer` is overwritten" is true
for the hook only. The forged value still reaches ext_proc, the provider, the MCP server and the A2A
agent, and descriptors read it. Proposed wording: "add `x-sekisho-peer` to the transformation
`remove` lists of the model, MCP public and A2A call routes; the e2e test sends a forged
`x-sekisho-peer` and asserts the hook is shown the real address and the provider, MCP server and
agent receive none." Render the include/add/metadata strings above. Also keep `x-sekisho-env` before
`:path` in `transformations.request.set` (key order matters; use `preserve_order` where the map is
built).

**Task 6** (descriptors). "Each with Task 2's default" means: every new entry is written as
`default(<expr>, "")` (`user_agent`, `session`, `tool_version`), and `tool` as
`default(extauthz.tool, "unknown")` fed by the hook's `metadata` mapping, not from
`request.headers["x-sekisho-tool"]` (removed before descriptors). Without a default the descriptor,
and its charge, is silently dropped (D228).

**Task 7** (records). "The guard Task 2 found sees the server's status writes the record" is
right for MCP only if it is the public hop's guard (the inner hop has none), and that guard (and
the A2A call guard) must be taught to set `sekisho_request`: today only the model branch does. A2A
`admit` runs in extAuthz, before any ext_proc ID exists, so it can't carry the ID: either extAuthz
makes the ID and returns it as metadata (readable as `extauthz.*` in spans and descriptors, and then
the card route has one too), or the record is written by the guard. Proposed wording: "the request
ID is made in extAuthz for MCP and A2A (a header the hook answers, mapped to metadata), or by the
public-hop and A2A-call guards setting `sekisho_request`; the MCP record is written by the public
hop's guard, the only place that sees the server's real status; the inner hop and card route write
nothing."

**Task 16** (OTLP receiver). Join MCP traces by the public request span (or trace ID); inner spans
carry no `sekisho.request_id` and are named after the MCP method, so the filter "spans with
`sekisho.request_id` or the request span's name" works for model, MCP public and A2A call. Don't
depend on `ExtProc` or end-of-request `RateLimit` child spans. Receiver: plan for uncompressed
protobuf by default (gzip is optional, accept both); allow about 5 s of batching before joining;
unrouted requests produce `unknown` spans to ignore.

## Files changed (all uncommitted)

- `crates/sekisho-testkit/{Cargo.toml,build.rs,proto/**,src/otlp.rs,src/lib.rs,src/main.rs,src/stand_in_hooks.rs}`: OTLP sink (gRPC :4317, HTTP :8000), RateLimitService stand-in, `/_seen` DELETE, `{n}` counter.
- `crates/sekisho-e2e/tests/spike_plan6.rs` (new), `crates/sekisho-e2e/Cargo.toml` (serde_json `preserve_order`), `Cargo.lock` (new edges between existing packages only).
- `e2e/docker-compose.yml`: profile `spike` (services `spike-mock`, `agentgateway-spike`, volume `spikecfg`).
- `.private/research/spike-plan-6.md` (new).
- `.claude/skills/working-with-agentgateway/SKILL.md`: five rows (set order, descriptor forms, tracing channel, MCP request IDs, headers to extAuthz).

## Results (WSL2)

- `spike_plan6`: 3 passed, 0 failed (about 50 s, fresh stack, `down -v` after).
- `cargo fmt --check` ok; `cargo clippy -p sekisho-testkit -p sekisho-e2e --all-targets --locked -- -D warnings` ok; `cargo test -p sekisho-testkit --locked` all pass.
- `validate.sh`: all four rendered configs `VALID`; a broken copy fails.
- `pin-versions.sh --lock --since HEAD`: 0 new crates.io packages, 0 break the 14-day rule.

## Concerns

- The stand-in config is a hand-assembled copy of the production shapes; Task 4's real renderer must re-check with the real hooks.
- Mock change and the other e2e suites: none uses the stand-in hooks (only the testkit's own `tests/stand_in_hooks.rs`, which passes). The base-stack mock containers gain an unused gRPC listener on 4317 (no host port) and skip `/v1/traces` in their request log. The spike services sit under compose profile `spike`, so `up -d --build --wait` ignores them. I did not run the other e2e suites.
- `sekisho-e2e:dev` was rebuilt in WSL (offline vendor path not needed).
- ExtProc child spans exported for about 1 request in 6: flaky for anything that wants them.

## Fix round 1

Note on touched files: `.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md` was edited by
the controller ("Left by Task 2" notes under Tasks 4, 6, 7 and 16), not by me; I did not edit it, and
`progress.md` was also changed by the controller.

**Important (spike tests run in every `make e2e`): kept, with the two races fixed.**
- `spike_request_ids`: the rate-limit calls are now polled (`seen_when("rls", >= 2)`, 15 s) instead
  of read right after `model_call`. The MCP 401 guard record is polled the same way.
- `spike_trace_channel`: hook records are matched to the sink's spans by trace ID (each hook trace
  must be one of the three request spans' traces, three distinct traces, three records per hook), not
  by position with `zip`. The fixed 7 s sleep is replaced by polling until each model request span
  has its `ExtAuthz` and `Llm` children (new `has_child`).
- Remaining fixed sleeps: only the 500 ms settle after the gateway answers its readiness probe in
  `apply` (not a result-bearing assumption). Reads of `authz` and the stream guard's request-headers
  records are not racy: the hook has them before the client has its answer.

**Minors.**
1. Claims now asserted: the forged `x-sekisho-peer` reaches ext_proc (request-headers phase on the
   model, MCP public and A2A routes); the exporter sends no `content-encoding` or `grpc-encoding`
   (both protocols); "every descriptor" is now every charge descriptor (each descriptor with an `env`
   entry carries exactly one `request` entry equal to the span's ID, in both calls). Reworded:
   the "5 distinct IDs" check (test comment, note, report: shows one guard stream per request, the
   stand-in numbers them); the reversed `set` order giving 404 (note and skill: seen while building,
   with the keys sorted every model call answered 404; the spike's model calls depend on the right
   order, but there is no separate test of the wrong one); "ExtProc exported for about 1 request in 6"
   (note and skill: one run).
2. Skill row now says "tested with `path: /v1/traces` on both"; the note says whether HTTP works
   without it was not tested.
3. Done above.

**Plan's "Left by Task 2" paragraphs: sentences to change.** Only one is affected: in Task 16's
paragraph (plan line 1340), change "(exported for about 1 request in 6)" to "(exported for about 1
request in 6 in one run)". The Task 4 paragraph's claim that a forged copy reaches ext_proc, the
provider, the MCP server and the agent is now asserted by the test, so it stands. No other sentence
changes.

**Final results (WSL2, fresh stack, `down -v` after).** `spike_plan6` 3/3 passed, twice in a row
(37 s and 36 s); `cargo fmt --check` clean; `cargo clippy -p sekisho-testkit -p sekisho-e2e
--all-targets --locked -D warnings` clean. No containers left.
