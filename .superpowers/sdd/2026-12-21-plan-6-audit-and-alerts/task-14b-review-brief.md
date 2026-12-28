# Task 14 Part B, code review: what every reviewer gets

Checkout: C:\Users\arind\Projects\sekisho, BASE e9ca92e; the change is
uncommitted in the working tree (`README.md`, `crates/` and `docs/`).

Read: `task-14b-brief.md` (the task; its text was already reviewed),
`global-constraints.md`, `task-14b-report.md` (the builder's own report:
claims to check, not facts), `task-14b-review-package.diff` (the whole
change, new files included), and the code around it. The design's rows D362
and D363 and its sections 9.3, 9.6 and 10 are in
`.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`.

Two agents built this, the second finishing the first's work.

Open questions from the builder, to answer on their merits, with a grade if
one is a finding:
1. `docs/README.md` lists webhooks as proven end to end; the `alerts` e2e
   suite has never run.
2. No test fails when the address check at connect time is removed.
3. Deleting an endpoint while old messages are pruned may deadlock (500).
4. A replica on the older version stops sending all webhooks once a newer one
   queues an event type it doesn't know.
5. Changing only `allow_private_network` answers 500 when the stored URL
   can't be decrypted.

Rules:
- Read only. Change nothing but your own report file: no edits, no Git
  writes, no formatting, no subagents, no WSL2, no e2e stack, no image or
  release builds. Leave `../sekisho-nextest-tests` alone.
- You may run narrow tests that exist (`cargo test -p <crate> <name>`), one
  cargo at a time, with
  SEKISHO_TEST_POSTGRES_URL=postgres://postgres:sekisho@127.0.0.1:55432/postgres
  set, so that they share one PostgreSQL. Don't stop that container. The
  builder already ran the full crates on this code: don't repeat that. To try
  something of your own, write it in a scratch folder outside the checkout.
- Every finding has a file and line and a concrete failing case: the input
  or state, what happens, what should. No guesses. Say what you checked and
  found right, so that a gap is visible.
- Grades by effect. Critical: a secret or another's data leaks, or access is
  gained. Important: a requirement isn't met, docs that lead to an insecure
  or broken setup, a test that passes without proving its point where that
  hides a real risk. Minor: the rest.
- Never write a secret or token in your report, a test one included.
- Don't read the other reviewers' files (`task-14b-review-*.md`), except this
  brief and the package.
- Plain English, short sentences. End with counts by grade and a verdict.
