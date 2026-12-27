# Task 13b review: plan and decisions

BASE `9c53b50`, the uncommitted working tree. The agentgateway `1.8.1-3` pin
bump was left out, as the brief says. Nothing was changed but this file.

**0 Critical, 0 Important, 3 Minor, and 3 things still to do before the commit.**
**Verdict: approve, once the open items below are done.**

## Findings

### Minor 1. Two comments don't say that the filters match audit keys

`crates/sekisho-store/src/audit/query.rs:151` and `:157`.

- `credential` is described as "a key's, a session's or a token's", and `key`
  as "The environment key a change is about".
- Case: `?key=<audit key ID>` returns `audit_key.created`, and
  `?credential=<audit key ID>` returns the key's reads. Both are meant to
  (`docs/audit.md:573`, `:578`, `:645`). Someone who trusts the comment on
  `key` could narrow the filter to environment keys and break the documented way
  to find who made an audit key.
- Fix: name audit keys in both comments.

### Minor 2. A public page says two e2e tests proved something, and they never ran

`docs/README.md:48-51`: "an auditor exporting another person's calls; and an
audit key reading them, refused by the gateway on the model, MCP and A2A routes,
and refused on the audit's once it is revoked", under "proven end to end".

- Case: the builder's report, `task-13b-report.md:31`, has "6, e2e | None: not
  run | Compiles". If one of the tests fails, the page is false.
- Fix: nothing to write if both pass before the commit. If not, change the page.

### Minor 3. Two comments are wrapped badly

`crates/sekisho-server/src/api/audit.rs:304` is a little longer than its neighbours.
`crates/sekisho-core/src/audit.rs:412` holds only `` `system`; ``. Appearance
only; nothing behaves differently.

## Open before the commit

These are requirements of the brief that nobody has met yet. The builder reported
the first two openly and was not allowed to start the stack, so they are not
graded as defects.

1. **The SIEM loop was not run by hand against the e2e stack** with a good key
   and then a revoked one (`task-13b-brief.md:302`; `task-13b-report.md:80`). It
   ran only against a stub server. A stub can't show that Sekisho's real headers,
   cursor and 401 fit the loop.
2. **The e2e suite and the full WSL2 run are pending.** The last full Windows run
   had 8 `Db(PoolTimedOut)` failures whose cause isn't proven
   (`task-13b-report.md:43-68`). The WSL2 run has to be clean to settle that.
3. **Bookkeeping.** The step boxes of Task 13b are not ticked
   (plan 6, l.3027-3170), and the plans index and `CLAUDE.local.md` still call
   the task unbuilt. Earlier tasks did this in a notes commit after the code.

## The builder's deviations

| # | Deviation | Judgement |
|---|---|---|
| 1 | `create_audit_key` answers `NotFound` for a maker that doesn't exist | Justified. The brief is silent, and the route can't reach it with a signed-in admin. No plan change |
| 2 | Offboarding someone already disabled, with nothing left to end, leaves no `user.offboarded`; the answer still lists `audit_keys_made` | Justified. It is how it worked before, and D378 says that what changes nothing leaves no record. No design change |
| 3 | The "elsewhere" part of `an_auditor_changes_and_reads_nothing_else` is in two tests | Fine. Both halves are there |
| 5 | A 403 recorder for an audit key in `require_audit_reader` | Fine. Same as for people |
| 4, 6, 7, 8, 9 | Where tests and helpers are, visibility in `api/keys.rs`, a docs section, the note on HTTP 000, both lint forms | Harmless. The as-built notes can name the extra files |

The report's other concerns hold too: a `PATCH` that disables a person says nothing
of their audit keys, as designed, and `GET /api/v1/audit-keys` shows who made each.
How long migration 0031 takes on a large `audit_events` was not measured.

None needs the plan's text or the design to change. I found no deviation that the
report leaves out.

## Checked and found right

**Core.** `is_auditor` (never while disabled); 90 and 365 days; the token's form
`sekaudit_<id>_<secret>` and a `Debug` that hides it; `ActorKind::AuditKey`;
`CredentialKind::AuditKey` written `audit_key`; the four new events; `REASONS`
unchanged.

**Migration 0031.** `users.auditor`; the agent check is 0022's plus
`NOT auditor`; the `audit_keys` columns, check and foreign key; both checks on
`audit_events` replaced in one statement; `tool_calls` untouched.

**Store.** Signatures and messages; only a hash is kept; the lock of a new key
against offboarding's; revoking is idempotent and recorded once; every record is
in the change's own transaction; `audit_keys_made` in the answer and its count in
the record.

**Server.** `AuditCaller` and `require_audit_reader` on a router of their own;
each status, message and reason for an unknown, revoked and expired key; an audit
key refused on every other route, with its ID recorded when it exists;
`still_stands` between the pages of an export, for people and for keys;
`audit.viewed` for each read by a key, collapsed per credential;
`SEKISHO_AUDITOR_GROUPS`; no agent in an auditor group; every route, body and
field, `me.auditor` and `auditor_by_group` too; `AUDITED` and the test kit's
`CHANGES`.

**Docs.** Every row of the brief's Step 7. No "only an admin reads" is left in the
docs, the CLI or the server. The SIEM loop is the brief's, word for word.

**Tests.** All 29 the brief names exist.

**Decisions.** D336, D349, D353, D358-D361, D375-D378 and D381-D383 hold.

**Global Constraints.** No new crate, `Cargo.lock` unchanged, names, prefixes and
line endings kept. The bookkeeping rule is open item 3.

**Later tasks.**

- Task 14 takes migration 0032 and Task 16 takes 0033; 0031 is the last file.
- Task 16's trace route goes behind `require_user`, so an audit key gets 401
  there. An auditor can be let in through `Caller.reads_everything`.
- Task 17 counts on Task 13b's two e2e tests. Both exist
  (`crates/sekisho-e2e/tests/audit.rs:500`, `:610`), not run yet.

## What I ran

On Windows, without touching the running e2e stack, all passing:

| Tests | Result |
|---|---|
| `sekisho-server --test audit_keys` | 9 passed |
| `sekisho-store --test audit_keys` | 6 passed |
| `sekisho-server --test people`, the two auditor tests | 2 passed |
| `sekisho-store --test admin_changes idp_groups`: 200 groups are kept whole | 2 passed |
| `sekisho-store --test admin_changes no_identity`: 2,000 groups and a huge name still fit a record with the new `auditor` field | 1 passed |

Everything else above was checked by reading. I ran no e2e test, no full suite and
no lint.
