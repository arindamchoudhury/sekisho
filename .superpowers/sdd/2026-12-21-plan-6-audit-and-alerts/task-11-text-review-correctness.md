# Task 11, review of the text: correctness

Read at `f4c4ae9`. Dex read at tag `v2.46.1` (GitHub, read only). SQL
checked once on a throwaway `postgres:18`, removed. Nothing else was run.

**Counts:** Critical 0, Important 3, Minor 7.

The core idea holds: every token Sekisho hands out for a session either
takes its `exp` from the session's access token or lives at most 120 s, so
capping that one `exp`, plus `begin_refresh` and `session_live`, stops every
**new request** at the end. The gaps are Dex's own lifetime (1), what the
client is told (2) and what is already open (3).

## Important

### 1. `absoluteLifetime: 720h` at Dex cuts off key owners every 30 days, and is too short for a 30-day limit

**Text:** "`e2e/dex.yaml` (`expiry.refreshTokens.absoluteLifetime: 720h`,
`validIfNotUsedFor: 720h`)" and the docs line "Dex's `absoluteLifetime` must
be at least as long, and what happens if it isn't".

**What is wrong.** The Dex token serves more than sessions: the daily check
of environment key owners replays the same one. Today it never ends by age.

- Dex counts `absoluteLifetime` from the token's `CreatedAt`
  (`server/tokens/refresh_lookup.go:64`, `refresh_strategy.go:84-89`).
  Rotation changes `Token`, `ObsoleteToken` and `LastUsed` only
  (`refresh_store.go:185-206`), so only a new sign-in moves it. Unset means
  no expiry (`refresh_strategy.go:85-87`), which is what `e2e/dex.yaml:25-30`
  and `docs/running.md:15` have now.
- `claim_idp_checks` takes every enabled person with an active environment
  key and a Dex token (`crates/sekisho-store/src/dex_tokens.rs:188-214`);
  `check_key_owners` calls `revalidate` (`crates/sekisho-auth/src/sweep.rs:46`).
- A 400 is `DexError::Refused` (`dex.rs:298`). `ask_dex` looks again, finds
  the same token and gives `Refused` (`revalidate.rs:209-211`, `222-229`).
  `conclude` then calls `mark_idp_refused` (`revalidate.rs:149-154`), which
  sets `idp_refused_at`, ends every session, deletes the Dex token and
  **deletes the person's connected MCP accounts** (`dex_tokens.rs:224-250`,
  `mark_idp_refused`: `forget_users(.., "idp_refused", ..)`). Their keys are
  invalid until they sign in again (`crates/sekisho-core/src/access.rs:50`,
  `crates/sekisho-store/src/keys.rs:459`).

**Sequence.** Kim signs in, makes a key for CI and doesn't sign in again. On
day 30 the daily check gets 400 "Refresh token expired." Her CI gets 401 and
her connected accounts are gone, though the identity provider never refused
her. An operator who follows the new docs line sets this up in production.
The text mentions only sessions.

**The limit of 30 days doesn't fit either.** The Dex token is made when Dex's
code is exchanged; the Sekisho session is made later, when the client redeems
its code or polls the device grant (`tokens.rs:354-357`, `device.rs:470-473`).
So with both at exactly 720 h Dex's token always ends first. A refresh in that
gap (seconds to minutes) ends as `idp_refused`, with the consequences above,
not as `absolute_limit`.

**Change.** Replace the `e2e/dex.yaml` item with: "`e2e/dex.yaml` stays as it
is: neither `absoluteLifetime` nor `validIfNotUsedFor` is set, which in Dex
means no expiry and so is 'at least as long' (D353). Sekisho bounds sessions
itself." Docs: "Leave both unset. If you must set `absoluteLifetime`, it is
also how often everyone who owns an environment key must sign in: when it
runs out, the daily check makes their keys invalid, ends their sessions and
removes their connected accounts. Make it longer than the session lifetime
(by a day or more), never equal." Keep the `sekisho-auth` test, which sets a
short lifetime in a config of its own.

### 2. `expires_in` must be capped with `exp`

**Text:** "the access token's `exp` is never past the absolute end". Nothing
about `expires_in`.

