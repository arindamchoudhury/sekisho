# Task 11 text review: the judge's verdict

Judged at `f4c4ae9` against the code, D353, D366, D376, D378, and Dex's
source at `v2.46.1` (read again from GitHub, not taken from the reviews).
Migration 0029 as settled below was run once on a throwaway `postgres:18`,
since removed. No suite was run. Paths are under `crates/` unless they start
with `docs/`, `e2e/` or `.private/`.

R1 is the correctness review, R2 plan and decisions, R3 tests and docs.

**36 raw findings. Upheld after merging: 0 Critical, 4 Important, 13 Minor.
Rejected, in whole or in part: 11. Owner's questions: 1, which blocks nothing.**

The core of the text survives: one end per session, fixed at sign-in; `exp`
capped at it; `begin_refresh` and `session_live` reading it; 7 days, 1 hour
to 30 days; new sessions only.

---

## Upheld: Important

### K1. `absoluteLifetime: 720h` and `validIfNotUsedFor: 720h` stop people's keys and delete their connected accounts (R1-1, R2-1, R3-1)

**Tried to disprove:**
- Rotation might move Dex's start: no. `LookupRefreshToken` asks
  `CompletelyExpired(refresh.CreatedAt)`, and the updater in
  `refresh_store.go` sets `Token`, `ObsoleteToken`, `LastUsed` and claims,
  never `CreatedAt`. Only a new sign-in does.
- Unset might mean some default: no. `if s.absoluteLifetime == 0 { return
  false }`, the same for `validIfNotUsedFor`; `NewRefreshTokenPolicy` leaves
  an empty value at 0.
- The daily check might spare them: no. `claim_idp_checks`
  (`sekisho-store/src/dex_tokens.rs`) takes everyone who owns an active key
  and has a Dex token, session or not. Dex's 400 is `DexError::Refused`
  (`sekisho-auth/src/dex.rs`, `token_error`), and `conclude`
  (`revalidate.rs`) calls `mark_idp_refused`.

**What each Dex value does:**

| | `absoluteLifetime` | `validIfNotUsedFor` |
|---|---|---|
| Counted from | the person's latest sign-in | the Dex token's last use outside `reuseInterval` |
| People who own an active key | Key `invalid`, all sessions ended, connected accounts deleted, that long after their last sign-in, however much the key is used | Nothing while the daily check runs. It can hit someone whose only keys were suspended for longer (the check skips suspended keys) |
| Agent keys a person made | Stop with that person's refusal (`creator_keeps_key` needs `can_use`, false once `idp_refused`) | the same |
| A person with sessions only | Refused as `idp_refused` instead of `absolute_limit`, connected accounts deleted, if Dex's end comes first | the same, for an unused session |

At 720 h against a 30-day limit Dex's end does come first: Dex makes its
token when its code is exchanged, Sekisho's session is opened later, when the
client redeems its own code.

**Does a decision ask for a value?** No. D353 says "Dex's `absoluteLifetime`
must be at least as long"; unset is no limit, so it is at least as long. D366
doesn't mention Dex.

**Settled text.** In Files, replace the `e2e/dex.yaml` item with:

> `e2e/dex.yaml` gets a comment and no value: "`absoluteLifetime` and
> `validIfNotUsedFor` stay unset, which in Dex means no limit. Sekisho ends
> sessions itself, and the daily check of key owners uses the same Dex token."

In Docs (`docs/people-and-sign-in.md`, and one sentence in the Dex row of
`docs/running.md`, linking to it):

> Leave Dex's `expiry.refreshTokens.absoluteLifetime` and
> `validIfNotUsedFor` unset. Unset means no limit, and Sekisho ends sessions
> itself. If you must set `absoluteLifetime`, it is also how often everyone
> who owns an environment key has to sign in: when it runs out, the daily
> check ends their sessions, removes their connected accounts, and makes their
> keys, and the agent keys they made, invalid until they sign in again. Make
> it at least a day longer than the session lifetime.

No new test: `the_sweep_makes_a_dropped_owners_keys_invalid`
(`sekisho-auth/tests/oauth.rs:761`) already proves the consequence.

