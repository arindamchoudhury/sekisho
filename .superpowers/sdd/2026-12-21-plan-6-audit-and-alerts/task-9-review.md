# Plan 6, Task 9: independent review

Base `552548c`, work uncommitted in the working tree. Read: the brief, the
global constraints, the report, the whole source and docs diff, design
section 9.11 with D357-D359 and D375-D378. Of the tests diff: the new
tests (`admin_changes.rs`, `audit_coverage.rs`, auth `local.rs`, server
`people.rs`, e2e `audit.rs`) and the server's `agents.rs` and
`agent_grants.rs` in full; in the other files the removed and changed
assertions, not each of the 513 mechanical argument changes. No test was
run: the findings come from reading.

## Verdicts

- **Spec compliance: met, with two gaps.** Every row of the event table has
  its writer, in the right place, once, with the right actor and target,
  and all but the connectors' commit with their change. The gaps: a
  connector change can be made with no record (Important 1), and
  `user.updated` doesn't reliably name the groups that changed, which is
  what it is for (Important 2, partly plan-mandated).
- **Quality: good.** Lock order, transactions and refusals are sound.
- **Final verdict: Needs fixes** (0 Critical, 2 Important, 8 Minor). Both
  Important fixes are small.

### Not verified

- The report's test runs (RED, GREEN, the final workspace run, e2e) are its
  claims; I didn't rerun them.
- Important 1 is read from the code, not reproduced. That a caller who
  hangs up drops the handler is what `local.rs`'s `on_task` exists for.
- No test races two admins on one row (the report says so). By reading, the
  comparison is under the row lock everywhere.

## Important

### 1. A connector can be changed or deleted at Dex with no record

`crates/sekisho-server/src/api/connectors.rs:146-150` and `:188-192`

`put` and `delete` await Dex in the request's own future and submit the
record after it. When the caller hangs up, the future is dropped at that
`await`: Dex may already have the change, and `submit` never runs. The same
happens when Dex applies the change but answers after `DEX_TIMEOUT`: the
handler returns 503 and records nothing.

*Scenario.* An admin (or a stolen admin session) sends `PUT
/connectors/github` with their own OAuth app or a wider `orgs`, and closes
the connection once the request is sent. Dex now trusts it, and no record
says so. A retry doesn't repair it: its `before` is read from Dex, so a
creation shows as an update between two equal states. For `delete`, a retry
answers 404, so `connector.deleted` is never written and
`connector_deleted` never runs: the sessions of the people who signed in
through it stay open. (That half is older than this task.)

`docs/audit.md` ("When records are lost") tells of the queue only, and the
report's concern names only a full queue and a killed process.

*Fix.* Run the Dex call, the `submit` and `connector_deleted` on a task of
their own, as `local::reset` and `local::delete` do with `on_task`. When Dex
times out, submit the record with outcome `unknown`, and say so in the docs.
Test it with a fake Dex that applies the change and then stalls.

The setup link has a smaller form of it
(`crates/sekisho-auth/src/local.rs:432-439`): the password goes to Dex, then
`use_up` records it. Someone who hangs up in between has set the password
with no `local_account.password_set`, and the link still works. The same
`on_task` would cover it.

### 2. `user.updated` can fail to name the group that made someone an admin

`crates/sekisho-store/src/audit/change.rs:107`,
`crates/sekisho-store/src/users.rs:337-340`

D378 records identity provider groups because they can make someone an
admin through `SEKISHO_ADMIN_GROUPS`; no `user.admin_granted` is written for
that way. But all four lists (`idp_groups` before and after,
`groups_added`, `groups_removed`) go through `listed`, which stops at about
2 KiB, and they are sorted. At about 33 bytes a group
(`microsoft/<name>`), that is some 60 groups.

*Scenario.* Someone in 100 Entra groups signs in for the first time.
`microsoft/sekisho-admins` sorts past the cut in both `after` and
`groups_added`, so the record says "… and 40 more". They are an admin, and
nothing says how. The next sign-in overwrites the stored groups, so it can't
be found out later.

