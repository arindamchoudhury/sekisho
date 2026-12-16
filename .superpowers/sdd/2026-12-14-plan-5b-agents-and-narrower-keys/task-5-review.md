# Task 5 review: the agents API, access, budgets and the CLI

### Spec Compliance

✅ on most of the brief, with three gaps (Important 1–3 below).

- ✅ Every route in the brief's table exists with the stated level (`api/mod.rs:170-203`). Admin-only routes (`POST`/`GET /agents`, `disable`, `enable`) sit in the admin router. The rest go through `levels()` (`api/agents.rs` in the diff, lines 1559-1577), which gives the same `NotFound` for a bad slug, a missing agent and an agent the caller holds nothing on. `a_stranger_gets_the_answer_for_an_agent_that_does_not_exist` compares status and body for all ten routes and would fail if that changed.
- ✅ Call is admin-only and Run/Manage need Manage (`changeable`, diff 1955-1967). A Run holder can't give or take anything. A level outside run/call/manage is 404 only after the existence check.
- ✅ Carried item (a): create, rotate and the other key actions check Run through `held()` with admin groups before the store is called (`agent_keys.rs`, diff 1376-1377 and 1415-1416).
- ✅ Carried item (b): `groups.rs:107-114` refuses an agent in a group named in `SEKISHO_ADMIN_GROUPS`. It compares exact strings, the same way `is_admin` does (`sekisho-core/src/access.rs:57`). `GroupName::parse` refuses respellings such as uppercase or a `connector/` prefix, so no other spelling of an admin group gets through. An agent can't hold IdP groups, and `add_member` is the only place in the code that writes `group_members`, which I checked by grep.
- ✅ Carried item (c): the key list uses `creator_standing`, which is `creator_keeps_key`, the same judgement as the gateway (diff 1323).
- ✅ Carried item (d) holds for agent names on every agents route. Important 2 is a leak through a different path.
- ✅ Key ids are scoped to the agent. A key that isn't the agent's gets 404 (`key.owner == standing.agent.id`, diff 1419-1422). Budget delete is scoped the same way (diff 2125-2128). An environment the caller can't use gets the same 422 as a missing one: the store returns both `agent` and `creator` errors together, and `refused()` puts `creator` first, so an environment neither the caller nor the agent may use doesn't leak through an `agent` error (checked in `sekisho-store/src/agent_keys.rs:91-115`). The 90-day default and maximum are enforced on the server's clock (store `validate`, and `expiry()` in the route).
- ✅ Suspend and resume by a non-admin use `set_suspended_by_owner`, so an admin's suspension can only be lifted by an admin (409, tested).
- ✅ `/me/agents` shows only the caller's own levels. Grants, groups and budgets are shown only to Manage holders and admins (tested).
- ✅ The CLI prints the token alone on stdout with the warning on stderr, enforces `--expires` at most 90d, and acts as the signed-in person.
- ✅ All six named tests exist. The docs say Call is "Nothing reads it yet". `--as`, narrower keys and read-only tools are not documented. `docs/README.md` links `agents.md`, the `api.md` table lists every new route, and every anchor I checked resolves.
- ❌ The PATCH `entry` link is not limited in any way: see Important 1. The brief does allow it, but it conflicts with D300 and with Task 6's rule.
- ❌ There is a name oracle on `PATCH entry` and one on agent budgets' `environment`: Important 2 and 3.
- ⚠️ I could not check from the diff whether the store-level audit for an agent key revoke fires through `revoke_key`. Task 4 claims it does; I didn't re-check.

### Strengths

- `levels()` is a single gate, and the 404 matrix test compares full bodies, including a malformed name. Removing a check would make it fail.
- `refused()` folds both the store's `NotFound` and its `creator` validation into `not_usable`. Because the store returns both field errors together, there is no ordering oracle between "agent can't use it" and "caller can't use it".
- Audit events fire only when a grant actually changed, never contain a token, and are tested for actor, subject and the absence of secrets. The thread-local capture design is sound.
- Suspend and resume reuse the existing admin and owner split, and rotation ignores the caller's clock.
- The docs are accurate, modest and clear about what Call does not do yet.

