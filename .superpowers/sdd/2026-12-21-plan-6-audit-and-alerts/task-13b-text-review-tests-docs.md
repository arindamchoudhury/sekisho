# Task 13b, text review: tests and docs

Read only: the task's text (plan 6, lines 2833–3101), its design, the code at
`268885d` and `docs/`. No build, test, server or Docker command was run, so
"would break" and "can be written" below come from reading the code.

## Important

### 1. The SIEM loop isn't specified well enough to be safe

**The task's words** (Step 7): "The loop with an audit key from a file or a
variable: no `sekisho token`, no `/api/v1/me`, a 401 stops it with a message."

**Evidence:** today's loop, `docs/audit.md:690-716`.

- `curl -sSf -H "Authorization: Bearer $token"` puts the credential in curl's
  arguments, which other users of the machine can read with `ps`. That was a
  short-lived token of one session. Changing only where the value comes from
  would do the same with a key that reads everyone's audit for up to 365 days.
- `-f` turns every HTTP error into the same failed command, and the loop's
  answer to that is `sleep 60`. So "a 401 stops it" can't be added without
  another way of reading the status. With `-w '%{http_code}'` alone, a body cut
  halfway still says 200: curl's own exit has to count too.
- With `/api/v1/me` gone, nothing notices a session token in the key's place.
  Its person, if neither admin nor auditor, gets 200 with only their own
  records, and the cursor passes everyone else's by: the very fault Task 13's
  review found (graded Important there).
- `echo "$next" > cursor` empties the file before writing it. A stop in between
  leaves an empty cursor, and `next=$(cat cursor || …)` then takes the empty
  string, since `cat` succeeds. The request has neither `from` nor a cursor,
  which a pull refuses (400). This is so today; the rewrite should fix it.

**Replacement** for that row's first sentence:

> The loop with an audit key, read from a file that only the program's user
> can read, or from a variable; no `sekisho token`, no `/api/v1/me`. It must:
> keep the key out of every command's arguments (`curl -H @-` with the header
> on its input); stop with a message if the key doesn't start with
> `sekaudit_`, since a person's token could answer with fewer records and no
> error; stop with a message on 401 and on 400, and try anything else again
> after a minute, a curl that failed included, whatever status it printed;
> store the page, then write the cursor to a new file and `mv` it over the old
> one. Run it once by hand against a local stack, with a good key, a revoked
> one and a server that is down.

A loop that does it, to start from:

```bash
umask 077
server=https://sekisho.example.com
key_file=/etc/sekisho/audit-key
next=$(cat cursor 2>/dev/null || echo "from=2026-12-27T00:00:00Z")
while true; do
  key=$(cat "$key_file") || exit 1
  case $key in
    sekaudit_*) ;;
    *) echo "$key_file doesn't hold an audit key" >&2; exit 1 ;;
  esac
  # The key goes in on curl's input: its arguments are visible to others.
  status=$(printf 'Authorization: Bearer %s\n' "$key" |
    curl -sS -H @- -o page.json -w '%{http_code}' \
      "$server/api/v1/audit/events?order=recorded&limit=1000&$next") || status=000
  case $status in
    200) ;;
    401) echo "the audit key is refused: revoked, expired or wrong" >&2; exit 1 ;;
    400) echo "the request is refused:" >&2; cat page.json >&2; exit 1 ;;
    *) sleep 60; continue ;;
  esac
  # Send them on here. Keep the cursor only once they are stored.
  jq -c '.records[]' page.json >> events.ndjson || exit 1
  cursor=$(jq -er .next_cursor page.json) || exit 1
  next="cursor=$cursor"
  echo "$next" > cursor.new && mv cursor.new cursor || exit 1
  [ "$(jq '.records | length' page.json)" -gt 0 ] || sleep 60
done
```

(Written for this review, not run.)

## Minor

### 2. The route walk can pass without walking

**The task's words:** "the reader of the router's source moves here from
`audit_coverage.rs`"; "**every** route of the router, read from its source,
each method: 401, but for the audit's three"; "every route of the `admin`
router, taken from the router's source with its path parameters filled in".

**Evidence:** the reader (`crates/sekisho-server/tests/audit_coverage.rs:12,37`)
finds only `post`, `put`, `patch` and `delete`, and returns method and path,
not which router a route is in. Moved as it is, the walk misses every `GET`,
which is where an audit key could read something. Nothing asks for a floor on
the count, so a reader that finds nothing for `admin` passes. "The router"
could also mean the served one: `app.rs:305-309` merges
`sekisho_auth::router`, whose public routes (`/oauth/jwks`,
`/.well-known/*`) don't answer 401.

**Replacement**, added to Step 4's bullet:

