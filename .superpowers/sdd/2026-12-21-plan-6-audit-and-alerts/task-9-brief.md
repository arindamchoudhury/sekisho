### Task 9: Admin changes, part 1: people, groups, keys, agents, budgets and sign-in setup (D345, D357, D358, D377, D378)

Every change to a person, group, key, agent, tool grant, budget, connector
or signing key is recorded, with the target's state before and after, in
the change's own transaction. This task also ends the `tracing` lines with
`target: "audit"` that plan 5b left (D345).

**Revised 2026-12-25, before building**, after checking the first text
against `00aa67e`: its view types live in `sekisho-server`, which the store
can't use; six of its events had nothing that writes them and ten changes
had no event; three ways to become an admin were outside it; and several
changes have no single transaction to join. The owner decided D377; D378
is ours.

**What the code does today (`00aa67e`):**
- The event names of the first text are already in `EVENTS` (Task 3).
- `target: "audit"` lines: hooks `authz.rs:543` (`agent_key.used`), `:583`
  (`delegated_token.used`), `:839` and `:850` (`key_limits.refused`),
  `a2a.rs:209` (`a2a.call`); server `api/agents.rs` (5), `agent_keys.rs`,
  `groups.rs`; store `agent_keys.rs` (4), `key_limits.rs` (2),
  `tool_grants.rs` (7), and `audit/writer.rs:218`, the writer's own line
  for each refusal, which stays.
- Two store calls for one change: `api/users.rs` `patch` (admin mark, then
  disabling), `api/agents.rs` `patch` (link, then description),
  `sekisho-auth`'s `local::invite` (user, then link) and `local::reset`
  (sessions, Dex token, link).
- Dex is changed first, and the database after, by `connectors::delete`,
  `local::reset` and `local::delete`. `connectors::put` changes only Dex.
- `Store::connector_deleted` returns early when nobody signed in through
  the connector.
- No code updates a budget or a group, deletes an agent, rotates a
  person's key or changes a key's limits.

**Files:**
- Create: `crates/sekisho-store/src/audit/change.rs`,
  `crates/sekisho-server/src/api/audited.rs`
- Modify, `crates/sekisho-core/src/audit.rs`: `EVENTS`, `REASONS`
- Modify, `crates/sekisho-store/src/`: `users.rs`, `groups.rs`, `keys.rs`,
  `key_limits.rs`, `agents.rs`, `agent_keys.rs`, `tool_grants.rs`,
  `budgets.rs`, `offboarding.rs`, `setup_links.rs`, `signing_keys.rs`,
  `sessions.rs`, `catalog/syncs.rs` (stale grants of an A2A entry)
