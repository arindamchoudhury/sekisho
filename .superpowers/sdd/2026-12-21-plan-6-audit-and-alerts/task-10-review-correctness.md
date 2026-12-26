# Task 10 review: correctness (locks, races, transactions, errors, secrets)

Reviewed: the working tree on base `304490f`, snapshot tree `253fed2b`. Read
only. No test suite, container or SQL was run: the interleavings below are
argued from the code and PostgreSQL's documented locking, not reproduced.
Only the size in finding 3 was computed, with a script that fills the
record's shape. Paths are under `crates/sekisho-store/src/`.

**Critical 0, Important 1, Minor 2.**

## Findings

### 1. Important (new): setting an agent's credential can record a `before` that was already gone

`mcp/agents.rs:302` (and `:343`, the deletion)

`set_agent_credential` locks the catalog entry `for no key update`, then
reads the current header with a plain `select`. `delete_agent_credential`
doesn't lock the entry, and deleting a child row takes no lock on its parent,
so the two don't exclude each other. That is against the rule that `before`
is read under the lock the change is made under.

Sequence, with a credential whose header is `X-Old`:

1. T1 (`PUT .../credential`, header `X-New`) locks the entry and reads
   `was = X-Old`.
2. T2 (`DELETE .../credential`) deletes the row, records
   `agent_credential.deleted` with `before.header = X-Old`, and commits.
3. T1's upsert finds no row and inserts one. It records
   `agent_credential.set` with `before.header = X-Old`.

The audit then says that `X-Old` was replaced, though it was deleted before
and there was nothing to replace. The credential itself ends up right; only
the record is false. The window is short (between two statements), which is
the reason to consider a lower severity.

The other order is sound: a `DELETE` that waits for T1's upsert re-reads the
row and returns `X-New`.

Fix: take the same entry lock in `delete_agent_credential`, as
`delete_admin_oauth_client` does (`lock_clients`). `for update` on the
`select` works too: with the row gone it reads nothing.

### 2. Minor (new): `environment.deleted` can name a budget that someone else deleted

`budgets.rs:153`, called at `environments.rs:1481`

`delete_environment` locks the environment and its keys, which stops new
budgets, but reads the existing budgets without locking them.

1. T1 (`delete_budget`) locks budget B, deletes it and records
   `budget.deleted`; not committed yet.
2. T2 (`delete_environment`) reads the budgets and still sees B.
3. T1 commits. T2's cascade finds B gone and goes on.

B is then in its own `budget.deleted` and also in the `budgets` of
`environment.deleted`, whose list is of what went with the environment.
Minor: no `before` or `after` is wrong, and B did belong to it.

Fix: `for update of b` in `budgets_of_environment`. `delete_budget` takes
only that one lock, so this adds no new order between the two.

### 3. Minor (new): an environment's state can pass 16,384 bytes, and is then dropped whole

`audit/change.rs:441` ("together they always fit one"), `:491`, `:492`, `:326`

`description` and `notice` are cut by characters (200 each) and nothing
refuses control characters in them, which take 6 bytes each in JSON. The
owner's email is cut to 254 characters, up to 4 bytes each. With every list
at its limit:

| Texts | Email | Bytes |
|---|---|---|
| control characters | ASCII | 15,888 |
| 4-byte characters | 4-byte characters | 15,850 |
| control characters | 2-byte characters | 16,142 |
| control characters | 4-byte characters | **16,650** |

In the last case the state becomes `{"dropped": true, "bytes": n}`. The save
isn't refused and the record is still written, with its `details`. It needs
all of it at once, so it is unlikely; but the comment's claim isn't true.

Fix: leave control characters out of the two texts, as `listed_within` does,
or cut them by JSON bytes.

## Noted, not counted

- **MCP settings that can't be read can no longer be replaced**
  (`oauth_clients.rs:111`). The change now parses the stored value first, so
  a `PUT` fails where it used to overwrite it. No released path leaves such a
  value; it would take a downgrade across a new field
  (`deny_unknown_fields`) or an edit by hand.
