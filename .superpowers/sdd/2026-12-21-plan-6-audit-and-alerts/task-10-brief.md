### Task 10: Admin changes, part 2: providers, models, environments, catalogs, quarantine and settings (D177, D358, D378)

**Revised 2026-12-25 with Task 9:** three kinds of change had no event
(MCP client credentials, A2A agent credentials, Git mode on and off), and
deleting an environment ended its keys and budgets without a word.

**Revised 2026-12-26, before building**, after checking the text against
`67b5c15`: applying a source and changing an entry's owner had no event;
`model.updated` and `model.prices_changed` had nothing that writes them;
environments and sources were read for `before` outside a lock; turning Git
mode on takes two transactions; and the text didn't say what a replaced
secret, an unchanged sync or a save of an unchanged environment records.
The choices are ours, under D378.

**Reviewed the same day by three reviewers and a judge**, who upheld 13
points (2 Important, 11 Minor), all in the text below: the keys of a deleted
environment are locked and revoked before they are recorded,
`environment.updated` says what changed, a save that loses a race is tried
again, and Git mode has a lock order.

**What the code does today (`67b5c15`):**
- A source's first sync applies itself, and so does each new commit of Git
  mode. Every other sync only stores what it found: environments change when
  an admin calls `POST …/apply` (`Store::apply_source`).
- `catalog` and `plugins` sources are read whole at every sync (hourly by
  default), so their outcome is `ok` also when nothing changed.
- Models are only created and deleted: no route or function changes one.
- `save_environment` reads the stored row with no lock on it. Git mode saves
  every environment of the repository again on each new commit, each in its
  own transaction.
- `update_source` locks the source, but merges the patch with what it read
  before the lock, so of two edits at once one can be lost.
- `enable_git_mode` adds or updates the source in one transaction and writes
  the `git_mode` row in another.
- `set_mcp_settings` has no transaction. `PUT /package-registries` sets both
  registries.
- `catalog_quarantines` doesn't say which revision was quarantined.
- `api/delivery.rs` and `api/gateway.rs` change nothing.

