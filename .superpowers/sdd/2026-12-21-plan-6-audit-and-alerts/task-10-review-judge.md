# Plan 6, Task 10: the judge's verdict

Judged: the working tree on base `304490f` (tree `253fed2b`), read only. No
test suite, e2e run, container or SQL was used: each verdict comes from the
code, its callers and the base version. One size was computed (J5). Paths are
under `crates/` unless they start with `docs/`.

**Upheld: 0 Critical, 1 Important, 9 Minor. Rejected or not counted: 13.**
None of the fixes needs a decision of the owner's.

## Upheld

### J1. Important, new: a `PUT` of the same Git mode settings no longer applies the commit again when the repository is read without a token

From: plan review 1.
`sekisho-store/src/catalog/sources.rs:243` (`update_in`'s early return), reached
from `sekisho-store/src/catalog/git_mode.rs` (`enable_git_mode`, its
`Some(current)` arm).

What I tried in order to disprove it:

- Something else moves `updated_at`: no. With equal fields, no token given and
  none stored, `changed` is false and nothing is written. `enable_git_mode`
  then writes only the `git_mode` row.
- The sync looks at something else: no. `read_source`
  (`sekisho-server/src/catalog/sync.rs`) answers `Unchanged` for a source that
  isn't `catalog` or `plugins` when the commit is the same, the last sync was
  `ok` or `unchanged` and `last.finished_at >= source.updated_at`.
- The base did the same: no. There `update_source` always ran its `update`,
  with `updated_at = now()`.
- The input can't occur: it can. `token` is optional (`GitModePut`, the
  `docs/environments-and-keys.md` table), and e2e's `git_mode_round_trip` turns
  Git mode on without one.
- The brief allows it: it says the opposite. "The same commit applied again,
  after a `PUT` of the settings, is recorded again".

**Failing case.** Git mode without a `token`. A file is refused because its
model doesn't exist. The admin adds the model and sends the same `PUT`. On the
base the file is applied. Now `git_mode.updated` is recorded, the sync is
`unchanged`, and the environment stays as it was until another commit. The
same happens when only `github_token`, `github_api_url` or the admin differs.
A second effect of the same cause: a sync already running during such a `PUT`
used to be discarded as stale (`settings_at`, `syncs.rs`) and is now kept.