- Modify, `crates/sekisho-auth/src/`: `local.rs` (invite, reset, delete,
  `admin_link`, the setup link, the first admin), `dex.rs` (`put_connector`
  says whether it created the connector; the testkit's fake too)
- Modify, `crates/sekisho-server/src/`:
  `api/{mod,users,groups,local_accounts,keys,me,agents,agent_keys,agent_grants,budgets,connectors,signing_keys}.rs`,
  `app.rs` and `main.rs` (signing-key rotation passes `system`)
- Modify, `crates/sekisho-hooks/src/{authz,a2a}.rs` (log lines),
  `crates/sekisho-testkit` and every test that calls a changed store
  function (hooks, mcp, cli, auth, server and store)
- Test: `crates/sekisho-store/tests/admin_changes.rs` (new),
  `crates/sekisho-server/tests/audit_coverage.rs` (new),
  `crates/sekisho-auth`'s tests of `/setup` and the setup link, e2e
  `audit`. About 35 assertions in eight files read the log lines
  (`audit.of(...)` in hooks `a2a.rs`, `limits.rs`, `readonly.rs`; server
  `agents.rs`, `agent_grants.rs`; store `agent_keys.rs`, `key_limits.rs`,
  `offboarding.rs`, `tool_grants.rs`): those about a change now read
  `audit_events`. None is dropped
- Docs: `docs/audit.md` (the events, what `before` and `after` hold, who a
  record is about, connector changes, what writes nothing),
  `docs/agents.md` and `docs/environments-and-keys.md` (records, no longer
  log lines), `docs/a2a-agents.md` (`a2a.call` is a `debug` line; the
  record is the agent call's), `docs/people-and-sign-in.md` (changes to
  people and groups, setup links and `admin-link` are recorded; people see
  changes to their keys and groups, once Task 13 serves them)

**Interfaces:**

*Writing a change.* In `sekisho_store::audit::change`:
- `fn change_event<T: Serialize>(ctx: &AuditContext, event: &'static str,
  target: Target, before: Option<&T>, after: Option<&T>, now) ->
  AuditEvent`, and `async fn record_change<T: Serialize>(conn: &mut
  PgConnection, …the same…) -> Result<()>`, which writes it. A change of
  many rows collects its events and calls `record_many`.
- The states are the store's own types, made for this: `PersonRecord`,
  `GroupRecord`, `KeyRecord`, `AgentRecord`, `GrantRecord`,
  `BudgetRecord`, `ConnectorRecord`, `SigningKeyRecord`. Each names its
  fields one by one, never a whole row, so a column added later isn't
  recorded by accident. None has a password, hash, ciphertext, key or link
  token, client secret or connector config. Times that only show use
  (`last_sign_in_at`) and spend are left out.
- Lists someone else chooses the length of (identity provider groups, a
  key's models, entries and tools) go through `listed`. As a last guard,
  `insert_rows` replaces a `before` or `after` over 16,384 bytes of JSON
  with `{"dropped": true, "bytes": n}`, as it does for `details`.
- **A call that changes nothing writes no record:** marking an admin who
  is one, disabling twice, revoking a revoked key, suspending a suspended
  one, joining a group one is in, giving a level already held, asking
  again for a grant, refusing a refused one, the same link or description.
  Each function compares under the lock it already takes. A person's own
  changes (`/me/keys`) are recorded like an admin's.
- Store functions that write these events gain a trailing `ctx:
  &AuditContext`, as in Task 8; background work passes `system()`.

*Whom a record is about (D375; keys and groups decided by the owner,
2026-12-25, D377).* The actor is who did it. The target is:

| Change to | Target |
|---|---|
| A person or a local account | The person (`person`) |
| A person's key, by anyone | The key's owner (`person`); `details.key_id` and `details.key_name`; the row's environment is the key's |
| Who is in a group | One row per person who joined or left: the person; `details.group`, `details.change` (`joined`, `left`). For an agent, the agent |
| An agent, its link, levels, keys and grants | The agent (`agent`, its user ID, its name); a key in `details.key_id`; a level's subject in `details` |
| A group made or deleted, a budget, a connector, a signing key | Itself (`group`, `budget`, `connector`, `signing_key`) |

So a person finds what an admin did to their keys and groups among their
own records (Task 13), without the admin's address (D376). An admin finds
a key's changes by `details.key_id` (Task 13's `key` filter).

*Events.* New in `EVENTS` are marked **+**. `group.updated`,
`budget.updated`, `agent.deleted`, `key.rotated` and `key.limits_changed`
leave `EVENTS`: nothing writes them. The change that first does adds them
back.

| Event | Written by | Holds |
|---|---|---|
| `user.admin_granted`, `user.admin_revoked` | `set_admin` and the users `PATCH` | `details.via`: `api`, `setup` (the first admin) or `setup_link` |
| `user.disabled`, `user.enabled` | `set_disabled`; the agents' twin writes `agent.*` | Before and after |
| `user.updated` | `sign_in` and `confirm_identity`, in their transaction, when the identity provider's groups or email differ from those stored (a first sign-in that brings groups too) | Actor `system`: the identity provider changed it. Before and after: these can make someone an admin through `SEKISHO_ADMIN_GROUPS` |
| `user.offboarded` | `offboard` | `after` lists, through `listed`, the environments, entries and sources handed over, and Git mode; `details`: the new owner and the counts |
| `group.created`, `group.deleted` | `create_group`, `delete_group` | The name; at deletion the number of members, and one `group.members_changed` (`left`) per member |
| `group.members_changed` | `add_member`, `remove_member`, `delete_group` | As above; never the member list |
| `local_account.created` | `invite`, `admin_link` and `/setup`, when they make the account | |
| `local_account.password_reset` | `reset` | Beside Task 8's `session.ended` rows |
| `local_account.deleted` **+** | `delete` | Beside `user.disabled` |
| `local_account.password_set` **+** | The setup link's use, in `use_up`'s transaction | Actor `anonymous` with the client's address: holding the link proves nothing more |
| `local_account.admin_link_created` **+** | `sekisho admin-link` | Actor `system`; never the link |
| `key.created` | `create_key*` | `details.personal_connections` (D249), the limits in `after` |
| `key.suspended` **+**, `key.resumed` **+** | `suspend` | `details.by_admin` |
| `key.revoked` | `revoke_key`; `offboard`, one row per key, reason `offboarded` | |
| `agent.created`, `agent.updated` (description), `agent.disabled`, `agent.enabled`, `agent.linked`, `agent.unlinked` **+** | The agents functions | The entry linked, by its path |
| `agent_access.granted` **+**, `agent_access.taken` **+** | `grant_access`, `revoke_access` | `details`: the level, and the person or group |
| `agent_key.created`, `agent_key.suspended` **+**, `agent_key.resumed` **+**, `agent_key.revoked` | As for people's keys; `offboard` revokes those the person made, one row each, reason `offboarded` | The creator |
| `agent_key.rotated` | `rotate_agent_key`: one row, not also `agent_key.created` | `details`: the new key, the one it replaces and when that one ends, both creators |
| `tool_grant.requested`, `.approved`, `.refused`, `.revoked` | The grant functions, one row per tool | `details`: the grant's ID (as MCP call records name it, Task 7), the entry, the tool, and who asked |
| `tool_grant.stale` | `record_probe` and the catalog syncs, in their transaction: one row per grant | Actor `system`, or the admin who applies the sync |
| `tool.first_seen_read_only` | `record_probe`: **one row per probe and server**, the tools through `listed` with their count, so a server that renames its tools can't add a row for each | Target the server (`mcp_server`), actor `system` |
| `budget.created`, `budget.deleted`; `agent_budget.created`, `agent_budget.deleted` | `create_budget`, `delete_budget`: `agent_budget.*` whenever the budget's person is an agent, whichever route made it | The scope, limit and window |
| `connector.created`, `connector.updated`, `connector.deleted` | `api/connectors.rs`, through the writer | See below |
| `signing_key.rotated` | `rotate_signing_key`, when it makes a key | Key IDs and algorithms; actor `system` for the hourly check and the first key |

*Changes with no single transaction.*
- `Store::update_user` (admin mark and disabling) and `Store::update_agent`
  (link and description) each do a whole `PATCH` in one transaction and
  write a row per change; a `PATCH` that is refused changes nothing.
  `create_invited_account` makes the user and the setup link together;
  `reset_local_account` ends the sessions, deletes the Dex token and makes
  the link together (users, sessions, Dex tokens, links: the usual lock
  order).
- `local::reset` and `local::delete` still change Dex first. If the
  database then fails, the admin gets the error and tries again; deleting
  an absent password is fine, and that try records it.
- The setup link: `use_up` records the password; `set_admin` stays a
  transaction of its own and records the mark. Marking the user inside
  `use_up`'s would lock the link before the user, against `set_disabled`'s
  order.
- **Connectors live at Dex, so their records go through the bounded
  writer** (`submit`) once Dex has answered. `before` is read from Dex's
  list first; if that fails nothing is changed. `connector_deleted` still
  records the people's rows in its own transaction. As the view leaves out
  the config, an update that changed only a secret or an allowed group
  would look like no change: `details.config_replaced` is `true` on every
  update, and no key or value of the config is recorded.

*Log lines.* `agent_key.used`, `delegated_token.used` and `a2a.call` become
`debug`, target `audit`: the call records already name the credential, the
person and the agent. The four `key_limits.refused` lines keep their
fields (which environment, how many keys) as plain `warn` lines without the
target: the hook's two refusals are Task 5's records, and the store's two
are an admin's edit turned down as invalid, which changes nothing. The
rest go.

- [ ] **Step 1: Write the failing tests.**
  - Store, `admin_changes.rs`: one test per event family for the row, its
    actor, target, `before` and `after`;
    `a_rolled_back_change_leaves_no_row`;
    `a_change_that_changes_nothing_writes_nothing` (each case above);
    `an_admin_revoking_a_persons_key_targets_the_person`;
    `deleting_a_group_records_each_member`;
    `offboarding_records_each_key`;
    `idp_groups_that_change_are_recorded`;
    `one_probe_is_one_first_seen_row`; `a_huge_state_is_dropped_not_lost`;
    `no_secret_reaches_an_admin_record` (a local account, a setup link, a
    key, an agent key, a rotated signing key: their secrets' text and
    hashes are in no audit row).
  - Auth: `the_first_admin_is_recorded`, `a_setup_link_that_makes_an_admin_is_recorded`,
    `admin_link_is_recorded` (and the link itself is in no row).
  - Server: a connector created, updated with only a new client secret
    (`config_replaced`, the secret in no row) and deleted; a `PATCH` of
    both fields writes two rows and a refused one none.
  - Server, `audit_coverage.rs`, three checks. (1) It reads `api/mod.rs`
    with `include_str!`, takes each `.route(…)` to its closing
    parenthesis (many span lines), and finds every `post`, `put`, `patch`
    and `delete`. Each method and path must be in `AUDITED`
    (`api/audited.rs`), as its events, as a reason it writes none
    (`/api/v1/check/references` reads only) or as `Pending(10)`; an
    `{action}` route lists the events of all its actions; a table entry
    without a route fails too. (2) Every name in `EVENTS` is in `AUDITED`,
    or in a list beside it naming the code outside the routes that writes
    it (sign-in, probes, `/setup`, `admin-link`) or the task that will. So
    no event is left without a writer. (3) No `target: "audit"` is left in
    `crates/*/src` except the three `debug` lines and `audit/writer.rs`.
  - e2e `audit`: an admin revokes a person's key; the row targets the
    person and names the admin.
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement** in this order, compiling after each: core and
  `change.rs`; people, groups and local accounts; keys and budgets; agents,
  agent keys and grants; connectors and signing keys; log lines and
  coverage.
- [ ] **Step 4: Run** in WSL2: fmt, clippy, `cargo test --workspace` (the
  new parameters reach the hooks, mcp, cli and auth tests), then e2e
  `people` and `audit` once each. PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(audit): admin
  changes to people, keys, agents, budgets and sign-in, with before and
  after`.

**Left as it is:** when Dex has deleted a connector and the database then
fails, a second try gets 404, so the people who used it keep their sessions
until their next check at Dex. Older than this task; in the ledger.

---

