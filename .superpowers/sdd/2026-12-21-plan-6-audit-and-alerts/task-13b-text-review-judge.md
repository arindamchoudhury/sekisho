# Task 13b: the judge's verdict on its text

Three reviews judged against the working tree on `268885d`, the design file,
the release 1 design and the code. Nothing was built and no file but this one
was changed. The SIEM loop below was run with `bash`, `curl` and `jq` against a
small local stub, outside the repository, with its 60 s waits cut to 1 s.

**Result: 0 Critical, 1 Important, 12 Minor upheld. No question for the owner.**
The reviews had 21 findings (plan 8, correctness 4, tests and docs 9).

P = plan review, C = correctness review, T = tests and docs review.

## Upheld

| # | Point | From | Grade | Decision | Evidence |
|---|---|---|---|---|---|
| 1 | The SIEM loop isn't specified well enough to be safe | T1 | Important | A whole loop goes into Step 7, a corrected version of T1's | `docs/audit.md:690-711`: the key would be in curl's arguments, `-f` can't tell a 401 from a server that is down, `echo > cursor` empties the file first, and without `/api/v1/me` nothing notices a person's token. Global Constraints call docs that lead to an insecure setup Important |
| 2 | Task 16's trace route doesn't know auditors or audit keys | P1 | Minor | Auditors yes, audit keys no: **our call**, see below | Plan 3323-3329 says "unless they are an admin". It fails closed (an auditor gets 404), so Minor |
| 3 | What an audit key used elsewhere leaves in the record | P2, C4, T4 | Minor | On the API, `auth.refused` with `invalid_token`, anonymous, **and the key's ID if it exists**; the gateway names none. See below | `auth.rs:120-132`: `bad_token` names an environment key and would leave an audit key out |
| 4 | Migration 0031's locks are described wrongly | P4, C3 | Minor | One `ALTER TABLE` for `audit_events`; no order prescribed; the docs say only that it takes longer | `docs/running.md:14` has every replica stopped before `migrate`. See below |
| 5 | The partition test never meets a partition from before 0031 | C1, T6 | Minor | Migrate to 0030, make a partition, then 0031 | `sekisho-store/src/lib.rs:178-198` makes partitions only after every migration; `tests/people.rs:335-370` is the pattern |
| 6 | Files that must change aren't listed | P3, C2, T5 | Minor | Five files added | `tests/admin_changes.rs:440-453, 486, 500, 4077`; `sekisho-cli/tests/common/mod.rs:61-77`; `sekisho-testkit/src/audit.rs`, `CHANGES`; comments in `audit/query.rs:170` and `audit/writer.rs:28`. The commit is by path |
| 7 | Steps 6 and 8 both run everything, and Step 6 "on the reviewed code" before the review | P5 | Minor | The runs are Step 8's; 13b joins the list of workspace runs | Plan 184-193, 3071-3079, 3095-3098 |
| 8 | The route walk can pass without walking | T2 | Minor | The reader gives the router and `get`; a floor for `admin`; the routes let through are exactly three | `tests/audit_coverage.rs:9,37` reads only `post`, `put`, `patch`, `delete` and no router |
| 9 | An auditor isn't checked where handlers ask `caller.admin` themselves | T3 | Minor | One sentence: another's agent, its keys, pending grants | `api/agents.rs:82`, `api/agent_grants.rs:195`. P rejected this since there is no one answer for a whole router; a few named routes have one |
| 10 | `details` of the new records | T9 | Minor | `key_id` beside `expires_at`; no `via` for the auditor mark | `audit/query.rs:793-796` matches `details->>'key_id'`: `key=<id>` would find nothing, without an error. `users.rs:386` gives `via` to the admin mark |
| 11 | Promised behaviour with no test | T7 | Minor | One new test, four additions to named ones | The task's Steps 2-4 |
| 12 | Docs that become wrong aren't in Step 7 | P8, T8 | Minor | Rows added and widened, in fewer words | `docs/audit.md:305-311, 532-533, 584-589, 627-628, 742, 754`; `docs/api.md:9-13, 37`; `docs/agents.md:319-321`; `docs/people-and-sign-in.md:327-329` |
| 13 | Older summaries in the plan contradict D382 and D383 | P6, P7 | Minor | D381's row, the goal, the names, the file structure | Plan 26, 146, 175, 258-277 |

