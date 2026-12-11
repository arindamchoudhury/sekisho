"""Task 7 bookkeeping: tick the plan's steps 1-4, add the As built note,
append the ledger lines and update the plans index row."""

PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
LEDGER = '.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md'
INDEX = '.private/superpowers/plans/README.md'

NOTE = """
*As built (2026-11-14):*
- **Every sign-in at Dex is bound to the browser that started it**, the
  code flow's (a fix to Task 6) and the device flow's. Without it, someone
  who starts a sign-in and forwards Dex's link has another person's sign-in
  finish as their own; for a device, the callback would approve the
  attacker's device without the victim ever seeing the confirmation page
  (RFC 8628 section 5.4). The Dex `nonce` is the SHA-256 of a random cookie
  value (OpenID Connect Core section 15.5.2), so the store needs no new
  column. The cookie is `__Host-sekisho_signin_<first 8 bytes of
  SHA-256(state), hex>` (no prefix over plain HTTP), `HttpOnly`,
  `SameSite=Lax` (Dex sends the browser back with a top-level GET), 10
  minutes. The callback takes the request first (a forwarded link is used
  up whoever follows it), then refuses a browser without the cookie: a 400
  page, no redirect, no Dex exchange. Every callback answer deletes the
  cookie. ACH binds its pending sign-ins the same way (a per-request
  `__Host-` `SameSite=Lax` cookie, `oauth_authorize.go`); Obot binds its
  auth-provider round trip with a `SameSite=Lax` cookie. Tests:
  `a_forwarded_dex_link_signs_nobody_in`,
  `a_forwarded_device_link_approves_nothing`.
- **The confirmation form refuses a post from another site** with a token in
  a `SameSite=Strict` cookie (`__Host-sekisho_device`, 10 minutes) that must
  match the form's hidden `csrf` field (compared in constant time); the
  cookie is deleted once the form is used. Not ACH's `Origin` check: pages
  here send `Referrer-Policy: no-referrer`, under which browsers send
  `Origin: null` even on our own form posts. Test:
  `a_cross_site_confirm_is_refused`.
- The device callback: Dex's error denies the device (as in ACH), and so
  does a refused sign-in (a disabled user, an unknown local account, no
  Dex refresh token: a 403 page); Dex unreachable leaves it pending (a 503
  page); an expired device shows the unknown-code page. The exchange, the
  sign-in and the approval run on a task the browser can't cancel. Pages:
  "Signed in. Return to your terminal.", "Sign-in cancelled", "Sign-in
  refused", "That code didn't work" (with a link back to the form).
- The confirmation page names the client from `clients::find` and also
  says that someone who sent the person the code is trying to sign in as
  them. The form page fills the code in from `?user_code=`; nothing happens
  until it is submitted and confirmed.
- The device grant is `device::redeem`, which the token endpoint calls; so
  `tokens.rs` changed too (the grant added, its helpers `pub(crate)`). The
  signing key is checked before the poll, so an approved device's single
  issue isn't spent on a 503. A user disabled after approving gets
  `invalid_grant`.
- The in-process test harness moved to `tests/common/app.rs`, shared by
  `oauth.rs` and `device.rs`, and carries cookies. Its clock starts on a
  whole second: PostgreSQL keeps microseconds, so a limit then falls
  exactly where a test puts it (a mutant of the expiry check survived
  until then).
- ACH (`e81983b`, 2026-11-14) and Obot (`8443600ab`, 2026-11-13) were
  checked. Obot's device login is different: a person already signed in
  to Obot enters the code through a JSON API, with 8 characters from 32,
  for 5 minutes. Neither limits guesses at user codes specifically (Obot
  has a general 100 requests a second per IP for unauthenticated calls);
  Sekisho has no rate limiter yet. Deferred, to raise for plan 8.
- Extra tests: `only_clients_with_the_device_grant_start_it`,
  `a_disabled_user_cannot_approve_a_device`, `a_dex_error_denies_the_device`,
  `a_browser_leaving_the_callback_still_approves_the_device`,
  `a_forwarded_device_link_approves_nothing`,
  `a_cross_site_confirm_is_refused`, `a_forwarded_dex_link_signs_nobody_in`
  and `pages::cookies_are_read_and_written`.

"""

