# Task 11 text review: plan and decisions

Text: `.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`,
"### Task 11", at `f4c4ae9`. Read against D353, D366, D376, D378, Tasks 8-10
and 12-13, the code, Dex v2.46.1's source (fetched from GitHub at the tag),
ACH `16928ae`, Obot `145ca3fe1`, RFC 9700, RFC 6749, SP 800-63B-4 and
ASVS 5.0.0. Nothing was run.

**Counts: 0 Critical, 6 Important, 6 Minor.** Finding 2 needs the owner.

The core is sound: one column fixed at session creation, `exp` capped at it,
`begin_refresh` and `session_live` reading it, 7 days, 1 hour to 30 days, new
sessions only. That is D353 and D366. MCP clients and `--as` are covered by
the same row and the same `exp` (`exchange.rs` copies `claims.exp`).

---

## Important

### 1. `absoluteLifetime: 720h` in Dex would stop people's keys 30 days after they last signed in

**Text:** "`e2e/dex.yaml` (`expiry.refreshTokens.absoluteLifetime: 720h`,
`validIfNotUsedFor: 720h`)"; Docs: "Dex's `absoluteLifetime` must be at least
as long, and what happens if it isn't".

**Wrong:** the text treats Dex's lifetime as a matter of sessions only. Sekisho
has one Dex refresh token per person, and the daily check replays it for
everyone who owns an active environment key, session or not.

**Evidence:**
- `crates/sekisho-store/src/dex_tokens.rs`, `claim_idp_checks`: due are users
  with an unrevoked, unexpired key and a Dex token.
- `mark_idp_refused` (same file): sets `idp_refused_at`, ends **all** their
  sessions, deletes the Dex token and calls `mcp::forget_users`, which deletes
  every MCP connection of theirs. Keys are then `invalid` until they sign in
  (design 9.1, "daily check at Dex"). `core/src/agents.rs:76`: a refused
  person holds no Run, so agent keys they made stop too (D336).
- Dex v2.46.1 `server/tokens/refresh_lookup.go`: `CompletelyExpired(refresh.CreatedAt)`.
  `CreatedAt` is set only at a sign-in (`refresh_store.go`, `Create`).
- Unset, Dex's lifetime is **no expiry**: `refresh_strategy.go`,
  "zero means no absolute expiry", and the same for `validIfNotUsedFor`. So
  today's config already satisfies "at least as long".
- Person keys may have no expiry and are the documented CI path
  (`docs/environments-and-keys.md:6`, `:412`).

**What goes wrong:** an operator who follows the config or the docs gets CI
keys that die 30 days after their owner's last sign-in, with their MCP
connections deleted, although nobody decided that. Also, 720h isn't enough for
a 30-day setting: Dex counts from the sign-in, Sekisho from the later
exchange of the code, so Dex's end comes first.

**Change:**
- Don't set either value in `e2e/dex.yaml`; drop it from Files. (The
  `sekisho-auth` test with its own Dex still proves the refusal.)
