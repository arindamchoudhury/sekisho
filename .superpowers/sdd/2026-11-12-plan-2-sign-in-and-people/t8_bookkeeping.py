"""Task 8 bookkeeping: tick steps 1-4, add the As built note, append the
ledger lines and update the plans index row."""

PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
LEDGER = '.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md'
INDEX = '.private/superpowers/plans/README.md'

NOTE = """
*As built (2026-11-14):*
- **Passwords follow NIST SP 800-63B-4, not the plan's 12 characters**
  (D121, decided by the user on 2026-11-14 after asking for the best way
  rather than ACH's or Obot's): at least 15 characters, at most 72 bytes,
  and zxcvbn's top score (more than 10^10 guesses) with the account's email
  and its parts, its name and `sekisho` as known words (D122, our call). No
  composition rules. `check_password(password, &context_words(email,
  name))`; `PasswordError { TooShort, TooLong, Guessable(Option<String>) }`,
  the hint being zxcvbn's warning. Measured before choosing: a score of 3
  accepted `Password1234567!` and a name with a year (`adalovelace2026!`);
  the top score refuses them and accepts phrases such as `my cat eats
  tulips on fridays`. New dependency `zxcvbn` 3.1.1 (MIT, 2026-04-24,
  default features off), with `fancy-regex` 0.18.0.
- What ACH and Obot do (ACH `f3e9348`, Obot `8443600ab`): ACH runs no local
  accounts (Dex is installed separately; admins come from identity-provider
  groups). Obot's local accounts hash with argon2id in its own database,
  check a 12 minimum with Go's `len` (bytes), compare its bootstrap token
  with plain `!=` and no delay, make the first owner from environment
  variables, sign a person out everywhere on an admin's reset, and have no
  recovery for a lost admin. Sekisho counts characters, adds the
  guessability check, compares in constant time with a queued delay, makes
  the first admin on `/setup`, and has `admin-link`.
- **Bootstrap tokens are checked one at a time**: a process-wide queue, and
  a wrong token holds it for a second, so parallel guesses gain nothing (a
  per-request delay alone doesn't slow them). Per replica. Test:
  `wrong_bootstrap_tokens_wait_their_turn`.
- `/setup`: a wrong token is 401 and the form again (email and name kept,
  never a secret); a password problem is 400; Dex unreachable or failing is
  503 (500 for an answer Sekisho refuses). A local account left by an
  earlier try whose Dex password failed is used again, and enabled if
  disabled; then the admin mark, then `complete_setup`.
- `/setup/{token}`: a used, expired or unknown link is a 404 page. Errors
  re-show the form (400; 503 or 500 when Dex fails, and the link stays
  usable). The password goes to Dex (bcrypt on a blocking thread; Dex's
  username is the name, or the email), then the link is used up, then a
  `make_admin` link marks the admin.
- `reset` and `delete` run on a task of their own, so a caller that hangs
  up can't leave Dex and Sekisho half changed. `reset` deletes the Dex
  password first (if Dex fails, nothing changes in Sekisho), then ends the
  sessions (`password_reset`) and deletes the Dex token, then makes a link
  (earlier unused ones stop working). `LocalError { NotLocal, Store, Dex,
  Interrupted }`.
- `local::admin_link(&Store, &Url, email, now)` holds the logic; `sekisho
  admin-link --email` prints the link (never logs it) and refuses a
  `SEKISHO_PUBLIC_URL` that isn't http or https. `sekisho-server` takes
  `sekisho-auth` as a dependency, so the commit also takes its
  `Cargo.toml`. Run once by hand against PostgreSQL 18: the account is made
  lowercased and local, not yet an admin, and the link is stored hashed.
- `pages::{field, alert}` for forms. The test harness gained `BOOTSTRAP` and
  `assert_page` (moved from `device.rs`); `sqlx` and `tracing-subscriber`
  are dev-dependencies.
- The never-stored test reads every row of every table (bytea as hex) and a
  TRACE log of the whole test binary, and finds no password (plain or hex),
  bcrypt hash, bootstrap token or setup token.
- Extra tests: `password_rules`, `a_dex_failure_keeps_the_link`,
  `deleting_a_local_account_removes_its_password_and_disables_it`,
  `only_local_accounts_are_reset_or_deleted`,
  `wrong_bootstrap_tokens_wait_their_turn`,
  `setup_pages_carry_their_security_headers`.

"""

