# Review: tests and documentation (issue #73, D396)

Read-only review. No test, build or Docker command was run; everything here comes from reading the code.
No Critical finding. 2 Important, 12 Minor.

## Important

### I1. The CLI says it "shows the definition", but shows only the first 500 characters of the description
`crates/sekisho-server/src/main.rs:501-505` (help), the prompt `Approve this definition?` in the same file, `docs/running.md:114-115`.

`grants_approve` shows `rows(...)`: agent, entry, tool, state, people, `description` (cut at `MAX_DESCRIPTION`, 500) and the digest.
The API doesn't return the title, schemas, annotations, icons or `_meta`.

Failure: a server changes only `title` or `outputSchema` (the case in issue #73). The owner runs `grants approve`, sees the same row as
last time plus "changed since", is asked "Approve this definition?", and says yes, believing they were shown the change.
`docs/agents.md:115-118` says this honestly; the help, the prompt and the upgrade note, which are what the owner reads at that moment, don't.

Fix (words only): help "Shows what the server says the tool does, and the digest of its whole definition, and asks"; add to the prompt text or
help that the title, schemas and other fields are not shown; say the same in running.md. Showing the other fields would be a larger, separate change.

### I2. No test protects the clause that keeps an already-stale grant stale through the upgrade
`crates/sekisho-store/src/tool_grants.rs`, the carry-over update: `and g.approved_digest = u.b`.

Delete that clause and every test I read still passes. In `an_unchanged_tool_keeps_its_grant_through_the_upgrade` the tool and the approval hold
the same old digest; in `a_tool_that_changed_during_the_upgrade_loses_its_grant` the tool is not carried at all.

Failure if it regresses: approved at v1, tool changed to v2 before the upgrade (grant stale), then the first probe after the upgrade sees v2
unchanged, carries the tool, and moves the v1 approval to v2's new digest. The agent reaches a definition nobody approved.
The code is right today.

Fix: a test that sets `mcp_tools.digest` to the old digest of the current definition and `approved_digest` to another value, probes, and asserts
that the grant is still stale, nothing is reached and no `tool_grant.carried_over` is written.

## Minor

**M1. The upgrade note links to the wrong section.** `docs/running.md:110` links `tool_grant.carried_over` to `audit.md#what-is-recorded`.
The anchor exists, but that table (line 24) lists refusals and sign-ins. The event is in the table under `## Changes` (line 151, row 181).
Fix: `audit.md#changes`.

**M2. "The longer digest" is wrong.** `docs/audit.md:181`. Both digests are SHA-256, 64 hex digits; an operator comparing the two sees equal
lengths. Fix: "the digest of the whole definition". The row could also name the field, `definition_sha256`.

**M3. The `grants pending` help is out of date.** `crates/sekisho-server/src/main.rs:495` says "The requests waiting for you"; it now also lists
stale approvals. The same old wording is in code comments: `crates/sekisho-server/src/api/agent_grants.rs` (`pending`),
`crates/sekisho-cli/src/commands/grants.rs:8` and `:198`.

**M4. "From that check on, every change makes the grant stale" isn't always true.** `docs/running.md:113-114`. A tool missing from the first
listing after the upgrade keeps its old digest in `mcp_tools` (`present = false`). When it returns, however much later, `digest_before` matches, the
grant is carried over and becomes fresh, even if its title changed meanwhile. Fix: "the first check that lists the tool". No test covers this path.

**M5. The stale A2A branch of `pending_grants` is untested.** `tool_grants.rs`, the `g.tool = '*'` case. `an_a2a_grant_is_for_the_revision_approved`
never calls `pending_grants`. Replace that branch with `false` and nothing fails, while owners stop being told that an agent's new card needs approval.
Fix: one assertion in that test after the "c2" sync. `docs/agents.md` could also say that A2A grants wait there.

**M6. Two CLI assertions no longer test what their comment says.** `crates/sekisho-cli/tests/grants.rs:325-333` ("The one who asked can't approve
it; a stranger can't tell it is there"). Without `--digest` the command now stops at the empty pending list, so the approve route is never called; the
assertions would pass even if the server allowed both. The server's own tests still cover the rule (`agent_grants.rs:373` and `:402`).
Fix: pass the digest with `unasked`.

**M7. The no-terminal refusal is untested.** `yes_on_terminal` in `main.rs`. The tests stand in a closure that returns false. If it returned true
without a terminal, a script would approve unseen. `crates/sekisho-server/tests` already runs the binary elsewhere, so a test is possible.

**M8. The pinned old digest covers only a tool with all four fields.** `tool_defs.rs`, `the_digest_of_an_earlier_release_is_known_and_is_never_todays`.
The old formula wrote a missing field as `null`. If `digest_before` began to leave missing fields out, this test would pass and every tool without
annotations or a description would lose its grants at the upgrade. Fix: pin a second hash. For `write` / `write v1` / `{"type":"object"}` and no
annotations it is `ce9a22be5cfb23ceb2e0763dbf2b6c7aa379ac5b2f7867b867816aae24307855` (computed in Python).

**M9. `approve` without `--digest` is narrower than before, and no page says so.** It now works only on what is in `grants pending`. Approving a
refused grant (the API still allows it) or a fresh one used to succeed and is now an error, exit 1. An owner who runs `grants refuse`, as the
upgrade note suggests, can't undo it with plain `approve`: the pending list doesn't show its digest, so the manager must ask again.
`docs/cli.md:1237-1240` also still says a non-owner gets 404; without `--digest` they get "isn't waiting for you to approve it".
Fix: a sentence in cli.md.

**M10. The upgrade note leaves out two visible effects.** Grants that were already stale before the upgrade now appear in `grants pending`, so an
owner may see a backlog. And the SHA-256 on call records (`docs/audit.md:467`, `sekisho.definition_sha256`) changes once for every tool, read-only
ones included, which have no grant and so no `carried_over` record: anyone comparing digests across the upgrade would read it as a change.

**M11. A vanished tool that returns unchanged is described wrongly.** `docs/agents.md:104-107` says a grant whose tool stops being listed reaches
nothing "until the owner approves again". `a_tool_that_vanished_cannot_be_granted_and_a_grant_on_it_waits` shows it holds again once the tool
returns as it was. The error is older than this change, but the change rewrites the sentence.

**M12. Notes bookkeeping.** `CLAUDE.local.md:38` still says "D1–D395, audit 395/395"; D396 is added.

Not a finding: the comment in `migrations/0025_tool_probes_and_grants.sql:14` describes the old digest. An applied migration shouldn't be edited.

## What makes each new test fail

| Test | Production change that breaks it |
|---|---|
| core `the_digest_covers_every_field_a_client_shows_or_uses` | Going back to a list of fields, or dropping any one named |
| core `the_digest_leaves_out_what_traces_one_request` | Hashing a trace key, keeping an emptied `_meta`, or removing trace keys below the top level |
| core `the_digest_of_an_earlier_release_is_known_and_is_never_todays` | Changing the old formula for a tool with all four fields (see M8). Its `assert_ne` holds from the prefix |
| store `a_grant_goes_stale_when_only_the_tools_title_changes` | Leaving `title` out of the digest |
| store `an_unchanged_tool_keeps_its_grant_through_the_upgrade` | Removing the carry-over, its record, or carrying more than once |
| store `a_tool_that_changed_during_the_upgrade_loses_its_grant` | Carrying on a name match, or keeping the old digest after a change |
| store `a_stale_grant_waits_for_the_owner_while_the_tool_is_there` | Dropping stale grants, the owner filter or the `present` check from `pending_grants` (MCP tools only, M5) |
| cli `an_approval_is_for_the_definition_that_was_shown` | Not sending the digest, reading it again after the question, or ignoring a no |
| cli `a_grant_gone_stale_is_shown_and_approved_again` | Dropping stale grants from the listing or from what `approve` finds |
| cli `an_approval_can_name_the_definition_that_was_read` (changed) | Asking although `--digest` is given, or not sending it |

## Checked and right

- The three "done when" conditions each have a test that exercises them.
- `BEFORE_73` is right: computed again in Python, same value. `digest_before` is the formula at HEAD, `null` for missing fields included.
- The probe passes each tool's raw JSON to `from_json`, so unknown fields do reach the digest.
- `agents.md`: fields covered, the three trace keys, 409 on a changed digest, an API call without a digest approving the current definition.
- `api.md`, `catalogs.md` and the `cli.md` table rows match the code, apart from M9.
- The audit record does hold both digests (`GrantRecord.definition_sha256`), and a carried grant is recorded once.
- A script over every link in `docs/`: no missing file or anchor. M1 is an existing anchor in the wrong place.
- No README line is made wrong, and no other page, e2e test or script uses `sekisho grants approve`.

## Could an operator follow the upgrade note?

Yes for the main point: nothing to do for unchanged tools, and scripts need `--digest`. It is honest that earlier changes to the new fields can't
be seen. It needs M1 and M4 corrected, I1's wording, and ideally M10. The rule to stop old replicas first is already in "What it needs".