### K2. An open stream or a running call goes on for up to an hour past the end (R1-3, R2-4, R3-6)

**Tried to disprove:** the hooks might look at the token's `exp` again. They
don't: `stopped` (`sekisho-hooks/src/extproc.rs`) says "The token's own expiry
isn't checked again: a stream outlives it", and `lost`
(`sekisho-mcp/src/tools.rs`) asks only `cache.session_ended`. That set comes
from rows with `ended_at` (`sekisho-store/src/keys.rs`, `auth_snapshot`).
Nothing writes `ended_at` at the end but a refresh or the hourly purge
(`sekisho-server/src/app.rs`, `KEY_ROTATION_CHECK`). `docs/mcp.md`,
`docs/gateway.md` and `docs/people-and-sign-in.md` promise about a second.

**What the hooks can know today:** only that a session has ended. The token
doesn't tell them when it will: its `exp` is the session's end only for the
last token issued.

**The fixes compared:**
- A claim with the session's end, compared on every chunk: exact, but it
  changes three token formats (session, delegated, subject), and the
  `session.ended` record would still be late.
- Accepting the hour (R2's first choice): rejected on security. An MCP or
  A2A stream "may be idle for hours", so this is exactly the access the
  limit is for.
- **Chosen:** end sessions every minute, through the path every other end
  takes. It cuts model, MCP and A2A streams, `ask_<agent>` calls and tasks
  alike, and makes the record prompt.

**Not in `start_sign_in_upkeep` (R1's place for it).** That task's loop also
awaits `check_key_owners`, up to 100 people one after another at Dex, so the
minute would slip by minutes. `start_tool_probes` is a task of its own for the
same reason.

**Cost on the hook path:** none per request or chunk. Each replica reloads its
auth cache once in a minute in which a session ended, as for any key change.

**Settled text.** In Files and Interfaces:

> - `Store::end_expired_sessions(&self, now, ctx) -> Result<u64>`
>   (`sessions.rs`) replaces `end_idle_sessions`: open sessions with
>   `absolute_expires_at <= now`, 500 a transaction, `for update skip
>   locked`, ended as `absolute_limit`, one record each, `Sessions` announced
>   in the same transaction. It locks session rows only, so the order (person,
>   sessions, Dex token) stands. `purge_sign_in_records` no longer ends
>   sessions; it deletes those that ended more than 7 days ago, as before.
> - `start_session_ends(store: Store, every: Duration) -> JoinHandle<()>`
>   (`sekisho-server/src/app.rs`, started in `main.rs`), a task of its own,
>   `SESSION_END_EVERY` = 60 s, first tick at once, on every replica. A
>   failure is logged and tried again at the next tick.
> - **New requests stop at the end exactly, by `exp`. Streams and calls
>   already running are cut within about a minute of it** (our call).
> - `absolute_limit` removes no connected account and touches no key.

**Tests:**
- `sekisho-hooks/tests/extproc.rs`, `a_session_past_its_end_has_its_stream_cut`:
  open a stream, move `absolute_expires_at` back by SQL, call
  `end_expired_sessions`, expect `session_ended`.
- `sekisho-server/tests/people.rs`,
  `sessions_past_their_end_are_ended_by_themselves`: `start_session_ends` at
  50 ms ends one, with no refresh and no purge.
- e2e: K10.

### K3. `expires_in` isn't capped with `exp` (R1-2, R3-2 Important; R2-7 Minor)

**Tried to disprove:** the CLI might notice the 401. It doesn't:
`token::current_with` hands out the stored token while `access_expires_at - 5
min > now`, and `access_expires_at` is `received_at + expires_in`
(`sekisho-cli/src/token.rs`). `tokens()` sends
`state.access_lifetime.whole_seconds()` whatever `exp` is
(`sekisho-auth/src/tokens.rs:205`). So nearly every session's end gives up to
55 minutes of 401 `token_expired` instead of "your Sekisho session has ended".
Important stands: it happens to every person every week.

**Settled text:** in Files, for `tokens.rs`:

> `tokens()` sets `exp` to the earlier of `now + access_lifetime` and
> `absolute_expires_at`, and `expires_in` to `exp - iat`.

**Test:** `an_access_token_never_outlives_its_session` (`oauth.rs`) asserts,
for a refresh 2 minutes before the end, `exp` equal to the end and
`expires_in == 120`; and for a session's first token `expires_in == 3600`.

### K4. Public pages this makes false aren't in the docs list (R2-6, R3-8; R1-10 in part)

Each sentence was read. **Settled text,** added to Docs:

> - `docs/audit.md`: `absolute_limit` among `session.ended`'s reasons and in
>   "Why a session ended" ("its time was up; the record says when. Sekisho
>   looks once a minute"); `idle` only as "found in records from before
>   sessions had a limit"; `setting.changed` in "Providers, environments,
>   catalogs and settings"; "a session that nobody used" in "Who did it"
>   becomes "a session whose time is up".
> - `docs/cli.md`: "or 30 days without a refresh" (`sekisho token`) becomes
>   "or its time is up: 7 days after signing in, unless your admin set
>   another limit"; after a `logout` that couldn't reach Sekisho, the session
>   lasts "until its time is up".
> - `docs/mcp.md`: a tool's own session ends "7 days after it signed in,
>   however much it is used, unless an admin set another limit; the tool then
>   signs in again". Streams of a session that ran out are cut within about a
>   minute (here, and where the bridge's streams are described). Use with
>   nobody at the keyboard belongs on an environment key.
> - `docs/gateway.md`, "While a request runs": the same minute.
> - `docs/people-and-sign-in.md`: also the streams paragraph, the "works for
>   an hour" line and the claims table (`exp`: "an hour later, or when the
>   session ends, if sooner").

---

## Upheld: Minor

### K5. The idle limit can never be reached; keep one end (R1-4, R2-2, R3-4)

**Tried to disprove:** the idle end is `now + 30 days`, with `now` never
before `created_at`; the absolute end is at most `created_at + 30 days`. So
the idle end is never the earlier one, for new or migrated sessions, and
`idle` can't occur. As written, `begin_refresh` also asks idleness first
(`sessions.rs:431`), and with the capped value it would record `idle` where
Step 1 expects `absolute_limit`.

**Who decides?** D353 settles it, and D353 is the owner's: "the idle limit is
the shorter of 30 days and the absolute end". With a maximum of 30 days, one
end carries out both halves of that rule. A *shorter* idle limit would be a
new decision: see the owner's question.

**Graded Minor:** nobody loses anything; the harm is a contradiction in the
text and code nothing can reach.

**Settled text** (instead of "`rotate` sets the idle end to the earlier of …",
"where the absolute end came no later than the idle one", and the test
`the_idle_end_never_passes_the_absolute_end`):

> A session has one end, `absolute_expires_at`. With the limit at most 30
> days it is also the idle limit D353 names, so `idle_expires_at` goes, and
> `rotate` moves no end. A comment beside the setting's maximum says that
> raising it above 30 days needs an idle end again.
> `RefreshCheck::Idle` becomes `RefreshCheck::Expired`. `SESSION_IDLE`, still
> used to purge registered clients 30 days after their last use, is renamed
> `CLIENTS_KEPT`. `idle` stays in `REASONS` for older records, with a comment.
>
> Order in `begin_refresh` for the current token: another client; already
> ended; `absolute_expires_at <= now` (end it as `absolute_limit`, commit,
> `Expired`); live. A rotated-away token goes the way it does now, also past
> the end: refused within 10 s, else the session ends as `reused`, since that
> is theft. The first end written stays.

Dropping the column also answers R3-3's worry: code that still read the old
limit would fail in SQL instead of hiding a missing check.

### K6. A refresh that starts before the end and finishes after it (R1-5; R2-7 in part)

Confirmed: `refresh` reads the clock again after Dex answers (up to two waits
of `DEX_TIMEOUT`), rotates and answers. That token would have `exp <= iat`.
R1's rule needs whole-second arithmetic; storing the end in whole seconds is
simpler, since then `now < end` always leaves at least one second.

**Settled text:**

> `absolute_expires_at` is stored in whole seconds (rounded down), so `exp`
> can be exactly the end. After Dex answers and before the key is read, if
> `absolute_expires_at <= now`, `refresh` ends the session through its lock
> (`absolute_limit`), commits, records `session_expired` and answers
> `invalid_grant`. It rotates nothing and doesn't store what Dex said about
> the person; the next sign-in does.

**Test** (`oauth.rs`), `a_refresh_that_crosses_the_end_is_refused`:
`T::refresh_racing` already runs an action while Dex answers, so
`t.advance(...)` goes there. One `session.ended`, no new token.

### K7. The setting's interface is left to a guess (R1-7, R2-5, R3-7)

Upheld as Minor: the admin router already gives 401 and 403, and the pattern
exists (`set_mcp_settings`, `api/mcp_settings.rs`). The parts that must be
fixed: plan 7 will use this route, and a `&self` read inside
`create_session_for`'s transaction would take a second pool connection while
holding one.

Reviewers differ on the unit. **Hours, everywhere** (body, stored value,
record): the bounds are 1 hour and 30 days, and nothing finer is needed.

**Settled text** (replaces both `Store` signatures):

> - `GET /api/v1/sign-in-settings` → 200 `{"session_lifetime_hours": 168}`,
>   the default when never set. `PUT` takes and answers the same body, a whole
>   number from 1 to 720. Outside that: 422 on `session_lifetime_hours`. A
>   missing or unknown field, a fraction or a string: 400 (`ApiJson`,
>   `deny_unknown_fields`). Both admin only: 403, or 401 without a credential.
> - `Store::session_lifetime_hours(&self) -> Result<i64>` and
>   `Store::set_session_lifetime_hours(&self, hours: i64, now, ctx) ->
>   Result<()>` (`Validation` outside 1–720).
> - Stored in `install_settings` as `session_lifetime_hours`, in decimal. No
>   row is 168. A value that can't be read or is out of bounds is an error, so
>   no session opens (fail closed).
> - The setter takes `lock_settings`, reads the value before under it, and
>   writes `record_change("setting.changed", Target { kind: "setting", id:
>   None, name: "session_lifetime_hours" }, before, after)` in the same
>   transaction, both states `{"session_lifetime_hours": n}` (a
>   `SignInSettingsRecord` in `audit/change.rs`), `before` being 168 when it
>   was never set. The same value again: 200, nothing written or recorded
>   (D378).
> - `create_session_for` reads the setting on its own transaction's
>   connection. No replica caches it.

### K8. The migration, old replicas and sessions that exist (R1-8, R2-3, R3-11, R3-13)

"End on their next use" and "end at once" contradict each other. The second is
D366's ("some end at once"), and K2's first tick makes it true. A column
default (one of R1's two options) is rejected: it would hide an insert that
forgets the end. `docs/running.md` now says to stop old replicas "before the
first new `serve`"; from `migrate` on, an old replica's sign-ins and refreshes
would fail with 500. That fails closed, but the page should say so.

**Settled text:**

> Migration 0029, in one transaction:
> ```sql
> alter table sessions add column absolute_expires_at timestamptz;
> update sessions set absolute_expires_at =
>   date_trunc('second', created_at + interval '7 days');
> alter table sessions alter column absolute_expires_at set not null,
>   drop column idle_expires_at;
> create index sessions_open_end on sessions (absolute_expires_at)
>   where ended_at is null;
> ```
> No default: an insert that forgets the end must fail. Sessions older than 7
> days are ended and recorded at the first tick after the new `serve` starts,
> whether or not anybody uses them. The access tokens they still have stop
> with them, since ended sessions are known for 65 minutes.
>
> `docs/running.md`: stop every old replica **before `sekisho migrate`** (from
> then on one can't sign anybody in or refresh); people and coding tools whose
> sign-in is older than 7 days sign in again, each with one `session.ended`
> record; 7 days applies at the upgrade whatever is set later; keys and
> connected accounts aren't affected.

**Test:** `sessions_get_an_end_at_the_upgrade` in
`sekisho-store/tests/sign_in_state.rs`, made as
`migration_0008_keeps_existing_providers` (`providers_models.rs`): 0001–0028,
rows (open for 8 days and refreshed an hour ago, open for 1 day, open for 8
days with a `resource`, already ended), then `Store::migrate`. Afterwards
`end_expired_sessions` ends exactly the two old open ones.

### K9. The refusal's reason and the end's time aren't named (R1-6, R2-8, R3-4, R3-12)

**Settled text:** "The refused refresh is recorded with `session_expired`, as
now. A `session.ended` of `absolute_limit` has the actor `system`, the person
as target, and `expired_at` (the end, RFC 3339) in `details` beside `session`
and `client_id`; `idle_since` goes."

### K10. Named tests miss `session_live`, the exchanges and the gateway (R3-3, R3-6, R2-12)

Confirmed: with `exp` capped, an exchange after the end is refused as
`token_expired` in `verify`, before `session_live` is asked (`exchange.rs`,
`live_subject`); and no named test goes through the gateway. The route's test
and "new sessions only" are missing too (R3-7).

**Settled text,** replacing Step 1's list, with K2, K3, K6 and K8's tests:

> - `sekisho-store/tests/sign_in_state.rs`:
>   `a_session_isnt_live_from_its_end_on` (`session_live` and `begin_refresh`
>   at one second before and at the end);
>   `a_new_limit_applies_to_new_sessions_only` (also through a refresh of the
>   old one).
> - `sekisho-store/tests/admin_changes.rs`:
>   `a_new_session_limit_is_recorded` (first `before` 168; the same value and
>   refused ones, 0 and 721, record nothing).
> - `sekisho-auth/tests/oauth.rs`: `refreshing_never_moves_the_absolute_end`
>   (daily; refused on day 7; exactly one `session.ended` and one
>   `token.refresh_refused` `session_expired`).
> - `sekisho-auth/tests/mcp_sign_in.rs`: `an_mcp_clients_session_has_the_same_end`.
> - `sekisho-auth/tests/exchange.rs`: a token exchanged 2 minutes before the
>   end has that end as `exp`; a subject token signed with `signed()` and an
>   `exp` past the end, as one from before the upgrade, is refused and
>   recorded `session_ended`. `exchange_agent.rs`: the first of these for
>   `--as`.
> - `sekisho-mcp/tests/exchange.rs`: the gateway's exchange is refused once
>   the session's end has passed.
> - `sekisho-server/tests/api.rs`: `admins_read_and_replace_the_sign_in_settings`
>   (default, 1 and 720 taken, 0 and 721 are 422 naming the field, a fraction
>   and an unknown field 400, 403 for a person on GET and PUT, 401 for nobody).
> - e2e `people`, `a_session_ends_at_its_limit`: move one session's
>   `absolute_expires_at` to `date_trunc('second', now()) + interval '10 s'`
>   with `psql`; a refresh gives `expires_in` of 10 or less, and that token
>   works at the gateway; after the end the gateway answers 401; **without a
>   refresh** the database has one `session.ended` `absolute_limit` within 75
>   s; then a refresh is 400 `invalid_grant`. Don't assert the gateway's
>   reason: it is `token_expired` or `session_ended`, depending on when the
>   minute's tick falls.

### K11. Existing tests this breaks (R1-8, R3-4, R3-9), and one all three missed

**Missed by all:** `sekisho-store/tests/oauth_clients.rs:58` refreshes a
session on day 20 and panics if it isn't live. With a 7-day limit it isn't.
Move that refresh to day 5.

**Settled text:** "These tests change with the rule, not the rule for them:
`sign_in_state.rs` (`refresh_tokens_rotate_and_are_stored_hashed`: the end is
7 days after sign-in and doesn't move; `sessions_end_after_30_idle_days` is
replaced by K10's; the purge test calls `end_expired_sessions` first),
`account_events.rs` (the `idle` way becomes `absolute_limit`;
`an_idle_session_is_recorded_before_it_is_purged` becomes the same test for
sessions past their end, 600 rows and two callers at once;
`ending_3000_sessions_at_once_records_each`'s insert), `people.rs:86`,
`oauth_clients.rs:58`, and `sekisho-server/tests/people.rs:1764`."
`oauth.rs:1550` stays as it is.

### K12. The Dex test can't be written as described (R3-5; R1-10, R2-10 in part)

Confirmed: `dex_with` takes one flag and `dex.yaml` is shared; `tests/dex.rs`
has no Sekisho in it; every 400 is `Refused`, so the test must look at the
text; and it passes before the change. Kept, because the claim rests on Dex's
answer and a new Dex pin could change it.

**Settled text:**

> `sekisho-auth/tests/common/mod.rs`: a variant of `dex_with` that adds lines
> under `refreshTokens`. `tests/dex.rs`,
> `dex_refuses_a_refresh_past_its_absolute_lifetime`: with `absoluteLifetime:
> 5s`, sign in, wait 6 s, refresh once: `DexError::Refused` whose text
> contains `expired`. Never refresh within the 5 s. It is expected to pass at
> once. That a refusal is `invalid_grant` to the client is
> `a_dex_refusal_ends_every_session_of_the_user` (`oauth.rs:452`).

### K13. Files the coverage tests need (R1-7, R2-9, R3-10)

**Settled text:** Files gain `sekisho-server/src/api/sign_in_settings.rs`
(new), `api/mod.rs`, `api/audited.rs` (`PUT /api/v1/sign-in-settings` in
`AUDITED`; `setting.changed` leaves `ELSEWHERE`),
`sekisho-server/tests/audit_coverage.rs` (`11..=17` becomes `12..=17`),
`sekisho-testkit/src/audit.rs` (`"setting."` in `CHANGES`),
`sekisho-store/src/audit/change.rs`, `sekisho-server/src/{app,main}.rs` (K2).
`absolute_limit` is already in `REASONS` (`sekisho-core/src/audit.rs:644`), so
only K5's comment on `idle` changes there.

### K14. Say what changing the setting doesn't do (R2-11, R3-8 in part)

**Settled text** (`docs/people-and-sign-in.md`): "A change applies to sessions
opened after it. Shortening the limit ends no session: to end someone's now,
disable or offboard them. The limit doesn't touch environment keys or
connected accounts, so CI should use a key, not a signed-in session."

### K15. A session's last five minutes (R1-9, R3-14): accepted, not fixed

Confirmed: with less than 5 minutes left (2 for `sekisho mcp`) the CLI
refreshes for every request. But it works: `sekisho-short`, with 20-second
tokens, runs this way in every e2e pass. It is also cheaper than R1 thought:
within `reuseInterval` (30 s) Dex answers without asking the identity provider
(`refresh_store.go`, the `rotationEnabled && reusingAllowed` case). R1's
remedy needs a new stored field or the CLI reading its own token. Not worth it
for five minutes a week.

**Settled text:** "In a session's last 5 minutes the CLI refreshes for every
request, since no token has more left. Accepted (our call): it is slower,
nothing fails, and it ends with 'your Sekisho session has ended'. No CLI code
changes."

### K16. Stale or unneeded parts (R1-10, R2-10, R3-9, R3-13)

All confirmed in the code:
- Remove "`dex.rs` (a refusal says `idp_refused` in the record)": built in
  Tasks 5 and 8 (`tokens.rs`, `revalidate.rs`).
- Remove "the Helm or compose examples …, if any": there are none.
- `sekisho-store/tests/sessions.rs` doesn't exist (K10's files).
- Dex's answer is 400 **`invalid_grant`**, "Refresh token expired."
  (`server/grants/refresh.go`, `refreshLookupError`), not `invalid_request`.
- Lines: `SESSION_IDLE` 35, `rotate` 124, `create_session_for` 363 in
  `sessions.rs`; `exp` 198 in `tokens.rs`; `exchange.rs` 133, 196 and 297.
  Better to name the functions and drop the numbers.
- "bounds every token": add "except the gateway's own subject token (60 s) and
  the caller token (120 s), which can end that much later". Neither opens
  anything at Sekisho past the end: the exchange asks `session_live`.
- Step 4 names the suites: `sekisho-store`, `-auth`, `-hooks`, `-mcp`,
  `-server`, `-testkit`, then e2e `people` once.

### K17. Texts outside Task 11 that must follow

- **Task 17, Step 1** (R2-12): "a session refreshed daily ends on day 7 (with
  a short limit set)" can't run: the shortest limit is an hour and the stack
  has no test clock. Replace with "a session ends at its limit (Task 11's
  `a_session_ends_at_its_limit`)".
- **Review Focus 5:** add "a stream or call running at the end is cut within
  about a minute".
- **Design 9.1 and section 14, in the same commit (D366, our calls):** one end
  carries out both of D353's limits while the maximum is 30 days; sessions are
  ended every minute by a task of their own; Dex's two values stay unset. The
  passage at D376 on ending idle sessions before the purge follows. Then run
  `auditing-sekisho-docs`.
- **Tasks 12 to 16:** nothing clashes. Task 12's "the purge is unchanged" and
  its own `audit.*_changed` events stand.

---

## Rejected, in whole or in part

1. **The idle limit needs the owner before building** (R2-2). D353 gives the
   rule, and K5 carries it out.
2. **`docs/cli.md` on runs that outlast an hour, and `README.md`'s refresh
   sentence, become false** (R3-8). They stay true: "while your session
   lives", and the next lines say what happens when it ends. Task 17 does the
   README.
3. **Accept the hour for open streams** (R2-4's first choice). See K2.
4. **End sessions from `start_sign_in_upkeep` and from the purge as well**
   (R1-3's place). The daily check would delay it; one caller is enough.
5. **A database default for the new column** (R1-8, second option). See K8.
6. **`idle_expires_at = least(...)` in the migration** (R2-3's fix). Not
   needed once the column goes; the finding itself is in K8.
7. **A CLI change for the last five minutes** (R1-9). See K15.
8. **A hooks test that a token is 401 at its `exp`** (R3-6, first bullet).
   `an_expiring_token_keeps_its_stream` (`extproc.rs`) has it, and K3's test
   proves `exp` is the end.
9. **A new sweep test for what a Dex refusal does to keys** (R3-1). It exists
   (`oauth.rs:761`), as R3 allows.
10. **Bounds tested at 59 minutes and 30 days plus a second; storage in
    seconds** (R3-7, R1-7). Replaced by whole hours (K7).
11. **D366's "the hooks check it on every request" is wrong** (R1-10). The
    design says how: `exp` never passes the end, "so the hooks enforce it on
    every request". No change.

**Seen, outside this task:** `claim_idp_checks` looks at `owner_id` only, so a
person who made agent keys but owns no key of their own isn't in the daily
check. That is what design 9.1 says today, and with Dex's limits unset Task 11
doesn't make it worse. For the ledger.

---

## The owner's questions

**One, and it doesn't hold up building.** D353 decides it; this is to confirm
a consequence it doesn't spell out.

**Should a session that nobody uses end sooner than one in use?** D353 has an
idle limit of 30 days and an overall limit of at most 30 days, so the overall
one always comes first and the idle one never does anything.

- **(a) No separate limit (what D353 amounts to; recommended).** Everyone
  signs in again 7 days after the last sign-in, whether or not they used
  Sekisho. A laptop left in a drawer stays signed in until then, or up to 30
  days where an admin raised the limit. One rule to explain.
- **(b) A shorter idle limit, for example 3 days.** Someone back from a long
  weekend signs in again before the week is over, and so does each coding tool
  they had signed in. A sign-in copied from an unused machine stops working
  sooner. It changes D353, needs a number from you, and keeps the idle column
  that K5 removes.

**Recommendation: (a).** At 7 days (b) gains a few days at most and costs
people extra sign-ins. It would only matter where the limit is raised towards
30 days, and it can be added later. The standards leave it open: SP 800-63B-4
makes an inactivity limit optional at this level.