LEDGER_LINES = """\
Task 8: note: ACH (f3e9348) and Obot (8443600ab) fetched and read first, under the new rule 7. ACH has no local accounts; Obot's localauth is the reference: argon2id in its own DB, a 12 minimum counted in bytes, a plain bootstrap compare without delay, the first owner from the environment, no lost-admin recovery.
Task 8: RED: cargo test -p sekisho-auth --test local --no-run → unresolved import sekisho_auth::local (after fixing three slips in the test code: uuid has no v4, no bcrypt cost parser, sqlx 0.9's AssertSqlSafe).
Task 8: note: the user asked (2026-11-14) whether we were copying ACH and Obot; they want them as inspiration and the best implementation possible. Rule 7, the plan skill and memory reworded ("learn from ACH and Obot; don't copy them"). Self-review found two copied choices: Task 7's "any Dex error denies the device" (ACH) and a per-request bootstrap delay that parallel guesses sidestep.
Task 8: Decision D121 (the user, 2026-11-14): local passwords at least 15 characters and at most 72 bytes, refused when easy to guess, no composition rules (NIST SP 800-63B-4; the plan said 12). In design 9.1, section 14 (owner-decided list and plan 2's list), decisions.tsv, plan 2's Global Constraints; audit 122/122.
Task 8: Ruling: D122 (our call): zxcvbn 3.1.1 judges passwords, its top score (more than 10^10 guesses) with the account's email and parts, name and parts and "sekisho" as context; a score of 3, first written into the docs, was measured to accept Password1234567! and adalovelace2026!, so the docs say 4 — cost if wrong: some people's reasonable passwords are refused (the message carries zxcvbn's hint).
Task 8: Ruling: check_password takes the context (check_password(password, &context_words(email, name))); PasswordError gains Guessable(Option<String>) and loses Copy — cost if wrong: none, Task 9 calls invite/reset, not check_password.
Task 8: Ruling: bootstrap tokens are checked one at a time in a process-wide queue and a wrong one holds it 1 s (per replica) — cost if wrong: during a flood of wrong guesses the real admin waits in the queue too (setup happens once).
Task 8: Ruling: reset and delete run on a spawned task; reset deletes the Dex password first, then sessions, then the Dex token, then the link; LocalError::Interrupted for a failed task — cost if wrong: none.
Task 8: Ruling: /setup reuses a local account left by an earlier try whose Dex password failed (enabling it if disabled); a race of two correct bootstrap submissions can make two admins before complete_setup refuses the second — cost if wrong: a second admin made by someone holding the bootstrap token.
Task 8: Ruling: admin_link lives in sekisho-auth (testable) and main.rs only reads SEKISHO_DATABASE_URL and SEKISHO_PUBLIC_URL (http/https) and prints; sekisho-server takes sekisho-auth, so its Cargo.toml joins the commit; the binary was run by hand against PostgreSQL 18 — cost if wrong: none.
Task 8: Ruling: the never-stored test scans every table's rows (bytea as hex) and a TRACE subscriber for the whole test binary; the harness's assert_page moved to tests/common/app.rs — cost if wrong: none.
Task 8: next (asked of the user with the commits): Task 7's device callback should deny only on Dex's access_denied and keep the device pending on other Dex errors; the code flow should pass server_error / temporarily_unavailable through rather than access_denied. Its own fix commit, test first, after Task 8's.
Task 8: GREEN (uncommitted): cargo test -p sekisho-auth -p sekisho-server → auth 13 unit + 14 device + 11 Dex + 13 local + 18 OAuth, server 8 unit + 21 API, all passed; mutants (score 3 accepted, context ignored, minimum in bytes, bootstrap not queued, no pause, admin link without admin, reset leaves sessions, link not used up, /setup never closes) each fail their test; cargo test --workspace → 366 passed, 0 failed, 27 ignored (e2e); pin-versions --lock --since HEAD → 2 new (zxcvbn 3.1.1, fancy-regex 0.18.0), 0 under 14 days; fmt clean; clippy -D warnings clean.
Task 8: awaiting the user's yes to commit (BASE 94fa512), with the rule 7 rewording and D121-D122 in decisions.tsv as their own commits.
"""


def main():
    s = open(PLAN, encoding='utf-8').read()
    start, end = s.index('### Task 8:'), s.index('### Task 9:')
    sec = s[start:end]
    for step in ['Step 1: Write the failing tests', 'Step 2: Run', 'Step 3: Implement', 'Step 4: Run']:
        old = '- [ ] **' + step
        assert sec.count(old) == 1, step
        sec = sec.replace(old, '- [x] **' + step)
    assert '*As built' not in sec
    sec = sec.rstrip('\n') + '\n' + NOTE
    open(PLAN, 'w', encoding='utf-8', newline='\n').write(s[:start] + sec + s[end:])

    s = open(LEDGER, encoding='utf-8').read()
    assert 'Task 8: RED' not in s
    open(LEDGER, 'w', encoding='utf-8', newline='\n').write(s.rstrip('\n') + '\n' + LEDGER_LINES)

    s = open(INDEX, encoding='utf-8').read()
    old = "`27117e1`, `d8a6966`, `cdec415`; D104 `20c1966`); next Task 8."
    assert s.count(old) == 1
    open(INDEX, 'w', encoding='utf-8', newline='\n').write(s.replace(
        old, "`27117e1`, `d8a6966`, `cdec415`; D104 `20c1966`); Task 8 built and tested, awaiting commit (passwords now D121–D122)."))


main()
print('done')
