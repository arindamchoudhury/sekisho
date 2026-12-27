# The auditor role and audit keys

**Status:** approved by the owner on 2026-12-27 and recorded in the release 1
design (sections 9.1, 9.5, 9.11, 9.12 and 14) as D382 and D383, which replaces
D360's "no auditor role in release 1". Changed while the plan was written, to
match the code: a key's end is given as `expires_at`, not as a number of days;
and why these keys outlive their maker, unlike an agent's, is said below.

**(decided)** marks what the owner decided on 2026-12-27; everything else is
**(our call)** and can still change.

## Why

Only an admin can read everyone's audit records, so two needs are met badly:

- **A person who audits** has to be an admin, who can change everything they
  are meant to check.
- **A security system (SIEM) that pulls records** runs as a signed-in admin.
  It stops when that session ends, 7 days after sign-in by default and 30 at
  most, and what it holds until then could change the whole install.

## What it is

- **Auditor role (decided):** a person who reads the whole audit, with the
  least access auditing needs.
- **Audit key (decided):** a credential for a program that expires and can
  only read the audit.

Both give one permission: *read all audit records*. Admins keep it.

## Approaches

| Approach | Trade-off | |
|---|---|---|
| **Role plus audit keys** | One new kind of key to build | **Chosen (decided)** |
| Role only | Least work, but a SIEM still signs in again every 7 to 30 days | |
| Role for agents, using their own keys | No new kind of key, but an agent's key belongs to an environment and can also open its models and tools | |

## What the permission covers

| Route | Auditor | Audit key |
|---|---|---|
| `GET /api/v1/audit/events`, `/audit/calls`, `/audit/calls/{request_id}`, exports included | everyone's records | everyone's records |
| `GET /api/v1/audit/calls/{request_id}/trace`, once plan 6's Task 16 adds it (added after the approval, our call: who may read a request's record may read its trace) | everyone's | no |
| What any signed-in person may use (`/api/v1/me`, their environments, their keys) | as before | no |
| Every admin route, reads included: users, environments, budgets, log level, retention, legal hold | no | no |
| The gateway: models, MCP servers, agents | as before | no |

Records already hold names, IDs and the states before and after a change, so
an auditor needs no list of users or environments. Changes to retention and
the legal hold are records too.

## The auditor role (D382)

- **Two ways to hold it, as for admins:** a mark on the person, set with
  `PATCH /api/v1/users/{id}` and `{"auditor": true}`, or membership of a group
  in `SEKISHO_AUDITOR_GROUPS`. That takes the same names as
  `SEKISHO_ADMIN_GROUPS`, so an identity provider's group works.
- **Only admins set the mark.** An auditor can't make another one. Whoever
  manages a group named in `SEKISHO_AUDITOR_GROUPS` at the identity provider
  decides who is in it, as with admin groups.
- **Never an agent:** a database check refuses the mark, and adding an agent
  to an auditor group is refused (422), as for admin groups.
- **It stops at once** when the mark or the group goes or the person is
  disabled. An export under way is cut, as it is today for an admin.
- **Shown:** `GET /api/v1/me` says `auditor`; the users API says `auditor`
  and `auditor_by_group`.
- **Recorded:** `user.auditor_granted` and `user.auditor_revoked`, about the
  person, who can read them. Group changes are recorded already.

## Audit keys (D383)

- **Format:** `sekaudit_<id>_<secret>`. A prefix of its own lets a secret
  scanner tell the two apart, and an environment key can never be taken for
  an audit key, or the other way round. The secret is 32 random bytes, only
  its SHA-256 is stored, and the key is shown once.
- **Kept in a table of its own,** not with the environment keys. The gateway's
  hooks never load it, so no mistake there can let an audit key through.
- **Only an admin** makes, lists and revokes them:

  | Call | What it does |
  |---|---|
  | `POST /api/v1/audit-keys` with `{"name": "splunk", "expires_at": "2027-03-27T00:00:00Z"}` | Makes a key; the answer holds it, once |
  | `GET /api/v1/audit-keys` | Every key: ID, name, who made it, when, when it expires, whether it was revoked. Never the secret |
  | `POST /api/v1/audit-keys/{id}/revoke` | Revokes it, for good |

