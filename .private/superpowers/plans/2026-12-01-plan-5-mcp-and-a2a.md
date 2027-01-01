# Plan 5: MCP and A2A — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every environment has one governed MCP endpoint that coding
tools sign in to themselves. It combines the environment's remote MCP
servers, each called with the person's own account and only for allowed
tools, and carries a tool for each A2A agent. A2A clients reach the same
agents on governed routes.

**Since 2026-12-08 (D310):** the gateway is our patched fork of agentgateway
v1.8.1 (`ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-1`), which
fixes the config watch and gives an MCP server its own address in `Host`.

**Architecture:**
- **agentgateway v1.8.1 carries the traffic.** Each environment gets one
  named MCP route with a target per remote server, plus a target for
  Sekisho's own MCP server. Each A2A agent gets a JSON-RPC route and its
  pinned card.
- **Over SSH and in CI, tools start `sekisho mcp <env>`,** a local MCP
  server that forwards to the endpoint with a token for it alone
  (D279–D281).
- **`extAuthz` checks every MCP and A2A request**, sessions and keys
  alike. `mcpAuthentication` isn't used (D251). The route then removes
  every credential the client sent. `extAuthz` passes on a 60-second
  subject token, which agentgateway exchanges at Sekisho for the person's
  token for that one server (RFC 8693, D255), and only for the URL the
  gateway is about to call (D292).
- **Sekisho is the OAuth server for MCP clients.** Their tokens work on one
  environment's MCP endpoint and nowhere else (RFC 8707, D252). Once
  people approve a client, they can connect their accounts.
- **A private services listener** serves the token exchange and the
  built-in MCP server (D270). The `ext_proc` hook ends streams, binds MCP
  sessions to people and answers servers' sign-in challenges.

