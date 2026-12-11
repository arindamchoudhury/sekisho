### Task 4: Mock Bedrock and Azure in `sekisho-mock-model`

**Files:**
- Create: `crates/sekisho-testkit/src/eventstream.rs`
- Modify: `crates/sekisho-testkit/src/lib.rs`, `src/main.rs`, `crates/sekisho-testkit/Cargo.toml`, `Cargo.toml` (`[workspace.dependencies] crc = "3.4.0"`)

**Interfaces:**
- Consumes: plan 1's mock (request recording, `x-mock-chunks`, `x-mock-interval-ms`).
- Produces:
  - `sekisho_testkit::eventstream::frame(event_type: &str, payload: &[u8]) -> Vec<u8>`: one AWS event-stream message. The layout:
    - total length (u32 BE) and headers length (u32 BE);
    - the prelude CRC: CRC-32 (`crc::CRC_32_ISO_HDLC`) of those 8 bytes;
    - the headers `:event-type` = `event_type`, `:content-type` = `application/json` and `:message-type` = `event`, each as name length (u8), name, value type `7` (string), value length (u16 BE) and value;
    - the payload;
    - the message CRC: CRC-32 of everything before it.
  - New mock routes:
    - `POST /model/{model}/converse`: a JSON Converse answer, `{"output":{"message":{"role":"assistant","content":[{"text":"t0 t1 … "}]}},"stopReason":"end_turn","usage":{"inputTokens":1000,"outputTokens":N,"totalTokens":1000+N},"metrics":{"latencyMs":1}}`.
    - `POST /model/{model}/converse-stream`: `content-type: application/vnd.amazon.eventstream`. The frames are `messageStart` `{"role":"assistant"}`, then N `contentBlockDelta` `{"contentBlockIndex":0,"delta":{"text":"t{i} "}}` (one every `x-mock-interval-ms`), then `contentBlockStop` `{"contentBlockIndex":0}`, `messageStop` `{"stopReason":"end_turn"}` and `metadata` `{"usage":{...as above},"metrics":{"latencyMs":1}}`.
    - `POST /openai/v1/chat/completions`: the same handler as `/v1/chat/completions` (Azure's `v1` path).

    N is `x-mock-chunks` (default 20). Every request is still recorded for `/_requests`.

- [ ] **Step 1: Write the failing test** (`eventstream.rs`, `#[cfg(test)]`):

```rust
#[test] fn frames_follow_the_aws_layout() {
    let f = frame("contentBlockDelta", br#"{"x":1}"#);
    // u32 BE at [0..4] == f.len(); headers length at [4..8]; CRC of [0..8] == u32 at [8..12];
    // CRC of [..len-4] == u32 at [len-4..]; the headers contain ":event-type" with value "contentBlockDelta";
    // the payload is the last 7 bytes before the message CRC.
}
```

- [ ] **Step 2: Run it to see it fail**

Run: `cargo test -p sekisho-testkit eventstream`
Expected: FAIL to compile (`frame` missing).

- [ ] **Step 3: Implement** `frame` and the routes. Add `crc` to the workspace and to `sekisho-testkit`.

- [ ] **Step 4: Run the tests and the lockfile check**

Run: `cargo test -p sekisho-testkit && bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
Expected: PASS; "0 break the 14-day rule" (`crc` 3.4.0 was already locked).

- [ ] **Step 5: Commit** (after the user's yes, on `main`):

```bash
git add Cargo.toml Cargo.lock crates/sekisho-testkit
git commit -m "test(testkit): mock Bedrock Converse and Azure v1 endpoints"
```