> The reader is extended to give the router's name, the method (`get`
> included) and the path; `audit_coverage` keeps those that change something.
> "The router" is `api/mod.rs`; sign-in's own routes are `sekisho-auth`'s and
> open by design. `{x}` and `{*x}` are filled with a word. The test asserts
> that each merged router and `me` gave routes, that `admin` gave more than a
> floor written from today's count, and that the routes let through are
> exactly the audit's three.

Not a problem: a badly filled path can't pass falsely. The guards are
`route_layer`s, so they answer before extractors (no 400 or 422 first), and a
path that matches nothing is 404, which fails the assertion.

### 3. For an auditor, only the `admin` router is walked

**The task's words:** "every route of the `admin` router … answers an auditor
403."

**Evidence:** the design's Tests: "The test walks the router's whole route list
for the audit key and the auditor". Handlers outside `admin` decide by
`caller.admin` themselves: `api/agents.rs:82,261,292,355,455,543`,
`api/agent_grants.rs:195,248,256,298`, `api/agent_keys.rs:169`. One changed to
"admin or auditor" by mistake, for example `GET /api/v1/grants/pending`, would
show an auditor every pending request and no named test would fail.

**Replacement**, added to the bullet:

> Outside `admin` and `audits`, an auditor gets what an ordinary person gets:
> another person's agent (read, change, its access, its keys) and
> `GET /api/v1/grants/pending`, with a request waiting for someone else.

### 4. A good audit key used in the wrong place has no stated record

**The task's words:** `an_audit_key_opens_nothing_else` asserts "401"; the
interfaces name reasons only for the audit's three routes. The e2e step asks
for "an `auth.refused`" with no reason.

**Evidence:** the design promises the record: "Anywhere but the three audit
routes it is refused with 401, recorded as `auth.refused`." On the API,
`bad_token` (`crates/sekisho-server/src/auth.rs`, about 143) records
`invalid_token`, anonymous, and keeps the ID only of a known `sek_` key. So an
environment key used there leaves its ID and an audit key would leave nothing
to find it by. Two implementers could do either. On the gateway the reason is
`malformed_credential` (`crates/sekisho-hooks/src/authz.rs:460-472`).

**Replacement**, added to the server's interfaces and to the two tests:

> An active audit key anywhere else on the API: 401, `auth.refused` with
> `invalid_token`, actor anonymous, and its ID as the credential when the key
> exists, as `bad_token` does for an environment key. One route of each guard
> asserts the record. On the gateway the reason is `malformed_credential`,
> with no credential: the hooks don't know these keys.

### 5. Files that must change aren't in the list

**The task's words:** the "Files" list.

**Evidence:**

| File | Why |
|---|---|
| `crates/sekisho-store/tests/admin_changes.rs:486,500,4077` | Calls `update_user` with two `Option<bool>`; won't compile |
| the same, `:440-453` | Asserts the exact fields of a person's state; `auditor` is a new one |
| `crates/sekisho-cli/tests/common/mod.rs:76` | Builds `Settings` field by field; won't compile without `auditor_groups` |
| `crates/sekisho-testkit/src/audit.rs`, `CHANGES` (about 105-133) | The starts of the names of events that record a change; `audit_key.` is missing, so `rows_but_changes` would return the new events as if a call had left them |
| `crates/sekisho-store/src/audit/query.rs:170`, `audit/writer.rs:28` | Comments that say only an admin's reads are recorded |

