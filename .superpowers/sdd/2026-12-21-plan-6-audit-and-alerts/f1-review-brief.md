# Follow-up F1, code review: what every reviewer gets

Checkout: C:\Users\arind\Projects\sekisho. The change is uncommitted in
`crates/sekisho-store/src/mcp/flows.rs`, `crates/sekisho-store/tests/mcp.rs`
and `docs/mcp.md`; the diff is `f1-review-package.diff` beside this file.

**The problem.** `check_due` (`crates/sekisho-mcp/src/probe.rs`) asks each
remote MCP server how people sign in. When its host doesn't resolve, or its
address isn't allowed, the state is `Unsupported`, the server's tools leave
the gateway, and `record_check` asked again only a day later. So a brief DNS
failure removed a server's tools for up to a day.

**What the owner asked for (2026-12-31):** retry after 1, 5, then every 30
minutes, as for `Unknown`, with a test and docs.

**Tested by the author (Windows):** the test failed before the change; after
it `sekisho-store` and `sekisho-mcp` 617 passed; fmt and clippy clean. Claims
to check, not facts.

Rules:
- Read only. Change nothing but your own report file: no edits, no Git
  writes, no formatting, no subagents, no WSL2, no e2e stack, no images.
- You may run narrow tests that exist (`cargo test --locked -p <crate>
  <name>`), with
  SEKISHO_TEST_POSTGRES_URL=postgres://postgres:sekisho@127.0.0.1:55432/postgres
  set. Another reviewer may be using Cargo: wait for its lock. Don't stop the
  container. To try something of your own, use a scratch folder outside the
  checkout.
- Every finding has a file and line and a concrete failing case. No guesses.
  Say what you checked and found right.
- Grades by effect. Critical: a secret or another's data leaks, or access is
  gained. Important: the request isn't met, a new fault, docs that lead to a
  broken or insecure setup, a test that passes without proving its point
  where that hides a real risk. Minor: the rest.
- Faults that were there before and that this change doesn't make worse: list
  them apart, not as findings.
- Don't read the other reviewers' files (`f1-review-*.md`).
- The change is small; keep the report short. Plain English. End with counts
  by grade and a verdict.