### Who may read a trace (2): our call

- **Audit keys: already settled by the owner.** The design they approved says
  "anywhere but the three audit routes it is refused with 401". The trace route
  is a fourth. It stays in the `me` router, whose check refuses the key by
  itself, and Task 13b's walk fails if anyone moves it.
- **Auditors: yes.** Task 16's own rule is that whoever may read a request's
  record may read its trace. An auditor may read every record (the owner's
  "whole audit"), so leaving them out would be the exception. A trace adds
  little access: allow-listed attributes, never a prompt, an answer, an
  argument or a header. The approved table doesn't name this route, so it is
  marked "our call", which the owner can change. It is worth a line when the
  fixes are reported.

### An audit key in the wrong place (3): name it

Two reviewers would leave the ID out, or left it open; one would record it. It is recorded:

- An audit key reads everyone's records for up to a year. Whoever finds one
  will try it on other routes, and a record that says "some bad token" doesn't
  tell an admin which key to revoke.
- An environment key in the same place is named already. The cost is one
  `parse_audit_token` and one read by primary key, only for a token of that
  form; `key_caller` does the same read for environment keys.
- The hooks stay as they are: D383 says they never load these keys.
- The ID alone is recorded, with an anonymous actor, since the secret isn't
  checked there. `bad_token` does the same for environment keys.

### The SIEM loop (1), line by line

T1's loop is right in its main lines: the header on curl's input (`printf` is a
builtin, so it is in no argument list either), the prefix check, curl's own exit
counted besides the status, `mv` for the cursor, `umask 077`, the key read again
each time so that a new one is taken up without a restart. Changed:

- Without `-f`, its `*)` branch waits in silence on a 5xx, a 404 or a redirect.
  It now prints the status, as `docs/audit.md:723` promises.
- `-m 300`: a connection that hangs would stop the pull with no message.
- `page.json` and `cursor.new` are new files, so a second loop for `calls` needs
  a directory of its own, not only a cursor of its own.

Tried: two pages, an empty one, then a revoked key (stops, exit 1); a body cut
short with status 200 (tried again, nothing stored); 503 (tried again); 400
(prints the answer, exit 1); a person's token (stops before asking); a server
that is down (tried again). Each cursor was asked with in order and kept.

### Migration 0031 (4)

- One `ALTER TABLE` with both drops and both adds reads each partition once; two
  read them twice. That is worth its words.
- The order P and C propose (`audit_events` first, `users` last) is **rejected**.
  With the replicas stopped it changes nothing. With one still running it is the
  worse order: `change_user` (`users.rs:350-390`) locks `users` and then writes
  to `audit_events`, so a migration that holds `audit_events` and waits for
  `users` can deadlock with it.
- "Holding up writers" beside "stop every old replica" would suggest that
  `serve` may go on, so it leaves the docs' row.

## Rejected

| What | Why |
|---|---|
| P1's grade, Important | Fails closed, in a later task, and Task 13b's walk catches the only harmful way |
| P2, and C4's first choice: no ID for a misused key | Above |
| P4, C3: the order of statements; a sentence about readers waiting | Above |
| P5: naming the e2e suite `people` as one the task doesn't change | It covers offboarding and the users API, whose answers change, so it is run, once |
| T1: the requirements in words besides the loop | The loop shows them; the few reasons are in one paragraph |
| T2: a check that every router gave routes | `audits` is held by the exact set of three, `admin` by its floor, and `audit_coverage` already names every changing route of the rest |
| T3: a check on every agent route | Three routes show the rule |
| T4: one route of each guard | All of them end in `caller()` but `/internal`'s, which names no key today either. One route is enough |
| T5: a list of every comment to change | One row says it |
| P8: OCSF's actor from `sekisho.credential_id` | A key is no user; the guide says it has no `actor.user.uid` |
| T8: a row for the `key` and `credential` filters | With `key_id` in `details`, the sentences there are right as they stand |

