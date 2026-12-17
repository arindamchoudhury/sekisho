# Plan 5b: Agents and Narrower Keys — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **Who does what (the owner's rule, 2026-12-14):** every task below is
> done by a **Sonnet 5.5 subagent at high effort** (`model: "sonnet"`,
> `effort: "high"` on every Agent call). Any research a task finds it
> needs is done by an **Opus 5.5 subagent at high effort** (`model:
> "opus"`, `effort: "high"`). The orchestrator (the session that runs this
> plan) gives each task agent the task's text, Global Constraints, Review
> Focus and the research notes it names; checks the result in the code
> (never from the agent's report) before ticking a box; and asks the user
> before every commit. Task agents never commit.

**Goal:** Admins create agents: service accounts with identities, keys,
spend and access of their own, that people may Run, Call or Manage. Any
environment key can be narrower than its environment, and an agent's keys
start read-only. First, session, endpoint and caller tokens move to ES384
and the gateway offers the hybrid post-quantum key exchange first.

**Architecture:**
- **An agent is a `users` row of kind `agent`** plus an `agents` row (name,
  description, A2A link). Keys, groups, budgets, spend and the hooks' payer
  work on it unchanged; what an agent must never be (an admin, an owner, a
  signed-in person, a holder of agent access) is enforced in the store.
- **Agent keys are environment keys** owned by the agent, each recording the
  person who created it. The hooks refuse the key while that person lacks
  Run, can't use its environment or is disabled; offboarding revokes it.
- **Narrowing happens where the traffic is checked.** `extAuthz` refuses a
  model or an A2A agent outside a key's lists and, for MCP, writes one more
  header (`x-sekisho-mcp-tools`) that a single `require` rule in
  `mcpAuthorization` reads. The rule is the same on every route, so the
  gateway config doesn't grow with keys, agents or grants.
- **Read-only comes from Sekisho's own probes,** which store each
  no-sign-in server's tool definitions; a one-way ratchet keeps a tool that
  was ever not read-only out of the default. Every other tool is granted to
  an agent one at a time, approved by its entry's owner, and tied to the
  definition approved.

**Tech Stack:** Rust 1.100 (edition 2024), axum, sqlx and PostgreSQL 19,
`jsonwebtoken` 11.1.0 with `p384` 0.13.1 (ES384), agentgateway v1.8.1 (our
fork), the existing crates.

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`
sections 9.1, 9.5, 9.14 and 10 (4.5, 8, 9.6, 9.8, 9.11 apply), and
decisions D155, D256, D266, D290, D300, D301, D306, D327, D331 and
D334–D348 (this plan's). Research for this plan, written 2026-12-14:
`.private/research/plan-5b-agents-ach-obot.md`,
`plan-5b-es384-and-pq-tls.md`, `plan-5b-key-limits-and-readonly.md`.
Earlier: `agent-credentials.md`, `hacker-news-2026-12.md` (sections 3, 5).

---

## What ACH, Obot and the standards say (rule 7)

Read on 2026-12-14 after fetching both: ACH `e829b96` (later `56d1965`) and
Obot `d8f648939`. Read, never run. Obot has gained general service
accounts since the design was written (`983270cfb`, ADR
`adr/2026-11-17-agent-identities.md`), so 9.14's "How the others do it" is
corrected in the design. Details, sources and line numbers are in the
three research notes.

| Question | ACH | Obot | Sekisho, and why |
|---|---|---|---|
| What an agent is | No object: a made-up person in a `KeyGrant`, who must sign in once by hand; pods swap a Kubernetes token for a 15-minute JWT | A principal of its own (`agents`); only admins create agents and keys; the creator grants nothing; agents match no wildcard or group | A principal of its own, **with people who may Run, Call and Manage it** and groups that give it environments (D334, D335) |
| Key lifetime | `ek_` keys never expire by default and the expiry can't change | No maximum | At most 90 days, rotated by a Run holder with a 24 h overlap (D336) |
| Key outliving its maker | Yes | Yes: an admin who leaves keeps the agent keys they copied | The key is invalid while its creator lacks Run or can't use the environment, and offboarding **revokes** it (D336) |
| Narrower keys | None: one Environment per workload | Scopes and server IDs (immutable), intersected live; omitted means none | Lists of models, MCP servers and tools, intersected live. IDs, not names; `NULL` is "no limit" and `[]` is "nothing". LiteLLM's empty-list-means-everything and tool maps that grant servers are ACH's measured failures (D337) |
| Tool defaults | Pins LiteLLM's tool map to `{}` | `allowedTools` per component, nil = all | Agents see only read-only tools until each other tool is granted and its owner approves, tied to the definition approved. Neither reads annotations (D339, D340) |
| Caller identity | Opt-in EdDSA token, `sub` = key owner's email, no `jti` | Unsigned headers | D266's signed token, now with the caller's kind and, for `--as`, an RFC 8693 `act` (D341) |
| Acting as an agent | A key in a profile | `sub` = user, `act` = agent (the reverse) | `sub` = agent, `act.sub` = person, for at most the person's session, re-checked on every request, accepted only where opted in (D342). Google's impersonation tokens name only the account and outlive the person's access |
| A leaver | IdP refusal stops the owner's keys; `revoke --owner` | Agents are independent of people; a leaver's copies live on | Offboarding revokes the keys the person created and says who else Runs and Manages each agent |

## Decisions this plan records

Written into the design (9.14, 9.5, 9.1, 10 and section 14) and
`decisions.tsv` when this plan was written. **(our call)** unless said.

| # | Decision |
|---|---|
| D334 | An agent is a `users` row with `kind = 'agent'` plus an `agents` row. It has no Dex identity, is never an admin, owns no environment, catalog entry or source, can't hold access to agents, and is listed apart from people |
| D335 | Run, Call and Manage are rows in `agent_access` for a user or a group name (a Sekisho group or `<connector>/<group>`); admins hold all three; only admins write Call rows (D300, the owner's); only admins put agents in groups |
| D336 | An agent key records its creator, expires within 90 days, never uses personal connections, is invalid while the creator lacks Run, can't use its environment or is disabled, and is **revoked** (not just invalid) when the creator is offboarded. A rotation makes a new key with the old one's limits and ends the old one within 24 h. This changes 9.14's "become invalid" |
| D337 | A key's limits: `models`, `entries` (MCP and A2A entry IDs) and per-entry tool lists, in the store and API as IDs and original tool names. `NULL` = no limit; an empty list = nothing; a name that vanished matches nothing. Edits past 64 KiB of header are refused. Errors: model 404 `model_not_found`, A2A 404 "no such agent", MCP -32602 from the gateway |
| D338 | `extAuthz` writes `x-sekisho-mcp-tools` (`,*,`, or `<target>/*` and `<target>/<tool>` tokens, or `,,`); one `require` rule on every inner route reads it; `sekisho`'s own tools apply the same scope themselves |
| D339 | An agent key reaches the environment's tools that are read-only, or granted to the agent. Read-only = `readOnlyHint` true and `destructiveHint` not true, as Sekisho's own probes saw it for a server that needs no sign-in; unknown means not read-only; a ratchet keeps a tool once seen not read-only out of the default (a tool first seen read-only joins it, with an event). An A2A entry counts as one non-read-only tool |
| D340 | Every grant of a tool to an agent needs the approval of the entry's owner (or an admin), since every grant is of a non-read-only tool (D306). A grant is tied to the digest of the tool's definition it was approved for; if a later probe sees another, the grant stops working until it is approved again |
| D341 | The caller token gains `kind` (`person` or `agent`) and, for a person acting as an agent, `act.sub`. Linked agents always get it. An agent (key or `--as`) holds no Call, so a linked agent refuses it |
| D342 | `sekisho token --as <agent>` and `sekisho run --as <agent>`: the CLI exchanges the person's session for a token with `sub` = the agent, `act.sub` = the person, `sid`, one environment, at most an hour and never past the session, with a `typ` of its own. Every request re-checks the session, Run, both parties' use of the environment and the agent's rules; no other path takes it |
| D343 | ES384 details: stay on jsonwebtoken 11.1.0 and `p384` 0.13.1; a bounded cache of verified tokens absorbs the cost; every replica must be upgraded before the first ES384 key exists (an old binary can't read it); agents that pinned `EdDSA` change at the switch (the docs say so) |
| D344 | The hybrid is proven by a ClientHello recorder in `sekisho-mock-model`: it shows the gateway **offers** X25519MLKEM768 first with a key share, which is all the server's choice leaves for a client to control. A literal negotiated-group check (`openssl s_server`) is left unless the owner asks |
| D345 | Audit is plan 6's; this plan emits a `tracing` event named `audit` at each point 9.14 says audit records (an agent's key use with its creator, the caller of a call, grants, approvals, a tool first seen read-only), so plan 6 turns them into records |
| D346 | The read-only default and grants are enforced in `extAuthz`'s header and in `sekisho`'s own tools and A2A routes, not only in `mcpAuthorization`: an agent can't reach a tool through `ask_*` or an A2A route it isn't granted |
| D348 | How the read-only default is built (our call, 2026-12-17, from Task 8): a tool is read-only only when `readOnlyHint` is true and `destructiveHint` is absent or false; anonymous probes of servers that need no sign-in; a moved URL resets approved MCP grants; an unlinked A2A entry needs a fresh `*` grant and a linked one is never callable by an agent; an approval binds the digest current when written unless the approver names the digest they read; a requester can't approve their own request unless an admin |

## Global Constraints

Values from the design, and rules for this plan. Every task includes them.

- **No one gets more access through an agent (decided).** Run never
  reaches past the person's own access. Only admins put agents in groups
  and give Call. An agent can't sign in, can't be an admin, can't own
  environments, entries or sources and can't hold access to agents.
- **Fail closed, always.** A key, grant, list or probe result Sekisho
  can't read or check refuses the request; it never widens. `NULL` and
  `[]` mean different things everywhere (D337). Nothing treats an empty
  list as "all".
- **A Sekisho token never reaches an MCP server, an agent or a model
  provider.** The new header `x-sekisho-mcp-tools` is removed from every
  upstream request and from client requests (as `x-sekisho-mcp`).
- **Agents start read-only (D306, the owner's).** The control is the grant.
  An annotation that changes later never widens anything (D339, D340).
- **Only its own tokens (plan 5, D252).** A delegated (`--as`) token is
  accepted only where a path opts in (D342); every other verifier refuses
  its `typ`.
- **Money is integer micro-USD.** An agent's model calls are charged to the
  agent, including work done when it is called (D300's note).
- **Signing:** ES384 keys, the algorithm taken from the stored key and
  never from a token's header (RFC 8725). `Debug` output and errors never
  show a seed, a token or a secret.
- **Migrations 0001–0020 never change.** This plan adds 0021 (signing key
  algorithms), 0022 (agents), 0023 (agent keys), 0024 (key limits) and
  0025 (tool probes and grants).
- **Names:** crates `sekisho-*`, variables `SEKISHO_*`, headers
  `x-sekisho-*`, key tokens `sek_<id>_<secret>`. LF line endings.
- **Dependencies:** a new crate version must be at least 14 days old.
  `p384` 0.13.1 is already in `Cargo.lock` through `jsonwebtoken`. After
  any change to `Cargo.lock`, run `bash
  .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since
  HEAD` and apply the pins it prints. The fork's agentgateway build is the
  only other exception (D246, D288, D310).
- **Test first. Test in WSL2** (the owner's rule): copy the checkout with
  `rsync` to `~/sekisho` and run there (`docs/testing-on-wsl.md`; in WSL set
  `DOCKER_CONFIG` to a directory holding `{}`). Before each commit,
  `cargo test -p <crate>` for the crates touched, `cargo fmt --check` and
  `cargo clippy --workspace --all-targets -- -D warnings`. Run `cargo test
  --workspace` at the end of Tasks 1, 4, 7, 8 and 9.
- **Runs of e2e suites.** A task runs the suites it changes once, on a
  fresh stack. A failure is investigated, not rerun until green; after a
  fix, the suite that failed runs again. Only Task 10 runs every suite,
  once. A test whose timing is in doubt is repeated alone.
- **Docs in every task.** A task that changes what anyone can do or see
  lists its `docs/` pages and updates them in the same commit, written from
  the code as built. A new page is linked from `docs/README.md`, a new
  route from `docs/api.md`'s routes table.
- **Bookkeeping:** tick each box; add a line to
  `.superpowers/sdd/2026-12-14-plan-5b-agents-and-narrower-keys/progress.md`;
  after each task update the plans index and `CLAUDE.local.md`.
- **Commit only after the user's yes,** on `main`, with the task's **Files**
  and **Docs** paths only (`git commit -- <paths>`; Cargo files and
  migrations included), never `.private/`, `.superpowers/` or
  `CLAUDE.local.md`, and only after `git status --short` shows nothing
  else of yours staged. The user pushes. Commit messages end with the
  attribution lines the session was given.
- **A new decision** goes into the design's body and section 14 and into
  `decisions.tsv`, then `auditing-sekisho-docs` runs. Mark "(decided)" only
  what the user decided.
- **Independent review at the end.** A reviewer with a fresh context, on
  the most capable model (Opus), reviews the plan's whole commit range
  before it is pushed: the code, and also `docs/` and the README against
  the code as built (every claim the range touched is true; everything that
  changed for anyone is documented and nothing is described the old way;
  the "not yet proven end to end" list is honest; links resolve). Docs that
  would lead to an insecure setup, a broken install or a wrong spend figure
  are Important. Fix every Critical and Important finding.

## Review Focus

Failure modes the spec implies but doesn't name, most likely first. The
task named owns each test.

1. **A person's Run comes only from a group, and they leave it.** Their
   agent keys stop within 5 s (the cache's reload), and work again if they
   return, unless they were offboarded, when the keys are revoked
   (Task 4).
2. **A key limit holds an empty list, or names something later removed or
   renamed.** An empty list reaches nothing, a removed entry matches
   nothing, and a second server with the same name doesn't change what a
   stored tool name means (Task 7).
3. **A tool is read-only, then isn't, then is again;** or a granted tool's
   definition changes. The ratchet holds it out of the default; the grant
   stops until approved again (Task 8).
4. **A person acting as an agent** tries the agent's other environments,
   a linked agent, a model the agent can't use, or keeps going after their
   session ends (Task 9).
5. **A limited key or an agent calls past its list through a side door:**
   `ask_<agent>`, an A2A route, the delivery document's models, a prompt,
   a resource or a task on a limited server (Tasks 6, 7, 8).
6. **An agent is made an admin, an owner or a member of an admin group, or
   is given Call or Run;** or a user is named as a new owner or grantee
   that is an agent (Task 3).
7. **Replicas on two versions during the ES384 switch:** an old replica
   meets a key it can't read; tokens signed just before the switch still
   verify for their hour (Task 1).

## File structure

| Path | Responsibility |
|---|---|
| `crates/sekisho-core/src/{session_token,caller_token}.rs` | ES384 and EdDSA keys, JWKS, issue and verify with the algorithm pinned per key |
| `crates/sekisho-core/src/agents.rs` (new) | `AgentLevel`, `AccessGrant`, `holds()`: who holds Run, Call and Manage |
| `crates/sekisho-core/src/delegated_token.rs` (new) | The `--as` token's claims, issue and verify |
| `crates/sekisho-core/src/names.rs` | `AgentName` |
| `crates/sekisho-store/migrations/0021…0025` | Signing key algorithms, agents, agent keys, key limits, tool probes and grants |
| `crates/sekisho-store/src/{agents,agent_keys,key_limits,tool_grants}.rs` (new), `keys.rs`, `offboarding.rs`, `signing_keys.rs` | The store side |
| `crates/sekisho-mcp/src/{probe,check}.rs` | Probes that store tool definitions |
| `crates/sekisho-hooks/src/{cache,authz,credential,a2a,mcp_guard}.rs` | Agent keys, limits, the new header, Call, delegated tokens, the verified-token cache |
| `crates/sekisho-gateway/src/render/mcp.rs` | The `require` rule and the header's wiring |
| `crates/sekisho-mcp/src/tools.rs` | `sekisho`'s own tools apply the caller's scope; annotations |
| `crates/sekisho-auth/src/exchange.rs` | The `--as` exchange |
| `crates/sekisho-server/src/api/{agents,agent_keys,agent_grants}.rs` (new), `keys.rs`, `me.rs`, `users.rs` | Routes |
| `crates/sekisho-cli/src/commands/{agents,token,run}.rs` | `sekisho agents`, `--as` |
| `crates/sekisho-testkit/src/main.rs` | The ClientHello recorder; mock MCP server annotations |
| `crates/sekisho-e2e/tests/{agents,key_limits,hosts,people,a2a,mcp}.rs` | End-to-end tests |
| `docs/agents.md` (new), `docs/{people-and-sign-in,a2a-agents,mcp,environments-and-keys,budgets-and-spend,gateway,cli,api,running,README}.md` | Public pages |

---

### Task 1: ES384 signing keys (D327, D343)

Session tokens, tokens for one MCP endpoint and caller tokens are signed
with ES384; each signing key records its algorithm; the switch is a key
rotation. Read `.private/research/plan-5b-es384-and-pq-tls.md` Part A
first: it lists every file, the schema, the measured costs and the tests.

**Files:**
- Modify: `Cargo.toml`, `crates/sekisho-core/Cargo.toml` (`p384 = "0.13.1"`,
  features `ecdsa`, `pkcs8`, `std`, the version `jsonwebtoken` already
  uses), `crates/sekisho-core/src/{session_token,caller_token}.rs`,
  `crates/sekisho-store/src/signing_keys.rs`,
  `crates/sekisho-hooks/src/{cache,credential}.rs`, every caller and test
  that hand-parses `x` (the note's "Every file to change")
- Create: `crates/sekisho-store/migrations/0021_signing_key_algorithms.sql`
- Test: `crates/sekisho-core/tests/` (or the modules' tests),
  `crates/sekisho-store/tests/sign_in_state.rs`,
  `crates/sekisho-hooks/tests/{authz,a2a,cache}.rs`,
  `crates/sekisho-auth/tests/oauth.rs`, `crates/sekisho-e2e/tests/{a2a,people}.rs`
- Docs: `docs/people-and-sign-in.md` (the token's algorithm and JWKS),
  `docs/a2a-agents.md` (the PyJWT sample uses `algorithms=["ES384"]`; agents
  that pinned `EdDSA` change; for about a minute after an upgrade a caller
  token may still be EdDSA), `docs/running.md` (upgrade every replica
  together: an old one can't read the new key),
  `.claude/skills/working-with-agentgateway/SKILL.md` (its "EdDSA JWTs" line)

**Interfaces:**
- Produces, in `sekisho_core::session_token`:
  `pub enum SigningAlgorithm { EdDsa, Es384 }` (`as_str()`, `parse()`,
  `jwt()`), `pub const SIGNING_ALGORITHM: SigningAlgorithm = Es384`;
  `SigningKey::generate() -> Self` (ES384), `from_private(kid: String, alg:
  SigningAlgorithm, bytes: &[u8]) -> Result<Self, KeyError>`, `alg()`,
  `private_bytes() -> Zeroizing<Vec<u8>>`, `public() -> PublicKey`;
  `PublicKey { kid, alg, key: Vec<u8> }` (32 bytes EdDSA, 97-byte SEC1
  point ES384) with `to_jwk()`, `from_jwk(&Value) -> Option<PublicKey>`,
  `decoding_key()`. `issue`/`verify`/`verify_for_resource` keep their
  signatures. `caller_token` follows.
- Produces, in `AuthCache`: `verified_token(&self, sha256: [u8; 32], now)
  -> Option<SessionClaims>` and `remember_token(...)`: a bounded cache
  (10,000 entries) of tokens whose signature was checked, keyed by the
  token's SHA-256, dropped at `exp` and when its `kid` is no longer
  published. Revocation, session-ended and user checks stay live on every
  request.
- `Store::rotate_signing_key(force: bool, now)` also rotates when the
  newest unretired key's algorithm isn't `SIGNING_ALGORITHM`.

- [x] **Step 1: Write the failing core tests** (note, "Tests the
  implementer must add" 1–6): `es384_known_answer_matches_rfc6979`
  (A.2.6's key gives the JWK `x`, `y`, and signing `"sample"` gives the
  note's 96-byte `r‖s`); `jwk_has_exactly_the_expected_members` (`kty, crv,
  use, alg, kid, x, y`; `DecodingKey::from_jwk` of it verifies a token);
  `the_algorithm_comes_from_the_key_not_the_token` (an EdDSA-signed token
  with an ES384 key's `kid`, an ES384 one with an EdDSA key's, `ES256`,
  `ES512`, `HS256` and `HS384` keyed with the SEC1 point, the JWK's `x` and
  the JWK's JSON: all `Invalid`; `alg: none` `Malformed`; `RS256`
  `Invalid`); `malformed_signatures_are_invalid` (DER-encoded, 95, 97, 64
  and 132 bytes, 96 zero bytes, `r` or `s` equal to the order: all
  `Invalid`); `same_kid_forgery_is_invalid`; and every existing claim case
  (`iss`, `aud`, aud list, missing `sid`, `typ`, expiry, expired and
  forged) re-run with ES384, errors never quoting token pieces.
- [x] **Step 2: Run** `cargo test -p sekisho-core` in WSL2. Expected: FAIL
  to compile or fail.
- [x] **Step 3: Implement** the interfaces above in `sekisho-core`.
  `DecodingKey::from_ec_der` takes the SEC1 point, not SPKI DER. Generate
  the key with `os_random::<48>()` and `p384::SecretKey::from_slice`
  (retry in the negligible case it is out of range); the signature is the
  fixed 96-byte `r‖s` jsonwebtoken makes. `verify` reads `decode_header`,
  requires `typ` and `kid`, looks the key up, **requires `header.alg ==
  key.alg.jwt()`**, then validates with exactly that one algorithm.
- [x] **Step 4: Write the failing store tests** (note, tests 7 and 8):
  `an_eddsa_key_is_replaced_by_an_es384_key` (startup rotation after the
  upgrade publishes an ES384 key at once, signing 60 s later; the EdDSA key
  signs until then, stays published 65 minutes, and is gone after the next
  rotation), `replicas_rotating_at_once_make_one_key`,
  `a_stored_key_of_the_wrong_length_is_an_error_not_a_panic`, and in
  `crates/sekisho-auth` `a_session_started_before_the_switch_keeps_working`
  (its EdDSA access token verifies until it expires; its refresh gets an
  ES384 one).
- [x] **Step 5: Migration `0021_signing_key_algorithms.sql`:** add
  `alg text NOT NULL` (existing rows `'EdDSA'`, then no default; `CHECK (alg
  IN ('EdDSA','ES384'))`); replace the 32-byte check on `public_x` with
  one per algorithm (EdDSA 32 bytes; ES384 97 bytes starting `0x04`); the
  sealed seed is 32 bytes (EdDSA) or the 48-byte scalar (ES384). Look up
  the generated constraint name in a test database first. Update
  `signing_keys.rs` (`insert`, `published`, the active-key load, the
  rotation condition) and its module docs. Run Step 4's tests.
- [x] **Step 6: Callers.** Fix every compile error and hand-parse of the
  JWKS (`PublicKey::from_jwk`): `sekisho-auth` (dex tests, `oauth.rs`
  asserting `EC`/`P-384`/`ES384`), `sekisho-hooks` tests (the same-kid
  forgery tests build an ES384 key), `sekisho-server`, `sekisho-testkit`,
  `sekisho-e2e/tests/a2a.rs`. Add `jwks_publishes_an_ec_p384_key` to the
  e2e people suite.
- [x] **Step 7: The verified-token cache.** Test first:
  `a_verified_token_is_not_verified_twice` (a counter), `a_cached_token_is_
  refused_after_its_session_ends`, `a_cached_token_is_dropped_when_its_key_
  retires`, `the_cache_is_bounded`. Then use it in
  `credential::authenticate` (and the `ext_proc` path). Run the e2e
  `people` suite's `session_hooks_add_under_5ms_median` in WSL2, alone, a
  handful of times: it must stay green; if not, stop and tell the user.
- [x] **Step 8: Docs** as listed; design wording that says "from plan 5b"
  becomes "ES384" (`decisions.tsv` patterns on D83 and D266 match the old
  wording: update them with it). Run `pin-versions.sh --lock --since HEAD`.
- [ ] **Step 9:** `cargo fmt --check`, clippy, `cargo test --workspace`,
  e2e `people` and `a2a` once on a fresh stack. Ask, then commit
  `feat(auth): sign tokens with ES384 (D327)` with this task's paths.

---

### Task 2: The hybrid post-quantum key exchange first (D331, D344)

The fork cherry-picks upstream agentgateway #4670 (`bb98295b`) onto
`sekisho/v1.8.1`, tagged `sekisho-v1.8.1-2`, pinned by digest. Read the
note's Part B. **Steps 5–7 wait for the user** (pushing and the digest);
carry on with Task 3 meanwhile and come back.

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (the recorder),
  `crates/sekisho-e2e/tests/hosts.rs`, `e2e/docker-compose.yml` (the
  recorder's port, then the image pin), `.claude/CLAUDE.md` (pin row),
  `.claude/skills/working-with-agentgateway/SKILL.md` (tag, digest, fixes,
  "after a bump"), `CLAUDE.local.md` ("Patched agentgateway")
- Docs: `docs/running.md` (the gateway is v1.8.1 with three fixes, the
  third being the hybrid key exchange first on every TLS backend)
- Outside this repository: `C:\Users\arind\Projects\agentgateway-sekisho`

**Interfaces:**
- Produces: `sekisho-mock-model` listens on `:8443` (plain TCP), parses a
  TLS ClientHello and records `{sni, supported_groups: Vec<u16>,
  key_shares: Vec<{group: u16, len: usize}>}`; `GET /_tls/hellos` on
  `:8000` returns them as JSON.

- [x] **Step 1: Write the parser's unit tests** in the testkit on a
  captured ClientHello (built with rustls' client in the test): groups,
  key shares and SNI are read; a truncated or oversized record is refused
  without a panic.
- [x] **Step 2: Write the e2e test** in `hosts.rs`,
  `the_gateway_offers_the_hybrid_key_exchange_first`: an
  `openai_compatible` provider at `https://mock-model:8443/v1`
  (`allow_private_network`); one chat call (any 5xx is fine); then read
  `/_tls/hellos` and assert for SNI `mock-model`: `supported_groups[0] ==
  0x11EC`, `key_shares[0] == {0x11EC, 1216}`, and a `0x001D` share of 32
  bytes is also present.
- [x] **Step 3: Implement the recorder** (about 80 lines, bounds-checked)
  and wire the port. **Run the e2e test against `1.8.1-1`** on a fresh
  stack: it must FAIL (first share `0x001D`). That shows it bites.
- [x] **Step 4:** Ask, then commit the recorder and test:
  `test(e2e): record what the gateway offers in a TLS handshake`.
- [x] **Step 5 (with the user's yes, in the fork's worktree):** `git
  cherry-pick -x bb98295b` onto `sekisho/v1.8.1` (head `7c706b39`) and run
  the fork's checks that its CI runs. **The user** pushes the branch and the
  tag `sekisho-v1.8.1-2` (never a `v*.*.*` tag) to
  `https://github.com/arindamchoudhury/agentgateway.git`, watches the image
  workflow (its first run with the Node 24 actions), and reads the **index**
  digest (`docker buildx imagetools inspect
  ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-2`).
- [x] **Step 6: Pin** `e2e/docker-compose.yml` to
  `…:1.8.1-2@sha256:<index digest>`; update the other files above and the
  fork's head and tag in `CLAUDE.local.md`. Run the new e2e test: PASS.
- [x] **Step 7:** Run every e2e suite once in WSL2 on a fresh stack (`scale`
  last). Record D344 in the SKILL.md "after a bump" list: re-run the hybrid
  test, and drop the patch at the first release that carries #4670. Ask,
  then commit `build: gateway 1.8.1-2 offers the hybrid key exchange first
  (D331)`.

---

### Task 3: Agents in the store (D334, D335)

An agent exists, and everything it must never be is refused.

**Files:**
- Create: `crates/sekisho-store/migrations/0022_agents.sql`,
  `crates/sekisho-store/src/agents.rs`, `crates/sekisho-core/src/agents.rs`
- Modify: `crates/sekisho-core/src/{lib,names}.rs`,
  `crates/sekisho-store/src/{lib,users,groups,offboarding,environments}.rs`,
  `crates/sekisho-store/src/catalog/entries.rs` (entry owners),
  `crates/sekisho-server/src/api/users.rs` (agents are not people)
- Test: `crates/sekisho-store/tests/agents.rs`,
  `crates/sekisho-core/tests/agents.rs`
- Docs: none yet; nothing is visible until Task 5.

- Produces, in `sekisho_core::names`: `AgentName` (the group-name rule:
  1 to 63 lowercase letters, digits and hyphens, starting and ending with a
  letter or a digit).
- Produces, in `sekisho_core::agents`: `enum AgentLevel { Run, Call,
  Manage }` (`as_str`, `parse`); `struct AccessGrant { level, subject:
  Subject }`, `enum Subject { User(Uuid), Group(String) }`; `fn
  held(grants: &[AccessGrant], person: Uuid, access: &Access, admin: bool)
  -> BTreeSet<AgentLevel>` (admins hold all three).
- Produces, in the store: `Agent { id: Uuid, name: AgentName, description:
  String, entry: Option<EntryKey>, created_by: Uuid, disabled: bool,
  created_at }`; `create_agent(&AgentName, description: &str, created_by:
  Uuid) -> Result<Agent>`, `agent(&AgentName)`, `list_agents()`,
  `update_agent(&AgentName, description: Option<&str>)`,
  `set_agent_link(&AgentName, Option<&EntryKey>)`, `set_agent_disabled(&
  AgentName, bool)`, `grant_access(&AgentName, AgentLevel, &Subject,
  granted_by: Uuid)`, `revoke_access(&AgentName, AgentLevel, &Subject)`,
  `agent_grants(&AgentName) -> Vec<AccessGrant>`.
- Migration `0022_agents.sql`: `users.kind text NOT NULL DEFAULT 'person'
  CHECK (kind IN ('person','agent'))` with a CHECK that an agent has no
  `dex_subject`, is not `local`, not `admin` and has `email = ''`; `agents
  (id uuid PRIMARY KEY REFERENCES users, name text UNIQUE, description,
  entry_id uuid UNIQUE REFERENCES catalog_entries, created_by uuid NOT NULL
  REFERENCES users, created_at)`; `agent_access (id, agent_id REFERENCES
  agents ON DELETE CASCADE, level CHECK IN ('run','call','manage'), user_id
  uuid REFERENCES users, group_name text, granted_by, granted_at,
  CHECK ((user_id IS NULL) <> (group_name IS NULL)))` with two partial unique
  indexes. Notifies `ChangeKind::Agents` (new) on every write.

- [x] **Step 1: Write the failing tests.** Core: `admins_hold_every_level`,
  `a_group_grant_counts_for_a_member_of_that_group_only`, `an_idp_group_
  grant_matches_the_connector_name`, `a_disabled_person_holds_nothing`.
  Store: `an_agent_is_made_with_a_user_row_of_its_own_kind`;
  `an_agent_is_not_listed_among_people` (`list_users`, the users API and
  the offboarding picker leave agents out); `an_agent_cannot_be_made_an_
  admin`; `an_agent_cannot_sign_in` (a Dex sign-in never matches it);
  `an_agent_cannot_own_an_environment_entry_or_source` (environments,
  catalog entries, offboarding's new owner: each refused with a
  Validation error naming the field); `an_agent_cannot_be_given_access_to_
  an_agent` (a grant whose user is an agent is refused); `two_agents_cannot_
  share_a_name_or_an_entry`; `the_link_must_be_an_a2a_entry`;
  `disabling_an_agent_is_not_offboarding_it` (`offboard` of an agent is
  refused: disable it instead); `an_agent_may_join_a_group` (the store
  allows it: only the API restricts who adds it, Task 5).
- [x] **Step 2: Run** `cargo test -p sekisho-core -p sekisho-store` in
  WSL2. Expected: FAIL.
- [x] **Step 3: Implement** the migration, `AgentName`, the core module and
  the store functions. One transaction creates the `users` and `agents`
  rows. Lock order: users, then agents, then entries (as the catalog
  locks them).
- [x] **Step 4: Run** the tests: PASS. `cargo fmt --check` and clippy.
- [ ] **Step 5:** Ask, then commit `feat(store): agents as service
  accounts, with their access levels (D334, D335)`.


### Task 4: Agent keys (D336)

An agent's keys are environment keys it owns, bound to the person who made
them.

**Files:**
- Create: `crates/sekisho-store/migrations/0023_agent_keys.sql`,
  `crates/sekisho-store/src/agent_keys.rs`
- Modify: `crates/sekisho-store/src/{keys,offboarding,lib,notify}.rs`
  (`ChangeKind::Agents`), `crates/sekisho-hooks/src/{cache,credential,authz,a2a}.rs`
- Test: `crates/sekisho-store/tests/agent_keys.rs`,
  `crates/sekisho-hooks/tests/agent_keys.rs`,
  `crates/sekisho-store/tests/offboarding.rs`
- Docs: `docs/environments-and-keys.md` (agent keys: creator, 90 days, no
  personal connections, `invalid`, rotation), `docs/people-and-sign-in.md`
  (offboarding revokes the agent keys a person made and says who else Runs
  and Manages each agent)

**Interfaces:**
- Migration `0023`: `env_keys.created_by uuid REFERENCES users` (NULL for a
  person's own keys) and `CHECK (created_by IS NULL OR (expires_at IS NOT
  NULL AND expires_at <= created_at + interval '90 days' AND NOT
  personal_connections))`.
- `EnvKey` gains `creator: Option<Uuid>`.
- Store: `create_agent_key(agent: &AgentName, environment: &EnvName,
  creator: Uuid, name: &str, expires_at: OffsetDateTime) -> Result<(EnvKey,
  String)>` (refused when the agent is disabled or can't use the
  environment, when the creator can't use it, or when the expiry is past
  now + 90 days); `rotate_agent_key(id: &EnvKeyId, creator: Uuid, name:
  &str, expires_at: OffsetDateTime, now) -> Result<(EnvKey, String)>` (the
  new key copies the old one's limits once Task 7 adds them; the old key's
  `expires_at` becomes the earlier of its own and now + 24 h).
- `Offboarded` gains `agent_keys: Vec<(EnvKeyId, AgentName)>` (revoked) and
  `agents: Vec<AgentCover { agent: AgentName, run: Vec<Subject>, manage:
  Vec<Subject>, admins_only: bool }>`: the grants that remain once the
  leaver's are gone; `admins_only` when none remain.
- Hooks: `AuthSnapshot` gains `agent_grants: Vec<(Uuid, Vec<AccessGrant>)>`;
  `AuthCache` holds the admin groups (from `SEKISHO_ADMIN_GROUPS`) and
  `fn key_refusal(&self, key: &CachedKey, owner: &CachedUser, env:
  &CachedEnvironment, now) -> Option<&'static str>` is the one place a key
  is judged: today's `refusal` and `can_use`, plus, for a key with a
  creator, `invalid` unless the creator exists, isn't disabled, holds Run on
  the agent (`sekisho_core::agents::held`, admin groups applied) and can use
  the environment. The model, MCP and A2A paths in `authz.rs` call it
  instead of repeating the checks.

- [x] **Step 1: Write the failing store tests:**
  `an_agent_key_expires_within_90_days` (91 days refused, 90 accepted, none
  refused), `an_agent_key_never_uses_personal_connections`,
  `a_key_cannot_be_made_for_an_environment_the_agent_cannot_use`,
  `a_key_cannot_be_made_by_someone_who_cannot_use_the_environment`,
  `a_disabled_agent_gets_no_new_keys`, `rotating_makes_a_new_key_and_ends_
  the_old_one_within_24_hours` (the old one's expiry is the earlier of its
  own and now + 24 h; a key already expiring sooner keeps that),
  `a_person_cannot_rotate_into_a_longer_life_than_90_days`,
  `offboarding_revokes_the_agent_keys_the_person_made` (their own keys too),
  `offboarding_names_who_else_runs_and_manages_each_agent` and
  `an_agent_with_no_one_else_is_left_with_admins`.
- [x] **Step 2: Write the failing hooks tests** (`authz.rs`-style, as the
  existing key tests): `an_agent_key_is_refused_while_its_creator_lacks_run`
  (grant Run by a group, remove the member, reload: `invalid`; add back:
  works), `...creator_is_disabled`, `...creator_cannot_use_the_environment`,
  `an_admin_creator_holds_run_through_an_admin_group`,
  `the_same_judgment_on_models_mcp_and_a2a` (one parametrised test),
  `a_revoked_creators_key_stays_revoked_after_they_return`, and
  `an_agent_keys_spend_is_charged_to_the_agent` (the payer is the agent's
  user ID; a person budget on the agent counts it).
- [x] **Step 3: Run** both in WSL2: FAIL.
- [x] **Step 4: Implement** the migration, store functions, `Offboarded`,
  snapshot, cache and `key_refusal`; route the three `authz.rs` paths
  through it. Emit a `tracing` event with target `audit` for each key
  creation, rotation and revocation, naming the agent, the key and its
  creator (D345), and for each use of an agent key the same plus the
  environment. Add a test that captures the events.
- [x] **Step 5:** Docs as listed. `cargo test -p sekisho-store -p
  sekisho-hooks`, then `cargo test --workspace`, fmt, clippy.
- [ ] **Step 6:** Ask, then commit `feat: agent keys bound to their
  creators, revoked at offboarding (D336)`.

---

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

- [x] **Step 1: Write the failing API tests** (the server test harness as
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
- [x] **Step 2: Run** `cargo test -p sekisho-server` in WSL2: FAIL.
- [x] **Step 3: Implement** the routes with one helper
  `levels(state, caller, agent) -> BTreeSet<AgentLevel>` (a caller with no
  level and no admin gets the not-found answer); the CLI mirrors the keys
  commands (`commands/keys.rs`) and prints the token once to stdout with
  the warning on stderr. Add `tracing` `audit` events for each grant, take,
  disable and enable (D345).
- [x] **Step 4: Run** the tests: PASS. Write the docs (one new page and the
  edits above), from the code as built.
- [ ] **Step 5:** fmt, clippy, `cargo test -p sekisho-server -p
  sekisho-cli`. Ask, then commit `feat(api): agents, who may run, call and
  manage them, and their budgets`.

---

### Task 6: Call, the A2A link and the caller token (D341)

A linked A2A entry serves only callers with Call, and its agent always gets
the signed caller token.

**Files:**
- Modify: `crates/sekisho-core/src/caller_token.rs`,
  `crates/sekisho-store/src/mcp/agents.rs` (`EnvAgent.linked: Option<Uuid>`),
  `crates/sekisho-hooks/src/{a2a,authz,cache}.rs`,
  `crates/sekisho-mcp/src/tools.rs` (`ask_*` listing and dispatch),
  `crates/sekisho-testkit/src/a2a_agent.rs`
- Test: `crates/sekisho-hooks/tests/a2a.rs`, `crates/sekisho-mcp/tests/`,
  `crates/sekisho-core/tests/`, `crates/sekisho-e2e/tests/agents.rs` (new)
- Docs: `docs/a2a-agents.md` (Call, the link, the caller token's `kind`,
  what an agent builder must do: keep each caller's memory and tasks apart
  by the token's caller, and never answer one caller with another's data
  (D301)), `docs/agents.md`, `docs/mcp.md` (`ask_*` shows only agents the
  caller may call)

**Interfaces:**
- `CallerClaims` gains `kind: CallerKind` (`person` | `agent`, claim
  `kind`) and `act: Option<Actor>` (`{ "sub": "<person>" }`, unused until
  Task 9). Existing claims (D266) stay. `CachedUser` gains `kind`.
- `AuthCache::may_call(&self, caller: &Caller, entry: &EnvAgent) -> bool`:
  true when the entry is unlinked, or the caller is a person who holds Call
  on the linked agent (admin groups applied). An agent (a key owned by one)
  never does.
- `EnvAgent.caller_identity()` is true when the catalog says so or the
  entry is linked.

- [x] **Step 1: Write the failing tests.** Hooks: `a_caller_without_call_
  gets_no_such_agent_on_the_route_the_card_and_the_tool` (the same 404 as
  an unknown agent, for the route, the card and `ask_*` in `tools/list` and
  `tools/call`), `an_unlinked_entry_keeps_environment_access_only`,
  `an_admin_holds_call`, `an_agent_key_cannot_call_a_linked_agent`,
  `a_linked_agent_always_gets_the_caller_token`, `the_token_names_the_
  callers_kind`, `a_task_started_by_one_caller_is_not_the_others` (D290
  still holds with agents as callers), `a_group_grant_follows_membership`
  (removing the caller from the group stops the call at the next reload).
  Core: `caller_claims_carry_kind_and_no_email_name_or_groups`.
- [x] **Step 2: Run** in WSL2: FAIL.
- [x] **Step 3: Implement.** The check sits in `decide_a2a`, in
  `a2a::admit` and wherever `tools.rs` lists and dispatches `ask_*`, all
  through `may_call`; one helper, not three copies. Emit an `audit` event
  per call naming the caller, its kind, the key and the agent called
  (D345).
- [x] **Step 4: e2e** (`agents.rs`, WSL2): a linked mock agent receives the
  token with the caller's `kind` and verifies it against the JWKS (ES384);
  a caller without Call gets 404 on the route and no `ask_*` tool; with
  Call the call works and is **charged**: the agent's own model calls
  appear in the agent's spend, the caller's in theirs.
- [x] **Step 5:** Docs as listed. fmt, clippy, `cargo test -p
  sekisho-hooks -p sekisho-mcp -p sekisho-core`, e2e `agents` and `a2a`
  once. Ask, then commit `feat: Call access on linked agents and callers
  that say what they are (D341)`.

---

### Task 7: Keys narrower than their environment (D337, D338)

Any environment key can list the models, MCP servers, A2A agents and tools
it reaches; the lists intersect with the environment's. Read the key-limits
note, sections 1.1–1.3, 1.5 and 1.6, first.

**Files:**
- Create: `crates/sekisho-store/migrations/0024_key_limits.sql`,
  `crates/sekisho-store/src/key_limits.rs`, `crates/sekisho-e2e/tests/key_limits.rs`
- Modify: `crates/sekisho-store/src/{keys,agent_keys}.rs`,
  `crates/sekisho-hooks/src/{cache,authz,mcp_guard}.rs`,
  `crates/sekisho-gateway/src/render/mcp.rs`,
  `crates/sekisho-mcp/src/tools.rs`,
  `crates/sekisho-server/src/api/{me,agent_keys,delivery}.rs`,
  `crates/sekisho-cli/src/commands/{keys,agents}.rs`
- Test: `crates/sekisho-gateway/tests/render_mcp.rs`,
  `crates/sekisho-hooks/tests/limits.rs`, `crates/sekisho-store/tests/key_limits.rs`
- Docs: `docs/environments-and-keys.md` (limits, `null` versus `[]`, errors,
  the 64 KiB cap), `docs/gateway.md` (`model_not_found` for a key's models;
  the header; the `require` rule), `docs/mcp.md`, `docs/api.md`,
  `docs/cli.md` (`--models`, `--servers`, `--tools`)

**Interfaces:**
- Migration `0024`: `env_keys.models text[]` (`NULL` = no limit),
  `env_keys.entries uuid[]` (MCP and A2A entry IDs; `NULL` = no limit),
  `env_keys.tools_limited uuid[]` (entries whose tools the key limits) and
  `env_key_tools (key_id text REFERENCES env_keys ON DELETE CASCADE,
  entry_id uuid, tool text CHECK (tool ~ '^[A-Za-z0-9_.-]{1,128}$'),
  PRIMARY KEY (key_id, entry_id, tool))`. An entry in `tools_limited` with no
  rows reaches no tools; never "all".
- API (key creation, people's `POST /me/keys` and agents'): `limits:
  { models?: [string]|null, entries?: ["mcp-servers/<source>/<name>" |
  "a2a-agents/<source>/<name>"]|null, tools?: { "<mcp-servers/..>":
  ["tool"] }|null }`. A model or entry the environment doesn't have, or a
  tool name outside the safe set, is refused at creation with a field
  error. Answers show the same shape, with an entry that has since been
  removed marked `"removed": true`. A limit is fixed when the key is made
  (as `personal_connections` is); to change it, rotate.
- Hooks: `CachedKey` gains `models: Option<Vec<ModelName>>`, `entries:
  Option<Vec<Uuid>>`, `tools: Option<HashMap<Uuid, Vec<String>>>`;
  `fn reach(&self, key: &CachedKey, env) -> Reach` computes the effective
  servers and, per server, `Tools::{All, Only(set)}`;
  `fn tools_header(reach: &Reach) -> String` writes `,*,` (no limit),
  `,<target>/*,<target>/<tool>,…,`, or `,,`; the answer is refused as
  `invalid` (never truncated) past 64 KiB when a key is created and when
  an environment's tool list changes, with an `audit` event.
- Render: header const `TOOLS = "x-sekisho-mcp-tools"`; the public route
  sets it to the inner route like `x-sekisho-mcp`, lists it among the
  headers removed from clients, and every target's and `sekisho`'s
  `requestHeaderModifier.remove` includes it. `rules()` returns
  `{allow: …}` and `{require: …}` forms: today's allow rules unchanged and
  one `require` with the CEL of the note's section 1.3, identical on every
  inner route.

- [x] **Step 1: Write the failing render tests:** the `require` rule's
  exact text is on every inner route beside today's `allow` rules and
  nowhere else; the header is in the public route's removed list and its
  transformation `set`, and in `own_target`'s and every target's `remove`
  list; the config doesn't change size with the number of keys.
- [x] **Step 2: Write the failing hook tests:** header composition for a
  session (`,*,`), an unlimited key (`,*,`), a server list, a tool list, an
  empty server list (`,,`), unsafe tool names skipped, a target dropped from
  `x-sekisho-mcp` when its effective set is empty;
  `null_and_an_empty_list_are_different_for_models_entries_and_tools`;
  `a_model_outside_the_keys_list_is_404_model_not_found` (message: this key
  may not use model X); `an_a2a_agent_outside_the_list_is_404_no_such_
  agent_on_the_route_and_the_card`; `ask_tools_and_agent_result_follow_the_
  keys_scope` (Sekisho's own server applies the same scope, `agent_result`
  only for the caller's own tasks); `the_delivery_document_lists_only_the_
  keys_models_and_servers`; `a_removed_entry_matches_nothing`.
- [x] **Step 3: Write the failing store tests:** each limit's validation,
  the 64 KiB cap, `rotate_copies_the_limits`.
- [x] **Step 4: Run** in WSL2: FAIL.
- [x] **Step 5: Implement** migration, store, API, hooks, render and
  `tools.rs`. Tool names stored are the server's own, never D257's
  prefixed names. Annotate Sekisho's own tools: `connect` and
  `agent_result` `readOnlyHint: true`, `ask_*` `readOnlyHint: false,
  openWorldHint: true`.
- [x] **Step 6: e2e** (`key_limits.rs`, WSL2, a fresh stack): a limited
  key's `tools/list` hides tools and a `tools/call` on a hidden one is
  -32602 and **never reaches the mock server**; a client-sent
  `x-sekisho-mcp-tools` is stripped and never reaches an upstream; a
  missing header leaves only `sekisho`; a prompt, resource or task on a
  tool-limited server is refused; a key limited to one A2A agent can't call
  another on either route; a 60 KiB header works and an edit past 64 KiB is
  refused. Check the inner hop's protocol (HTTP/2 would cap headers at
  16 KiB) and record it.
- [x] **Step 7:** Docs as listed. fmt, clippy, `cargo test --workspace`.
  Ask, then commit `feat: keys narrower than their environment (D337, D338)`.


### Task 8: Agents start read-only (D339, D340, D346)

An agent key reaches only the environment's tools that are read-only, or
granted to the agent and approved. Read the key-limits note, sections 1.4
and 2, first.

**Files:**
- Create: `crates/sekisho-store/migrations/0025_tool_probes_and_grants.sql`,
  `crates/sekisho-store/src/tool_grants.rs`,
  `crates/sekisho-server/src/api/agent_grants.rs`,
  `crates/sekisho-e2e/tests/agent_readonly.rs`
- Modify: `crates/sekisho-mcp/src/{probe,check,tools}.rs`,
  `crates/sekisho-hooks/src/{cache,authz,mcp_guard,a2a}.rs`,
  `crates/sekisho-server/src/api/{mod,me}.rs`,
  `crates/sekisho-cli/src/commands/agents.rs`,
  `crates/sekisho-testkit/src/main.rs` (the mock MCP server's tools carry
  annotations: one read-only, one destructive, one with none, one that
  flips on request)
- Test: `crates/sekisho-store/tests/tool_grants.rs`,
  `crates/sekisho-mcp/tests/probe_tools.rs`,
  `crates/sekisho-hooks/tests/readonly.rs`
- Docs: `docs/agents.md` (read-only by default, grants, approval, what a
  changed definition does), `docs/mcp.md` (probes keep tool definitions;
  annotations on Sekisho's own tools), `docs/catalogs-and-toolkits.md`
  (owners approve grants), `docs/api.md`, `docs/cli.md`

**Interfaces:**
- Migration `0025`: `mcp_tools (entry_id uuid REFERENCES catalog_entries ON
  DELETE CASCADE, tool text, digest bytea, read_only boolean, ever_not_read_only
  boolean, seen_at timestamptz, PRIMARY KEY (entry_id, tool))`;
  `agent_tool_grants (agent_id uuid REFERENCES users, entry_id uuid, tool
  text, requested_by uuid, approved_by uuid, approved_digest bytea, state
  text CHECK (state IN ('requested','approved','refused')), PRIMARY KEY
  (agent_id, entry_id, tool))`. For an A2A entry the tool is the literal
  `*`.
- `sekisho_mcp::probe::list_tools(...) -> Result<Vec<ToolDef>>` follows
  `nextCursor` (at most 20 pages, 2,000 tools, 1 MiB per page; more is a
  failed probe, never a partial store); `ToolDef { name, digest: [u8; 32],
  read_only: bool }` where `digest` is SHA-256 of the canonical JSON of
  `name`, `description`, `inputSchema`, `annotations`, and `read_only` is
  `readOnlyHint == true && destructiveHint != true`.
- Store: `record_probe(entry: Uuid, tools: &[ToolDef], now)` (the
  ratchet: `ever_not_read_only |= !read_only`; a tool first seen read-only
  sets the default and emits an `audit` event `tool_first_seen_read_only`;
  a tool that vanished is kept but marked unseen and never granted
  access); `request_grant(agent, entry, tool, by)`, `approve_grant(agent,
  entry, tool, by)` (the approver must own the entry's source or be an
  admin; it stores the digest now seen), `refuse_grant`, `revoke_grant`,
  `grants(agent) -> Vec<Grant { …, stale: bool }>` (stale when the
  stored digest differs from `mcp_tools.digest`).
- Hooks: `CachedUser.kind`; for a key whose owner is an agent,
  `reach()` (Task 7) intersects the environment's tools with
  `default_read_only ∪ approved_fresh_grants`. A server with no probe
  result for an agent key reaches **no** tools; a server that needs sign-in
  (not probed) reaches none either; an A2A entry needs a fresh `*` grant.
  `sekisho`'s own tools: `connect` and `agent_result` stay (read-only), and
  `ask_*` are listed and called only when the agent holds the grant.
- API (Manage holders request, owners and admins decide):
  `POST /agents/{name}/grants {entry, tools: [string]}` (state `requested`);
  `GET /agents/{name}/grants`; `GET /grants/pending` (for an entry's
  owners and admins); `POST /grants/{agent}/{entry}/{tool}/approve|refuse`;
  `DELETE /agents/{name}/grants/{entry}/{tool}` (Manage, the entry's owner or an admin).
  CLI: `sekisho agents grants request|list|revoke`, `sekisho grants
  pending|approve|refuse`.

- [x] **Step 1: Write the failing probe tests** (`sekisho-mcp`, against
  the testkit's mock MCP server): two pages are both stored; a 21st page,
  a 2,001st tool and an oversized page fail the probe and **store nothing**;
  `readOnlyHint` alone, `destructiveHint: true` with `readOnlyHint: true`
  (not read-only), no annotations (not read-only); the digest changes when
  the description changes and not when the field order does.
- [x] **Step 2: Write the failing store tests:** the ratchet
  (`read-only, then not, then read-only again` stays out of the default;
  `first seen read-only` joins it and emits the event once);
  `a_grant_needs_the_owners_or_an_admins_approval`; `a_requester_cannot_
  approve_their_own_request` unless an admin; `a_changed_definition_makes_
  an_approved_grant_stale_until_approved_again`; `a_tool_that_vanished_
  cannot_be_granted`; `an_agent_without_a_grant_gets_nothing_beyond_the_
  default`; `a_person_is_never_affected_by_the_default`; `grants_are_
  removed_with_the_entry`.
- [x] **Step 3: Write the failing hooks tests:** an agent key's header
  carries only read-only tools and fresh grants; a server never probed or
  needing sign-in reaches no tools for an agent and all for a person key;
  `ask_*` are hidden and refused without the grant (-32602 in `tools/call`);
  `a_toolkit_member_added_later_is_not_read_only_until_probed`;
  `a_stale_grant_is_not_in_the_header`.
- [x] **Step 4: Run** in WSL2: FAIL.
- [x] **Step 5: Implement** the migration, probes (the checker runs
  `list_tools` for every `sign_in: None` server and stores the result
  through `record_probe`), store, API, CLI and hooks. Anonymous probes
  see what an agent sees, since agents can't sign in (note section 1.4).
  Emit `audit` events for each request, approval, refusal, revocation and
  stale grant found (D345).
- [x] **Step 6: e2e** (`agent_readonly.rs`, WSL2): an agent key lists only
  the read-only tools; calling a destructive one is refused by the gateway
  and **never reaches the mock server**; after the owner approves a grant it
  is listed and works; when the mock server changes that tool's definition,
  the next probe makes the grant stale and the call is refused; a person key
  in the same environment still sees every tool.
- [x] **Step 7:** Docs as listed. fmt, clippy, `cargo test --workspace`.
  Ask, then commit `feat: agents start read-only, tools are granted and
  approved (D339, D340, D346)`.

---

### Task 9: Acting as an agent, `--as` (D342)

A person who may Run an agent can work as it for up to an hour, without a
key. The agent's rules apply, never the person's wider ones.

**Files:**
- Create: `crates/sekisho-core/src/delegated_token.rs`,
  `crates/sekisho-cli/src/commands/as_agent.rs`,
  `crates/sekisho-e2e/tests/act_as.rs`
- Modify: `crates/sekisho-auth/src/exchange.rs` (the `agent` parameter),
  `crates/sekisho-server/src/api/exchange.rs`,
  `crates/sekisho-hooks/src/{credential,authz,cache,a2a}.rs`,
  `crates/sekisho-core/src/{session_token,lib}.rs`,
  `crates/sekisho-cli/src/commands/{token,run}.rs`
- Test: `crates/sekisho-core/tests/delegated_token.rs`,
  `crates/sekisho-hooks/tests/delegated.rs`,
  `crates/sekisho-server/tests/exchange_agent.rs`,
  `crates/sekisho-cli/tests/as_agent.rs`
- Docs: `docs/cli.md` (`--as`), `docs/people-and-sign-in.md` (what the
  token is, when it ends), `docs/agents.md` (acting as an agent, what
  to expect in spend and audit), `docs/api.md` (the exchange's `agent`
  parameter), `docs/gateway.md` (which paths accept it)

**Interfaces:**
- `DelegatedClaims { iss, aud, sub (the agent's user ID), act: Actor { sub
  (the person) }, sid (the person's session), env (one environment),
  typ: "sekisho-delegated+jwt", iat, nbf, exp, jti }`; `issue(signer,
  claims) -> String`; `verify(keys, token, now) -> Result<DelegatedClaims>`
  using ES384 keys (Task 1), the token's `typ` pinned, `aud` the
  gateway's, lifetime at most 3,600 s, and never after the session's end.
- The exchange (`POST /oauth/token`, RFC 8693, as plan 5b's `sekisho mcp`
  uses it) accepts `agent=<name>` and `environment=<name>` with the
  person's session token as the subject: answers a delegated token when the
  person holds Run on the agent, both may use the environment, the agent
  isn't disabled; a refusal says nothing about whether the agent exists.
- `Authenticated::Delegated { agent, person, session, environment }`. The
  hooks accept it only on the model, MCP and A2A paths **that opt in**
  (the model and MCP paths; not the A2A path's *linked* agents because an
  agent holds no Call (D341), not `/api`); every other verifier rejects the
  `typ`. Each request checks: the session still lives; the person still
  holds Run (admin groups applied); both the person and the agent may use
  the environment; the agent's disabled flag, limits, read-only default and
  grants (Tasks 7, 8) apply as for an agent key. Spend is charged to the
  agent (`Payer.person` = the agent, `key` = none); `audit` events name both.
- CLI: `sekisho token --as <agent> [--env <env>]` prints the token;
  `sekisho run --as <agent> [--env <env>] -- <command>` delivers as `run`
  does but sets the agent's token; both refuse when the person has no
  session or the answer is a refusal, with the server's message.

- [ ] **Step 1: Write the failing core tests:** a round trip;
  `a_delegated_token_is_refused_as_a_session_token_and_as_a_caller_token`
  and the reverse; wrong `typ`, wrong `aud`, `exp` past the cap, `exp`
  past the session's end (the exchange clamps it; a forged one fails
  verify only if the verifier is given the session end, so verify takes
  it), missing `act`, `sub == act.sub`; an EdDSA-signed one is refused once
  the active algorithm is ES384 only if its key is unknown (unchanged
  rule from Task 1).
- [ ] **Step 2: Write the failing hooks tests:**
  `the_person_losing_run_stops_the_next_request`,
  `the_session_ending_stops_the_next_request`,
  `the_agents_other_environments_are_refused` (the token's `env`),
  `a_linked_agent_is_refused_even_for_an_admin` (an agent principal has no
  Call),
  `a_model_the_agent_cannot_use_is_refused`,
  `the_agents_limits_and_read_only_default_apply`,
  `spend_is_charged_to_the_agent_and_a_person_budget_on_the_agent_counts_
  it`, `other_paths_reject_the_delegated_typ` (every verifier: the
  session-token path, `/api`, the caller-token verifier, the MCP endpoint
  token), `a_disabled_agent_stops_it`.
- [ ] **Step 3: Write the failing exchange and CLI tests:** a Run holder
  gets a token; a stranger and a Call-only holder get the same refusal as
  an unknown agent; `--as` without `--env` uses the person's current
  environment; `sekisho run --as` sets the variables the tool reads and
  never prints the token.
- [ ] **Step 4: Run** in WSL2: FAIL.
- [ ] **Step 5: Implement** `delegated_token.rs`, the exchange parameter,
  `Authenticated::Delegated` and the one `key_refusal`-style helper
  `delegated_refusal(...)` the three decide paths call (with `key_refusal`
  from Task 4 for the agent rules, not a copy), and the CLI. Cache verified
  delegated tokens like the others (Task 1's cache), but never past the
  session's end.
- [ ] **Step 6: e2e** (`act_as.rs`, WSL2): sign in through Dex, `sekisho
  token --as` and a model call as the agent (spend lands on the agent);
  an MCP read-only tool works and a destructive one is refused; remove
  the person from the group giving them Run: the next call fails within
  5 s; log out: the next call fails.
- [ ] **Step 7:** Docs as listed. fmt, clippy, `cargo test --workspace`.
  Ask, then commit `feat: act as an agent with a delegated token (D342)`.

---

### Task 10: Acceptance

Prove the design sections this plan owns against a real agentgateway, run
every suite once, and bring the docs and status up to date.

**Files:**
- Create: `crates/sekisho-e2e/tests/agents_acceptance.rs` (only what the
  earlier tasks' e2e files don't already prove)
- Modify: `docs/README.md` (the not-proven list), `README.md` (status),
  `docs/testing-on-wsl.md` if the steps changed
- Not committed: the plans index, `CLAUDE.local.md`, the ledger

**Interfaces:** none new.

- [ ] **Step 1: Write the acceptance rows** as tests, each naming its
  design section and decision, where an earlier task's test doesn't
  already prove it end to end against the gateway:

  | Row | Proof |
  |---|---|
  | 9.1 / D327 | tokens verify with ES384 JWKS fetched from `/.well-known/jwks.json`; an EdDSA token issued before the switch verifies until it expires; a token with `alg: none` or HS256 is refused |
  | D331 | the ClientHello recorder shows the hybrid group first with a key share (D344) |
  | 9.14 | an admin creates an agent, a group gives a person Run, they make a key, the agent calls a model and a read-only tool; remove the person from the group: the key stops within 5 s; offboard them: it is revoked and the answer names the other holders |
  | 9.14 / D300 | Call: a stranger gets 404 on the linked agent; a Call holder works; the agent's own model calls are charged to the agent |
  | 9.5 / D337 | a key limited to one model, one MCP server and one tool reaches only those; `[]` reaches nothing; a removed entry matches nothing |
  | D306, D339, D340 | an agent key sees only read-only tools; a grant needs approval; a changed definition makes it stale |
  | D342 | `--as` works, ends with the session and with Run, and is refused on the other paths |

- [ ] **Step 2: Run each new and changed suite once on a fresh stack**
  (WSL2), then every suite once, `scale` last: `make e2e` equivalents
  (`cargo test -p sekisho-e2e -- --ignored --test-threads=1`). Record the
  numbers. Anything that fails is investigated; a timing test is repeated
  alone, not with the set.
- [ ] **Step 3: `make check` in WSL2** (minus the e2e target, which Step 2
  already ran once); `pin-versions.sh --lock --since <first commit of
  this plan>` clean.
- [ ] **Step 4: Docs.** `docs/README.md`'s list of what isn't proven end to
  end: remove what this plan proved, add what it didn't (a negotiated
  hybrid group (D344), the fork image index digest if the user hasn't
  pushed it, Kubernetes service-account exchange (plan 8), the audit
  records (plan 6)). The README's status paragraph. Check every page this
  plan touched against the code (`docs/agents.md`, `environments-and-keys.md`,
  `people-and-sign-in.md`, `a2a-agents.md`, `mcp.md`, `gateway.md`, `cli.md`,
  `api.md`, `budgets-and-spend.md`, `running.md`, `catalogs-and-toolkits.md`).
- [ ] **Step 5: Audit.** `auditing-sekisho-docs` skill: 346/346.
- [ ] **Step 6: Independent review.** A fresh-context Opus agent at high
  effort reviews the plan's whole commit range, code and `docs/`, against
  this plan's Review Focus, its decisions and the rules above (the
  independent-review section below says what it checks). Fix every
  Critical and Important finding in a follow-up commit (asking first), then
  record the minors in the ledger.
- [ ] **Step 7:** Ask, then commit `test: acceptance for agents and narrower
  keys; docs and status`.

---

## Spec coverage

| Design | Task |
|---|---|
| 9.1, D327: ES384 tokens | 1 |
| D331: hybrid key exchange | 2 (the user pushes the fork branch and tag) |
| 9.14: agents, access levels, groups, spend | 3, 4, 5 |
| 9.14: keys, creators, offboarding | 4 |
| 9.14: Call, caller identity | 6 |
| 9.14: acting as an agent | 9 |
| 9.5: keys narrower than their environment | 7 |
| D306: agents start read-only | 8 |
| 9.14: audit | `tracing` events in Tasks 4–9 (D345); the records are plan 6's |
| Obot's service accounts correction (9.14 "How the others do it") | the design, when this plan was written |

## Self-review

- **Coverage:** every row of the plans index's 5b entry (agents as service
  accounts; Run, Call, Manage; keys; spend; groups; caller token; `--as`;
  offboarding; narrower keys; read-only default; ES384; the hybrid
  exchange) has a task above.
- **Names:** `AgentName`, `AgentLevel`, `AccessGrant`, `Subject`,
  `held()` (Task 3); `create_agent_key`, `rotate_agent_key`, `key_refusal`
  (Task 4); `may_call`, `CallerKind`, `Actor` (Task 6); `Reach`,
  `tools_header`, `TOOLS` (Task 7); `ToolDef`, `record_probe`,
  `request_grant`, `approve_grant` (Task 8); `DelegatedClaims`,
  `Authenticated::Delegated`, `delegated_refusal` (Task 9). Each is
  defined in the task that creates it and used only in later ones.
- **Decisions:** D334 (3), D335 (3, 5), D336 (4), D337 (7), D338 (7), D339
  (8), D340 (8), D341 (6), D342 (9), D343 (1), D344 (2), D345 (4–9), D346
  (7, 8).
- **Open items for the owner** (flagged when the plan is handed over):
  D344 ("offered", not "negotiated"); D336's revoke, which changes 9.14's
  "become invalid"; D339 and D340's reading of D306 (every grant needs the
  owner's approval, tied to the definition's digest); the all-replicas-at-once
  ES384 upgrade; agents that pinned `EdDSA`; whether an agent principal
  under `--as` may call linked agents (here: no).

## Independent review

When Task 10 is done and before the user pushes, a reviewer with a fresh
context, on the most capable model (Opus, high effort), reviews the range
from this plan's first commit to HEAD: the code, and `docs/` and the README
against the code as built. For the code: the Review Focus, the security
rules above (nothing widens; fail closed; `NULL` ≠ `[]`; no Sekisho token
upstream; the algorithm from the stored key), races between the cache and
store changes, and every place an agent, a limited key or a delegated token
could reach more than its rules say. For the docs: that every claim the
range touched is true (statuses, error codes, fields, limits, settings,
defaults, examples); that everything it changed that anyone can see is
documented and nothing is still described the old way; that the "not yet
proven end to end" list is honest; and that links and anchors resolve. Wrong
docs are findings like wrong code, graded by their effect. Fix every
Critical and Important finding; record the minors in the ledger.
