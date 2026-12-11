"""Task 9 bookkeeping: tick steps 1-4, add the As built note, append the
ledger lines and update the plans index row."""

PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
LEDGER = '.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md'
INDEX = '.private/superpowers/plans/README.md'

NOTE = """
*As built (2026-11-14):*
- What ACH and Obot do (ACH `f3e9348`, Obot `8443600ab`): Obot refuses to
  remove its last owner or admin (`LastOwnerError`, `LastAdminError`) and
  makes a switch of auth provider verify the new one first; ACH's per-person
  action revokes keys one by one, collecting errors, and doesn't touch Dex.
  Sekisho: an admin can't un-mark, disable, offboard or delete themselves,
  can't leave or delete the Sekisho group that alone makes them an admin,
  and can't delete the connector they signed in through (all 409), so
  whoever acts stays an admin and signed in; offboarding is one transaction,
  then Dex.
- `auth::Caller { user: User, session, admin }`: the user is read from the
  database on every request (not the cache's `CachedUser`), so an admin
  mark or a disabling applies at the very next request; the cache gives the
  published keys and the ended sessions. 401s carry a message and
  `WWW-Authenticate: Bearer realm="sekisho"` (RFC 6750): sign in; the
  bootstrap token only works on /setup; session token expired; not a
  session token (environment keys work only on the gateway); session ended.
  `ApiError` gains `Unauthorized(String)`, `Forbidden` and `Unavailable`
  (503).
- `UserBody`: `admin` is the mark (what `PATCH` sets) and `admin_by_group`
  the groups' part; `idp_groups` is also in the answer, beside `groups`
  (Sekisho's).
- `POST /api/v1/me/keys`: an environment that doesn't exist and one the
  person can't use get the same 422 on `environment`, so the answer reveals
  no environment's name.
- Offboarding: Dex's `revoke_refresh` runs after the commit on a task the
  caller can't cancel, within Dex's timeout; `dex_refresh_revoked` is also
  `true` when Dex holds no sign-in of theirs.
- Connectors: a name of 1 to 100 characters; Dex's refusal is a 422 on
  `config` that neither quotes nor logs Dex's message (it may quote the
  config); Dex unreachable is 503.
- Sign-ins wait for Dex: `AppState::dex_ready()`, set by
  `app::register_with_dex(&state, retry)`; a layer on the sign-in routes
  answers 503 for `/oauth/authorize`, `/oauth/device/confirm` (pages) and
  `/oauth/device_authorization` (JSON) until then. `app::start_sign_in_upkeep(
  &state, KEY_ROTATION_CHECK, IDP_SWEEP_EVERY)` (1 h, 10 min). Both live in
  `app.rs` rather than `main.rs`, so tests can run them. `serve` makes the
  signing key before listening and loads the cache with the public URL
  without its trailing slash as issuer. Run by hand with no Dex: metadata,
  JWKS (one key) and `/setup` answered, a sign-in got 503, and registration
  was retried about every 15 s (after the first failure tonic's channel
  waits out the 10 s timeout).
- Settings: `ServerConfig.dex: DexSettings { issuer, http_url, grpc }`;
  `Settings.public_url` (a `Url`, its trailing slash trimmed except the
  root's) and `admin_groups` (any group name, such as GitHub's `org:team`).
  The public and Dex URLs also refuse user information; `SEKISHO_DEX_GRPC`
  refuses a scheme.
- Tests: the server's harness is `tests/common/mod.rs`, shared by `api.rs`
  and `people.rs`; its owner is a marked admin in `eng`, and keys are made
  through `/api/v1/me/keys`. `admin_routes_need_bootstrap_token` and
  `owners_and_persons_are_user_ids` gave way to `people.rs`. Extra tests:
  `sign_in_waits_for_dex_registration`; the connector test also covers an
  admin's own connector.
- `sekisho-server` takes `sekisho-auth` and `url`; the commit takes
  `Cargo.lock` (new edges only) and not `crates/sekisho-testkit`, which
  didn't change.

"""