A second case is the implementer's own: when many groups come and many go
at once (an organisation renames its groups), the two `details` lists come
to over `DETAILS_MAX_BYTES` (4,096), and `details` is replaced whole by
`details_dropped`. That contradicts deviation 3, whose reason for the lists
is that `before` and `after` cut long ones.

**Plan-mandated in part:** the brief says identity provider groups go
through `listed`. The brief also gives a state 16,384 bytes, which the 2 KiB
cut never uses.

*Fix.* Give `listed` a size. Let `idp_groups` in the states take about
14 KiB each, and each of the two `details` lists about 1.5 KiB, so
`details` always fits. Test 200 groups with the last one looked for, and
100 swapped for 100 others.

## Minor

1. **`docs/agents.md:289-294` contradicts `docs/audit.md`.** It says a
   budget on an agent is a record "about the agent"; `agent_budget.*`
   targets the budget (brief and `audit.md`). Someone who filters by the
   agent misses its budgets. Fix: say that a budget's record is about the
   budget and names the agent.
2. **`audited.rs:157-158` lists events its route can't write.** `PATCH
   /api/v1/users/{id}` answers 404 for an agent before `update_user`, so
   `agent.disabled` and `agent.enabled` never come from it. Fix: drop both;
   the agents' own routes list them.
3. **The coverage test skips `x::post(` in silence**
   (`audit_coverage.rs`, `changing_routes`). A route written
   `axum::routing::post(h)`, or a router from another file through
   `.merge(`, isn't seen and doesn't fail. `api/mod.rs` uses neither today
   (its four `.merge` calls are of its own routers). Fix: assert that no
   `::post(`, `::put(`, `::patch(` or `::delete(` with that shape is there,
   and that only the known routers are merged.
4. **The coverage test proves the tables, not the writing.** Minor 2 passes
   it. That is what the brief asked for. A cheap addition is to check that
   each event not `Pending` appears as a string in some `src` file other
   than `core/audit.rs` and `audited.rs`; all do today.
5. **Two module comments describe the old way:**
   `api/agents.rs:15-17` ("a `tracing` event of target `audit` … plan 6
   turns them into records") and `api/agent_grants.rs:12-13`.
6. **`docs/agents.md:299`: `tool_grant.stale` "once when it goes stale".**
   A grant already recorded as stale is recorded again when its server
   moves, since its approval is then taken back. The behaviour is right and
   tested; the sentence isn't. Fix: add "and again if its server moves".
7. **Deleting a local account twice makes two `local_account.deleted`**
   (`users.rs:762`), against D378's "a call that changes nothing leaves no
   record". Documented, and needed for a retry after a database failure.
   Fix, if wanted: skip it when the person is already disabled and the last
   such record is there; otherwise note the exception in D378.
8. **`rows_but_changes` can hide a wrong record.** Refusal tests in hooks,
   MCP and server now drop every change event, so a refused call that also
   wrote a change would pass. Two tests check this apart (a refused `PATCH`,
   a refused approval). Fix: count rows before the call and compare after,
   in the server's refusal tests at least.

### For Task 10

- Deleting an environment cascades to its keys and budgets
  (`environments.rs:1239`) with no `key.revoked` or `budget.deleted`. The
  route is `Pending(10)`. Task 10's record should list the keys that went.

## The 14 deviations

| # | Verdict |
|---|---|
| 1. `local_account.deleted` each time | Accept; see Minor 7 |
| 2. `user.offboarded` only when something changed | Accept |
| 3. `groups_added`, `groups_removed` | Accept the idea; its sizes defeat it (Important 2) |
| 4. Reasons `revoked` and `offboarded` | Accept; both are in `REASONS` |
| 5. `set_admin` locks the user's row | Accept. Leaving it apart from `use_up` is the brief's, for lock order |
| 6. `validate_description` and `by` removed | Accept: the description is still validated before anything changes |
| 7. No notification when nothing changed | Accept: nothing changed for a replica to read. Not quite true of `change_user`, which always notifies; harmless |
| 8. Users `PATCH` on an agent writes `agent.*` | **Wrong as stated.** The store function does; the route answers 404 first (Minor 2) |
| 9. Connector delete reads Dex first | Accept: 404 as before, 503 with nothing changed |
| 10. `definition_sha256` in `GrantRecord` | Accept: a hash of a public definition, and D378's design text names it |
| 11. `ELSEWHERE` | Accept |
| 12. `too_many_arguments` allowed | Accept |
| 13. Log helper renamed, the server's deleted | Accept. Every check that used them now reads rows or the `warn` lines, and most are stricter |
| 14. 513 call sites by script | Accept. No assertion was lost in the ones I read |

**The report's concerns.** The flaky loss-report test is outside this diff;
waiting for `lost()` to reach 3 is the right fix. The connector concern is
understated (Important 1). The admin mark after the password, in its own
transaction, is the brief's and is safe: a failure leaves no admin, and
`sekisho admin-link` makes another link.

## Risks checked and found sound

- **Locks.** Users, sessions, Dex tokens, links; users, agents, entries;
  group, then members. `SetupClaim` holds only the link and takes no user
  lock, so it can't deadlock with a reset or a disabling. `lock_entry` is
  exclusive, so the grant functions compare safely, and `record_probe`
  takes the same lock.
- **Callers.** The own-account 409 and an agent's 404 still come before any
  change; `link_refused` still hides another agent's name from a Manager.
- **Safety.** Disabling still ends sessions, deletes unused links and
  forgets connections, also for someone already disabled.
- **Secrets.** No record type has a field for one. `Debug` of the claim and
  the link leaves the token out. The test looks for texts, hashes, sealed
  seeds and private bytes, in hex and base64.
- **Floods.** One row per probe whatever a server renames; tool names are at
  most 256 bytes; reordered provider groups make no row; `/setup` records
  only after the bootstrap token is verified.
- **Failing closed.** A record that can't be written stops the change
  (D358), offboarding and revocation included. That is the decision, not a
  defect. The records themselves can't trip a table check: names, states and
  details are cut first.
- **Actors.** `system()` only where nobody acted: provider changes, probes,
  the hourly key check, the first key and `admin-link`.
- **Docs.** The new links resolve, nothing secret is in them, and
  `audit.md` still says that nothing reads the records yet.

## Strengths

- The states are named field by field, so a new column can't leak in.
- `update_user`, `update_agent`, `create_invited_account` and
  `reset_local_account` turn half-done changes into whole ones.
- The rollback test works both ways: a refused change leaves no row, and a
  row that can't be written leaves no change.
- "Changes nothing, writes nothing" is tested for each case the brief names.
- The report tells which assertions changed meaning, and it is accurate
  apart from deviations 7 and 8.

## Re-review of fix round 1

Scope: the diff from tree `ad35912f` to `2a42286a`, and the findings above.
Read only; I ran no tests. The report's RED, GREEN and clippy results are
its claims.

**Verdict: Approved.** 0 Critical, 0 Important, 1 new Minor. One older gap
under "Out of scope" needs a decision.

### The findings

| Finding | Verdict | Where |
|---|---|---|
| Important 1: a connector change with no record | ADDRESSED | `connectors.rs:88` (`on_task`), `:167` and `:223` (`NoAnswer` recorded as `unknown`), `:189` and `:236` (submitted before the answer); the setup link's password in `local.rs:460-497` |
| Important 2: groups cut too short | ADDRESSED | `change.rs:89` (14,000 bytes), `:93` (1,536 each), `:116-121`; `users.rs:331`; `core/audit.rs:207` |
| Minor 1: whom a budget's record is about | ADDRESSED | `docs/agents.md:294-296` |
| Minor 2: `agent.*` listed for the users `PATCH` | ADDRESSED | `audited.rs`, the users `PATCH` entry |
| Minor 3: `x::post(` and foreign routers skipped | ADDRESSED | `audit_coverage.rs:49`, `:82`, `:97` |
| Minor 4: tables checked, not writers | ADDRESSED | `audit_coverage.rs:176` |
| Minor 5: two stale module comments | ADDRESSED | `agents.rs:15`, `agent_grants.rs:12` |
| Minor 6: "once when it goes stale" | ADDRESSED | `docs/agents.md:299-301` |
| Minor 7 | Left as it is, by ruling | |
| Minor 8: a refused call's wrong record hidden | ADDRESSED for the server's tests, which is what I asked for at least | `tests/common/mod.rs:186`, `:226`; hooks and MCP unchanged |

### What I checked in the fix

- **`NoAnswer`** (`dex.rs:310-329`). In tonic 0.14.6 a status that came from
  the server has no source, and one tonic made from an error keeps it, so
  the split holds. A failed connection carries `ConnectError`: never sent.
  Dex's own refusals are `Unknown` without a source, still `Invalid` (422).
  What moved from 422 to 503 is a connection lost during a call.
- **Doubt goes one way.** A stream the server refused unprocessed, or a Dex
  whose address swallows packets until our 10 s are up, also gives
  `NoAnswer`: a needless `unknown`, never a missing record. No definite
  refusal by Dex becomes unknown.
- **Other callers.** `oauth.rs` and `revalidate.rs` treat it like
  `Unreachable`, and use Dex's HTTP side, which never gives it.
  `ensure_client` and offboarding's `revoke_refresh` don't look at the kind.
  `local_accounts.rs:57` no longer says that nothing was changed.
- **The tasks.** A panic gives a 500 or the "unfinished" page, and drops the
  claim, which rolls back. The link's row is held for hashing and one Dex
  timeout, as before. The lock order is unchanged: `set_admin` still runs
  after `use_up` has committed.
- **Sizes.** Worst state: 14,000 for groups, about 30 for the note, 1,524 for
  an email of 254 control characters at 6 bytes each, 600 for the name and
  about 100 for the rest, so about 16,250 of 16,384. Worst `details`: about
  3,200 of 4,096. Only the record is cut, not the stored person.
- **The loss-report test** still catches a double count. The trigger holds
  the report 1.5 s against a try of 0.3 s, the fourth loss comes while it is
  held, and both final checks stay. It is the only test that sleeps in
  PostgreSQL, so the wait can't be met by another.
- **The check in `call()`.** Changes commit before the answer, so reading
  without a flush sees them. It doesn't look after a `GET` or a 5xx, or at
  queued events, and says so of the last. Something else recorded meanwhile
  would fail the test, not hide anything; no server test makes such calls at
  once except the three that answer 503.

### New Minor

1. **`docs/audit.md:310-312` stops short.** It says that nobody's sessions
   end after an `unknown` deletion, "since it may still be there". It
   doesn't say what to do if it is gone: trying again answers 404 and ends
   none either (see below). Fix: say so, with the way out: `PUT` the same ID
   again, then `DELETE` it.

### Out of scope

- **After an unanswered deletion that Dex did make, access can't be ended by
  trying again.** `connectors.rs:217` answers 404 because Dex no longer has
  the connector, so `connector_deleted` (`:243`) never runs. Dex then fails
  each check of those people, which Sekisho treats as Dex being unavailable
  (`sweep.rs:49`), so their environment keys keep working with no end. The
  503 says "try again", and the 404 looks like success. The same happens if
  the database fails in `connector_deleted`. The commit before Task 9
  behaved the same, so the fix didn't cause it, and I missed it in the first
  review. I would rate it Important on its own. Fix: when Dex has no such
  connector but people still have it as `dex_connector`, run
  `connector_deleted` and answer 204. It needs a decision, here or as an
  open item.
- If the database fails after Dex took a setup link's password
  (`local.rs`, `use_up`), there is no record. The link still works, and
  using it again records it. As before.
- `docs/people-and-sign-in.md`'s example for `PUT /connectors/{id}` sends
  `"kind"`, but the API takes `"type"` and refuses unknown fields. Older than
  this task.