- Docs (`people-and-sign-in.md`, and `running.md`'s Dex row): "Leave
  `absoluteLifetime` and `validIfNotUsedFor` unset, Dex's default: they never
  expire, and Sekisho ends sessions itself. If you set `absoluteLifetime`, make
  it longer than the session lifetime. When Dex's ends first, all of the
  person's sessions end (`idp_refused`), their connected accounts are removed,
  and their keys and the agent keys they made stop until they sign in again.
  This also happens to key owners with no session, at the next daily check."

No owner decision is needed if it stays unset. If key owners *should* have to
sign in every 30 days, that is a new decision for the owner.

### 2. The 30-day idle limit can never be reached any more (owner's decision)

**Text:** "`rotate` sets the idle end to the earlier of `now + SESSION_IDLE`
and `absolute_expires_at`"; "so does the purge's ending step … where the
absolute end came no later than the idle one"; test
`the_idle_end_never_passes_the_absolute_end`.

**Wrong:** the setting's maximum is 30 days and `SESSION_IDLE` is 30 days
(`sessions.rs:35`). `now + 30 d` is never before `created_at + limit`, so the
idle end always equals the absolute end. For migrated sessions the absolute end
is `created_at + 7 d`, always before the idle one. So the condition "no later
than the idle one" is always true, and `idle` and `RefreshCheck::Idle` can never
occur again.

**Evidence and effects:**
- D353 words it as "the idle limit is the shorter of 30 days and the absolute
  end", as if it did something.
- Task 8's tests need an `idle` end and will fail:
  `store/tests/account_events.rs:107`, `:114` (a session 31 days old) and
  `:296-301`; `store/tests/sign_in_state.rs:267-275`;
  `server/tests/people.rs:1774`. The text doesn't mention them, so the builder
  must choose between rewriting them and forging rows.
- `docs/audit.md:115` ("`idle`: nobody used it for 30 days") would describe
  something that can't happen.
- ASVS 7.3.1 asks for an inactivity timeout set by risk, and RFC 9700 section
  4.14.2 says "Refresh tokens SHOULD expire if the client has been inactive for
  some time". At AAL1, SP 800-63B-4 section 2.1.3 makes inactivity optional.
  `plan-6-audit-ach-obot.md` recommended a 7-day idle limit with a 30-day
  absolute one, where both mean something.

**Change:** ask the owner which:
- (a) **no separate idle limit** (recommended: 7 days by default already bounds
  an unused session; it carries out D353 exactly). Then the text says: every
  session past its end is ended as `absolute_limit`; `RefreshCheck::Idle`
  becomes `Expired`; the `idle` reason and `idle_since` go, or stay only for
  rows already written; Task 8's tests are changed, by name; docs state one
  limit and that there is no other for inactivity (ASVS 7.1.1).
- (b) **a shorter idle limit**, a number the owner picks. This changes D353.

Either way, correct D353's sentence in the design (9.1 and section 14).

### 3. Sessions that exist at the upgrade: "at once", "on their next use", and a purge that can't see them

**Text:** Interfaces: "Sessions already older than 7 days end on their next
use (D366; the docs say so)". Docs: "existing sessions older than the limit end
at once". Migration: only `absolute_expires_at` is set.

**Wrong:** the two sentences disagree, and the migration leaves
`idle_expires_at` up to 30 days ahead. The purge picks sessions by
`idle_expires_at <= $1` (`sessions.rs`, `end_idle_sessions`), so a migrated
session nobody refreshes would stay open until its old idle end unless the
builder changes the selection, which the text doesn't say. Meanwhile access
tokens issued before the upgrade aren't capped, so they work for up to an hour
past the end. D366 says "some end at once". The purge's first run is at start-up
(`app.rs`, `tokio::time::interval` ticks at once), so "at once" is reachable.

**What goes wrong:** no `session.ended` record for up to 23 days, an open
session in the table past its limit, and docs that are wrong one way or the
other.

**Change:** in migration 0029 also set `idle_expires_at =
least(idle_expires_at, created_at + interval '7 days')`, for sessions not ended.
Replace the sentence with: "The first purge, as the new `serve` starts, ends
and records them (`absolute_limit`); their access tokens stop with them." Add to
the test: such a session is ended by the purge without being presented. The
upgrade docs should also say: the upgrade always applies 7 days, whatever is set
later; keys aren't affected; each coding tool signed in to an MCP endpoint has
its own session, so each signs in again.

### 4. What a running stream does at the end isn't settled

**Text:** nothing. Review Focus 5 says a refresh, an exchange and "a gateway
request with a token issued before the end all stop at the end".

**Evidence:** a stream is cut only when the session is in the ended list
(`hooks/src/extproc.rs:178-181`: "The token's own expiry isn't checked again: a
stream outlives it"; the same in `mcp/src/tools.rs`, `session_ended`). Reaching
the end marks nothing: the row ends at a refresh, or at the hourly purge. But
`docs/mcp.md` "Ending it" promises that a tool's streams "end with it, within
about a second". SP 800-63B-4 section 5.2: "When either timeout expires, the
session SHALL be terminated".

**What goes wrong:** a builder reads "stop at the end" and either adds stream
timers nobody asked for, or ships it with docs that are false for up to an hour.

**Change:** state it: "New requests stop at the end, by `exp`. A stream already
running is cut when Sekisho records the end: at a refresh, or at the hourly
purge, so up to an hour later." Put it in `people-and-sign-in.md` (which has
the paragraph on streams) and `mcp.md`, and reword Review Focus 5 to match.
(Our call; the alternative is a purge every minute, which costs little and
makes both the record and the cut prompt.)

### 5. The setting's API and its record are left to the builder

**Text:** "(the setting under `GET/PUT /api/v1/sign-in-settings`, admin only,
recorded as `setting.changed` …: the setting's name, its old and new value)".

**Missing:** the body's field name, unit and type; the status outside the
bounds; what `GET` answers when it was never set; whether the record uses
`before`/`after` or `details`; the target; what the same value given again does;
the stored form. This route is an interface for plan 7's settings page
(design 9.12), so a guess here stays.

**Evidence:** the pattern exists since Task 10: `set_mcp_settings`
(`oauth_clients.rs:102-141`) takes `(settings, now, ctx)`, takes
`lock_settings`, returns without a record when nothing changed, and calls
`record_change` with before and after; `api/mcp_settings.rs` uses `Fields`. D378:
"A call that changes nothing leaves no record"; the state before is read under
the lock. The text's signature (`Duration, ctx, now`) has the other order.

**Change:** add to Interfaces:
- `GET /api/v1/sign-in-settings` → `{"session_lifetime_hours": 168}`, the
  default when unset. `PUT` takes and answers the same: a whole number, 1 to
  720; else 422 on `session_lifetime_hours`. (Hours: the bounds are 1 hour and
  30 days, and nothing finer is needed.)
- `set_session_absolute_lifetime(&self, Duration, now, ctx)`, under
  `lock_settings`, with `record_change("setting.changed", Target { kind:
  "setting", id: None, name: "session_absolute_lifetime" }, before, after)`,
  both states in hours, `before` the default when it was never set. The same
  value again: 200, no record.
- `create_session_for` reads the setting inside its own transaction, so no
  replica caches it.

### 6. The docs list misses three pages that would become false

**Text:** Docs: `people-and-sign-in.md`, `running.md`, `api.md`.

**Evidence:**
- `docs/audit.md`: line 76 lists `session.ended`'s reasons without
  `absolute_limit`; "Why a session ended" (from `:106`) has no entry for it and
  describes `idle` as 30 days unused; the table of "Providers, environments,
  catalogs and settings" (from `:93`) has no `setting.changed`; line 27 may
  need the refresh refusal (finding 8).
- `docs/cli.md:108-112`: "When the session has ended (signed out, revoked, or
  30 days without a refresh)"; `:142-145`, on `logout` when Sekisho can't be
  reached: "the session lasts until its refresh token would have expired".
