# Task 13b, code review: what every reviewer gets

Checkout: C:\Users\arind\Projects\sekisho, BASE 9c53b50; the change is
uncommitted in the working tree.

Read: `task-13b-brief.md` (the task, whose text was already reviewed), the
approved design `.private/superpowers/specs/2026-12-27-auditor-role-and-audit-keys-design.md`,
"Global Constraints" and "Review Focus" of the plan 6 file,
`task-13b-report.md` (the builder's own report: claims to check, not facts),
`task-13b-review-package.diff` (code and docs) and
`task-13b-review-package-tests.diff` (tests), and the code around them.

Not part of this change: the agentgateway `1.8.1-3` pin bump ("four fixes")
in README.md, docs/README.md, docs/running.md, e2e/docker-compose.yml and
some notes. Don't review it.

Rules:
- Read only. Change nothing but your own report file: no edits, no Git
  writes, no formatting. Don't touch Docker containers you didn't start; an
  e2e stack of another session is running. Don't start one.
- You may run narrow tests that exist (`cargo test -p <crate> --test <file>
  <name>`), one cargo at a time; the other reviewers share the build lock.
  The builder's final run had 8 `PoolTimedOut` failures; Docker is shared.
  To try something of your own, write it in the scratchpad, never in the
  checkout.
- Every finding has a file and line and a concrete failing case: the input
  or state, what happens, what should. No guesses. Say what you checked and
  found right, so that a gap is visible.
- Grades by effect. Critical: a secret or another's data leaks, or access is
  gained. Important: a requirement isn't met, records are lost or wrong,
  docs that lead to an insecure or broken setup, a test that passes without
  proving its point where that hides a real risk. Minor: the rest.
- Don't read the other reviewers' files.
- Plain English, short sentences. End with counts by grade and a verdict.
