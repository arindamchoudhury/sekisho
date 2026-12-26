### Task 11: Sessions end at an absolute limit (M4; D353, D366)

**Text reviewed before building (2026-12-26):** three Opus reviewers and a
judge (`task-11-text-review-judge.md` in the ledger folder): 4 Important
and 13 Minor points upheld and applied below, 11 rejected in whole or in
part. The choices they settled are our calls and part of D366.

**Found in the code (2026-12-21, checked again 2026-12-26):**
- `SESSION_IDLE` in `sekisho-store/src/sessions.rs` is 30 days, and
  `rotate` moves `idle_expires_at` to `now + SESSION_IDLE` on every
  refresh, so a session used weekly never ends. MCP clients' sessions are
  rows in the same table (`create_session_for`, with `resource`), so one
  change covers them.
- The access token's `exp` is `now + access_lifetime` (`tokens()` in
  `sekisho-auth/src/tokens.rs`), and `expires_in` is the full lifetime
  whatever `exp` is. The CLI trusts `expires_in`: capping `exp` alone would
  give nearly every session's end up to 55 minutes of 401 `token_expired`
  instead of "your Sekisho session has ended".
- A delegated token takes its subject token's `exp`, and the exchanges ask
  `session_live` (`exchange.rs`). So capping the access token's `exp`, and
  checking the end in `begin_refresh` and `session_live`, bounds every
  token, `--as` included, except the gateway's own subject token (60 s) and
  the caller token (120 s), which can end that much later. Neither opens
  anything at Sekisho past the end.
- The hooks don't look at `exp` again once a stream runs: they ask only
  whether the session has ended, which today a refresh or the hourly purge
  writes. Without more, a stream would go on for up to an hour.
- **Dex's own limits stay unset.** `e2e/dex.yaml` sets only
  `reuseInterval: 30s`. Unset means no limit in Dex v2.46.1, which is "at
  least as long" (D353). A value would do harm: Dex counts
  `absoluteLifetime` from the last sign-in, and the daily check of key
  owners uses the same Dex token, so at 720 h everyone's keys, and the
  agent keys they made, would turn invalid and their connected accounts be
  deleted 30 days after their last sign-in.
- **Correction to the research note:** `plan-6-standards.md` says a refresh
  Dex refuses at its `absoluteLifetime` surfaces as 503. Dex answers 400
  `invalid_grant` "Refresh token expired.", and `token_error`
  (`sekisho-auth/src/dex.rs`) maps every 400 to `DexError::Refused`, which
  is `invalid_grant` to the client. Step 1 has a test against Dex.

**The rules:**
- **One end.** A session has one end, `absolute_expires_at`, set at sign-in
  and never moved. With the limit at most 30 days it is also the idle limit
  D353 names, so `idle_expires_at` goes. A comment beside the setting's
  maximum says that raising it above 30 days needs an idle end again. The
  owner confirmed one limit, with no shorter one for unused sessions
  (2026-12-26, D353).
- **Whole seconds.** The end is stored in whole seconds (rounded down), so
  `exp` can be exactly the end.
- **When it takes effect.** New requests stop at the end exactly, by `exp`.
  Streams and calls already running are cut within about a minute of it.
- **What it leaves alone.** `absolute_limit` removes no connected account
  and touches no key.
- **Order in `begin_refresh`** for the current token: another client;
  already ended; `absolute_expires_at <= now` (end it as `absolute_limit`,
  commit, `Expired`); live. A rotated-away token goes the way it does now,
  also past the end: refused within 10 s, else the session ends as
  `reused`, since that is theft. The first end written stays.
- **A refresh that crosses the end.** After Dex answers and before the key
  is read, if `absolute_expires_at <= now`, `refresh` ends the session
  through its lock (`absolute_limit`), commits, records `session_expired`
  and answers `invalid_grant`. It rotates nothing and doesn't store what Dex
  said about the person; the next sign-in does.
- **Records.** A refused refresh is recorded with `session_expired`, as
  now. A `session.ended` of `absolute_limit` has the actor `system`, the
  person as target, and `expired_at` (the end, RFC 3339) in `details`
  beside `session` and `client_id`; `idle_since` goes.