- **It always expires:** at `expires_at`, a time in the future and at most 365
  days away, as every other key route names it; 90 days from now when it is
  left out. An agent's key ends at 90 at most. This one may live longer because
  it only reads, and a SIEM that stops unnoticed is a gap in monitoring.
- **Replacing one without a gap:** make a second key, switch the program to
  it, revoke the first. The program keeps its cursor, which is bound to the
  filter and not to who asks. So that this works, two keys may have the same
  name; the ID tells them apart.
- **It isn't tied to the admin who made it** and keeps working when they
  leave, so a SIEM doesn't stop. But they may have kept a copy. So
  offboarding answers with `audit_keys_made`, the active keys that person
  made, for another admin to replace. An agent's key that a person made *is*
  revoked when they leave (D336): it spends money and acts through models and
  tools. An audit key only reads, and a SIEM that goes silent hides exactly
  what it is there to show.
- **Checked in the database on every request,** as environment keys are on
  the API: a revoked one stops at once, and an export under way is cut at its
  next page.
- **Anywhere but the three audit routes** it is refused with 401, recorded as
  `auth.refused`. On the API that record has the key's ID, so that a leaked key
  that is tried out can be found and revoked; the gateway doesn't know these
  keys and names none.

## What is recorded

- `audit_key.created` and `audit_key.revoked`, by the admin, with the key's
  ID, name and expiry, in the same transaction as the change.
- Reads and exports by an auditor or an audit key leave `audit.viewed` and
  `audit.exported`, as an admin's do. The same read within 60 seconds is one
  record.
- For a key, the actor's kind is `audit_key` and its name the key's; the
  credential has the kind `audit_key` and the key's ID. There is no actor ID,
  since no person acted; the `credential` filter finds what a key read.
- As with an admin's read (D381), the people whose records were read aren't
  told.
- A refused audit key is `auth.refused` with the reasons there are
  (`unknown_key`, `revoked`, `expired`).

Two CHECK constraints on the audit tables get the new kind, in migration
0031 with the mark and the keys' table. The audit's fields and
`schema_version` stay as they are.

## The SIEM loop gets simpler

Today a pull by someone who has stopped being an admin doesn't fail: it
answers with only their own records and moves the cursor past everyone
else's. So the loop in `docs/audit.md` has to ask `/api/v1/me` after each
page. An audit key gets everything or a 401, so that check, and
`sekisho token`, leave the loop. The docs keep the warning for a program that
runs as a person.

## Not in this task

- Auditors reading settings, users, environments or budgets.
- Keys limited to some records, such as refusals only.
- A warning before a key expires. The list shows the date, and an alert could
  join plan 6's Task 15 later.
- Audit keys in the CLI: `sekisho audit export` works for a signed-in
  auditor, and a program uses the API.
- Pushing records to a SIEM (release 3).
- Pages in the web UI: plan 7 adds the auditor's view and the keys' page.

## How the others do it

Read on 2026-12-27: Obot at `145ca3fe1`, ACH at `16928ae`.

- **Obot** has an Auditor role that is added to a person's other role. It
  also reads users, groups, agents, catalogs, servers and settings. Only an
  Owner grants it, since records can hold requests and answers; Sekisho's
  hold neither, so an admin grants it here. Obot sends logs to a bucket on a
  schedule.
- **ACH** writes audit lines to the pod's log, for whatever collects those.
  An auditor role is on its roadmap.
- **Sekisho differs** by giving the role the audit and nothing else, and a
  program a credential of its own.

From `.private/research/plan-6-standards.md`: a read-only auditor serves the
separation of duties in NIST SP 800-53 AU-9(6) and PCI DSS 10.3.1.

## Tests

- Each route, for an admin, an auditor by mark, an auditor by group, another
  person, an agent's key, an environment key and an audit key. The test walks
  the router's whole route list for the audit key and the auditor, so a route
  added later can't open to them unnoticed.
- The gateway refuses an audit key for models, MCP and agents (e2e).
- Expired, revoked and unknown keys; a key revoked during an export; a role
  taken away during an export.
- Replacing a key while pulling: no record missed, none twice.
- Every new event, and that no record or log line holds a secret.
- Offboarding lists the keys that person made, and they still work.

## Size and place

One task: 13b of plan 6, before Task 14, so that plan 6's acceptance covers
it. It changes `docs/audit.md`, `docs/people-and-sign-in.md`, `docs/api.md`
and `docs/running.md` in the same commit.