**Evidence.** `tokens()` computes the two separately: `exp` at
`tokens.rs:198`, and `"expires_in": state.access_lifetime.whole_seconds()` at
`tokens.rs:205`. Clients go by `expires_in`: the CLI stores
`received_at + expires_in` (`crates/sekisho-cli/src/token.rs:110-114`,
`login.rs:104-111`) and reuses the token until 5 minutes before that without
asking Sekisho (`token.rs:86-88`, `127-133`).

**Sequence.** The session ends at 12:00. A refresh at 11:50 gives a token with
`exp` 12:00 and `expires_in` 3600. Until 12:45 the CLI takes it as fresh and
every request answers 401 `token_expired`. The CLI doesn't refresh, so it
never gets the `invalid_grant` that makes it say "your Sekisho session has
ended" (`token.rs:101-106`) and never forgets the session. MCP clients have
the same wrong hint.

**Change.** "the access token's `exp` is never past the absolute end, and
`expires_in` is `exp - iat`". Step 1's
`an_access_token_never_outlives_its_session` asserts both.

### 3. Open streams and running calls don't stop at the end, and the text doesn't say so

**Text:** "capping the access token's `exp` … and checking it in
`begin_refresh` and `session_live`, bounds every token, `--as` included";
Review Focus 5: "A session at its absolute end in the middle of work".