- **A session's last 5 minutes.** The CLI refreshes for every request then,
  since no token has more left. Accepted: it is slower, nothing fails, and
  it ends with "your Sekisho session has ended". No CLI code changes.

**Files:**
- Create: `crates/sekisho-store/migrations/0029_session_absolute_end.sql`,
  `crates/sekisho-server/src/api/sign_in_settings.rs`
- Modify:
  - `crates/sekisho-store/src/sessions.rs`: `create_session_for` sets the
    end; `rotate` moves none; `begin_refresh` and `session_live` read it;
    `RefreshCheck::Idle` becomes `RefreshCheck::Expired`;
    `end_expired_sessions` replaces `end_idle_sessions`;
    `purge_sign_in_records` no longer ends sessions and deletes those that
    ended more than 7 days ago, as before. `SESSION_IDLE`, still used to
    purge registered clients 30 days after their last use, is renamed
    `CLIENTS_KEPT`
  - `crates/sekisho-store/src/install.rs` (the setting),
    `crates/sekisho-store/src/audit/change.rs` (`SignInSettingsRecord`)
  - `crates/sekisho-core/src/audit.rs`: only a comment that `idle` stays in
    `REASONS` for older records; `absolute_limit` is there already
  - `crates/sekisho-auth/src/tokens.rs`: `tokens()` sets `exp` to the
    earlier of `now + access_lifetime` and `absolute_expires_at`, and
    `expires_in` to `exp - iat`; the refresh that crosses the end.
    `refresh_token_expires_in` is not sent, as before
  - `crates/sekisho-server/src/{app,main}.rs` (`start_session_ends`),
    `src/api/mod.rs`, `src/api/audited.rs` (`PUT /api/v1/sign-in-settings`
    in `AUDITED`; `setting.changed` leaves `ELSEWHERE`)
  - `crates/sekisho-testkit/src/audit.rs` (`"setting."` in `CHANGES`)
  - `e2e/dex.yaml`: a comment and no value: "`absoluteLifetime` and
    `validIfNotUsedFor` stay unset, which in Dex means no limit. Sekisho
    ends sessions itself, and the daily check of key owners uses the same
    Dex token."
- Test: the files Step 1 names, and
  `crates/sekisho-server/tests/audit_coverage.rs` (`11..=17` becomes
  `12..=17`)

**Interfaces:**
- Migration 0029, in one transaction (run once on `postgres:18` by the
  review):

  ```sql
  alter table sessions add column absolute_expires_at timestamptz;
  update sessions set absolute_expires_at =
    date_trunc('second', created_at + interval '7 days');
  alter table sessions alter column absolute_expires_at set not null,
    drop column idle_expires_at;
  create index sessions_open_end on sessions (absolute_expires_at)
    where ended_at is null;
  ```

  No default: an insert that forgets the end must fail. Sessions older than
  7 days are ended and recorded at the first tick after the new `serve`
  starts, whether or not anybody uses them. The access tokens they still
  have stop with them, since ended sessions are known for 65 minutes.
- `Store::end_expired_sessions(&self, now, ctx) -> Result<u64>`: open
  sessions with `absolute_expires_at <= now`, 500 a transaction, `for update
  skip locked`, ended as `absolute_limit`, one record each, `Sessions`
  announced in the same transaction. It locks session rows only, so the
  order (person, sessions, Dex token) stands.
- `start_session_ends(store: Store, every: Duration) -> JoinHandle<()>`
  (`app.rs`, started in `main.rs`): a task of its own, `SESSION_END_EVERY` =
  60 s, first tick at once, on every replica. A failure is logged and tried
  again at the next tick. Not in `start_sign_in_upkeep`: its loop waits for
  the daily check at Dex, which would delay the minute.
- `GET /api/v1/sign-in-settings` → 200 `{"session_lifetime_hours": 168}`,
  the default when never set. `PUT` takes and answers the same body, a whole
  number from 1 to 720. Outside that: 422 on `session_lifetime_hours`. A
  missing or unknown field, a fraction or a string: 400 (`ApiJson`,
  `deny_unknown_fields`). Both admin only: 403, or 401 without a credential.
