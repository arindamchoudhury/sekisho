# Task 11 text review: tests and docs

Reviewer 3 of 3, at `f4c4ae9`. Text: `2026-12-21-plan-6-audit-and-alerts.md`
lines 1829-1910. Read only; no suite was run. Dex facts are read from
dexidp/dex at tag `v2.46.1`.

**0 Critical, 8 Important, 6 Minor.**

## The named tests

| Test | Can it be written as described? | Fails today, for the right reason? | Verdict |
|---|---|---|---|
| `refreshing_never_moves_the_absolute_end` | Yes, but only in `sekisho-auth/tests/oauth.rs` (`invalid_grant` and `token.refresh_refused` are written there, not in the store). `T::advance` moves the clock (`common/app.rs:194`), partitions exist two months ahead (`audit/partitions.rs:23`). No real waiting | Yes | Keep. Name the refusal's reason (finding 4) and assert exactly one `session.ended` |
| `the_idle_end_never_passes_the_absolute_end` | Yes, store | Yes | Only ever an equality: the idle end always equals the absolute end (finding 4) |
| `an_access_token_never_outlives_its_session` | Yes, `oauth.rs` | Yes, for `exp` | Misses `expires_in` (finding 2) |
| `an_mcp_clients_session_has_the_same_end` | Not in a listed file: `redeem`, `refresh`, `claims` for a resource are private to `tests/mcp_sign_in.rs:174-196` | Yes | Move to `mcp_sign_in.rs` |
| `an_exchange_after_the_end_is_refused` | Helpers are in `tests/exchange.rs` and `tests/exchange_agent.rs`, not listed | Yes, but refused by the token's `exp`; never reaches `session_live` | Doesn't test the check the text adds (finding 3) |
| `existing_sessions_get_an_end_at_the_upgrade` | Yes, the repository has the pattern (finding 11) | Yes | Say which rows, and what the first purge does with them |
| `the_setting_is_bounded_and_recorded` | Yes for the store; no listed file can test the route | Yes | Half a test (finding 7) |
| `a_dex_refusal_at_its_absolute_lifetime_is_invalid_grant` | No: no helper for another Dex config; `tests/dex.rs` has no Sekisho in it | No: passes before the change | Rewrite (finding 5) |

## Important

### 1. The docs would tell admins to set a Dex limit that switches off people's keys and deletes their connected accounts

- **Where:** Docs: "Dex's `absoluteLifetime` must be at least as long, and
  what happens if it isn't"; Files: "`e2e/dex.yaml`
  (`expiry.refreshTokens.absoluteLifetime: 720h` …)".
- **Wrong:** the text treats a Dex refusal as "sign in again". It is much
  more, and it also hits people with no session.
  - A refusal calls `mark_idp_refused`: every session of the person ends,
    their Dex token goes, **their environment keys become invalid, and
    their connected accounts at MCP servers are forgotten**
    (`sekisho-store/src/dex_tokens.rs:222-250`, `forget_users`).
  - The daily check replays the Dex token of everyone who owns an active
    key (`sekisho-auth/src/sweep.rs`, `dex_tokens.rs:claim_idp_checks`), so
    it needs no session.
  - Dex counts `absoluteLifetime` from the token's `CreatedAt`, the latest
    sign-in (`server/tokens/refresh_lookup.go`, `CompletelyExpired(refresh.CreatedAt)`).
- **What goes wrong:** with `720h`, someone who made a CI key and doesn't
  sign in for 30 days loses the key. With `168h`, which satisfies "at least
  as long" as the 7-day default, that happens every week. The record says
  `idp_refused`, which `docs/audit.md:114` explains as "the identity
  provider no longer vouches for the person".
  Today no limit is set, and in Dex an unset one means none
  (`refresh_strategy.go`: `if s.absoluteLifetime == 0 { return false }`).
  `docs/running.md` calls the e2e stack "a complete working example" to copy
  the shape of, so the `720h` would be copied. Also, at the 30-day maximum
  `720h` is not enough: Dex's token is made just before Sekisho's session,
  so Dex can refuse first.
