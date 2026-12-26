# Task 11 code review: plan and decisions

Read only: the brief, the constraints, the design (9.1, section 14), both
review packages and the code around them. No suite was run by me.

**0 Critical, 0 Important, 2 Minor. Verdict: approve**, once the e2e `people`
run that Step 4 asks for has passed (the report says it was only compiled).

## Findings

### P1 (Minor). Two public sentences still say a token always has its hour

- `docs/gateway.md:138`: "`token_expired` | An hour has passed: ask again"
  (the table for delegated tokens).
- `README.md:314`: "The access token works for an hour as a bearer token".

**Scenario:** someone runs `sekisho run --as report-bot` 10 minutes before
their session's 7 days are up. After 10 minutes the gateway answers 401
`token_expired`. The table says an hour has passed and to ask again; no hour
has, and asking again fails, because the session is over: they must sign in.

**Tried to disprove:** a delegated token already ended with its subject token,
so "an hour" was loose before. But asking again then worked; at the session's
end it doesn't. The brief doesn't name either line, but the project's rule 2
has each change update the pages it affects, and the brief does correct the
same sentence in `people-and-sign-in.md`.

**Fix:** gateway.md: "The token's time is up (an hour, or the session's end if
sooner): ask again, or sign in if the session has ended". README: "works for
an hour, or until the session ends if that is sooner,".

### P2 (Minor). A comment was joined into one long line

`crates/sekisho-store/tests/sign_in_state.rs`, the doc comment of
`old_sign_in_records_are_purged` ("Sessions that ended, and setup links used
or expired, ..."): about 125 characters, where the file wraps at 80. rustfmt
doesn't catch it. No behaviour. **Fix:** wrap it.

## The brief, line by line

| Requirement | Met | Where |
|---|---|---|
| One end, never moved; `idle_expires_at` gone | yes | `sessions.rs` `rotate`, 0029; only migrations and the upgrade test still name the column |
| Comment at the maximum about more than 30 days | yes | `install.rs`, `MAX_SESSION_LIFETIME_HOURS` |
| Whole seconds, rounded down | yes | `create_session_for`; `date_trunc` in 0029 |
| New requests stop by `exp`, streams within a minute | yes | `tokens()`; `start_session_ends`, 60 s |
| `absolute_limit` touches no key or connected account | yes | `end_expired_sessions` writes session rows and records only |
| Order in `begin_refresh`; rotated-away token as before | yes | `sessions.rs`; two store tests |
| Refresh that crosses the end | yes | `tokens.rs`: after Dex, before the key; ends, commits, records, `invalid_grant`; no rotate, no `record`. Dex's rotated token is still kept, by `ask_dex` under its own lock, so the next daily check isn't refused |
| Records: `session_expired`; `system`, person, `expired_at`; `idle_since` gone | yes | `ended()` |
| The CLI's last 5 minutes: no CLI code | yes | no file under `sekisho-cli` changed |
| Migration SQL | yes, word for word | 0029, plus a comment |
| `end_expired_sessions`: 500, skip locked, one record each, announced, count | yes | `sessions.rs` |
| `purge_sign_in_records` only deletes; `CLIENTS_KEPT` | yes | its unused context parameter went too |
| `start_session_ends`: own task, first tick at once, failure retried, every replica | yes | `app.rs`, `main.rs`; the partitions are made before it starts |
| `GET`/`PUT /api/v1/sign-in-settings`: body, 422, 400, 401, 403 | yes | `sign_in_settings.rs`, in the admin router |
| Store getter and setter; no row is 168; unreadable is an error | yes | `install.rs` |
| `lock_settings`, before under it, record in the same transaction, same value writes nothing | yes | `install.rs`; matches D378 |
| The setting read on the session's own transaction, not cached | yes | `create_session_for` |
| `SignInSettingsRecord`; `REASONS` comment; `AUDITED`, `ELSEWHERE`; `CHANGES`; `12..=17` | yes | as named |
| `exp`, `expires_in`; no `refresh_token_expires_in` | yes | `tokens()`, and a test |
| `e2e/dex.yaml`: comment, no value | yes | the brief's words |
| Every test Step 1 names | yes, all present, asserting what it asks | store, auth, mcp, hooks, server, e2e |
| Tests that change with the rule | yes | as listed, none weakened |
| Step 2, RED | in part | many failed to compile rather than fail; the report says so and broke each rule in turn instead. Good enough |
| Step 4, suites | reported passed; not checked by me | e2e `people` still to run |
| Docs: people, running, api, audit, cli, mcp, gateway | yes, every bullet | the Dex warning is word for word |

## Decisions

- **D353:** 7 days, 1 hour to 30 days, fixed at sign-in, MCP clients and
  `--as` included, one limit, Dex's limits no shorter. Met.
- **D366:** as amended 2026-12-26. Met. Migrated sessions get 7 days whatever
  the setting.
- **D376:** the end commits with its record; actor `system`, target the
  person. Met.
- **D378:** before and after, nothing recorded when nothing changes. Met.

## The implementer's choices and concerns

- Four extra tests, `docs/README.md` (it contradicted `running.md` on when to
  stop old replicas) and the "Nobody has to sign in again because of the new
  key" line: all follow from the task. No scope creep.
- Concern 2, a `PUT` can't repair an unreadable stored value: not a finding.
  It follows from "reads the value before" and "an error", and no API call
  can write such a value.
- Concern 3, a number beyond `i64` is 400, not 422: not a finding. It is
  refused, and nothing is written.
- Concern 4, a token from before the upgrade: the brief foresees it; the
  minute's look ends the session, and hooks know ended sessions for 65 min.