- `docs/mcp.md:163-165`: a tool's session ends "after 30 days without a
  refresh".

Global Constraints: a task "corrects anything it made wrong elsewhere".

**What goes wrong:** the public docs give people a 30-day session that ends on
day 7, and the audit page misses an event and a reason that a SIEM filters on.

**Change:** add the three pages with those lines. In `mcp.md`, say that every
tool signs in again, on the approval page, when its session ends, and that
unattended use belongs on a key. `docs/README.md` needs nothing: no new page,
and its descriptions stay true.

---

## Minor

### 7. `expires_in` must be capped with `exp`

**Text:** "the access token's `exp` is never past the absolute end". The answer
also has `"expires_in": state.access_lifetime.whole_seconds()`
(`auth/src/tokens.rs`, `tokens`), which the text doesn't mention. RFC 6749's
`expires_in` is the token's own lifetime. The CLI trusts it
(`cli/src/token.rs:112`), so it would keep handing out a token for up to an hour
after it expired instead of saying "your Sekisho session has ended".
`docs/people-and-sign-in.md` also says `exp` is "an hour later".
**Change:** "`exp` and `expires_in` both end at the absolute end; if it passed
while Dex was answering, the refresh is refused as expired, not answered with a
dead token." Assert `expires_in` in `an_access_token_never_outlives_its_session`.
(The correctness reviewer may rate this higher.)