- **There before this change:**
  - A save that binds an entry while its source is being deleted ends in a
    database error (500), not `InUse`: the "in use" check runs before the
    entries are locked. Nothing is lost and no record commits.
  - A credential or client set while its source is being deleted ends the same
    way, on the foreign key.
  - A save locks its entries in the spec's order; deleting or applying a
    source locks them by kind and name. Two of one source's entries listed
    the other way round can deadlock. The new explicit lock in
    `delete_source` only takes earlier what its `update` and `delete` took.
  - Quarantining an entry (entry, then a key share on the actor) against
    offboarding that actor (user, then entries) can deadlock. So can
    recording a sync (source, then the person who added it) against
    offboarding that person.

## Checked and found sound

**Transactions.** Every record is written on the change's own transaction,
before its commit. Each early return drops the transaction, except the one
that means to commit (Git mode's path on an unchanged environment).
`enable_git_mode` is now one transaction, so its source is no longer left
without its row. A unique violation in `add_in` returns an error and the
transaction isn't used again. In `delete_admin_oauth_client`, the early return
when there is no client can't drop ended connections: a replaced client only
exists beside a current one.

**`before` under the lock.** Environments (save, owner, delete), sources, Git
mode, entry owners, quarantine and lifting, providers, models, MCP clients,
registry credentials, package registries and MCP settings. `update_provider`
validates outside its transaction, then compares the locked row with what it
read and answers Conflict when they differ. The last three settings share one
advisory lock (`0x5e4b_a0d2`), whose key nothing else uses.

**The save retry.** Each try is a new transaction and rereads the owner, the
entries it was bound to, the models and the environment. ID, owner and bound
entries are compared again once the row is locked, and before any validation
error is returned, so an error never comes from a stale read. The insert is
`on conflict do nothing`: a concurrent create is waited for, then gives
another try, or Conflict for a create. After three tries the caller gets
Conflict. "Unchanged" compares the whole spec, owner included.

**Lock order.** Users, sources, entries, environments, keys, as offboarding.
`disable_git_mode` now follows it (source, environments, its own row), which
it didn't before. `delete_environment` takes the environment, then its keys
by ID; making and rotating keys take the environment first too.
`delete_source` now takes entries before connections: nothing that holds a
connection's row waits for an entry. A token refresh holds one across an HTTP
call, but its other queries are plain reads. No new deadlock found.

**The backfill.** One transaction, whose first write is the marker: a second
replica waits, then does nothing; an error takes the marker back too. It
makes the old months' partitions itself. No history leaves only the marker; a
long one is written 500 rows at a time. `lifted_by` and `lifted_at` are both
set or both null (a CHECK in 0009), so no lifting is lost. It runs after
`ensure_partitions` and before the server listens, so a live quarantine isn't
recorded twice.

**Sizes.** Every `details` fits 4,096 bytes at its largest: about 3.5 KB for
`environment.updated`, 3.3 KB for `catalog_source.applied`, 3.2 KB for
`git_mode.applied`, 3.1 KB for `environment.access_changed`. The database's
own limit (8,192 on the stored `jsonb`) is well above, and `before` and
`after` have none, so no record can abort its change. Sources, Git mode, MCP
clients (about 14.5 KB at worst) and MCP settings fit.

**Secrets.** Records name their fields one by one; none holds a key, token,
password, client secret, header value, hash or length. `secret_replaced` is a
flag. URLs lose user info, query and fragment. The new issuer check refuses
them on the way in. No new log line or error holds a secret.

**Behaviour beyond the audit.** Saves that change nothing no longer announce,
prune or touch `updated_at`; in each case I checked, nothing had changed. A
secret that is given always counts as a change. Providers' secrets still
can't be sent to a new address without being given again.

**Performance.** A Git mode sync skips the writes, the pruning and the
announcement for each unchanged environment, which makes it cheaper than
before. A changed one costs a few more reads and one insert.

## About this review

I ran `git write-tree` once by mistake. The index equalled `HEAD`, so its tree
already existed: no index, branch or file changed.