### Issues

#### Critical

None.

#### Important

**1. A Manager can link or unlink any A2A entry. Once Task 6 lands, unlinking reopens a Call-gated entry to everyone in its environments, and linking takes over another team's entry.** (`api/agents.rs` `patch`, diff 1861-1879; store `set_agent_link`, `sekisho-store/src/agents.rs:263-308`)

- **What's wrong.** The store only checks that the entry exists, is an A2A entry and isn't another agent's address. It doesn't check ownership, whether the entry is listed in an environment the Manager or the agent can use, or who made the current link. Plan 5b Task 6 (plan line 627) says an entry is callable "when the entry is unlinked, or the caller ... holds Call". So:
  - A Manager who sends `{"entry": null}` turns an admin-linked, Call-gated entry into one that every user of every environment listing it may call, with the agent working under its own access. That is the lending of access D300 reserves for admins, done in one PATCH by a non-admin. README line 108 promises the opposite.
  - A Manager who links their agent to another team's unlinked entry makes that entry serve only their agent's Call holders. That shuts its users out, and the caller token and audit then name the wrong agent.
- **Why it matters.** Linking decides who may call the agent, so it is the Call gate itself. Section 9.14 has Manage editing the A2A link (decided 2026-11-15), and D300 (decided 2026-12-06) never revisited that. This is a gap between two decisions, not a coding mistake, but this route is where it becomes exploitable once Task 6 lands.
- **How to fix.** This needs the owner's ruling before Task 6 (rules 5 and 6). Two options:
  - (a) Make `entry` changes admin-only, as Call is, and record it as a decision.
  - (b) Let a Manager link only an entry that is unlinked and that they own or that is listed in an environment both they and the agent can use, and never unlink an admin's link.
  Until then, (a) is the fail-closed choice.

**2. The 409 on `PATCH entry` names another agent to someone who may hold nothing on it.** (`sekisho-store/src/agents.rs:287-289`, passed through by `ApiError::from(StoreError::Conflict)`)

- **What's wrong.** The message is `that entry is already the address of the agent {holder}`. A Manager of `bot` who tries a few entry paths learns the names of agents they have no level on. The 422 for a missing entry against 200/409 for an existing one also lets them list catalog A2A entries.
- **Why it matters.** This is the existence oracle that carried item (d) rules out, reached through another route.
- **How to fix.** For non-admin callers, map the Conflict to a message that names no agent (for example "that entry is already another agent's address"). Better, settle this together with item 1: if linking becomes admin-only, the oracle goes away.

**3. `POST /agents/{name}/budgets` reveals which environments exist.** (diff 2081-2084 and 2089-2103; store `environment_id`, `sekisho-store/src/budgets.rs:135-144`)

- **What's wrong.** A non-admin Manager who sends `environment: "<guess>"` gets 422 `no environment named <guess>` when it doesn't exist and 201 when it does, whether or not they or the agent may use it. The test at `tests/agents.rs:1424` pins the 422 for a missing one.
- **Why it matters.** Everywhere else, Sekisho answers a missing environment and one you may not use the same way (`me.rs` `not_usable`: "so the answer reveals no environment's name"). This route lets any Manager enumerate environment names.
- **How to fix.** For non-admins, allow only an environment the agent can use (or the caller and the agent can both use). Answer anything else, missing ones included, with the same 422 (`not_usable`-style), and add a test like `a_key_for_an_environment_the_caller_cannot_use_is_refused`.

#### Minor