The reviews' own lists of rejected points hold, but for P's on T3 (above).

**Missed by all three:** nothing serious. Found on the way and included above:
the possible deadlock in the proposed order, and the loop's silent wait.

**Against decisions:** no upheld fix contradicts one. `decisions.tsv` needs no
edit: its rows for D381, D382 and D383 stay true, and their patterns still match.

## Edits

Apply in this order. Each old text is in its file exactly once.

### Plan: `.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`

**1. Goal**

Old:
~~~~
append-only PostgreSQL tables, lets admins and people read and export
them, sends signed alerts for budgets and quarantine, gives sessions an
~~~~
New:
~~~~
append-only PostgreSQL tables, lets people read and export their own and
admins, auditors and audit keys all of them, sends signed alerts for
budgets and quarantine, gives sessions an
~~~~

**2. D381's row, the 403**

Old:
~~~~
for anyone but an admin, naming any other ID as actor, `on_behalf_of` or target person is one and the same 403
~~~~
New:
~~~~
for anyone who may not read everything (admins may, and since D382 and D383 auditors and audit keys), naming any other ID as actor, `on_behalf_of` or target person is one and the same 403
~~~~

**3. D381's row, `audit.viewed`**

Old:
~~~~
an admin's read leaves one `audit.viewed` per filter and minute, which targets nobody, so people aren't told that an admin read their records:
~~~~
New:
~~~~
a read by one who may leaves one `audit.viewed` per filter and minute, which targets nobody, so people aren't told that someone read their records:
~~~~

**4. D382's row**

Old:
~~~~
`user.auditor_granted` and `user.auditor_revoked` are about the person |
~~~~
New:
~~~~
`user.auditor_granted` and `user.auditor_revoked` are about the person; an auditor reads a request's trace too (Task 16) |
~~~~

**5. D383's row**

Old:
~~~~
whose offboarding lists them (`audit_keys_made`); the actor kind and the credential kind `audit_key` |
~~~~
New:
~~~~
whose offboarding lists them (`audit_keys_made`); the actor kind and the credential kind `audit_key`; a request's trace isn't theirs to read; tried on another API route, a key is refused and its ID recorded |
~~~~

**6. Global Constraints, names**

Old:
~~~~
  `x-sekisho-*`, key tokens `sek_<id>_<secret>`. LF line endings.
~~~~
New:
~~~~
  `x-sekisho-*`, key tokens `sek_<id>_<secret>`, audit keys'
  `sekaudit_<id>_<secret>` (D383). LF line endings.
~~~~

**7. Global Constraints, workspace runs**

Old:
~~~~
  the end of Tasks 1, 4, 10, 13 and 16.
~~~~
New:
~~~~
  the end of Tasks 1, 4, 10, 13, 13b and 16.
~~~~

**8. File structure**

Old:
~~~~
| `crates/sekisho-server/src/alerts/{mod,deliver}.rs` (new) | Alert events and webhook delivery |
~~~~
New:
~~~~
| `crates/sekisho-{core,store}/src/audit_keys.rs`, `crates/sekisho-server/src/api/audit_keys.rs` (new) | Audit keys: the token, the table, the admin routes (Task 13b) |
| `crates/sekisho-server/src/alerts/{mod,deliver}.rs` (new) | Alert events and webhook delivery |
~~~~

**9. Task 13b, Files**

Old:
~~~~
  `crates/sekisho-store/src/{lib,users,offboarding}.rs` and
  `src/audit/change.rs`; `crates/sekisho-server/src/{auth,config,app,main}.rs`
  and `src/api/{mod,audited,audit,audit_export,users,local_accounts,me,groups}.rs`
- Test: `crates/sekisho-store/tests/{audit_keys,people,offboarding}.rs`,
  `crates/sekisho-server/tests/{audit_keys,audit_api,audit_coverage,people}.rs`
  and `tests/common/mod.rs` (the reader of the router's source moves here from
  `audit_coverage.rs`), unit tests beside the code, e2e `audit`
