# Plan 5b: agents and narrower keys against ACH, Obot and the standards

Research for plan 5b, done on **2026-12-14** under rule 7. Nothing here is
decided: each recommendation is marked **(proposal)** and needs the
user's call, or becomes **(our call)** when the plan records it.

**Read, not run.** Both clones were fetched first:

- **ACH** `ackstorm/ach` at **`e829b96`** (2026-12-14, `v1.3.32-1`),
  fast-forwarded from `a9d0384`; 53 commits after `d74fb3c`, the last
  commit the design cites.
- **Obot** `obot-platform/obot` at **`d8f648939`** (2026-12-11,
  `v0.29.0-29`). It was already current. It has 23 commits after
  `ab950ea6e`, the last commit the design cites, and they include
  `983270cfb` "feat: add agent identities" and `2119e72af` "feat: let
  agents act on behalf of users" (both 2026-12-01).

This builds on `agent-credentials.md`, `mcp-a2a-ach-obot-standards.md`,
`hacker-news-2026-12.md` (sections 3 and 5), `coding-tool-attribution.md`
and `agent-harness-policies.md`, and doesn't repeat them. **What's new:**
Obot now has general service accounts (section 1), which makes design
9.14's "How the others do it" out of date; ACH measured how LiteLLM's
narrowing fails (section 2); and five gaps in 9.14 (summary, end).

## Summary table

