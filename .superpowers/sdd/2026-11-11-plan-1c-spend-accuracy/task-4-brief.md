### Task 4: Tally the answer in the stream hook

**Files:**
- Create: `crates/sekisho-hooks/src/tally.rs`
- Modify: `crates/sekisho-hooks/src/extproc.rs`, `src/lib.rs`, `crates/sekisho-server/src/main.rs`
- Test: `tally.rs` unit tests, `crates/sekisho-hooks/tests/extproc.rs`

**Interfaces:**
- Consumes: Task 2's `count_text`.
- Produces (`sekisho_hooks::tally`):
  - `Tallies` (`Clone`, shared inside), `Tallies::new()`. The time source is injectable for tests: `Tallies::with_clock(Arc<dyn Fn() -> Instant + Send + Sync>)`.
  - `Tallies::open(&self) -> String`: a new request ID (32 lowercase hex characters). It also drops tallies older than 10 minutes.
  - `set_status(&self, id: &str, status: u16)`, `add(&self, id: &str, tokens: u64)`, `finish(&self, id: &str)`, `discard(&self, id: &str)`.
  - `Tallies::wait(&self, id: &str, timeout: Duration) -> Option<Tally>`: returns (and removes) the tally once finished; `None` after `timeout` or for an unknown ID.
  - `Tally { status: Option<u16>, answer_o200k: u64 }`.
  - `AnswerText::default()`; `AnswerText::push(&mut self, chunk: &[u8]) -> u64` returns the `count_text` of the answer text completed in this chunk. It keeps an unfinished line for the next chunk and accepts `\n` and `\r\n`.
  - Answer text read from each SSE `data:` JSON:
    - Anthropic: `delta.text`, `delta.thinking`, `delta.partial_json`;
    - OpenAI chat: `choices[*].delta.content`, `choices[*].delta.reasoning_content`, `choices[*].delta.tool_calls[*].function.arguments`;
    - OpenAI Responses: `delta` when `type` ends in `.delta`;
    - Gemini: `candidates[*].content.parts[*].text`, and `functionCall.args` as compact JSON.

    Anything else counts 0.
- Produces (`StreamGuard`):
  - New field `tallies: Tallies`.
  - On `RequestHeaders` it opens a tally and answers with `ProcessingResponse.dynamic_metadata` = `{"sekisho_request": <id>}`.
  - On `ResponseHeaders` it records `:status`; on each `ResponseBody` it adds `AnswerText::push`.
  - When the stream ends for any reason (end, error, a refusal or revocation), it calls `finish`.

- [ ] **Step 1: Write the failing tests**

```rust
// tally.rs
#[test] fn each_format_yields_its_answer_text() {
    // one event per format/field listed above → push returns count_text of exactly that text
}
#[test] fn split_events_are_counted_once() {
    // an Anthropic content_block_delta "data:" line split mid-JSON over two pushes → total == count_text(text)
}
#[test] fn usage_and_bookkeeping_events_add_nothing() {
    // message_start, message_delta with usage, [DONE], an OpenAI chunk with only usage → 0
}
#[tokio::test] async fn wait_returns_a_finished_tally_once() {
    // open, set_status 200, add 7, finish → wait gives Tally { Some(200), 7 }; a second wait → None
}
#[tokio::test] async fn wait_times_out_without_finish() { /* open, no finish, wait 50 ms → None */ }
#[test] fn old_tallies_are_swept() { /* with_clock: open, advance 11 min, open → the first id is gone */ }
```

```rust
// tests/extproc.rs
#[tokio::test] async fn requests_get_an_id_in_dynamic_metadata() {
    // RequestHeaders with a known key's token → the answer's dynamic_metadata has "sekisho_request", 32 hex chars
}
#[tokio::test] async fn answer_text_is_tallied_when_the_stream_ends() {
    // headers, ResponseHeaders :status 200, two OpenAI chunks "t0 " and "t1 ", then the client ends the stream
    // → tallies.wait(id, 1 s) == Tally { Some(200), count_text("t0 ") + count_text("t1 ") }
}
#[tokio::test] async fn a_revoked_stream_is_tallied_too() {
    // one chunk, revoke the key, next chunk is refused → the tally is finished with the first chunk's tokens
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-hooks --lib tally && cargo test -p sekisho-hooks --test extproc`
Expected: FAIL to compile.

- [ ] **Step 3: Implement.** `sekisho serve` creates one `Tallies` and shares it with `StreamGuard` (and with `Charger` in Task 5).

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-hooks && cargo test -p sekisho-server`
Expected: PASS, plan 1's stream-guard tests unchanged.

- [ ] **Step 5: Commit** (after the user's yes):

```bash
git add crates/sekisho-hooks crates/sekisho-server
git commit -m "feat(hooks): tally each answer the stream hook relays"
```