**The fix must:** make every successful `enable_git_mode` move its source's
`updated_at`, in the same transaction, under the source lock it already holds,
and answer the source as it then is. `update_source` must go on writing
nothing for a patch that changes nothing (the brief's rule for sources). The
lock order (actor, source, `git_mode`) doesn't change.

**Test:** in `sekisho-server/tests/git_mode.rs`, Git mode with no `token` (the
testkit's Git server asks for none): commit a file naming an unknown model, see
it refused, create the model, send the same `PUT`, and see the environment
appear and a second `git_mode.applied` with the same commit before and after.
`git_modes_life_is_recorded` can't catch this: it calls `record_sync` itself.

### J2. Minor, new: `provider.updated` can say the provider still has its old kind of credential

From: plan review 2; also the report's deviation "keeps the old credential
kind", which is rejected.
`sekisho-store/src/providers.rs:893-897`.

The brief excludes the credential from what *causes* the row, not from the
state's truth: `ProviderRecord` has the kind, and the table asks for "before
and after". No guard makes the two changes exclusive.

**Failing case.** One `PATCH` changes a Bedrock provider's region and its key to
the cloud identity. `provider.updated`'s `after` says `credential: "key"`, a
state the provider was never in.

It stays Minor because `provider.key_replaced`, in the same transaction, always
has both kinds.

**The fix must:** record the saved row as it is. Which rows are written, and
when, doesn't change.

**Test:** that `PATCH`; `provider.updated.after` has the new region and
`cloud_identity`, and `provider.key_replaced` is there too. Today's tests only
change both at once with the same kind (`a_providers_life_is_recorded`).

### J3. Minor, new: setting an agent's credential can record a `before` that was already deleted

From: correctness review 1, lowered from Important.
`sekisho-store/src/mcp/agents.rs:296-306` (set) and `:333-360` (delete).

Confirmed: `set_agent_credential` locks the entry and reads the header with a
plain `select`; `delete_agent_credential` takes no entry lock, and deleting a
child row takes none on its parent. So a delete that is open, or that commits
between the two statements, leaves `agent_credential.set` with
`before.header = X-Old`, after `agent_credential.deleted` already said that
`X-Old` was gone. It breaks the brief's rule that `before` is read under the
lock the change is made under. `delete_admin_oauth_client` and
`delete_registry_credential`, the two like it, both take the lock.

Lowered because of its real effect: two admins must change the same agent's
header within one transaction's time, the credential ends up right, only the
name of the earlier header is wrong, and the row just before it shows the
deletion. Fix it all the same: it is one statement.

**The fix must:** have `delete_agent_credential` take the entry lock
(`for no key update`) before its `delete … returning`. That is the order the
set takes (entry, then credential), so no new deadlock. It also makes
`catalog_source.deleted`'s count of agent credentials exact, since
`delete_source` holds the entries. `NotFound` for a missing credential stays.

**Test:** hold the entry's lock in the test, start the deletion and wait until
it waits on a lock (today it doesn't, and `waits` fails), change the header in
the held transaction, commit: `agent_credential.deleted` has the new header.

### J4. Minor, new: no test sees an environment's scopes, or two of its defaults, in a record

From: tests and docs review 1, lowered from Important.
`sekisho-store/tests/admin_changes.rs:1896` (`huge`) and the environment tests
from 1741.

Confirmed: every spec there has `scopes: None`, and `default_anthropic` and
`default_gemini` are null wherever they are read. Taking the `scopes` line out
of `EnvironmentChange::of` (`sekisho-store/src/audit/change.rs:582`) would leave
a save that only widens a server's scopes with no record, and every test would
pass. `the_largest_environment_fits_a_record` leaves the same fields empty.

Lowered because the code is right: I compared `EnvironmentSpec` with the fields
of `EnvironmentChange::of` one by one and none is missing, and the state still
fits with these fields full (J5). The required tests do fail for what the
brief names, so none is a test that can't fail.

**The fix must:** add a save that changes only a server's scopes, with
`changed`, `before` and `after` checked, and the same for the two defaults; and
fill scopes and all three defaults in `huge`. The two defaults need models that
every API of their format reaches (`reaches_format`), and the scopes must be
ones the server's applied revision takes.

**Test:** these are the tests. Each must fail when its field is taken out of
`EnvironmentChange::of`.

### J5. Minor, new: an environment's state can pass 16,384 bytes

From: correctness review 3; the tests review says the same in its finding 1.
`sekisho-store/src/audit/change.rs:441` ("together they always fit one"),
`:491-492`.

Computed again with every list, model name and text at its limit: 15,885 bytes
with an ASCII email, 16,139 with a 2-byte one, **16,647** with 200 control
characters in both texts and an email of 254 four-byte characters. The state is
then only `{"dropped": true, …}`. Nothing refuses control characters in
`description` or `notice`. So the brief's "a state always fits the guard" and
the comment aren't strictly true, though no real environment looks like that.
The record itself, with `changed` in its `details`, is still written.

**The fix must:** keep the whole within the limit whatever the texts hold, for
instance by leaving control characters out of the two texts, as `listed_within`
does (the worst case is then about 15.9 KB). Whether something changed must
still be decided on the whole text, never on the cleaned one.

**Test:** `the_largest_environment_fits_a_record` with both texts of control
characters, J4's fields full and an owner whose email is 254 four-byte
characters.

### J6. Minor, new: `environment.deleted` can name a budget that someone else deleted

From: correctness review 2.
`sekisho-store/src/budgets.rs:153` (`budgets_of_environment`), called in
`delete_environment` (`sekisho-store/src/environments.rs`).

Confirmed: the locks on the environment and its keys stop new budgets, but
`delete_budget` locks only the budget's row. Its deletion, not yet committed, is
invisible to the plain `select`; the cascade then waits for it and finds
nothing. The budget is in its own `budget.deleted` and in the environment's
list of what went with it.

**The fix must:** lock the budgets as they are read (`for update of b`, as
`delete_budget` does with the same query). The order becomes environment, keys,
budgets; `delete_budget` takes only the last and `create_budget` takes them in
that order, and the cascade locks the same rows today, so no new deadlock.

**Test:** delete the budget in an open transaction, start
`delete_environment`, wait for the lock, commit: `environment.deleted` doesn't
list it.

### J7. Minor, new wording: the docs send an admin to the wrong place for an apply's refusals

From: tests and docs review 6.
`docs/audit.md:239` and `:546-549`.

Confirmed: `apply_in` (`sekisho-store/src/catalog/syncs.rs`) puts the entries it
refuses in `Applied` only. The sync's report is stored before that and never
changed after. The key-limit refusals the docs speak of are made only there, so
"or the sync's report" is false: the reason is only in the answer to the apply.
The other way round, a sync that refuses three invalid files is recorded with
`"refused": 0`, and nothing says that those are only in the report. (The base
text also said "the sync's report says so", so the mistake is older; the
sentence is new.)

**The fix must:** drop "or the sync's report", and say in the two rows that
`refused` counts what the apply refused, while what a sync refused is in its
report. No code change: the brief asks for exactly these counts.

**Test:** none; J10's test proves the first half.

### J8. Minor, new: the docs don't say that offboarding's new owners have no record of their own

From: tests and docs review 4.
`docs/audit.md:233` and `:240`, against
`sekisho-store/src/offboarding.rs:230-255`.

Confirmed: offboarding updates the owners of environments and entries itself
and writes `user.offboarded`, whose `after` lists them. The code is as the brief
wants; the two rows ("or gets a new owner", "A catalog entry gets a new owner")
read as if they covered it.

**The fix must:** say in those rows that a handover by offboarding is in
`user.offboarded` alone. **Test:** none.

### J9. Minor, new: the list of records with neither `before` nor `after` is incomplete

From: tests and docs review 5.
`docs/audit.md`, "Before and after", "Some records have neither".

Confirmed: `catalog.entry_quarantined`, `catalog.entry_quarantine_lifted`
(`quarantine_event`, `sekisho-store/src/catalog/entries.rs:54`) and
`catalog_source.synced` (`record_synced`, `syncs.rs`) are plain events with
`details` only. The sentence reads as the full list.

**The fix must:** name quarantines and syncs there. **Test:** none.

### J10. Minor, new: two counts are only checked at zero

From: tests and docs review 2.
`sekisho-store/tests/admin_changes.rs:2506` (`tool_grants`), `:2587`, `:2690`
(`refused`, `refused_entries`).

Confirmed: no test reads `catalog_source.deleted` with a tool grant, or
`catalog_source.applied` with a refusal. A constant 0, or a refused list left
out, passes. The code is right (the count and the list are both filled).

**The fix must:** delete a source that an agent has a tool grant from, and apply
a sync whose entry the apply itself refuses (another source took its name after
the sync, or the version would pass an environment's instruction limit or a
key's limits). Both compare the whole `details`.

## Rejected or not counted

1. **`no_secret_reaches_an_admin_record` doesn't look for ciphertexts** (tests
   and docs review 3): rejected. The brief asks for the secret, its hash and
   its length. The states are built from `Source`, `Provider`, `GitModeRow` and
   the like, none of which carries a sealed value, so the reviewer's
   `SourceRecord` can't gain one without a new field in `Source` first. And a
   sealed `Vec<u8>` would be written as an array of numbers, which the
   suggested check (hex and base64) wouldn't find.
2. **MCP settings that can't be read can no longer be replaced** (correctness,
   not counted): rejected as a finding. True, and new, but no release has
   written another shape (`McpSettings` has had one since it was added), so it
   takes an edit by hand. Refusing what can't be read is the plan's
   fail-closed rule, and `before` couldn't be told.
3. **A save that binds an entry while its source is deleted answers 500**
   (correctness, not counted): true but older. The base's `delete_source` also
   checks "in use" before it touches the entries.
4. **A credential or client set while its source is deleted answers 500**: true
   but older; the foreign key refused it on the base too.
5. **Saves and source deletions lock entries in different orders**: older. The
   new `select … for update` in `delete_source` takes, earlier, locks that its
   own `update` and `delete` already took.
6. **Quarantining, or recording a sync, against offboarding the same person can
   deadlock**: older. Both foreign keys and offboarding's locks are on the base.
   PostgreSQL ends one of the two and nothing is half saved.
7. **`environment.deleted` also has `revoked_keys`** (plan review): harmless,
   documented, true.
8. **The backfill's marker is in `backfill.rs`; `budgets.rs` and `users.rs`
   changed** (plan review): harmless; the brief's own requirements need both.
9. **`provider.created` has no `secret_replaced`** (plan review): rejected. The
   table doesn't ask for it, nothing is replaced, and the state says which kind
   of credential was given. The docs promise nothing there.
10. **The deviations the plan review accepted:** I agree with each. I checked in
    the code: URLs without user info, query or fragment; `owner_email`; "first"
    as no earlier `ok` sync; `github_api_url: null` for a source without its
    row; an unchanged save skipping the key-limit check and the pruning (the
    stored spec is equal, so neither could differ because of it); the race
    check before validation errors; no announcement for an MCP client that
    isn't there. The one it rejected is J2.
11. **"Unchanged saves no longer touch `updated_at`; in each case nothing had
    changed"** (correctness, "Behaviour beyond the audit"): right for
    environments, sources, providers and settings, but it misses Git mode's
    source, whose `updated_at` decides whether a commit is read again (J1).
12. **`obot_urls_become_catalog_sources` could see a background sync's record**
    (tests and docs review, not a finding): agreed, not a finding.
13. **The Git mode note at the end of the tests and docs review:** merged with
    J1.

## Beyond the three reviews

I read the save's retry, `record_sync`, `apply_in`, `delete_source`, the
backfill, the settings' lock, the MCP client changes and the issuer check while
judging. I found no serious problem that all three missed.

## Re-review of fix round 1

Diff: `task-10-fix1-review-package.diff`, tree 253fed2b..22daa2d0. Read only: I
ran no tests and no SQL. "Fails without the fix" is from reading the code and
the test; the builder's RED and mutation runs agree with it but weren't
repeated.

**Verdict: approved.** J1 to J10 are fixed. One new Minor (N1), which needn't
hold up the commit.

| Finding | Fixed | Would its test fail without the fix |
|---|---|---|
| J1 | Yes. When `update_in` changed nothing, `enable_git_mode` moves `updated_at` in the same transaction, under the source lock it already holds, and rereads the source, so the answer and `after` are the saved row. `update_in` and `update_source` still write nothing for an unchanged patch. A sync that is running meanwhile is stored as stale, as for any other change of settings | Yes. The first `PUT` without a token clears the one there was; the second truly changes nothing, so without the fix `read_source` answers `Unchanged` and `late` never appears |
| J2 | Yes. `after` is the saved row. `provider.updated` is still written only when something other than the credential changed | Yes: `after.credential` would be `key` |
| J3 | Yes. The entry is locked as `set_agent_credential` locks it, then the row is deleted; no credential or no entry is still NotFound | Yes: the deletion wouldn't wait, and `waits` asserts that it does |
| J4 | Yes | Yes. In each case only that field differs, so without its line there is no record at all; the largest environment's `changed` list would differ too |
| J5 | Yes, see below | Yes: 200 characters of six bytes, twice, pass the limit |
| J6 | Yes. `for update of b` locks only the budgets | Yes: the uncommitted deletion would be invisible, and the budget listed |
| J7 | Yes. An apply keeps an old version only when an admin applies, so "only in the answer to the apply" is true. Leaving the count out of the `synced` row is right: that record has none | Docs |
| J8 | Yes, both rows | Docs |
| J9 | Yes | Docs |
| J10 | Yes. Both compare the whole `details`, with a count of 1 and, for the apply, the path | Yes |

**Lock order.** Unchanged. J1 writes a row it already holds. J3 takes the entry
before the credential, as the replacement and a source's deletion do. J6 takes
budgets after the environment and its keys; the cascade of the environment's
deletion took them in that order before, and `delete_budget` locks nothing else
that `delete_environment` holds.

**Size guard.** It holds. I recomputed the largest state from the limits: every
list at its cap, the longest names, both texts 200 four-byte characters.
With an owner's email of 254 four-byte characters it is 15,730 bytes, and with
254 control characters (an identity provider's email isn't checked for them)
16,238. The six "… and n more" notes add at most about 22 bytes each, so the
worst is about 16,370 of 16,384. That is tight: another field, or a higher cap,
needs the sum done again. The test covers the four-byte email, not the one with
control characters.

**Control characters as spaces.** A sound choice, line breaks included. The
record says what the text was, not how it was laid out; the lists drop control
characters already; and a one-line text is safer where records are printed or
exported. Each character is replaced one for one before the cut, so the 200
characters are the same ones.

A change that differs only in such characters is still recorded:
`environment.updated` with `changed: ["description"]` (or `notice`), and a
`before` and `after` that look alike. That is right: something was saved, and
`changed` is decided on the whole texts. An unchanged save still writes nothing.
What is missing is the sentence that explains it (N1).

### Still open

None.

### New

- **N1, Minor.** `crates/sekisho-store/src/audit/change.rs` (`env_text`'s
  comment) and `docs/audit.md` ("Long lists"). The comment gives as the reason
  that a control character "escaped, … would take six bytes". That isn't so for
  a line break or a tab, which take two, and they are the ones people use; the
  reason for them is that the text stays on one line. And the docs explain a
  `before` and `after` that look alike only by the cut, not by this replacement.
  Fix: "some would take six bytes, and the text stays on one line", and "so they
  name a change that the cut or the spaces hide in `before` and `after`".

### Elsewhere

None. Noted, not counted: `budgets_of_environment`'s comment speaks of a budget
"being changed", and nothing changes one today, only makes or deletes it.
