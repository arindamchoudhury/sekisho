# Review: deleting a connector Dex no longer has

Independent review of the uncommitted fix on `ca2078e`, 2026-12-25. By
reading only: no tests were run by the reviewer.

**Verdict: Approved.** 0 Critical, 0 Important, 5 Minor.

## What was checked

**Can it end access wrongly?** No case found that is worse than the gap.

- Dex can't be asked, or doesn't answer the list: 503 before anything else
  (`as_it_is`), nobody changed. Tested.
- Empty or partial list. `ListConnectors` answers all or an error, so a wiped
  or memory-only Dex is the only way to a short one. The connector is then
  really gone, and the admin named it in a DELETE.
- Connectors `connectors()` filters out: the filter and the route use the same
  `ConnectorId::parse`, so an ID the list hides is refused with 404 before
  Dex is asked. `local` too.
- Connectors set in Dex's own config file: they should be listed, and Dex
  refuses to delete them, which is `Invalid`, 422, nobody changed. (From
  knowledge of Dex; there is no Dex clone here to read it in.)
- A mistyped ID: people are matched by the exact `dex_connector`, so it ends
  nobody's access unless it is the ID of another connector that is gone. A
  mistyped ID of a live connector was always worse, and is unchanged.
- Another admin putting the same connector back between the list and
  `connector_deleted`: someone who signs in through the new one within those
  milliseconds has to sign in again. The ordinary deletion has the same window.
- `dex_connector` going stale: Dex's subject holds the connector, so a person
  doesn't move between connectors.

**Does it cover the gap?** Yes: the lost answer (503, then list says gone),
the database failing after Dex (500), a replica killed between the two, a
connector deleted straight at Dex, and `Ok(false)` from the delete itself. A
sign-in that was in flight and cleared the refusal after the deletion can now
be repaired by asking again. The own-connector 409 leaves a way out: another
admin, or a local admin made with `sekisho admin-link`.

**Return value, 404 or 204.** Read under `for update`, so two deletions at
once can't both count a person: one gets 204, the other (0, 0). People already
refused don't count, but a session of theirs does. Agents have no
`dex_connector` (a table check). People with keys and no session count.

**Records.** One `connector.deleted` per answer of 204, none for 404. After
"Dex deleted it, then the database failed" there are two rows, `success` and
then `already_gone`; both are true. If one admin's request ends the people
while another's is between Dex and the store, both get 204 and a row: also
true.

**Locks and the task.** Order unchanged (people by ID, sessions, Dex tokens,
connections). `already_gone` runs inside `on_task`, so hanging up can't stop it.

**Tests.** The two that matter fail without the fix (404 for 204).
`local_sign_in_cannot_be_deleted_as_a_connector` passes with or without it, and
is a guard only.

## Minor

1. **The `already_gone` record isn't saved with its change**
   (`crates/sekisho-server/src/api/connectors.rs:283`). Connectors
   use the writer because Dex has no transaction to join (D378), but this
   change is only in Sekisho's database, where D376 says the record commits
   with it. Scenario: the commit succeeds and its answer is lost, or the
   queue is full, and a person had keys but no session. Their keys are now
   invalid, no record says so, and a retry answers 404 and writes nothing. Fix:
   write `connector.deleted` inside `connector_deleted`'s transaction when the
   caller says the connector was already gone, or say in `docs/audit.md` that
   this one can be lost.

2. **`people` isn't quite "how many lost access"**
   (`crates/sekisho-store/src/sessions.rs:104` and `:596`;
   `docs/audit.md:205-207`). A disabled or offboarded person who wasn't
   refused counts, though they had no access: a connector whose people are all
   offboarded answers 204 with `people: 3`. The other way round, someone
   refused whose code was redeemed just after has a session, so the record says
   `people: 0` while a session ended. Marking the disabled is right (enabling
   them would bring their keys back), so keep the 204 and fix the words:
   "how many people were newly marked as refused, disabled ones included".
   Adding `sessions` to the details would cover the second case.

3. **"A 404 means ... nobody left with access through it" is too strong**
   (`docs/people-and-sign-in.md:268`). An ID Sekisho
   wouldn't make also gets 404: `local`, or a connector called `GitHub` in
   Dex's own config file, whose people keep their access. Fix: "For an ID of
   the form above, a 404 means ...".

4. **The case that hurt most has no test**
   (`crates/sekisho-server/tests/people.rs:985`,
   `deleting_a_connector_dex_no_longer_has_ends_its_peoples_access`). Everyone
   in the tests has a session, so a version that answered 404 whenever no
   session ended would pass, yet the lasting harm was keys: a session's refresh
   should already fail without the connector (Dex answers 500). Add a person with a key and no session:
   expect 204, `people: 1`, the key invalid. The `Ok(false)` branch of `delete`
   (gone between the list and the delete) is untested too.

5. **The design doesn't say it** (`.private/superpowers/specs/`, 9.1 "Deleting
   a connector treats...", and D378). Project rule 5 wants a changed behaviour
   in the design with the change. Add to D378 that a deletion of a connector
   Dex no longer has still ends its people's access, answers 204, and is
   recorded with `already_gone`, `people` and no states.

## Older than this fix, not counted

- A code issued before the deletion can still be redeemed after it (60 s): for
  the CLI, `still_allowed` doesn't look at `idp_refused_at`. The session lives
  at most until its first refresh (1 hour), and its keys stay invalid.
- If nobody retries after a 5xx, nothing says that access is still open except
  the 503's `unknown` record. The daily check can't see it with Dex v2.46.1.
