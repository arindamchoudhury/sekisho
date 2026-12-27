# Task 13b: review of its text, correctness

Read against the working tree on `268885d`. Nothing was run: what is said of
PostgreSQL, axum and the tests comes from reading, not from a test.

## Findings

### 1. Minor: the test for "every partition" never meets a partition that existed before the migration

**The task's words (Step 2):** "`an_audit_key_can_be_an_actor_in_every_partition`:
a record with the new kinds goes into this month's partition and into one made
after the migration."

**Evidence.** `Store::migrate` (`crates/sekisho-store/src/lib.rs:178-198`) runs
every embedded migration first and only then `ensure_partitions(now)`. In a
fresh test database this month's partition is therefore also made after 0031,
from a parent that already has the new CHECKs. Both halves of the test check
the same case. The one that matters on an upgrade, a partition made under 0026
with the old CHECK, isn't tested. The migration itself is right as described
(an `ALTER TABLE` on the parent reaches the partitions), so this is a blind
test, not a fault: hence Minor.

There is a pattern for it: `tests/people.rs:347-370`,
`tests/providers_models.rs:2072` and `tests/sign_in_state.rs:388` run the
migrations up to a version, put rows in, then run the rest.

**Replacement:** "`an_audit_key_can_be_an_actor_in_every_partition`: in a
database migrated only through 0030 (as `tests/people.rs`,
`migrated_owners_become_users`, does), with a partition made and a record in
it, 0031 runs; then a record with the new kinds goes into that partition and
into one made afterwards, and an unknown kind is still refused in both."

### 2. Minor: the Files list lacks two test files that the new signatures break

**The task's words:** the "Test:" line of **Files**, with "`Settings.auditor_groups`"
and "`update_user(&self, id, change: UserChange, …)` // replaces its two
`Option<bool>`".

**Evidence.**
- `crates/sekisho-cli/tests/common/mod.rs:61-83` builds `Settings { … }` field
  by field, `admin_groups` included, with no `..`. A new field breaks every CLI
  test's build.
- `crates/sekisho-store/tests/admin_changes.rs:486`, `:500` and `:4077` call
  `update_user(&id, Some(…), Some(…), …)`. The new signature breaks them, and
  Step 2's own gate, `cargo test -p sekisho-store`, with them.

The Global Constraints (lines 206-207) commit "with the task's **Files** and
**Docs** paths only (`git commit -- <paths>`)". Followed to the letter, that
leaves `main` with tests that don't compile. The other callers are listed
already: `api/users.rs`, `config.rs`, `sekisho-server/tests/common/mod.rs`.

**Replacement:** "Test: `crates/sekisho-store/tests/{audit_keys,people,offboarding,admin_changes}.rs`,
`crates/sekisho-cli/tests/common/mod.rs` (its `Settings`), …"

### 3. Minor: what migration 0031 holds up is described wrongly, and the docs are told to repeat it

**The task's words:** "PostgreSQL carries both to every partition and reads the
table once to check them, holding up writers for that long; `docs/running.md`
says so where it describes `sekisho migrate`."

**Evidence.**
- "Once" is true only if both `DROP CONSTRAINT`s and both `ADD CONSTRAINT`s are
  in one `ALTER TABLE audit_events`. Two statements read every partition twice.
  The text doesn't ask for one statement.
- `ALTER TABLE … ADD CONSTRAINT … CHECK` takes ACCESS EXCLUSIVE, so readers
  wait too, not only writers. sqlx runs the file in one transaction, so an
  earlier `ALTER TABLE users` would keep `users` locked through that read, and
  every API request reads `users` (`auth.rs:252`).
