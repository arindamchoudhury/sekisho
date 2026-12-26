# Plan 6, Task 10: review of plan and decisions

Reviewed: the working tree on base `304490f` (tree `253fed2b`), read only. No
test, build or e2e run was made for this review; every claim below comes from
reading the code. Paths are under `crates/` unless they say otherwise.

**Counts: 0 Critical, 1 Important, 1 Minor.**

## Findings

### 1. Important: a `PUT` of the same Git mode settings no longer applies the commit again when the repository has no token

`sekisho-store/src/catalog/sources.rs:243` (the early return of `update_in`),
reached from `sekisho-store/src/catalog/git_mode.rs:142`. Not in the report's
list of deviations.

- `update_in` returns without writing when the URL, ref, folder, username and
  `allow_private_network` are the same and no token is given or stored. So
  `catalog_sources.updated_at` stays as it was.
- `sekisho-server/src/api/git_mode.rs` still starts a sync after the `PUT`, but
  `sekisho-server/src/catalog/sync.rs` (`read_source`) answers `Unchanged` when
  the commit is the same and `last.finished_at >= source.updated_at`. Nothing is
  applied and no `git_mode.applied` is written.
- On the base, `enable_git_mode` went through `update_source`, whose `update`
  always set `updated_at = now()`, so each `PUT` made the sync read and apply
  the commit again.

The brief: "The same commit applied again, after a `PUT` of the settings, is
recorded again, with the same commit before and after."

Failing case: a repository read without a token (`token` is optional). A file
is refused because its model doesn't exist. The admin adds the model and sends
the same `PUT` again. Before this change the file was applied; now the sync is
`unchanged`, and the environment stays as it was until someone pushes a
commit. The same happens to a `PUT` that changes only `github_token`,
`github_api_url` or the admin who sends it: `git_mode.updated` is written and
nothing is applied.

With a `token` in the `PUT`, `secret_replaced` counts as a change and it works.
That is why the tests pass: `sekisho-server/tests/git_mode.rs` always sends
one, and the store test (`sekisho-store/tests/admin_changes.rs`,
`git_modes_life_is_recorded`) calls `record_sync` with an `ok` outcome itself.

A fix: have `enable_git_mode` always move the source's `updated_at`, since its
`PUT` is always recorded; `update_source` can keep writing nothing for a patch
that changes nothing.

### 2. Minor: `provider.updated` can say the provider still has its old kind of credential

`sekisho-store/src/providers.rs:894`. Listed in the report as a choice; I
reject it.

When one `PATCH` changes a setting and the credential's kind (a Bedrock
provider's region, and its key to a cloud identity), `after` is built from the
saved row with `credential` put back to the old kind. The provider was never
stored in that state: both changes are one `update`. The brief's table asks for
"Before and after" of a state that includes the credential kind; it only says
that a changed credential alone doesn't write this row.

Minor, not Important, because `provider.key_replaced` is written in the same
transaction with both kinds, so the truth is in the log. But a reader or a SIEM
rule that takes the state from `provider.updated` alone gets a wrong one. Using
`ProviderRecord::from(&saved)` as it is fixes it.

## Requirements checked