**Replacement:** add the five to "Modify" and "Test", and to Step 7 a row
"Comments: 'an admin's read' where it is now an auditor's or a key's too
(`sekisho-core/src/audit.rs`, the store's `audit/{query,writer}.rs`, the
server's `api/{mod,audit,audit_export,audited}.rs` and `auth.rs`)".

### 6. The partition test doesn't cover an upgrade

**The task's words:** "`an_audit_key_can_be_an_actor_in_every_partition`: a
record with the new kinds goes into this month's partition and into one made
after the migration."

**Evidence:** the testkit's `store()` calls `migrate()`
(`crates/sekisho-testkit/src/lib.rs:200`), which runs every migration and only
then makes the partitions (`crates/sekisho-store/src/lib.rs:178-198`). In that
store every partition is made after 0031, so the test passes even if 0031
changed only the parent table (`ALTER TABLE ONLY`) and an upgraded install
refused each such record.

**Replacement:**

> … on a database taken to 0030 with its partitions and a record in one, then
> to 0031: a record with the new kinds goes into a partition that was there
> before and into one made afterwards. (Older migrations are tested this way
> in `tests/people.rs:340-370`.)

### 7. Promised behaviour with no test that would fail

**Evidence:** no named test in Steps 1–6 asserts these:

| Promise in the task | Where it would go |
|---|---|
| `GET /audit-keys`: each `state`, `created_by_email`, newest first | `an_admin_lists_audit_keys` (`tests/audit_keys.rs`) |
| Revoke: 204 again, 404 for one that isn't there; unknown body fields and a bad name refused | the same file |
| "An admin may change their own" auditor mark, unlike `admin` | `only_an_admin_makes_an_auditor` |
| An auditor's read naming only themselves leaves no `audit.viewed` | `an_auditor_reads_everything` |
| "two audit keys with one name never share a record" | `an_audit_key_reads_everything` |
| `me`, the users API, an agent into an auditor group | Step 3's last bullet describes them but names no test |
| `SEKISHO_AUDITOR_GROUPS` refuses the same names | the unit tests in `src/config.rs`, where those for `SEKISHO_ADMIN_GROUPS` are, not `tests/people.rs` |

**Replacement:** name them as in the right-hand column.

### 8. The docs table leaves out sentences that become wrong

**The task's words:** Step 7's table; also "the same, the tables | … the actor
kind and the credential kind `audit_key`".

**Evidence:** no table in `docs/audit.md` lists those kinds; the prose at
305-311 does. Beyond the rows given:

| Where | What is wrong or missing |
|---|---|
| `docs/audit.md:532-533` | The routes "are for anyone signed in, with a session token"; other credentials "get 401" |
| `docs/audit.md:305-311` | "Who: a person or an agent … Otherwise `anonymous`"; the credential is "a key's ID, a session's ID or a token's ID" |
| `docs/audit.md:625-628`, exports | A cut when the session ends "or they stop being an admin": also an auditor who stops, a key revoked or expired |
| `docs/audit.md:184-235`, changes | An audit key among what a record is about; its records have no states, only `expires_at` in `details` |
| `docs/audit.md:565-572`, filters | `credential` finds what an audit key read, `target=audit_key:<id>` its own records (finding 9) |
| `docs/audit.md:742-743`, OCSF | `audit_key.…`; the actor has no ID for a key |
| `docs/api.md:9-13` | "Every call needs a session token"; environment keys work on four routes |
| `docs/api.md:37,62,80,81` | "The person, or the key, is read"; "UUIDs, except environment keys'"; the 401 and 403 rows |
| `docs/agents.md:319-321` | "An admin reads them …; anyone else reads those of what the agent did on their behalf" |
| `docs/people-and-sign-in.md:327-329` | "can remove their own mark" is the admin mark only; "A `PATCH` with both" now has three fields |

**Replacement:** add these as rows, and change "the tables" to "the table of
events, and 'What a record holds'".

### 9. Two details of the new records aren't settled

**The task's words:** "The records' target is `audit_key:<id>` with the key's
name; `details` holds `expires_at`"; "`user.auditor_granted` and
`user.auditor_revoked` target the person, with the states before and after".

**Evidence:**
- The `key` filter is documented as "the ID of the key that was made or
  changed" (`docs/audit.md:570`) and matches `details->>'key_id'`
  (`crates/sekisho-store/src/audit/query.rs:793-796`). As written, `key=<id>`
  finds nothing for an audit key, with no error.
- `user.admin_granted` and `user.admin_revoked` carry `details.via`
  (`crates/sekisho-store/src/users.rs:349-420`). The task doesn't say whether
  the auditor's do, and the docs table must.

**Replacement:**

> `details` holds `key_id` and `expires_at`, so the `key` filter finds both
> records. … `user.auditor_*` have no `via`: only the users API sets the mark.

## Counts

Critical 0, Important 1, Minor 8.

## Checked and found right

- **Statuses.** `only_admins_manage_audit_keys` (403, 403, 401, 401) is what
  `require_admin` gives. A `sekaudit_` bearer gets 401 from the hooks on
  models, MCP and A2A, and leaves an `auth.refused`. A revoked environment key
  gets 403 there, so the e2e shouldn't be copied from one of those tests.
- **The walk's paths.** One filler word collides with no fixed path; the
  internal routes answer an audit key 401.
- **The harder tests can be written** with what exists: cutting an export
  (`put_large`, `cut` in `tests/audit_api.rs`; an expiry set by SQL),
  offboarding against a creation (open transactions and `pg_blocking_pids` in
  `tests/admin_changes.rs`), log lines (`tests/catalog_sync.rs:737-742`), and a
  pull over two keys (`app_for_audit` has no delay).
- **Bookkeeping tests.** `merged` gaining `"audits"`, the two changing routes
  and the four events are what `audit_coverage` needs. I found no test that
  counts migrations or holds the whole answer of `/api/v1/me`.
- **e2e.** `invite`, `sign_in`, `wait_audit_row`, `pull`, `mcp_call`, `chat`
  and `secret_of` cover both tests. `e2e/docker-compose.yml` sets no auditor
  group, which is enough: they use the mark, and the group is tested in the
  server.
- **Migration.** The two constraint names are those PostgreSQL gives the
  inline checks in `0026_audit.sql`.
- **Docs.** Every page and section Step 7 names exists, and the scanner's
  pattern matches the token's format.
- **The owner's decisions** (90 and 365 days, keys that outlive their maker and
  are listed at offboarding, admins only) are kept by the task.
