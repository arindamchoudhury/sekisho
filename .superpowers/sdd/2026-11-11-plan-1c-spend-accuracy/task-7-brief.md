### Task 7: Charge streams agentgateway never reports

*Added 2026-11-11 during Task 6, the user's choice; done and committed
before Task 6.* Task 6's e2e tests showed that agentgateway v1.7.0 sends no
response-side rate-limit call for a stream that ends early:
`DropOnLog::drop` (`telemetry/log.rs`) takes the request's LLM record out of
the shared log when the client's response ends, and `AmendOnDrop::drop`
(`llm/mod.rs`) runs later, finds it empty and returns without calling
`amend_tokens`. A descriptor without `cost` is sent on the request-side call
with agentgateway's `tokenize` count (`remoteratelimit.rs`, `build_request`).

**Files:**
- Modify: `crates/sekisho-core/src/pricing.rs`, `crates/sekisho-gateway/src/render.rs` (and its golden file), `crates/sekisho-hooks/src/tally.rs`, `crates/sekisho-hooks/src/ratelimit.rs`
- Test: `pricing.rs` unit tests, `crates/sekisho-gateway/tests/render.rs`, `tally.rs` unit tests, `crates/sekisho-hooks/tests/ratelimit.rs`

**Interfaces:**
- Consumes: Tasks 1–5.
- Produces:
  - `Measure::Prompt` (`"prompt"`), rendered as a sixth descriptor with the
    same entries and no `cost`. Its count on the request-side call is the
    prompt count; on a response-side call it is ignored.
  - `sekisho_hooks::tally`:
    - `Start { key: EnvKeyId, env: EnvName, model: String, usage: Usage }`:
      what agentgateway reported of a request without an output count;
    - `Tallies::start(&self, id, Start) -> Recorded`, with
      `Recorded::{First, Again, Estimated, Unknown}`. `First`: the caller
      watches the stream. `Again`: the new usage replaces the old (a
      response-side call's counts replace the prompt count);
    - `Tallies::reported(&self, id) -> bool`: agentgateway reported the
      output; drops the tally. `false` when Sekisho already estimated it;
    - `Tallies::unreported(&self, id, grace, longest) -> Option<(Start, Tally)>`:
      waits until the stream ends (at most `longest`), then up to `grace`
      for a report, then takes the tally for an estimate and keeps a mark
      that refuses a later report. `None` when a report took it first;
    - `pub const KEEP` (10 minutes).
  - `Charger`:
    - a call whose costed measures (all but `prompt`) are all 0 is the
      request-side call: it records the start, and on `First` spawns the
      watcher;
    - output reported: `reported(id)` first; on `false`, nothing more is
      charged and a `warn` is logged;
    - output missing on a response-side call: `start` with agentgateway's
      counts; `Unknown` (no tally) charges the prompt alone at once, with a
      `warn`;
    - the watcher: `unreported(id, tally_wait, KEEP)`; a status that is not
      2xx charges nothing; otherwise the estimate, priced as in Task 5;
    - `should_rate_limit` hands every call to its own task.

- [ ] **Step 1: Write the failing tests**

```rust
// pricing.rs: Measure's round trip covers "prompt"; ALL has six.
// tests/render.rs: descriptors_report_each_measure → six measures; "prompt" has no "cost"; the config validates.
// tally.rs
#[tokio::test] async fn an_unreported_stream_is_taken_after_its_end_and_the_grace() {}
#[tokio::test] async fn a_report_takes_the_tally_first() {}
#[tokio::test] async fn an_estimate_refuses_a_late_report() {}
#[tokio::test] async fn a_stream_that_never_ends_is_taken_after_the_longest_wait() {}
#[test] fn start_records_once_and_replaces_the_usage() {}
// tests/ratelimit.rs: Task 5's estimate tests send agentgateway's request-side call
// (`start`: every costed measure 0, prompt 1_000) and finish the tally; same amounts.
#[tokio::test] async fn a_missing_tally_charges_the_prompt() {
    // response-side call without output, unknown or empty request ID → 3_000 each, at once
}
#[tokio::test] async fn a_late_report_is_not_charged_twice() {
    // start, finish → estimate; then a complete report for the same ID → no more
}
#[tokio::test] async fn a_report_without_output_is_estimated_once_the_stream_ends() {
    // start (prompt 900), response-side input 1_000 without output, finish → 1_000 × 3 + answer, once
}
#[tokio::test] async fn a_complete_request_drops_its_tally() {
    // start, complete report, finish → provider counts once
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-core pricing && cargo test -p sekisho-gateway --test render && cargo test -p sekisho-hooks`
Expected: FAIL to compile (`Measure::Prompt`, `Start`, `Recorded` missing).

- [ ] **Step 3: Implement.**

- [ ] **Step 4: Run the tests**

Run: `cargo test -p sekisho-core && cargo test -p sekisho-gateway && cargo test -p sekisho-hooks && cargo test -p sekisho-server`
Expected: PASS. Task 6's e2e tests then prove it against agentgateway.

- [ ] **Step 5: Commit** (after the user's yes):

```bash
git add crates/sekisho-core crates/sekisho-gateway crates/sekisho-hooks
git commit -m "fix(hooks): charge streams that end early, which agentgateway never reports"
```