- **Change:** the docs say: leave Dex's `absoluteLifetime` and
  `validIfNotUsedFor` unset, since Dex's default is no limit. If you must set
  one, it is also the longest a person's **keys and connected accounts** last
  without that person signing in, and it must be longer than the session
  limit. Put it in `docs/people-and-sign-in.md` and in the Dex row of
  `docs/running.md:15`, which is where an admin reads what Dex's config needs
  and which the text leaves out. Leave `e2e/dex.yaml` without the limits, or
  give it that comment. Add a test in `oauth.rs` next to
  `the_sweep_makes_a_dropped_owners_keys_invalid` (or point to it) as the
  source of the sentence.

### 2. No test looks at `expires_in`, and the text doesn't ask to cap it

- **Where:** "the access token's `exp` is never past the absolute end";
  test "(issued 2 minutes before the end, `exp` is the end)".
- **Evidence:** `tokens.rs:205` sends
  `"expires_in": state.access_lifetime.whole_seconds()`, apart from `exp`.
  The CLI computes the token's end from `expires_in` alone
  (`sekisho-cli/src/token.rs:112`, `login.rs:108`).
- **What goes wrong:** built as written, all named tests pass and the answer
  says 3600 for a token that lives 120 s. The CLI then hands out a dead token
  for up to 55 minutes, and `sekisho run` and `sekisho mcp` get 401s, instead of
  "your Sekisho session has ended".
- **Change:** the text says `expires_in` is `exp - iat`; the test asserts
  `expires_in == 120` and `exp == end`, for a refresh and for a session's
  first token.

### 3. The `session_live` check has no test, and `--as` and exchanged tokens aren't named

- **Where:** "checking it in `begin_refresh` and `session_live`, bounds every
  token, `--as` included"; test `an_exchange_after_the_end_is_refused`.
- **Evidence:** `live_subject` verifies the token first
  (`exchange.rs:164-181`), and `exp <= now` is refused
  (`session_token.rs:427`). With `exp` capped, a normal subject token used
  after the end fails there as `token_expired`; `session_live`
  (`exchange.rs:196`) isn't reached. The other caller, the gateway's token
  exchange (`sekisho-mcp/src/exchange.rs:176`), isn't mentioned at all.
  Rotation and creation cut the idle end to the absolute one, so for new
  sessions the old idle check hides a missing absolute check. It shows only
  for sessions from before 0029, whose `idle_expires_at` stays up to 30 days
  on.
- **What goes wrong:** forgetting the column in `session_live` passes every
  test. Review Focus 5 names the `--as` exchange and has no test of its own.
- **Change:** name four:
  1. store: `session_live` is false at the end, for a row whose
     `idle_expires_at` is later (the shape 0029 leaves);
  2. `exchange.rs`: a subject token signed with `signed()` (`:68`) and an
     `exp` past the end, as one issued before the upgrade, is refused and
     recorded `session_ended`;
  3. `exchange.rs` and `exchange_agent.rs`: a token exchanged 2 minutes before
     the end, for an MCP endpoint and with `agent`, has `exp` equal to the end
     (`it_lasts_an_hour_at_most`, `:169`, only checks one hour);
  4. `sekisho-mcp/tests/exchange.rs`: the gateway's exchange after the end is
     refused.

### 4. With this change a session can no longer go idle; tests and `docs/audit.md` still say it can

- **Where:** "for one nobody refreshes, where the absolute end came no later
  than the idle one"; "sets the idle end to the earlier of …".
- **Evidence:** the limit is at most 30 days from sign-in, and the idle end is
  30 days from the *latest* refresh, so the absolute end is always the same
  or earlier. The text's tie rule gives `absolute_limit`. 0029 gives old
  sessions 7 days from `created_at`, so the same holds for them. The reason
  `idle` is never recorded again.