**Files:**
- Modify, `crates/sekisho-core/src/audit.rs`: `EVENTS`
- Modify, `crates/sekisho-store/src/`: `audit/change.rs` (the new record
  types), `providers.rs`, `models.rs`, `environments.rs`, `install.rs`
  (package registries, the backfill's marker), `oauth_clients.rs`
  (`set_mcp_settings`), `catalog/{entries,sources,syncs,git_mode,registries}.rs`,
  `mcp/{servers,agents}.rs`
- Modify, `crates/sekisho-server/src/`:
  `api/{audited,providers,models,environments,catalog_sources,catalog_entries,connections,package_registries,registry_credentials,mcp_settings,obot_vmcps,git_mode}.rs`,
  `catalog/{sync,git_mode}.rs`, `main.rs` (the one-time quarantine backfill)
- Modify, `crates/sekisho-testkit/src/audit.rs`: `CHANGES` gains
  `provider.`, `model.`, `environment.`, `catalog_source.`, `catalog.`,
  `registry_credential.`, `package_registry.`, `mcp_settings.`,
  `mcp_client.`, `agent_credential.` and `git_mode.`, or every test that
  counts rows after its set-up (`rows_but_changes`) fails
- Modify: every test that calls a changed store function, in the auth, cli,
  gateway, hooks, mcp, server and store crates (`add_source` alone is
  called in 30 test files)
- Test: `crates/sekisho-store/tests/admin_changes.rs`,
  `crates/sekisho-server/tests/audit_coverage.rs`, e2e `audit`
- Docs: `docs/audit.md` (the events, what is recorded when only a secret
  changed, what a sync and an apply record, what writes nothing),
  `docs/catalogs.md` (each quarantine and lifting is recorded, D177; a sync
  that finds something new and each apply are one record each; an entry's
  new owner is recorded; a Git mode apply is recorded with its commit),
  `docs/providers-and-models.md` and `docs/environments-and-keys.md`
  (changes are recorded; a provider key's replacement is recorded, never the
  key; deleting an environment records its keys and budgets; a save that
  keeps losing to other changes of the same environment is 409, send it
  again), `docs/mcp.md` (which issuers a client's `PUT` refuses),
  `docs/README.md`'s list of what isn't proven end to end (the e2e suite now
  reads a quarantine's records too), and `docs/audit.md`'s last "not
  recorded" bullet (a sync that keeps an old version because of a key's
  limits: the apply's record now names the entry)

**Interfaces:**

*Rules.* `record_change`, `change_event` and Task 9's rules: a record type
made for each state, no secret in it, the 16,384-byte guard, a trailing
`ctx: &AuditContext` on each store function that writes an event, no record
for a call that changes nothing. Added here:
- **A secret that is given is always recorded.** Sekisho doesn't compare it
  with the one it has, so a call that gives a token, password, client secret
  or credential writes its record even when nothing else changed, with
  `details.secret_replaced = true`. States say `has_token` where a secret
  can be missing. No record has the secret, its hash or its length.
- **`before` is read under the lock the change is made under**, never from
  an earlier read.
- The target is the thing itself, with its ID and name. A catalog entry's
  `target_kind` is its kind (`mcp_server`, as `tool.first_seen_read_only`
  has it) and its name its path, such as `mcp-servers/tools/github`.

*Events.* New in `EVENTS` are marked **+**. `model.updated` and
`model.prices_changed` leave `EVENTS`: nothing writes them, and the change
that first does adds them back. `setting.changed` stays, marked
`Writer::Pending(11)` in `ELSEWHERE`: Task 11's session lifetime is the
first setting without an event of its own.

| Event | Written by | Holds |
|---|---|---|
| `provider.created`, `provider.deleted` | `create_provider`, `delete_provider` | Kind, base URL, region or endpoint, credential kind, `allow_private_network`, APIs, catalog key |
| `provider.updated` | `update_provider`, when any of those but the credential changed | Before and after |
| `provider.key_replaced` | `update_provider`, when a credential is given (a cloud identity given again changes nothing) | The credential kind before and after. Beside `provider.updated` when both happened: two rows |
| `model.created`, `model.deleted` | `create_model`, `delete_model` | Its provider and prices |
| `environment.created`, `environment.updated` | `save_environment`, `set_environment_owner` | See below |
| `environment.access_changed` | `save_environment`, when the access groups differ, and at creation when there are any | The groups alone, before and after, within about 14 KiB, as identity provider groups are; `details`: those added and removed, 1.5 KiB each |
| `environment.deleted` | `delete_environment` | See below |
| `catalog_source.created`, `catalog_source.updated` | `add_source`, `update_source` | Kind, URL, ref, folder, username, `has_token`, `allow_private_network`; `secret_replaced` when a token is given |
| `catalog_source.deleted` | `delete_source` | `details`: how many entries, MCP clients, agent credentials and tool grants went with it |
| `catalog_source.synced` | `record_sync` | See below |
| `catalog_source.applied` **+** | `apply_in`, for a source other than Git mode's | The commit applied before and after; `details`: how many entries were updated, removed and refused, and their paths, `listed_within` 1,024 bytes for each of the three |
| `catalog.entry_owner_changed` **+** | `set_entry_owner` | The owner's ID and email, before and after |
| `catalog.entry_quarantined`, `catalog.entry_quarantine_lifted` | `quarantine`, `lift_quarantine` | `details`: the reason, and the applied revision's commit and digest (null when none is applied); for a lifting, the reason it had |
| `registry_credential.created`, `.updated`, `.deleted` | `set_registry_credential`, `delete_registry_credential` | Host and username. A `PUT` always gives the password, so it is always recorded |
| `package_registry.created`, `.updated`, `.deleted` | `set_package_registries`: one row for each of `npm` and `python` that changed, by whether it was and is set | The URL |
| `mcp_settings.updated` | `set_mcp_settings` | The two host lists, `listed_within` 7,000 bytes each, and dynamic registration |
| `mcp_client.set` **+**, `mcp_client.deleted` **+** | `set_admin_oauth_client`, `delete_admin_oauth_client` (when there was one) | The server; issuer and client ID |
| `agent_credential.set` **+**, `agent_credential.deleted` **+** | `set_agent_credential`, `delete_agent_credential` | The entry; the header's name, never its value |
| `git_mode.enabled` **+**, `git_mode.updated` **+**, `git_mode.disabled` **+** | `enable_git_mode` (off before, or on), `disable_git_mode` | URL, ref, folder, username, `has_token`, `allow_private_network`, GitHub API URL, who owns what it creates |
| `git_mode.applied` | `record_sync`, for each commit applied | The commit before and after; `details`: how many files were applied and refused and how many environments are no longer in Git, and the names of the last two (a refused file without one, its path), `listed_within` 1,536 bytes each |

*Environments.*
- `EnvironmentRecord` has every field of the spec and the owner. Its lists
  are cut so that a state always fits the guard: models and tools 2 KiB
  each, entries of every kind (as paths) and access groups 3 KiB each,
  labels and scopes 1 KiB each, and the description and notice 200
  characters each. `environment.access_changed`
  has the access groups in full, up to its 14 KiB, and a longer list says it
  was cut (`listed_within`).
- `environment.updated` has `details.changed`, the names of the record's
  fields that differ, and for models, entries and tools those added and those
  removed, `listed_within` 512 bytes each: the six lists and the names fit
  `details`. So a change past a list's cut, or past the 200th character of
  the notice, still says what it was. A server with no list of tools is
  `<server>: every tool`, so dropping the list doesn't look like allowing
  less.
- Whether anything changed is decided on the whole stored spec, the bound
  entries and the owner, never on the cut record. A save that changes only
  the access groups writes `environment.access_changed` alone; one that
  changes them and more writes both rows; a new owner, by `PUT` or `PATCH`,
  is `environment.updated`.
- A save that changes nothing writes and announces nothing, so a new commit
  in Git mode has rows only for the environments it changed. A new
  `git_path` is stored but isn't a change to record.
- **The lock.** `save_environment` locks the environment's row `for no key
  update`, as its upsert does (`for update` would hold up new keys), after the
  owner's and the models', where its upsert locks it today, and reads
  `before` under it. If the owner it kept, or the entries it bound from,
  changed since its first read, or an environment was made meanwhile, that
  try rolls back. `upsert_environment` and `apply_git_environment` then save
  again from a fresh read, three tries in all, then Conflict ("try again"):
  Git mode doesn't read a refused file again until the next commit.
  `create_environment` never tries again: a taken name is Conflict. An insert
  uses `KEEP`, so an update is never recorded as a creation.
- `check_environment` (`Save::Check`) records nothing.

*Deleting an environment* ends its keys and budgets by cascade.
`delete_environment` locks the row `for update`, which a new key or a budget
of the environment waits for, then every key of it `for update` in ID order,
revoked ones too, which a key's budget, suspension and revocation wait for.
It then sets `revoked_at` on the keys not yet revoked, as `offboard` does,
since `KeyAbout::revoked` takes `after` from the stored row. Only then does
it read those keys with `about_keys`, and the budgets, and delete the
environment. The same
transaction then writes `environment.deleted`, with its budgets (its own,
those of a person in it and those of its keys) through `listed` in
`details`, and one `key.revoked` or `agent_key.revoked`, reason
`no_environment`, for each key not yet revoked, suspended and expired ones
too, as `offboard` does. They come from `about_keys` and `KeyAbout::revoked`,
so they target the key's owner or agent (D377).

*Sources.*
- `update_source` locks the source, then reads it, checks the patch and
  merges it under that lock. This also ends the lost edit.
- `catalog_source.synced` is written only for a sync whose outcome is `ok`: a
  source's first always, and another when it found new or updated entries, or
  when its missing entries aren't those of the last sync whose outcome was
  `ok`. It has the commit, and how many are new, updated and missing. An
  `unchanged` sync's report is empty and is never compared; a failed sync has
  its error in `GET …/syncs/latest`.
- A first sync writes `catalog_source.synced` and `catalog_source.applied`.
  An apply is always recorded: it moves the applied commit. The actor is who
  asked for the sync or the apply, `system` for the scheduler.

*Git mode.*
- `enable_git_mode` adds or updates its source and writes the `git_mode` row
  in one transaction, through inner functions that `add_source` and
  `update_source` share. Two first enables at once: the second is Conflict.
- **Lock order**, which is offboarding's: `enable_git_mode` locks the actor
  `for share`, then the source, then the `git_mode` row. `disable_git_mode`
  locks the source first, then the environments, then the `git_mode` row,
  where it reads `before`, and then deletes the source.
- Its source has no `catalog_source.*` rows. Were a source route to reach
  it, a change is `git_mode.updated` and a deletion `git_mode.disabled`.
- `git_mode.applied` commits with the sync's report, after the environments'
  own transactions: a sync that fails in between leaves their rows, which
  are true, and the next one writes `git_mode.applied`, without the
  environments that sync found gone from Git, whose paths are cleared
  already.
- The same commit applied again, after a `PUT` of the settings, is recorded
  again, with the same commit before and after.

*Settings and credentials.* `set_mcp_settings`, `set_package_registries` and
`set_registry_credential` read, compare
and write in one transaction, under one advisory lock, since a setting never
set has no row to lock. `set_agent_credential` locks its catalog entry `for
no key update`, as `set_admin_oauth_client` does, and
`delete_admin_oauth_client` now does too, before it reads the connections:
a deletion racing a replacement would otherwise remove only the replaced
client. Deletions take `before` from `delete … returning`. Deleting an MCP
client also removes the replaced ones kept for older connections, so several
rows can come back: `before` is the current one, whose `replaced_at` is null.
With no current one, nothing is recorded.

*An MCP client's issuer.* `put_client` refuses (400) an issuer with user
info, a query or a fragment, as `api/git_mode.rs`'s `api_url` does: it would
put a password in the audit, and RFC 8414 allows neither of the last two.
The issuer is stored exactly as typed, since it is compared as text.

*Routes that need care in the coverage table.* Git mode's proposal opens a
pull request at GitHub and changes nothing here, so it writes none. Making an
environment from an Obot vMCP is `environment.created`; importing Obot
catalogs is one `catalog_source.created` for each. A route whose sync runs
in the background lists the sync's events too. `Audit::Pending` goes, and
`ELSEWHERE`'s range starts at 11.

*Quarantine backfill (D177).* `catalog_quarantines` (migration 0009) holds
the history plan 3 kept, and cascades when its entry is deleted.
`Store::backfill_quarantines` runs in `serve`, after `ensure_partitions` and
before the server listens:
- If `install_settings` has `audit_quarantine_backfilled`, it does nothing.
- It calls `Store::ensure_partition_for` for each month in the history, at
  the original times.
- One transaction inserts the marker first (`on conflict do nothing`), so a
  second replica waits there and then finds it. It copies each row as
  `catalog.entry_quarantined`, and `catalog.entry_quarantine_lifted` where
  it was lifted, at the original time, through `record_many`. The actor is
  who did it, by the email they have now, with no address or credential;
  `details` has the reason and `backfilled: true`, and no revision, which
  the history doesn't hold.
- An error stops the start, as a missing partition does: a later backfill
  would copy again what this version has recorded since.
- It writes records only, so Task 15 sends no alert for them. Rows older
  than the retention go with their month (Task 12).
- Known limit, for `docs/audit.md`: a quarantine made or lifted by a replica still on
  the old version after the backfill isn't in the audit, only in the entry's
  `quarantine_history`.

- [ ] **Step 1: Write the failing tests.**
  - Store, `admin_changes.rs`: one test per event family for the row, its
    actor, target, `before` and `after`; and
    - `a_change_that_changes_nothing_writes_nothing` (a provider, a source,
      an environment, both settings, the same owner again for an entry and an
      environment, a cloud identity given again, removing an MCP client that
      isn't there);
    - `a_replaced_secret_is_recorded_though_nothing_else_changed` (a source
      token, a registry password, an MCP client secret, an agent
      credential, a provider key, Git mode's tokens);
    - `new_access_groups_have_a_row_of_their_own`, and
      `a_group_list_longer_than_the_environments_share_is_whole_there`;
    - `the_largest_environment_fits_a_record`, and
      `a_change_past_a_lists_cut_names_what_changed` (a tool, and a tool list
      dropped);
    - `a_save_racing_a_save_records_the_right_before` (the test holds the
      row's lock until the save waits on it, `wait_event_type = 'Lock'`, as
      `tests/model_calls.rs` does);
    - `an_environment_made_meanwhile_is_a_conflict_for_a_create_and_an_update_for_a_put`;
    - `a_save_whose_owner_changed_meanwhile_keeps_the_new_owner` (by `PUT` and
      by Git mode);
    - `two_edits_of_a_source_at_once_both_stay`;
    - `a_sync_that_finds_nothing_new_is_not_recorded`,
      `a_failed_sync_is_not_recorded`, `a_sync_is_one_record_with_counts`,
      `a_first_sync_records_its_apply`, `an_apply_is_recorded`,
      `an_entry_newly_missing_is_recorded_once`,
      `the_largest_apply_keeps_its_counts` (a source's and Git mode's);
    - `an_entrys_new_owner_is_recorded`;
    - `deleting_a_replaced_mcp_client_records_the_current_one` (one row,
      with a connection keeping the replaced client), and
      `an_mcp_client_deleted_while_it_is_replaced_is_recorded_as_the_new_one`
      (the replacement's transaction is open when the deletion starts);
    - `git_mode_turns_on_whole_or_not_at_all`;
    - `deleting_an_environment_records_its_keys_and_budgets` (with a
      suspended key, an expired one and an agent's; each key's `after` says
      `revoked: true`), and `a_key_or_budget_made_meanwhile_is_recorded_too`
      (a key, and a budget for a key, whose transactions are open when the
      deletion starts);
    - `deleting_an_entry_keeps_its_quarantine_records` (the cascade on
      `catalog_quarantines` no longer loses history);
    - `the_backfill_runs_once_across_replicas`, and
      `the_backfill_makes_old_months`;
    - `no_secret_reaches_an_admin_record` for provider keys, source tokens,
      registry credentials, MCP client secrets, agent credentials and Git
      mode's tokens.
  - Server: `a_commit_records_only_the_environments_it_changed` (and Git
    mode's source has no `catalog_source.*` row);
    `an_issuer_with_credentials_is_refused`; a proposal writes no row;
    `git_mode()` in `tests/git_mode.rs` also waits for
    `synced("environments", 1)`, so `git_mode.applied` can't land between
    the counts `call()` compares; `audit_coverage` with no `Audit::Pending`, and no
    `Writer::Pending` under 11.
  - e2e `audit`: a quarantine and its lifting name the admin, the entry and
    its revision, and `install_settings` has `audit_quarantine_backfilled`,
    which shows that `serve` runs the backfill.
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement** in this order, compiling after each: core and
  `change.rs`; providers and models; environments; sources, syncs and
  entries; Git mode; MCP clients, agent credentials and settings; the
  backfill; coverage.
- [ ] **Step 4: Run** in WSL2: fmt, clippy, `cargo test --workspace` (the
  new parameters reach seven crates' tests), then e2e `catalogs`, `audit`,
  `mcp` and `a2a` once each. PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(audit): admin
  changes to providers, models, environments and catalogs; quarantine
  history kept (D177)`.

---

