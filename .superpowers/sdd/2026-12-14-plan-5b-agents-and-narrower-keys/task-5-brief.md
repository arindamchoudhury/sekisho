### Task 5: The agents API, access, budgets and the CLI

Admins create agents; Run, Manage and Call holders act within their level.

**Files:**
- Create: `crates/sekisho-server/src/api/{agents,agent_keys}.rs`,
  `crates/sekisho-cli/src/commands/agents.rs`, `docs/agents.md`
- Modify: `crates/sekisho-server/src/api/{mod,me,budgets,users,groups}.rs`,
  `crates/sekisho-server/src/app.rs`, `crates/sekisho-cli/src/{lib,commands}.rs`
- Test: `crates/sekisho-server/tests/agents.rs`,
  `crates/sekisho-cli/tests/agents.rs`
- Docs: `docs/agents.md` (new: what an agent is, Run, Call, Manage, keys,
  budgets, groups, offboarding), `docs/api.md` (routes), `docs/README.md`,
  `docs/budgets-and-spend.md` (budgets on an agent; work done when called is
  charged to the agent), `docs/cli.md` (`sekisho agents`),
  `docs/people-and-sign-in.md` (agents in groups)

**Interfaces** (all under `/api/v1`; bodies and answers JSON like the
others; the server computes a caller's levels with `agents::held` and the
admin groups):

| Route | Who | Does |
|---|---|---|
| `POST /agents` `{name, description}` | admin | creates an agent |
| `GET /agents` | admin | all agents, with their grants, link, groups and disabled flag |
| `GET /me/agents` | anyone signed in | agents the caller holds a level on, each with the levels (never other people's grants) |
| `GET /agents/{name}` | any level or admin | one agent (grants only for Manage holders and admins) |
| `PATCH /agents/{name}` `{description?, entry?}` | Manage or admin | description and the A2A link (`"a2a-agents/<source>/<name>"` or `null`) |
| `POST /agents/{name}/disable`, `/enable` | admin | disables an agent: its keys become `invalid` (the owner is disabled) |
| `PUT /agents/{name}/access/{level}` `{user?, group?}`, `DELETE` | `run`, `manage`: Manage or admin; `call`: admin only (D300) | gives or takes a level. A user that is an agent is refused. A Manager can't give a level to themselves they don't hold, since they hold Manage |
| `POST /agents/{name}/keys` `{environment, name, expires_at}` | Run or admin | `create_agent_key` with the caller as creator; the token is shown once |
| `GET /agents/{name}/keys` | Run or Manage or admin | the agent's keys: state, creator, expiry |
| `POST /agents/{name}/keys/{id}/{suspend\|resume\|revoke\|rotate}` | Run or admin | as keys do; `rotate` takes `{name, expires_at}` and answers with the new token |
| `POST /agents/{name}/budgets`, `DELETE /agents/{name}/budgets/{id}` | Manage or admin | budgets whose person is the agent, across all environments or within one (the body is `/budgets`'s without `person`) |

Group membership of an agent uses the existing groups routes (admin only);
those routes refuse an agent as a member of a group named in
`SEKISHO_ADMIN_GROUPS`. CLI: `sekisho agents list [--json]`, `sekisho
agents keys create <agent> <env> --name <n> [--expires 30d]` (default and
maximum 90d), `keys list <agent>`, `keys rotate <agent> <key> --name <n>`,
`keys revoke|suspend|resume <agent> <key>`; each acts as the signed-in
person.

- [ ] **Step 1: Write the failing API tests** (the server test harness as
  in `tests/people.rs`): one per row above for the allowed and the refused
  caller (a Manager can't give Call: 403; a Run holder can't give Run: 403;
  a stranger gets 404 for an agent they hold nothing on, the same as for a
  name that doesn't exist); `a_manager_cannot_widen_what_an_agent_reaches`
  (no route lets a non-admin give an agent an environment or group);
  `an_agent_cannot_be_added_to_an_admin_group`; `a_key_for_an_environment_
  the_caller_cannot_use_is_refused`; `a_budget_on_an_agent_stops_its_
  model_calls` (store-level: the payer's budgets include it);
  `me_agents_shows_only_the_callers_own_levels`; `a_disabled_agent_is_
  shown_as_disabled_and_its_keys_as_invalid`.
- [ ] **Step 2: Run** `cargo test -p sekisho-server` in WSL2: FAIL.
- [ ] **Step 3: Implement** the routes with one helper
  `levels(state, caller, agent) -> BTreeSet<AgentLevel>` (a caller with no
  level and no admin gets the not-found answer); the CLI mirrors the keys
  commands (`commands/keys.rs`) and prints the token once to stdout with
  the warning on stderr. Add `tracing` `audit` events for each grant, take,
  disable and enable (D345).
- [ ] **Step 4: Run** the tests: PASS. Write the docs (one new page and the
  edits above), from the code as built.
- [ ] **Step 5:** fmt, clippy, `cargo test -p sekisho-server -p
  sekisho-cli`. Ask, then commit `feat(api): agents, who may run, call and
  manage them, and their budgets`.

---