- **What goes wrong:**
  - Tests that get `idle` through the API can't: `sign_in_state.rs:244`
    (`sessions_end_after_30_idle_days`, which refreshes on day 29 and expects
    success), `account_events.rs:107-153` (the `idle` way, 31 days old),
    `sekisho-server/tests/people.rs:1764-1777` (a purge 31 days on expects
    `idle`). An implementer meets three red tests with no instruction.
  - `docs/audit.md:115`, "`idle`: nobody used it for 30 days", describes
    something that no longer happens.
  - `oauth.rs:1550` expects `session_expired` for a refresh after 31 days. The
    text asks for "a `token.refresh_refused` record" without its reason, so
    whether that test stays is a guess.
- **Change:** say it in the text. `sessions_end_after_30_idle_days` becomes
  the absolute-end test; the `ways` table in `account_events.rs` gets
  `absolute_limit`; the `idle` branch, if kept, is tested only with a row made
  by SQL; the refresh's reason stays `session_expired`. `docs/audit.md` says
  `idle` is found only in records from before this release.

### 5. The Dex test can't be written as described, wouldn't fail first, and could pass for another refusal

- **Where:** "in `sekisho-auth`, against the test Dex with `absoluteLifetime:
  1m`: `a_dex_refusal_at_its_absolute_lifetime_is_invalid_grant`"; "Run them.
  Expected: FAIL".
- **Evidence:**
  - `common::dex_with` takes only `connectors_crud: bool`; the config is one
    `include_str!` shared by every Dex test (`tests/common/mod.rs:29, 81, 105`).
    The text lists neither file. Putting `1m` in the shared `dex.yaml` would
    bound every other Dex test.
  - `tests/dex.rs` drives `DexClient` alone; the Sekisho app in
    `common/app.rs` is wired to `FakeDex`. So the test can prove
    `DexError::Refused`, not `invalid_grant`. The second half has a test:
    `a_dex_refusal_ends_every_session_of_the_user` (`oauth.rs:452`).
  - It waits over 60 s of real time for nothing: Dex takes any Go duration.
  - `token_error` makes every 400 a `Refused` (`dex.rs:292`), so a token that
    was "already claimed" would pass the test too.
  - The behaviour exists already, so it passes before the change.
  - The claimed answer is wrong for the pin: v2.46.1 answers 400
    **`invalid_grant`** "Refresh token expired." (`server/grants/refresh.go`,
    `refreshLookupError`), not `invalid_request`.
- **Change:** a `dex_config(extra)` variant of `start_dex` that adds
  `absoluteLifetime: 5s` to the YAML; test
  `dex_refuses_a_refresh_past_its_absolute_lifetime` in `tests/dex.rs`: sign
  in, sleep 6 s (the lifetime starts at the code's exchange, so a slow machine
  only makes it later), refresh once, and assert `DexError::Refused` whose text
  contains `expired`. Don't refresh inside the 5 s: that would be the flaky
  part. Say that it is expected to pass at once, and correct the text's
  `invalid_request`.

### 6. Nothing tests a request through the gateway at the end, and a running stream goes on for up to an hour

- **Where:** Review Focus 5: "a gateway request with a token issued before the
  end all stop at the end … (Task 11)"; Test: "e2e `people`" with no test named;
  D366: "the hooks check it on every request".
- **Evidence:**
  - No named test is in `sekisho-hooks` or `sekisho-e2e`. Running `people`
    "once" proves only that its old tests still pass.
  - A stream is cut only when the session is in the cache's ended set; "The
    token's own expiry isn't checked again: a stream outlives it"
    (`sekisho-hooks/src/extproc.rs:177-181`, tested by
    `an_expiring_token_keeps_its_stream`, `extproc.rs:743`). At the absolute
    end nobody writes `ended_at` until someone refreshes or the hourly purge
    runs (`sekisho-server/src/app.rs:415-450`). So a model stream, or an MCP
    client's stream for server messages, lasts up to an hour past the end and
    is then cut.
- **What goes wrong:** the limit isn't proven where it matters, and the docs
  promise "about a second" (finding 8).
- **Change:**
  - hooks: a token whose `exp` is the end is 401 `token_expired` at the end; a
    stream open past the end is cut with `session_ended` once
    `purge_sign_in_records` ran.
  - e2e `people`, `a_session_ends_at_its_limit`: the setting can't go below an
    hour, so move one session's `absolute_expires_at` to `now() + 10 s` with
    `psql` (as `tests/audit.rs:178-191` reads the database); refresh and see
    `expires_in` of 10 or less (the stack's tokens last 20 s,
    `e2e/docker-compose.yml:126`); after 11 s the gateway answers 401 and the
    refresh 400 `invalid_grant`; the database has one `session.ended` with
    `absolute_limit`. Wait on the outcome with a deadline, not on one sleep.
  - State whether an hour's delay for streams is accepted. If so, it is
    documented; if not, the text needs a cut at the end.

### 7. The setting's route has no test, and "new sessions only" has none either

- **Where:** "`GET/PUT /api/v1/sign-in-settings`, admin only, recorded as
  `setting.changed`"; "A change applies to new sessions only"; Test: only
  `sekisho-store`, `sekisho-auth`, e2e `people`.
- **Evidence:** the like of it is in `sekisho-server/tests/api.rs:1638`
  (`admins_read_and_replace_the_mcp_settings`); the store's half in
  `sekisho-store/tests/admin_changes.rs:3320` (`new_mcp_settings_are_recorded`).
  Neither file is listed.
- **What goes wrong:** a route that any signed-in person can call, or a 500
  instead of a 422, passes. So does a setting nobody reads: no test opens a
  session *after* a change and looks at its end.
- **Change:** add `sekisho-server/tests/api.rs`: GET answers the default of 7
  days; a person gets 403 on GET **and PUT**, nobody 401; 59 minutes and 30
  days plus a second are 422 naming the field, 1 hour and 30 days are taken;
  an unknown field is 400. Add to `admin_changes.rs`: the row's actor,
  credential, target (the setting's name), `before` and `after` (the first
  `before` is the default, though nothing is stored); the same value again
  writes no row (D378); a refused value writes none. Add to
  `sign_in_state.rs`: after a change to 1 hour a session open before keeps its
  end, also through a refresh, and a new one ends in an hour. The text also
  has to fix the body's field and unit, or the docs and the test can't be
  written.

### 8. Four pages with sentences this makes false aren't in the list of docs

- **Where:** "Docs: `docs/people-and-sign-in.md` …, `docs/running.md` …,
  `docs/api.md` (the route)".
- **Evidence and change:**

| Place | Says now | Must say |
|---|---|---|
| `docs/audit.md:76` | `session.ended`'s reasons | add `absolute_limit` |
| `docs/audit.md:109-120` | why a session ended | `absolute_limit`: its time was up; the actor is `system`; the record can come up to an hour after the end. `idle`: finding 4 |
| `docs/audit.md`, table at `:227` | no `setting.changed` | the event, with the setting's name, old and new value |
| `docs/cli.md:111-113` | the session has ended "(signed out, revoked, or 30 days without a refresh)" | 7 days after signing in, or what your admin set, however much you use it |
| `docs/cli.md:143-145` | after a failed logout "the session lasts until its refresh token would have expired" | until its limit, at most 7 days by default |
| `docs/cli.md:909, 933` | a run "can last longer than an hour", "outlast an hour while your session lives" | not past the session's end; then the tool gets 401: `sekisho login` |
| `docs/mcp.md:163-168` | a tool's session ends "after 30 days without a refresh"; its streams end "within about a second" | after 7 days whatever its use, so the tool asks to sign in again; streams up to an hour later |
| `docs/mcp.md:369-371` | the bridge's streams end "within about a second" when the session ends "otherwise" | the same exception |
| `docs/gateway.md:349-351` | "a session that ends cuts the stream about a second later" | the same exception |
| `docs/people-and-sign-in.md:47-48, 145-147` | 30 days; the same streams sentence (the text covers only the first) | both |
| `README.md:315` | the refresh token gets a new access token | until the session's limit |

  Also leaves out what people and admins must be told: a change of the setting
  doesn't shorten sessions that are already open; the limit doesn't touch
  environment keys or connected accounts, so CI should use a key and not a
  signed-in session; every person and every coding tool signed in on its own
  signs in again at least weekly from now on.
- **What goes wrong:** `mcp.md` and `gateway.md` mislead about how fast access
  stops, which is a security statement; the audit page misses the one reason
  and the one event this task adds.

## Minor

### 9. `sekisho-store/tests/sessions.rs` doesn't exist, and tests that will break aren't named

"Test: `crates/sekisho-store/tests/sessions.rs`". Session tests are in
`sign_in_state.rs` and `account_events.rs`. Apart from finding 4:
`sign_in_state.rs:82, 114` assert an idle end of 30 days, and three inserts by
SQL break on the `NOT NULL` column: `account_events.rs:268` (600 idle
sessions), `account_events.rs:327` (3,000), `people.rs:86`. List them, so that
the column doesn't get a database default just to make the tests pass: a
default would hide an insert that forgets the end.

### 10. The coverage table and the test helper aren't in Files

`("setting.changed", Writer::Pending(11))` (`audited.rs:480`) leaves
`ELSEWHERE`, and `PUT /api/v1/sign-in-settings` joins `AUDITED`; the coverage
tests force both. They don't force `(11..=17)` to become `(12..=17)`
(`audit_coverage.rs:138`), nor `"setting."` in `CHANGES`
(`sekisho-testkit/src/audit.rs:106`), whose comment already says "or a
setting". Name the three files.

### 11. The migration test: the way exists, the rows aren't given

Migrations up to 28 and then 29 can be run: `migrated_owners_become_users`
(`sekisho-store/tests/people.rs:334-370`) and
`migration_0008_keeps_existing_providers` (`providers_models.rs:2058-2146`)
filter `sqlx::migrate!` by version on a second database. Point to the second:
it finishes with `Store::migrate`, which also makes the audit partitions
(`lib.rs:158-186`) the purge's records need. Rows: open for 8 days, open for 1
day, open for 8 days and refreshed an hour ago (idle end 30 days off), ended
already, and an MCP session with `resource`. Then the first purge ends the two
old ones once each with `absolute_limit` and leaves the others.

### 12. The record's content and "one per end" aren't asked for

An `idle` record has `idle_since` (`sessions.rs`, `ended`), because the purge
is late. The text gives `absolute_limit` no counterpart, so the record can't
say when the limit was reached. Fix a detail (for instance `limit_reached_at`)
and test it. For one record per end: two purges at once and a refresh against a
purge, as `an_idle_session_is_recorded_before_it_is_purged` does for idle
(`account_events.rs:260-316`, 600 rows, over one batch of 500); that test is
the one to turn into the absolute one.

### 13. Stale or contradictory text, and which suites run

- "`dex.rs` (a refusal says `idp_refused` in the record)" is built and tested
  (`oauth.rs:1474-1535`); drop it.
- Docs say old sessions "end at once", Interfaces says "on their next use". The
  first is right: `serve` purges at its first tick (`app.rs:430-450`). Hence
  the docs should warn of one `session.ended` per old session at the first start.
- "Run the tests": say `sekisho-store`, `sekisho-auth`, `sekisho-server`,
  `sekisho-hooks`, `sekisho-mcp`, `sekisho-testkit`, then e2e `people`. The
  new e2e test needs `mcp` only if `exchange.rs` there changes.

### 14. Outside my part: the last five minutes of a session

The CLI refreshes when a token has under 5 minutes left (`token.rs:20, 131`).
With `expires_in` capped, every `sekisho token` and every request of a run in a
session's last 5 minutes refreshes, and each asks Dex. A CLI test
(`sekisho-cli/tests/sign_in.rs`) with `expires_in: 120` would show it.