LEDGER_LINES = """\
Task 7: RED: cargo test -p sekisho-auth --test device → 12/12 FAILED (no device routes); --test oauth → a_forwarded_dex_link_signs_nobody_in FAILED (no binding cookie), 17 passed.
Task 7: note: ACH was first read at the user's clone without a fetch (1d5146e) and Obot not at all; the user corrected both (2026-11-14). Fetched: ACH main = origin/main = e81983b (server auth unchanged since 1d5146e; only the CLI's refreshSkew renamed), Obot main = origin/main = 8443600ab. Memory sekisho-consult-ach-obot updated: fetch the user's clones, check both.
Task 7: Ruling: every sign-in at Dex is bound to its browser (code flow too, a fix to Task 6): nonce = SHA-256 of a random cookie value (OIDC Core 15.5.2; no schema change), cookie __Host-sekisho_signin_<8 bytes of SHA-256(state), hex>, HttpOnly, SameSite=Lax, 10 min; the callback takes the request, then refuses a browser without it (400 page, no redirect, no Dex exchange) and always deletes the cookie; as ACH (per-pending __Host- Lax cookie) and Obot (auth-provider verify cookie) — cost if wrong: a browser that refuses cookies can't sign in.
Task 7: Ruling: the confirmation form's token against cross-site posts is a SameSite=Strict cookie (__Host-sekisho_device, 10 min) matched in constant time against a hidden csrf field, deleted once used; not ACH's Origin check, because Referrer-Policy: no-referrer makes browsers send Origin: null on our own posts — cost if wrong: one confirmation form per browser at a time (a second page replaces the first's token).
Task 7: Ruling: device callback: Dex's error denies the device (as ACH); a refused sign-in (disabled, unknown local account, no Dex refresh token) denies it (403 page); Dex unreachable leaves it pending (503 page); an expired device shows the unknown-code page; exchange, sign-in and approval on a spawned task — cost if wrong: a person who cancels at Dex by mistake restarts the CLI's sign-in.
Task 7: Ruling: the device grant is device::redeem called from tokens.rs, whose helpers became pub(crate), so the commit also takes tokens.rs (not in the brief's Files list); the signing key is checked before the poll; a user disabled after approving gets invalid_grant — cost if wrong: none.
Task 7: Ruling: tests: the in-process harness moved to tests/common/app.rs (oauth.rs and device.rs share it; it carries cookies; from_dex renamed back_from_dex for clippy); its clock starts on a whole second, since PostgreSQL keeps microseconds (mutant D6 of the expiry check survived before) — cost if wrong: none.
Task 7: deferred (raise for plan 8): no rate limit on user-code guesses or device_authorization; neither ACH nor Obot has a code-specific one (Obot: a general 100 req/s per IP unauthenticated).
Task 7: note: the first mutant script moved backups back, leaving restored files older than the mutant build, so cargo kept the last mutant's sekisho-store build (device_codes_expire_after_10_minutes failed with slow_down); files touched and the script now writes sources back. Every kill was real (each mutant writes its file fresh).
Task 7: GREEN (uncommitted): cargo test -p sekisho-auth → 13 unit + 14 device + 11 Dex (v2.46.1) + 18 OAuth passed; device and OAuth suites passed three runs; mutants (binding ignored ×2, form token ignored, device callback not spawned, Dex error leaves the device pending, refused sign-in leaves it pending, expiry < for <=) each fail their test; cargo test --workspace → 353 passed, 0 failed, 27 ignored (e2e); no Cargo.lock change; fmt clean; clippy -D warnings clean.
Task 7: awaiting the user's yes to commit (BASE d8a6966).
"""


def main():
    s = open(PLAN, encoding='utf-8').read()
    start, end = s.index('### Task 7:'), s.index('### Task 8:')
    sec = s[start:end]
    for step in ['Step 1: Write the failing tests', 'Step 2: Run', 'Step 3: Implement', 'Step 4: Run']:
        old = '- [ ] **' + step
        assert sec.count(old) == 1, step
        sec = sec.replace(old, '- [x] **' + step)
    assert '*As built' not in sec
    sec = sec.rstrip('\n') + '\n' + NOTE
    open(PLAN, 'w', encoding='utf-8', newline='\n').write(s[:start] + sec + s[end:])

    s = open(LEDGER, encoding='utf-8').read()
    assert 'Task 7: RED' not in s
    open(LEDGER, 'w', encoding='utf-8', newline='\n').write(s.rstrip('\n') + '\n' + LEDGER_LINES)

    s = open(INDEX, encoding='utf-8').read()
    old = "`27117e1`, `d8a6966`; D104 `20c1966`); next Task 7."
    assert s.count(old) == 1
    open(INDEX, 'w', encoding='utf-8', newline='\n').write(
        s.replace(old, "`27117e1`, `d8a6966`; D104 `20c1966`); Task 7 built and tested, awaiting commit."))


main()
print('done')
