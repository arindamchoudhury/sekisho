"""Final review: the fix pass's ledger lines and the plans index row."""

LEDGER = '.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md'
INDEX = '.private/superpowers/plans/README.md'

LINES = """\
Plan 2: Final review verdict: "Ready to push? With fixes." One Critical (refresh deadlock), two Important (IdP groups in one namespace with Sekisho's; a lost rotated Dex token after a timeout), the rest Minor; re-graded by effect: connector deletion leaving keys working up to a day is Important.
Final: fixed C1 (refresh deadlock): revalidate_session hands back the lock and Dex's identity; the token endpoint rotates and commits, then revalidate::record stores the identity through Store::confirm_identity (by user ID, on its own task), so no user row is locked while a session row is held. RED: disabling/offboarding/a_refusal_recorded/deleting_a_local_account *_mid_refresh_* all hung 15 s; GREEN after. Mutants M1 (store before the commit), M2 (answer ignored), M3 (a recorded refusal ignored) each killed.
Final: fixed C1's corollary (our call D127): confirm_identity never clears idp_refused_at; a refusal recorded while a check waited came from a later check at Dex and stands (a_refusal_recorded_mid_refresh_stands; M3).
Final: fixed I3 (lost rotated Dex token): an Unreachable answer (timeout or dropped connection) is asked again at once with the same token; Sekisho's Dex runs with reuseInterval: 30s (our call D125; e2e/dex.yaml; Dex v2.46.1's reuse window starts when Dex starts the refresh, server/tokens/refresh_store.go). FakeDex gained reuse_interval and lose_refresh_answers. RED: a_lost_dex_answer_is_asked_again answered 503; GREEN after; mutant M4 (no retry) killed; the sweep test now counts two calls for an unreachable owner.
Final: fixed I4 (re-graded Minor): Store::connector_deleted (was end_connector_sessions) locks the connector's people in ID order, sets idp_refused_at, ends their sessions (connector_deleted) and deletes their Dex tokens, so their keys are invalid at once (our call D126). RED: disabling_ends_sessions' new asserts (idp_refused_at none); GREEN after.
Final: fixed I2 (decision D124, the user's, 2026-11-14, after checking ACH f3e9348 and Obot 8443600ab: ACH matches bare Dex group names from any connector, sso_admin.go; Obot namespaces each provider's groups by a declared prefix and refuses others, pkg/auth/group.go): identity providers' groups are stored as <connector>/<group> (sekisho_core::access::idp_group); environment access groups and SEKISHO_ADMIN_GROUPS must be a Sekisho group or <connector>/<group> (is_group_reference, GROUP_RULE). RED: identity_provider_groups_carry_their_connector, a GitLab sekisho-admins person 403, config refusing acme:admins, access_groups[3]; GREEN after; mutants M5 (bare groups), M6 (unchecked admin groups) killed. Fixtures that relied on a GitHub group matching a bare access group now say github/eng; Kim (GitLab) in the connector test is a marked admin.
Final: Ruling: Task 6 line 79 (identity stored while the session row is held) was wrong, as the reviewer said: PostgreSQL can't see a wait that passes through the application. Superseded by the C1 fix; lock order everywhere is now person, sessions, Dex token — cost if wrong: none.
Final: Ruling: Task 6 line 75 (Unreachable means nothing changed) held for Sekisho's store but not for Dex, which may have rotated; superseded by the I3 retry — cost if wrong: none.
Final: Ruling: the retry covers Unreachable only, not Unavailable: a Dex 500 after a committed rotation (its ID token failing to sign) is rarer than a lost answer, and retrying 500s would ask a failing provider twice — cost if wrong: such a token is lost as before.
Final: Ruling: the timeout branch has no test of its own (it needs a 10 s wait); it is mapped to Unreachable in replay() before the retry, the path the lost-answer test drives — cost if wrong: a timeout skips the retry.
Final: Ruling: Task 8 line 107 (the bootstrap queue) kept for release 1: one wrong guess holds it 1 s per replica, the token is 256 bits and /setup is used once; an immediate 429 is deferred to plan 8 with the user-code rate limit — cost if wrong: the first admin waits behind a flood.
Final: Ruling: no migration for D124: plan 2 is unpushed (origin/main 6f86ef5), so no install holds bare groups; a developer database qualifies them at each person's next sign-in or refresh — cost if wrong: bare groups match until then.
Final: Ruling: confirm_identity sets last_sign_in_at as sign_in did on a refresh (the sweep too), unchanged behaviour — cost if wrong: "last sign-in" shows the last check.
Final: minor (deferred): pool size and timeouts (sqlx's 10 connections shared with the hooks; lock_timeout or idle_in_transaction_session_timeout as a backstop) → plan 8.
Final: minor (deferred): an owner can resume a key an admin suspended → plan 3.
Final: minor (deferred): setup-link concurrency (two submissions of one link; lock the link or use it up first) and unused links kept when an account is disabled → plan 8.
Final: minor (deferred): out-of-order sign-ins can store the older Dex token (the next refresh looks again) → plan 8.
Final: minor (deferred): a reused authorisation code doesn't revoke the session it issued (RFC 6749 4.1.2 SHOULD) → plan 8.
Final: minor (deferred): RFC 8414 path-inserted discovery for a public URL with a path → plan 7.
Final: minor (deferred): AuthCache::reload can drop users loaded on demand meanwhile (they load again on the next request) → plan 8.
Final: minor (deferred): Users notifications when idp_groups only change order (compare as sets) → plan 8.
Final: minor (deferred): an upgrade note for migration 0005 and the tables that grow without bound (sessions, OAuth state, device codes) → plan 7 (operations) and plan 8.
Final: GREEN workspace: cargo test --workspace → 388 passed, 0 failed, 39 ignored (the e2e suites); fmt clean; clippy --all-targets -D warnings clean; Cargo.lock unchanged (no new dependency); docs audit 127/127.
Final: GREEN e2e twice (image built offline from vendored crates, scratch Dockerfile): 27 + 12 passed, 0 failed, both runs; stack torn down (down -v).
Final: docs: design 9.1 (groups by connector, decided; lost answers and lock order; connector deletion) and section 14; plan 2's "Final review" section and Task 9's admin_groups line; README sign-in bullet; comparison sign-in row; decisions.tsv D124-D127.
Final: awaiting the user's yes to commit (BASE fcc8077).
"""

s = open(LEDGER, encoding='utf-8').read()
assert 'Final: fixed C1' not in s
open(LEDGER, 'w', encoding='utf-8', newline='\n').write(s.rstrip('\n') + '\n' + LINES)

s = open(INDEX, encoding='utf-8').read()
old = "Task 10 built, e2e 39/39 twice, awaiting commit; no SAML (D123)."
if s.count(old) == 1:
    s = s.replace(old, "Task 10 `13f0232`, no SAML `fcc8077` (D123); final review's fixes built (D124-D127), awaiting commit.")
    open(INDEX, 'w', encoding='utf-8', newline='\n').write(s)
    print('index updated')
else:
    print('index row not found as expected')
print('ledger done')
