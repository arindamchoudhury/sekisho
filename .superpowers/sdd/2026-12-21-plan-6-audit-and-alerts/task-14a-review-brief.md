# Task 14 Part A, code review: what every reviewer gets

Checkout: C:\Users\arind\Projects\sekisho, BASE 6446af3; the change is
uncommitted in the working tree (`crates/` and `docs/` only).

Read: `task-14a-brief.md` (the task; its text was already reviewed),
"Address classes (7)" in `task-14-text-review-judge.md`,
`global-constraints.md`, `task-14a-report.md` (the builder's own report:
claims to check, not facts), `task-14a-review-package.diff`, and the code
around it.

An open question from the builder, to answer on its merits: the task refuses
a 64:ff9b:1::/48 address whose last 32 bits are any address that is Never.
With an RFC 6052 /48, /56 or /64 prefix the IPv4 address isn't in the last
32 bits, so a legitimate private host can end in zeros and be refused for
good. Should the rule stay, or refuse less, or read the other layouts?
Weigh what could be reached if it were looser.

Rules:
- Read only. Change nothing but your own report file: no edits, no Git
  writes, no formatting, no subagents, no WSL2, no e2e stack.
- You may run narrow tests that exist (`cargo test -p <crate> <name>`), one
  cargo at a time, with
  SEKISHO_TEST_POSTGRES_URL=postgres://postgres:sekisho@127.0.0.1:55432/postgres
  set, so that they share one PostgreSQL. Don't stop that container. To try
  something of your own, write it in a scratch folder outside the checkout.
- Every finding has a file and line and a concrete failing case: the input
  or state, what happens, what should. No guesses. Say what you checked and
  found right, so that a gap is visible.
- Grades by effect. Critical: a secret or another's data leaks, or access is
  gained. Important: a requirement isn't met, docs that lead to an insecure
  or broken setup, a test that passes without proving its point where that
  hides a real risk. Minor: the rest.
- Don't read the other reviewers' files (`task-14a-review-*.md`).
- Plain English, short sentences. End with counts by grade and a verdict.