**Tech Stack:** as plans 1–4 (Rust 1.100.0, edition 2024, axum 0.8.9,
sqlx 0.9.0, tonic and prost, hyper 1.12.0 with hyper-rustls 0.27.10 and
`ring`, jsonwebtoken 11.1.0). New: `rmcp` 3.10.0 (2026-11-12, checked on
2026-12-01 with `pin-versions.sh`), server features only; the test kit
also uses its client. The A2A client is hand-written (D269), because
`a2a-client-lf` runs a vendored `protoc`. agentgateway **v1.8.1**
(`b22a72a0`, 2026-12-01) replaces v1.7.0 in Task 1: D246 took v1.8.0 at
once, and D288 moved to v1.8.1, tagged the same day. v1.8.1 changes none
of the MCP, A2A, `extAuthz`, `ext_proc` or token-exchange code, and its
`schema/config.json` and `catalog/model-catalog.json` have the same blob
hashes as v1.8.0's (diffed 2026-12-06), so the facts this plan read at
v1.8.0 hold for it. PostgreSQL 19
(bumped from 18 in its own commit on 2026-12-03, before this plan);
Dex is unchanged.

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`:
sections 4 (goals 7 and 8), 9.1 ("MCP clients sign in themselves"), 9.4,
9.5, 9.7, 9.8, 9.9 (quarantine), 10, 11, risks 1, 3, 10, 11, 12 and 14,
and D246–D273, D276–D282 and D288–D297 in section 14. Research, in
`.private/research/`: `mcp-a2a-ach-obot-standards.md`, `a2a.md` and
`agent-credentials.md`.

**Review before execution (2026-12-06):** an independent Opus review of
this plan ([findings](2026-12-06-plan-5-review.md)) found one Critical,
five Important and 15 minors. All are applied here, with the owner's
D288–D291 and our calls D292–D295. ACH was read again at `889ebdc` and
Obot at `ab950ea6e`.

**Revised the same day after a Hacker News sweep**
(`.private/research/hacker-news-2026-12.md`; Notion's server was found
adding upsell text to its instructions): remote servers' instructions
are dropped by default, and a catalog entry can keep them (the owner's
D296). An `mcpGuardrails` transform writes `instructions` itself, never
forwarding agentgateway's merged text (D297): Task 2's row 23, Tasks 6,
11, 14 and 17.

**Starting point:** `main` at `03737cf`, which records D288–D295 in the
README and the docs audit, after `6a6fc0f` (PostgreSQL 19). Earlier,
`5bf732e` recorded this plan's first decisions. Call it `<start>`.

**Out of scope:**
- agents as service accounts, Run, Call and Manage, keys narrowed to some
  models, servers or tools, and A2A entries linked to agents (plan 5b).
  This plan leaves 5b the caller token (D266) and the per-caller server
  list (D256);
- recording MCP and A2A calls, refusals and account events (D274, D275),
  and reports by coding tool (plan 6). This plan logs refusals with
  `tracing`, and D179's audited refusal becomes an audit event in plan
  6. Plan 5 only delivers `x-sekisho-tool` (D273);
- the web pages for connections and MCP settings (plan 7). Until then:
  the API, `sekisho connections` and the consent page;
- MCP 2026-07-28 in `sekisho mcp`, which speaks 2025-11-25 and earlier
  (D280);
- hosted MCP servers; the A2A REST and gRPC bindings (D265); push
  notifications (D248); Gemini CLI's own remote-agent files (D101).

## What ACH, Obot and the standards say (rule 7)

Read again on 2026-12-01, at the owner's request, after this plan's first
version: ACH `97dabcd`, Obot `508b6443d`, the MCP 2026-07-28
authorization pages and its security best practices, RFC 8707 and the
CIMD draft. Read, never run. The full comparison, sources and reasons are
in `.private/research/mcp-a2a-ach-obot-standards.md`. LiteLLM facts come
from the 2026-11-12 A2A research.

| Question | ACH | Obot | Sekisho, and why |
|---|---|---|---|
| What an MCP client's token reaches | Everything: one audience for every client | Its `resource`, with MCP-only groups | One endpoint. That endpoint takes only its own tokens and environment keys, as MCP requires (D252) |
| Who may register | Anyone: limits per address and per replica, from a real rollout | Anyone, and CIMD | Pre-registered, CIMD, then registration, which MCP now calls deprecated. ACH-like limits and no limit on the total, which anyone could fill (D253) |
| Redirects | Loopback on any port; listed hosts | What was registered | Exact URIs, with any loopback port (D253) |
| Consent | None of its own in the code flow | Approve, connect servers, then the code | Obot's order, which MCP requires, with the scopes and the redirect host shown (D254) |
| Does a server need sign-in? | `initialize` and `tools/list` | Its ADR: no check in advance is reliable, so real challenges count | Both requests, and a real challenge overrides them (D261, D278) |
| A server's 401/403 | Points the client at ACH | A 403 that starts the client's own sign-in | A tool error with a link, which works in every tool (D262) |
| Stored upstream tokens | None; a broker keeps them | Encrypted, with the client and endpoints that issued them; a late refresh can't replace a newer grant | The same, keyed also by URL and scope cap. The admin's secret goes only to its own issuer (D260) |
| OAuth scopes | No scopes | They only grow | Capped (D179) |
| Keys and people's accounts | Always their owner's | Only on servers the key lists | Only if the owner allowed it (D249); plan 5b adds lists of servers |
| Keys in MCP clients | Plain text in each tool's config | A bearer header | In CI, the local bridge reads `SEKISHO_KEY`, and no file holds it (D276, D280) |
| MCP sign-in over SSH | A device code for its own CLI's calls; for coding tools, pasting the callback URL or `ssh -L` | Its sign-in helper still listens on a local port; its FAQ suggests `mcp-remote` for clients that can't sign in | `sekisho mcp`, a local bridge that every tool starts, using the CLI's sign-in (D279–D281) |
| MCP session ownership | — | A database record (#8409) | A MAC, with no database write (D263) |
| Tokens with the wrong purpose | Refuses audiences its own services accept | — | That, and a different `typ` (D265, D266) |
| Agents as MCP tools | One server per agent; polls up to 30 min; its code notes two shortcuts | No A2A | One tool per agent; stops at 270 s and the answer can be fetched later; without those shortcuts (D268) |
| Caller identity to agents | A JWT in `Authorization`, which LiteLLM drops unless configured | — | Opt-in per agent (D247), in a header of its own (D266) |
| Account events | Connecting a ChatGPT subscription; not MCP clients | Server log only | Recorded by plan 6, refusals included (D274, D275) |
| A client's address | The first `X-Forwarded-For` value, which a client can fake | The last value, right behind only one proxy | Only from proxies the operator trusts (D277) |

## Global Constraints

Values from the design, and rules for this plan. Every task includes them.

- **Only its own tokens.** An MCP endpoint takes tokens bound to it, and
  environment keys. Never the CLI's tokens, another endpoint's, or an
  upstream's. No token that isn't for a server is sent to it.
- **A token goes only to the URL it was issued for (D292).** Every
  exchange carries the URL in the gateway's own config as its `resource`,
  and Sekisho answers only when it equals the server's current URL. A
  gateway on an old config gets `invalid_target`, never a token.
- **OAuth secrets go only to the issuer that gave them.** A server's
  metadata can't change where a client secret or refresh token is sent.
- **Sekisho's own addresses** are refused as MCP servers and agents: the
  public and gateway URLs (`SEKISHO_PUBLIC_URL`, `SEKISHO_GATEWAY_URL`),
  and, for sources that allow private networks, the internal ones too:
  `SEKISHO_SERVICES_TARGET` and every host and port in `HookTargets`
  (hooks, rate limit, the gateway's own listener). They would loop, and a
  token made for them could be used on Sekisho. One function,
  `sekisho_outbound::is_own_address` (Task 4), decides it for servers and
  agents alike, by host and port after resolving, so `sekisho:9082` and
  its IP both match.
- **Fail closed, always (D293).** An MCP or A2A request Sekisho can't
  check is refused. MCP and A2A routes render `extAuthz` with
  `failureMode: deny` and `extProc` with `failClosed` whatever
  `SEKISHO_HOOKS_FAIL_OPEN` says, since session binding, the answer to a
  server's refusal and the cards' access check all need the hooks. They
  never carry an `extAuthz` `cache`, and every exchange sets
  `cache: { maxEntries: 0 }`, because agentgateway caches exchanged
  tokens by default (v1.8.0 `http/auth/oauth/mod.rs:552-560`).
- **A Sekisho token never reaches an MCP server or an agent.**
  agentgateway copies the client's headers to every MCP target
  (`IncomingRequestContext::apply`). So each route removes
  `authorization`, `x-api-key`, `api-key`, `x-goog-api-key`, `cookie`,
  `proxy-authorization` and `x-sekisho-*` after the hooks and before the
  backend. Upstream credentials are added per target.
- **An upstream challenge never reaches the client:** no status 401 or
  403 and no `WWW-Authenticate` from a server, and no bare error from a
  failed exchange (D295).
- **Two routes per MCP endpoint (D309).** `mcp-<env>` (public) has both
  hooks and proxies to `mcp-<env>-inner` on a gateway bound to
  `127.0.0.1:3001`, which has the tool rules, the instructions transform
  and the targets. Task 2's rows 5 and 18 hold only this way
  (`.private/research/spike-mcp.md`, "The split route").
- **No sign-in past Sekisho (D291).** Clients never declare URL-mode
  elicitation to a server, and a URL-mode request that arrives anyway
  becomes a tool error naming no URL. Form questions pass.
- **No server's instructions unless kept (D296, D297).** The
  `initialize` and `server/discover` answers clients get carry only
  `instructions` Sekisho wrote: nothing, or the kept servers' text as
  Sekisho itself read it. agentgateway's merged text is never forwarded.
- **Server URLs have no query (D294).** agentgateway keeps only a
  target's path (v1.8.0 `types/local.rs:2186-2205`), so a remote MCP
  server's URL with a query, user info or a fragment is refused.
- **No existence oracle.** Before sign-in, `/env/<name>/mcp` and
  `/env/<name>/a2a/…` answer the same for every well-formed name.
- **Two paths, one policy:** a person's session and an environment key go
  through the same checks, and so do an agent's tool and its A2A route.
- **Every route has an explicit, stable name.** agentgateway names a route
  without one `route{idx}` and ties sessions to its backend's name, so one
  new environment could end other teams' sessions.
- Config changes never end running streams, except those using a
  quarantined server (D264). A revocation ends a stream within 2 s, and
  quarantine or a config change is live within 5 s.
- Secrets are sealed with `SecretBox`: upstream tokens, client secrets,
  agent credentials, personal header values and the two gateway secrets.
  Tokens handed out are stored only as SHA-256. `Debug` output and errors
  never show any of them.
- Every request Sekisho makes goes through `sekisho-outbound`: addresses
  checked and the connection pinned to them, no redirects, a time limit
  and a size limit. CIMD is always `https` and never a private address.
- Scopes are matched as exact strings. A cap only ever narrows.
- MCP and A2A calls cost nothing and don't check budgets.
- Names: crates `sekisho-*`, variables `SEKISHO_*`, headers
  `x-sekisho-*`. LF line endings. Migrations 0001–0014 never change.
- **Dependencies:** a new crate version must be at least 14 days old.
  After any change to `Cargo.lock`, run `bash
  .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since
  HEAD` and apply the pins it prints. agentgateway v1.8.1 is the only
  exception (D246, D288).
- **Test first.** Before each commit, `cargo test -p <crate>` for the
  crates touched, then `cargo fmt --check` and `cargo clippy --workspace
  --all-targets -- -D warnings`. Run `cargo test --workspace` at the end
  of Tasks 1, 4, 8, 11, 13, 15b and 16. Database tests need Docker Desktop.
- **Bookkeeping, at every step:** tick its box, and add a line to
  `.superpowers/sdd/2026-12-01-plan-5-mcp-and-a2a/progress.md`. After
  each task, update the plans index, `CLAUDE.local.md` and this plan
  where what was built differs, and **update `docs/` in the same task**.
  Docs describe the code as built, not the plan.
- **Commit only after the user's yes,** on `main`, with the listed paths.
  Never commit anything under `.private/`. The user pushes. "Ask, then
  commit" in every task means: `git commit -- <paths>` with exactly that
  task's **Files** and **Docs** paths (Cargo files and migrations
  included), never `.private/`, `.superpowers/` or `CLAUDE.local.md`,
  and only after `git status --short --ignored` shows nothing else
  staged. A step that edits the design (Task 17 Step 5) edits a private
  file, which is never committed.
- **Independent review at the end.** A reviewer with a fresh context, on
  the most capable model, reviews the whole commit range before it is
  pushed: the code, and also `docs/` and the README against the code as
  built. For the docs it checks that:
  - every claim the range touched is true (statuses, error codes, fields,
    limits, settings, defaults, examples);
  - everything that changed for anyone is documented, and nothing is
    still described the old way;
  - the "not yet proven end to end" list is honest, and links resolve.

  Docs that lead to an insecure setup, a broken install or a wrong spend
  figure are Important. Fix every Critical and Important finding.

## Review Focus

Failure modes the spec implies but doesn't name, most likely first. The
task named owns each test.

1. **A person connects or disconnects a server mid-session.** The target
   list changes, so agentgateway answers 404 for the old session. The
   client starts a new one, and its other servers keep working (Task 11;
   Task 17 checks each real tool).
2. **Two tool calls refresh an expired upstream token at once,** and the
   server rotates refresh tokens. One refresh happens, both calls work,
   and a caller that hangs up doesn't lose the rotated token (Task 8).
3. **A connect link is forwarded to a colleague.** It must never attach
   the colleague's account to the sender (Task 8).
4. **A server that lists its tools to anyone refuses a call.** The check in
   advance says no sign-in is needed. The refusal itself must turn sign-in
   on, or no one could ever connect (Task 12).
5. **A push configuration hidden by a repeated JSON key or by
   `snake_case`,** which another parser would read, is refused (Task 13).
6. **A gateway on an old config** (Sekisho away; or, before the patched
   build, a missed write, D162, reversed by D311)
   still routes `github` to the server's old URL after an applied update
   moved it, or after the name passed to another entry. The person has
   connected at the new URL. The exchange answers `invalid_target`, and
   the old URL receives no token (D292; Task 9, Task 17).
7. **A connected server refuses its token during a fan-out,** so
   agentgateway just leaves it out of `tools/list`. Sekisho's own check
   marks the connection as needing sign-in, the server leaves the list,
   and the `connect` tool offers a link (D289; Task 14, Task 17).
8. **Ben sends `GetTask` with Ana's task ID** to an agent that sees one
   caller. He gets the unknown-task error, and the agent receives nothing
   (D290; Task 13).
9. **A dropped server writes `[github]` into its instructions** to pose
   as the kept `github`, which may send none. The client gets only text
   Sekisho read from `github` itself (D297; Tasks 11, 14).

## File structure

| Path | Responsibility |
|---|---|
| `crates/sekisho-outbound/` (new) | `Outbound`, moved from `sekisho-server/src/catalog/outbound.rs`; adds `open`, which streams the answer |
| `crates/sekisho-core/src/routes.rs` (new) | `RouteKind::of(path)`, MCP resource URLs and their metadata URLs |
| `crates/sekisho-core/src/subject_token.rs` (new) | The gateway's 60 s subject tokens |
| `crates/sekisho-core/src/caller_token.rs` (new) | Tokens naming the caller to an agent |
| `crates/sekisho-a2a/` (new) | `rules` (strict JSON, method allow-list), `card` (the served card), `client` (JSON-RPC, v1.0 and v0.3) |
| `crates/sekisho-mcp/` (new) | `discovery`, `clients`, `flow`, `scopes`, `connections`, `exchange`, `probe`, `tools`, `tasks`, `services` (the private router) |
| `crates/sekisho-store/src/mcp/` (new) | `names`, `servers`, `connections`, `links`, `agents` |
| `crates/sekisho-store/migrations/` | 0015 (sign-in), 0016 (catalog and key fields), 0017 (connections), 0018 (agents) |
| `crates/sekisho-auth/src/{clients,cimd,registration,consent}.rs` | MCP clients, how they register, and consent |
| `crates/sekisho-hooks/src/{mcp_guard,session_binding,a2a}.rs` | MCP streams, MCP session IDs, A2A requests |
| `crates/sekisho-gateway/src/render/{mod,mcp,a2a}.rs` | `render.rs` split; the MCP and A2A routes |
| `crates/sekisho-server/src/api/{connections,mcp_settings}.rs` | The API routes |
| `crates/sekisho-cli/src/commands/connections.rs` | `sekisho connections` |
| `crates/sekisho-cli/src/{mcp_bridge/,endpoint_token.rs}` | `sekisho mcp` and its tokens |
| `crates/sekisho-auth/src/exchange.rs` | The CLI's token for one endpoint's |
| `crates/sekisho-testkit/src/{mcp_server,upstream_oauth,a2a_agent}.rs` | Mock MCP servers (old and new protocol), an authorization server, and agents |
| `crates/sekisho-testkit/src/stand_in_hooks.rs` | Task 2's scriptable `extAuthz` (HTTP) and `ext_proc` (gRPC, on `sekisho-proto`) servers |
| `crates/sekisho-e2e/tests/{mcp,a2a}.rs` | End-to-end tests |
| `docs/mcp.md`, `docs/a2a-agents.md` (new) | Public pages |

---

### Task 1: agentgateway v1.8.1

Its own commit, before any feature. D288 pins v1.8.1 instead of v1.8.0
(D246's release, tagged the same day). A failed check here is fixed
before Task 2 starts. v1.8.1 adds, over v1.8.0, telemetry flushed
after the drain at shutdown, a buffer limit for LLM prompt-guard
webhooks, a clearer hybrid-mode error and Helm CRD packaging; nothing
this plan uses. What follows was read at v1.8.0 and holds for v1.8.1.

**Files:**
- Modify: `e2e/docker-compose.yml`, `.claude/CLAUDE.md` (pins table),
  `.claude/skills/working-with-agentgateway/{SKILL.md,validate.sh}`, and
  every file `git grep -l 'v1\.7\.0'` lists, except findings that are
  about v1.7.0 itself
- Replace, renamed for v1.8.1:
  `crates/sekisho-core/catalog/agentgateway-v1.7.0.model-catalog.json`
  and `crates/sekisho-gateway/schema/agentgateway-v1.7.0.config.schema.json`
- Modify: `crates/sekisho-gateway/src/render.rs`,
  `crates/sekisho-hooks/src/{ratelimit,tally}.rs` if the tests require it
- Test: `crates/sekisho-gateway/tests/{render.rs,golden/basic.yaml}`,
  `crates/sekisho-e2e/tests/{e2e,hosts}.rs`
- Docs: `docs/{README,gateway,providers-and-models,running,testing-on-linux-by-hand,budgets-and-spend}.md`,
  `README.md`

**Interfaces:**
- Produces: a config with `config.dns.maxTtl: 5s`, whether or not any
  model has prices (today `config` is written only when one does).

What changed since v1.7.0 (in v1.8.0) that this task has to prove:
- **A client that hangs up now stops the provider's stream** (#4174,
  #4285). v1.7.0 read it to the end, and the cut-off estimate was built
  on that. The charge must still be the prompt plus the answer relayed
  so far, never zero.
- **Bedrock uses its native endpoints by default** (#4300). Sekisho stays
  on Converse with `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true` (D250):
  the native endpoints need other IAM permissions and change which APIs
  reach which model. Moving to them is a later change.
- **Other changes:** the price catalog is much larger; Gemini streams
  without `alt=sse` arrive as a JSON array (#4554); dated model names are
  priced (#4549). The config watch bug (#4427) is still open, so D162's
  second write stays. *(2026-12-08: the patched build fixes it (D310),
  and the gateway agent now writes each version once, D311.)*

- [x] **Step 0:** Check that `cr.agentgateway.dev/agentgateway:v1.8.1`
  is published (`docker manifest inspect`) and record its digest in the
  ledger. If it isn't, use v1.8.0 throughout this task, tell the user,
  and note in the design (section 7) and `decisions.tsv` (D288) that the
  move waits for the image.
- [x] **Step 1:** Write the failing render test
  `dns_answers_expire_after_5_s_with_or_without_prices`: for a snapshot
  without priced models and one with them, the parsed config's
  `["config"]["dns"]["maxTtl"]` is `"5s"`, and the priced one still has
  `modelCatalog`.
- [x] **Step 2:** Run `cargo test -p sekisho-gateway dns_answers` and
  expect FAIL (no `dns`). Implement it, update the
  golden file for `dns` only, and expect PASS.
- [x] **Step 3:** Take both replaced files byte for byte from
  `git -C C:/Users/arind/Projects/agentgateway show v1.8.1:<path>`
  (`catalog/model-catalog.json` and `schema/config.json`). Check that
  each file's `git hash-object` equals `git rev-parse v1.8.1:<path>`
  (on 2026-12-06 both equalled v1.8.0's). Update the `include_*!` paths.
- [x] **Step 4:** Work through the skill's "After a bump" list at v1.8.1,
  and record each result in the ledger:
  - `supported_chat_formats`, with Converse forced on;
  - `is_anthropic_model` in `bedrock.rs` and `azure.rs`;
  - `ProviderPreset` (Nebius and CoreWeave are new; presets for them
    aren't in this plan);
  - `tokenizer.rs`, and the three protos, unchanged since v1.7.0;
  - `watch_files_with_options`, for #4427.
- [x] **Step 5:** In `e2e/docker-compose.yml`, change the image tag and
  add `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE: "true"` to the
  agentgateway service.
- [x] **Step 6:** Strengthen `a_cut_off_stream_is_charged_an_estimate`:
  after five chunks the client hangs up, and the test also asserts that
  - the mock saw its connection close before its last chunk;
  - the charge is more than the prompt alone costs and less than the
    whole answer costs;
  - exactly one charge appears, and it is still the only one after
    `TALLY_WAIT` + 5 s.
- [x] **Step 7:** Add the e2e test
  `the_gateway_follows_an_upstream_that_moved` (#2810). Start a second
  mock service on a network alias and call it. Stop it, then start
  another container with that alias, so its IP changes. Calls work again
  within 15 s, without restarting agentgateway.
- [x] **Step 8:** Build the e2e image as `CLAUDE.local.md` says, start a
  fresh stack, and run all e2e suites twice with `--no-fail-fast`, then
  `scale` once. Expected: 77 earlier tests plus the new one, twice, then
  `scale`. Investigate any spend figure that changed (the catalog and
  Gemini arrays are the likely causes), and record why before changing
  an expectation.
- [x] **Step 9: Docs.**
  - The pin becomes v1.8.1 everywhere. Findings proved only on v1.7.0
    keep saying so, and facts read at v1.8.0 may say v1.8.0.
  - `docs/running.md`: agentgateway must have
    `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true`. Without it, Bedrock
    needs other IAM permissions, and Sekisho's checks of which API
    reaches a model don't match what agentgateway does.
  - `docs/budgets-and-spend.md`: when a client hangs up, the provider
    stops too, and the charge is the prompt plus what was relayed.
  - `.claude/CLAUDE.md`: pin v1.8.1, "used before it was 14 days old for
    v1.8.0's MCP session fixes (D246, D288)". In the skill: the new facts,
    and `validate.sh`'s default tag.
  - The docs audit's `decisions.tsv`: D25's row no longer lists `claude`,
    where this task changes the pin, and D288's does.
- [x] **Step 10:** Run the workspace tests, clippy and the audit. Ask,
  then commit the listed paths:
  `feat(gateway): agentgateway v1.8.1, DNS answers kept at most 5 s`

**As built (2026-12-07):** v1.8.1's image index `sha256:d6298255…b695`.
`config.dns.maxTtl` is read only at startup, so `config` is now always
written (`DNS_MAX_TTL`). v1.8.1 stops Bedrock's stream on a hang-up too,
so `a_cut_off_bedrock_stream_is_charged_an_estimate` was strengthened like
the OpenAI test. The mock records how tagged streams end (`x-mock-stream-id`,
`GET /_streams`); `moved-model` is a second mock service. v1.8.1's catalog
drops 137 models v1.7.0 priced (documented in `docs/budgets-and-spend.md`;
plan 6 owns the check). e2e 79/79 twice, then scale.

### Task 2: Prove the gateway's MCP behaviour

Risks 1, 10, 11 and 14, and the gateway half of risk 12. The config
shapes below were checked against v1.8.0's schema while writing this
plan. **The behaviour was read in the source, not run.** Nothing after
this task depends on an unproved row. If a row fails, stop, record it,
and change the design with the user before Task 3.

**Files:**
- Create: `crates/sekisho-testkit/src/{mcp_server,upstream_oauth,stand_in_hooks}.rs`;
  `.private/research/spike-mcp.md` (private, never committed)
- Modify: `crates/sekisho-testkit/{Cargo.toml,src/lib.rs,src/main.rs}`
  (it gains `sekisho-proto` and `tonic`, already workspace dependencies),
  the workspace `Cargo.toml` and `Cargo.lock` (`rmcp` 3.10.0),
  `.claude/skills/working-with-agentgateway/SKILL.md`
- Test: `crates/sekisho-testkit/tests/{mcp_server,stand_in_hooks}.rs`
- Docs: none. Nothing anyone uses changes; the skill gets the findings.

**Interfaces:**
- Produces, as routes of `sekisho-mock-model` on port 8000:
  - `/mcp/{name}/{modes…}`: an MCP server with the tools `whoami`
    (answers with every request header it received), `echo`, `count`
    (per-session state), `slow` (progress every 5 s), `task` (answers
    with an MCP task) and `ask` (sends an elicitation, form or URL mode
    by its argument), one prompt and one resource. **Modes are path
    segments, never a query,** because agentgateway keeps only a target
    URL's path (v1.8.0 `types/local.rs:2186-2205`, D294): `era-old`
    speaks only 2025-11-25 and `era-new` only 2026-07-28; `auth-oauth`
    needs a token from the mock authorization server; `scope-a.b`
    answers 403 `insufficient_scope` to a token without both `a` and
    `b`. `/mcp/github/auth-oauth/scope-a.b` combines them. Every
    server's `initialize` and `server/discover` answers carry
    `instructions` holding a marker, `marker-<name>`; the mode
    `fake-heading` adds a line `[github]` to them.
  - `/upstream-oauth/`: an authorization server with RFC 8414 metadata,
    `iss`, PKCE, the `resource` parameter, dynamic registration, CIMD,
    rotating refresh tokens and revocation.
    `POST /upstream-oauth/control` sets the token lifetime, the scopes
    granted whatever was asked, refused refreshes, and an answer delay.
  - `GET /mcp-requests/{name}` lists the requests a server received, with
    their headers, path and query, so tests check what arrived upstream,
    not only statuses.
  - `sekisho_testkit::stand_in_hooks`: an `extAuthz` HTTP server and an
    `ext_proc` gRPC server on `sekisho-proto`'s vendored protos (compiled
    by `protox`, so no `protoc`), each driven by a script of answers per
    request: headers and metadata to add, a refusal, a session-ID
    rewrite each way, a body to replace. They record what they were sent.
    This machine has no `protoc` and can't install from PyPI without the
    user, so Task 2's stand-ins are Rust, not scripts.

- [x] **Step 1:** Write the failing `tests/mcp_server.rs`, using `rmcp`'s
  client, with one test for each:
  - an old-protocol server refuses `server/discover` and accepts
    `initialize`, and a new-protocol server does the reverse;
  - `count` is kept per session;
  - `auth-oauth` without a token answers 401 with a `resource_metadata`
    URL whose document's `resource` equals the server's URL;
  - a refresh rotates the token, and the old token then fails;
  - `whoami` returns a header the client sent;
  - `ask` sends a form-mode and a URL-mode elicitation on both
    protocols, as each specification shapes it.

  And `tests/stand_in_hooks.rs`: each scripted answer comes back as
  scripted, and what was sent is recorded, over gRPC and HTTP.
- [x] **Step 2:** Run them and expect FAIL. Implement the mocks on
  `rmcp`'s server features and expect PASS. Apply any lockfile pins.
- [x] **Step 3:** Run agentgateway v1.8.1 with the mocks and the stand-in
  hooks on a scratch Compose network, using a hand-written config of the
  Global Constraints' shapes: a named route with an exact path; `extAuthz`
  with response metadata and `failureMode: deny`; `extProc` with
  `requestBodyMode: buffered` and `failClosed`; a route
  transformation that removes credentials; row 23's `mcpGuardrails`
  processor; and an MCP backend with
  `prefixMode: always`, `failureMode: failOpen`, `sseKeepAlive: 1s` and
  `statefulMode: stateful` (v1.8.0 drops `listChanged` without it).
  Its remote targets look like this:

  ```yaml
  - name: github
    condition: '("," + extauthz.mcp + ",").contains(",github,")'
    mcp: { host: "http://mock:8000/mcp/github/auth-oauth" }
    policies:
      backendAuth:
        oauthTokenExchange:
          host: hooks:9082
          path: /oauth/exchange
          subjectToken:
            source: { expression: extauthz.subject }
            tokenType: urn:ietf:params:oauth:token-type:jwt
          audiences: ["urn:sekisho:mcp:<env>:github"]
          resources: ["http://mock:8000/mcp/github/auth-oauth"]
          clientAuth: { clientId: sekisho-gateway, clientSecret: "<secret>" }
          cache: { maxEntries: 0 }
      transformations:
        response: { set: { x-sekisho-mcp-server: "'github'" } }
  ```

  The stand-in hooks are `stand_in_hooks`, and the exchange is a stand-in
  route on the same server. Record a pass or fail with evidence for each
  row:

  | # | Must hold |
  |---|---|
  | 1 | Two people on one route each reach `github` with their own token. With `maxEntries: 0`, each upstream request makes one exchange, and a token swapped in the hook applies to the next call |
  | 2 | No mock server ever receives the client's `authorization` or `cookie`, whether it uses OAuth, a static header or no sign-in, on POST, GET and DELETE, on both protocols |
  | 3 | A false condition, or one that errors because `extauthz.mcp` is missing, contacts no server. With every remote target excluded, the endpoint still serves Sekisho's target |
  | 4 | With `failOpen`, a server that is down or answers 401 during a fan-out is left out, and the others' tools are listed |
  | 5 | A single `tools/call` that gets 401 or 403 reaches `ext_proc`'s response headers with the status, `WWW-Authenticate` and `x-sekisho-mcp-server`, and `ext_proc` can replace it with a 200 JSON body |
  | 6 | `ext_proc` gets the whole request body in `buffered` mode, and can change `mcp-session-id` both ways: on the request before agentgateway decodes it, and on the response |
  | 7 | `sseKeepAlive: 1s` passes through `ext_proc`, so an idle GET stream ends within 2 s of a revocation |
  | 8 | A changed set of passing conditions answers the old session 404, and a new `initialize` works. Adding another environment's route doesn't end any session |
  | 9 | After a target is removed from the config, a session opened before the change can't call its tools, prompts or resources |
  | 10 | Two agentgateways with the same `SESSION_KEY` serve each other's sessions: POST, GET and DELETE (risk 10) |
  | 11 | Without a credential, a known and an unknown environment's `/mcp` answer with the same status, headers (except `date`) and body for GET, POST, DELETE and OPTIONS, also when the unknown one reaches the `llm:` block (risk 11) |
  | 12 | With an old and a new server together, a new-protocol client falls back cleanly, and rules and exchange work the same. With only new servers it needs no fallback (risk 12) |
  | 13 | Beside another target, a task ID becomes `sekisho+<id>` for the client, and Sekisho gets `<id>` back on `tasks/get` and `tasks/cancel`. A client that doesn't declare tasks gets a plain answer (risk 14) |
  | 14 | Tool rules with `has(mcp.tool)`, `has(mcp.prompt)`, `has(mcp.resource)` and `has(mcp.task)` hide and refuse everything no rule allows |
  | 15 | `directResponse`'s `bodyExpression` builds the metadata document from `request.path`, and `extAuthz` runs before a static `directResponse`. An `extAuthz` refusal reaches the client with its own headers |
  | 16 | A target URL with a query reaches the mock without it (confirming D294's reason), and one with mode segments reaches it whole |
  | 17 | The exchange request carries `resource` equal to the target's URL in the config, form-encoded once per `resources` entry (D292). An `invalid_target` answer means the mock receives nothing |
  | 18 | **A failed exchange on a single `tools/call`** (run: 400, 500, 502, seen by `ext_proc` only through D309's split): for the exchange answering 400 `invalid_grant`, 401 and 503, record exactly what the client and `ext_proc`'s response phase get (status, headers, body), and that `x-sekisho-mcp-server` is absent. Expected from v1.8.0's source: 400, then 502 twice (`http/auth/oauth/transport.rs:40-58`, `proxy/mod.rs:520-523`). `ext_proc` can replace each with a 200 JSON body (D295) |
  | 19 | **A fan-out where one target answers 401 or its exchange fails:** record what, if anything, of it reaches `ext_proc` or the client (expected: nothing; the target is just left out). This is why D289's check exists |
  | 20 | **Server-to-client requests:** on both protocols, `ask` in form and URL mode. Record how each reaches the client (an SSE request on 2025-11-25; on 2026-07-28 within the result), what capability the client's `initialize` or request declares, whether `ext_proc` sees it in the response body, can drop the URL-mode capability from the request, and can replace a URL-mode request with a tool error. Also a `-32042` URL-elicitation error from a server (D291) |
  | 21 | **Body limits:** the largest MCP request body that passes `extAuthz` (`includeRequestBody`) and `extProc` buffering, and what the client gets just over it. If the schema has a setting, set it explicitly to 2 MiB; record the limit for Tasks 13 and 15b |
  | 22 | **Fail closed (D293):** with the stand-in hooks stopped, an MCP request and an A2A card request are refused, with `extAuthz` `deny` and `extProc` `failClosed` set on those routes, while a model route set to fail open still passes |
  | 23 | **Servers' instructions (D297):** a `kind: expression` processor with `methods: {"initialize": response, "server/discover": response}` and `transform: mcp.result.merge({'instructions': has(extauthz.instructions) ? string(base64.decode(extauthz.instructions)) : ''})`, the stand-in `extAuthz` answering `x-sekisho-instructions` (base64) only for those two methods. On both protocols, with one and two servers, the client gets the stand-in's text, or none, and never a mock's marker. Record: whether `has()` on a missing key is false rather than an error; whether clients get an empty string, and that `rmcp` accepts it; the largest header value that passes (4,096 characters of text, up to 12 KiB in UTF-8 and 16 KiB in base64, must; D302); that a failing transform refuses the `initialize`; and that the sessionless `server/discover` runs it too. If the expression can't read `extauthz.*`, use a `kind: remote` processor on an `ext_mcp` stand-in instead (D297's fallback), and record it |

- [x] **Step 4:** Write `.private/research/spike-mcp.md`: the config, each
  row's evidence and the latency added by a token exchange (the median of
  200 `echo` calls with and without it). Add the proved rows to the
  skill's table, headed "v1.8.1". Validate the final config with
  `validate.sh` and break one field on purpose. Tear the stack down.
- [x] **Step 5:** Tell the user the results. Ask, then commit the test
  kit, lockfile and skill paths:
  `test(testkit): mock MCP servers, an authorization server and stand-in hooks`

### Task 3: Tokens for one MCP endpoint

Today every access token has `aud: sekisho`, so any client that could
register would hold a token for the admin API.

**Files:**
- Create: `crates/sekisho-core/src/routes.rs`
- Modify: `crates/sekisho-core/src/{lib,session_token}.rs`,
  `crates/sekisho-hooks/src/{cache,credential,authz,extproc}.rs`,
  `crates/sekisho-auth/src/tokens.rs`, and every caller of `verify` or
  `authenticate` (`git grep -n 'session_token::verify\|authenticate('`)
- Test: in those modules; `crates/sekisho-hooks/tests/authz.rs`,
  `crates/sekisho-server/tests/api.rs`
- Docs: none. No client can get such a token until Task 5.

**Interfaces:**
- Produces:

  ```rust
  // sekisho_core::routes
  pub enum RouteKind { Model, Mcp(EnvName), A2a { env: EnvName, agent: EntryName, card: bool } }
  impl RouteKind { pub fn of(path: &str) -> Option<RouteKind>; }
  /// `<gateway_url>/env/<env>/mcp`
  pub fn mcp_resource(gateway_url: &str, env: &EnvName) -> String;
  pub fn parse_mcp_resource(gateway_url: &str, resource: &str) -> Option<EnvName>;
  /// `<origin>/.well-known/oauth-protected-resource/env/<env>/mcp`
  pub fn resource_metadata_url(gateway_url: &str, env: &EnvName) -> String;

  // sekisho_core::session_token: `verify` still accepts only AUDIENCE
  pub fn verify_for_resource(token: &str, key: impl Fn(&str) -> Option<PublicKey>,
      issuer: &str, resource: &str, now: OffsetDateTime) -> Result<SessionClaims, TokenError>;

  // sekisho_hooks::credential
  /// `Resource` takes only that resource's tokens. Both also take keys.
  pub enum Accept<'a> { Sekisho, Resource(&'a str) }
  // `authenticate` gains a last parameter: `accept: Accept<'_>`
  ```

- [x] **Step 1:** Write the failing tests:
  - `routes`: `/env/a/mcp` is `Mcp`; `/env/a/a2a/triage` and its
    `/.well-known/agent-card.json` are `A2a`, with `card` set only for
    the second; a model endpoint is `Model`. These are `None`:
    `/env/a/mcp/`, `/env/A/mcp`, `/env/a%2Fb/mcp`, `/env/a/mcp/x`,
    `/env//mcp`, `/env/a/a2a/` and `/env/a/a2a/x/y`.
    `parse_mcp_resource` accepts only exactly what `mcp_resource` builds:
    not a trailing slash, another origin, upper case, a query or a
    fragment.
  - `session_token`: `a_resource_token_is_not_a_sekisho_token` and the
    reverse; `a_resource_token_for_another_environment_is_refused`; and
    `a_token_of_another_type_is_refused` (a properly signed token whose
    `typ` isn't `JWT`).
  - hooks: with `Accept::Resource`, the CLI's token and another
    environment's are `InvalidToken`, and a key still works. A resource
    token on a model route gets 401 `invalid_token`.
    API: it gets 401 on `GET /api/v1/me` and on `GET /api/v1/users`, even
    for an admin.
- [x] **Step 2:** Run them and expect FAIL.
- [x] **Step 3:** Implement. `verify` keeps its strictness, so callers
  that don't change stay safe, and both functions require `typ: JWT`. The
  `ext_proc` guard picks `Accept` from `RouteKind::of(":path")`. Token
  revocation accepts either kind of token, still only from the client it
  was issued to.
- [x] **Step 4:** Run the crates' tests and expect PASS. Ask, then
  commit: `feat(auth): access tokens bound to one MCP endpoint`

### Task 4: MCP clients register

**Files:**
- Create: `crates/sekisho-outbound/` (moved with its tests, no change in
  behaviour), `crates/sekisho-auth/src/{cimd,registration}.rs`,
  `crates/sekisho-server/src/api/mcp_settings.rs`,
  `crates/sekisho-store/migrations/0015_mcp_sign_in.sql`,
  `crates/sekisho-store/src/oauth_clients.rs`
- Modify: `crates/sekisho-auth/src/{clients,lib,oauth,tokens,device}.rs`,
  `crates/sekisho-store/src/{install,sessions}.rs`,
  `crates/sekisho-server/src/{app,config,main}.rs`,
  `crates/sekisho-server/src/{api,catalog}/mod.rs`
- Create also: `crates/sekisho-core/src/client_address.rs`
- Test: those modules, `crates/sekisho-auth/tests/oauth.rs`,
  `crates/sekisho-store/tests/sign_in_state.rs`
- Docs: `docs/mcp.md` (new: signing in, settings), `docs/README.md`,
  `docs/{api,people-and-sign-in,running}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_auth::clients: clients are owned values now
  pub struct Client { pub id: String, pub name: String, pub kind: ClientKind, /* private */ }
  pub enum ClientKind { Cli, Tool, MetadataDocument, Registered }
  impl Client {
      pub fn allows(&self, grant: &str) -> bool;
      pub fn needs_resource(&self) -> bool; // every kind but Cli
      pub fn redirect_allowed(&self, uri: &str, extra_hosts: &[String]) -> bool;
  }
  pub async fn resolve(state: &AuthState, id: &str) -> Result<Option<Client>, ClientError>;
  pub struct ToolClient { pub id: &'static str, pub name: &'static str,
      pub redirects: &'static [&'static str] } // exact, without ports
  pub const TOOL_CLIENTS: &[ToolClient]; // one per tool

  // sekisho_core::client_address (D277), also for plan 6
  pub fn client_address(peer: IpAddr, forwarded_for: &[&str], trusted: &[IpNet]) -> IpAddr;

  // sekisho_outbound: Sekisho's public and gateway URLs, and its
  // internal targets (services, hooks, rate limit, the gateway listener)
  pub struct OwnAddresses { pub urls: Vec<Url>, pub internal: Vec<(String, u16)> }
  /// Same origin as one of `urls`, or the same host or resolved address
  /// and port as an internal target.
  pub fn is_own_address(url: &Url, resolved: &[IpAddr], own: &OwnAddresses) -> bool;
  ```

  `IpNet` is the `ipnet` crate's, at the version already in `Cargo.lock`.

- Migration 0015:
  - `oauth_clients(id text primary key, name, redirect_uris text[],
    created_at, last_used_at)`;
  - `resource text` on `auth_requests`, `auth_codes` and `sessions`, null
    for the CLI;
  - `consents(id_sha256 bytea primary key, user_id, client_id,
    client_name, redirect_uri, client_state, code_challenge, resource,
    browser_sha256, approved_at, expires_at)`, where `approved_at` is null
    until the person approves.

  Expired rows join the hourly purge.

Rules (D253):
- **Pre-registered:** `sekisho-<tool>` for each of the eight adapters,
  with **the exact loopback URIs that tool uses**, on any port. Read them
  in each tool's source, or its docs if it's closed, at the pin in
  `e2e/tools.Dockerfile`, and record where. A tool whose URI can't be
  found gets no pre-registered client, and uses CIMD or registration.
- **CIMD:** when `client_id` is an `https` URL with a path, and without
  user info, a fragment or dot segments. Sekisho fetches at most 5 KiB of
  JSON within 5 s. The document needs its own URL as `client_id`, a
  `client_name` of 1–64 visible characters, and at least one redirect
  URI. A document with a client secret, or an auth method other than
  `none`, is refused. Documents are cached for their `max-age`, between
  5 minutes and 24 hours, at most 1,000 at a time. Admins can limit the
  hosts documents come from (`metadata_document_hosts`, `null` for any).
- **Dynamic registration** (RFC 7591), kept for clients that support
  nothing better, since MCP has deprecated it: public clients only, with a
  random ID, 1–10 redirect URIs and at most 4 KiB. `application_type` is
  accepted and changes nothing. The limits follow ACH's, which come from
  real rollouts: 1 request per 10 s for each address, with bursts of 80;
  and 1 valid request per 5 s for each replica, with bursts of 300.
  Everything else is checked first, so bad requests never use up the
  second limit. Beyond either, the answer is 429 with `Retry-After`.
  **There's no limit on the total**, since anyone could fill it and lock
  everyone out. A client that never got a session goes after 24 hours, so
  one replica adds at most about 70 MiB in that time. One that did goes
  30 days after its last session. Admins can turn registration off.
- **A client's address (D277):** `SEKISHO_TRUSTED_PROXIES`, a list of IPs
  and CIDRs, empty by default. The connection's address is used unless it
  is trusted. Then `X-Forwarded-For` is read from the right, skipping
  trusted addresses, and the first other one is used. If a value isn't an
  address, the search stops at the last good one. Behind a proxy that
  isn't listed, everyone shares one limit, so `docs/running.md` says to
  list it.
- **Redirects:** `http` on `localhost`, `127.0.0.1` or `[::1]`. A URI
  registered without a port matches any port (RFC 8252 section 7.3). An
  `https` host that an admin allowed must match exactly. Custom schemes
  are refused. The CLI keeps its stricter rule.
- **Settings:** `GET` and `PUT /api/v1/mcp-settings` for admins:
  `{"allowed_redirect_hosts": [], "metadata_document_hosts": null,
  "dynamic_registration": true}`.

- [x] **Step 1:** Write the failing tests:
  - the redirect table: `http://localhost:1/cb` matches
    `http://localhost/cb`. Refused: another path, another loopback host,
    `http://localhost.evil.com/cb`, user info, a fragment, `myapp://cb`,
    and any `https` host an admin hasn't allowed;
  - CIMD against a local server: each rule has a refusal. Two requests
    within `max-age` cause one fetch. A host resolving to a private
    address is refused, and so is a redirect;
  - registration: a confidential client gets 400
    `invalid_client_metadata`. The 81st request in a burst from one address
    gets 429 and another address still works. The 301st valid request on a
    replica gets 429, but 1,000 invalid ones don't use up that limit. After
    2,000 registrations, another still works. When off, the route answers
    404 and the metadata has no `registration_endpoint`. The purge keeps
    clients that got a session;
  - addresses: no trusted proxy, one, and a chain of two; a faked first
    value; no header, a bad value, IPv6, and an untrusted peer that sends
    the header;
  - a CIMD host that isn't listed is refused before anything is fetched;
  - `is_own_address`: the public and gateway URLs with and without a
    default port, `sekisho:9082`, its resolved IP, and another port on
    the same host (not own);
  - each pre-registered URI matches on any port, and no other path does;
  - the metadata names `client_id_metadata_document_supported: true` and
    the registration endpoint.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3: Docs.** The three ways to register, their limits, the
  redirect rules, the settings and their defaults. List the new routes.
- [x] **Step 4:** Run the workspace tests. Ask, then commit:
  `feat(auth): MCP clients register by ID, metadata document or dynamically`

**As built:** seven pre-registered clients (none for Codex, whose callback
path depends on the server's URL). Until Task 5, `/oauth/authorize` refuses
MCP clients with `access_denied`. The store tests are in
`tests/oauth_clients.rs`. Rulings are in the ledger.

### Task 5: Consent and MCP sign-in

**Files:**
- Create: `crates/sekisho-auth/src/consent.rs`
- Modify: `crates/sekisho-auth/src/{oauth,tokens,pages,lib}.rs`,
  `crates/sekisho-store/src/{oauth_state,sessions}.rs`
- Test: `crates/sekisho-auth/tests/mcp_sign_in.rs` (new),
  `crates/sekisho-store/tests/sign_in_state.rs`
- Docs: `docs/mcp.md`, `docs/people-and-sign-in.md`

**Interfaces:**
- Consumes: `Client::needs_resource`, `parse_mcp_resource`.
- Produces: `GET` and `POST /oauth/consent/{id}`, and tokens whose `aud`
  is the session's `resource`. Task 8 fills in the page's servers through
  this trait, which by default lists none:

  ```rust
  #[async_trait]
  pub trait ConsentServers: Send + Sync {
      async fn list(&self, user: Uuid, env: &EnvName) -> Result<Vec<ConsentServer>, StoreError>;
  }
  pub struct ConsentServer { pub label: String, pub connected: bool,
      /// What Sekisho will ask this server for.
      pub scopes: Vec<String>, pub connect_url: Option<String> }
  ```

Rules (D252, D254):
- Every client but the CLI sends one `resource` at the authorization
  endpoint: a valid MCP resource of this install, whether or not that
  environment exists. A missing or wrong one answers `invalid_target`
  (RFC 8707). At the token endpoint it may be left out, but it can't
  change. The CLI can't ask for one.
- **The order, as MCP requires and Obot does:** sign in at Dex, approve
  the client, connect accounts (optional), then get the code. No code
  exists before the last step, and no connect link or connect cookie
  before approval. The server list comes only after approval, on
  `GET /oauth/consent/{id}/connect`. **Continue** there issues the code.
  An environment with nothing to connect skips that page.
- The approval page always shows the client's name, **the host of the
  redirect URI**, the environment and the person's email. For CIMD it
  also shows the document's host, and says Sekisho can't check the name.
  **A client whose redirects are all local gets a warning:** any program
  on this computer can claim to be it, so only approve a sign-in you
  started. The connect page shows **the exact scopes** Sekisho will ask
  each server for, or says the server chooses them. A person without
  access sees the same refusal as for an unknown environment.
- Both pages are bound to their browser by a cookie and a form token. They
  have `frame-ancestors 'none'` and last 10 minutes. The cookie is
  `HttpOnly` and, over `https`, `__Host-` and `Secure`. It is
  **`SameSite=Lax`, not the device page's `Strict`**. People arrive
  through redirects from Dex and from servers' sign-ins, where browsers
  don't send `Strict` cookies, and MCP requires `Lax`. The form token
  guards every POST. Approval sets `approved_at` once, and Continue
  deletes the row before it makes the code, so neither can be replayed.
  Deny deletes the row and answers `access_denied`.
- Access to the environment is checked again at the code exchange and at
  every refresh. Losing it answers `invalid_grant`.

- [x] **Step 1:** Write the failing tests:
  - sign-in gives a token with `aud` equal to the resource, and a refresh
    keeps it;
  - no resource, two, another origin's, and one changed at the token
    endpoint each answer `invalid_target`, and none of them issues a
    token;
  - no code exists before Continue, and no connect link or connect cookie
    before approval. A request for the connect page before approval is
    refused;
  - the page shows the redirect host, and the localhost warning when every
    redirect is local but not when one isn't;
  - a second approval, a second Continue, Continue before approval,
    another browser's cookie, a missing form token and an expired page are
    all refused;
  - the cookie's exact attributes over `http` and `https`, `SameSite=Lax`
    among them;
  - losing access between the code and its exchange, and before a
    refresh, answers `invalid_grant`;
  - an unknown environment's page has the same text as one the person
    can't use;
  - the client's name is escaped on the page
    (`<script>` becomes `&lt;script&gt;`);
  - every redirect to the client carries `iss`.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
**As built:** *Approve*, *Continue* and *Deny* all `POST
/oauth/consent/{id}` (`decision`); the connect page is `GET
/oauth/consent/{id}/connect`. Consents are stored in
`sekisho-store/src/consents.rs`. `AuthState.consent_servers` holds the
`ConsentServers` Task 8 fills (`consent::NoServers` until then). The device
endpoints refuse `resource` too.

- [x] **Step 3: Docs.** What people see when a tool signs in, what its
  token can and can't do, and how to end it (`sekisho logout` doesn't;
  the tool's own sign-out and an admin can). Check these against the
  code.
- [x] **Step 4:** Ask, then commit:
  `feat(auth): a consent page for MCP clients, tokens for one environment`

### Task 6: New catalog, environment and key fields

**Files:**
- Create: `crates/sekisho-store/migrations/0016_mcp_fields.sql`
- Modify: `crates/sekisho-catalog/src/{model,sekisho_format,environment,check}.rs`,
  `crates/sekisho-store/src/{environments,keys}.rs`,
  `crates/sekisho-server/src/api/{me,keys,environments}.rs`,
  `crates/sekisho-cli/src/commands/keys.rs`
- Test: the catalog format, environment, keys, API and CLI tests beside
  those files
- Docs: `docs/{catalogs,environments-and-keys,api,cli}.md`

**Interfaces:**
- Produces:
  - `McpServerSpec.oauth_scopes: Option<Vec<String>>`, for remote servers
    only. `None` means uncapped. An empty list is refused;
  - `McpServerSpec.sign_in: SignIn` (D278), for remote servers only:
    `auto` (the default), `oauth` or `none`, for a server that works
    without sign-in but also offers it;
  - `McpServerSpec.instructions: ServerInstructions` (D296), for remote
    servers only: `drop` (the default) or `keep`;
  - `A2aAgentSpec.caller_identity: bool`, `false` by default;
  - `McpServerUse.scopes: Option<Vec<String>>` (D271), written
    `{server, tools, scopes}`. Toolkits have no such field;
  - `Delivered.scopes`, the environment's own narrowing only;
  - `EnvKey.personal_connections: bool`, `false` by default.
- Migration 0016: `environment_entries.scopes text[]` and
  `env_keys.personal_connections boolean not null default false`.

The new fields are left out of the stored form when unset
(`skip_serializing_if`), so digests don't change and no entry looks
updated. Both formats refuse a scope that isn't an RFC 6749
`scope-token`, or repeats. `sign_in: none` with `oauth_scopes` is refused. `instructions: keep` on a local server is refused: a tool reads a local server's instructions itself. With both lists set, an environment's scopes
must be a subset of the entry's. If an applied update later drops one,
the cap is what's left, and an empty cap means no one can connect.
`PATCH` can't change `personal_connections`, so a suspicious owner makes
a new key instead of widening one already copied elsewhere.

**Server URLs (D294).** A remote MCP server's `url` with a query, user
info or a fragment is refused by `check_source`, so at sync, by
`sekisho check` and in Git mode, with a message saying agentgateway
would drop the query. An entry already applied with one keeps its row;
Task 11 leaves it out of the config with a warning, and its page says
why.

- [x] **Step 1:** Write the failing tests:
  - both formats round-trip, and each refusal above has a test with its
    message;
  - **digests don't change:** fixed SHA-256 values for one remote
    `McpServerSpec` and one `A2aAgentSpec`, computed on the commit before
    this task, still match;
  - an environment's scope outside its entry's cap is a 422 on
    `mcp_servers[0].scopes`, and Git mode reports the same;
  - narrowing a server that only a toolkit brings means listing it in the
    environment. The delivered scopes are then the environment's, and the
    tools are still unioned;
  - a key made without the field gets `false`. `true` survives a read
    and shows in `sekisho keys list`. `sekisho keys create
    --personal-connections` sets it;
  - a remote server's URL with `?x=1`, `#f` or `user@` is refused with
    its message, by sync and by `sekisho check`; one with an encoded `?`
    in the path is accepted as a path;
  - `instructions` is `drop` when unset, in both formats (Obot's has no
    such field), and `keep` on a local server is refused with its
    message.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3: Docs.** Each field, with an example. For
  `personal_connections`, say plainly that anyone with that key acts as
  its owner on their connected servers. In `docs/catalogs.md`, a remote
  server's URL can't have a query, and why; and `instructions: keep`,
  without which a server's instructions never reach a tool.
- [x] **Step 4:** Ask, then commit:
  `feat(catalog): OAuth scope caps, caller identity, keys that use connections`

**As built:**
- An environment's `scopes` are also refused on a local server and on one
  with `sign_in: none`. Any `sign_in` on a local server is refused.
- The query refusal is `source::mcp_url`, for MCP server URLs only; A2A
  URLs keep queries.
- Keys: `create_key_with(.., personal_connections)`; `create_key` passes
  false. Keys have no PATCH route at all.
- `delivered[].scopes` is left out when unset, and is the environment's own
  row, even after the entry's cap drops one of them. **Whatever asks a
  server for scopes must intersect them with the applied entry's cap** (an
  empty result: no one can connect).
- `docs/api.md` is only a route table, so it didn't change.

### Task 7: Connections in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0017_mcp_connections.sql`,
  `crates/sekisho-store/src/mcp/{mod,names,servers,connections,links}.rs`
- Modify: `crates/sekisho-store/src/{lib,notify,offboarding,users,install,keys}.rs`
- Test: `crates/sekisho-store/tests/mcp.rs` (new)
- Docs: none. Nothing uses the tables until Task 8.

**Interfaces:**
- Produces:

  ```rust
  /// One remote server of an environment, as the gateway and the hook see it.
  pub struct EnvServer {
      pub target: String,            // its name on the endpoint
      pub entry: EntryKey, pub entry_id: Uuid,
      pub url: String,
      pub cap: ScopeCap,
      pub tools: Option<Vec<String>>,
      pub fixed_headers: Vec<(String, String)>,
      pub sign_in: ServerSignIn,
  }
  pub enum ServerSignIn {
      Unknown, None, OAuth,
      PersonalHeader { name: String, prefix: Option<String> },
      Unsupported(String), // why, shown to admins
  }
  /// `None` is uncapped; `Some(vec![])` lets nobody connect. Sorted, unique.
  pub struct ScopeCap(pub Option<Vec<String>>);
  pub fn effective_cap(entry: Option<&[String]>, env: Option<&[String]>) -> ScopeCap;
  pub struct ConnectionKey { pub user: Uuid, pub entry: Uuid, pub url: String, pub cap: ScopeCap }

  impl Store {
      pub async fn env_servers(&self, envs: &[Uuid]) -> Result<HashMap<Uuid, Vec<EnvServer>>>;
      pub async fn save_connection(&self, b: &SecretBox, k: &ConnectionKey, c: NewConnection) -> Result<()>;
      pub async fn lock_connection(&self, k: &ConnectionKey) -> Result<Option<ConnectionLock>>;
      pub async fn connections(&self, user: Uuid) -> Result<Vec<ConnectionInfo>>; // no tokens
      pub async fn disconnect(&self, user: Uuid, id: Uuid) -> Result<Option<Disconnected>>;
      pub async fn connected_keys(&self) -> Result<Vec<ConnectionKey>>; // for the auth cache
  }
  pub struct NewConnection { pub access: Secret, pub refresh: Option<Secret>,
      pub expires_at: Option<OffsetDateTime>, pub scopes: Vec<String>,
      /// What issued the tokens; `None` for a personal header.
      pub issued_by: Option<IssuedBy> }
  pub struct IssuedBy { pub client: Uuid, pub issuer: String, pub token_endpoint: Url,
      pub revocation_endpoint: Option<Url> }
  /// The row, locked; dropping it changes nothing (as `RefreshLock` in plan 2).
  impl ConnectionLock {
      pub fn tokens(&self, b: &SecretBox) -> Result<NewConnection>;
      pub async fn replace(self, b: &SecretBox, c: NewConnection) -> Result<()>;
      pub async fn needs_sign_in(self, wanted: Option<Vec<String>>) -> Result<()>;
  }
  pub struct ConnectionInfo { pub id: Uuid, pub entry: EntryKey, pub url: String,
      pub cap: ScopeCap, pub needs_sign_in: bool, pub scopes: Vec<String>,
      pub wanted_scopes: Vec<String>, pub updated_at: OffsetDateTime }
  /// What to revoke at the server, now deleted here.
  pub struct Disconnected { pub issued_by: Option<IssuedBy>, pub tokens: Vec<Secret> }
  ```

  `Secret` is a new type, `sekisho_core::secret::Secret(String)`, with
  `expose(&self) -> &str` and a `Debug` that shows nothing. The `secrecy`
  crate isn't in `Cargo.lock`, and this doesn't need it.

- `ChangeKind` gains `McpServers` (sign-in modes and admins' OAuth
  clients, which change the gateway config) and `McpConnections` (people's
  connections, which don't).
- Migration 0017: `mcp_server_sign_in(entry_id, url, mode, metadata jsonb,
  checked_at, next_check_at)`; `mcp_oauth_clients(entry_id, issuer, kind
  admin|cimd|dynamic, client_id, secret_ciphertext, replaced_at)`;
  `mcp_connections(id, user_id, entry_id, url, cap_sha256, cap text[],
  status connected|needs_sign_in, access_ciphertext, refresh_ciphertext,
  expires_at, scopes, wanted_scopes, oauth_client_id (references
  mcp_oauth_clients), issuer, token_endpoint, revocation_endpoint,
  generation bigint, checked_at (D289, Task 14), created_at, updated_at,
  unique (user_id, entry_id, url, cap_sha256))`;
  `mcp_connect_links(token_sha256, user_id, entry_id, environment_id,
  wanted_scopes, expires_at, used_at)`; `mcp_connect_flows(state_sha256,
  link_sha256, browser_sha256, verifier_ciphertext, issuer, redirect_uri,
  consent_sha256, expires_at)`.

Rules (D257, D260):
- **Target names.** A server's target is its entry name. When two servers
  of an environment share one, or a server is called `sekisho`, it
  becomes `<name>-<source>`. If that still clashes, the config is refused
  for that environment only, with the reason in its status. Sekisho's own
  target is `sekisho`. The order of entries and toolkits never matters.
  `names::targets` is the only place this is worked out.
- **A connection keeps the OAuth client and endpoints that issued it,** and
  refreshes and revokes only with those. Replacing an admin's client sets
  `replaced_at` on the old one. The old one is kept until no connection
  uses it, so no one's refresh breaks. Deleting an admin's client instead
  ends its connections.
- **A sign-in that finishes late can't remove newer access.** Each flow
  stores the connection's `generation` when it starts (0 for none).
  Saving raises it. If the generation has changed and the stored scopes
  include one the new token lacks, the save is refused, the new token is
  revoked and the person starts again.
- A new URL or cap means a new key, so no earlier connection matches.
  Every `apply`, environment save and upgrade deletes connections that no
  current environment can use, in the same transaction, and marks their
  tokens for revocation.
- Disabling, offboarding or a refusal at Dex deletes the person's
  connections and their links. Deleting an entry or a source deletes
  theirs.
- `env_servers` leaves out quarantined, removed and unapplied servers.
- `EnvServer.sign_in` for config headers: every header with a fixed value
  goes to `fixed_headers`. One header a person supplies gives
  `PersonalHeader`, `Authorization` and `X-API-Key` included: the route
  removes the client's copy before the server's is added. Two or more
  give `Unsupported`. So does any header, fixed or personal, named
  `host`, `cookie`, `mcp-*`, `x-sekisho-*` or a hop-by-hop header.

- [x] **Step 1:** Write the failing tests:
  - target names: no clash, two sources, and an entry called `sekisho`,
    in every listing order;
  - `effective_cap`: none, the entry's, the environment's, their
    intersection, and an empty intersection that stays `Some(vec![])`;
  - **a new URL matches no connection:** save one, apply a revision with
    another URL, and `lock_connection` answers `None` and the row is
    gone; changing it back doesn't bring it back;
  - **replacing an admin's client:** old connections still refresh with
    the old client, new ones use the new client, and the old one goes
    with its last connection;
  - **two sign-ins that finish out of order:** the older one can't remove
    the newer scopes. The same two in order both save;
  - narrowing a cap retires only the wider connection. Another
    environment using the wider cap keeps its own;
  - disabling, offboarding, a refusal at Dex and deleting the source each
    leave no rows;
  - the ciphertexts hold none of the plaintext, and `Debug` shows no
    tokens;
  - a link works once and only until it expires, also when two requests
    use it at once.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3:** Ask, then commit:
  `feat(store): people's MCP connections, per server, URL and scope cap`

**As built** (Tasks 8, 9, 11 and 12 read this):
- `env_servers` answers `Result<Vec<EnvServer>, String>` per environment:
  the `String` is the name clash, for the environment's status.
- `save_connection(b, key, new, generation)`, with
  `connection_generation(key)` taken when the flow starts. `Conflict` means
  revoke the new token; `NotFound` means the person may no longer act.
- `disconnect(b, user, id)`; `Disconnected` also has
  `client: Option<RevocationClient { client_id, secret }>`.
- Retired connections wait in `mcp_revocations`. **Task 8 must revoke them:**
  `take_revocations(b, limit)` hands each out once.
- Clients: `set_admin_oauth_client`, `delete_admin_oauth_client`,
  `save_registered_client`, `server_oauth_client(b, entry, issuer)`.
- Sign-in state: `record_server_state(entry, url, &ServerState)`. Task 8
  adds `metadata`, `next_check_at` and the claim for the next check.
- Links: `create_connect_link`, `connect_link`, `use_connect_link`.
- `mcp_connect_flows` has no functions yet and also has `generation`; Task 8
  adds what else a flow needs (client, URL, cap, scopes) in its own
  migration.
- Quarantine keeps connections; removal from the source retires them.


### Task 8: Signing people in to MCP servers

**Files:**
- Create: `crates/sekisho-mcp/` with `discovery.rs`, `clients.rs`,
  `flow.rs`, `scopes.rs`, `connections.rs`, `probe.rs`,
  `crates/sekisho-server/src/api/connections.rs`
- Modify: `crates/sekisho-auth/src/{oauth,pages,lib}.rs` (the
  `AuthFlow::Connect` variant), `crates/sekisho-store/src/oauth_state.rs`,
  `crates/sekisho-server/src/{app.rs,main.rs,api/mod.rs}`
- Test: `crates/sekisho-mcp/tests/{discovery,flow,refresh}.rs`,
  `crates/sekisho-server/tests/connections.rs`
- Docs: `docs/{mcp,api,people-and-sign-in,running}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_mcp
  pub async fn connect_link(s: &McpState, user: Uuid, env: &EnvName, target: &str,
      wanted: Option<Vec<String>>) -> Result<Url, ConnectError>;
  pub enum Upstream { Token(Secret), NotConnected, NeedsSignIn, Unavailable }
  /// Refreshes first when the token has under 60 s left.
  pub async fn upstream_token(s: &McpState, key: &ConnectionKey) -> Upstream;
  pub fn choose_scopes(challenge: Option<&[String]>, supported: &[String], held: &[String],
      cap: &ScopeCap, as_scopes: &[String]) -> Result<Vec<String>, BeyondCap>;
  pub struct BeyondCap { pub refused: Vec<String>, pub cap: Vec<String> }
  ```

- Public routes: `GET /connect/{token}`, `GET /connect/callback`,
  `GET` and `POST /connect/{token}/header` (the personal header form),
  and `GET /oauth/mcp-client.json` (Sekisho's own CIMD document, only on
  an `https` public URL). That document and Sekisho's dynamic
  registrations list `grant_types: ["authorization_code",
  "refresh_token"]`, as MCP 2026-07-28 says clients should.
- API: `GET /api/v1/me/connections`;
  `POST /api/v1/me/connections` with `{"environment", "server"}` answers
  `{"url", "expires_at"}`; `DELETE /api/v1/me/connections/{id}`. Admins:
  `PUT` and `DELETE
  /api/v1/catalog/mcp-servers/{source}/{name}/oauth-client`, whose `PUT`
  takes `{"issuer", "client_id", "client_secret"}`. Environment keys can't
  use these.

Rules:
- **Discovery** follows the 2026-07-28 authorization specification:
  the challenge's `resource_metadata`, else the path-inserted and then
  the root well-known URL; then RFC 8414 metadata, else OpenID
  discovery, in the specification's order. The resource must have the
  server's origin and the same or a parent path, and no query, since
  server URLs have none (D294). As in Obot, a path with `%`, `;`, `\` or dot segments is
  refused, since proxies read them differently. The metadata's `issuer`
  must equal, character for character, the one asked for. PKCE with
  `S256` must be supported. Every URL is `https` (plain HTTP only in the
  e2e build). **Private networks:** every request to a server's
  authorization server (metadata, CIMD-backed sign-in, registration,
  token, refresh, revocation) is checked with the server's own source's
  `allow_private_network`, the same rule as the server itself, so a
  private server may use a private authorization server and a public one
  never reaches a private address.
- **Issuers (D260).** An admin's client belongs to the `issuer` given with
  it. If discovery finds another, connecting fails and tells the admin.
  The secret is never sent there. CIMD and dynamic clients are kept per
  issuer. Tokens and secrets go only to the endpoints in that issuer's
  checked metadata, and the stored ones after that.
- **Probing (D261).** A server applied, or at a new URL, is asked
  `server/discover`, or else `initialize` (with its notification), and
  then `tools/list`, all without a credential, because some servers only
  refuse `tools/list`. The session it opens is ended. A 401 at any step
  with usable metadata is `OAuth`. If all succeed, it is `None`. Anything
  else stays `Unknown` and is tried again after 1, 5 and then every 30
  minutes. Servers are checked again daily. (Amended 2026-12-31, the owner:
  an `Unsupported` server is tried again after 1, 5 and then every 30 minutes
  too. Only a known answer waits a day.)
- **A real challenge outweighs every probe.** Obot found that no check in
  advance is reliable, because some servers refuse only the call itself.
  When the stream hook sees a 401 from a `None` server (Task 12), its
  metadata is checked as above. If it is valid, the server becomes
  `OAuth` and stays so until its URL or `sign_in` changes. Later probes
  never undo that. If it isn't valid, nothing changes. So one challenge
  turns sign-in on for everyone, because a server that is sometimes open
  can't be told apart safely. An entry with `sign_in: none` keeps it
  open, and the call fails with the server's refusal.
- `static_oauth`, a list of `oauth_scopes` or `sign_in: oauth` always means
  `OAuth`. `sign_in: none` always means `None` (D278).
  (Amended 2026-12-31 and 2027-01-01: not while a refusal of its host or
  address is stored, which Task 7's ruling puts first. Such an entry's host and
  address are checked when it is new or its URL changes, and daily, without
  asking the server; after a refusal, after 1, 5 and then every 30 minutes. Once
  they pass, the state becomes `Unknown` and the entry's setting counts. A
  failed lookup keeps the state and is tried again at the same times.)
  A server at one of
  Sekisho's own addresses (`is_own_address`) is `Unsupported`. A change notifies
  `McpServers`. `Unknown` and `Unsupported`
  servers aren't served. Each probe checks the server's address with its
  source's `allow_private_network`; one that fails becomes `Unsupported`
  (and is tried again as above, since 2026-12-31), except that a failed lookup
  changes nothing when the entry settles the sign-in.
  agentgateway makes the calls themselves, so as for providers this
  isn't checked on every call, and plan 8's egress rules are the backstop.
- **Sekisho's client at a server (D260):** the admin's, else CIMD when
  the server supports it and Sekisho's URL is `https`, else dynamic
  registration. With none, the error tells the person to ask an admin.
- **Connecting (D259):** the link works once and for 10 minutes. Opening
  it signs the person in at Dex in that browser. If it isn't the link's
  own person, nothing is stored, the link is used up, and the page names
  no one. Then the browser goes to the server's authorization endpoint
  with `state`, PKCE, `resource` and the chosen scopes. The callback
  needs the same browser. Its `iss` follows the specification's table:
  an exact match when sent, and a refusal when the server advertises it
  but sends none. After a mismatch, nothing from the answer is shown, not
  even its error. From the connect page (Task 5), the link returns there,
  because the person has just signed in in that browser.
- **Scopes (D179):** the challenge's, else `scopes_supported`, plus those
  already held, all within the cap; `offline_access` only when the server
  offers it, and it never counts against the cap. If nothing was asked
  for, the cap itself is requested when there is one. A challenged scope
  outside the cap is `BeyondCap`. If the granted scopes go beyond the
  cap, the token is revoked and not stored. A missing `scope` in the
  answer means exactly what was requested (RFC 6749 section 5.1).
  `offline_access` counts as offered when it is in `scopes_supported`,
  even if the metadata has no `grant_types_supported` (Entra omits it;
  Obot `dae2cdd29`, 2026-12-04).
- **Refreshing** holds the connection's row and runs on a task the caller
  can't cancel, as Dex's does in plan 2. **The upstream request is
  limited to 10 s**, under agentgateway's exchange timeout, so a slow
  authorization server can't hold rows and pool connections for long.
  `invalid_grant` sets `needs_sign_in`. **A token that has expired with
  no refresh token is `NeedsSignIn` too, and sets `needs_sign_in`**, so
  the person gets a link rather than a failure (D295). A failed connection,
  a timeout or a 5xx changes nothing and answers `Unavailable`, or the
  old token while it is still valid. If
  saving a rotated token fails, saving is tried again after 100 ms and
  400 ms, as charges are. The old token is never sent again, because
  many servers would take that as theft.
- Disconnecting deletes the tokens first, then revokes them at the
  server, trying each one once. The answer says whether that worked.
- **The personal header form** has the OAuth connect flow's protections:
  opening the link signs the person in at Dex in that browser, and
  anyone else is refused exactly as above; the form is bound to that
  browser by the same `SameSite=Lax` cookie and a form token; it has
  `frame-ancestors 'none'`, `Cache-Control: no-store` and
  `autocomplete="off"`; the link is used up when the value is saved; the
  value is at most 4 KiB of visible ASCII and is never echoed back.

- [x] **Step 1:** Write the failing tests against `upstream_oauth`:
  - discovery: each way of finding the metadata, plus a refusal for a
    foreign resource, a resource with a query, each kind of unsafe
    path, an issuer that differs only by a slash, missing `S256`, plain
    HTTP, a redirect, a private address and an answer over 1 MiB;
  - **a server whose metadata changes to another issuer:** the mock at the
    new issuer never receives the admin's client secret or a refresh
    token, and the admin sees why;
  - clients: the order, and that a dynamic client is registered once for
    two people at once;
  - `choose_scopes`, as a table of every rule above, including
    `offline_access` in `scopes_supported` with no
    `grant_types_supported`;
  - Sekisho's metadata document and a dynamic registration both list
    `refresh_token`;
  - a private authorization server is reached for a source that allows
    private networks and refused for one that doesn't, at each step;
  - the flow: a wrong or missing `iss`, a callback in another browser, a
    reused `state` and a reused link are refused. **A forwarded link
    opened by someone else stores nothing for either person, and can't be
    used again;**
  - a token granted beyond the cap is revoked at the mock and not stored;
  - **two calls refreshing at once** make one refresh request and both
    get the new token. **A caller dropped mid-refresh** still stores the
    rotated token, so the next call works. A 503 keeps the old token;
    `invalid_grant` gives `NeedsSignIn`, and so does an expired token
    with no refresh token, which also sets `needs_sign_in`. An
    authorization server that never answers releases the row after 10 s
    with `Unavailable`;
  - probing: no sign-in; OAuth; a server that refuses only `tools/list`;
    down, then up; and each value of `sign_in`;
  - a real challenge turns `None` into `OAuth` and a later probe doesn't
    undo it. Invalid metadata, or `sign_in: none`, changes nothing;
  - saving fails twice, then works: one refresh request in all;
  - the personal header form stores the value sealed, and the value is
    never shown again. It refuses another person's sign-in, another
    browser, a missing form token, a reused link and framing, with the
    exact headers checked;
  - the API answers only the caller's own connections, refuses keys and
    never returns a token. The admin routes never return the secret.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3:** Put `ConsentServers` on the connect page, with
  **Connect** links and each server's scopes. Extend `mcp_sign_in.rs`:
  approve, connect a server, come back, continue, and the token works.
- [x] **Step 4: Docs.** Connecting and disconnecting, what a link does
  and who can use it, scope caps with an example, admins' OAuth clients
  and their redirect URI (`<public URL>/connect/callback`), how sign-in is
  detected, and one personal header per server.
- [x] **Step 5:** Run the workspace tests. Ask, then commit:
  `feat(mcp): people connect their accounts to MCP servers, within scope caps`

**As built** (Tasks 9, 11 and 12 read this):
- `McpState::new(store, secret_box, outbound, public_url, own)`; it is
  `AuthState.connections`, so `state.auth().connections` in the server.
- `connect_link(s, user, env, target, wanted)` answers `(Url, expiry)`.
- `upstream_token(s, &ConnectionKey)` is ready for the exchange (Task 9).
- `probe::challenged(s, entry, www_authenticate)` is for the stream hook
  (Task 12).
- Migration `0018_mcp_sign_in_flows.sql`; flows in `store/src/mcp/flows.rs`.
- `serve` runs `start_mcp_upkeep` every 30 s: due checks and revocations.
- Probe tests that send `MCP-Protocol-Version` over loopback fail on the
  maintainer's Windows machine and pass on Linux.

### Task 9: Subject tokens, the exchange and the services listener

**Files:**
- Create: `crates/sekisho-core/src/subject_token.rs`,
  `crates/sekisho-mcp/src/{exchange,services}.rs`
- Modify: `crates/sekisho-store/src/install.rs`,
  `crates/sekisho-gateway/src/snapshot.rs` (`HookTargets.services`),
  `crates/sekisho-server/src/{config,main,app}.rs`,
  `e2e/docker-compose.yml`
- Test: those modules, `crates/sekisho-mcp/tests/exchange.rs`
- Docs: `docs/running.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_core::subject_token: HS256, typ "sekisho-subject+jwt", aud "sekisho-services"
  pub const SUBJECT_LIFETIME: Duration = Duration::seconds(60);
  pub struct Subject { pub user: Uuid, pub credential: SubjectCredential, pub env: EnvName }
  pub enum SubjectCredential { Session(Uuid), Key { id: EnvKeyId, personal_connections: bool } }
  pub struct SubjectKey(/* 32 bytes, no Debug */);
  pub fn issue(key: &SubjectKey, s: &Subject, now: OffsetDateTime) -> String;
  pub fn verify(key: &SubjectKey, token: &str, now: OffsetDateTime) -> Option<Subject>;

  // sekisho_store::install: made once, sealed
  pub async fn gateway_secrets(&self, b: &SecretBox) -> Result<GatewaySecrets>;
  pub struct GatewaySecrets { pub subject_key: SubjectKey, pub exchange_secret: String }
  ```

- `POST`, `GET` and `DELETE /mcp/{env}`: Sekisho's own MCP server. It
  accepts only a subject token for that environment, and has no tools
  until Task 14, so Task 11's routes have a target. It always offers
  `tools.listChanged`. agentgateway passes that on only when a server
  offers it, and tools ignore Task 15b's notifications without it. It is
  stateless, so its GET and DELETE answer 405. With several targets,
  agentgateway skips a GET's 405. With one, `failOpen` keeps the client's
  stream open.
- Settings: `SEKISHO_SERVICES_LISTEN` (default `0.0.0.0:9082`) and
  `SEKISHO_SERVICES_TARGET` (`host:port`, required, as agentgateway
  reaches it). Like the hooks, it is never published.

`POST /oauth/exchange` (RFC 8693, D255):
- The client authenticates with Basic `sekisho-gateway:<exchange_secret>`,
  compared in constant time; otherwise 401. A Sekisho access token or a
  key is never accepted as the subject, so no one can use this endpoint
  to take their own upstream tokens out.
- The audience is `urn:sekisho:mcp:<env>:<target>`. The environment must
  be the subject's, and the target must be one of its current,
  unquarantined servers.
- **The exchange is bound to the server's URL (D292):** the `resource` is
  the URL the gateway will call. Exactly one
  is required, and it must equal that server's current `EnvServer.url`
  byte for byte. Otherwise the answer is `invalid_target`, and a warning
  names the environment and target (never a token), since it means a
  gateway is on an old config. The connection is then looked up by that
  URL, so a token is only ever issued for the URL it will be sent to.
- The credential is checked again as `extAuthz` does: an active key or a
  live session, and access to the environment. A key needs
  `personal_connections`, read from the store rather than the token.
- Success answers a bearer `access_token` with `expires_in` and
  `Cache-Control: no-store`. A personal header's value comes back the
  same way. Failures are RFC 6749 errors: `invalid_grant` for
  `not_connected`, `needs_sign_in` or a refused caller,
  `invalid_target` for a wrong audience, and 503 for `Unavailable`.

- [x] **Step 1:** Write the failing tests:
  - subject tokens: valid, expired, tampered with, another key's, and a
    session token presented as one. The token never holds an upstream
    token;
  - the exchange: each rule has a refusal, including another
    environment's target, a quarantined or removed server, a session that
    ended a moment ago, a revoked key, and a key without
    `personal_connections` whatever its subject token says;
  - **a gateway on an old config (D292, Review Focus 6):** connect at
    U1; apply an update moving the server to U2 and connect there. An
    exchange naming U1 gets `invalid_target`, and one naming U2 gets the
    U2 token. Then remove `foo@a` and add `foo@b`, so target `foo` names
    another entry: an exchange with `foo@a`'s URL gets `invalid_target`.
    No `resource`, two, and one differing by a trailing slash or case are
    refused too;
  - no answer or log line holds a token or a secret (checked with a
    `tracing` subscriber that records them);
  - two replicas share the secrets, and they are sealed in the table;
  - the MCP server offers `tools.listChanged`, lists no tools on either
    protocol, answers 405 to GET and DELETE, and refuses a
    missing, expired or other environment's subject token;
  - settings: a missing or malformed target names its variable.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3: Docs.** The listener, both settings, and that its port
  must be reachable only from agentgateway. The gateway's two secrets
  can't be rotated yet (plan 8, with D147's data keys).
- [x] **Step 4:** Ask, then commit:
  `feat(mcp): a private token exchange for the gateway`

**As built** (Tasks 11, 12 and 14 read this):
- `sekisho_mcp::services::router(McpState, Arc<GatewaySecrets>)`, served by
  `serve` on `SEKISHO_SERVICES_LISTEN`.
- `HookTargets.services` is set; Task 11 still adds the exchange secret to it.
- The built-in server reads the subject token from `x-sekisho-subject`, so
  Task 11's route must send it there.
- It does not recheck the credential in the store. **Task 14 must**, with its
  first tool.
- `Store::session_live(session, user, now)` is new.

### Task 10: `extAuthz` for MCP routes

**Files:**
- Modify: `crates/sekisho-hooks/src/{authz,cache}.rs`,
  `crates/sekisho-store/src/keys.rs` (`AuthSnapshot`),
  `crates/sekisho-server/src/main.rs`
- Test: `crates/sekisho-hooks/tests/{authz,cache}.rs`
- Docs: `docs/gateway.md`

**Interfaces:**
- Consumes: `RouteKind`, `Accept`, `EnvServer`, `ConnectionKey`,
  `subject_token::issue`.
- Produces: `HooksState.mcp: McpAuthz { subject_key: SubjectKey,
  gateway_url: String }`, and on success these headers:
  `x-sekisho-subject`, `x-sekisho-mcp` (the target names this caller can
  use now, sorted and comma-separated, possibly empty), `x-sekisho-person`,
  `x-sekisho-key` and `x-sekisho-env`.

`decide` now branches on `RouteKind::of(path)`. Model routes don't change.
For an MCP route:
- The methods are POST, GET and DELETE, and anything else gets 404
  `not_found` after sign-in.
- **`Origin` (D282),** which MCP requires servers to check. If one is sent
  and isn't exactly `SEKISHO_GATEWAY_URL`'s origin, the answer is 403
  `bad_origin`, before any other check. Most tools send none. Task 11
  adds `origin` to `includeRequestHeaders` on MCP routes **and on the
  `llm:` block**, which handles unknown environments. Otherwise a bad
  origin would get 403 for a known environment and 401 for an unknown
  one. Only MCP paths are checked.
- The order is credential, the key's environment and state, then access.
  There is no model or budget check. `Accept::Resource` is used with
  this environment's resource, so the CLI's tokens get 401 (D252).
- **Every 401 carries** `WWW-Authenticate: Bearer
  resource_metadata="<resource_metadata_url>"`, built from the path
  alone, plus `error="invalid_token"` when a token was sent. The body is
  Sekisho's usual JSON. Nothing about this answer reads the cache, so
  known and unknown environments get the same one.
- A server is listed when its sign-in is `None`, or when the caller has a
  `connected` connection for exactly its key (person, entry, URL and cap).
  A key needs `personal_connections` for the second case.
- An A2A route answers 404 until Task 13.

The cache loads `env_servers` and `connected_keys` with each snapshot, and
reloads on `Catalog`, `McpServers` and `McpConnections`.

- [x] **Step 1:** Write the failing tests:
  - no credential: known and unknown environments get byte-identical
    answers, and the model routes' 401 doesn't change;
  - the MCP token works for its own environment and gets 401 on another
    environment's MCP route. A `sekisho token` gets 401 on both. A key
    works only on its own;
  - `x-sekisho-mcp` for each case: no sign-in, connected, not connected,
    `needs_sign_in`, another cap, another URL, quarantined, `Unknown`, a
    key with and without `personal_connections`, and no servers at all
    (an empty header, not a missing one);
  - `Origin`: none, the gateway's, another host, another port or scheme,
    `null`, two, and a bad one with and without a valid token. Known and
    unknown environments answer alike. Model routes don't change;
  - an exhausted budget doesn't refuse an MCP call;
  - the subject token verifies and names the caller. A client's own
    `x-sekisho-*` headers change nothing;
  - the cache picks up a connection, a disconnection and a quarantine.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3: Docs.** The MCP route's answers, with each status and
  reason.
- [x] **Step 4:** Ask, then commit:
  `feat(hooks): check MCP requests and say which servers a person can use`

**As built** (Tasks 11, 13 and 14 read this):
- `HooksState.mcp` is `authz::McpAuthz { subject_key, gateway_url }`.
- The hook takes an MCP route's environment from the path, not from
  `x-sekisho-env`.
- Allowed answers carry `x-sekisho-subject`, `x-sekisho-mcp`,
  `x-sekisho-person`, `x-sekisho-key` and `x-sekisho-env`; Task 11 passes
  them on, and sends `origin` to the hook.
- `AuthCache::mcp_targets(env, user, personal)`; `CachedKey` has
  `personal_connections`.
- A2A routes answer 404 before sign-in until Task 13.

### Task 11: The MCP route in the gateway config

**Files:**
- Create: `crates/sekisho-gateway/src/render/mcp.rs` (after moving
  `render.rs` to `render/mod.rs`)
- Modify: `crates/sekisho-gateway/src/snapshot.rs`,
  `crates/sekisho-server/src/app.rs` (`changes_config` adds `Catalog` and
  `McpServers`, never `McpConnections`)
- Test: `crates/sekisho-gateway/tests/{render,snapshot}.rs`,
  `crates/sekisho-e2e/tests/mcp.rs` (new)
- Docs: `docs/{gateway,mcp,catalogs,running,README}.md`

**Interfaces:**
- Produces: `GatewaySnapshot.mcp: Vec<McpRoute>`, where `McpRoute { env:
  EnvName, servers: Vec<EnvServer> }` has one entry per environment,
  including those without servers. `GatewaySnapshot` also gains
  `public_url` and `gateway_url`, and `HookTargets` gains
  `exchange_secret`.

Config rules, all proved in Task 2:
- `mcp-resource-metadata` is one `directResponse` route for every
  environment name. Its regex matches only well-formed names.
- **Two routes (D309),** both for exactly `/env/<env>/mcp`.
  - `mcp-<env>`, on the public gateway: `extAuthz`, with `x-sekisho-env`
    set to the literal name; a request transformation that removes the
    credential headers in Global Constraints and **sets**
    `x-sekisho-subject`, `x-sekisho-mcp` and `x-sekisho-instructions`
    from `extauthz.*`; the backend `host: 127.0.0.1:3001`.
    **Its `extAuthz` is always `failureMode: deny`, with no `cache`,
    whatever `RenderOptions.fail_open_authz` says (D293).** This task
    renders no `extProc`: Task 12 adds it with the guard, `failClosed`,
    so no commit in between sends MCP traffic through the model routes'
    tally.
  - `mcp-<env>-inner`, on gateway `inner: { port: 3001, bindAddress:
    127.0.0.1 }`: `mcpAuthorization`, `mcpGuardrails` and the MCP
    backend. `extauthz.*` doesn't cross the hop, so wherever the rules
    below say `extauthz.<x>`, render `request.headers["x-sekisho-<x>"]`
    (`"x-sekisho-instructions" in request.headers` for `has`).
  - Every target removes those three headers with
    `requestHeaderModifier.remove`; `sekisho` keeps the subject.
- A server whose URL's host is `localhost`, a `.localhost` name, or a
  loopback or unspecified address is left out of the config, with a
  warning (D309).
- **Targets:** `sekisho` (`<services>/mcp/<env>`, no condition, with
  `x-sekisho-subject` from `extauthz.subject`), then each server that is
  `None`, `OAuth` or `PersonalHeader`, by name, each with the condition
  on `extauthz.mcp`. Fixed headers use `requestHeaderModifier.set`. OAuth
  uses the exchange, with `resources: ["<the server's URL>"]`, the same
  string as its `mcp.host` (D292), and `cache: { maxEntries: 0 }`. A
  personal header uses it too, with `authorizationLocation.header` set
  to its name and prefix.
- **Tool rules (D258)** are only `allow` rules, so nothing else gets
  through. Each needs its target in `extauthz.mcp` too, except
  `sekisho`'s. A server with an allow-list gets
  `mcp.tool.target == "<t>" && mcp.tool.name in [...]` and nothing else:
  no prompts, resources or tasks. One without an allow-list also gets
  its prompts, resources and tasks. Names are written as CEL string
  literals with `cel_string`.
- A server URL is parsed as agentgateway does (`Uri`), and refused if it
  has user info, a query or a fragment (D294; Task 6 refuses them at
  sync, this catches rows applied before). One bad URL leaves out only
  that server, with a warning, and never the whole config.
- **Servers' instructions (D297):** every `mcp-<env>-inner` route renders row
  23's `mcpGuardrails` processor, the same expression everywhere, and
  its `extAuthz` metadata maps `instructions` from
  `x-sekisho-instructions`. Until Task 14, `extAuthz` never sends that
  header, so every session gets no server's instructions.
- `SESSION_KEY` is always set for agentgateway (the design says Sekisho
  sets it): without it, v1.8.0 warns that MCP session IDs aren't
  encrypted (`config.rs:1239`), and two gateways can't share sessions.

- [x] **Step 1:** Write the failing render tests:
  - the parsed config has the rules above, and the schema accepts it. The
    e2e tests also check that `initialize` offers `tools.listChanged`, and
    that the GET stream opens, with Sekisho's own server alone and beside
    a server that offers neither;
  - MCP routes and the `llm:` block both send `origin` to the hook;
  - the inner gateway binds only `127.0.0.1`, a server at a loopback
    address is left out, and a client's `x-sekisho-*` headers change
    nothing (e2e, also when the hook sends only a subject); port 3001 is
    refused from another container. Record the scale test's config size
    and reload time with two routes per environment (D309);
  - the same data in another order renders the same bytes, and adding an
    environment changes no other route's `name`;
  - for **every kind of target**, the route transformation removes every
    header in Global Constraints;
  - a tool name holding `"`, `\`, a newline or `${}` stays one CEL
    string;
  - a server with an allow-list has no rule for prompts, resources or
    tasks;
  - an unreadable URL, and one with a query, drops one server and keeps
    the rest;
  - every exchange's `resources` equals its target's `mcp.host`, and its
    cache is `maxEntries: 0`;
  - **with every `fail_open_*` option on,** MCP routes still render
    `extAuthz` `deny` with no `cache`, while model routes follow the
    options;
  - `Unknown` and `Unsupported` servers aren't rendered;
  - no OAuth token or personal header value is ever in the config;
  - every MCP route has the instructions processor, for `initialize`
    and `server/discover` responses only.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3:** Write the e2e tests. The stack must be rebuilt, and
  Sekisho's target serves an empty tool list until Task 14:
  - two people each connect `github` and call `whoami`. Each gets their
    own token. The recorded requests contain no Sekisho token on any
    method, for an OAuth server, a personal-header server and one without
    sign-in;
  - the allow-list hides and refuses other tools, prompts and resources,
    for a client that names them directly;
  - a token granted beyond the cap never reaches a server;
  - **connecting mid-session:** the old session gets 404, a new one lists
    the new server, and before and after that the other server's tools
    still work. The same when disconnecting;
  - **quarantine:** within 5 s, a session opened earlier can't list or
    call the server's tools, while its other servers work. After the
    quarantine is lifted it can again;
  - another environment being created doesn't end a session;
  - a stopped server doesn't break the others;
  - `initialize` on the old protocol and `server/discover` on the new
    bring no mock server's marker, with one server and with two.
- [x] **Step 4:** Run the e2e suites `mcp` and `catalogs` twice, and
  expect PASS. Run the workspace tests.
- [x] **Step 5: Docs.** The endpoint, how tool names are built
  (`<server>_<tool>`), what an allow-list hides, what happens when a
  server is down or not connected, and quarantine's effect. In
  `docs/gateway.md`, beside the fail-open settings: they never apply to
  MCP and A2A routes, and why. In `docs/running.md`: `SESSION_KEY` is
  required for MCP and must be the same on every gateway. In
  `docs/mcp.md`, a limit: a tool that doesn't list tools again when its
  session is replaced (Obot `3090e01e4` found Cursor does this) sees a
  newly connected server only after a restart; Task 17 records which of
  the eight do. Also in `docs/mcp.md`: servers' instructions are
  dropped, and why (D296). Remove the statements that MCP servers can't be called
  yet (`docs/README.md`, `docs/catalogs.md`).
- [x] **Step 6:** Ask, then commit:
  `feat(gateway): one governed MCP endpoint per environment`

**As built** (Tasks 12–14 and 17 read this; rulings in the ledger):
- `render.rs` is now `render/mod.rs` and `render/mcp.rs`; MCP render tests
  are in `tests/render_mcp.rs`.
- Every `$` in the config is written `$$`: agentgateway expands the whole
  file from its environment.
- The hook's `instructions` metadata is `default(<header>, "")`, so an
  absent header is no error. Task 14 relies on this.
- agentgateway names a target's host without its port, and local config
  can't change it. Documented as a limit; the e2e mock adds the port back.
  A target given by IP address gets the client's `Host` instead (tested
  2026-12-08; notes in `.private/research/agentgateway-issue-mcp-host-header.md`).
- Two routes per environment: 300 environments of five models make a
  1.7 MB config, the last of 300 live in 3.0 s, a new one in 0.8–1.0 s.
  Larger loads miss a write more often (#4427), healed by the agent's
  second write (until 2026-12-08: the patched build loads it itself,
  D311). e2e `wait_route` settles 3.5 s past 200 KB.
- **Open (the owner's call):** at 3,000 environments (11.7 MB) a change is
  live after 4.9–7.2 s (median 5.2 s of five), over the 5 s target (design
  risk 9); 4.4 s at 1,500. Measured again 2026-12-09 after D311: 6.5 s then,
  so D311 changed little.

### Task 12: Watching MCP streams

**Files:**
- Create: `crates/sekisho-hooks/src/{mcp_guard,session_binding,elicitation}.rs`
- Modify: `crates/sekisho-hooks/src/{extproc,lib}.rs`,
  `crates/sekisho-gateway/src/render/mcp.rs` (the MCP routes' `extProc`,
  always `failClosed`, on the public route)
- Test: those modules, `crates/sekisho-hooks/tests/extproc.rs`,
  `crates/sekisho-gateway/tests/render.rs`, `crates/sekisho-e2e/tests/mcp.rs`
- Docs: `docs/{gateway,mcp}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_hooks::session_binding: `<id>~<first 16 bytes of the HMAC, base64url>`
  pub fn bind(key: &SubjectKey, env: &EnvName, user: Uuid, session_id: &str) -> String;
  pub fn unbind<'a>(key: &SubjectKey, env: &EnvName, user: Uuid, bound: &'a str) -> Option<&'a str>;

  // sekisho_hooks::mcp_guard; `sekisho_mcp::McpState` implements it
  #[async_trait]
  pub trait UpstreamRefusals: Send + Sync {
      /// Records what the server asked for, and says what to tell the model.
      async fn refused(&self, caller: &Caller, env: &EnvName, target: &str, status: u16,
          www_authenticate: Option<&str>) -> ToolMessage;
  }
  pub struct ToolMessage { pub text: String, pub connect_url: Option<Url> }
  // sekisho_hooks::credential
  pub struct Caller { pub user: Uuid, pub key: Option<EnvKeyId> }
  ```

`extproc.rs` branches on `RouteKind`: model routes keep the tally, MCP
routes use this guard, and A2A routes check for revocation (Task 13
adds reading their answers' task IDs, D290). The
trait keeps the hooks crate from depending on `sekisho-mcp`.

- **Session binding (D263):** the MAC key is separate from the subject
  key, derived from it with a label. The guard adds the MAC to the
  response's `mcp-session-id` and checks and removes it on requests. A
  missing, repeated or wrong MAC gets 404, which is how MCP says a
  session is unknown. Requests without a session ID pass.
- **Ending streams (D264):** any MCP stream ends when the credential
  does, as today. A call to a server that gets quarantined ends, and so
  does a GET stream that began with that server. No other config change
  ends a stream.
- **Refusals by a server (D262):** this happens when the public route's
  response has status 401 or 403, which through D309's split is a
  server's answer (`extAuthz`'s own refusals never reach this phase).
  The guard names the server from the request: the part of
  `params.name` before the first `_` (`tools/call`, `prompts/get`), or
  of the resource URI or task ID before the first `+`. It must be a
  target the caller's `x-sekisho-mcp` named. A request that names none
  gets a JSON-RPC error, and a GET or DELETE a plain 502, without
  upstream headers and without asking `UpstreamRefusals`.
  - the challenge is parsed (`error`, `scope`, `resource_metadata`), and
    everything else in it is ignored;
  - a 401 sets the connection to `needs_sign_in`. If the server was
    `None`, its challenge is checked and can turn sign-in on (Task 8,
    "A real challenge"), and the message then has a connect link;
  - a 403 `insufficient_scope` keeps the connection working and saves the
    scopes wanted, if they're within the cap. Beyond it, the message
    names the scope and the cap, gives no link and logs a warning (an
    audit event in plan 6);
  - any other 403 is passed on as the server's refusal, without its
    headers.

  The client gets 200 with a tool result
  (`{"jsonrpc": "2.0", "id": <the request's id>, "result": {"content":
  [...], "isError": true}}`), plus `resultType` for the new protocol. A
  method that isn't `tools/call` gets a JSON-RPC error. If the id can't
  be read, the client gets a plain 502 without upstream headers. A key
  gets a message, never a link, since only its owner can connect.
- **A failed exchange (D295):** a `tools/call` answered 400, 500 or 502
  with a `text/plain` body is agentgateway's own answer, or a server's
  bare error; neither body is passed on (Task 2, row
  18). The guard reads the target from the tool name: everything before
  the first `_`, which target names never contain. If that is a target
  the caller's `x-sekisho-mcp` named, the guard asks `UpstreamRefusals`
  as for a 401 (the connection's state, already `needs_sign_in` when
  Task 8 set it, decides the message and link) and answers the same 200
  tool error. Otherwise, and for other methods, the client gets a
  JSON-RPC error with the request's id, never agentgateway's body.
- **A 401 just after connecting (D312, added after Task 12's e2e run):** a
  call made before the gateway has the config for a connection just made
  goes without a token, so the 401 doesn't mark a connection made or
  changed less than 30 s ago as `needs_sign_in`
  (`ConnectionLock::changed_within`); the message and link are still given.
- **No URL-mode elicitation (D291),** in `elicitation.rs`, shaped by
  Task 2's row 20:
  - on requests, the `url` mode is removed from the client's declared
    `elicitation` capability (`initialize` on 2025-11-25, and wherever
    2026-07-28 carries client capabilities). Form mode stays. A
    capability that becomes empty is removed;
  - on responses, a URL-mode elicitation request from a server (an SSE
    message on 2025-11-25, or inside an `input_required` result on
    2026-07-28) is replaced: a request the client would have answered
    becomes a tool error on the call it belongs to, saying the server
    asked for a sign-in Sekisho can't pass on, with Sekisho's connect
    link where one helps. A `-32042` error from a server becomes the
    same tool error. The URL itself never reaches the client;
  - everything else, form-mode elicitation included, passes unchanged.
- The public MCP routes' `extProc` is rendered here, always `failClosed`
  (D293, D309). **A processor that changes a buffered request body also
  removes `content-length` in the request-headers phase,** or
  agentgateway answers 500 (Task 2, row 20).

- [ ] **Step 1:** Write the failing tests:
  - binding: round trip. Refused: another person, another environment, a
    changed ID, a cut-off MAC, two headers, and one person's key used for
    another person's session. The same person's session and their own key
    can share a session;
  - each row of "refusals by a server", on both protocols, with a string
    and a numeric id and one over 64 KiB into the body. Assert the exact
    JSON, and that no upstream `WWW-Authenticate`, `Location` or
    `Set-Cookie` remains;
  - **a server that lists tools to anyone but refuses a call:** the first
    refusal turns sign-in on and gives a link. After connecting, the call
    works, and the next probe doesn't turn sign-in off;
  - a challenge that is malformed, repeated or over 8 KiB is treated as
    having no scopes, and never panics;
  - a stream to a quarantined server ends while another continues, and an
    unrelated change ends nothing;
  - **failed exchanges:** agentgateway's 400 and 502 on `tools/call` to a
    connected target become the tool error with a link, and with a
    message only for a key; a tool name naming no listed target, and a
    `tools/list`, get a JSON-RPC error; none carries agentgateway's body;
  - **elicitation:** a client's `initialize` declaring form and URL
    modes reaches the server with form only, on both protocols; a
    URL-mode request, an `input_required` result carrying one, and a
    `-32042` error each become a tool error, and the URL appears nowhere
    in what the client receives; a form-mode request passes byte for
    byte;
  - render: with every `fail_open_*` option on, MCP routes' `extProc` is
    `failClosed`;
  - every existing model-route test still passes unchanged.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Add e2e tests: Ana's session ID used by Ben gets 404;
  an idle GET stream ends within 2 s of the tool's session ending, a
  key's revocation and
  a disabled user; the mock revokes a token upstream, the call returns a
  link, the person reconnects and the next call works; a step-up within
  the cap and one beyond it; an expired token with no refresh token
  gives a link, not a 400; the mock's `ask` in URL mode never reaches
  the client's URL, and form mode works; with the hooks container
  stopped and `SEKISHO_HOOKS_FAIL_OPEN=authz,extproc`, the MCP endpoint
  refuses and the mock receives nothing. Run `mcp` and `e2e` once and
  expect PASS.
- [ ] **Step 4: Docs.** URL-mode elicitation is removed and form
  questions pass; what people see when their sign-in can't be used.
  Session binding, when streams end, and what
  people see when a server refuses them or wants more access.
- [ ] **Step 5:** Ask, then commit:
  `feat(hooks): MCP sessions tied to people, server refusals answered with links`

### Task 13: A2A routes

**Files:**
- Create: `crates/sekisho-a2a/src/{lib,rules,card}.rs`,
  `crates/sekisho-core/src/caller_token.rs`,
  `crates/sekisho-hooks/src/a2a.rs`,
  `crates/sekisho-gateway/src/render/a2a.rs`,
  `crates/sekisho-store/migrations/0018_a2a.sql`,
  `crates/sekisho-store/src/mcp/agents.rs`,
  `crates/sekisho-testkit/src/a2a_agent.rs`,
  `crates/sekisho-e2e/tests/a2a.rs`
- Modify: `crates/sekisho-hooks/src/{authz,cache,extproc}.rs`,
  `crates/sekisho-gateway/src/{snapshot.rs,render/mod.rs}`,
  `crates/sekisho-server/src/api/catalog_entries.rs`
- Test: `crates/sekisho-a2a/tests/{rules,card}.rs`, the hooks, render
  and API tests
- Docs: `docs/a2a-agents.md` (new), `docs/{README,api,gateway,catalogs}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_a2a::rules
  pub enum A2aVersion { V03, V10 }
  pub struct A2aCall { pub version: A2aVersion, pub method: String, pub streaming: bool }
  pub enum A2aRefusal { NotJson, Batch, DuplicateKey, MethodNotAllowed, PushNotifications, ListTasks }
  pub fn check(body: &[u8], caller_identity: bool) -> Result<A2aCall, A2aRefusal>;
  // sekisho_a2a::card
  pub fn served_card(pinned: &PinnedCard, route_url: &str, issuer: &str) -> Result<Value, NoInterface>;
  /// The interface both the route and Task 14's client use.
  pub fn interface(pinned: &PinnedCard, entry_url: &str) -> Result<Interface, NoInterface>;
  pub struct Interface { pub url: String, pub version: A2aVersion }

  // sekisho_core::caller_token: typ "sekisho-caller+jwt", signed with the session keys
  pub struct CallerClaims { iss, sub, aud, env, key: Option<String>, iat, exp, jti }

  // sekisho_hooks::a2a: the route and the tool both call this one function
  pub async fn admit(h: &HooksState, caller: &Caller, env: &EnvName, agent: &EntryName,
      body: &[u8]) -> Result<Admitted, A2aDenied>;
  pub struct Admitted { pub entry: EntryKey, pub caller_token: Option<String> }
  pub enum A2aDenied { NotFound, NoAccess, Refused(A2aRefusal), UnknownTask, Unavailable }
  /// D290: record the task and context IDs an agent's answer names, for
  /// this caller, before that answer reaches them.
  pub async fn remember_ids(h: &HooksState, caller: &Caller, env: &EnvName,
      entry: &EntryKey, ids: &TaskIds) -> Result<(), StoreError>;
  // sekisho_a2a::rules
  pub struct TaskIds { pub tasks: Vec<String>, pub contexts: Vec<String> }
  /// The IDs a request names: `params.id` (or `name`) of the task
  /// methods, and `params.message.taskId` / `contextId` of the sends.
  pub fn named_ids(call: &A2aCall, body: &Value) -> TaskIds;
  /// The IDs an answer names: a JSON result, or one SSE event.
  pub fn answer_ids(version: A2aVersion, value: &Value) -> TaskIds;
  ```

  `Caller` is Task 12's. `NoInterface` says why, for the entry's page.

- Migration 0018: `a2a_agent_credentials(entry_id primary key, header,
  value_ciphertext)`; `agent_conversations(id, user_id, entry_id,
  environment_id, context_id, task_id, created_at, expires_at)` for
  Task 14; and `a2a_ids(entry_id, environment_id, kind task|context,
  id_sha256, user_id, expires_at, primary key (entry_id, kind,
  id_sha256))` for D290, kept 30 days from last use and purged hourly.
  An ID first recorded for one person never moves to another.
- API, for admins (D267): `PUT` and `DELETE
  /api/v1/catalog/a2a-agents/{source}/{name}/credential` with
  `{"header", "value"}`. The value is never returned. The header can't
  be `host`, `cookie`, a hop-by-hop header or `x-sekisho-*`.

Rules:
- **One interface (D265):** JSON-RPC, v1.0 before v0.3. Its URL must have
  the same origin as the entry's `url`, because a card is the agent's
  word and must not be able to send a credential elsewhere. An agent
  without one, or at one of Sekisho's own addresses, gets neither route
  nor tool, and its entry says why.
- **Requests.** `extAuthz` gets the body, up to the limit Task 2's row
  21 found (2 MiB if it can be set); a larger one gets 413 or a clean
  refusal, never a partial check, tested just under and just over it. Strict parsing
  refuses a repeated key at any depth, more than 64 levels, a batch, and
  anything that isn't an object. The methods allowed are:
  - v1.0: `SendMessage`, `SendStreamingMessage`, `GetTask`, `CancelTask`
    and `SubscribeToTask`;
  - v0.3: `message/send`, `message/stream`, `tasks/get`, `tasks/cancel`
    and `tasks/resubscribe`;
  - `ListTasks` and `tasks/list` only with `caller_identity` (D247).

  Everything else is refused, including the push and extended-card
  methods. For the send methods, any key under `params.configuration` is
  refused if, in lower case and without `_`, it contains
  `pushnotification` (D248). Other parts of the message can hold any
  keys. A refusal is 403 JSON with `error: "a2a_refused"` and a `reason`.
  A method of the other version than the interface's (a v0.3 method on a
  v1.0 interface, or the reverse) is refused too.
- **Task and context IDs belong to the person (D290),** for every agent.
  `admit` refuses a request whose `named_ids` include a task or context
  ID recorded for someone else, or a task ID never recorded at all, for
  this entry and environment. The caller gets the A2A error for an
  unknown task (`-32001` `TaskNotFound`, with the request's id), and the
  agent receives nothing. A new message with no `taskId` and a
  `contextId` nobody holds is allowed, and its context becomes the
  caller's. **Answers are read** by the route's `ext_proc`: a JSON answer
  in full, and each SSE event as it passes; `answer_ids` are recorded
  through `remember_ids` before that answer or event is released, so a
  `GetTask` can never race it. Task 14's client calls `remember_ids` the
  same way. A recording that fails ends the answer with an error rather
  than releasing an ID nobody owns.
- **The route fails closed (D293):** `extAuthz` `deny`, no `cache`, and
  `extProc` `failClosed`, whatever the fail-open settings say.
- **The route** is POST only, at exactly `/env/<env>/a2a/<agent>`. Its
  authorization rule also needs `has(extauthz.person)`. It removes the
  credential headers, rewrites the path to the interface's, adds the
  admin's credential, and adds `x-sekisho-caller` only when
  `caller_identity` is on. It has `a2a: {}` and the `ext_proc` stream
  check. Agents are named as servers are (`names::targets`).
- **The card** is a static `directResponse` behind the same `extAuthz`,
  so reading one needs access. Only `name`, `description`, `version`,
  `provider`, `skills`, `defaultInputModes`, `defaultOutputModes`,
  `documentationUrl` and `iconUrl` are copied. Then come Sekisho's one
  interface, `capabilities` with only `streaming`, and Sekisho's own
  bearer security scheme. There are no signatures, extensions or
  per-skill security, and the pinned card's version decides the shape.
- **The caller token (D266)** lasts 120 s. Its `aud` is the entry's
  `url`. It holds the user ID and the environment, plus the key's ID for
  a key, but no email, name or groups. The signing key is cached for 30 s
  and never signs after it retires. Agents check it against Sekisho's
  JWKS and must check `typ` and `aud`.

- [ ] **Step 1:** Write the failing tests:
  - `rules`: every method on both versions, allowed or refused.
    **Push hidden** as `pushNotificationConfig`,
    `task_push_notification_config` or
    `TASKPUSHNOTIFICATIONCONFIG`, with `configuration` itself given
    twice, with the key written with `\u0070` escapes, and nested more
    deeply in `configuration`. The same words in a message's data part
    are allowed. Also 65 levels, invalid UTF-8, trailing data after the
    object, and an empty body; and a v0.3 method on a v1.0 interface and
    the reverse;
  - `named_ids` and `answer_ids` for each method and answer shape on both
    versions (a task, a message, a status-update and an artifact event);
  - **task IDs (D290, Review Focus 8):** Ben's `GetTask`, `CancelTask`
    and resubscribe with Ana's task ID, and his message continuing her
    `taskId` or `contextId`, each get `TaskNotFound` while the mock
    agent receives nothing; a task ID never recorded gets the same; Ana
    still can. The same with `caller_identity` on. Two first sends
    racing for one new `contextId` leave it with exactly one person;
  - `card`: golden files for v1.0 and v0.3; an interface on another
    origin, an agent at Sekisho's public or gateway URL, only REST and gRPC, and a skill with its own security. The
    served card never contains the agent's URL, security or signatures,
    except inside the plain-text fields copied above;
  - `caller_token`: the exact claims. Sekisho's `verify` and
    `verify_for_resource` refuse one, **even when the agent's URL equals
    an MCP resource URL**;
  - hooks: each refusal and its reason; an unknown agent, a quarantined
    one and another environment's all get the same 404; without a
    credential all answers are identical; `x-sekisho-caller` is there only
    with the opt-in; **an MCP endpoint's token is refused on the A2A
    route and its card (design 9.1)**, as is the CLI's;
  - render: route names are stable, every credential is removed, the
    card and route are rendered together or not at all, and with every
    `fail_open_*` option on they still fail closed;
  - the admin's credential is sealed, never returned, and its header
    rules hold.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Add mock agents for v1.0 and v0.3 that record headers,
  keep tasks and can drop a stream. Add e2e tests for a call and a stream
  on each version; what headers the agent got with and without the
  opt-in, and that its token verifies against the JWKS; every refusal,
  with the mock receiving nothing; a stream cut within 2 s of a
  revocation; a quarantined agent's card and route gone within 5 s; a
  served card that still works when the agent is down; and Ben using
  Ana's task ID from a stream's first event, through the gateway, with
  the mock receiving nothing. Run `a2a` once and expect PASS. Run the
  workspace tests.
- [ ] **Step 4: Docs.** The route and card, the methods and why others
  are refused, push, `caller_identity` (what the agent learns, and how to
  check the token, with a worked example), agent credentials, and that
  task and context IDs work only for the person who started them.
  Correct the pages that say agents can't be called yet.
- [ ] **Step 5:** Ask, then commit:
  `feat(a2a): governed agent routes, reviewed cards and caller tokens`

**Decisions made in Task 13 (our calls, 2026-12-10):**
- **What an A2A route answers (D313):** a task or context that isn't the
  caller's gets `-32001` with the request's id at HTTP 404; an unknown,
  unlisted, quarantined or interface-less agent gets one 404, `no such
  agent`, after the credential and environment checks.
- **Who may call (D314):** environment keys and `sekisho token` or session
  tokens; an MCP-endpoint token is refused; no model or budget is checked.
- **The entry page and credential API (D315):** an `a2a` object on the entry
  (`callable`, `version`, `reason`, `credential_header`), and `PUT` or
  `DELETE .../credential`, the value never answered.

**Decisions made in Task 14 (our calls, 2026-12-10):**
- **Hidden characters (D316):** a kept server's text with any zero-width,
  bidirectional or tag character is kept as none, as a skill's text is
  refused.
- **Conversations (D317):** one exists and is shown only when the agent gave
  a task or context ID; a task continues only after `input-required`.
- **The MCP route's `extAuthz` body (D318):** the first 32 KiB, partial
  allowed, so the instructions can be composed.

### Task 14: Sekisho's MCP server: agents and connecting

**Files:**
- Create: `crates/sekisho-a2a/src/client.rs`,
  `crates/sekisho-mcp/src/{tools,check}.rs`,
  `crates/sekisho-store/migrations/0020_mcp_instructions.sql`,
  `crates/sekisho-store/src/mcp/instructions.rs`
- Modify: `crates/sekisho-mcp/src/{services,lib}.rs`,
  `crates/sekisho-hooks/src/authz.rs`,
  `crates/sekisho-outbound/src/lib.rs` (`open`),
  `crates/sekisho-store/src/mcp/agents.rs`,
  `crates/sekisho-server/src/main.rs` (the shutdown grace)
- Test: `crates/sekisho-a2a/tests/client.rs`,
  `crates/sekisho-mcp/tests/tools.rs`,
  `crates/sekisho-hooks/tests/authz.rs`,
  `crates/sekisho-e2e/tests/{a2a,mcp}.rs`
- Docs: `docs/{a2a-agents,mcp,catalogs}.md`

**Interfaces:**
- Consumes: `a2a::admit` and `card::interface` from Task 13, and
  `connect_link` from Task 8.
- Produces: `POST /mcp/{env}` on the services listener. It is stateless
  and speaks both protocols. The only identity it accepts is a valid
  subject token for the same environment, in `x-sekisho-subject`.
- Tools, which clients see with the `sekisho_` prefix:
  - `ask_<agent>(message, conversation_id?)`, one per agent, named by
    its target name (`names::targets`, so already `<name>-<source>` on a
    clash; entry names hold only lowercase letters, digits and hyphens).
    Its description starts with "Agent: " and comes from the pinned
    card: the agent's description, then its skills, at most 2,000
    characters. Clients see `sekisho_ask_<agent>` and often prefix the
    server too (`mcp__sekisho-<env>__…`), which can pass a provider's
    64-character function-name limit; Task 17 records the longest name
    each tool accepts, and the docs say so;
  - `agent_result(conversation_id)`, when there is an agent;
  - `connect(server?)`, when a server needs a person's sign-in. Without
    an argument it lists those servers and their state. With one, it
    returns a link. A caller using a key gets neither, with or without
    `personal_connections`.
- The store: `conversation(id, user, entry, env)`, which answers only
  when all four match, plus `save_conversation`. They last 30 days from
  their last use.
- **Checking connections (D289): Sekisho checks a connection itself,**
  in `sekisho_mcp::check`:

  ```rust
  /// Called when Sekisho's server gets `initialize`, `server/discover`
  /// or `tools/list`; returns at once and checks in the background.
  pub fn check_connections(s: &McpState, caller: &Caller, env: &EnvName);
  ```

  Every session's start and tool list fans out to Sekisho's own target
  too, so it learns who is starting one. For each of the caller's
  `connected` connections in that environment (a key's owner's, with
  `personal_connections`), at most once per connection every 10 minutes
  across replicas (a `checked_at` column, set in the same update that
  claims the check), Sekisho asks the server `tools/list` itself, with
  `upstream_token` and the protocol the probe found, through
  `sekisho-outbound` with the source's `allow_private_network`. A 401
  sets `needs_sign_in` (as Task 12's refusal does, notifying
  `McpConnections`); a 403 `insufficient_scope` saves the wanted scopes
  within the cap; anything else, a timeout (10 s) included, changes
  nothing. Then `extAuthz` stops listing that server, the condition set
  changes, and the client's next request opens a new session in which
  the `connect` tool names the server with a link. The column is
  `mcp_connections.checked_at` (migration 0017).
- **Kept servers' instructions (D296, D297).** For a server whose entry
  says `instructions: keep`, the check also keeps the `instructions` of
  the answer that starts its own session (`initialize`, or
  `server/discover` on the new protocol), per person and server:
  `mcp_instructions(user, entry, url, text, read_at)`, migration 0019.
  A kept server without sign-in is read the same way with no token, at
  most once every 10 minutes per server, with `user` null. Text over
  4,096 characters (D302), or with hidden characters (`sekisho_catalog`'s check), is kept
  as none, with a warning. Disconnecting, an applied update that moves
  the URL or drops `keep`, and offboarding delete the rows. `extAuthz`,
  on an MCP request whose body's method is `initialize` or
  `server/discover`, reads the caller's rows for the kept servers in its
  `x-sekisho-mcp` set, writes each under a `[<target>]` heading in
  target order up to 4,096 characters in all, counted in UTF-16 code
  units with the headings (D302): a server whose text doesn't fit whole
  is left out and named in a last line, `[<target>] left out: over
  Sekisho's 4,096-character limit`, which the limit leaves room for, and
  answers it base64-encoded
  as `x-sekisho-instructions`, left out when empty. A person's first
  session after connecting has none until the check has run.

Rules (D105–D108, D268, D269):
- **The tool makes the route's checks.** It builds the A2A request, calls
  `admit` with those exact bytes, and sends them. The admin's credential
  and the caller token are added only for that agent. Each request goes
  through the address check; a private address needs the source's
  `allow_private_network`.
- **Reading answers:** text parts become text, and data parts become
  JSON text and `structuredContent`. Small files (up to 256 KiB) are
  embedded, and files given as `https` URLs become resource links. Any
  other URL is named in the text but not linked. Without a status
  message, the artifacts are the answer (ACH's #159). Chunks of one
  artifact (`append`) are joined by its ID, not returned as separate
  artifacts. The total is at
  most 1 MiB, and anything cut off is noted.
- `input-required` is a normal answer with the conversation ID.
  `failed`, `canceled`, `rejected` and `auth-required` are tool errors
  that give the agent's own words.
- **Conversations** use Sekisho's own ID, bound to the person, agent and
  environment. The agent's `contextId` and `taskId` are never shown. An
  ID that isn't the caller's gets the same error as an unknown one.
- **Progress** is sent when the agent reports any, and at least every
  20 s otherwise, which is inside Kilo CLI's and Pi's 60 s limit and
  D107's 30 s. None is sent when the client gave no progress token.
- **Long plain calls** stop waiting after 270 s, before Codex's limit of
  300 s. The result isn't an error: it says the agent is still working
  and to call `agent_result` with the conversation ID. That tool also
  waits up to 270 s. If no task ID has arrived by then, the call fails
  and says that its answer can't be fetched later. The message is never
  sent twice.
- **A dropped stream:** resubscribe once, then poll `GetTask`, waiting
  2 s and then up to 10 s between polls, still within 270 s. A failed
  poll is tried again, but "task not found" and other permanent errors
  end it at once. This works
  from any replica, because everything it needs is in the conversation.
- If the client cancels, Sekisho stops waiting but doesn't cancel the
  agent's task; the conversation ID still works. If the person loses
  access or the agent is quarantined, the call ends within 2 s. On
  shutdown, calls end as after 270 s.

- [ ] **Step 1:** Write the failing client tests, for both versions:
  messages, tasks, streams, artifacts only, one artifact sent in three
  chunks, every final state, a permanent polling error, no progress token, an error
  object, an answer for another id, over 1 MiB in one event, malformed
  SSE, and a server that never answers. A stream cut before the task ID,
  after it, and after the final state. The sent-message count is always
  exactly one.
- [ ] **Step 2:** Write the failing tool tests, with a fake clock:
  - the list for each kind of caller, with no agents, no servers and no
    `x-sekisho-subject` (401). A subject for another environment is 403;
  - `admit` gets exactly the bytes the agent receives, and its refusal
    reaches the model as a tool error. No request is made then;
  - progress at 20 s and 40 s; at 270 s the answer names `agent_result`,
    which then returns the finished answer on another replica;
  - Ben can't continue or fetch Ana's conversation, or use it with
    another agent or environment. All of these look like an unknown ID;
  - file URLs: `https` is linked; `http`, `file:`, `javascript:` and
    `data:` aren't;
  - a quarantine ends a running call, and a cancelled call sends no
    `CancelTask`;
  - hidden characters never reach a tool's description, because the card
    check already refuses them;
  - **checking connections (D289, Review Focus 7):** a connected server
    whose token the mock now refuses is marked `needs_sign_in` after a
    `tools/list` to Sekisho's server, and `connect` then names it; a
    second `tools/list` within 10 minutes, on another replica too, sends
    no check; a 403 `insufficient_scope` saves the scopes; a timeout and
    a 500 change nothing; a key without `personal_connections` causes no
    check; no check ever sends a token to a server at an address its
    source doesn't allow;
  - **kept instructions (D297, Review Focus 9):** after a check, a kept
    server's text is in `extAuthz`'s answer for `initialize` and
    `server/discover` only, and a dropped server's never is; a dropped
    server whose text holds `[github]` changes nothing the client gets;
    4,096 characters plus one, and a hidden character, keep none; two
    kept servers of 3,000 characters each give the first whole and name
    the second, never cutting text, and the answer is never over 4,096
    characters, counting a non-ASCII text in UTF-16 units; another
    person's rows are never used; disconnecting removes them.
- [ ] **Step 3:** Run both and expect FAIL. Implement and expect PASS.
- [ ] **Step 4:** Add e2e tests with an `rmcp` client on both protocols:
  ask, continue and fetch a result; the caller token at the agent with
  the opt-in, and never without it; the same refusals as the A2A route;
  and the `connect` tool, followed by the new server's tools; the mock
  revokes a connected token, and the next session's `connect` names the
  server; a kept server's marker in the next session's `instructions`,
  and never a dropped server's. Run `a2a` and `mcp` once and expect PASS.
- [ ] **Step 5: Docs.** The tools as the model sees them, long calls,
  conversations, what comes back from agents, what isn't cancelled, how
  Sekisho notices a connection that stopped working (and how often), and
  the tool-name length limit. Which servers' instructions reach the
  model, and when (D296, D297).
- [ ] **Step 6:** Ask, then commit:
  `feat(mcp): A2A agents and account connections as MCP tools`

**Also (D309):** Sekisho's MCP server refuses a request that carries no
subject token, with a test.

**Decisions made in Task 15 (our calls, 2026-12-10):**
- **When a call is a task (D319):** only for a client declaring the tasks
  extension on that request, 10 s after the agent named its task; the ID is
  the conversation's; poll 5000 ms; `ttlMs` the conversation's remaining
  life; `tasks/cancel` sends `CancelTask`; `tasks/update` is refused.
- **The states (D320):** working stays `working`; every other end of an
  agent's task is `completed` with the plain call's result, except canceled
  (`cancelled`); an agent gone or an answer no good is `failed`; an
  unreachable agent is `working` with a note.
- **A 300 s backend timeout on the inner MCP route (D321):** found by the
  e2e: agentgateway's 10 s default cut every call that answered later.

### Task 15: Long agent calls as MCP tasks

Only if Task 2's row 13 passed. If it didn't, record that, skip to
Task 16 and say so in the docs. Plain calls already cover every tool.
**Risk 14 also needs Claude Code itself before the task path is built,**
as the design says: Step 0 checks it by hand against Task 2's mock.

**Files:**
- Create: `crates/sekisho-mcp/src/tasks.rs`
- Modify: `crates/sekisho-mcp/src/{tools,services}.rs`,
  `crates/sekisho-store/src/mcp/agents.rs`
- Test: `crates/sekisho-mcp/tests/tasks.rs`, `crates/sekisho-e2e/tests/a2a.rs`
- Docs: `docs/a2a-agents.md`

**Interfaces:**
- Produces: `tasks/get`, `tasks/update` (refused: there's no input to
  answer) and `tasks/cancel` for conversations. The MCP task ID is the
  conversation ID, so nothing new is stored.

Rules (D107, D268): a task is returned only to a client that declares
`io.modelcontextprotocol/tasks` **on that request**, and only when the
agent gave a task ID but no final answer within 10 s. `pollIntervalMs` is
5000, and `ttlMs` is the conversation's remaining life. `tasks/get` calls
`GetTask` and maps the result as a plain call would. Each task request
goes through `admit` again with its A2A body. `tasks/cancel` sends
`CancelTask`, since the person asked for that. An agent that needs input
ends the MCP task with a normal result that asks for it, as a plain call
does.

- [ ] **Step 0:** Before any code: with the e2e stack up, point Claude
  Code's terminal app (the version in `e2e/tools.Dockerfile`) at an
  endpoint whose servers are Sekisho's and the mock's `task` tool beside
  another target. Check that it declares the tasks extension, gets the
  task through agentgateway as `<target>+<id>`, polls it and shows the
  answer. If the user can't run it, or it fails, record why, skip to
  Task 16, and keep risk 14 in the docs' "not yet proven" list.
- [ ] **Step 1:** Write the failing tests: declared or not, per request;
  an answer before 10 s; an agent with no task ID; every A2A state, as
  an MCP status; cancel, and a failed cancel; Ben using Ana's ID (the
  same error as an unknown one); a lost access or a quarantine between
  polls; and the poll reaching another replica.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Add e2e tests through agentgateway, beside another
  server, for a finished task and a cancelled one. Then check it by hand
  in Claude Code's terminal app (tasks don't work with `claude -p`): a
  six-minute agent call goes to the background and its answer comes back.
  Record the Claude Code version. If the user can't do this check, keep
  it in the docs' "not yet proven" list.
- [ ] **Step 4: Docs.** When a call becomes a task, for which clients,
  and what was checked by hand.
- [ ] **Step 5:** Ask, then commit:
  `feat(mcp): long agent calls as MCP tasks for clients that support them`

### Task 15b: `sekisho mcp`: sign-in over SSH and in CI

The owner's D279: people can use the MCP endpoint over SSH without
forwarding a port. How it's built is D280 and D281. CI uses the same
bridge, so D276 no longer needs a header per tool.

**Files:**
- Create: `crates/sekisho-cli/src/mcp_bridge/{mod,http,sse}.rs`,
  `crates/sekisho-cli/src/endpoint_token.rs`,
  `crates/sekisho-auth/src/exchange.rs`
- Modify: `crates/sekisho-auth/src/{clients,oauth,tokens,lib}.rs`,
  `crates/sekisho-cli/src/{lib,commands,config}.rs`,
  `crates/sekisho-server/src/main.rs`, `Makefile` (its `--help` check)
- Test: `crates/sekisho-auth/tests/exchange.rs`,
  `crates/sekisho-cli/tests/mcp_bridge.rs`,
  `crates/sekisho-e2e/tests/mcp.rs`
- Docs: `docs/{cli,mcp,people-and-sign-in,api}.md`

**Interfaces:**
- Produces: `sekisho mcp <env> [--tool <name>]`, an MCP server on stdin
  and stdout, for Task 16's adapters. `--tool` must be one of the eight
  adapter names and sets `x-sekisho-tool` (D273).

  ```rust
  // sekisho_cli::endpoint_token
  /// `SEKISHO_KEY` as it is; else the current CLI token, exchanged.
  pub async fn for_endpoint(server: &Server, store: &dyn Store, sources: &Sources,
      lock: &Path, endpoint: &ServerUrl) -> Result<EndpointToken, CliError>;
  pub struct EndpointToken { /* no Debug of the value */ pub expires_at: Option<OffsetDateTime> }
  ```

**The exchange (D281),** at the public `POST /oauth/token`. It is separate
from Task 9's private exchange, and neither accepts the other's tokens:
- `grant_type` is RFC 8693's token exchange, with
  `client_id=sekisho-cli`, the CLI's access token as `subject_token`
  (type `access_token`), and one MCP `resource`. Any other client, type,
  `audience`, `scope` or actor token is refused.
- The subject must pass `verify`, so it can't be an endpoint's token, a
  caller token or a subject token. Its `client_id` must be `sekisho-cli`.
  The store must show its session live and the person enabled, and they
  must be able to use the environment. An unknown environment and one
  they can't use both answer `invalid_target`. A dead subject answers
  `invalid_grant`.
- The new token has the same `sub` and `sid` and the endpoint as its
  `aud`. It expires no later than the subject token. There is no
  refresh token, and nothing is stored or rotated, so many bridges can
  exchange at once without asking Dex. Logging out or ending the session
  ends these tokens too. The answer has `issued_token_type` and
  `Cache-Control: no-store`, and the metadata lists the grant.
- `sekisho-cli` is a public client. RFC 8693 warns that a stolen token
  could be exchanged for others. Here the result is always narrower and
  never lasts longer, so a thief gains nothing.
- There's no consent page: the person signed in to Sekisho's own CLI,
  which already holds a wider token.

**The bridge (D280):**
- **Where it connects.** The endpoint URL comes from the server's delivery
  document, through the same checks as `run::gateways`. It never comes
  from the arguments, the folder or the lock, because a repository could
  supply those. It is `https` or loopback, and redirects are never
  followed.
- **Protocol.** It speaks MCP 2025-11-25 and earlier, as a stdio server
  that is older than the new client. It answers `server/discover` itself
  with `-32601`, so new clients fall back to `initialize`. Every other
  message is sent unchanged, so fields it doesn't know survive. The new
  protocol would need headers built from each tool's schema
  (`x-mcp-header`). Two limits follow, and the docs state them: Claude
  Code gets plain calls rather than MCP tasks, with `agent_result` for
  the long ones, and servers that speak only 2026-07-28 aren't reachable.
- **Messages.** Each line is one JSON-RPC object, at most the body limit
  Task 2's row 21 found (2 MiB if it can be set). A batch, or a line that isn't an object, gets an error
  and isn't sent. Each message is one POST. JSON and SSE answers are
  written one per line, with any newlines between JSON tokens replaced by
  spaces and nothing else changed. Only MCP messages go to stdout. Logs
  go to stderr and never hold tokens or message contents.
- **Order.** Nothing is sent until `initialize` is answered. Then requests
  run at the same time, with their own streams. Replies to the server's
  requests go back as POSTs. `MCP-Protocol-Version` is the negotiated
  version. After `notifications/initialized`, a GET stream opens. A 405
  means there is none, and a dropped one is reopened after 1 s and then
  up to 30 s, or after its `retry` value. `notifications/cancelled` is
  passed on, because in this version closing a stream doesn't cancel.
- **An expired session.** A 404 for a request that had a session ID means
  the request wasn't processed. The bridge sends the saved `initialize`
  and `initialized` messages once, whatever number of requests failed. It
  then sends the request again once, and sends the list-changed
  notifications that the first `initialize` answer offered. A tool that
  acts on them **sees a server connected mid-session without a restart**
  (Review Focus 1). agentgateway offers `tools.listChanged` only when one
  of the servers does, so Sekisho's own server always offers it (Task 9).
  Replies to the old session's server requests are dropped.
- **A request is never sent twice if the server may have run it.** If the
  connection drops after it was sent, the client gets an error saying the
  call may have run. There's nothing to resume: agentgateway v1.8.0 has
  no `Last-Event-ID` support (its source, searched on 2026-12-01).
- **Tokens** are kept in memory and replaced when under 2 minutes remain.
  On 401, the bridge gets a new one and tries once more, because a
  refused request didn't run. If that fails, each request gets an error
  that says to run `sekisho login` (`--no-browser` over SSH), and the
  bridge tries again on the next request. So **signing in again doesn't
  need a restart of the tool**. `SEKISHO_KEY` is sent as it is. Inside
  `sekisho run` without a keyring, it asks the run's proxy for the token.
- **Stopping.** When stdin closes, the bridge ends its streams, sends a
  DELETE for the session and exits within 2 s, whether or not the
  gateway answers. SIGTERM, and Ctrl+C on Windows, do the same.

- [x] **Step 1:** Write the failing exchange tests: a good exchange, with
  its exact claims and expiry; every refusal above, including another
  client's token, an endpoint's, a caller token, Task 9's subject token,
  two resources, and an unknown environment beside one they can't use,
  with identical answers. A token of a session that just ended, or of a
  disabled person, is refused. 20 exchanges at once leave the refresh
  token as it was and never call Dex. Ending the session makes the new
  token fail.
- [x] **Step 2:** Write the failing bridge tests, with a scripted HTTP
  server. The bridge runs as a real process for the stdout and exit tests:
  - unknown fields, large integers, Unicode and spaces in strings all
    arrive unchanged both ways, and an answer spread over several lines
    becomes one;
  - ten requests finishing in another order, and progress arriving before
    its answer; a server request and its reply; `cancelled` passed on;
    `server/discover` answered without any HTTP request;
  - messages sent early wait for `initialize`. A batch, a bare number,
    invalid JSON and a line over the limit;
  - GET: 405, a drop and `retry`. A POST stream that drops before its
    answer, **with the number of POSTs counted: exactly one;**
  - **five requests that all get 404** make one new `initialize`. Each is
    sent once more, and list-changed is sent once. A second 404 is an
    error;
  - a 401 makes one exchange and one retry. After `invalid_grant` each
    request gets the sign-in message, and after signing in the same
    process works;
  - a redirect, another host and plain HTTP to a host that isn't local
    are refused before any token is sent. **A lock and arguments naming
    another host change nothing;**
  - closing stdin during a slow call, with a server that never answers the
    DELETE: it exits within 2 s, and stdout holds only MCP messages;
  - nothing in stderr holds a token or a message's text, even at the most
    detailed log level.
- [x] **Step 3:** Run both and expect FAIL. Implement and expect PASS,
  also on Linux. If `pin-versions.sh` shows a suitable SSE parser, use
  `sse-stream` 0.3.0, which agentgateway also uses; otherwise write a
  small one.
- [x] **Step 4:** Add e2e tests through agentgateway, with `rmcp`'s stdio
  client:
  - a device-flow sign-in with no browser on that machine, then listing
    and calling tools;
  - a session longer than its tokens, using `sekisho-short`;
  - connecting a server mid-session, whose tools then appear without a
    restart;
  - a logout that ends the GET stream within 2 s, and later calls that say
    to sign in;
  - a key with and without `personal_connections`;
  - old, new and mixed servers, recording what is missing;
  - the bridge's overhead: 200 `echo` calls with it and without it
    (medians).
- [x] **Step 5: Docs.** When the bridge is used, how to sign in over SSH
  from start to finish (including connecting an account on your own
  computer, whose sign-in returns to Sekisho, not `localhost`), its
  errors and its two limits.
- [x] **Step 6:** Ask, then commit:
  `feat(cli): sekisho mcp, the MCP endpoint over SSH and in CI` (`e81019a`)

**As built (2026-12-11; Task 16 reads this):**
- `sekisho mcp <env> [--tool <adapter name>]`; the endpoint is
  `<delivery gateway_url>/mcp` (`mcp_bridge::endpoint_of`), since
  `Delivery` has no MCP field yet: if Task 16 adds one, switch to it. It is
  looked up on the first message and again while it fails, so a tool
  started before `sekisho login` works once signed in.
- Errors: `-32060` sign in (the message says `sekisho login`, `--device`
  over SSH, not `--no-browser`), `-32061` may have run, `-32062`
  unavailable; `-32700`, `-32600`, `-32601` as JSON-RPC. Moved from
  `-32001..-32003`, which MCP, its SDKs and agentgateway use.
- `SEKISHO_MCP_LOG` = `off`, `error` (default), `info`, `debug`; lines are
  prefixed `sekisho mcp: ` and never hold tokens, methods or contents.
- The exchange's refusals: a subject that can't be used is
  `invalid_request` (RFC 8693 2.2.2), not `invalid_grant`.
- agentgateway answers an `initialize` that names 2026-07-28 without the
  header with 400, bridged or not: rmcp clients must set
  `protocol_version` to 2025-11-25 for `initialize` (the e2e helper
  `sekisho_e2e::bridge` does).
- e2e: `sekisho_e2e::bridge::{spawn, old, new_then_old}` drive a bridge in
  the tools container with rmcp's client. Overhead on 200 echo calls:
  median 3.43 ms straight, 6.28 ms bridged.

### Task 16: Delivery and `sekisho connections`

**Files:**
- Create: `crates/sekisho-cli/src/commands/connections.rs`
- Modify: `crates/sekisho-catalog/src/delivery.rs`,
  `crates/sekisho-server/src/api/delivery.rs`,
  `crates/sekisho-cli/src/adapters/*.rs`,
  `crates/sekisho-cli/src/commands.rs`,
  `crates/sekisho-cli/src/commands/{use_,status}.rs`,
  `crates/sekisho-cli/src/{config.rs,install/lock.rs}`,
  `crates/sekisho-server/src/main.rs`, `Makefile` (its `--help` check)
- Test: the adapter tests, `crates/sekisho-server/tests/delivery.rs`,
  `crates/sekisho-cli/tests/connections.rs` (new)
- Docs: `docs/{cli,mcp,api}.md`

**Interfaces:**
- Changes: `McpEndpoint { url: String, client_ids:
  BTreeMap<String, String> }`, keyed by adapter name, replaces the single
  `client_id`, since each tool now has its own. `Delivery.mcp` is `Some`
  when the environment has any remote server or agent.
- Produces (D272): `sekisho connections [list]`, `sekisho connections connect
  <env> <server> [--no-browser]` and `sekisho connections disconnect
  <env> <server>`, with `--json` for `list`.

Rules:
- Each adapter writes the endpoint as `sekisho-<env>`. It adds its client
  ID only if the tool's MCP config takes one, and `x-sekisho-tool` only if
  it takes headers (D273). No file gets a token. Read each tool's config
  at the version pinned in `e2e/tools.Dockerfile`, and record in the
  ledger which field it uses, or that there isn't one (this answers the
  second half of risk 3).
- **How a tool signs in (D280):** `tool`, through the tool's own browser
  sign-in, or `cli`, through the bridge. `sekisho use --mcp-sign-in
  auto|tool|cli` chooses, and `use` and `status` say which one is used
  and why.
  - `auto` (the default) uses `cli` with `SEKISHO_KEY`, or over SSH
    (`SSH_CONNECTION` or `SSH_TTY` is set, which `Vars` now reads).
    Otherwise it uses `tool`.
  - The signed lock keeps the choice for each environment, so a folder
    used both over SSH and locally doesn't switch back and forth. Later
    installs keep it until `--mcp-sign-in` is given. With `SEKISHO_KEY`,
    an install always uses `cli`, which isn't kept (D276). A lock from
    before this has no choice, so `auto` decides.
  - If Task 17 shows that a tool can't finish its own sign-in, its adapter
    always uses `cli`, so no tool is left without MCP.
- **With `cli`,** the adapter writes a local MCP server, `sekisho-<env>`,
  that runs `sekisho mcp <env> --tool <name>`, with the same path to
  `sekisho` that `apiKeyHelper` uses. No URL, client ID or header is
  written, so switching modes replaces the whole entry. The bridge needs
  `SEKISHO_URL`, `SEKISHO_KEY`, `SEKISHO_RUN_URL`, `SEKISHO_RUN_KEY` and
  any config folder variable the CLI reads. On Linux it also needs what
  Secret Service uses (`DBUS_SESSION_BUS_ADDRESS`, `XDG_RUNTIME_DIR`).
  Tools that filter their servers' environment (Codex and Gemini CLI)
  get these **by name, never by value**, as plan 4 does for local
  servers. A variable that isn't set must not arrive empty. Codex names
  only variables it can pass, and Gemini CLI names only ones that are set
  when `use` runs, or says to run `use` again.
- The server still reads the old `client_id`, so an older delivery
  document doesn't break the CLI.
- A remote server that the endpoint carries is never also written as a
  server of its own. One that a plugin brings is a separate server, and
  it is still skipped as before.
- `use` and `status` list the servers that still need connecting, with
  the command to run. They never block on it. In CI (`SEKISHO_KEY`),
  nothing is said about connections.

- [x] **Step 1:** Write the failing tests:
  - for each of the eight adapters, in both scopes: the exact endpoint
    written, its client ID and header or their absence, and no token.
    Two environments give two endpoints. Uninstalling one keeps the
    other;
  - for each adapter, with `cli`: the exact entry, and the variables it
    names. **No written file, lock or output holds a key or a run
    secret.** Switching each way leaves nothing of the other mode;
  - `auto`: a plain terminal, each SSH variable, and a key. A kept choice
    wins over SSH in both directions, the flag changes it, a key isn't
    kept, and an older lock still works;
  - an environment with nothing to serve gets `mcp: null` and no
    endpoint. When its last server is removed, the next `use` removes
    the endpoint;
  - an old-format document is read;
  - the CLI's three commands, their JSON, an unknown server, and
    connecting without a browser;
  - `use` and `status` name a server that isn't connected.
- [x] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [x] **Step 3: Docs.** Where each tool's endpoint goes and how it signs
  in, and the new commands with examples. Remove the statements that the
  endpoint doesn't exist yet.
- [ ] **Step 4:** Run the workspace tests, and the CLI's on Linux. Ask,
  then commit: `feat(cli): deliver the MCP endpoint and manage connections`

**As built (2026-12-11; Task 17 reads this; rulings in the ledger):**
- The fields (risk 3, second half): Claude Code `oauth.clientId` and
  `headers`; Codex no client (none registered) and `http_headers`; Gemini
  CLI and Qwen Code `oauth: {enabled, clientId}` and `headers`; OpenCode
  and Kilo CLI `oauth.clientId` and `headers`; Copilot CLI
  `oauthClientId`, `oauthPublicClient` and `headers`; Pi `oauth.clientId`
  and `headers`.
- A project's `.mcp.json` gets one entry for Claude Code and Copilot CLI
  with no client ID or header (D322).
- The bridge's variables (D323): none written where the tool passes its
  whole environment; Codex `env_vars`; Gemini CLI
  `security.environmentVariableRedaction.allowed`, since it hides
  `*KEY*` variables from MCP servers whatever the setting says; Copilot
  CLI `${NAME}` for those set at `use`. `SEKISHO_MCP_LOG` is one of them.
- `client_ids` by tool name, the old `client_id` for every tool, and
  `mcp` only with a remote server or an agent (D324). `sekisho mcp`
  refuses an environment without it.
- `GET /api/v1/me/environments/{name}/connections`, `connections list
  [env]`, and a key's choice never kept (D325).

### Task 17: Acceptance

It proves goals 7 and 8, and closes risks 1, 3, 10, 11, 12 and 14 with the
real server and tools.

**Files:**
- Modify: `crates/sekisho-e2e/tests/{mcp,a2a,delivery,scale}.rs`,
  `crates/sekisho-e2e/src/{lib,sign_in}.rs`, `e2e/docker-compose.yml`
  (`agentgateway-2`, same config and `SESSION_KEY`), `Makefile`,
  `.claude/CLAUDE.md` (status), `.claude/skills/working-with-agentgateway/SKILL.md`
- Docs: all the pages above, `docs/README.md` and `README.md` (status, and
  the list of what isn't proven yet), `docs/testing-on-linux*.md`

| Proves | Test |
|---|---|
| 9.1, risk 3 | Each of the eight tools signs in through its **real** OAuth flow in the `tools` container. A script stands in for the browser, at Dex and on the consent page. Record for each tool: pre-registered, CIMD or dynamic; whether it checked `iss`; and whether it answers a 403 `insufficient_scope` by asking for more access (the evidence for revisiting D262). A tool that can't finish is listed as a limit, with the reason |
| 9.7, risk 1 | Two people use two tools, and each call reaches `github` as that person. A leaked MCP token can't use the API, a model, an agent or another environment |
| 9.7 (caps) | A step-up within the cap, one beyond it, and a server granting too much. Narrowing a cap stops the wider token at the next call |
| **D279, D280** | **Each of the eight tools, with no browser:** `sekisho login --no-browser`, then `use` over SSH, then the tool starts the bridge, lists the tools and calls one, with no port forwarded. A script stands in for the browser on another machine. Connecting a server mid-session works, recording which tools show its tools without a restart. Repeated without a keyring, through `sekisho run`. Earlier tests only ran the commands `use` writes, so this is the first proof that each tool starts a local server and passes it the named variables |
| 9.5, D249, D276 | **In each of the eight tools, set up by `sekisho use` with `SEKISHO_KEY`:** without the option, the key reaches only servers without sign-in. With it, the key acts as its owner until the key is revoked or the account disconnected |
| MCP's authorization rules | The CLI's token is refused on the endpoint, and its exchanged one works there and nowhere else. A bad `Origin` gets the same answer for known and unknown environments (D282). Nothing is asked of a server before approval. Metadata that moves to another issuer never receives a secret |
| 9.7, D261 | A server that lists tools to anyone and refuses only a call can still be connected |
| 9.8 | Every tool lists and asks an agent, and gets its answer. A 5 min 30 s call ends cleanly in Codex, through `agent_result` |
| 9.9 | A quarantined server and agent are gone from open sessions and every tool within 5 s |
| 9.5 | Ending the tool's session, disabling the user and revoking the key each end MCP and A2A streams within 2 s |
| 10, risk 11 | For a known and an unknown environment, over GET, POST, DELETE and OPTIONS on the endpoint, its metadata, an agent and its card: the same status, headers and body, and no clear difference in time over 50 requests each |
| Risk 10 | A session opened through one gateway works through the other, also after the first restarts |
| Risk 12 | An old and a new client, each with old, new and mixed servers: sign-in, allow-lists, the person's own token and revocation all work. Which of the eight tools speak only the new protocol, if any |
| Review Focus 1 | **Each tool:** connect a server during a session. Record whether it recovers by itself or needs a restart. If one stays broken, tell the user and put it in the docs |
| D292, Review Focus 6 | **A gateway on an old config:** stop the gateway agent, so agentgateway keeps its config; apply an update moving `github` to another URL on the mock, and connect there. Calls through the old config get a tool error, and neither URL receives a token. Start the agent: within 5 s calls reach the new URL with the new token |
| D293 | With `SEKISHO_HOOKS_FAIL_OPEN=authz,ratelimit,extproc` and the hooks stopped: model routes pass as configured, while the MCP endpoint, an agent and its card are refused and no mock receives anything |
| D289, Review Focus 7 | **In each of the eight tools:** a connected server's token is revoked at the mock. The next session (or `tools/list`) leads to `connect` naming the server with a link, recording how long each tool takes to show it |
| D290 | Two people through the real gateway: Ben's `GetTask` and follow-up message with Ana's IDs get `TaskNotFound`, and the agent receives nothing; Ana's work |
| D291 | A server's URL-mode elicitation never shows its URL in any of the eight tools, which get the tool error; a form-mode one reaches the tools that support it. Record which do |
| D296, D297 | **In each of the eight tools:** a kept server's marker reaches the model's requests at the mock model, for the tools that load server instructions, and a dropped server's never does. Record which tools load them |
| Tool names | An agent and a server with 63-character names in an environment with a 63-character name: record, for each tool, whether its tools are listed and callable, and the longest qualified name each accepts |
| Section 2 | Add `echo` through the endpoint to the latency test: the hooks still add under 5 ms (median). Report the exchange's cost separately |
| Scale | `scale` gives each of its 300 environments five servers and an agent. A change is live within 5 s, and the last of a burst too, with each version written once (D311). **With 1,000 idle GET streams open** (each sending a keep-alive through `ext_proc` every second, risk 4), the hooks' median and the reload still hold; record their CPU. If not, stop and raise it with the user |

- [x] **Step 1:** Write each row as an e2e test. Tests check what the mock
  servers and agents received, never only a status.
- [x] **Step 2:** On a fresh stack, run every suite once with
  `--no-fail-fast`, then `scale` once. Expected: all pass. Fix a
  failure in the task that owns the code, test first.
- [x] **Step 3:** Run `make check` on Linux (WSL 2).
- [x] **Step 4: Docs.** Read every page from start to finish against the
  code. Say honestly in `docs/README.md` what isn't proven end to end,
  such as real third-party servers (GitHub, Linear, Slack). Give the
  manual check: connect a real GitHub server, with a read-only scope cap.
  Update the README status, and move the risks' answers into the skill.
- [x] **Step 5:** Record each risk's answer in the design. Run the
  workspace tests, clippy and the audit. Ask, then commit:
  `test(e2e): MCP and A2A with every coding tool; docs and status`
- [x] **Step 6:** Start the independent review (Global Constraints) over
  `<start>..HEAD`. Besides the Review Focus, it looks hard at these:
  - any path by which a Sekisho token, an upstream token or a challenge
    crosses a boundary in Global Constraints;
  - the consent, connect and callback pages (forwarded links, reused
    state, mix-up, CSRF, framing, open redirects);
  - the exchange and the services listener, and the exchange's binding
    to the URL (D292);
  - the A2A parser, against what an agent's own parser would read, and
    task and context IDs (D290);
  - that no setting makes an MCP or A2A route fail open (D293), and
    that no URL-mode elicitation reaches a client (D291).

  Fix every Critical and Important finding, test first, then ask and
  commit. Record the Minors in the ledger. Then plan 5 is complete, and
  the push is the user's.

---

## Spec coverage

| Requirement | Task |
|---|---|
| 7: pin, DNS fix, low `maxTTL` | 1 |
| 9.1: sign-in, metadata, `iss`, three ways to register, redirects | 3–5, 10, 11, 16, 17 |
| 9.4: the MCP and A2A routes, stable names, what they remove | 10–13 |
| 9.5: keys, revocation, running streams; keys and connections (D249) | 6, 9, 10, 12, 17 |
| 9.7: endpoint, allow-lists, people's own tokens, scope caps, admins' OAuth clients, disconnecting, both protocols | 2, 6–12, 16, 17 |
| 9.8: agents' routes, cards, tools, progress, tasks, dropped streams, other kinds of answer; caller ID (D247), push (D248) | 13–15, 17 |
| 9.9: quarantine leaves the gateway within 5 s; toolkits' servers and agents once each, with their tools unioned | 7, 11–14, 17 |
| 9.10: the endpoint in each tool's config, with no token | 16 |
| 9.6: the coding tool's header on the endpoint (D273) | 11, 16 |
| MCP 2026-07-28: audience, exact redirects, consent order and contents, issuers | 3–5, 8, 10, 17 |
| Sign-in over SSH (D279–D281), and CI keys through the same bridge (D276) | 15b, 16, 17 |
| Clients' addresses (D277); `sign_in` (D278); `Origin` (D282) | 4, 6, 8, 10, 11, 17 |
| v1.8.1 (D288) | 1 |
| A connection checked by Sekisho (D289) | 2 (row 19), 7, 14, 17 |
| Task and context IDs per person (D290) | 13, 14, 17 |
| No URL-mode elicitation (D291) | 2 (row 20), 12, 17 |
| The exchange bound to the URL (D292) | 2 (row 17), 9, 11, 17 |
| MCP and A2A routes always fail closed (D293) | 2 (row 22), 11–13, 17 |
| Server URLs without a query (D294) | 2 (row 16), 6, 8, 11 |
| A failed exchange is a tool error (D295) | 2 (row 18), 8, 12 |
| The internal MCP route (D309) | 2, 11, 12, 14, 17 |
| Servers' instructions dropped unless kept (D296, D297) | 2 (row 23), 6, 11, 14, 17 |
| 10: no oracle, stripped credentials, sealed secrets, checked addresses | 4, 7–13, 17 |
| Risks 1, 10, 11, 14, and the gateway half of 12 | 2, then 17 |
| Risk 3 | 16, 17 |

## Independent review (2026-12-14)

Fresh-context Opus (high effort), read-only, over `03737cf..3be0e50`, code
and docs against the code. No Critical. Review Focus 1–9: seven hold; 5 and 8
held only for exact-case keys. Important, fixed test first (D332):
- I1: the A2A check read its keys by exact spelling only, so an agent whose
  parser folds case or reads `task_id` could be told an ID, method or push
  setting Sekisho never saw (`Params`, `ID`, `message.task_id`); a key spelled
  another way is refused as `respelled_key`;
- I2: a compressed answer, or one labelled JSON that isn't, was released with
  its IDs unrecorded, so the caller couldn't use their own task; the route
  asks for `accept-encoding: identity` and such an answer ends with 502
  (`encoded_answer`, `unreadable_answer`);
- docs: `docs/mcp.md` claimed a refresh before a 401 marks a connection (no
  code does); `docs/a2a-agents.md`, `docs/gateway.md` and `docs/mcp.md` now
  state the limits.
Minors, fixed afterwards on the user's yes (D333): an over-4-MiB answer or
event passed unread (now cut off with a 502), three connection lookups
ignored the entry, and a kept server could write a line that looks like
another's heading. Left for plan 8: the gateway's inner-route address
check is by literal host (M6).