LEDGER_LINES = """\
Task 9: note: ACH (f3e9348) and Obot (8443600ab) fetched and read under rule 7: Obot's LastOwnerError/LastAdminError and its auth-provider switch verification; ACH's revoke-keys collects per-key errors and skips Dex.
Task 9: RED: cargo test -p sekisho-server --no-run → 8 errors in the lib tests (no dex on ServerConfig, no public_url or admin_groups on Settings); the integration tests followed once those existed.
Task 9: note: Docker Desktop had stopped during the usage-limit pause; restarted (10 s).
Task 9: Ruling: Caller holds the stored User, read on every request, not the cache's CachedUser — so admin marks and disabling apply at the next request, as the design's "read live" says — cost if wrong: one query per API request.
Task 9: Ruling: 401s carry a message and WWW-Authenticate: Bearer realm="sekisho" (RFC 6750); ApiError gains Unauthorized(String), Forbidden, Unavailable (503) — cost if wrong: wording.
Task 9: Ruling: self-protection beyond the brief: an admin can't leave or delete the Sekisho group that alone makes them one, delete their own local account, or delete the connector they signed in through (409); Obot's last-admin checks follow from "whoever acts stays an admin" — cost if wrong: an admin needs another admin for these.
Task 9: Ruling: POST /api/v1/me/keys answers an unknown and an unusable environment with the same 422 on environment — cost if wrong: none.
Task 9: Ruling: UserBody's admin is the mark; admin_by_group the groups' part; idp_groups added — cost if wrong: one field.
Task 9: Ruling: offboarding's Dex revocation runs after the commit on a spawned task within DEX_TIMEOUT; dex_refresh_revoked is true when Dex holds nothing for the person — cost if wrong: an admin reads "true" for someone who never signed in through Dex.
Task 9: Ruling: connectors: name 1-100 characters; Dex's Invalid is 422 on config without quoting or logging Dex's message — cost if wrong: harder debugging of a bad connector config.
Task 9: Ruling: sign-ins wait for Dex through AppState::dex_ready and a layer on /oauth/authorize, /oauth/device/confirm and /oauth/device_authorization; register_with_dex and start_sign_in_upkeep live in app.rs (testable); serve rotates the signing key before listening — cost if wrong: none.
Task 9: Ruling: Settings.public_url stays a Url with its trailing slash trimmed (the root keeps "/", as a Url must); admin groups take any name; public and Dex URLs refuse user information — cost if wrong: none.
Task 9: Ruling: tests: the server harness moved to tests/common/mod.rs; admin_routes_need_bootstrap_token and owners_and_persons_are_user_ids removed (people.rs covers both); the commit takes Cargo.lock, not crates/sekisho-testkit (unchanged) — cost if wrong: none.
Task 9: note: sekisho serve run by hand with no Dex: metadata, JWKS (one key), /setup answered; a sign-in 503; the bootstrap token on the API named /setup; registration retried about every 15 s (tonic's channel waits out the 10 s timeout after the first failure).
Task 9: GREEN (uncommitted): cargo test -p sekisho-server → 9 unit + 19 API + 14 people passed; mutants (non-admin passes, admin groups ignored, bootstrap not named, ended sessions accepted, disabled users accepted, self un-mark, leaving one's admin group, unknown environment answered differently, someone else's key, every environment listed, Dex revocation always done, sign-in before registration, own connector deleted, config of any shape) each fail their test; cargo test --workspace → 381 passed, 0 failed, 27 ignored (e2e); pin-versions --lock --since HEAD → 0 new; fmt clean; clippy -D warnings clean.
Task 9: awaiting the user's yes to commit (BASE af72044).
"""


def main():
    s = open(PLAN, encoding='utf-8').read()
    start, end = s.index('### Task 9:'), s.index('### Task 10:')
    sec = s[start:end]
    for step in ['Step 1: Write the failing tests', 'Step 2: Run', 'Step 3: Implement', 'Step 4: Run']:
        old = '- [ ] **' + step
        assert sec.count(old) == 1, step
        sec = sec.replace(old, '- [x] **' + step)
    assert '*As built' not in sec
    sec = sec.rstrip('\n') + '\n' + NOTE
    open(PLAN, 'w', encoding='utf-8', newline='\n').write(s[:start] + sec + s[end:])

    s = open(LEDGER, encoding='utf-8').read()
    assert 'Task 9: RED' not in s
    open(LEDGER, 'w', encoding='utf-8', newline='\n').write(s.rstrip('\n') + '\n' + LEDGER_LINES)

    s = open(INDEX, encoding='utf-8').read()
    old = "Task 7's Dex-error fix `af72044`); next Task 9."
    assert s.count(old) == 1
    open(INDEX, 'w', encoding='utf-8', newline='\n').write(
        s.replace(old, "Task 7's Dex-error fix `af72044`); Task 9 built and tested, awaiting commit."))


main()
print('done')