**Evidence.** An open stream ignores the token's expiry on purpose:
"The token's own expiry isn't checked again: a stream outlives it"
(`crates/sekisho-hooks/src/extproc.rs`, `stopped`; also its module docs). It
is cut only when `cache.session_ended(session)`. So is a running agent call
or task (`crates/sekisho-mcp/src/tools.rs:637-643`, `654-657`). That set is
loaded from rows with `ended_at` (`crates/sekisho-store/src/keys.rs:589-593`).
Until now every way a used session ended wrote `ended_at` at once, so streams
were cut within about a second (`docs/people-and-sign-in.md`: "On the gateway,
a session that ends … cuts that person's running streams about a second
later"). An end by time writes nothing until someone refreshes or the purge
runs, and the purge is hourly (`crates/sekisho-server/src/app.rs`,
`KEY_ROTATION_CHECK` = 60 min, `start_sign_in_upkeep`).

**Sequence.** An MCP or A2A stream, which "may be idle for hours"
(`extproc.rs`, the idle tick), or a long model stream is open at the end. The
client doesn't refresh. It goes on for up to an hour, plus the wait for a
batch, and is then cut as `session_ended`. The `session.ended` record is as
late. The same hour applies to access tokens issued before the upgrade: their
`exp` isn't capped, so for a session that reaches 7 days within the hour after
the upgrade they work until `exp` or the purge.

**Change.** Say what happens, and bound it. Proposed: "The ending step
becomes a function of its own (`Store::end_expired_sessions`), which the
purge still calls first and `start_sign_in_upkeep` also calls every minute.
Ending a session puts it among the ended sessions the hooks know, which cuts
its open streams and running calls. 0029 adds `create index … on sessions
(absolute_expires_at) where ended_at is null`. New requests stop at the end
exactly; open streams within about a minute." If the hourly purge is judged
enough, the text must say "within about an hour" and the docs page must too.
Add a test either way: a stream open at the end is cut once the ending step
has run.

## Minor

### 4. `idle` can no longer happen, and the order of the checks isn't given

**Text:** "`rotate` sets the idle end to the earlier of `now + SESSION_IDLE`
and `absolute_expires_at`"; the purge ends with `absolute_limit` "where the
absolute end came no later than the idle one".

The limit is at most 30 days from `created_at`, and `SESSION_IDLE` is 30 days
from a moment never earlier than `created_at`. So the absolute end is never
later than the idle one, for new and migrated rows alike, and the purge's
condition is always true. Consequences the text should settle:

- `begin_refresh` checks `idle_expires_at <= now` first (`sessions.rs:431`).
  With the capped value both are true at the same instant, so a check added
  after it would record `idle`. The purge's rule needs saying there too.
- `sessions_end_after_30_idle_days` (`tests/sign_in_state.rs:244`) has a
  session live on day 58 and expects `idle`; it can't stay.
- `idle_since` is `idle_expires_at - SESSION_IDLE` (`sessions.rs:219-222`),
  which is wrong for a capped value.

**Change:** "At or past `absolute_expires_at` the reason is `absolute_limit`,
in `begin_refresh` and the ending step, and that is asked before idleness.
With the limit at most 30 days, `idle` is no longer reached by any session
Sekisho makes; the reason stays only for old records. Replace
`sessions_end_after_30_idle_days`."

### 5. A refresh that starts before the end and finishes after it

**Text:** "`begin_refresh` ends a session past it". `refresh` takes the time
again after Dex answers ("Dex may have taken seconds", `tokens.rs:458-459`),
and Dex may take two tries of `DEX_TIMEOUT` (`revalidate.rs:212-219`).

**Sequence.** `begin_refresh` one second before the end is `Live`; Dex answers
three seconds later; `rotate(now)` writes an idle end in the past and the
answer is 200 with `exp` before `iat` and a negative `expires_in`. In the last
second before the end `exp` equals `iat` after truncation to whole seconds,
and `verify` refuses `exp <= now` (`session_token.rs:427`), so that token is
dead on arrival too.

**Change:** "After Dex answers, if `floor(absolute_expires_at) <= now` in
whole seconds, end the session through the lock (`absolute_limit`), commit,
and answer `invalid_grant`, rather than rotate." Test it with a fake Dex that
moves the clock.

### 6. Which reason wins, and what the refresh refusal says

The text gives `begin_refresh` one rule but it has two paths. A rotated-away
token never reaches the idle check (`sessions.rs:439-464`): past the end it
gives `ReusedInGrace` within 10 s, else ends the session as `reused`. It
also doesn't name the `token.refresh_refused` reason of the new case; `Idle`
is `session_expired` today (`tokens.rs:416-419`).

**Change:** "The first end written stays (`ended_at is null`). A rotated-away
token still ends the session as `reused`, even past the end, since that is
theft. The refusal's reason is `session_expired`, as for idleness."

### 7. How the setting is stored and read when a session opens

**Text:** "`Store::session_absolute_lifetime(&self) -> Result<Duration>`".

`create_session_for` runs in its own transaction (`sessions.rs:372`). Calling
a `&self` method in it takes a second pool connection while holding the first,
which can starve the pool when many sign in at once. Also unsaid: the stored
form (`install_settings.value` is `bytea`), what an unreadable value does, and
that `before` is read under `lock_settings` (`install.rs:18-31`), as the other
settings do. There is no cache, so replicas can't disagree; that is right.

**Change:** "Stored as whole seconds in decimal, in `install_settings`, name
`session_absolute_lifetime`; no row means 7 days; a value that can't be read
or is out of bounds is an error, so no session opens (fail closed).
`create_session_for` reads it on its own transaction's connection. The setter
takes `lock_settings`, and a value that doesn't change writes and records
nothing. `now` before `ctx`, as elsewhere. `setting.changed` moves from
`ELSEWHERE` (`audited.rs:480`) to the new `PUT` in `AUDITED`." The route is
new: nothing in the code, docs or design has `/api/v1/sign-in-settings`.

### 8. `not null` with no default

Checked in PostgreSQL 18: the three statements work in one transaction with
`auth_codes`' foreign key onto `sessions`, and afterwards an insert that
doesn't name the column fails. So:

- between `sekisho migrate` and stopping the old replicas, every sign-in at an
  old replica answers 500 (`docs/running.md:14` says to stop them before the
  first new `serve`, not before `migrate`). Rolling updates aren't supported,
  so this fails closed and is short;
- three tests insert sessions by hand and break: `tests/people.rs:86`,
  `tests/account_events.rs:268` and `:327`. The one at `:268` expects `idle`.

**Change:** either keep it and say "stop every old replica before `migrate`",
or `set default now() + interval '7 days'` with the `not null`, which fixes
the first and most of the second.

### 9. In the last 5 minutes the CLI refreshes on every request

The CLI refreshes when a token has under 5 minutes left (`token.rs:20`,
`127-133`); `--as` does the same (`act_as.rs:139`), and `sekisho mcp` at 2
minutes (`mcp_bridge/mod.rs:49`, `237`). A new token always had an hour, so
this ended after one refresh. Near the absolute end no token has more left, so
each request of a coding agent takes the file lock, rotates the refresh token
and asks Dex, one after another, until the end. It works, but slowly. The text
lists no CLI change.

**Change:** add `crates/sekisho-cli/src/token.rs`: "a token that just came
from a refresh and still has less than the margin is at its session's end:
use it until it expires" (for example by the token's own `exp - iat` being
under an hour), or say that the five slow minutes are accepted.