- `docs/running.md:14` already says: "Stop every old replica before `sekisho
  migrate`; this release can't be upgraded by a rolling update". When that is
  followed there are no writers to hold up. A sentence about waiting writers
  beside it suggests that `serve` may keep running.

**Replacement:** "One `ALTER TABLE audit_events` drops and adds both, so
PostgreSQL reads each partition once. It locks the table, for readers too,
until the migration ends, so it comes first in the file and `users` last. The
replicas are stopped during `migrate` anyway; `docs/running.md` adds only that
this upgrade takes longer the more audit records there are." In Step 7's row
for `docs/running.md`: "that migration 0031 reads all of `audit_events`".

### 4. Minor: what is recorded of an audit key used anywhere else isn't said

**The task's words:** "`a_refused_audit_key_is_recorded`: an unknown ID, a wrong
secret, revoked and expired: the status, the reason, the actor and the
credential above" and "`an_audit_key_opens_nothing_else` … 401".

**Evidence.** "Above" covers only the three audit routes. The design says
"Anywhere but the three audit routes it is refused with 401, recorded as
`auth.refused`", with no reason or credential. As the code stands, `caller()`
ends at `bad_token("invalid_token", token)` (`auth.rs:228-234`), whose
credential comes from `parse_token` (`auth.rs:121-123`), which reads only
`sek_` keys. So a live, leaked audit key that is tried on `/api/v1/users`
leaves a record that doesn't name it, while an environment key in the same
place is named. The answer's text is off as well: "not a session token;
environment keys work only on the gateway…". One implementer leaves this,
another adds a lookup; both pass the tests.

**Replacement (to keep the code as it is):** "On any other API route an audit
key is `caller()`'s business: 401, `auth.refused` with `invalid_token`, actor
anonymous, no credential. On the gateway it is `malformed_credential`, no
credential either. `docs/audit.md` says that only refusals on the audit's
routes name the key." **Or (to name it):** "`bad_token` also reads
`parse_audit_token` and records the ID if `find_audit_key` has it." The first
is less work; the second shows an admin which key leaked. Either should be
written down, and `an_audit_key_opens_nothing_else` should check the reason.

## Considered and dropped

- **The router's reader needs `get` and the router's name.**
  `changing_routes` (`tests/audit_coverage.rs:9,37`) returns neither, so Steps 3
  and 4 need it extended, not only moved. The tests' wording already requires
  that, so nobody builds something else.
- **Offboarding someone twice.** `user.offboarded` is written only if something
  changed (`offboarding.rs:291`), so a second offboarding can list
  `audit_keys_made` and record nothing. That is the existing rule, and the
  first record has the count.
- **The 422 for an agent's `auditor` mark** is the store's. Over the API,
  `users::patch` answers 404 for an agent before that (`api/users.rs:121`). The
  task places the test on `update_user`, which is right.
- **An export of under 1,000 records is never checked again**
  (`audit_export.rs:243-252`). "Before each page of 1,000" says that.

## Checked and found right

**"Found in the code":** all six points. The audit's routes are in `me` behind
`require_user`; the extractor at `api/mod.rs:407` answers 500 without a
`Caller`; the uses of `caller.admin` in `api/audit.rs` and `still_stands` are
the four named; the hooks refuse `sekaudit_…` as `Malformed`, 401;
`audit_coverage.rs` pins `merged` in order; session tokens are checked for
issuer and audience, so delegated and MCP tokens fail on the API.

**PostgreSQL**
- The names `audit_events_actor_kind_check` and
  `audit_events_credential_kind_check` are the ones 0026's inline CHECKs get.
  Only `audit_events` needs them. 0031 is free.
- `partitions.rs` makes a partition with `LIKE … INCLUDING ALL` and attaches
  it. The copied CHECK keeps its name and becomes inherited, so dropping and
  adding on the parent reaches the partitions there are, and later ones copy
  the new CHECKs. `ALTER TABLE` doesn't fire the append-only triggers.
- `users_agent_is_no_person` (0022) can be made again with `NOT auditor`.
  Users are never deleted, so the `created_by` reference blocks nothing.
- `FOR SHARE` on the maker conflicts with offboarding's `FOR UPDATE` and
  `change_user`'s `FOR NO KEY UPDATE`. Under READ COMMITTED the one that waited
  reads the new row and sees `disabled`; the other way round, offboarding's
  later statement sees the committed key. The foreign key's own lock adds no
  conflict, and creation locks one user only, so there is no cycle.

**Requests**
- `sek_` isn't a prefix of `sekaudit_`, so neither parser takes the other's
  key, and `parse_token`'s cases fit the new parser.
- An audit key opens nothing else: `require_user`, `require_admin` and
  `require_person_or_key` end in `caller()`'s 401; `require_gateway` compares a
  fixed token. No route in `api/mod.rs` is without a check, so "every route
  401" holds. Outside that file, no `sekisho-auth` route reads a bearer; the
  token exchange takes only a live session token; the services listener takes
  only the gateway's own secret or a signed subject token.
- The expected 403, 403, 401, 401 on `/audit-keys` are right, and so is an
  auditor's 403 on every admin route: the check runs before any body or path
  is read.
- The collapsing key holds the credential's ID, so two keys of one name stay
  apart. Model, MCP and A2A refusals are separate rows.
- A cursor is bound to the filter and not to who asks, so key B can go on from
  key A's. Without an actor ID, a key's reads are always recorded, and the
  `credential` filter finds them.
- `still_stands` for a key must read the key again, as the text says ("must
  still be active", "found in the database at every request").
- Nothing in the server logs request headers; `Debug` of the new types is
  covered.

**Types and limits:** `ActorKind` and `CredentialKind` are matched in full only
in their `as_str`. `update_user` has one caller outside tests. A `PersonRecord`
with `auditor` fits 16,384 bytes. The scanner pattern fits the token.

**Decisions:** no contradiction with D382, D383, the design file or sections
9.1, 9.5, 9.11, 9.12 and 14 of the release 1 design.

## Counts

Critical 0, Important 0, Minor 4.
