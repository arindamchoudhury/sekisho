def edit(path, old, new):
    s = open(path, encoding='utf-8').read()
    assert s.count(old) == 1, (path, old)
    open(path, 'w', encoding='utf-8', newline='\n').write(s.replace(old, new))

edit('CLAUDE.local.md',
     "model: README and the audit's D109–D120, D22 and D65 updated). The user pushed",
     "model: README and the audit's D109–D120, D22 and D65 updated), then on\n"
     "2026-11-14 `d8a6966` (plan 2 Task 6: the OAuth 2.1 server, refresh with\n"
     "Dex re-checks, revocation, the daily IdP sweep, `DexError::Unreachable`,\n"
     "the testkit's `FakeDex`). The user pushed")
edit('CLAUDE.local.md',
     "  (2026-11-13); next Task 6. The e2e suite can't pass again",
     "  (2026-11-13). Task 6 (the OAuth server: code flow, refresh with Dex,\n"
     "  revocation, the daily IdP check; `DexError::Unreachable` for no answer,\n"
     "  so the sweep keeps a claim after Dex's 500; `sekisho_testkit::FakeDex`)\n"
     "  committed as `d8a6966` (2026-11-14); next Task 7. The e2e suite can't pass again")
edit('.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md',
     "- [ ] **Step 5: Commit** `crates/sekisho-auth crates/sekisho-testkit` — `feat(auth): OAuth 2.1 server with Dex re-checks`.",
     "- [x] **Step 5: Commit** `crates/sekisho-auth crates/sekisho-testkit` — `feat(auth): OAuth 2.1 server with Dex re-checks`.")
edit('.private/superpowers/plans/README.md',
     "`27117e1`; D104 `20c1966`); Task 6 built and tested, awaiting commit.",
     "`27117e1`, `d8a6966`; D104 `20c1966`); next Task 7.")
edit('.private/superpowers/plans/README.md',
     "In progress: Tasks 1–5 done", "In progress: Tasks 1–6 done")
edit('.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md',
     "Task 6: complete (commits 140e94b..d8a6966, tests: bash -c 'cargo test -p sekisho-auth' → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)\n",
     "Task 6: complete (commits 140e94b..d8a6966, tests: bash -c 'cargo test -p sekisho-auth' → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)\n"
     "Task 6: note: the same run (task-6-tests.log) passed 40 passed, 0 failed (12 unit, 11 against Dex v2.46.1, 17 OAuth); the user said yes to the commit on 2026-11-14.\n")
print('done')
