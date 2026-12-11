"""Minors fixed after plan 2's review: ledger lines and the plans index."""

LEDGER = '.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md'
INDEX = '.private/superpowers/plans/README.md'

LINES = """\
Minors: the user asked (2026-11-14, after 3910430) for nine of the review's deferred minors to be fixed; ACH f3e9348 and Obot 7df51969c (fast-forwarded from 8443600ab) read first for each.
Minors: fixed pool pressure (D128, our call): StoreOptions { max_connections } from SEKISHO_DATABASE_MAX_CONNECTIONS (1-1000, default 20); every connection starts with idle_in_transaction_session_timeout 60s and lock_timeout 30s (PgConnectOptions::options); migrate() sets lock_timeout 0 on its own connection, then resets it. ACH fixes its pool at 10 with no limits (internal/db/db.go); none found in Obot. RED: pool.rs showed "0" for the idle limit.
Minors: fixed admin-suspended keys (D129): env_keys.suspended_by_admin (migration 0007); set_suspended is the admin's, set_suspended_by_owner refuses to resume an admin's suspension (409) and keeps it when the owner suspends too; KeyBody shows suspended_by_admin. ACH has one status and no record of who suspended (envkeys/suspend.go); Obot has no key suspension. RED: the owner's resume answered 204. Mutant M7 killed.
Minors: fixed setup links (D130): Store::claim_setup_link holds the link's row (for update of l, enabled users only) until SetupClaim::use_up commits; dropping it leaves the link; set_disabled and offboard delete unused links. FakeDex gained delay_passwords. RED: two concurrent submissions left Dex with the refused one's password (the race went either way); a link survived disable and re-enable. M8, M9 killed.
Minors: fixed reused codes (D131): take_code marks a used code reused_at and ends the session it issued; record_code_session (auth_codes.session_id, migration 0007) ends a session whose code came back while it was issued. ACH burns codes (Store.Take); Obot deletes the request and ignores a failed delete; neither revokes. RED: the first session still refreshed. M10 killed.
Minors: fixed discovery (D132): /.well-known/oauth-authorization-server/{*path} serves the metadata only when the raw path equals the issuer's path, as Obot serves both forms (wellknown/handler.go). RED: 404. M12 killed.
Minors: fixed the bootstrap queue (D133; supersedes Task 8's ruling at line 107): try_lock on AuthState::bootstrap_check (one per replica; a process-wide static made parallel tests 429 each other); a try while busy gets 429 with Retry-After: 1. RED: three guesses all 401 after 3 s. M11 killed.
Minors: fixed the cache reload: AuthCache counts reloads begun; a user read on demand keeps the count at its read's start, and finish_reload keeps those read after the reload began (begin_reload/finish_reload; reload uses both). RED: the user was dropped. M13 killed.
Minors: fixed group order: connector_groups sorts and dedups, so a reordering announces nothing and the API lists groups sorted. RED: the stored order followed the provider. M14 killed.
Minors: fixed unbounded tables (D134): Store::purge_sign_in_records deletes sessions ended or idle more than SIGN_IN_RECORDS_KEPT (7 days) ago, used or expired setup links as old, expired auth requests and codes, and device codes an hour past expiry; the sign-in upkeep runs it with the hourly key rotation check, as Obot purges hourly (localauth.go). RED: nothing was deleted. M15 killed.
Minors: Ruling: M16 (no connection limits) wasn't rerun as a mutant (rustfmt rewrapped its line); pool.rs's RED before the limits stands for it — cost if wrong: none.
Minors: Ruling: two sign-ins finishing out of order stays deferred to plan 8 (Dex's tokens are opaque, so choosing the newer needs a design), and migration 0005's upgrade note to plan 7's release notes (an applied migration's checksum can't change) — cost if wrong: an edge-case refusal; a misleading comment.
Minors: note: an interrupted build left damaged MSVC PDB files (LNK1207); deleting the named .pdb files fixed it. Two pre-existing test SQL strings with joined lines (hooks cache.rs from 27117e1, ratelimit.rs) left as they are: valid SQL.
Minors: GREEN workspace: cargo test --workspace → 395 passed, 0 failed, 39 ignored; fmt clean; clippy --all-targets -D warnings clean; Cargo.lock unchanged; docs audit 134/134 (D128-D134).
Minors: GREEN e2e twice (offline image): 27 + 12 passed, 0 failed, both runs; stack torn down.
Minors: awaiting the user's yes to commit (BASE 3910430).
"""

s = open(LEDGER, encoding='utf-8').read()
assert 'Minors: fixed pool pressure' not in s
open(LEDGER, 'w', encoding='utf-8', newline='\n').write(s.rstrip('\n') + '\n' + LINES)

s = open(INDEX, encoding='utf-8').read()
old = "fixed as `3910430` (D124, the user's, and D125–D127)."
assert s.count(old) == 1
s = s.replace(old, "fixed as `3910430` (D124, the user's, and D125–D127); nine of its minors fixed (D128–D134), awaiting commit.")
open(INDEX, 'w', encoding='utf-8', newline='\n').write(s)
print('ok')
