## Global Constraints

Values from the design, and rules for this plan. Every task includes them.

- **Fail closed, always.** A credential, setting or record Sekisho can't
  read refuses; it never widens. Audit is the exception that proves the
  rule: a record that can't be written never lets a refused request
  through, and never fails an allowed one in release 1 (D358).
- **A Sekisho token never reaches a provider, an MCP server or an agent,**
  and **no token, secret, prompt, answer, tool argument or cookie is ever
  written to an audit row, a trace row, a webhook body or a log line**
  (D357). Webhook secrets and URLs are sealed like provider keys.
- **Pins: PostgreSQL 18** (from Task 1; D350), TimescaleDB 2.32 Apache
  features only and optional (D356), agentgateway `1.8.1-4` by digest
  (`1.8.1-3` until 2026-12-29), Dex v2.46.1, Rust 1.100.0.
- **Everything except traces works on plain PostgreSQL 18 with no
  extension.** The default test store has none; only the trace tests use
  the TimescaleDB image.
- **Money is integer micro-USD.** Spend stays USD in every record, export
  and alert of this plan (the display currency is plan 6b's).
- **Migrations 0001–0025 never change.** This plan adds 0026 (audit
  tables), 0027 (model calls and daily spend), 0028 (a tool
  call's parent, Task 7, D373), 0029 (session absolute end), 0030
  (records by target and by key, Task 13), 0031 (auditors and audit keys,
  Task 13b), 0032 (webhooks and alerts), and trace spans (Task 16) at the
  next free number: 0037 on 2027-01-02, since fixes took 0033–0036.
- **Names:** crates `sekisho-*`, variables `SEKISHO_*`, headers
  `x-sekisho-*`, key tokens `sek_<id>_<secret>`, audit keys'
  `sekaudit_<id>_<secret>` (D383). LF line endings.
  Record field names follow `sekisho_core::semconv` (Task 3).
- **Dependencies:** a new crate version must be at least 14 days old,
  indirect ones too. After any change to `Cargo.lock`, run `bash
  .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since
  HEAD` and apply the pins it prints. Docker images follow the same 14-day
  caution: TimescaleDB 2.32.3 (2026-12-10) is usable from 2026-12-24;
  before that, the newest 2.32.x at least 14 days old.
- **From 2026-12-27 the full run is GitHub Actions', not WSL2's** (the
  owner, D386): quick tests on Windows, then commit and push at the owner's
  yes, then `gh workflow run ci.yml -f suites="..."` for the e2e suites the
  task changes. Where Tasks 14 to 17 say WSL2, read this. Where one of them
  runs an e2e suite before its commit, the order is: quick tests, docs,
  review, commit at the owner's yes, the owner's push, the push's run, then
  the suites, once. Until then:
- **Test first. Test in WSL2** (the owner's rule): `rsync` the checkout to
  `~/sekisho`, run there (`docs/testing-on-wsl.md`; `DOCKER_CONFIG` set to
  a directory holding `{}`). Before each commit, `cargo test -p <crate>`
  for the crates touched, `cargo fmt --check` and `cargo clippy
  --workspace --all-targets -- -D warnings`. `cargo test --workspace` at
  the end of Tasks 1, 4, 10, 13, 13b and 16.
- **Runs of e2e suites.** A task runs the suites it changes once, on a
  fresh stack. A failure is investigated, not rerun until green; after a
  fix, the suite that failed runs again. Only Task 17 runs every suite,
  once. A timing test in doubt is repeated alone.
- **agentgateway config** is checked with the `working-with-agentgateway`
  skill's `validate.sh` (seed its schema cache from the clone, as
  `CLAUDE.local.md` says).
- **Docs in every task.** A task that changes what anyone can do or see
  lists its `docs/` pages and updates them in the same commit, written from
  the code as built, and corrects anything it made wrong elsewhere. A new
  page is linked from `docs/README.md`, a new route from `docs/api.md`'s
  routes table.
- **Bookkeeping:** tick each box; add a line to
  `.superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/progress.md`;
  after each task update the plans index and `CLAUDE.local.md`; update
  `docs/` in the same task.
- **Commit only after the user's yes,** on `main`, with the task's
  **Files** and **Docs** paths only (`git commit -- <paths>`), never
  `.private/`, `.superpowers/` or `CLAUDE.local.md` in a code commit, and
  only after `git status --short` shows nothing else of yours staged. The
  user pushes. Commit messages end with the session's attribution lines.
- **A new decision** goes into the design's body and section 14 and into
  `decisions.tsv`, then `auditing-sekisho-docs` runs. Mark "(decided)"
  only what the user decided.
- **Independent review at the end.** Three reviewers and a judge (above),
  with fresh contexts, on the most capable model (Opus), review the plan's whole commit range
  before it is pushed: the code, and also `docs/` and the README against
  the code as built (every claim the range touched is true; everything that
  changed for anyone is documented and nothing is described the old way;
  the "not yet proven end to end" list is honest; links resolve). Docs that
  would lead to an insecure setup, a broken install or a wrong spend
  figure are Important. Fix every Critical and Important finding.

## Review Focus

Failure modes the spec implies but doesn't name, most likely first. The
task named owns each test.

1. **A charge arrives twice** (a lost answer, a retried task, an estimate
   then a late report). One `model_calls` row, budgets charged once, the
   daily total counted once (Task 6).
2. **A refusal storm** (a leaked key in a loop, a scanner without a
   credential). Rows collapse to one per 60 s per (reason, credential,
   address, route, environment) with the true count; the hook's median stays under
   5 ms; nothing is lost when the writer's queue fills, or the loss is
   counted and alerted (Tasks 3, 5).
3. **A month boundary or a stopped server.** A record at 23:59:59.999 on
   the last day and one at 00:00 land in the right partitions; `serve`
   started after a month with no partition makes it before writing; a
   retention change shortening the window never drops a partition still
   inside it or under legal hold (Tasks 3, 12).
4. **A webhook receiver that redirects, hangs, answers 410 or resolves to
   a private or metadata address,** or an admin rotates its secret
   mid-retry. Redirects fail, 410 disables, private addresses are refused
   unless allowed, both signatures are sent during the overlap, each attempt
   is signed with its own time, and the `webhook-id` stays the same across
   retries. A receiver that hangs delays no other; an endpoint deleted or
   disabled during a charge doesn't fail the charge (Task 14).
5. **A session at its absolute end in the middle of work:** a refresh, an
   MCP client's refresh, a `--as` exchange and a gateway request with a
   token issued before the end all stop at the end, a stream or call
   running at the end is cut within about a minute, and Dex's own
   `absoluteLifetime` refusal reads as "sign in again" (`invalid_grant`),
   never a 5xx (Task 11).
6. **A person reading audit** asks for someone else's records by filter,
   cursor or request ID, or reuses a cursor with another filter (Task 13).
7. **An audit key where it doesn't belong,** or one that ends while it reads:
   any other API route and the gateway refuse it; revoked or expired, it
   gets no other page, and an export it began never looks whole (Task 13b).

