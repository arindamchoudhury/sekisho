### Task 2: Spike: request IDs, the hook's headers and the trace channel

Three facts later tasks rely on can't be read from source with
certainty. Prove them against the pinned gateway, in WSL2, before Task 4.
No production code changes; the mock gains an OTLP sink. (The hard-cap
spike of D284 moves to plan 6b with the hard caps.)

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (an OTLP/gRPC and
  OTLP/HTTP sink in the mock: `:4317`, `POST :8000/v1/traces`, recording
  request headers and each span's attributes; `GET /_otlp/received`)
- Create: `crates/sekisho-e2e/tests/spike_plan6.rs` (kept as regression
  checks for agentgateway bumps), `.private/research/spike-plan-6.md`
  (the answers; committed apart from the code)
- Modify: `.claude/skills/working-with-agentgateway/SKILL.md` (the facts
  proven, in its table)
- Docs: none (nothing anyone sees changes)

**Questions, each with its exit criterion:**

1. **Request ID.** Is `extproc.sekisho_request` set on the model route,
   the MCP public route, the MCP inner route (D309) and the A2A routes,
   readable in span `attributes` and rate-limit descriptors, and the same
   on both MCP hops? Which hop's stream guard sees the server's real
   status (D262)? *Exit:* a table of route × (present, same as the other
   hop, sees the real status). If the inner route lacks it, Task 7 records
   from the guard that has it and Task 16 joins MCP traces by the public
   route only.
2. **Headers to `extAuthz`.** With `includeRequestHeaders` adding
   `user-agent`, `x-sekisho-tool`, `x-claude-code-session-id`,
   `session-id`, `x-forwarded-for` and `traceparent`, and
   `addRequestHeaders` `x-sekisho-peer` from `source.address`: does the
   hook receive each; is a client's own `x-sekisho-peer` overwritten; does
   a descriptor entry built from an absent header drop the charge (D228),
   and which CEL form gives a default instead? *Exit:* the exact strings
   Task 4 and Task 6 render, passing `validate.sh`.
3. **Trace channel.** With `frontendPolicies.tracing` pointing at the
   sink (`protocol: grpc`, then `http`), `policies.backendAuth.key` set,
   `randomSampling: true`, `parentNotSampled: true` and `attributes:
   {sekisho.request_id: extproc.sekisho_request}`: does the sink get the
   `authorization` header, one request span per request (also when the
   client sends `traceparent: 00-…-00`) carrying the attribute, with
   child spans flushed beside it? Does `traceparent` reach the hooks, and
   is its trace ID the span's? *Exit:* if `backendAuth` doesn't reach the
   channel, stop and tell the owner before Task 16 (the fallback, the
   deprecated `config.tracing.headers`, loses `parentNotSampled`).

- [ ] **Step 1:** Write the sink and three `spike_*` tests asserting what
  Tasks 4, 6, 7 and 16 assume; run them once on a fresh stack in WSL2.
- [ ] **Step 2:** Write `spike-plan-6.md` with each answer, the rendered
  config that worked and its `validate.sh` result. Correct this plan's
  later tasks where an answer differs, and say so in the ledger.
- [ ] **Step 3:** Ask, then commit `test(e2e): spike request IDs, hook
  headers and the trace channel for plan 6` (sink, tests, skill table);
  the note in its own `docs(plan)` commit.

---