| Question | ACH `e829b96` | Obot `d8f648939` | For Sekisho, and why |
|---|---|---|---|
| 1. Service accounts | No agent object. A `KeyGrant` CR names a made-up person (an email that must sign in once by hand) and the Kubernetes ServiceAccounts that may exchange a pod token for a 15-minute JWT (1 min to 1 h). Only whoever can write `KeyGrant`s, a role bound to nobody, decides. Manual `ek_` keys never expire by default | **New since the design was written:** agent identities, a principal of their own. Only admins create agents and their keys. A creator is recorded but grants nothing. Keys are optional-expiry (no maximum), scoped, and revoked when the agent is deleted. Agents match no wildcard and no group | Keep 9.14. It's stricter than both: keys expire within 90 days, and a key dies with its creator's access. Update 9.14's "How the others do it" for Obot. Two fixes (proposals): offboarding should **revoke** the agent keys a leaver created, not leave them invalid; and an agent's membership must never count for admin groups or for Run, Call and Manage grants |
| 2. Narrower keys | No per-key narrowing. The environment is the unit ("give a workload its own Environment"). ACH measured LiteLLM: an empty list means *every* model and agent, key-level MCP limits are refused, and `mcp_tool_permissions` *grants* servers | Keys hold scopes (MCP, LLM, Skills) and `mcpServerIds` (vMCP IDs or `*`), intersected live with the owner's grants. Names are immutable IDs. Omitted means not granted, and an empty MCP list means no MCP. There's no per-key model or tool list. A key made in the UI gets `*` | Keep D155's intersection, checked live. Store **entry IDs and original tool names**, not display names or D257's prefixed tool names, which change when a second server of the same name arrives. Keep "no limit" and "empty list" apart in the schema and the API. A name that's gone matches nothing and shows as removed |
| 3. Tool grants | None. Tools are whatever the environment's servers serve. ACH pins LiteLLM's tool map to `{}` because it widens access | vMCP profiles: per component, `allowedTools` (nil = all, empty = none). Agents get only what a profile naming them grants. No annotations, no owner approval | D306 goes further than both (no counter-evidence). Take the read-only default from the **reviewed catalog's** tool definitions, never the live `tools/list`. Tie an approval to (agent, entry ID, tool name, definition digest). State that `--as` sessions get the agent's tool grants |
| 4. Caller token | Opt-in per backend (`BackendIdentityPolicy`): EdDSA, `typ: JWT`, `aud: mcp:<n>` / `a2a:<n>`, 120 s, `sub` = the key's owner's email, `groups`, `azp: ek:<env>` (audit only), no `jti`. It refuses consent audiences that ACH itself accepts | No signed token. Opt-in **unsigned** attribution headers, stripped from clients, which the backend must trust as gateway traffic. For on-behalf-of: separate `X-Obot-On-Behalf-Of-*` headers | Keep D266, which is stronger than both. **Gap:** `sub` is "the user ID", but in 5b the caller can be an agent (through its key) or a person running as one. Add the principal's kind, and `act` for `--as` (proposal) |
| 5. `--as` / agent+person token | No precedent. A key goes into a profile or `ACH_KEY` | No `--as`. On-behalf-of is the reverse (`sub` = user, `act.sub` = `agent:<id>`, 15 min, own issuer, fail-closed on `act`, everything re-checked per request). Claude sessions get user-owned scoped keys that expire with the session | Token exchange of the person's session token for a ≤1 h JWT with `sub` = the agent, `act.sub` = the person, `sid` = the person's session, and its own `typ` (proposal). Issued through `sekisho token`, so nothing is written to disk. It is refused everywhere except the gateway hooks unless a path opts in (Obot's lesson) |
| 6. Offboarding | IdP refusal stops every `ek_` the person owns, exchange keys included (#29). There's a daily re-check, and `admin keys revoke --owner`. Nothing happens to keys when a `KeyGrant`'s author leaves | Agents are independent of people. A departing admin's knowledge of agent keys they made is **not** handled. Deleting a user deletes their delegations | Sekisho's creator binding is better than both. But revoke on offboarding, as 9.1 does for the person's own keys, and tell the agent's remaining Run holders and Managers (proposal) |

## 1. Service accounts and agent identities

### ACH (`e829b96`)

- **No agent object.** An agent is a made-up person's email in a
  `KeyGrant` (`api/ach/v1alpha1/keygrant_types.go:22-46`). The grant names
  exact Environments and exact `<namespace>/<name>` ServiceAccounts, with
  no wildcards, and lists from different grants never combine (lines
  22-25; `docs/integrate/exchange-a-serviceaccount-token.md:26-29`).
- **Who may manage it:** whoever may write `KeyGrant`s. The chart's
  `<release>-keygrant-editor` role is "bound to nobody and is never
  aggregated into admin or edit", because writing one "is the power to act
  as Identity" (`keygrant_types.go:71-75`; exchange doc 44-70). ACH has
  nothing like Run, Call or Manage, and no admin API for grants (doc 42).
- **Issuing:** `POST /platform/keys/exchange` takes a pod-bound
  ServiceAccount token, checked by TokenReview or, in namespace scope, by
  the cluster's JWKS plus pod and ServiceAccount lookups. It returns a
  JWT (`aud: ach-ek`, `sub` = a stable `ekid_`) lasting
  `tokenTTL`: 15 min by default, between 1 min and 1 h (doc 74-99;
  `docs/integrate/trust-path.md:349-361`). The `ek_` stays inside ACH.
- **Agent access is bounded by people:** the made-up identity's teams must
  intersect the Environment's `authorizedTeams`, and it "must log in to
  ACH once by hand" (doc 30-34). That friction is what Sekisho's
  Sekisho-group membership avoids.
- **Manual keys** (`ek_`): one Environment, created by a person for an
  Environment they can use. `expires_at` is optional and **NULL is
  perpetual** (D-24: `internal/db/types_keys.go:90-91`;
  `internal/db/ek_resolve.go:10,53`). Expiry can't be changed after
  creation (`docs/using/keys-and-budgets.md:37-41`). Personal `pk_` keys
  slide over 7 days with an absolute cap of 90 days, "so an actively-abused
  pk_ would slide forever" without it (`internal/db/check_extend.go:23-30`).
- **"Invalid while the creator lacks access":** yes, for the owner.
  `EffectiveState` gives `invalid` when the owner lost the Environment or
  the IdP refused them (`internal/platformapi/envkeys/state.go:18-48`).
  `EkOwnerGate` re-checks on every request and recovers on its own
  (`trust-path.md:121-138`). Exchange keys are owned by the made-up
  identity, so the admin who wrote the grant is irrelevant.
- **Revocation:** removing a grant entry cuts access within 60 s (the
  resolver cache), then the operator revokes the key. Re-adding creates a
  new key with fresh spend history (doc 39-41). An issued JWT survives
  pod deletion until it expires (doc 158-163).
- **What went wrong:** a per-grant budget measured the same spend as the
  Environment's, so it was removed (`CHANGELOG.md:275`, #148). The
  signature had to be checked before the rate limiter, or anonymous
  callers could use up the TokenReview budget (`926f6e9`; doc 154-157).
  The audit actor lacked its namespace (`CHANGELOG.md:419`). Some IdP
  connectors never report a leaver, so `revoke --owner` stays the manual
  step (`references/known-gaps.md:21`). Roadmap: CI OIDC tokens
  exchanged the same way (`ROADMAP.md:24`, #46).

### Obot (`d8f648939`): changed since the design was written

- **Agent identities are a principal of their own**
  (`adr/2026-11-17-agent-identities.md`, accepted, PR #8616). Table
  `agents` holds a display name, a description, an immutable
  `CreatorUserID` that "grants nothing", and active, disabled or deleted
  states. It is soft-deleted, so IDs are never reused
  (`pkg/gateway/types/agent.go:25-48`; ADR 31, 64).
- **Who:** only administrators create agents and their keys. Read-Only
  Admins and auditors can view them (`docs/docs/security/agent-identities.md:30-51`).
  There's no delegated management role like Run or Manage.
- **Keys:** one `api_keys` table, with a CHECK that exactly one of
  `user_id` and `agent_id` is set, and prefix `oak1-<agent>-<key>-<secret>`
  (`pkg/gateway/types/apikeys.go:11-37`; ADR 35). Expiry is optional:
  "With neither, the key doesn't expire" (security doc 74-75). Rotation
  means create a new key, move, revoke the old one (doc 49). A key can
  be created for a disabled agent to prepare a rotation (doc 51).
- **Agents never match people's policies:** no agent wildcard. "All Obot
  Users" matches no agent, agents are in no group, and they're named only
  by ID (ADR 44; doc 94-103). Routes come from an allow-list, so a route
  added for users is closed to agents until someone adds it
  (`pkg/api/authz/agent.go:15-57`; ADR 37, 76).
- **Disable** refuses at once, open MCP sessions included. **Delete**
  revokes keys in the same transaction and keeps audit (doc 136-145).
- **What went wrong, from the ADR's departures (113-132):** the proposal
  defaulted omitted scopes to `MCPServerIDs: ["*"]` and LLM on; it shipped
  as "omitted isn't granted" (departure 1). Owner metadata granted nothing
  and was dropped (2). Per-profile agent configuration and agent-only
  OAuth grants were built, then removed as not worth their cost (4; ADR
  80-82). The `agents:*` wildcard was removed so granting is always
  deliberate (8).
- Obot still accepts that an agent's access may exceed its creator's
  (anyone the admin chooses), and on-behalf-of access "may reach things
  for a user that they can't reach themselves" (OBO ADR 69-73).

### Standards and others (only what's new)

- **Databricks:** only account and workspace admins create a service
  principal's OAuth secrets. There are at most 5 per principal, each at
  most **730 days**, and **a secret unused for 90 days is deleted**.
  Access tokens last 1 hour (docs.databricks.com, OAuth M2M, read
  2026-12-14). Service Principal User runs jobs as the principal, and
  Manager manages roles without inheriting User. Nothing bounds the
  principal by the user's own access (service-principals page).

### For Sekisho

- **Confirmed:** 90-day maximum, Run, Manage, admins-only Call, creator
  binding. Sekisho is stricter than ACH (perpetual `ek_`), Obot (no
  maximum) and Databricks (730 days).
- **Update 9.14's "How the others do it" (our call):** Obot (`983270cfb`)
  now has admin-created agent identities with their own keys, scopes
  intersected live, an immutable creator that grants nothing, and no
  wildcard or group membership for agents.
- **Proposal, agents in groups:** 9.14 lets admins put agents in Sekisho
  groups. Obot forbids agents in any group so that a policy written for
  people never reaches one. Sekisho should keep groups (they're how agents
  reach environments) but make three rules explicit, each with a test:
  1. An agent's membership never counts toward `SEKISHO_ADMIN_GROUPS`.
     Refuse adding an agent to a group named there.
  2. An agent's membership never counts when Run, Call or Manage is given
     to a group. 9.14 already says agents "can't hold access to other
     agents", but not how this is enforced.
  3. The UI shows which groups hold agents.
- **Proposal, rotation:** Run holders "rotate" (9.14). Make rotate =
  create a new key with the old one's environment, limits and budget, and
  set the old key to expire after an overlap the Run holder picks (at most
  24 h), so CI can switch without an outage. Neither ACH nor Obot has
  this. Both say to create, move, then revoke.
- **Proposal, unused keys:** flag, or expire, an agent key unused for 30
  to 90 days (Databricks deletes after 90). This is optional.

## 2. Keys narrower than their environment

### ACH

- **No per-key allow-list.** An `ek_` reaches its whole Environment. To
  narrow, make another Environment (exchange doc 35-38). The reason is
  measured, not chosen:
  - **LiteLLM key-level MCP limits are refused** unless the team itself
    lists the servers (`references/litellm-permission-model.md:28-38`).
  - **Empty means everything** for models and agents. Only `mcp_servers`
    fails closed, so ACH sends sentinels (`no-default-models`, a zero
    agent UUID) and refuses `null` (`litellm-permission-model.md:52-63`;
    `internal/litellm/types.go:130-145`).
  - **A narrowing field that grants:** LiteLLM's `mcp_tool_permissions`
    keys are added to the granted servers. A hand-made entry kept a
    server reachable after the operator removed it. That was a live
    incident (`litellm-permission-model.md:333-366`;
    `internal/litellm/shellteam.go:77-91`).
  - A key in both a team and an access group whose agent lists differ
    reached **every** agent (`litellm-permission-model.md:128-138`).
- Enforced at the forwarder (`EkOwnerGate`, then a pre-check per family)
  and in LiteLLM's teams.

### Obot

- `APIKeyScopes`: `canAccessLLMProxy`, `canAccessSkills`, `canAccessAPI`
  (user keys only) and `MCPServerIDs` (`apikeys.go:39-50`). There's **no
  per-key model list and no per-key tool list.** Models are narrowed by
  model access policies on the principal, tools by vMCP profiles.
- **Intersection, computed live:** "Effective access is computed live as
  the intersection of the key's scopes and the agent's current grants, so
  grant changes apply to existing keys" (ADR 36). For user keys: "If you
  lose access to an MCP server ... the API key can no longer connect"
  (`docs/docs/functionality/api-keys.md:179-187`).
- **Stored by immutable ID.** Creation checks that each ID exists and that
  the caller can read it. An unknown or unreadable ID is refused with 400
  (`pkg/gateway/server/apikey.go:70-108`; agent keys
  `pkg/gateway/client/apikey.go:373-388`). Since IDs are never reused,
  renames don't matter and a deleted entry matches nothing.
- **Empty vs. all:** omitted means not granted, an empty `mcpServerIds`
  means no MCP, and `*` means every vMCP granted **now or later**
  (reference 89-100). A key made in the UI gets `*` (security doc 47).
- Enforced in Obot's own authorizer per request, with a 15 s cache that
  still re-reads revocation, expiry and owner status (ADR 35).

### For Sekisho (design 9.5, D155)

- **Confirmed:** intersect with the environment, checked live, and refuse
  unknown names at creation. Both projects concur, and ACH shows why a
  narrowing field must never be able to grant.
- **Proposal, store stable identifiers:** design 9.5 says "a limit is a
  list of names". Store a model's ID, a catalog entry's ID (not its
  display `name@source`), and for tools the pair (entry ID, the
  server's original tool name), as Obot does (`pkg/vmcp/profiles.go:74-77`,
  "component-scoped original names"). Never store D257's prefixed tool
  name: it becomes `<name>-<source>-…` when a second server with the same
  name is added, which would silently drop or move a grant. Show
  current names in the UI and API.
- **Proposal, keep "no limit" and "nothing" apart:** a nullable column or
  a separate flag for "limited", and refuse an empty list in the API
  unless it is meant as "nothing". ACH (LiteLLM: empty = all) and Obot
  (`nil` = all vs `[]` = none, `apiclient/types/vmcp.go:121-126`, a field
  with no `omitempty` so the two stay apart) both had to engineer around
  this.
- **Proposal, removed entries:** a list item whose entry left the
  environment stays and matches nothing. The UI shows it as
  "removed", as Obot shows deleted agents (security doc 143). If the same
  entry comes back, the key reaches it again. Since it's the same
  reviewed entry, that's acceptable. A different entry with the same name
  never matches, because IDs differ.
- **No `*` for agent keys:** Obot's "now or later" wildcard contradicts
  D306's one-at-a-time grants. A person's key with no limits already means
  "the whole environment". An agent key gets no wildcard.
- **Hop:** keep design 9.5. `extAuthz` checks the model and server, and the
  tool list reaches `mcpAuthorization` through `extAuthz`'s answer. Plan 5
  already sends the per-caller server list (D256), so key limits only
  shrink it.

## 3. Tool-level grants and annotations

### ACH

- No tool allow-lists of its own, no tool annotations anywhere in the code
  (`git grep readOnlyHint` finds nothing), and no approvals. Environment
  `runtime.mcpServers` is server-level
  (`api/ach/v1alpha1/environment_types.go:41`).

### Obot

- **vMCP profiles** grant per component `allowedTools`: nil means all,
  `[]` means none, `*` means every enabled tool of the component
  (`apiclient/types/vmcp.go:102-126`; `pkg/vmcp/profiles.go:74-122`).
  Profiles add up. A shared vMCP with no profiles defaults to one profile,
  the admins group with all components
  (`apiclient/types/vmcp.go:338-349`).
- **For agents it's default-deny by naming:** an agent gets nothing until a
  profile names it by ID (ADR 52). It's not read-only by default, it reads
  no annotations (no hits for `readOnlyHint` in `pkg`, `apiclient`,
  `docs`), and it has no owner approval.
- On-behalf-of: "No tool narrowing": every tool the agent's profiles grant
  serves every user it acts for (OBO ADR 233-234).

### Standards

- The MCP specification's tool annotations are hints. Their defaults are
  `readOnlyHint: false` and `destructiveHint: true`, so a tool with no
  annotations counts as not read-only and destructive. This agrees with
  D306's "not marked read-only". Clients must not trust annotations from
  untrusted servers (already in 9.14).

### For Sekisho (D306)

- **Confirmed:** neither ACH nor Obot does what D306 does. Snap is still
  the only precedent (`hacker-news-2026-12.md` section 3).
- **Proposal, where the default comes from:** compute the read-only set
  from the tool definitions **in the catalog copy an admin applied** (plan
  3 pins entries and reviews updates), not from the live `tools/list`
  agentgateway sees. Otherwise a server that flips `readOnlyHint` to true
  widens every agent at once, which D306 forbids ("an annotation that
  changes after a grant doesn't widen it"), and a tool the server adds
  later would join the default unreviewed. A tool missing from the
  reviewed copy is not granted to agents.
- **Proposal, what an approval binds to:** (agent, entry ID, original tool
  name, digest of the reviewed definition). If an applied update changes
  the definition (description, schema, annotations), the grant stays but
  shows "changed since approval". For tools that aren't read-only,
  approval is asked again. This guards against a tool definition changing
  after approval, which no one else covers.
- **Proposal, where it applies:** agent keys **and** `--as` sessions (see
  section 5). A person's own keys and sessions are not affected.

## 4. Caller identity sent to a called agent

### ACH

- `BackendIdentityPolicy` turns a JWT on per `/mcp/<name>` or
  `/a2a/<name>`. Without one, ACH strips `Authorization` and sends nothing
  (`api/ach/v1alpha1/backendidentitypolicy_types.go:30-57`).
- Claims (`docs/reference/jwt.md:7-32`): `alg EdDSA`, `typ JWT`, `iss` =
  ACH's URL, `sub` = **the calling key's owner email**, `email`,
  `groups` (the caller's teams that grant this target), opt-in `teams`,
  `azp: ek:<env>` "for audit, grants nothing", `aud` = `mcp:<n>` or
  `a2a:<n>`, `exp` = `iat + 120`, **no `nbf`, no `jti`**, and a minted
  token per request with no refresh (`trust-path.md:160-175`).
- For an exchange key, `sub` is the made-up identity, so the backend can't
  tell an agent from a person.
- It refuses consent audiences that ACH accepts itself (`ach`, `ach-ek`,
  `mcp:`, `a2a:`): `backendidentitypolicy_types.go:119`.
- Group revocation lags up to 180 s (`jwt.md:49-50`).

### Obot

- **No signed token.** Opt-in **unsigned** attribution headers, per
  component (`injectObotHeaders`). Obot strips client copies, and a
  backend "must restrict access to trusted gateway traffic before relying
  on these headers" (`adr/2026-10-27-mcp-attribution-headers.md:24-55`).
  Acting on behalf of a user, it adds `X-Obot-On-Behalf-Of-User-Id`,
  `-Name` and `-Email`, which can't be selected alone or sent by clients
  (OBO ADR 235-240).

### For Sekisho (D247, D266, D327)

- **Confirmed:** Sekisho's caller token is stronger than both. It has its
  own `typ` (`sekisho-caller+jwt`), `aud` = the entry's URL, `jti`,
  `env`, `key`, 120 s, and no email (`crates/sekisho-core/src/caller_token.rs:15-48`).
- **Gap (proposal):** `CallerClaims.sub` is documented as "the person's
  user ID". In plan 5b a caller can also be:
  1. an **agent**, using its own key against an entry that isn't linked
     (environment access only);
  2. a **person running as an agent** (`--as`).

  Add `sekisho_kind: "user" | "agent"` (or encode `sub` as `agent:<id>`,
  as Obot does: ADR 29), and `act: {"sub": "<user id>"}` when a person
  runs as an agent (RFC 8693 §4.1). Otherwise a linked agent that keys
  memory by `sub` (D301's guidance) mixes an agent's work with a
  person's, or files a person's `--as` work under the agent.
- **Gap (needs the user's call):** 9.14 says agents can't hold Call. So
  can a person running `--as` agent A call linked agent B? Two options:
  - Call is checked on the person (`act`), and B's token names A in `sub`
    and the person in `act`. This keeps "Run never reaches further than
    the person's own access".
  - Refused: no agent, and no session as an agent, calls a linked agent
    in release 1.

  The first is more useful. The second is simpler. 9.14 is silent.

## 5. Starting a coding tool as an agent (`sekisho use --as <agent>`)

### ACH and Obot

- **ACH:** no precedent. A machine runs with an `ek_` in a profile or
  `ACH_KEY` (`docs/using/sign-in.md:95-113`). Its exchange JWT is for pods,
  not people.
- **Obot:** no "as an agent" for people. Two related patterns:
  - **On-behalf-of** (the reverse direction): `sub` = the user, `act.sub`
    = `agent:<id>`, `obot_delegation_id`, `api_key_id`, `aud` = Obot's
    URL, at most 15 min, no refresh, minted again from the delegation
    (`docs/docs/reference/agent-identities.md:318-354`; OBO ADR 141-160).
    Its safeguards carry over:
    - **fail closed on `act`**: every path refuses a token with `act`
      unless it opts in, because a check that reads only `sub` would take
      it for the user;
    - **its own issuer** (`<url>/agent-delegation`), so a replica without
      the feature refuses it;
    - **every request re-checks** the delegation, the agent, the user, the
      profile match and the key, with nothing cached (OBO ADR 259-263).
  - **Claude sessions:** a scoped key per session, owned by the user,
    created to expire with the session and revoked when its scope empties
    (`pkg/gateway/client/claude.go:55-60`;
    `pkg/api/handlers/claudeconfig.go:193-206`).

### Standards and vendors

- **RFC 8693:**
  - §4.1 `act` names "the acting party to whom authority has been
    delegated". `sub` is the principal whose authority is used.
  - Only the current actor counts for access control. Nested `act` is
    informational.
  - §4.4 `may_act` says who may act for a subject.
  - The exchange takes a `subject_token` and an optional `actor_token`.
- **RFC 9068** (JWT access tokens):
  - `typ: at+jwt`;
  - required `iss`, `exp`, `aud`, `sub`, `client_id`, `iat`, `jti`;
  - resource servers must check `typ`.
- **Google Cloud, service-account impersonation:**
  - `generateAccessToken` needs `roles/iam.serviceAccountTokenCreator` on
    the service account;
  - the token lasts 1 h by default, 12 h at most, and only with the org
    policy `constraints/iam.allowServiceAccountCredentialLifetimeExtension`;
  - the token names only the service account. Audit logs carry the human
    in `authenticationInfo.serviceAccountDelegationInfo[].firstPartyPrincipal.principalEmail`;
  - some services (App Engine, GKE) don't log the creator;
  - nothing ends the token when the person's session ends.

  (docs.cloud.google.com, short-lived credentials and audit-log examples,
  read 2026-12-14.)
- **Databricks:**
  - OAuth M2M is client credentials with a secret of up to 730 days and
    1 h tokens;
  - a Service Principal User "runs jobs as" the principal;
  - only workspace admins holding that role create tokens for a principal;
  - nothing ties a token to a person's session.

### Recommendation (proposal)

Better than both vendors on two counts: the token names the person, not
only the log, and it ends with the person's session.

- **How it's issued:** `sekisho use --as <agent>` writes the same
  credential-helper command as today, with `--as <agent>`. No token goes
  into a config file (9.5). `sekisho token --as <agent>` calls Sekisho's
  existing RFC 8693 exchange (D281, `subject_token.rs`):
  - `subject_token` = the person's session token, which proves who they
    are and carries `sid`;
  - the agent named in a Sekisho parameter. RFC 8693 has no standard field
    for "become this subject", and Google uses its own API too;
  - client authentication as for D281.
- **Token:** a JWT signed with the session keys (ES384 after D327):
  - `typ: sekisho-as+jwt`, distinct from session and caller tokens;
  - `iss`;
  - `sub` = the agent's ID, with `sekisho_kind: agent`;
  - `act: {"sub": "<user id>"}`;
  - `sid` = the **person's** session;
  - `client_id`, `aud` = `sekisho` (or one MCP resource, as D252 has);
  - `iat`, `jti`;
  - `exp` = min(now + 1 h, the session's end).

  That's RFC 9068's claim set, with Sekisho's own `typ` as plan 5 did
  (D266).
- **Checked on every request by `extAuthz`:**
  - the person's session is live (`sid`), so ending the session or
    offboarding stops it within the stream-end bound of 2 s;
  - the person is enabled and holds Run on the agent;
  - the agent is active;
  - the environment is one **both** may use (D158).

  The cache gets the same notifications as keys.
- **Fail closed (Obot's lesson):** every path that reads a Sekisho token
  refuses `typ: sekisho-as+jwt`, or a token with `act`, unless it opts in.
  Only the gateway hooks and the MCP and A2A routes opt in. Never the
  admin API, key creation, or `sekisho connections`. So an `--as` session
  can't mint keys for the agent, change it, or connect accounts as it.
  Tests cover each authenticator.
- **Grants:** the agent's tool grants (D306) and model access apply. The
  person's own connected accounts are not used: the agent has none in
  release 1, and Obot keeps a user's setup through an agent apart from
  their own (OBO ADR 188-195).
- **Spend and audit:**
  - spend is charged to the agent, as 9.14 says for its model calls;
  - audit records the agent, the person (`act`) and the session;
  - reports can filter by "person acting as agent", as Obot's
    `include_on_behalf_of` does.
  - Open, for the user: should a person's own budget also cap their
    `--as` spend? Obot counts on-behalf-of work only against the agent
    (OBO ADR 221-222).
- **Why not a short-lived agent key:** Obot's Claude-session pattern
  creates a key row per session. It names only one principal and needs
  cleanup. A JWT tied to `sid` needs neither, and leaves nothing to
  revoke.

## 6. Offboarding

- **ACH:**
  - an IdP refusal stops every `ek_` the user owns, exchange keys included,
    until they sign in again;
  - owners of keys used in the last 7 days are re-checked daily
    (`CHANGELOG.md:815-829`, #29);
  - `ach-cli admin keys revoke --owner <email>` is the offboarding step for
    connectors that never report a leaver (`cmd/ach-cli/cmd/admin.go:614-630`;
    `references/known-gaps.md:21`);
  - removing someone from `keygrant-editor` changes nothing for issued
    exchange keys. They belong to the made-up identity.
- **Obot:**
  - an agent is "independent of people: changing or deleting [its creator]
    doesn't change the agent" (security doc 22);
  - only admins issue agent keys, so an admin who leaves keeps any key
    secret they copied, and nothing records which admin issued a key except
    the admin change audit (ADR 68);
  - deleting or disabling a user ends their on-behalf-of delegations (OBO
    ADR 332-336).
- **For Sekisho:**
  - **Confirmed:** the creator binding (9.14) closes the gap both leave
    open: a leaver's copy of an agent key dies with their access.
  - **Gap (proposal):** design 9.1 has offboarding **revoke** a person's
    own environment keys, but 9.14 only makes the agent keys they created
    **invalid**. Invalid is reversible: the key works again once access
    returns, and offboarded users are disabled, not deleted. The leaver
    saw those secrets, so offboarding should **revoke** them too, as ACH's
    `--owner` does. Keep `invalid` for a creator who merely loses Run or
    the environment for a while (moving teams).
  - **Proposal:** the offboarding page lists each agent whose keys it
    revokes, and Sekisho tells that agent's remaining Run holders and
    Managers (an account event, D274), since a CI job will start failing.
    Offer no "transfer the key's creator" action: the secret is known to
    the leaver, so the fix is a new key, as 9.14 says.
  - Approvals of destructive tools (D306) given by a catalog entry's owner
    who leaves stay valid. The entry passes to the new owner at
    offboarding (9.1). Audit keeps who approved.

## 7. OWASP ASI03 and agent identity guidance

ASI03 (identity and privilege abuse) was already weighed in 9.14 on
2026-11-15. Nothing read here changes a recommendation. It supports
three of the proposals above: short-lived credentials tied to a session
(section 5), no privilege inherited through an agent (D158), and
distinct, attributable agent identities (the `sekisho_kind` and `act`
claims, section 4).

## Where design 9.14 looks wrong or incomplete

1. **"How the others do it" is out of date for Obot:** Obot `983270cfb`
   (2026-12-01) has general agent identities. The line "there is no
   general service account" no longer holds.
2. **Offboarding leaves agent keys invalid, not revoked,** although 9.1
   revokes the leaver's own keys and the leaver knows both kinds of
   secret (section 6).
3. **The caller token can't say an agent called** or that a person ran as
   one. `sub` is defined as a user ID (section 4).
4. **`--as` and Call are unspecified:** whose Call is checked when a
   person running as an agent calls a linked agent (section 4).
5. **Agents in Sekisho groups:** no stated rule that an agent's
   membership never counts toward admin groups or group grants of Run,
   Call and Manage (section 1).
6. **D155 "a list of names":** it should be stable IDs and original tool
   names, because D257's prefixes change, and "no limit" must stay apart
   from "empty" (section 2).
7. **D306's default must come from the reviewed catalog copy,** not live
   tool lists, or a server can widen agents itself (section 3).

## Sources

All read on 2026-12-14. ACH and Obot were read in the local clones at the
commits above. Web pages:

- Google Cloud:
  - [Create short-lived credentials (direct)](https://docs.cloud.google.com/iam/docs/create-short-lived-credentials-direct)
  - [Audit log examples for service accounts](https://docs.cloud.google.com/iam/docs/audit-logging/examples-service-accounts)
- Databricks:
  - [OAuth M2M](https://docs.databricks.com/aws/en/dev-tools/auth/oauth-m2m)
  - [Service principals](https://docs.databricks.com/aws/en/admin/users-groups/service-principals)
- RFC 8693 §§2.1, 4.1, 4.4; RFC 9068 §§2.1, 2.2, 4; MCP tool annotations
  (2025-11-25 schema defaults). These were cited from the texts already
  used in `mcp-a2a-ach-obot-standards.md` and not fetched again.
- Sekisho:
  - design 9.1, 9.5, 9.8, 9.14 and section 14;
  - `crates/sekisho-core/src/{session_token,caller_token,subject_token}.rs`.