~~~~
New:
~~~~
  `crates/sekisho-store/src/{lib,users,offboarding}.rs` and
  `src/audit/{change,query,writer}.rs` (the last two: comments);
  `crates/sekisho-server/src/{auth,config,app,main}.rs`
  and `src/api/{mod,audited,audit,audit_export,users,local_accounts,me,groups}.rs`;
  `crates/sekisho-testkit/src/audit.rs` (`audit_key.` joins `CHANGES`)
- Test: `crates/sekisho-store/tests/{audit_keys,people,offboarding,admin_changes}.rs`
  (the last calls `update_user` and lists a person's fields),
  `crates/sekisho-server/tests/{audit_keys,audit_api,audit_coverage,people}.rs`
  and `tests/common/mod.rs` (the reader of the router's source moves here from
  `audit_coverage.rs`), `crates/sekisho-cli/tests/common/mod.rs` (its
  `Settings`), unit tests beside the code, e2e `audit`
~~~~

**10. Migration 0031**

Old:
~~~~
  are made again with `'audit_key'` added. PostgreSQL carries both to every
  partition and reads the table once to check them, holding up writers for
  that long; `docs/running.md` says so where it describes `sekisho migrate`.
~~~~
New:
~~~~
  are made again with `'audit_key'` added, dropped and added in one `ALTER
  TABLE`: PostgreSQL carries both to every partition and then reads each only
  once to check them. Every replica is stopped meanwhile, as `docs/running.md`
  asks; it adds only that this upgrade takes longer the more audit records
  there are.
~~~~

**11. The keys' records**

Old:
~~~~
- The records' target is `audit_key:<id>` with the key's name;
  `details` holds `expires_at`. They commit with the change (D358).
~~~~
New:
~~~~
- The records' target is `audit_key:<id>` with the key's name; `details` holds
  `key_id`, so that the filter `key` finds them, and `expires_at`. They commit
  with the change (D358).
~~~~

**12. The mark's records**

Old:
~~~~
  with the states before and after, only when the mark changes. The mark for
  an agent is a 422 on `auditor`, by `agent_cannot`.
~~~~
New:
~~~~
  with the states before and after, only when the mark changes, and without
  the admin mark's `via`: only the users API sets this one. The mark for an
  agent is a 422 on `auditor`, by `agent_cannot`.
~~~~

**13. An audit key elsewhere**

Old:
~~~~
  past its end: `expired`; both with the key as the actor.
~~~~
New:
~~~~
  past its end: `expired`; both with the key as the actor.
- Anywhere else on the API an audit key is a token that doesn't verify, so
  `caller()` answers 401 and records `auth.refused` with `invalid_token`,
  anonymous. `bad_token` adds the key's ID if there is such a key, as it does
  for an environment key, so that a leaked one that is tried out can be found
  and revoked. That is one read of the database, only for a token
  `parse_audit_token` reads; if it fails, the ID is left out and the answer is
  the same 401. The message says where each kind of key works. `/internal` and
  the gateway (`malformed_credential`) name no key.
~~~~

**14. Step 2, the partition test**

Old:
~~~~
  - `an_audit_key_can_be_an_actor_in_every_partition`: a record with the new
    kinds goes into this month's partition and into one made after the
    migration.
~~~~
New:
~~~~
  - `an_audit_key_can_be_an_actor_in_every_partition`: a database migrated
    only to 0030 (as `tests/people.rs` does for 0004), with a partition and a
    record in it, then to 0031: a record with the new kinds goes into that
    partition and into one made afterwards, and an unknown kind into neither.
~~~~

**15. Step 3, an auditor's own read**

Old:
~~~~
    `audit.viewed` and `audit.exported` name the auditor.
~~~~
New:
~~~~
    `audit.viewed` and `audit.exported` name the auditor. A filter on their
    own ID leaves no `audit.viewed`.
~~~~

**16. Step 3, the walk and who sets the mark**

Old:
~~~~
  - `an_auditor_changes_and_reads_nothing_else`: every route of the `admin`
    router, taken from the router's source with its path parameters filled in,
    answers an auditor 403.
  - `only_an_admin_makes_an_auditor`: an auditor's `PATCH` on themselves and on
    another is 403.
~~~~
New:
~~~~
  - `an_auditor_changes_and_reads_nothing_else`: every route of the `admin`
    router, taken from the source of `api/mod.rs` with its path parameters
    filled in, answers an auditor 403. The reader learns to say which router a
    route is in and to read `get`; `audit_coverage` keeps what changes
    something. The test fails if it finds 70 methods or fewer there (79 at
    `268885d`). Elsewhere an auditor is an ordinary person: another person's
    agent and its keys are 404, and `GET /api/v1/grants/pending` leaves out a
    request that waits for someone else.
  - `only_an_admin_makes_an_auditor`: an auditor's `PATCH` on themselves and on
    another is 403; an admin sets and removes even their own.
~~~~

**17. Step 3, the settings' test**

Old:
~~~~
    group is 422; `SEKISHO_AUDITOR_GROUPS` refuses what
    `SEKISHO_ADMIN_GROUPS` does, naming itself.
~~~~
New:
~~~~
    group is 422; `SEKISHO_AUDITOR_GROUPS` refuses what
    `SEKISHO_ADMIN_GROUPS` does, naming itself (beside its unit tests in
    `src/config.rs`).
~~~~

**18. Step 4, reads and the walk**

Old:
~~~~
    everyone's records, with the actor kind, name and credential above and no
    actor ID.
  - `an_audit_key_opens_nothing_else`: **every** route of the router, read from
    its source, each method: 401, but for the audit's three. A route added
    later is in the test by itself.
~~~~
New:
~~~~
    everyone's records, with the actor kind, name and credential above and no
    actor ID. The same read with two keys of one name leaves two
    `audit.viewed`.
  - `an_audit_key_opens_nothing_else`: **every** route of `api/mod.rs`, by the
    same reader, each method, `get` included: 401, and the routes that let the
    key in are exactly the audit's three. A route added later is in the test
    by itself. One of the refusals is read back: `invalid_token`, anonymous,
    the key's ID; with an ID that doesn't exist, no credential.
  - `an_admin_lists_and_revokes_audit_keys`: newest first, each `state`, the
    maker's email, no secret; revoking again is 204, an ID that isn't there
    404; a field the route doesn't know is 400, a bad name 422.
~~~~

**19. Step 6**

Old:
~~~~
- [ ] **Step 6: e2e, in WSL2** (`crates/sekisho-e2e/tests/audit.rs`), the
  `audit` and `people` suites once each on a fresh stack.
~~~~
New:
~~~~
- [ ] **Step 6: The e2e tests** (`crates/sekisho-e2e/tests/audit.rs`), which
  run in Step 8.
~~~~

**20. Step 6, its last line**

Old:
~~~~
    audit export` holds another person's records.
  Then the workspace, fmt and clippy, once, on the reviewed code.
~~~~
New:
~~~~
    audit export` holds another person's records.
~~~~

**21. Step 7, "Who reads what" and what goes with it**

Old:
~~~~
  | `docs/audit.md`, "Who reads what" | Admins, auditors and audit keys read everything; `audit.viewed` for each |
~~~~
New:
~~~~
  | `docs/audit.md`, "Who reads what" | Admins, auditors and audit keys read everything; `audit.viewed` for each |
  | the same, the start of "Reading and exporting"; "Exports"; "What a record holds"; "Changes" | An audit key works there too, not only a session token. An export is also cut when an auditor stops being one, or the key ends. An audit key can be the actor, with a name and no ID, and the credential. Whom an `audit_key.…` record is about |
~~~~

**22. Step 7, "Audit keys"**

Old:
~~~~
how long it lasts; that it works nowhere else; that it outlives its maker
~~~~
New:
~~~~
how long it lasts; that it works nowhere else, and that a refusal on another API route names it (one at the gateway doesn't); that it outlives its maker
~~~~

**23. Step 7, "Into a SIEM"**

Old:
~~~~
| The loop with an audit key from a file or a variable: no `sekisho token`, no `/api/v1/me`, a 401 stops it with a message. Its `expires_at` belongs in a calendar:
~~~~
New:
~~~~
| The loop below, with an audit key. Its notes that change: one for `calls` runs in a directory of its own; a 401 and a 400 stop it, everything else is printed and tried again; a new key is put in the file before the old one is revoked. The key's `expires_at` belongs in a calendar:
~~~~

**24. Step 7, the tables**

Old:
~~~~
  | the same, the tables | The four events; the actor kind and the credential kind `audit_key`; "an admin" becomes
~~~~
New:
~~~~
  | the same, the tables | The four events; for OCSF, `audit_key.…` is Entity Management (3004), and a key as the actor has no `actor.user.uid`; "an admin" becomes
~~~~

**25. Step 7, the other pages, and the loop**

Old:
~~~~
  | `docs/people-and-sign-in.md` | "People": the mark; "You": `auditor`; "Groups": `SEKISHO_AUDITOR_GROUPS` and agents; "Offboarding": `audit_keys_made` |
  | `docs/api.md` | Who may call what: auditors, and audit keys on three routes; the new routes and fields |
  | `docs/running.md` | `SEKISHO_AUDITOR_GROUPS`; what migration 0031 holds up |
  | `docs/agents.md` | An agent and the auditor groups |
  | `docs/cli.md` | Who `sekisho audit export` exports everything for |
  | `README.md`, `docs/README.md` | The role and the keys where audit is described; what e2e now proves |
~~~~
New:
~~~~
  | `docs/people-and-sign-in.md` | "People": the mark, which an admin may remove from themselves, unlike the admin mark; "You": `auditor`; "Groups": `SEKISHO_AUDITOR_GROUPS` and agents; "Offboarding": `audit_keys_made` |
  | `docs/api.md` | Who may call what: auditors, and audit keys on three routes, so not every call needs a session token; the IDs that aren't UUIDs; the 401 and 403 rows; the new routes and fields |
  | `docs/running.md` | `SEKISHO_AUDITOR_GROUPS`; that the upgrade reads all of `audit_events` once, so it takes longer the more there is |
  | `docs/agents.md` | An agent and the auditor groups; who reads an agent's records |
  | `docs/cli.md` | Who `sekisho audit export` exports everything for |
  | `README.md`, `docs/README.md` | The role and the keys where audit is described; what e2e now proves |
  | Comments | Those that say only an admin's reads are recorded, or that only admins read everything |

  The loop for "Into a SIEM". The key reads everyone's records for months, so
  it is in no command's arguments, which others on the machine can see. A
  person's token is refused at the start, since it could answer with fewer
  records and no error. curl's own exit counts besides the status: a page cut
  short also says 200. Run it once by hand against the e2e stack, with a good
  key and then a revoked one.

  ```bash
  umask 077
  server=https://sekisho.example.com
  key_file=/etc/sekisho/audit-key
  next=$(cat cursor 2>/dev/null || echo "from=2026-12-27T00:00:00Z")
  while true; do
    key=$(cat "$key_file") || exit 1
    case $key in
      sekaudit_*) ;;
      *) echo "$key_file holds no audit key" >&2; exit 1 ;;
    esac
    # On curl's input: others on this machine can see its arguments.
    status=$(printf 'Authorization: Bearer %s\n' "$key" |
      curl -sS -m 300 -H @- -o page.json -w '%{http_code}' \
        "$server/api/v1/audit/events?order=recorded&limit=1000&$next") || status=000
    case $status in
      200) ;;
      401) echo "the audit key is revoked, expired or wrong" >&2; exit 1 ;;
      400) cat page.json >&2; exit 1 ;;
      *) echo "HTTP $status; trying again in a minute" >&2; sleep 60; continue ;;
    esac
    # Send them on here. Keep the cursor only once they are stored.
    jq -c '.records[]' page.json >> events.ndjson || exit 1
    cursor=$(jq -er .next_cursor page.json) || exit 1
    next="cursor=$cursor"
    echo "$next" > cursor.new && mv cursor.new cursor || exit 1
    [ "$(jq '.records | length' page.json)" -gt 0 ] || sleep 60
  done
  ```
~~~~

**26. Step 8**

Old:
~~~~
  the top); after their fixes, Step 6's runs on the final code. Ask, then
  commit this task's files as `feat(audit): an auditor role and audit keys
  (D382, D383)`.
~~~~
New:
~~~~
  the top). After their fixes, in WSL2 on the final code: the workspace, fmt
  and clippy, and the e2e suites `audit` and `people` (offboarding and the
  users API change) once each on a fresh stack. Ask, then commit this task's
  files as `feat(audit): an auditor role and audit keys (D382, D383)`.
~~~~

**27. Task 16, the trace route**

Old:
~~~~
  `calls/{request_id}`, found as the actor or `on_behalf_of` unless they are
  an admin. 404 otherwise, the same for an ID that doesn't exist and when
  traces are off. An admin's read writes `audit.viewed` like that route's.
  Test: a stranger's request and nobody's are the same 404, and the admin's
  read is recorded.
~~~~
New:
~~~~
  `calls/{request_id}`, found as the actor or `on_behalf_of` unless they are
  an admin or an auditor (D382). 404 otherwise, the same for an ID that
  doesn't exist and when traces are off. The route is in the `me` router,
  behind `require_user`, not in `audits`: an audit key reads Task 13's three
  routes only and gets 401 (D383). An admin's or an auditor's read writes
  `audit.viewed` like that route's. Test: a stranger's request and nobody's
  are the same 404; an admin's and an auditor's reads are recorded; an audit
  key gets 401.
~~~~

### Release 1 design: `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`

**28. Section 9.11**

Old:
~~~~
  as an admin's reads are; a key is an actor of its own kind, `audit_key`.
~~~~
New:
~~~~
  as an admin's reads are; a key is an actor of its own kind, `audit_key`.
  Tried on any other API route, a key is refused and the refusal names it, so
  that a leaked one can be found and revoked. An auditor may read a request's
  trace (D349), as an admin may; an audit key may not.
~~~~

**29. Section 9.12**

Old:
~~~~
    them (D375, D377). An auditor sees everyone's here, with export, and no
    admin page (D382).
~~~~
New:
~~~~
    them (D375, D377). An auditor sees everyone's here, with export and a
    request's trace, and no admin page (D382).
~~~~

**30. Section 14, our calls**

Old:
~~~~
  group in `SEKISHO_AUDITOR_GROUPS` (D382), and keys of 90 days, 365 at
  most, in a table of their own, which outlive the admin who made them
  (D383); alert
~~~~
New:
~~~~
  group in `SEKISHO_AUDITOR_GROUPS`, a request's trace readable too (D382),
  and keys of 90 days, 365 at most, in a table of their own, which outlive
  the admin who made them and are named when refused on another API route
  (D383); alert
~~~~

### Design file: `.private/superpowers/specs/2026-12-27-auditor-role-and-audit-keys-design.md`

**31. What the permission covers**

Old:
~~~~
| `GET /api/v1/audit/events`, `/audit/calls`, `/audit/calls/{request_id}`, exports included | everyone's records | everyone's records |
~~~~
New:
~~~~
| `GET /api/v1/audit/events`, `/audit/calls`, `/audit/calls/{request_id}`, exports included | everyone's records | everyone's records |
| `GET /api/v1/audit/calls/{request_id}/trace`, once plan 6's Task 16 adds it (added after the approval, our call: who may read a request's record may read its trace) | everyone's | no |
~~~~

**32. Anywhere else**

Old:
~~~~
- **Anywhere but the three audit routes** it is refused with 401, recorded as
  `auth.refused`.
~~~~
New:
~~~~
- **Anywhere but the three audit routes** it is refused with 401, recorded as
  `auth.refused`. On the API that record has the key's ID, so that a leaked key
  that is tried out can be found and revoked; the gateway doesn't know these
  keys and names none.
~~~~
