"""Task 10 bookkeeping: tick steps 1-4, add the As built note, append the
ledger lines and update the plans index row."""

PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
LEDGER = '.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md'
INDEX = '.private/superpowers/plans/README.md'

NOTE = """
*As built (2026-11-14):*
- **No SAML (D123, decided by the user on 2026-11-14).** Writing the
  README's refresh paragraph, Dex v2.46.1's source showed that
  `shouldIssueRefreshToken` (`server/grants/grants.go`) gives no refresh
  token when a connector can't refresh, and the SAML connector can't, so
  Sekisho's callback refused every SAML sign-in (`access_denied`). ACH
  (`f3e9348`) lets SAML users in and ends their sessions at the first
  refresh; Obot (`8443600ab`) has no SAML. The user chose OIDC instead:
  design 9.1 and section 14, the comparison, the README, `decisions.tsv`
  D123, and the connector API refusing type `saml` (its own commit, test
  first).
- `refresh_rechecks_dex` shows the re-check by taking Dex away: with D104 a
  deleted local password is Dex's own HTTP 500, and deleting the account
  also disables the user, so the plan's "after the local account is deleted
  → invalid_grant" proves nothing about Dex. The test refreshes, stops Dex
  (`docker compose stop dex`): `503 temporarily_unavailable`; starts it: the
  same refresh token works; then deletes the account: `invalid_grant`.
- `tests/e2e.rs`'s helpers moved to the library (`src/lib.rs`, with
  `src/sign_in.rs`), shared with `tests/people.rs`. `admin()` uses an admin
  session: signed in once per test binary, refreshed after 50 minutes, and
  signed in again on a 401; `by(token, ...)` calls the API as anyone.
  `invite` takes the admin's access token; extra helpers: `try_sign_in`,
  `set_password`, `join`, `leave`, `revoke`, and a `Browser` with one
  cookie jar for 127.0.0.1 (cookies are scoped by host, so Sekisho's and
  Dex's share it), which the sign-in binding needs.
- Compose: `dex-db` creates `dex` only if missing; `dex` has a health check
  (its discovery document) and `sekisho` waits for it.
- The 12 tests passed on the first run (Tasks 6–9 built what they check),
  so the RED step was shown with negative controls rather than a rebuilt
  image per mutant: no logout, no offboarding, the outsider in the group,
  another issuer expected, Dex left running each make their test fail.
- Measured: logout and offboarding cut running streams 0.97–0.99 s later;
  medians 8.2 ms without hooks and 11.1 ms with hooks and a session token
  (8.0 and 10.6 ms with a key), in the agentgateway skill.
- The e2e image is built offline from crates vendored on the host and a
  scratch copy of the Dockerfile (Norton's TLS scanning); the repo's
  Dockerfile is unchanged.
- The commit also takes `Cargo.lock` (the e2e crate's new dependency edges,
  no new package).

"""

LEDGER_LINES = """\
Task 10: note: ACH (f3e9348) and Obot (8443600ab) fetched. ACH's e2e Dex uses storage: memory and a mockCallback connector, and follows redirects by hand to a loopback callback; Sekisho drives Dex's real password form (local accounts are the feature) on PostgreSQL (memory deadlocks on a local refresh), and its browser keeps cookies for the sign-in binding.
Task 10: Ruling: refresh_rechecks_dex proves the re-check by stopping Dex (503 temporarily_unavailable, the same refresh token works once Dex is back), then deletes the account (invalid_grant); the plan's version relied on Dex refusing a deleted password, which D104 makes a 500 — cost if wrong: none.
Task 10: Ruling: tests/e2e.rs's helpers moved into the library (src/lib.rs, src/sign_in.rs) for people.rs; admin() is an admin session signed in once per binary, refreshed after 50 minutes, signed in again on a 401; invite takes the admin's access token — cost if wrong: none.
Task 10: Ruling: the commit also takes Cargo.lock (the e2e crate's new dependency edges, no new package) — cost if wrong: none.
Task 10: note: the e2e image was built offline from vendored crates with a scratch Dockerfile (Norton); Docker Desktop restarted earlier the same day.
Task 10: GREEN run 1: cargo test -p sekisho-e2e -- --ignored --test-threads=1 → e2e.rs 27 passed, people.rs 12 passed, 0 failed. The 12 passed at once (Tasks 6-9 built what they check), so negative controls stood in for RED: no logout, no offboarding, the outsider in the group, another issuer expected, Dex left running each failed their test.
Task 10: GREEN run 2 (--nocapture): 27 + 12 passed, 0 failed; streams cut 0.967-0.993 s after logout or offboarding; medians 8.2 ms bare and 11.1 ms with hooks and a session token (8.0 and 10.6 ms with a key). Stack torn down (down -v).
Task 10: Finding: Dex v2.46.1 issues no refresh token for a connector that can't refresh (shouldIssueRefreshToken, server/grants/grants.go), and SAML's can't, so Sekisho refused every SAML sign-in. ACH lets SAML users in and ends their sessions at the first refresh; Obot has no SAML.
Task 10: Decision D123 (the user, 2026-11-14): no SAML in release 1; identity providers connect through OIDC. Recorded in design 9.1 and section 14, plan 2's Global Constraints, the comparison, the README and decisions.tsv; audit 123/123 after widening the pattern. The connector API refuses type saml (people.rs's connector test RED with 200, GREEN after).
Task 10: GREEN workspace (uncommitted): cargo test --workspace → 381 passed, 0 failed, 39 ignored (the e2e suites); pin-versions --lock --since HEAD → 0 new; fmt clean; clippy -D warnings clean.
Task 10: awaiting the user's yes to commit (BASE 430d95a): Task 10's commit, and the SAML commit (crates/sekisho-server, decisions.tsv).
"""


def main():
    s = open(PLAN, encoding='utf-8').read()
    start = s.index('### Task 10:')
    tail = s[start:]
    end_rel = tail.find('\n## ', 1)
    end = start + end_rel if end_rel != -1 else len(s)
    sec = s[start:end]
    for step in ['Step 1: Write the failing tests', 'Step 2: Run', 'Step 3: Implement', 'Step 4: Run']:
        old = '- [ ] **' + step
        assert sec.count(old) == 1, step
        sec = sec.replace(old, '- [x] **' + step)
    assert '*As built' not in sec
    sec = sec.rstrip('\n') + '\n' + NOTE
    open(PLAN, 'w', encoding='utf-8', newline='\n').write(s[:start] + sec + s[end:])

    s = open(LEDGER, encoding='utf-8').read()
    assert 'Task 10: GREEN run 1' not in s
    open(LEDGER, 'w', encoding='utf-8', newline='\n').write(s.rstrip('\n') + '\n' + LEDGER_LINES)

    s = open(INDEX, encoding='utf-8').read()
    old = "Task 7's Dex-error fix `af72044`; Task 9 `430d95a`); next Task 10."
    assert s.count(old) == 1
    open(INDEX, 'w', encoding='utf-8', newline='\n').write(s.replace(
        old, "Task 7's Dex-error fix `af72044`; Task 9 `430d95a`); Task 10 built, e2e 39/39 twice, awaiting commit; no SAML (D123)."))


main()
print('done')