- `Store::session_lifetime_hours(&self) -> Result<i64>` and
  `Store::set_session_lifetime_hours(&self, hours: i64, now, ctx) ->
  Result<()>` (`Validation` outside 1–720). Stored in `install_settings` as
  `session_lifetime_hours`, in decimal; no row is 168. A value that can't be
  read or is out of bounds is an error, so no session opens (fail closed).
- The setter takes `lock_settings`, reads the value before under it, and
  writes `record_change("setting.changed", Target { kind: "setting", id:
  None, name: "session_lifetime_hours" }, before, after)` in the same
  transaction, both states `{"session_lifetime_hours": n}`, `before` being
  168 when it was never set. The same value again: 200, nothing written or
  recorded (D378).
- `create_session_for` reads the setting on its own transaction's
  connection. No replica caches it. A change applies to new sessions only.

- [ ] **Step 1: Write the failing tests:**
  - `sekisho-store/tests/sign_in_state.rs`:
    `a_session_isnt_live_from_its_end_on` (`session_live` and
    `begin_refresh` at one second before and at the end);
    `a_new_limit_applies_to_new_sessions_only` (also through a refresh of
    the old one); `sessions_get_an_end_at_the_upgrade`, made as
    `migration_0008_keeps_existing_providers` (`providers_models.rs`):
    0001–0028, rows (open for 8 days and refreshed an hour ago, open for 1
    day, open for 8 days with a `resource`, already ended), then
    `Store::migrate`; afterwards `end_expired_sessions` ends exactly the two
    old open ones.
  - `sekisho-store/tests/admin_changes.rs`:
    `a_new_session_limit_is_recorded` (first `before` 168; the same value
    and refused ones, 0 and 721, record nothing).
  - `sekisho-auth/tests/oauth.rs`: `refreshing_never_moves_the_absolute_end`
    (daily; refused on day 7; exactly one `session.ended` and one
    `token.refresh_refused` `session_expired`);
    `an_access_token_never_outlives_its_session` (a refresh 2 minutes before
    the end: `exp` is the end and `expires_in` is 120; a session's first
    token: `expires_in` is 3600); `a_refresh_that_crosses_the_end_is_refused`
    (`T::refresh_racing` runs `t.advance(...)` while Dex answers; one
    `session.ended`, no new token).
  - `sekisho-auth/tests/mcp_sign_in.rs`:
    `an_mcp_clients_session_has_the_same_end`.
  - `sekisho-auth/tests/exchange.rs`: a token exchanged 2 minutes before the
    end has that end as `exp`; a subject token signed with `signed()` and an
    `exp` past the end, as one from before the upgrade, is refused and
    recorded `session_ended`. `exchange_agent.rs`: the first of these for
    `--as`.
  - `sekisho-auth/tests/dex.rs`,
    `dex_refuses_a_refresh_past_its_absolute_lifetime`, with a variant of
    `dex_with` in `tests/common/mod.rs` that adds lines under
    `refreshTokens`: with `absoluteLifetime: 5s`, sign in, wait 6 s, refresh
    once: `DexError::Refused` whose text contains `expired`. Never refresh
    within the 5 s. This one is expected to pass at once: it guards the next
    Dex pin.
  - `sekisho-mcp/tests/exchange.rs`: the gateway's exchange is refused once
    the session's end has passed.
  - `sekisho-hooks/tests/extproc.rs`,
    `a_session_past_its_end_has_its_stream_cut`: open a stream, move
    `absolute_expires_at` back by SQL, call `end_expired_sessions`, expect
    `session_ended`.
  - `sekisho-server/tests/people.rs`,
    `sessions_past_their_end_are_ended_by_themselves`: `start_session_ends`
    at 50 ms ends one, with no refresh and no purge.
  - `sekisho-server/tests/api.rs`:
    `admins_read_and_replace_the_sign_in_settings` (default, 1 and 720
    taken, 0 and 721 are 422 naming the field, a fraction and an unknown
    field 400, 403 for a person on GET and PUT, 401 for nobody).
  - e2e `people`, `a_session_ends_at_its_limit`: move one session's
    `absolute_expires_at` to `date_trunc('second', now()) + interval '10 s'`
    with `psql`; a refresh gives `expires_in` of 10 or less, and that token
    works at the gateway; after the end the gateway answers 401; **without a
    refresh** the database has one `session.ended` `absolute_limit` within
    75 s; then a refresh is 400 `invalid_grant`. Don't assert the gateway's
    reason: it is `token_expired` or `session_ended`, depending on when the
    minute's tick falls.

  These tests change with the rule, not the rule for them:
  `sign_in_state.rs` (`refresh_tokens_rotate_and_are_stored_hashed`: the end
  is 7 days after sign-in and doesn't move; `sessions_end_after_30_idle_days`
  is replaced by the ones above; the purge test calls `end_expired_sessions`
  first), `account_events.rs` (the `idle` way becomes `absolute_limit`;
  `an_idle_session_is_recorded_before_it_is_purged` becomes the same test
  for sessions past their end, 600 rows and two callers at once;
  `ending_3000_sessions_at_once_records_each`'s insert), the insert in
  `sekisho-store/tests/people.rs`, `sekisho-server/tests/people.rs` (it ends
  an unused session through the purge: `end_expired_sessions` instead), and
  `sekisho-store/tests/oauth_clients.rs` (its refresh on day 20 moves to day
  5).
- [ ] **Step 2: Run** them. Expected: FAIL, except the Dex test.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the suites of `sekisho-store`, `-auth`, `-hooks`,
  `-mcp`, `-server` and `-testkit`, then e2e `people` once. PASS.
- [ ] **Step 5: Docs:**
  - `docs/people-and-sign-in.md`: sessions end 7 days after sign-in by
    default, however much they are used, MCP clients' and `--as` too; how to
    change it. "A change applies to sessions opened after it. Shortening the
    limit ends no session: to end someone's now, disable or offboard them.
    The limit doesn't touch environment keys or connected accounts, so CI
    should use a key, not a signed-in session." Also the streams paragraph,
    the "works for an hour" line and the claims table (`exp`: "an hour
    later, or when the session ends, if sooner"). And: "Leave Dex's
    `expiry.refreshTokens.absoluteLifetime` and `validIfNotUsedFor` unset.
    Unset means no limit, and Sekisho ends sessions itself. If you must set
    `absoluteLifetime`, it is also how often everyone who owns an
    environment key has to sign in: when it runs out, the daily check ends
    their sessions, removes their connected accounts, and makes their keys,
    and the agent keys they made, invalid until they sign in again. Make it
    at least a day longer than the session lifetime."
  - `docs/running.md`: one sentence in the Dex row, linking to that;
    upgrading: stop every old replica **before `sekisho migrate`** (from
    then on one can't sign anybody in or refresh); people and coding tools
    whose sign-in is older than 7 days sign in again, each with one
    `session.ended` record; 7 days applies at the upgrade whatever is set
    later; keys and connected accounts aren't affected.
  - `docs/api.md`: the route.
  - `docs/audit.md`: `absolute_limit` among `session.ended`'s reasons and in
    "Why a session ended" ("its time was up; the record says when. Sekisho
    looks once a minute"); `idle` only as "found in records from before
    sessions had a limit"; `setting.changed` in "Providers, environments,
    catalogs and settings"; "a session that nobody used" in "Who did it"
    becomes "a session whose time is up".
  - `docs/cli.md`: "or 30 days without a refresh" (`sekisho token`) becomes
    "or its time is up: 7 days after signing in, unless your admin set
    another limit"; after a `logout` that couldn't reach Sekisho, the
    session lasts "until its time is up".
  - `docs/mcp.md`: a tool's own session ends "7 days after it signed in,
    however much it is used, unless an admin set another limit; the tool
    then signs in again". Streams of a session that ran out are cut within
    about a minute (here, and where the bridge's streams are described). Use
    with nobody at the keyboard belongs on an environment key.
  - `docs/gateway.md`, "While a request runs": the same minute.

  Ask, then commit `feat(auth): sessions end at an absolute limit, 7 days by
  default (M4, D353, D366)`.

---

