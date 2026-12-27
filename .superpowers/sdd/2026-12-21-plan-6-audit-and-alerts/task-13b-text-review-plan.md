# Task 13b, text review: plan and decisions

Reviewer's angle: the task against its approved design, the earlier
decisions, the plan's other tasks and constraints, and the code at `268885d`.
Read only; nothing was built or run. "Plan" is
`.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`; "design
file" is `.private/superpowers/specs/2026-12-27-auditor-role-and-audit-keys-design.md`.

## Important

### 1. Task 16's trace route doesn't know auditors or audit keys

**Words.** Task 16 (plan, about line 3323): "`GET
/api/v1/audit/calls/{request_id}/trace` returns the request's spans to whoever
may read one of its calls or events …, found as the actor or `on_behalf_of`
unless they are an admin. … An admin's read writes `audit.viewed`". Task 13b
(2839) changes Task 16 only by its migration number.

**Evidence.**
- D382 (plan 147): an auditor "reads the whole audit". As written, Task 16
  gives an auditor 404 for a request whose record they can read.
- D383 and the design file's table name three routes for an audit key. Task
  13b's Step 4 (3052) walks every route in the source and expects 401 "but for
  the audit's three". The trace route is a fourth path under `/audit/calls/`.
  An implementer of Task 16 who puts it beside the other three, in the new
  `audits` router, opens it to audit keys and breaks that test. One who leaves
  it in `me` doesn't. Nothing says which.
- "Whoever may read one of its calls or events" suggests keys and auditors,
  "unless they are an admin" excludes them: two implementers differ.

**Tried to disprove.** Design 9.11 and 9.12 (3063) and Task 17's acceptance
don't settle it. Traces are "detail", not the record, so leaving auditors out
could be meant, but no text says so.

**Replace** in Task 16, from "found as" to the bullet's end:

> found as the actor or `on_behalf_of` unless they read everything: an admin
> or an auditor (D382). It is in the `me` router, behind `require_user`: an
> audit key reads Task 13's three routes only and gets 401 (D383). 404
> otherwise, the same for an ID that doesn't exist and when traces are off. An
> admin's or an auditor's read writes `audit.viewed` like that route's. Test:
> a stranger's request and nobody's are the same 404; an admin and an auditor
> read it, each recorded; an audit key gets 401.

And add to Task 13b's line 2838: "Task 16's trace route is open to auditors
and not to audit keys."

## Minor

### 2. What a refused audit key leaves outside the three routes isn't said or tested

**Words.** "`an_audit_key_opens_nothing_else`: … each method: 401" (3052); the
reasons at 2974-2977 are for the three routes only.

**Evidence.** The design file (104, 119) wants it "recorded as
`auth.refused`" everywhere, "with the reasons there are (`unknown_key`,
`revoked`, `expired`)". On the other API routes the unchanged code goes through
`caller()` (`crates/sekisho-server/src/auth.rs:228-234`): reason
`invalid_token`, anonymous, no credential, also for a valid key; and the
message "not a session token; environment keys work only on the gateway and the
routes sekisho use reads", which doesn't help who sent an audit key. On the
gateway it is `malformed_credential` from `extAuthz`
(`crates/sekisho-hooks/src/authz.rs:468`). An implementer could reasonably add
a look-up of the key on every route instead. No server test holds the record.

**Replace.** After 2977 add:

> Anywhere else an audit key is a token that doesn't verify, as today: 401 and
> `auth.refused`, anonymous, without the key's ID (`invalid_token` on the API;
> the hooks' own reason on the gateway). It isn't looked up there. The API's
> message says "not a session token; an environment key works only on the
> gateway and the routes sekisho use reads, an audit key only on the audit's".

and in Step 4's test: "401, but for the audit's three, and one of them checked
to leave an `auth.refused` with `invalid_token` and no secret".

### 3. Files leaves out two files that won't compile without a change

**Words.** "Test: `crates/sekisho-store/tests/{audit_keys,people,offboarding}.rs`,
`crates/sekisho-server/tests/…`" (2868), "`update_user(…, change: UserChange, …)`
… replaces its two `Option<bool>`" (2930), "`Settings.auditor_groups`" (2988).

**Evidence.** `crates/sekisho-store/tests/admin_changes.rs:486, 500, 4077` call
`update_user` with two `Option<bool>`. `crates/sekisho-cli/tests/common/mod.rs:61-77`
builds `Settings { … admin_groups … }` in full. The global constraint commits
"the task's **Files** and **Docs** paths only", so a commit by this list leaves
a tree whose tests don't build.

**Replace.** `crates/sekisho-store/tests/{audit_keys,people,offboarding,admin_changes}.rs`,
and add `crates/sekisho-cli/tests/common/mod.rs` (`Settings.auditor_groups`).

### 4. Migration 0031 holds up more than writers

**Words.** "PostgreSQL carries both to every partition and reads the table once
to check them, holding up writers for that long" (2909-2911).

**Evidence.** `ALTER TABLE … DROP/ADD CONSTRAINT … CHECK` takes ACCESS
EXCLUSIVE, so reads wait too. The table is read once only if everything is in
one `ALTER TABLE`; two `ADD CONSTRAINT` statements read it twice. The migration
is one transaction, and it alters `users` too: written in the order the task
lists (`users` first), the lock on `users` is held through the scan of
`audit_events`, and the API reads `users` at every request
(`auth.rs:252`), so signed-in requests of a running replica wait as well, up
to the pool's 30 s `lock_timeout` (`crates/sekisho-store/src/lib.rs:114`).

**Replace:**

> … are made again with `'audit_key'` added, dropped and added in one `ALTER
> TABLE`, so PostgreSQL reads every partition once. Nothing reads or writes
> `audit_events` meanwhile. This comes first in the file and `users` last, so
> that `users`, which every API request reads, is locked only for a moment.
> `docs/running.md` says so where it describes `sekisho migrate`.

### 5. The runs contradict each other and the global constraints

**Words.** Step 6: "the `audit` and `people` suites once each … Then the
workspace, fmt and clippy, once, on the reviewed code". Step 8: "Three
reviewers and a judge …; after their fixes, Step 6's runs on the final code".

**Evidence.** Step 6 comes before the review, so its code isn't "the reviewed
code", and Step 8 runs all of it again. Global Constraints: "A task runs the
suites it changes once … after a fix, the suite that failed runs again". The
task changes only `crates/sekisho-e2e/tests/audit.rs`; no `people` e2e test is
named. That constraint's list of tasks that end with `cargo test --workspace`
("Tasks 1, 4, 10, 13 and 16") doesn't have 13b.

**Replace.** Step 6's last line: "These run in Step 8, on the reviewed code."
Step 8: "after their fixes, on the final code in WSL2: the workspace, fmt and
clippy, and the e2e suites `audit` and `people` (it covers offboarding and the
users API, which change) once each on a fresh stack." Global Constraints: "at
the end of Tasks 1, 4, 10, 13, 13b and 16".

### 6. D381's row still says only an admin reads everything

**Words.** Plan 146: "for anyone but an admin, naming any other ID … is one and
the same 403 …; an admin's read leaves one `audit.viewed`".

**Evidence.** D382 and D383, in the next two rows, make both false. D360's row
was amended for them, D381's not. (Design 9.11 is right: its next paragraph
says who reads everything and that their reads are recorded as an admin's.)

**Replace.** "for anyone who doesn't read everything (since 2026-12-27 admins,
auditors and audit keys do: D382, D383), naming …; a read by one who does
leaves one `audit.viewed` …, so people aren't told who read their records".

### 7. Three summaries of the plan are from before 13b

**Evidence and replacement.**
- Goal (26): "lets admins and people read and export them" → "lets people read
  and export their own, and admins, auditors and audit keys all of them".
- Global Constraints, Names (175): "key tokens `sek_<id>_<secret>`" → add "and,
  for audit keys, `sekaudit_<id>_<secret>` (D383)". Every task is given these
  constraints, and this one breaks the rule as written.
- File structure (258-277): the migrations' row was extended, but the new
  `crates/sekisho-core/src/audit_keys.rs`, `crates/sekisho-store/src/audit_keys.rs`
  and `crates/sekisho-server/src/api/audit_keys.rs` have no row. Add one:
  "Audit keys: the token, the table, the admin routes (Task 13b)".

### 8. Step 7 misses passages of `docs/audit.md` that become wrong

**Words.** The rows name "Who reads what", "Audit keys", "Into a SIEM" and "the
tables".

**Evidence.** Not covered, though the global constraint asks a task to correct
"anything it made wrong elsewhere":
- the introduction of "Reading and exporting" (532): "They are for anyone
  signed in, with a session token";
- "What a record holds" (305): "Who: a person or an agent … Otherwise
  `anonymous`";
- the OCSF tables (737-757): `audit_key.…` has no class, and
  `actor.user.uid` comes from `sekisho.actor_id`, which a key doesn't have.

**Replace.** Add a row:

> | the same: the start of "Reading and exporting"; "What a record holds"; the OCSF tables | An audit key works there too; an audit key as the actor, with a name and no ID; `audit_key.…` is Entity Management (3004), and for a key the actor is `sekisho.credential_id` |

## Looked at and rejected

- *`created_by_email` has no source in the store's interface.* `emails()` in
  `crates/sekisho-server/src/api/keys.rs:308` is the pattern for it.
- *The auditor is walked only over the `admin` router, the design file says the
  whole list.* In the other routers an auditor is an ordinary person, so there
  is no single answer to expect, and Step 5 makes a new router fail a test.
- *No test for an agent's key.* `tests/audit_api.rs:789` has it.
- *The 422 for an agent's `auditor` can't be reached through the API.* True
  (`api/users.rs` answers 404 for an agent first), but the task puts the 422 in
  the store and tests it there.
- *An audit key keeps working when its maker is only disabled.* The owner's
  decision is that it isn't tied to them; offboarding is where it is listed.

## Checked and found right

- **The design file is implemented whole:** the table of what the permission
  covers; mark or group, read live; admins only; never an agent (CHECK, 422,
  group); ends at the next request and cuts an export; `me` and users fields;
  the token's form, hashing and own table; 90 days by default, 365 at most;
  two of one name; `audit_keys_made`, keys left alone; the four events in the
  change's transaction; the actor and credential kinds; the simpler SIEM loop;
  every test it asks for. Nothing on its "Not in this task" list slipped in.
  Additions (the count in `user.offboarded`, 409 for a maker disabled
  meanwhile, revoking twice records once, an admin may mark themselves) follow
  from it.
- **Earlier decisions:** D336 (the contrast with agents' keys is stated), D345
  and D358 (records commit with the change; the coverage test), D353, D357 (no
  secret; names copied), D359 (the collapsing key has the credential's ID, so
  two keys of one name stay apart; an unknown ID isn't recorded), D360
  (amended), D361 (a cursor is bound to the filter, not to who asks), D366,
  D375-D378 (the mark's events target the person, the key's target the key),
  D381 in the design's body.
- **Other tasks:** migrations 0031, 0032, 0033 agree in the constraints, Tasks
  13b, 14 and 16; the coverage test's `Pending` range 14 to 17 is untouched;
  Task 17's acceptance, the independent review, Review Focus 7 and the spec
  coverage row name D382 and D383; plan 7's row has the mark, the auditor's
  view and the keys' page.
- **Design sections** 9.1, 9.5, 9.11, 9.12 and section 14 (the owner's list and
  our calls), and `decisions.tsv`, agree with the task and mark decided and our
  calls the same way.
- **Names and facts in the code:** the constraint names; only `audit_events`
  needs the kinds; `AuditContext`'s extractor answers 500 without a `Caller`;
  the hooks refuse the token as `Malformed`; `parse_token` doesn't take
  `sekaudit_`; the reasons exist; `check_label`, `agent_cannot`, `KeyState`;
  offboarding's `FOR UPDATE` conflicts with the maker's `FOR SHARE`; every
  router's guard answers an audit key 401 today, `/internal` included.
- **Size:** right as one task and one commit, like Tasks 11 to 13.

## Counts

Critical 0, Important 1, Minor 7.
