### Task 6: Render agentgateway configuration

**Files:**
- Create: `crates/sekisho-gateway/{Cargo.toml,schema/agentgateway-v1.7.0.config.schema.json}`, `src/{lib,snapshot,render}.rs`, `tests/render.rs`, `tests/golden/basic.yaml`

**Interfaces:**
- Consumes: Tasks 3–4 store reads, `SecretBox`.
- Produces:
  - `HookTargets { authz_http: String, grpc: String }` (`host:port` as agentgateway reaches Sekisho)
  - `RenderOptions { fail_open_authz: bool, fail_open_ratelimit: bool, fail_open_extproc: bool, bare_route: bool }` (`Default` = all `false`). `bare_route` adds a hook-free `/bare/openai` route for the first environment, used only by the e2e latency test
  - `validate(yaml: &str) -> Result<(), Vec<String>>`: checks the YAML against the vendored schema; returns the error messages
  - `ModelRoute { format: ApiFormat, provider: ProviderName, kind: ProviderKind, base_url: Option<String>, api_key: String, models: Vec<ModelName> }`
  - `EnvRoutes { env: EnvName, routes: Vec<ModelRoute> }`
  - `PricedModel { provider: ProviderName, kind: ProviderKind, model: ModelName, input: MicroUsd, output: MicroUsd }`
  - `GatewaySnapshot { environments: Vec<EnvRoutes>, priced_models: Vec<PricedModel>, hooks: HookTargets }`
  - `build_snapshot(&Store, &SecretBox, &HookTargets) -> Result<GatewaySnapshot>`
  - `render(&GatewaySnapshot, &RenderOptions) -> String` (YAML)
- Rendering rules:
  - One bind on port 3000 with listener `sekisho`.
  - Per environment and format, one route named `<env>-<format>` with `pathPrefix: /env/<env>/<format>`.
  - Policies on each route:
    - `extAuthz` (HTTP, `host: <authz_http>`, `includeRequestHeaders: [authorization]`, `failureMode: deny`);
    - `remoteRateLimit` (`host: <grpc>`, `domain: sekisho`, `failureMode: failClosed`, one descriptor `type: tokens`, entries `env = '"<env>"'` and `credential = request.headers["authorization"]`, `cost: int(llm.cost.total * 1000000.0)`);
    - `extProc` (`host: <grpc>`, `failureMode: failClosed`, `requestBodyMode: none`, `responseBodyMode: fullDuplexStreamed`);
    - `urlRewrite.path.prefix: /`.
  - One `ai` backend per route:
    - `anthropic`, `openAI` or `gemini` provider for those kinds; `custom` with `providerOverride: <provider name>` and `formats: [{type: completions}]` plus `hostOverride` from `base_url` for `OpenAiCompatible`;
    - backend `backendAuth.key` set to the provider API key;
    - backend `authorization.rules: [{require: 'llm.requestModel in [...]'}]`.
  - `config.modelCatalog` gets one inline entry per priced model, under its provider name (`custom`) or kind key. Rates are USD strings (micro-USD ÷ 1e6).
  - Client credentials are stripped before the backend, so the upstream request
    carries only the provider key. Render whatever agentgateway v1.7.0 needs
    for this (for example `requestHeaderModifier.remove` for `x-api-key` and
    `api-key`). Task 12's `sekisho_token_never_reaches_provider` is the gate.
  - Fail-open options switch `failureMode` to `allow` (extAuthz) or `failOpen`
    (rate limit and ext_proc).
  - Output is deterministic: sorted by environment, then format.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn basic_matches_golden_and_schema() {
    let yaml = render(&fixtures::basic(), &RenderOptions::default()); // data-team: OpenAiCompatible "mock" provider, model mock-model priced 3/15 USD per 1M
    assert_eq!(yaml, include_str!("golden/basic.yaml"));
    assert_eq!(validate(&yaml), Ok(())); // jsonschema Draft 2020-12 over schema/agentgateway-v1.7.0.config.schema.json
}
#[test] fn hooks_fail_closed_by_default() {
    let y = render(&fixtures::basic(), &RenderOptions::default());
    assert!(y.contains("failureMode: deny") && y.matches("failureMode: failClosed").count() == 2);
}
#[test] fn fail_open_option_switches_modes() {
    let y = render(&fixtures::basic(), &RenderOptions { fail_open_authz: true, ..Default::default() });
    assert!(y.contains("failureMode: allow") && !y.contains("failureMode: deny"));
}
#[test] fn env_without_models_renders_no_routes() {
    let y = render(&fixtures::with_empty_env(), &RenderOptions::default());
    assert!(!y.contains("/env/empty/")); assert_eq!(validate(&y), Ok(()));
}
#[test] fn mutation_is_rejected_by_schema() { // proves the schema check bites
    let y = render(&fixtures::basic(), &RenderOptions::default()).replace("failureMode: deny", "failureMode: maybe");
    assert!(validate(&y).is_err());
}
```

- [ ] **Step 2: Run** `cargo test -p sekisho-gateway --test render` — Expected: FAIL.
- [ ] **Step 3: Implement** `render` by building `serde_json::Value` and serialising to YAML with `serde_yaml_ng`. Vendor the schema from agentgateway's `schema/config.json` at tag `v1.7.0`. Write the golden file from the first green run, then review it by hand against the spike's config.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-gateway` — `feat(gateway): render agentgateway config`.