### 10. Stale references and claims

- `sessions.rs:27` is now `:35`; `rotate` `:114` is `:124`;
  `create_session_for` `:258` is `:363`; `tokens.rs:194` is `:198`;
  `exchange.rs:120` and `:154` are `:133` and `:196`, and a delegated token's
  end is set at `:297-310`; `dex.rs:292` is `:298` (`token_error`, `:281`).
- "Dex answers an expired refresh token with 400 `invalid_request` 'Refresh
  token expired'": at v2.46.1 it is 400 **`invalid_grant`**, "Refresh token
  expired." (`server/grants/refresh.go:303-304`). The conclusion is right.
- "`crates/sekisho-auth/src/dex.rs` (a refusal says `idp_refused` in the
  record)": already so, and not in that file: `tokens.rs:442-445`,
  `revalidate.rs:136-137`. Remove the item.
- "Sessions already older than 7 days end on their next use": the purge also
  runs as `serve` starts (a Tokio interval's first tick is immediate,
  `app.rs`, `start_sign_in_upkeep`), so they all end then, in batches of 500,
  one `absolute_limit` record each; their next refresh is refused as
  `session_ended`. The Docs line ("end at once") is the right one.
- D366's row in this plan says "the hooks check it on every request". They
  check `exp`, which is enough for requests; no hook needs the column.

## The Dex questions, answered

- **`absoluteLifetime`:** from creation; not moved by rotation; unset is none.
- **`validIfNotUsedFor`:** from `LastUsed`, moved by each refresh outside the
  reuse interval; unset is none. The daily check keeps a key owner's token in
  use, so only the absolute one bites.
- **`reuseInterval`:** the previous token is accepted, and answered with the
  current one, within it. The expiry checks come after that one, so reuse
  doesn't extend a life.
- **Past its lifetime:** HTTP 400, `{"error":"invalid_grant",
  "error_description":"Refresh token expired."}`, before the connector is
  asked. `dex.rs` makes it `Refused`; `/oauth/token` answers `invalid_grant`.
- **"Correction to the research note":** right that it isn't 503; wrong about
  the error code (10).
- **The daily check when Dex's token has ended:** a refusal by the identity
  provider, with everything that means (1).
- **720h for a limit up to 30 days:** doesn't fit (1).

## Checked and true

- **Who opens sessions:** only `create_session_for`, from the code grant (CLI
  and MCP clients) and, through `create_session`, the device grant. Both
  answer through `tokens()`, so one cap covers them.
- **Exchanged tokens:** an endpoint token takes the subject's `exp`, and its
  `expires_in` is already `exp - now` (`exchange.rs:133`, `141`); a delegated
  one is the earlier of an hour and it (`delegated_token.rs:78`). Both check
  `session_live` first. A delegated token can't be exchanged again.
- **The gateway's token exchange** for MCP servers also uses `session_live`
  (`crates/sekisho-mcp/src/exchange.rs:176`), so the change there covers
  connected accounts. Subject tokens live 60 s and caller tokens 120 s.
- **The hooks' cache of verified tokens** checks `exp` against `now` on every
  use and never keeps a token past it; the API's check does the same.
- **Not bounded, rightly:** environment and agent keys; consent and connect
  pages, whose rows aren't tied to a session and expire by themselves.
- **`ENDED_SESSIONS_KEPT`** (65 min) still covers any access token.
- **One record per end:** the update holds only where `ended_at is null`, the
  batch uses `for update skip locked`, and `begin_refresh` holds the row. Two
  passes with different reasons stay exclusive.
- **Concurrent refreshes near the end** serialise on the row; the second finds
  the rotated token and takes the previous-token path, as now.
- **Ending in `begin_refresh`** must commit before answering, as `Idle` does;
  the lookup for the refusal's record still finds the row.
- **Boundaries agree:** idle and absolute ends hold at `<= now`,
  `session_live` at `> now`, `exp` refuses at `<= now`; truncating to whole
  seconds never passes the end.
- **The setting's minimum** (1 h) equals the access token's lifetime; a limit
  shorter than the idle limit is the usual case and needs nothing more.
- **Migration:** 0029 is free (0028 is the last). `created_at` is `not null`,
  so every row gets an end, ended rows included, harmlessly. The lock is
  exclusive on a small table.
