# Task 4 re-review of fix round 1 (claude-opus-5-6, high), summarised by the orchestrator

All six findings ADDRESSED; no new breakage. No tests run by the reviewer.

Out of scope:
1. A trusted range that also holds clients lets such a client choose its address (`docs/running.md` used `10.0.0.0/8` as the example). Fixed by the orchestrator after the re-review (one sentence and a narrower example).
2. `crates/sekisho-auth/src/registration.rs` (about line 150) still drops a whole `X-Forwarded-For` line on a non-ASCII byte. Deferred.
3. The agentgateway skill did not say `includeRequestHeaders` passes the first line only. Fixed by the orchestrator after the re-review (one sentence).
4. The flaky `a_verified_token_is_not_verified_twice` (plan 5b). Not checked. Deferred.
