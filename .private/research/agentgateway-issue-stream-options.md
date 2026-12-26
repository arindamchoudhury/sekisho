# Draft: agentgateway issue on `stream_options` (not posted)

Drafted 2026-12-06 for D298. **Will not be posted** (the user, 2026-12-26):
agentgateway doesn't accept AI-written issues or PRs. Kept for its analysis.

---

**Title:** Allow turning off the injected `stream_options.include_usage`
for hosts that refuse it (e.g. Mistral on Azure AI Foundry)

**Body:**

`process_completions_request` (`crates/agentgateway/src/llm/mod.rs`, the
same at v1.7.0, v1.8.1 and `main` 1511b6f9) sets
`stream_options.include_usage = true` on every streamed Chat Completions
request, for every provider, so that usage is reported. The translations
in `crates/llm/src/conversion/completions.rs` and `openai_compat.rs` do
the same.

Some upstreams validate request bodies strictly and refuse the field
with a 422:

```json
{"detail":[{"type":"extra_forbidden","loc":["body","stream_options","include_usage"],"msg":"Extra inputs are not permitted","input":true}]}
```

This has been reported for Mistral models deployed serverless on Azure
AI Foundry (`mistral-small-2503` at
`https://<hub>.services.ai.azure.com/openai/v1`), which is the API the
`azure` provider uses for Foundry deployments:

- NousResearch/hermes-agent#9705 (April 2026)
- BerriAI/litellm#11696 (June 2025)
- NeuralTrust/TrustGate#1059 (strips the field for non-OpenAI Foundry
  model families)

Mistral's own API documents no `stream_options` and has refused unknown
fields since 2024, though it accepted this one in a test on 2026-10-13
(hoornet/nives#107). Mistral sends usage on the last chunk without being
asked, so nothing is lost by not sending it there.

With the field forced, every streamed request to such a model fails,
while non-streamed requests work. One Foundry resource can serve both
kinds of model (GPT accepts the field), so a per-provider switch isn't
enough.

**What we'd like:** a supported way to not send `stream_options` for a
given model or provider, for example a field on `llm.models[]` and on a
backend's provider (`streamUsage: false`, say), leaving usage to the
provider's own reporting.

**Workaround today:** a `finalTransformation` on the model entry whose
CEL expression fails to evaluate removes the key, because
`apply_final_transformations` removes keys whose expression yields no
value (`eval_transformation_expression(...).ok()?`). That works but is
undocumented. If it's intended, documenting it (or allowing an
expression to return a value that means "remove") would also solve
this.

We haven't been able to reproduce the 422 ourselves (no Foundry
account); the reports above are the evidence.
