# Task 4 review (claude-opus-5-6, high), summarised by the orchestrator

Verdict: needs fixes. 0 Critical, 2 Important, 3 Minor. No tests run by the reviewer.

- I1: agentgateway v1.8.1 copies only a header's first line into an HTTP extAuthz request (`ext_authz.rs`, `http/mod.rs`), so behind a trusted proxy that appends its own `X-Forwarded-For` line a client chooses the address Sekisho reads.
- I2: `codex exec` 0.169.0 sends `codex_exec/<v>` and the TUI's client name is `codex-tui` (source only); the plan's `codex_cli_rs/` pattern read neither.
- M: the `request_context` comment on repeated headers; the `hosts` test sending only the removed names; `hook_saw_claude_code` accepting any private address.
- Concern 2 (real, minor, pre-existing): the model route did not remove a client's `x-sekisho-key`, `-person`, `-subject`, `-caller`.
- Concern 3 (real, minor, pre-existing): one agentgateway error line per A2A call with no `x-sekisho-caller`.
- Concern 4 (real, pre-existing, the most serious): agentgateway's access log writes path and query (`httpproxy.rs`, `telemetry/log.rs`), and outbound call spans do too, so a `?key=sek_...` key is logged.