1. **A Manager can delete a budget an admin set on the agent** (`delete_budget`, diff 2116-2139). Section 9.14 gives Manage "budget", so this follows the design. Still, an admin's spend cap can be removed by a non-admin, while an admin's key suspension can't. Ask the owner whether to mirror `suspended_by_admin` (budgets an admin made can only be deleted by an admin), or document it in `agents.md`'s Budgets section.
2. **No audit event when an agent is put in a group.** Section 9.14's Audit bullet lists "putting agents in groups" as an admin change, and D345 maps those to `audit` events. `groups::add_member`/`remove_member` emit nothing for an agent member, although this is the one action that widens what an agent reaches. It's a two-line fix, or a note left for plan 6.
3. **`add_member` fails open on a store error** (`groups.rs:108`). `matches!(store.user(..).await, Ok(u) if u.agent)` treats any `Err` as "not an agent" and goes on. In practice `add_member` then fails too, but by the "fail closed" constraint, propagate errors other than `NotFound`.
4. **A PATCH that is refused can still have changed things** (diff 1859-1883). The link is written and audited before the description is validated, so `{entry: valid, description: 501 chars}` returns 422 with the link already changed. The comment "nothing has changed when it comes" is wrong for that order. Validate the description before any write.
5. **Some audit events fire when nothing changed.** `agent.linked` and `agent.described` fire on every PATCH that names the field, even with the same value, and `agent_key.suspended`/`resumed` fire on a key already in that state. Grants are careful about this; these are not.
6. **The CLI's `segment()` accepts `.` and `..`** (`commands/agents.rs`, diff 695-704). The url crate resolves dot segments, so `sekisho agents keys list ..` requests `GET /api/v1/keys`. Today nothing harmful is reachable: `act` and `rotate` list keys first, which fails. But the doc comment "refused when it could change the path" is false. Refuse names made only of dots, or require a leading `[a-z0-9]` to match `AgentName`.
7. **`--expires 90d` fails if the client clock is a few seconds ahead of the server's.** The CLI computes `now + 90d` locally and the server refuses anything past its own `now + 90d`. Either omit `expires_at` when the value equals the maximum, or clamp it.
8. **Run holders see environment names they may not use.** The agent's key list shows keys in every environment, including ones the caller can't use (for example a key an admin made). This is arguably inherent to Run, but worth a sentence in `agents.md` or a ruling.
9. **Agents can hold levels through a group.** The store refuses an agent as a `user` subject, but nothing stops a grant to a group an agent belongs to (for example `bots`), and `held()` would then count it for the agent. Nothing calls `held()` for an agent today, since sessions only. Tasks 6 and 9 must make `held()` (or its callers) return nothing for agent principals, as D341 requires. Likewise, if an operator later adds a group that already contains an agent to `SEKISHO_ADMIN_GROUPS`, `is_admin` doesn't know the user is an agent. Consider making both refuse agents at their source.
10. **One test case is promised but missing.** `run_holders_list_and_manage_an_agents_keys...` (`tests/agents.rs:1138`) says "A key of the agent's own other agent ... not these" but never makes a key for `other`. The ownership predicate is covered through the personal key, but add the cross-agent id the comment promises. The `other_key` assertion at line 1215 checks nothing useful.
11. **Process.** For the server, red-green was only a compile failure, and the CLI tests have no red run. The implementer says so plainly. Since a missing check would fail several tests, as I verified above, I accept this.
12. **`/me/spend` with an agent key omits the agent's person budgets.** It's documented and harmless, since charging is unchanged. "aren't in that list yet" suggests a plan for it; either name where it is planned or drop "yet".
13. **`held()` returns nothing for an IdP-refused admin, and a Call-only holder gets 403 on the key list.** Both are fail-closed and consistent with the brief. Acceptable.

### Assessment

**Needs fixes.** The routes, level checks, key scoping and docs are solid and well tested. Three things should be settled first:
- **The A2A link (Important 1).** A Manager can unlink an admin's A2A link, which bypasses D300 once Task 6 enforces Call, so it needs the owner's ruling before Task 6.
- **The 409's agent name (Important 2).** It names agents the caller holds nothing on.
- **The budget environment check (Important 3).** It lets any Manager enumerate environment names.
