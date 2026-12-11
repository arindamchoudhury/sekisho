### Task 1: Client APIs, reach and host APIs

**Files:**
- Modify: `crates/sekisho-core/src/formats.rs`, `crates/sekisho-core/src/lib.rs`
- Create: `crates/sekisho-core/src/presets.rs`
- Test: unit tests in both files

**Interfaces:**
- Consumes: `ApiFormat`, `ProviderKind`, `EnvName` (plan 1).
- Produces (`sekisho_core::formats`):
  - `ClientApi::{Messages, ChatCompletions, Responses, Gemini}`, with `as_str` `messages` / `chat_completions` / `responses` / `gemini`, and `described()`: `Anthropic Messages API` / `Chat Completions API` / `Responses API` / `Gemini API`.
  - `ClientApi::of_route(path: &str) -> Option<ClientApi>`: the client's full path (no query) when it is exactly a model endpoint that `MODEL_ROUTE_RULE` admits. `count_tokens` is `Messages`; Gemini's `countTokens` is `Gemini`. The environment segment must parse as an `EnvName`.
  - `ApiFormat::client_apis(self) -> &'static [ClientApi]`: Anthropic `[Messages]`, OpenAi `[ChatCompletions, Responses]`, Gemini `[Gemini]`.
  - `is_claude(kind: ProviderKind, model: &str) -> bool`: the matching rules in Global Constraints (always true for Anthropic, false for the others).
  - `reaches(api: ClientApi, kind: ProviderKind, model: &str) -> bool`: the reach table.
  - `reaches_format(format: ApiFormat, kind: ProviderKind, model: &str) -> bool`: every API of the format reaches the model.
  - `HostApi::{ChatCompletions, Messages, Responses}` (`as_str` `chat_completions` / `messages` / `responses`, `parse`); `HostApiPath { api: HostApi, path: Option<String> }`; `HostApis`, whose `HostApis::new(Vec<HostApiPath>) -> Result<HostApis, String>` enforces the rules in Global Constraints and sorts by API (chat, messages, responses). Also `HostApis::chat_only()`, `iter()` and `get(HostApi) -> Option<&HostApiPath>`.
- Produces (`sekisho_core::presets`): `HostPreset { id, name: &'static str, base_url: Option<&'static str>, apis: &'static [(HostApi, Option<&'static str>)], catalog_key: Option<&'static str> }`; `PRESETS: [HostPreset; 12]` in the table's order; `preset(id: &str) -> Option<&'static HostPreset>`; `HostPreset::host_apis(&self) -> HostApis`.
- `ProviderKind::formats()` stays until Task 4 removes it.

- [ ] **Step 1: Write the failing tests**

```rust
// formats.rs
#[test] fn routes_are_classified_exactly() {
    // Some: /env/team-a/anthropic/v1/messages → Messages; …/messages/count_tokens → Messages;
    //   /env/team-a/openai/v1/chat/completions → ChatCompletions; …/openai/v1/responses → Responses;
    //   /env/team-a/gemini/v1beta/models/gemini-2.5-pro:generateContent | :streamGenerateContent
    //   | :countTokens, and v1 and v1alpha → Gemini.
    // None: /env/team-a/openai/v1/models, …/v1/embeddings, …/anthropic/v1/messages/batches,
    //   …/anthropic/v1/chat/completions, …/openai/v1/messages, …/openai/v1/responses/compact,
    //   gemini path on the openai segment, …/gemini/v1beta/models/a/b:generateContent,
    //   …/gemini/v2/models/m:generateContent, trailing slash, doubled slash, %2F in any segment,
    //   /env/Team-A/…, /env/-a/…, /env/a..b/../…, /env/<64 chars>/…, /env, /env/team-a, /bare/openai/v1/chat/completions.
}
#[test] fn reach_follows_agentgateway() {
    // Responses: Anthropic/claude-x false; Azure/claude-sonnet false, Azure/CLAUDE-x false, Azure/gpt-5 true;
    //   Bedrock/us.anthropic.claude-sonnet-4-5-v1:0 true; OpenAiCompatible true; Gemini true; OpenAi true.
    // Gemini: true only for ProviderKind::Gemini. Messages and ChatCompletions: true for every kind.
}
#[test] fn a_format_reaches_a_model_through_every_api() {
    // reaches_format(OpenAi, Anthropic, "claude-sonnet-4-5") == false (Responses can't);
    // reaches_format(OpenAi, Bedrock, "anthropic.claude-…") == true; reaches_format(Anthropic, Gemini, "gemini-2.5-pro") == true;
    // reaches_format(Gemini, OpenAiCompatible, "qwen3") == false.
}
#[test] fn claude_is_recognised_as_agentgateway_does() {
    // Bedrock: "anthropic.claude-3", "us.anthropic.claude-sonnet-4-5-v1:0", "ANTHROPIC.CLAUDE-x" true; "amazon.nova-pro" false.
    // Azure: "claude-sonnet-4-5", "Claude-x" true; "my-claude" false. OpenAi "claude-x" false.
}
#[test] fn host_apis_follow_their_rules() {
    // Ok: [chat]; [responses, chat] sorted to [chat, responses]; [chat, messages("/anthropic/v1/messages")].
    // Err: []; [messages]; [chat, chat]; paths "", "v1/x", "/a//b", "/a/./b", "/a/../b", "/a?b", "/a b", "/" + 256 chars.
}

// presets.rs
#[test] fn presets_match_agentgateway_and_are_valid() {
    // ids unique and in the table's order; every host_apis() Ok and includes chat;
    // every base URL https:// except ollama (None); scaleway has no catalog key;
    // deepseek: chat, messages at /anthropic/v1/messages, responses; preset("nope") None.
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core`
Expected: compile errors for `ClientApi`, `reaches`, `HostApis`, `presets`.

- [ ] **Step 3: Implement the types and functions above**

`of_route` splits on `/` and matches segments, with no regex dependency.
A comment on `reaches` names the agentgateway source it mirrors, and says
to re-check it on every agentgateway bump.

- [ ] **Step 4: Run the tests to see them pass**

Run: `cargo test -p sekisho-core`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/sekisho-core/src/formats.rs crates/sekisho-core/src/presets.rs crates/sekisho-core/src/lib.rs
git commit -m "feat(core): client APIs, what reaches each model, host APIs and presets"
```