### 8. The refresh's reason and the end record's details aren't named

**Text:** "a `session.ended` `absolute_limit` record and a
`token.refresh_refused` record". The refusal's reason isn't given; today an
expired session gives `session_expired` (`tokens.rs:417`). And
`session.ended` can be written up to an hour after the end, while `idle` records
say `idle_since` (`sessions.rs`, `ended`).
**Change:** reason `session_expired`; `details` gain `expired_at`, the absolute
end, beside `session` and `client_id`; actor `system`, target the person (D376).

### 9. Files leaves out what the coverage test requires

"`crates/sekisho-server/src/api/`" names no file. Needed:
`api/sign_in_settings.rs` (new), `api/mod.rs`, `api/audited.rs` (a row
`PUT /api/v1/sign-in-settings` → `Events(&["setting.changed"])`, and
`("setting.changed", Writer::Pending(11))` out of `ELSEWHERE`, since
`every_event_has_a_writer` fails when a route writes a pending event),
`store/src/audit/change.rs` (the record's type), and
`server/tests/audit_coverage.rs` (its range `11..=17` becomes `12..=17`). No
API test is listed for the route: 403 for a non-admin, 422 at the bounds, no
record for the same value.

### 10. Stale or unneeded parts

- "Dex answers an expired refresh token with 400 `invalid_request`": v2.46.1
  answers 400 **`invalid_grant`**, "Refresh token expired."
  (`server/grants/refresh.go`, `refreshLookupError`). The conclusion holds, and
  with better evidence.
- "`dex.rs` (a refusal says `idp_refused` in the record)": already so since
  Tasks 5 and 8 (`tokens.rs`, `refused("idp_refused")`; `revalidate.rs`,
  `conclude`). Drop the file.
- "the Helm or compose examples that render Dex's config, if any": there are
  none (`git ls-files`: only `e2e/docker-compose.yml`). Drop.
- `crates/sekisho-store/tests/sessions.rs` doesn't exist; session tests are in
  `sign_in_state.rs` and `account_events.rs`.
- `sessions.rs:27`, `:114`, `:258` have moved since Task 8.

### 11. Say what changing the setting doesn't do

"A change applies to new sessions only" follows D353 ("fixed at sign-in") but is
only in Interfaces. An admin who shortens the limit after an incident would
expect it to act now.
**Change:** docs: "A change applies to sessions opened after it. Shortening it
ends no session; to end someone's now, disable them or
[offboard](…) them."

### 12. Task 17's test of this can't run as written

Task 17, Step 1: "a session refreshed daily ends on day 7 (with a short limit
set)" is listed as an e2e test, but the shortest limit is 1 hour and the server
has no test clock outside its unit tests. Task 11 also lists "e2e `people`"
without naming a test.
**Change:** in Task 11, name one e2e test: with the limit set through the route,
a session whose `created_at`, `absolute_expires_at` and `idle_expires_at` are
moved back in the stack's database is refused at refresh, at an `--as` exchange
and on the gateway. Reword Task 17's line to it.

---

## Checked, no finding

- Migration number 0029 is free and matches Global Constraints.
- D378's rule for secrets doesn't apply: the setting has none.
- Not adopting the research's "a sign-in at most 24 hours old for `--as`" is
  right: D353 doesn't include it.
- An old replica can't insert into `sessions` once the column is `not null`;
  `docs/running.md` already tells people to stop every old replica first.
- ACH caps only console sessions (`console_session.go`, `ExpiresAt`); its
  OAuth refresh is stored again with a new TTL each time (`oauth_token.go`,
  `issue`). Obot's local sessions last a fixed 7 days
  (`pkg/localauth/provider.go:46`). The plan's table still holds.
- Existing Dex tokens and older sessions: a second sign-in replaces the shared
  Dex token with a newer one, so an older session never outlives it in Dex.
