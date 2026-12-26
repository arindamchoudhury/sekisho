# Task 11 review: tests and public docs

Read-only review of the uncommitted Task 11 tree. Nothing was run.

**Counts:** 0 Critical, 0 Important, 6 Minor. **Verdict: approve.** The Minor
points are wording, plus one missing assertion.

## Findings

### M1 (docs). `token_expired` for a token for an agent no longer means "an hour has passed"
- **Where:** `docs/gateway.md:138` ("An hour has passed: ask again") and
  `docs/agents.md:224-225` ("401 `session_ended` for a session that has ended").
- **Wrong:** a delegated token now ends with the session
  (`exchange_agent.rs`, `it_ends_with_the_session`). `credential.rs`
  (`delegated`) checks `exp` before `session_ended`, so at the session's limit
  the answer is always `token_expired`, and it can come minutes after the token
  was issued.
- **Consequence:** the person is told to ask again, which is refused until they
  sign in. `agents.md` names the wrong reason for this case.
- **Fix:** `gateway.md`: "The token's time is up: an hour has passed, or the
  person's session reached [its limit](people-and-sign-in.md#how-long-a-session-lasts).
  Ask again; if the session is over, sign in first". `agents.md`, after "a
  person who is disabled,": "401 `token_expired` once the session's time is up,".

### M2 (docs). The root README still says the access token works for an hour, without the limit
- **Where:** `README.md:314-316`.
- **Wrong:** the same sentence was corrected in `people-and-sign-in.md` ("or
  until the session ends if that is sooner"). The README goes on to "The refresh
  token gets a new one" with no end named. The implementer's reason for leaving
  it ("says nothing about when sessions end") misses this sentence.
- **Consequence:** someone scripting from the README expects refreshing to work
  for ever, and gets `invalid_grant` after 7 days.
- **Fix:** "The access token works for an hour, or until the session ends if
  that is sooner, as a bearer token, on the gateway's environment routes
  (`/env/<environment>/...`) and on Sekisho's API. The refresh token gets a new
  one, until the session ends: 7 days after sign-in, unless an admin sets
  another limit."

### M3 (docs). "a session that started before the upgrade keeps working" isn't true of one older than 7 days
- **Where:** `docs/people-and-sign-in.md:220-222`.
- **Wrong:** the last sentence was narrowed to the new key, but the one before
  it still promises that such a session keeps working and that "its next refresh
  gets an ES384 one". `docs/running.md:14` says that sessions older than 7 days
  end at this upgrade.
- **Consequence:** the two pages disagree about the same upgrade.
- **Fix:** "…for 65 minutes after that, so the new key ends no session: an
  access token from before the upgrade verifies until it expires, and the next
  refresh gets an ES384 one. The upgrade does end sessions
  [older than 7 days](running.md#what-it-needs)."

### M4 (docs). Ending a session by disabling also deletes connected accounts, unsaid here
- **Where:** `docs/people-and-sign-in.md:78-79` ("to end someone's now, disable
  or offboard them").
- **Wrong:** `change_user` (`users.rs:417`) calls `forget_users(…, "disabled")`,
  so disabling removes the person's connected accounts for good and stops their
  keys. The next sentence says the *limit* touches neither, which invites the
  opposite reading. The page's own section on disabling (line 322) names only
  sessions and keys.
- **Consequence:** an admin who disables and re-enables someone just to end a
  session makes them connect every account again.
- **Fix:** add: "Both also remove their connected accounts. Someone who is only
  disabled gets their keys back when enabled again, but has to connect their
  accounts again." (The
  recommendation itself is the brief's wording.)

### M5 (docs). The "not proven end to end" list leaves out what only in-process tests cover
- **Where:** `docs/README.md:46-65`.
- **Wrong:** the e2e test proves the end on the model route, for a CLI session
  and a request that starts after the end. Not proven on a running stack: a
  running stream cut at the limit (hooks test only), a coding tool's own session
  ending at it (auth test only), and the end given to sessions at the upgrade
  (store test only). The docs now state all three.
- **Consequence:** the list is meant to be complete and isn't.
- **Fix:** before "the `audit` lines in the server's log": "a running stream
  being cut when its session's time is up, a coding tool's own session ending at
  that limit, and the end that an upgrade gives to open sessions (each proven
  inside Sekisho only; a person's session ending at its limit is proven end to
  end);"

### M6 (tests). No test holds "the limit removes no connected account and touches no key"
- **Where:** `crates/sekisho-store/tests/account_events.rs`
  (`sessions_past_their_end_are_each_recorded_once`,
  `each_way_a_session_ends_is_recorded_once`).
- **Wrong:** it is a rule of the brief ("What it leaves alone") and is promised
  in `people-and-sign-in.md:79-80` and `running.md:14`. The code is right today:
  `ended()` only records and announces. But adding `forget_users` to that path,
  as disabling and a refusal at Dex do, would fail no test.
- **Consequence:** a regression would delete everyone's connected accounts every
  week, unnoticed.
- **Fix:** a person with a connection and an active key whose session is past
  its end: after `end_expired_sessions`, and after a refresh answered `Expired`,
  the connection is there, the key is active, and there is no
  `account.disconnected` or `key.revoked`.

## Tests the implementer did not break on purpose

- **API** (`admins_read_and_replace_the_sign_in_settings`): fails if the default,
  a bound, the field name, `deny_unknown_fields` or either admin check breaks.
  The final count of two records also catches a refused `PUT` that wrote.
- **Admin changes:** `a_new_session_limit_is_recorded` fails if the default
  `before`, the actor, the target or the same-value rule breaks. The concurrent
  test follows the chain of states, so it catches a `before` read outside the
  lock, though only when the tasks overlap, as for the older settings.
- **Migration:** fails if the end came from `last_refreshed_at` or `now()`, isn't
  in whole seconds, or skips sessions with a `resource`; and if the first look
  ends another set.
- **Hooks:** fails if `end_expired_sessions` doesn't end or announce the session,
  since the cache would never learn of it.

## Flakiness, checked and not findings

- **e2e `a_session_ends_at_its_limit`:** the window is 9 to 10 s for one `psql`,
  one refresh and one model call. `over` is measured after the refresh, so it is
  never before the true end. 75 s covers a 60 s tick. `UPDATE 1` holds because
  `member` signs in once.
- **Dex, 5 s:** waiting longer never hurts, and nothing refreshes earlier.
- **50 ms loop:** each wait has 5 s. If the loop doesn't tick while the table is
  renamed, the test is weaker, not red.
- **`a_refresh_that_crosses_the_end_is_refused`:** a refresh that starts late
  takes the `Expired` path with the same answers, so it can't fail wrongly.
- Month boundaries: every test that records at a later time has its partitions.
- Nothing named in the brief is missing. The changes to existing tests are those
  it lists, and `expired_at` is compared exactly where `idle_since` had a
  tolerance.

## Docs, checked and true

Route, field, bounds, statuses, default, `expired_at`, the reasons, exit code 4,
the 60 s look, `migrate` before `serve`, and the Dex warning match the code.
Links and anchors in the changed pages resolve. No private notes, tasks, plans or
decision numbers. No page still gives the 30-day idle rule as current (`mcp.md:114`
is about registered clients, `CLIENTS_KEPT`). `--help` for `token` and `logout`
agrees. One cosmetic point: the doc comment above `old_sign_in_records_are_purged`
in `sign_in_state.rs` has an unwrapped line.