| Requirement | Met | Where |
|---|---|---|
| `EVENTS`: the added events, `model.updated` and `model.prices_changed` gone | yes | `sekisho-core/src/audit.rs` |
| `setting.changed` is `Pending(11)`, `Audit::Pending` gone, range from 11 | yes | `sekisho-server/src/api/audited.rs`, `sekisho-server/tests/audit_coverage.rs:138` |
| `provider.created`, `.deleted` | yes | `sekisho-store/src/providers.rs:678`, `:964` |
| `provider.updated` | finding 2 | `providers.rs:773` |
| `provider.key_replaced`: its own row; a cloud identity given again writes nothing | yes | `providers.rs:773` |
| `model.created`, `.deleted` with provider and prices | yes | `sekisho-store/src/models.rs:152`, `:286` |
| `EnvironmentRecord`: every field and the owner, list sizes, texts of 200 characters | yes | `sekisho-store/src/audit/change.rs` (`EnvironmentRecord`) |
| `environment.updated`: `changed`, six lists of 512 bytes, `every tool` | yes | `change.rs` (`EnvironmentChange`), `environments.rs:1282` |
| `environment.access_changed`: alone or beside, at creation when there are any, 14 KiB, details 1.5 KiB | yes | `environments.rs:1282`, `change.rs` (`AccessGroupsRecord`) |
| An unchanged save writes and announces nothing; a new `git_path` is only stored | yes | `environments.rs:754` |
| Save: lock order, stale checks, three tries then Conflict; a creation never tries again; insert uses `KEEP`; Check records nothing | yes | `environments.rs:735-985` |
| A new owner, by `PUT` or `PATCH`, is `environment.updated` | yes | `environments.rs:754`, `:1021` |
| Deletion: lock order, `revoked_at` before `about_keys`, budgets in `details`, one row for each key, reason `no_environment` | yes | `environments.rs:1454` |
| `catalog_source.created`, `.updated`: fields, `secret_replaced`, merge under the lock | yes | `catalog/sources.rs:296-370` |
| `catalog_source.deleted` counts | yes | `catalog/sources.rs:376` |
| `catalog_source.synced`: only `ok`, first always, then new, updated or other missing entries | yes | `catalog/syncs.rs:118` |
| `catalog_source.applied`: always, not for Git mode, commits, counts, three lists of 1,024 bytes | yes | `catalog/syncs.rs:667` |
| `catalog.entry_owner_changed` | yes | `catalog/entries.rs:353` |
| Quarantine and lifting: reason, commit, digest | yes | `catalog/entries.rs:412`, `:478` |
| Registry credentials, package registries, MCP settings: one advisory lock, a row for each registry changed, 7,000 bytes for each host list | yes | `catalog/registries.rs:50`, `:113`; `install.rs:25`, `:144`; `oauth_clients.rs:102` |
| `mcp_client.set`, `.deleted` (only when there was one) | yes | `mcp/servers.rs:460`, `:512` |
| `agent_credential.set`, `.deleted`: the header's name, the entry locked | yes | `mcp/agents.rs:279`, `:335` |
| Git mode on: one transaction, lock order, the second first enable is Conflict | yes | `catalog/git_mode.rs:102` |
| Git mode off: source, environments, then its row | yes | `catalog/git_mode.rs:217` |
| Git mode's source has no `catalog_source.*` rows; a source route's change would be `git_mode.updated` or `.disabled` | yes | `catalog/sources.rs:330`, `:376` |
| `git_mode.applied`: commits, counts, two lists of 1,536 bytes, a path for a file with no name | yes | `catalog/syncs.rs:118` |
| The same commit applied again after a `PUT` | finding 1 | `catalog/sources.rs:243` |
| An issuer with user info, a query or a fragment is 400; others stored as typed | yes | `sekisho-server/src/api/connections.rs:171` |
| Routes: proposals write nothing, vMCP, Obot import, background syncs' events | yes | `api/audited.rs:243-363` |
| Backfill: marker first, partitions for each month, `record_many`, actor with no credential, `backfilled`, no revision, an error stops the start | yes | `sekisho-store/src/audit/backfill.rs:33`, `sekisho-server/src/main.rs` |
| No secret in a state, `secret_replaced` instead | yes, as far as I read; another reviewer's part | the record types in `change.rs` |
| Docs pages the brief lists | all updated | `docs/{audit,catalogs,providers-and-models,environments-and-keys,mcp,README}.md` |

I checked whether a source route can reach Git mode's source, which would make
`audited.rs`'s rows for `/api/v1/catalog-sources/{name}` incomplete. It can't:
`SourceName::parse` refuses `environments` (`sekisho-core/src/names.rs:45`), so
they answer 404.

## Listed deviations

| Deviation | Verdict | Why |
|---|---|---|
| URLs in records lose user info, query and fragment | accept | Keeps secrets out of records (D357) for rows saved before such URLs were refused |
| `owner_email` beside `owner` | accept | The brief asks for the ID and email of an entry's owner; the same everywhere is consistent |
| "First" sync means no earlier `ok` sync | accept | Only an `ok` sync is recorded, so this is what "a source's first always" can mean |
| `provider.updated` keeps the old credential kind | **reject** | Finding 2 |
| `github_api_url: null` for a source left without its `git_mode` row | accept | True: there is no such value |
| An unchanged save skips the key-limit check and the pruning; a new `git_path` isn't announced | accept | "Writes and announces nothing"; the path is stored |
| The race check comes before validation errors | accept | An error is never based on a stale read; the tries are the same |
| Deleting an MCP client that isn't there announces nothing | accept | A call that changes nothing |
| `account.disconnected` listed for each route that can end connections | accept | The routes do write it |
| e2e's `rows()` accepts `/` | accept | A test helper; entry names have it |

## Not listed, and harmless

- `environment.deleted` also has a `revoked_keys` count.
- The backfill's marker name is in `backfill.rs`, not `install.rs`; `budgets.rs`
  and `users.rs` changed though the brief's file list doesn't name them. Both
  serve the brief's own requirements.
- `provider.created` has no `details.secret_replaced`. The general rule could be
  read to ask for it; the table doesn't, and the credential kind says it.
