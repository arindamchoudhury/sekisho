# Sekisho: session history (private notes, tracked in Git)

Moved out of `CLAUDE.local.md` on 2026-12-07, so it is no longer loaded into
every session. Read it when you need the background of an earlier task.
Add new dated entries at the end, and keep the "Current state" section of
`CLAUDE.local.md` in step with them.

## Repository state (2026-11-10)

- Remote `origin` is the public `github.com/arindamchoudhury/sekisho`; the
  user pushed `main` (first commit `5e098cf`) themselves.
- `main` history on 2026-11-09, each from a branch fast-forwarded at the
  user's "merge it" and then deleted: `db5a5ca` plan 1 Task 1 (workspace,
  core domain types); `3b6a173` README from the release 1 design;
  `d713322` Task 2 (environment keys, secret box, crate pins); `5d31fe7`
  `pin-versions.sh --lock`; `61a2d9a` Task 3 (PostgreSQL store, providers,
  models); `9f0fbdf` Task 4 (environments, environment keys); `ee688b6`
  Task 5 (budgets, spend accounting); `831f424` Task 6 (render agentgateway
  config, crate `sekisho-gateway`); `ff9ab82` Task 7 (admin API, gateway
  config versions, crates `sekisho-server` and `sekisho-testkit`); `d007050`
  Task 8 (auth cache, crate `sekisho-hooks`); `6f86ef5` Task 9 (`extAuthz`
  hook, served by `sekisho serve`); `94745ee` Task 10 (gRPC spend charging
  and `ext_proc` stream guard, crate `sekisho-proto`); `b55c40e` Task 11
  (`sekisho gateway-agent`); `825b4e1` Task 12 (end-to-end acceptance
  against agentgateway v1.7.0 in Docker Compose, crate `sekisho-e2e`,
  `Dockerfile`); `f8aaf61` (2026-11-10) the fixes from plan 1's whole-plan
  review; `470f92e` (2026-11-10) README and `.claude/CLAUDE.md` status, the
  agentgateway skill's v1.7.0 findings, and the display-currency decisions
  (D60, D61); `48dcae5` (2026-11-10) M1: validation errors no longer quote
  config values, so provider keys can't reach the logs. Committed directly
  on `main` (2026-11-10): `11cfe26` M8 (agents follow a re-created database,
  never spin); `91e3fde` M9 (spend charges retried per budget); `8056b96` M6
  (the bare test route needs the `e2e` feature); `12339a4` M10 (e2e: a
  change to a stream's own environment). Then `c345a8b` (default models, environment
  labels, later-release placements; D62–D64) and `bf0cf0a` (plan 1b's
  decisions D65–D72 and the audit's plan 1b key), then `a1ca31d` (release 1
  targets eight coding tools: Copilot CLI, Pi, Qwen Code and Kilo CLI added;
  D19), then `58e1447` (plan 1b Task 1: Bedrock and Azure provider kinds,
  credentials and address checks in the store, migration 0003) and `f49712b`
  (plan 1b Task 2: admin API for Bedrock and Azure providers) and `a008f75`
  (plan 1b Task 3: render Bedrock and Azure backends), then on 2026-11-11
  `77568a6` (plan 1b Task 4: mock Bedrock Converse and Azure v1 endpoints,
  workspace dependency `crc`) and `98daf99` (plan 1b Task 5: Bedrock and
  Azure e2e tests; README and `.claude/CLAUDE.md` status) and `99e334b` (the
  independent review's two fixes: one read per provider in
  `build_snapshot`, a second colon refused in base URLs), then `5176e5f`
(plan 1's second review: spend charged on its own task) and `9c33781`
(plan 1c's decisions D73–D79 and audit key), then `7b16518` (plan 1c Task 1:
four-part model prices, migration 0004) and `461c189` (Task 2: o200k token
counting, Claude scaling, a copy of agentgateway's catalog; dependency
`tiktoken` 4.1.2) and `d8ba640` (Task 3: prompt counting and five spend
measures in the gateway config; the rate-limit service charges only the
catalog measure until Task 5) and `b7dc8b3` (Task 4: the stream hook tallies each answer it relays, `sekisho_hooks::tally`) and `13a6165` (Task 5: the rate-limit service charges admin prices, catalog costs and estimates for streams that end early; the catalog-only bridge is gone) and `b8b5e45` (Task 7: agentgateway v1.7.0 never reports a stream that ends early, so the rate-limit service records each request's start from a cost-less `prompt` descriptor and estimates unreported streams; D80) and `d4d2451` (Task 6: e2e for cut-off, revoked and Bedrock streams and a dated model name; the agentgateway skill; README status) and `7c073e7` (the independent review's fixes: a stream counts as stalled only after an hour without change; no answer status, no charge, D81; estimates use the provider's streamed counts) and, on 2026-11-12, `7f4b4d1` (six review minors; a Claude stream the provider ends mid-answer is charged the answer the client got) and `2a0c8b9` (plan 2's decisions D82–D99 in the docs audit) and `ec2ef9d` (A2A agents reach every coding tool as MCP tools: README and the audit's D100–D101) and `dedc2cd` (local MCP servers name exact versions, decided after RedMonk's 2026-10-19 article on MCP and A2A registries: README and the audit's D102–D103; design 9.9) and `6498dd8` (plan 2 Task 1: session
tokens, access rules, the `invalid` key state; dependencies jsonwebtoken and
ed25519-dalek) and `6dd4fcf` (plan 2 Task 2: the Dex client, crate
`sekisho-auth`, Dex's `api.proto` in `sekisho-proto`, proved against Dex
v2.46.1 on PostgreSQL 18) and `20c1966` (D104 in the docs audit: a Dex 500
at refresh is unavailable), then another session's `10d8bd7` (D105–D108
in the docs audit), then on 2026-11-13 `7a8fbb6` (plan 2 Task 3: users,
groups, sessions ending, owners and offboarding, migration 0005) and
`db40a62` (plan 2 Task 4: sessions, OAuth state, device codes, setup links,
signing keys, Dex tokens, IdP checks, migration 0006) and `27117e1` (plan 2
Task 5: session tokens through the hooks, invalid keys, spend charged to
the person) and `140e94b` (open-weight models and providers chosen by
model: README and the audit's D109–D120, D22 and D65 updated), then on
2026-11-14 `d8a6966` (plan 2 Task 6: the OAuth 2.1 server, refresh with
Dex re-checks, revocation, the daily IdP sweep, `DexError::Unreachable`,
the testkit's `FakeDex`) and `cdec415` (plan 2 Task 7: the device flow;
every sign-in at Dex bound to its browser, the code flow's too) and
`94fa512` (`.claude/CLAUDE.md` rule 7 and the plan skill: check both ACH and
Obot, fetched first) and `fa76cc4` (rule 7 reworded: learn from ACH and Obot,
don't copy them) and `5b184a6` (D121–D122 in the docs audit: local passwords
of 15 characters to 72 bytes, judged by zxcvbn's top score) and `9aeee1c`
(plan 2 Task 8: local accounts, the first admin, `admin-link`) and `af72044`
(fix to Task 7: only Dex's `access_denied` denies a device; clients get
`server_error` or `temporarily_unavailable` when Dex fails) and `430d95a`
(plan 2 Task 9: the people API, admins by session, offboarding; `serve`
starts sign-in) and `13f0232` (plan 2 Task 10: e2e with Dex, 39/39 twice)
and `fcc8077` (no SAML connectors, the user's D123) and `3910430` (plan 2's
independent review fixes: the refresh deadlock, lost Dex tokens, connector
deletion, identity providers' groups named `<connector>/<group>`; the user's
D124 and our calls D125–D127) and `6510588` (nine of that review's minors:
pool limits, admin-suspended keys, setup links held, reused codes, path
discovery, bootstrap 429, cache reload, group order, the purge; D128–D134,
migration 0007), then `4983947` (2026-11-15: plan 1d's D135–D140 and D114's amendment in the docs audit) and `8f7476d` (2026-11-15: where APM's remaining features go, D141–D145, README and audit), then `164aa30` (2026-11-15: plan 1d Task 1: client APIs, what reaches each model, host APIs and the 12 host presets in `sekisho-core`), then `982b120` (2026-11-15: plugins packed with APM, D146; README and `decisions.tsv`, another session's), then `1bb9275` (2026-11-15: plan 1d Task 2: default cache prices follow the model, the catalog copy moves to `sekisho-core`), then `5c7fbf3` (2026-11-15: the Agentic Identity Broker's placements, D147–D151, `decisions.tsv`, another session's), then `2dee599` (2026-11-15: the flaky new-user authz test uses a cache without the refresh task), then `dd5bf9f` (2026-11-15: plan 1d Task 3: one agentgateway `llm:` block serves every environment's model routes, each provider written once with its credential), then `88a7b16` (2026-11-15: plan 1d Task 4: providers without a route format, migration 0008; OpenAI-compatible hosts declare their APIs and a catalog key; host presets in the API), then another session's `d9b34ba` (2026-11-15: agents as service accounts, D151–D161, `decisions.tsv`), then `63aa158` (2026-11-16: plan 1d Task 5: `extAuthz` refuses a model the environment or the client's API can't reach), then `37d6d9f` (2026-11-16: README: model requests and the gateway's refusals), then `7dc8fea` (2026-11-16: `docs/`, the public docs of what works today, eight pages; CLAUDE.md rule 2 tracks it; the audit checks it for private links), then `4d5680b` (2026-11-16: docs gaps from plans 1, 1b, 1c and 2 filled), then `6334412` (2026-11-16: the plan-writing skill gives every task a docs step), then `058b987` (2026-11-16: the after-plan review checks docs too), then `39cdc5b` (2026-11-16: plan 1d Task 6: e2e for open-weight hosts, mixed providers and the Gemini route; 56/56 twice), then `61c52ad` (2026-11-16: plan 1d Task 7: scale measured; the gateway agent writes the latest config again after 2 s, D162), then `c10115f` (2026-11-16: plan 1d's review fix: base URLs read as agentgateway reads them; docs), then `aa6c2bd` (2026-11-16: links agentgateway/agentgateway#4427), then `491bdd4` (2026-11-16: six of plan 1d's review minors). The user pushed up to `2f71f34` (seen 2026-12-06): `origin/main` = `2f71f34`
  until the next push. GitHub has only `main`.
- No `protoc` on this machine: `sekisho-proto` compiles the vendored protos
  with `protox` (pure Rust), so none is needed. Neither Git Bash's nor
  Windows' `curl` supports HTTP/2, so gRPC can't be called from the shell.
- The 14-day rule covers every crate in `Cargo.lock`. Task 1's lock slipped
  in syn 3.0.10 and itoa 1.0.19 published the same day (fixed in Task 2);
  `pin-versions.sh --lock --since HEAD` now catches this.
- GitHub's About box: the user set the description and 14 topics on
  2026-11-09 (checked; they match what was approved). No website yet.
- Plan 1 progress ledger (git-ignored):
  `.superpowers/sdd/2026-11-08-plan-1-governed-gateway-core/progress.md`.
  **Plan 1 is complete** (2026-11-10): Tasks 1–12 plus the final review's
  fix pass, merged into `main`. Minors: M1, M6, M8, M9, M10 fixed and M11
  done; M3 → plan 7, M5 → plan 4, M2/M4/M7 → plan 8 (filed in the plans
  index; M2's tested patch is `m2-conditional-config-save.patch` in the plan
  1 log folder). Also left for later: the OpenAI Responses and Gemini routes are rendered but
  not e2e-tested (plan 4, the delivery CLI); a built-in provider's model without Sekisho prices
  that agentgateway's catalog doesn't know is charged nothing (raise for
  plan 6). The e2e stack: `docker compose -f e2e/docker-compose.yml up -d
  --build --wait`, then `cargo test -p sekisho-e2e -- --ignored
  --test-threads=1`, then `down -v` (about 5 minutes to build). The e2e
  image is built with `sekisho-server/e2e`; a plain build refuses
  `SEKISHO_E2E_BARE_ROUTE=1`.
- **Plan 1b is complete** (2026-11-11):
  `.private/superpowers/plans/2026-11-10-plan-1b-bedrock-and-azure.md`,
  Tasks 1–5 as `58e1447` (store), `f49712b` (admin API), `a008f75`
  (rendering), `77568a6` (mock model), `98daf99` (e2e: 19/19), `99e334b`
  (fixes from an independent Opus review, which found no Critical and two
  Important; its minors are deferred in the ledger). Ledger
  `.superpowers/sdd/2026-11-10-plan-1b-bedrock-and-azure/progress.md`, with
  every ruling and the deferred minors (plan 1 rows' migration untested,
  a misleading PATCH message for a setting of the wrong kind, NAT64 and
  other special address ranges, DNS check on every PATCH, the update
  Conflict branch untested, the bare route's environment ordering; and the
  reviewer's: stray spaces in the Azure endpoint error, migrated private
  providers needing the setting on their next PATCH, a bare Foundry endpoint
  on the openai format, Azure pricing by response model, old secrets in kept
  config versions, the e2e crate's description). Not proven end to end: Azure's Entra and
  cloud-identity sign-in, Claude on Foundry (the plan's manual check with
  real accounts). A read-only agentgateway v1.7.0 clone was used from the
  session scratchpad; re-clone with `git clone --depth 1 --branch v1.7.0`.
- Plan 1's second independent review (2026-11-11, ledger lines "Review 2:"
  in plan 1's folder): its charging fix (the rate-limit service answers at
  once, charges on its own task) is committed as `5176e5f`. **Plan 1c (spend accuracy)** written
  2026-11-11 and run Native (the user's choice); Task 1 committed as
  `7b16518`, Task 2 as `461c189`,
  Task 3 as `d8ba640`, Task 4 as `b7dc8b3`, Task 5 as `13a6165`; Task 7 as `b8b5e45` (added 2026-11-11 at the user's choice: agentgateway v1.7.0 sends no response-side rate-limit call for a stream that ends early, so the rate-limit service records each request's start and estimates unreported streams; D80) and Task 6 as `d4d2451` (e2e 23/23 twice). **Plan 1c is complete** (2026-11-11); its independent review found one Critical (a stream over 10 minutes lost its exact charge, and could be charged twice) and two Important (agentgateway's own errors charged the prompt; estimates ignored the provider's streamed counts), fixed test-first as `7c073e7` (D81); six of its minors fixed on 2026-11-12 as `7f4b4d1` (M1, M2, M4, M6, M7 part, M8; e2e 27/27 twice); M5, M7's Gemini array and M9 deferred; ledger `.superpowers/sdd/2026-11-11-plan-1c-spend-accuracy/`:
  `.private/superpowers/plans/2026-11-11-plan-1c-spend-accuracy.md`
  (design 9.3/9.6, D73–D79, committed in the audit as `9c33781`). Read-only reference clones of ACH, Obot and LiteLLM were
  used from the session scratchpad.
- **Plan 2 (sign-in and people)** written 2026-11-12 in a side session:
  `.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md`, 10
  tasks; its calls D82–D99 are in the design (9.1, 9.4, 9.5,
  section 14) and in `decisions.tsv`, committed on `main` as `2a0c8b9`
  (2026-11-12, with D19's missing tab fixed and the audit's `plan2` key).
  Run Native (executing-plans) like plan 1c, from `dedc2cd`; ledger
  `.superpowers/sdd/2026-11-12-plan-2-sign-in-and-people/progress.md`.
  Task 1 (session tokens, access, the `invalid` key state; dependencies
  jsonwebtoken 11.1.0, ed25519-dalek 2.2.0) committed as `6498dd8`. Task 2
  (crate `sekisho-auth`, the Dex client; Dex's `api.proto` in
  `sekisho-proto`; dependency bcrypt 0.19.3) committed as `6dd4fcf`, and
  D104's audit row as `20c1966`. Task 3 (people in the store: migration
  0005, users, groups, sessions ending, offboarding, owners and persons as
  user IDs; the admin API carries user IDs until Task 9) committed as
  `7a8fbb6` (2026-11-13). Task 4 (sign-in state in the store: migration
  0006, sessions and refresh rotation, OAuth requests, codes, device codes,
  setup links, install settings, signing keys, Dex tokens, IdP checks)
  committed as `db40a62` (2026-11-13). Task 5 (session tokens through the
  hooks, invalid keys, charges to the person) committed as `27117e1`
  (2026-11-13). Task 6 (the OAuth server: code flow, refresh with Dex,
  revocation, the daily IdP check; `DexError::Unreachable` for no answer,
  so the sweep keeps a claim after Dex's 500; `sekisho_testkit::FakeDex`)
  committed as `d8a6966` (2026-11-14). Task 7 (the device flow; every sign-in
  at Dex bound to its browser by a cookie whose SHA-256 is the Dex nonce,
  fixing a forwarded-link gap in Task 6's code flow; a `SameSite=Strict`
  form token on the device confirmation) committed as `cdec415`
  (2026-11-14). Task 8 (local accounts: `/setup` for the first admin with
  a queued bootstrap check, setup links, reset, delete, `sekisho admin-link`;
  passwords per the user's D121, NIST SP 800-63B-4: 15 characters to 72
  bytes and zxcvbn's top score, D122; dependency `zxcvbn` 3.1.1) committed
  as `9aeee1c` (2026-11-14), then Task 7's Dex-error fix as `af72044`. Task 9
  (the API takes session tokens, users read live per request; me routes and
  people's own keys; users, groups, local accounts, connectors, signing
  keys; offboarding then Dex; no admin can lock themselves out; `serve`
  registers with Dex in the background, 503 until then) committed as
  `430d95a` (2026-11-14). Task 10 (Dex in the e2e stack; sign-in helpers in
  `sekisho_e2e`; 12 new e2e tests; e2e 39/39 twice; README status and the
  device flow with curl) committed as `13f0232`, and the user's D123 (no
  SAML: Dex v2.46.1 issues no refresh token for it; OIDC instead) as
  `fcc8077` (2026-11-14). **Plan 2 is complete**, and its independent
  review (fresh-context Opus, `dedc2cd..fcc8077`) is done: one Critical (a
  refresh deadlocked with disabling, offboarding and refusals) and three
  Important (a lost rotated Dex token, identity providers' groups in one
  namespace with Sekisho's, connector deletion leaving keys working), fixed
  test first as `3910430` (2026-11-14; workspace 388 passed, e2e 39/39
  twice, audit 127/127); nine of its minors were fixed at the user's
  request as `6510588` (2026-11-14; workspace 395 passed, e2e 39/39 twice,
  audit 134/134; ledger `Minors:` lines); two stay deferred (out-of-order
  sign-ins, plan 8; migration 0005's upgrade note, plan 7). Next: the push
  is the user's, then plan 1d. Deferred, to raise for plan 8: no rate limit
  on user-code guesses (ACH has none, Obot only a general per-IP one). The e2e suite can't pass again
  until Task 10. Its run against Dex v2.46.1
  found: a connector's
  refusal at refresh is HTTP 500, not `invalid_grant` (the fixes,
  dexidp/dex#5132/#5142/#5144, are on Dex `master` only), so the daily IdP
  check can't see refusals through v2.46.1; the user decided (D104) that a
  Dex 500 stays unavailable, as in ACH, and leavers are offboarded in
  Sekisho (design 9.1, risk 7, section 14, `decisions.tsv`); and Dex's
  `storage: memory` deadlocks on a local account's refresh, so the tests run
  Dex on `postgres:18`. Read-only clones of Dex v2.46.1 (`75eb192`),
  agentgateway v1.7.0, ACH (`3f876ec`) and Obot (`ab9b95f`) were used from
  that session's scratchpad; re-clone with `git clone --depth 1`.
- **Plan 1d (open-weight hosts, providers chosen by model)** written
  2026-11-15: `.private/superpowers/plans/2026-11-15-plan-1d-open-weight-hosts.md`,
  7 tasks from `6510588`. Its calls D135–D140 and D114's amendment are in
  the design and `decisions.tsv` (audit 140/140; `audit.sh` gained the
  `plan1d` key), committed on `main` as `4983947` (2026-11-15, those two
  files only). A read-only agentgateway v1.7.0 clone was used from that
  session's scratchpad; ACH (`f3e9348`) and Obot (`7df51969c`) were
  fetched and current. Run Native (executing-plans) from `4983947`; ledger
  `.superpowers/sdd/2026-11-15-plan-1d-open-weight-hosts/progress.md`.
  Task 1 (`ClientApi` and `of_route`, `is_claude`, `reaches`,
  `reaches_format`, `HostApis`, the 12 presets in `sekisho_core::presets`;
  checked against agentgateway v1.7.0 in the local clone) committed as
  `164aa30` (2026-11-15; core 66 passed, workspace 403 passed). Its parent
  is another session's `8f7476d`, so Task 1's range is
  `8f7476d..164aa30`. Task 2 (`CacheDefaults::for_model`: Claude on any
  provider keeps Anthropic's cache ratios, OpenAI-compatible hosts default
  to the input price; `ProviderKind::catalog_key`; the catalog copy and
  `catalog::{rates, knows}` moved to `sekisho-core`) committed as `1bb9275`
  (2026-11-15; workspace 408 passed; range `982b120..1bb9275`, its parent
  being another session's D146 commit). Task 3 (one `llm:` block mounted
  at `/env`: `llm.providers` once each with `defaults.auth`, a model entry
  per environment and model matched on `x-sekisho-env`, `MODEL_ROUTE_RULE`,
  charges from `metadata.sekisho_env`; the bare route a top-level route)
  committed as `dd5bf9f` (2026-11-15; range `2dee599..dd5bf9f`; workspace
  408 passed, e2e 39/39 twice on an offline-built image). The e2e helper
  `wait_route_at` now reads the agent's config file
  (`docker compose exec -T gateway-agent cat /config/config.yaml`), since
  the router answers 404 for any model of an environment it lacks; Task 5's
  refusal bodies must not carry a `"reason"` key. `validate.sh` can't reach
  GitHub from this shell: seed its cache
  (`${TMPDIR:-/tmp}/sekisho-agw-schema/config-v1.7.0.schema.json`) from
  `git -C ../agentgateway show v1.7.0:schema/config.json`. Task 4
  (migration 0008 drops `api_format`, adds `apis` and `catalog_key`;
  Claude on Azure checked per model; a model needs no price when the
  catalog has it under its host's key; `preset` on `POST
  /api/v1/providers` and `GET /api/v1/provider-presets`) committed as
  `88a7b16` (2026-11-15; range `dd5bf9f..88a7b16`; workspace 417 passed;
  e2e not run, Task 6 runs it). Task 5 (`extAuthz` checks the model:
  `EnvModel` in the auth snapshot, models in the cache, `x-sekisho-model`;
  POST to a model endpoint else 404 `not_found`, a listed model else 404
  `model_not_found`, an API that reaches it else 400 `api_not_served`,
  before the budget; e2e expectations updated, not run) done on
  2026-11-16 from `d9b34ba` (workspace 426 passed), committed as
  `63aa158` (range `d9b34ba..63aa158`). Task 6 (e2e: `hosts.rs`, 17 tests; the mock speaks Responses, Gemini, count_tokens and cache reads; helpers moved to the e2e lib; e2e 56/56 twice; docs updated) committed as `39cdc5b` (2026-11-16; range `058b987..39cdc5b`). Task 7 (scale measured: render 1,000 envs in 164 ms; up to 3,000 envs at the gateway with no added latency) found agentgateway v1.7.0 can miss a config write during a reload; the user decided D162 (the gateway agent writes the latest config once more after 2 s) and to report it upstream with gh after approving the text (draft in the session scratchpad). Workspace 428, e2e 56/56 with the new agent; docs, README, CLAUDE.md and the skill updated; committed as `61c52ad` (range `39cdc5b..61c52ad`). All 7 tasks built. Independent review (Opus) of `4983947..61c52ad`, code and docs: no Critical; Important: base URLs read by a hand splitter but by agentgateway with `url::Url::parse` (a typo froze every environment's config; a backslash hid the metadata address), and two docs claims; fixed test-first with one parser (`sekisho_store::address::parse_base_url`), workspace 431, e2e 56/56; 9 minors deferred in the ledger; committed as `c10115f`. **Plan 1d is complete** (2026-11-16). Seven of the review's minors were then fixed at the user's request (client `x-sekisho-model` removed before the provider; environment name `models` reserved; a clearer catalog-key refusal; four docs fixes), minor 6 left (0008 is already pushed: sqlx checksums), minors 1 and 5 filed under plans 6 and 8; workspace 432, e2e 56/56; committed as `491bdd4`. Then, at the user's request, every deferred minor of plans 1b and 2 was triaged against the code: four of plan 1b's dropped (no plan-1 data ever deployed; superseded by plan 1c; already fixed), the rest and plan 2's three filed in the plans index under plans 6, 7 and 8 (ledger "Triage" lines in both plans' folders). Upstream issue posted by the user as agentgateway/agentgateway#4427 (their gh token can't create issues there); the push is the user's.
  A flaky test seen on the way, not plan 1d's:
  `a_new_users_first_request_is_found` (hooks `authz.rs`) raced the auth
  cache's background reload under a full parallel run; fixed in `2dee599`
  (the test uses a cache without the refresh task).
- **APM's remaining features placed** (2026-11-15, the user's D141–D145): release 1
  gets `sekisho check` and restricted-network installs, release 2 local mode,
  release 3 SBOM export; a tighten-only source policy, package dependencies
  and Sekisho mirroring registries are not planned. Recorded in the design,
  the plans index (plans 3, 4, 8), `README.md`, `decisions.tsv`,
  `.private/comparison.md` and the feasibility study; audit 145/145.
  `README.md` and `decisions.tsv` committed on `main` as `8f7476d`.
  Then D146 (the user's, same day): plugins packed with APM are read as
  ordinary plugins (plans 3 and 4; design 9.9, 9.10, 14; README).
  Committed on `main` as `982b120` (README and `decisions.tsv` only, by
  path). Another session is running plan 1d in
  this checkout and has staged renames, so commit docs only with
  `git commit -- <paths>`.
- **The Agentic Identity Broker's remaining features placed** (2026-11-15,
  the user's D147–D151): release 1 (plan 8) gets data keys that name
  themselves, so keys can be rotated, and an optional `SEKISHO_ADMIN_LISTEN`;
  release 2 a cloud KMS; release 3 trusted chat bridges with consent;
  per-agent credentials were first placed as covered by environment keys
  (D151). In the design,
  the plans index (plan 8), the feasibility study and `decisions.tsv`
  (audit 151/151), committed on `main` as `5c7fbf3` (that file only, by
  path). Design 9.5's stale
  "never from the path" line was fixed to match D120.
- **Agents as service accounts** (2026-11-15, the user's D152–D155,
  reversing D151 the same day; our calls D156–D157): agents are
  Databricks-style service accounts with keys of their own; users and
  groups get Run, Call or Manage access to each agent; release 1 relays to
  agents deployed elsewhere (as ACH), release 2 can start one per session
  (Obot's Claude Environments does it for Claude only); any key can be
  narrowed to some of its environment's models, MCP servers and tools. New
  design section 9.14, plus 4, 5, 8, 9.5, 9.6, 9.8, 9.11, 9.12, 13, 14; a
  new plan 5b in the plans index (after plan 5); comparison and
  feasibility rows. Read at broker `a87afa98` (pulled that day), ACH
  `f3e9348`, Obot `7df51969c`. Then, after checking these against Google
  Cloud's and Databricks' service accounts, Entra Agent ID and OWASP's
  ASI03, the user applied four fixes (D158–D161): Run never reaches further
  than the person's own access; only admins put agents in groups; linked
  agents get a signed token naming the caller with every call, and audit
  records the caller; agent keys expire within 90 days. Audit 161/161.
  `decisions.tsv` committed on `main` as `d9b34ba` (that file only, by
  path).
- **A2A research** (2026-11-12): `.private/research/a2a.md`, every claim
  checked against a source (its section 7). The user decided (D100) that
  every coding tool reaches A2A agents as tools on the environment's MCP
  endpoint, served by Sekisho (design 9.8); Gemini CLI's own remote-agent
  files go in release 2 (D101, our call). Still open for the user before
  plan 5: signed caller identity in release 1, push notifications, and
  whether Sekisho serves each agent's pinned card. Committed as `ec2ef9d`.
  Later on 2026-11-12 the note's section 5 gained ACH's whole A2A path,
  read at `78cffa6` in the user's clone at `C:\Users\arind\Projects\ach`.
  It also gained LiteLLM v1.109.1's agent headers and the "ackstorm patch"
  (LiteLLM issue #42766, PR #43200, still open). The main finding: ACH's
  signed caller token reaches an A2A agent only if LiteLLM forwards it
  (`extra_headers`). Section 6 now says that one MCP endpoint needs a
  separate tool name per agent. A LiteLLM v1.109.1 clone is in that
  session's scratchpad. A third pass the same day added more findings.
  ackstorm's `ach-agent` (`dc53b1f`) checks a shared secret, not ACH's
  token, and its task store puts every caller under one empty owner.
  LiteLLM still sends `GetTask` as v0.3 `tasks/get`, checks push webhook
  URLs, and prices agents per call or per estimated token. ACH's issue #51
  and PR #54 explain the one-MCP-server-per-agent choice. A new section 4.1
  tabulates each coding tool's MCP call limit: Codex 5 min, Gemini CLI and
  Qwen Code 10 min, and Kilo CLI and Pi 60 s, which progress resets. It also
  notes Claude Code's MCP tasks extension as a lead for long A2A tasks.
  Questions only ACH's developers can answer are in section 5.1, ranked,
  each with what it settles (updated after D105–D108). A fourth pass (also 2026-11-12) added section 4.2 on MCP tasks.
  Only Claude Code supports the 2026-07-28 tasks extension (public beta,
  terminal only); Copilot CLI has the experimental 2025-11-25 form, and the
  other six have neither. agentgateway v1.7.0 already relays the extension
  (PR #2745), and `rmcp` 3.x implements it on the server side. Then the
  design took these findings: 9.8's "How the tools work" (our calls
  D105–D108: a tool name per agent, the same checks as the A2A route,
  progress every 30 s, an MCP task for clients that declare the extension,
  resubscribe/`GetTask` after a drop, non-text parts kept), section 11's
  A2A findings, risk 14 (MCP tasks through agentgateway, before plan 5
  builds the task path), section 14 and the plans index's plan 5 row.
  Audit: 108/108. The four rows in `decisions.tsv` are committed on `main`
  as `10d8bd7` (2026-11-12; that file only).
- **Open-weight models** (2026-11-13): research
  `.private/research/open-weight-providers.md` (makers' APIs, hosts,
  clouds, self-hosted servers, licences, Wagtail's and xigh's comparisons)
  and risk 9's spike `.private/research/spike-risk-9.md`: one agentgateway
  `llm:` block with a model entry per environment and model works with
  Sekisho's real hooks, run from the `sekisho-e2e:dev` image built for
  `7f4b4d1` with a hand-edited config (the stack torn down after). The user
  decided D109–D112 (open-weight hosts such as Scaleway in release 1; the
  one-provider-per-format limit lifted in a new plan 1d after plan 2; one
  Bedrock or Azure provider for every tool; host presets); D113–D120 are
  our calls. In the design (8, 9.2, 9.3, 9.4, 9.6, 9.10, 11, risk 9,
  section 14) and the plans index; committed as `140e94b`. Plan 1d is
  written just before it starts.
- **Plan 3 (catalogs)** written 2026-11-17:
  `.private/superpowers/plans/2026-11-17-plan-3-catalogs.md`, 11 tasks from
  `491bdd4`. The user's D163 (pin and serve A2A cards) and our calls
  D164–D178 are in the design and `decisions.tsv` (audit 178/178; `audit.sh`
  gained the `plan3` key); the README's A2A and APM lines say so. Their files
  committed on `main` as `41132c8` (2026-11-17; those three files). ACH
  `f3e9348` (no new commits), Obot pulled to `5e471f101`, APM `f574a62c`
  were read; the agentgateway clone is on the branch
  `fix/config-watch-rearm-before-reload` (the user's), so it was left alone.
  Run Native (executing-plans) from `41132c8`; ledger
  `.superpowers/sdd/2026-11-17-plan-3-catalogs/progress.md`. Task 1 (crate
  `sekisho-catalog`: names, references, labels, exact versions, image
  references, hidden characters, source settings; `SourceName` and
  `EntryName` in `sekisho_core::names`) committed as `7e53a20`
  (2026-11-17; range `41132c8..7e53a20`; workspace 450 passed).
  Task 2 (Obot and Sekisho catalogs, Obot's virtual servers, A2A cards,
  an entry's files, the revision digest; `check_source`; dependency `glob`
  0.3.4) committed as `c6b6839` (2026-11-17; range `7e53a20..c6b6839`;
  workspace 474 passed). Its symlink tests skip on Windows (no privilege):
  run them on Linux in `rust:1.99.1-slim-trixie` offline from `cargo
  vendor` output (`--config source.crates-io.replace-with=...`).
  Task 3 (skills, plugins with APM bundle checks and exact-version MCP
  launches, prompts; APM's clone pulled to `2769573f`) committed as
  `ff5b138` (2026-11-17; range `570938f..ff5b138`, its base another
  commit of this session's toolkit docs; workspace 493 passed, Linux 17/17).
  Task 4 (the `sekisho/v1alpha1` environment format, toolkits included;
  `check_source(Environments)`) committed as `0ef2e6a` (2026-11-17; range
  `ff5b138..0ef2e6a`; workspace 501 passed).
  Task 5 (catalogs in the store, migration 0009; `ChangeKind::Catalog`;
  `environment_catalog` moved to Task 8) committed as `632b9a1`
  (2026-11-17; range `0ef2e6a..632b9a1`; workspace 516 passed).
  Task 6 (the sync engine: hardened, pinned git; hyper-rustls with ring for
  registries and cards, reqwest left plain HTTP; scheduler; testkit Git,
  registry and agent servers; image gains git 2.47.3) committed as
  `1714f8c` (2026-11-17; range `632b9a1..1714f8c`; workspace 538 passed).
  The image was built offline: `cargo vendor` into the scratchpad, plus a
  `cargo-config/config.toml` build context, from a scratch Dockerfile.
  Task 7 (the catalog API: sources, sync, latest report, apply, Obot
  import via `sekisho_catalog::source::ObotRepository`; entries, files,
  owners, quarantine; registry credentials; offboarding hands over
  entries; `docs/catalogs.md`) committed as `349850f` (2026-11-17; range
  `1714f8c..349850f`; workspace 554 passed). `in_use` on source delete and
  an entry's environments wait for Task 8. Task 7b (toolkits: `kind:
  Toolkit`, bindings at sync in migration 0010, `toolkit_members`, entries'
  `toolkits`, `in_use` for other sources' toolkits; `sekisho-server` gains
  tokio's `process` feature) committed as `1cdfce5` (2026-11-17; range
  `349850f..1cdfce5`; workspace 564 passed). Task 8 (environments list
  catalog entries and toolkits, bound when saved; default and small
  models, labels; `environment_catalog(s)`; YAML in and out; `PATCH` for
  the owner, JSON `PUT` still takes `owner`; migration 0011; entries'
  `environments` and source `in_use`) committed as `bec44d7` (2026-11-18;
  range `1cdfce5..bec44d7`; workspace 581 passed). Docker Desktop may be
  stopped at the start of a day: start it before database tests. On
  2026-11-18 its engine also hung (API timeouts, `docker desktop restart`
  hung): at the user's yes, `taskkill //F //T` its processes, `wsl
  --terminate docker-desktop`, start it again, check with `hello-world`.
  Task 9 (Obot virtual servers offered from the applied sync and made into
  environments, never replacing one; `applied_vmcps`,
  `create_environment`) committed as `bcd0ef8` (2026-11-18; range
  `bec44d7..bcd0ef8`; workspace 585 passed). Task 10 (Git mode:
  `/api/v1/git-mode`, the `environments` source applied on each commit,
  proposals as GitHub pull requests via `catalog::github`, migration
  0012; testkit `github` mock and `Repo::remove`) committed as `0d24dec`
  (2026-11-18; range `bcd0ef8..0d24dec`; workspace 596 passed). ACH was
  fast-forwarded to `42ab2fc` (v1.1.18) and Obot to `8175282f3` that day.
  Task 11 (e2e: the mock serves Git, a registry, agent cards and the GitHub
  mock; eight catalog tests; README and status) committed as `f548d07`
  (2026-11-18; range `0d24dec..f548d07`; e2e 65/65 twice with
  `--no-fail-fast`). **Plan 3 is complete** (2026-11-18). Its independent
  review (fresh-context Opus, `41132c8..f548d07`) found no Critical and
  four Important, fixed test first with one raised minor as `949905c`
  (workspace 601 passed, e2e 65/65); 17 minors deferred in the ledger.
  The user then decided D187 (toolkit bare references prefer their own
  source; amends D185), built and committed as `3136d55`, and D188
  (plugin launches through `bunx`, `pnpm dlx`, `yarn dlx`, `npm exec`,
  `uv tool run` and `pipx run` need exact versions; shell command lines
  are refused; extends D103), committed as `dae15c9` (workspace 612
  passed). Then `2febd0f` (`docs/testing-on-linux.md`, the Linux test
  runbook, also kept as a Claude Doc). Then `d8c2e41` (a `Makefile`: `make check` runs
  prereqs, build, lint, test, unix, images and e2e; the manual steps moved
  to `docs/testing-on-linux-by-hand.md`; the Claude Doc has both as tabs). Then `b77a3d5`
  (D189, the user's: `serve` stops in bounded time; long polls end at
  shutdown, `ext_proc` streams get `SEKISHO_SHUTDOWN_GRACE` (20s) then are
  ended with estimates charged, charges get `TALLY_WAIT` + 2 s;
  `sekisho_hooks::drain`), found by `make e2e`'s SIGTERM check.
  Then `632e213` (2026-11-19): `make e2e` and the by-hand doc run the
  scale test once, after both runs (its 300 environments made run 2's
  logout test get 404); WSL troubleshooting rows. The Claude Doc copy of
  the Linux pages is not updated. The user's Linux run (another machine,
  `/home/arindam/projects/sekisho`) also had two `PortNotExposed`
  workspace failures (testcontainers, right after start), not yet
  explained. WSL Ubuntu 24.04 now runs the checks (`~/sekisho`, Docker
  Desktop integration on, `~/.docker/config.json` emptied of
  `credsStore: desktop.exe`, since `systemd=true` drops WSL interop);
  e2e there passed 64, 64, then scale 1. Then `fec5635` (2026-11-19):
  `docs/testing-on-wsl.md`, the WSL 2 guide; the Linux pages link it.
  Then `161729b` (2026-11-19): the WSL guide's clock row. Cause of the
  random WSL database-test failures (`pg_ctl: server did not start in
  time`, `PoolTimedOut`): Windows' clock 25 s fast (`w32time` stopped)
  while Ubuntu's `systemd-timesyncd` follows NTP, so the VM's clock
  stepped ±24.6 s every 20–40 s. Not a contention problem (4 threads
  failed more). The user was given the fix (Windows auto time + Sync
  now; disable timesyncd); its rerun is not yet confirmed. Whether the
  other Linux machine's `PortNotExposed` has the same cause is unknown.
  The clock fix was confirmed (one 1.15 s step in 2 min; no more pg_ctl
  failures). The remaining `PoolTimedOut` was Docker Desktop publishing a
  dead port into WSL (1 in 200 plain postgres:18 containers, refused for
  30 s while `pg_isready` inside answered). Then `7ffd8d5` (2026-11-19):
  `sekisho_testkit::retry_unreachable` (3 tries, 10 s per port) in
  `store()` and the auth tests' Dex helper; a real retry not yet seen.
  `make check` in WSL then passed prereqs, build, lint, workspace
  (627/627), unix and the release image, and stopped on a Makefile bug
  (`--entrypoint id -u` gave `-u` to docker), fixed as `12eba3b`
  (2026-11-19); then `make images e2e` at `12eba3b` passed: both images
  (git 2.47.3, uid 65532), e2e 64, 64, scale 1, SIGTERM exit 0 in 1 s.
  Every `make check` target has now passed on Linux (WSL 2).
  The flaky hooks test was a real auth cache race (an older overlapping
  reload undid a newer one); fixed with the review's cheap minors (1, 2,
  3, 4 with migration 0013, 7, 13, 18) as `0d0b69a` (workspace 610/610,
  e2e 65/65). Minors 8–12 and 14–17 stay deferred (plans 5 and 8). The
  push is the user's. e2e
  names entries `name@source`, since the stack keeps earlier runs'
  entries. The gateway agent's timing
  tests (`sekisho-gateway` `tests/agent.rs`) can fail under a loaded full
  run; alone they pass.
  New dependencies planned: `semver` 1.0.28, `glob` 0.3.4, reqwest's
  `rustls-no-provider` with `rustls` 0.23.46 and `ring` (both already in
  `Cargo.lock`); the server image gains `git` and `ca-certificates`.
- **Plan 4 (delivery CLI)** written 2026-11-19:
  `.private/superpowers/plans/2026-11-19-plan-4-delivery-cli.md`, 12
  tasks from `12eba3b`. The user decided D190 (one environment per project
  folder) and D191 (`sekisho run <tool>`, a token-swapping loopback proxy
  for tools that can't run a command for their key); our calls D192–D212
  are in the design (9.10, 10, risk 8, section 14), `decisions.tsv`
  (audit 212/212; `audit.sh` gained the `plan4` key) and the README's
  command table, committed on `main` as `19e1c25` (those three files). ACH was pulled to `79093d9` (v1.1.22)
  and Obot to `b0c008e37` that day. The tools were read from shallow
  clones in that session's scratchpad (Codex `1826d80`, Gemini CLI
  `acfb42d`, OpenCode `88c90d0`, Pi `653f332`, Qwen Code `1de5c0b3`, Kilo
  `fc6a474`, Copilot CLI's changelog `020bbc0`) and Claude Code's docs;
  re-clone with `git clone --depth 1` if needed. Pi's npm package is now
  `@earendil-works/pi-coding-agent`. Codex 0.170 ignores
  `model_provider(s)` in a project's `.codex/config.toml` (D192).
  Then, at the user's yes the same day, Windows token storage (D213, our
  call; D195 widened): one Credential Manager entry per server with
  `persistence: Local` (`windows-native-keyring-store` 1.1.0 defaults to
  roaming `Enterprise`), the tokens one UTF-8 `set_secret` value (its
  `set_password` stores UTF-16 against the 2,560-byte cap), a keyring
  answering `NoStorageAccess`/`NoDefaultStore` (Windows over SSH with a
  key, services) counts as none, `refresh.lock` under `%LOCALAPPDATA%`;
  new direct dependency `keyring-core` 1.0.1 (2026-10-13). Read first: ACH
  `79093d9` (plain file on Windows, mode check skipped), Obot `b0c008e37`
  (go-keyring 0.2.8 → wincred 1.2.3: `PersistLocalMachine`, UTF-8), both
  current. In plan 4 (Task 1, D195, D213, review focus 7), design 10 and
  section 14, `decisions.tsv` (audit 213/213); `decisions.tsv` committed on `main`
  as `5f629d8` (that file only). Then D214 (our call, at the user's
  request): a project install and a global install of one tool both
  stay, layered by the tool; each adapter states its `layering`, and
  `use` and `status` list what the global environment adds and which
  wins each shared name (Claude Code: project models and same-named MCP
  servers, but a personal skill beats a project one; from its settings,
  mcp and skills docs). ACH `79093d9` keeps the two scopes' state blind
  to each other; Obot `b0c008e37` is user-level only. In plan 4 (Global
  Constraints, D214, comparison row, Tasks 4, 6–10), design 9.10 and
  section 14, `decisions.tsv` and a README bullet (audit 214/214);
  `decisions.tsv` and `README.md` committed on `main` as `e165a7b` (by
  path). Then the user's D215 (2026-11-19, reverses their D190 the same
  day): a folder, and the global scope, can hold several environments
  that add up, each tool's models from one; a name two environments
  deliver with different content refuses the install (the user chose
  refusing over ACH's `<env>-<name>` renaming). Our call D216: the model
  environment is the first installed or `use --models`; a clash is the
  same file or key for one tool with different content after rendering;
  the same entry at the same digest is shared, counted per environment;
  MCP endpoints `sekisho-<env>` (amends D214's `sekisho`); one lock per
  scope; `uninstall [<env>…]`. ACH re-read at `79093d9`, Obot pulled to
  `7c881b374`. In plan 4 (Global Constraints, D190/D194/D193/D201/D214,
  D215, D216, review focus 8, Tasks 3, 4, 6, 7, 10, 12, comparison row),
  design 9.10 and section 14, the plans index, `decisions.tsv` (audit
  216/216) and a README bullet; `decisions.tsv` and `README.md`
  committed on `main` as `df4c0d0` (by path).
  **Plan 4 running** Native (executing-plans) from `df4c0d0`, at the
  user's "start plan 4 task 1"; ledger
  `.superpowers/sdd/2026-11-19-plan-4-delivery-cli/progress.md` (rulings
  there). Task 1 (crate `sekisho-cli`: config, hyper+rustls client,
  keyring store with Windows `persistence: Local`, browser and device
  login, token with the refresh lock, logout; `sekisho login|logout|token`
  in `main.rs`; `docs/cli.md`; `proc-macro-crate` pinned 3.4.0) built
  2026-11-19: `sekisho-cli` 18 tests, workspace 643 passed, Linux unit
  tests 7/7 in Docker, checked by hand with `cmdkey`; committed as
  `93a16d9` (range `df4c0d0..93a16d9`). Task 2 (the delivery document
  `GET /api/v1/me/environments/{name}/delivery` and `…/blobs/{sha256}`,
  `GET /api/v1/me/spend`, `GET`/`PUT /api/v1/package-registries` as
  `install_settings` rows (no migration 0014), `POST
  /api/v1/check/references`; keys reach those four routes, read from the
  store per request; types in `sekisho_catalog::delivery`, not core (cycle);
  `SEKISHO_GATEWAY_URL`) committed as `c7229ea` (2026-11-20; range
  `119b329..c7229ea`; workspace 665 passed, clippy clean). ACH pulled to
  `b62e12f` (v1.1.26) and Obot to `19d7b41ef` that day. `cargo fmt`
  reformats `sekisho-testkit/src/leftovers.rs` (unformatted since
  `f62b914`); left for its own fix. Task 3 (`sekisho env list`, `sekisho
  keys list|create|suspend|resume|revoke` on `commands::Context`; the lock
  read by `install::lock::installed`, only its `environments` and `models`,
  which Task 4 must keep; 422 field messages reach CLI errors; the
  Makefile's `--help` check lists `env` and `keys`) committed as `8264958`
  (2026-11-20; range `c7229ea..8264958`; workspace 666 passed, clippy
  clean). Two `sekisho-auth` Dex tests timed out once under the full run's
  load and passed alone and on rerun. Then (2026-11-21) catalog naming
  research, `.private/research/catalog-naming.md` (ACH `2855a07`, Obot
  `1bdd468d5`, APM `e74759bca`; Codex `1145028` and OpenCode `b310a05`
  cloned into that session's scratchpad): the user decided D217 (skills'
  and local MCP servers' names unique across the install); our calls
  D218 (checked at sync and apply) and D219 (same entry at another digest
  is an update, amends D216); plan 4 gained Task 3b; audit 219/219;
  `README.md` and `decisions.tsv` committed on `main` as `b4885ad`. Task 3b
  (`sekisho_store::catalog::holders`: checked in `record_sync` and
  `apply_in` under one advisory lock; the apply answer gains `refused`;
  five older tests moved off shared skill names; e2e names per run)
  committed as `0b07609` (range `b4885ad..0b07609`; workspace 669 passed,
  e2e catalogs 8/8 twice on an offline-built image). A flaky test seen:
  `git_mode_applies_the_repository` (server `git_mode.rs`) once under a
  full run, 3/3 alone; a second sync can replace the report it reads.
  Task 4 (the install engine: `adapters` with the trait and
  `TestAdapter`; `install::{scope, lock, files, merge, exclude, plan}`;
  writes carry an `origin`; the lock keeps every environment's model
  settings; `NeedsConsent` for `use` to ask about; new dependency
  `jsonc-parser` 0.34.0, plus `similar` and `toml_edit`; `bstr` pinned
  1.13.1; `make unix` gains two install tests) committed as `ea7a365`
  (range `0b07609..ea7a365`; workspace 693 passed, Linux install 23/23 in
  `rust:1.99.1-slim-trixie` offline from `cargo vendor`, with a Docker
  volume `sekisho-linux-target` caching the build). Task 5 (local MCP
  servers: `install::launch`; npm 12.2.2, uv 0.13.7, pip 26.0, pipx
  1.18.16 read; `pipx run` gets `UV_EXCLUDE_NEWER` and
  `PIP_UPLOADED_PRIOR_TO`, `UV_DEFAULT_INDEX` replaces `UV_INDEX_URL`;
  plugin servers via `launch::pinned` in Tasks 7–9) committed as
  `5d9737d` (range `ea7a365..5d9737d`; workspace 701 passed). Task 6
  (`sekisho use` and `uninstall`; `adapters::ClaudeCode`; `Root::UserHome`
  for `~/.claude.json`; array-item keys for `enabledMcpjsonServers`)
  committed as `c9bd6bb` (range `5d9737d..c9bd6bb`; workspace 711 passed).
  By hand: `claude -p` from inside the Claude desktop app's shell needs
  `env -i` with only Windows' variables: the app's child-session variables
  change how a nested `claude` authenticates. The e2e stack's
  `SEKISHO_GATEWAY_URL` defaults to the public URL, so a check by hand
  needs a Compose override setting `http://127.0.0.1:3000`. Task 7
  (`sekisho run`: a loopback proxy that swaps its own key for fresh tokens,
  taking the program and gateway from the delivery document, never the
  lock, which a repository could carry; adapters `GeminiCli` (auth type
  `gemini-api-key`: its terminal refuses `gateway` at `acfb42d`) and
  `QwenCode` (`modelProviders` with `${SEKISHO_RUN_URL}` and
  `SEKISHO_RUN_KEY`); plugins taken apart by `adapters::translate`;
  `QWEN_HOME`) committed as `b28fc8a` (2026-11-22; range `c9bd6bb..b28fc8a`; workspace 729 passed).
  Gemini CLI `acfb42d` and Qwen Code `1de5c0b3` read from
  blobless clones in that session's scratchpad. Task 7b (instructions: an `instructions` source and entry kind, migration 0014; 16 KiB per environment checked at save and at apply; rules files for Claude Code and Qwen Code, an import block in `GEMINI.md` and a global extension for Gemini CLI; a repository's `AGENTS.md` and `CLAUDE.md` never written) committed as `8861fa4` (2026-11-25; range `f5d6c66..8861fa4`; workspace 757 passed, e2e catalogs 8/8 twice). Task 7c (`x-sekisho-tool`: `sekisho_core::TOOL_HEADER`, removed before the provider; Claude Code a line of `ANTHROPIC_CUSTOM_HEADERS` via `merge::line_key`, Qwen Code `customHeaders`, Gemini CLI from the run's proxy, D227 amended; agentgateway sends `extAuthz` only `includeRequestHeaders`, noted for plan 6) committed as `bfb0392` (2026-11-25; range `8861fa4..bfb0392`; workspace 762 passed, e2e 65/65 twice). Task 8 (Codex: the profile `$CODEX_HOME/sekisho-<env>.config.toml`, `auth.command`, `env_vars`, `developer_instructions` a marked section per environment via `merge::section_key`, a trust note; Copilot CLI through the run's proxy with the run's key, our call D232; `.mcp.json` shared with Claude Code; `.agents/skills/` shared; `translate::Layout` generalised; `Adapter::start_hint`) committed as `8db394c` (2026-11-27; range `6f8d6dd..8db394c`; workspace 775 passed). Codex read at `rust-v0.172.0` and Copilot CLI's public changelog (`9e146c6`) from shallow clones in that session's scratchpad. Task 9 (OpenCode in `.opencode/opencode.json` in the V1 format both V1 and V2 read; Kilo CLI in `.kilo/kilo.json` with providers in the global `kilo.json`; Pi's models through a fixed extension `.pi/extensions/sekisho-<env>.ts` registering providers only inside `sekisho run pi`, the user's D233 chosen by AskUserQuestion; `APPEND_SYSTEM.md` sections via `Format::MarkdownSections`; `.agents/skills/` shared by five tools; `translate::Commands`) committed as `6684df9` (2026-11-27; range `8db394c..6684df9`; workspace 786 passed). Read OpenCode `8815bc9` and `v1.19.6`, Kilo `698ff4e`, Pi `ccda1f7` from shallow clones in that session's scratchpad. Task 10 (`sekisho status [--global] [--dir] [--offline] [--json]`: `commands::status_report`, a serde `StatusReport`; `install::status` drift and `layered_here`; every adapter's `unmanaged` via `adapters::unmanaged_in`; `layered_notices` shared with `use`; the Makefile's `--help` check lists `status`) committed as `ce758b2` (2026-11-28; range `6684df9..ce758b2`; workspace 793 passed). Task 11 (`sekisho check [path] [--kind] [--folder] [--server] [--json]` over `check_source`; exit 3 after the report; `--server` asks `POST /api/v1/check/references` for toolkit members not in the folder and environments' references; docs with a GitHub Actions example) committed as `3cd4a19` (2026-11-28; range `ce758b2..3cd4a19`; workspace 797 passed). Task 12 (e2e with the eight real tools: `e2e/tools.Dockerfile` at Claude Code 2.1.325, Codex 0.169.0, Gemini CLI 0.68.0, OpenCode 1.19.5, Copilot CLI 1.0.112, Pi 1.5.2, Qwen Code 0.27.3, Kilo CLI 7.8.28; a `tools` service reaching the stack on loopback through socat and a short-token replica `sekisho-short`; the mock's npm registry and Python index, `quick-` models and body markers; `tests/delivery.rs`, 12 tests) built 2026-11-28: workspace 806 passed, e2e 77/77 twice on a fresh stack plus scale 1, clippy clean. The user decided D234 (an exhausted budget is 402 with `x-should-retry: false`: on 429 most tools retried for minutes and Codex hid the message) and D235 (`use`/`uninstall` run `claude plugin marketplace add|remove` and `install|uninstall`, since Claude Code 2.1.325 doesn't register a folder marketplace from project settings). npm and PyPI are reachable from Docker builds here, unlike crates. Committed as `6b17d74` (2026-11-29; range `3cd4a19..6b17d74`). All 12 tasks built. The independent review (fresh-context Opus, `df4c0d0..6b17d74`, 2026-11-29) found one Critical (a repository's `.sekisho/lock.json` could make `uninstall` write into the home folder) and three Important (rewrites widened file modes to 0644; `claude plugin` ran in the wrong folder with `--dir`; one scope's uninstall removed home-folder files another still used); the user decided D236 (locks signed per machine with `<config>/lock.key`, a foreign lock never acted on, worktrees excluded via `commondir`) and D237 (a machine-local `scopes.json` of installs, Claude Code marketplaces `sekisho-<env>-<8 hex>` per project); fixed test first: workspace 812, e2e 77/77 twice + scale, CLI on Linux green, audit 237/237; 8 minors deferred in the ledger. Committed as `03f4494` (2026-11-29). Six of the review's minors fixed at the user's request as `38748fd` (2026-11-29: shell quoting, a 60 s limit on `claude plugin`, size limits before downloads, nested home instruction files, files tools share; an OpenCode retry quirk on 429/500/… in error text, test budget names letters only); minor 7 (who `check/references` answers) left open. **Plan 4 is complete**; the push is the user's.
  Then, explaining minor 7, the user decided D238–D242 (2026-11-30): admins publish catalog entries one at a time at a version numbered per entry (the source's own version beside); publishing is visibility only, apply still decides delivery; every signed-in person browses what is published and reads published versions' files; keys don't browse; our call D243 (only applied versions publish, admins only, audited, plan 7 builds it). ACH `7c29b8d` and Obot `aa885305a` read (both current). In design 9.9, 9.12 and 14, the plans index (plan 7; minor 7 filed under plan 8), the README and `decisions.tsv` (audit 243/243); README and `decisions.tsv` committed on `main` as `aa5dd01`.
  The disk filled during the workspace run (C: 99%, `target/` 240 GB):
  `target/debug/incremental` (99 GB, cache) was removed; `target/debug/deps`
  stayed at 139 GB until the user ran `cargo clean` on 2026-11-20 (151.6 GiB
  removed; C: then 75% used, 244 GB free). At the user's yes the same day,
  `Cargo.toml` gained `[profile.dev] debug = "line-tables-only"` and no
  debug info for dependencies (`test` inherits it): one `cargo build
  --workspace --all-targets` then left `target/` at 16 GB (deps 11 GB,
  incremental 5 GB), and panics still show file and line. This is Cargo's
  build-performance guide's recommendation; its opt-in `[profile.debugging]`
  was added too, with `package."*" debug = true`, since `inherits` copies
  dev's dependency override (checked with `-v`: deps got no `debuginfo`
  without it). Committed on `main` as `119b329` (2026-11-20; `Cargo.toml`
  only). The push is the user's.
- **Leftover test containers** (2026-11-20): a WSL test run killed on
  2026-11-19 12:10 left 16 `postgres:18` containers running for 21 hours,
  and 300 anonymous postgres volumes (12.2 GB) were dangling from that
  day's dead-port experiment; both removed at the user's yes. The 233
  older dangling volumes (29.9 GB, pre-Sekisho: `gitlab_*` data, runner,
  Terraform and VS Code caches) were deleted too, at the user's "delete".
  Fix committed on `main` as `f62b914`: test containers carry
  `sekisho.test.started`, and each test process removes those over two
  hours old (`sekisho_testkit::leftovers`). testcontainers 0.28's
  `watchdog` was tried in WSL and dropped: it caught SIGINT/SIGTERM and did
  nothing, so a run couldn't be stopped. The push is the user's.
- **Plan 5 (MCP and A2A)** written 2026-12-01:
  `.private/superpowers/plans/2026-12-01-plan-5-mcp-and-a2a.md`, 17
  tasks from `108e2dd`. The user decided D246 (agentgateway v1.8.0 at
  once, published that day, an exception to the 14-day rule, for its MCP
  session fixes), D247 (caller identity opt-in per agent not linked to a
  Sekisho agent; list-tasks refused for the rest), D248 (A2A push
  refused) and D249 (a key uses its owner's connected accounts only if
  the owner allowed it). Our calls D250–D273. Then D274 (the user's,
  the same day: audit records account events, plan 6) and D275 (ours:
  what each holds). Plan 6's index row had not named the MCP and agent
  records or depended on plan 5; now it does. In the design (9.11 too; 7, 9.1,
  9.2, 9.4–9.8, 9.14, 11, risks 1 and 3, 14), the README, the plans
  index and `decisions.tsv` (audit 282/282; `audit.sh` gained the
  `plan5` key). README, `decisions.tsv` and `audit.sh` committed on
  `main` as `39040ef` (by path; the push is the user's). Read: ACH `c3638a5` and Obot `508b6443d` (both fast-forwarded
  that day), agentgateway at tags `v1.7.0` and `v1.8.0` (`131238ca`,
  2026-12-01, the first with #4302 and #4304; #4427 still open); its
  clone stays on the user's branch `fix/config-watch-rearm-before-reload`.
  The broker's clone went to `f11f0416`, not read. The draft config was
  checked against v1.8.0's schema, but nothing was run: Docker Desktop
  was stopped, and the v1.8.0 image isn't pulled yet. Plan 5's Task 2
  proves the gateway's behaviour before anything depends on it. Found:
  agentgateway copies client headers to every MCP target; every access
  token had one audience; an unnamed route's MCP sessions are tied to
  its position; v1.8.0 stops a provider's stream when a client hangs up
  (Task 1 proves the charge again) and moves Bedrock to native
  endpoints unless `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true`. New
  dependency planned: `rmcp` 3.10.0. The user hasn't reviewed the plan
  or chosen how to run it. Then, the same day, the user asked for a
  proper comparison with ACH (`97dabcd`), Obot (`508b6443d`) and the
  standards: `.private/research/mcp-a2a-ach-obot-standards.md` (the
  MCP 2026-07-28 pages through `gh api ...?ref=2026-07-28`, RFC 8707,
  the CIMD draft; D274 and D275 hadn't been checked before). Plan 5
  changed in D252–D254, D260, D261, D265, D268 and D275, and gained
  D276 (CI keys named in the endpoint's header), D277
  (`SEKISHO_TRUSTED_PROXIES`) and D278 (`sign_in`). Then the user
  decided D279 (sign-in to the MCP endpoint over SSH): Task 15b adds
  `sekisho mcp`, a local bridge (D280), which CI uses too (D276
  changed), with the CLI's token exchanged for the endpoint's (D281);
  D282 checks `Origin` (the note's section 6). 18 tasks. Found: no
  test yet proves that each tool itself starts a local MCP server
  (plan 4's test runs the command instead); plan 5's Task 17 does.
  These changes are committed on `main` as `5bf732e` (README and
  `decisions.tsv`, by path; the push is the user's), where plan 5 now
  starts. Found last: agentgateway v1.8.0 has no `Last-Event-ID`
  support, and offers `listChanged` only when a server does and the
  backend is stateful, so Sekisho's own server always offers it.
  Independent review of the plan before execution (2026-12-06, fresh-context
  Opus, read-only, at `6a6fc0f`): `.private/superpowers/plans/2026-12-06-plan-5-review.md`.
  One Critical (the exchange isn't bound to the server URL, so a gateway
  with an old config can send a person's token to a moved server), five
  Important (agentgateway v1.8.0 drops MCP target queries; fail-open
  `ext_proc` and `extAuthz` undo MCP/A2A guarantees; a failed exchange is a
  bare 400/502; a fan-out 401 hides a server silently; Task 2's hooks need
  Rust, not scripts), 15 minors; I checked C1, I1-I3, I5 at the tag. Four
  decisions for the user (v1.8.0 or v1.8.1, detecting I4, A2A task IDs
  under D247, URL-mode elicitation). The user said "Yes, apply them": the
  owner's D288 (v1.8.1), D289 (Sekisho checks connections itself), D290
  (A2A task and context IDs per person), D291 (URL-mode elicitation
  removed); our calls D292 (exchange bound to the server URL), D293 (MCP
  and A2A routes always fail closed), D294 (server URLs without a query),
  D295 (a failed exchange is a tool error). All applied to plan 5, the
  design (7, 9.4, 9.7, 9.8, 14), the plans index (plans 5 and 8),
  `decisions.tsv` and the README; audit 295/295. `README.md` and
  `decisions.tsv` committed on `main` as `03737cf` (2026-12-06, by path),
  plan 5's `<start>`; the push is the user's. ACH pulled
  to `889ebdc`, Obot to `ab950ea6e` that day.
  **Plan 5 running** Native (executing-plans) from `03737cf`, at the
  user's "Yes, start Task 1" (2026-12-07); ledger
  `.superpowers/sdd/2026-12-01-plan-5-mcp-and-a2a/progress.md`. Task 1
  (agentgateway v1.8.1, image index `sha256:d6298255…b695`; catalog and
  schema copied from the tag; `config.dns.maxTtl: 5s` always written, read
  by agentgateway only at startup; `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE`
  in compose; the mock's `x-mock-stream-id`/`GET /_streams`; compose
  service `moved-model`; e2e `the_gateway_follows_an_upstream_that_moved`,
  both cut-off tests strengthened, since v1.8 stops the provider on a
  hang-up, Bedrock too) built: e2e 79/79 twice + scale, clippy clean, audit
  305/305, workspace 835 passed; committed as `f249780` (range `03737cf..f249780`). Found: v1.8.1's catalog drops 137 models v1.7.0 priced (gpt-4,
  gpt-4-turbo, o1 on Azure, ...), so a model without Sekisho prices is then
  charged nothing (docs known limit; plan 6). The offline image build:
  `cargo vendor --locked` into the scratchpad's `build/vendor`, a copy of
  the Dockerfile with `COPY --from=vendor . /vendor`, `COPY --from=cargoconf
  config.toml /usr/local/cargo/config.toml` and `--offline`, then
  `docker buildx build --load -t sekisho-e2e:dev --build-arg
  SEKISHO_FEATURES=sekisho-server/e2e --build-context vendor=... --build-context
  cargoconf=...`. Git Bash heredocs eat backslashes in Python too: write scripts
  with the Write tool.
- **`decisions.tsv` reviewed and fixed** (2026-12-01, an independent
  Opus review of the whole file at `5bf732e`, then the fixes at the
  user's yes). The audit's "282 of 282" had been false since `5f629d8`:
  D195 had lost a tab, so nothing checked it. `audit.sh` now checks the
  file's format first (exit 1 on a malformed row), never counts an
  absent file as a pass, joins wrapped lines, and checks the design's
  body and section 14 separately (`design` means both; `body` and
  `sec14` mark exceptions: D24, D31, D32 and D183). That showed plan 4's
  calls (D194, D196-D198, D200, D203-D210, D212) missing from design
  9.10/9.9; added. Out-of-date rows fixed in the TSV and the design
  (D25, D54, D57, D59, D110, D112, D146, D164, D166, D171, D179, D185,
  D204, D230, D256 and more); weak regexes replaced and
  removal-tested; section 14 names D164-D178's IDs; new D283 (how a
  sync fetches an agent's card, ours, from plan 3). README gained agents
  as service accounts, narrower keys, `sekisho mcp` and `sekisho
  connections`; the comparison and `.claude/CLAUDE.md`'s status are up
  to date; plan 5's Task 1 moves D25's and D246's `claude` check. Audit
  283/283 (about 2 min 10 s). D141's `--server` was the user's
  decision too (confirmed 2026-12-07), so D141 stays as decided. The HN sweep's
  questions 2-4 were decided the same day: D306 (agents start read-only,
  owners approve destructive tools; plan 5b), D307 (budgets on some
  models, alerts naming what is left; plan 6), D308 (revoke every key of
  an environment or the install; plan 8); design 9.5, 9.6, 9.14, 14,
  plans index, note section 7; audit 308/308; README and `decisions.tsv`
  committed as `f8eaa0a`. Committed on
  `main` as `2f71f34` (2026-12-03, with D284–D287; `README.md`,
  `docs/README.md` and the audit skill's three files, by path), except
  `.claude/CLAUDE.md`'s status lines, which share the file with another
  session's uncommitted PostgreSQL 19 pin and wait for that commit.
- **Agent credentials research** (2026-11-17, from Hacker News thread
  50526152 on lend): `.private/research/agent-credentials.md`, plus five
  credential tools in `.private/comparison.md`. It led to D179 (our call):
  admins cap the OAuth scopes Sekisho requests for remote MCP servers, per
  catalog entry and narrowed per environment; plan 5 builds it (design 9.7,
  section 14, plans index). README and `decisions.tsv` committed on `main`
  as `f899eda` (by path; another session's plan 3 work was uncommitted).
- **Cache-rebuild report** (2026-11-17, the user's D180, after Tokendoctor
  on Hacker News): plan 6 shows cache-read and cache-write spend, the share
  of input read from the cache and estimated cache rebuilds after idle
  breaks, by person, environment, key and model; audit keeps cache reads
  and writes apart (design 9.6, 9.11, 9.12, 14; plans index plan 6). ACH
  `f3e9348` and Obot `5e471f101` read, neither detects rebuilds. Audit
  180/180. README and `decisions.tsv` committed on `main` as `e14548f` (by
  path).
- **Toolkits** (2026-11-17, the user's D181–D183, our calls D184–D186):
  reusable sets of catalog entries (MCP servers, A2A agents, skills,
  plugins, prompts; never models), themselves a catalog entry kind written
  as `kind: Toolkit` in `catalog` sources, references bound at sync, an
  environment delivering each entry once with allow-lists unioned. Read
  first: ACH lists Environment composition as not planned (`e07f4a3`);
  Obot grants whole catalogs by access rule, and obot-platform/obot#8370
  asks for one bundle per skill. Plan 3 gained Task 7b (migration 0010;
  environments 0011, Git mode 0012). In the design (8, 9.2, 9.9, 9.12,
  goal 9, section 14), plan 3, the plans index (plans 3, 4, 5, 7), the
  comparison, `README.md` and `decisions.tsv` (audit 186/186);
  `README.md` and `decisions.tsv` committed on `main` as `570938f`.
- **Instruction files research** (2026-11-22, from a r/SATNA_PROJECT post
  on harness engineering): `.private/research/instruction-files.md`. ACH
  `fc69e6c` added an `Instruction` kind on 2026-11-21 (separate rules files
  per tool, never the user's `CLAUDE.md`; Codex gets none); Obot has none;
  APM `6f1e56aae` compiles into root files only with its marker. Each of
  the eight tools' loader read from shallow clones in that session's
  scratchpad. Found: design 9.10 promises plugins' `instructions/` but plan
  4 has no step for it. Recommended option B (an `instructions` catalog
  kind, separate files, Codex via `developer_instructions`); awaiting the
  user's decision. APM's clone pulled to `6f1e56aae` (v0.37.0). Second
  pass the same day, at the user's request: standards (AGENTS.md, MCP
  server instructions, SEP-2640 skills over MCP), MCP and session-start
  hook channels per tool, gateway injection (agentgateway `prompts` not
  available in the `llm:` block; would need `ext_proc` body buffering),
  Cursor Team Rules, Copilot org instructions (not in the CLI), ruler,
  rulesync, and five arXiv papers. The note now recommends files of
  Sekisho's own (4 KiB each, 16 KiB per environment, origin heading) and
  required instructions at the gateway as a later decision after a spike.
  The user decided D220 ("Yes, as recommended", 2026-11-22): release 1
  has an `instructions` kind delivered as files; our calls D221–D225
  (gateway injection placed in release 2 after a spike, D225). Recorded
  in the design (9.9, 9.10, 13, 14), `decisions.tsv`, the README, plan 4
  (new Task 7b after Task 7; Tasks 8–12 extended) and the plans index; `README.md` and `decisions.tsv` committed on `main` as `4fa5fa2` (by path).
- **Coding-tool attribution research** (2026-11-22, from Hacker News
  46988596 on harness differences): `.private/research/coding-tool-attribution.md`.
  ACH `fc69e6c` parses the User-Agent by substring, Obot `1bdd468d5` keeps
  it raw plus Claude Code's and Codex's session IDs, LiteLLM tags it raw.
  Found: Qwen Code sends `claude-cli/<its version>` to any non-Anthropic
  base URL, so a User-Agent alone misattributes. Recommended: an
  `x-sekisho-tool` header written by plan 4's adapters (or `sekisho run`'s
  proxy; Copilot CLI takes no custom headers), recorded and reported in
  plan 6, the version read from the User-Agent; report-only. The user
  decided D226 ("Yes, as recommended", 2026-11-22); our calls D227–D230.
  Recorded in the design (9.6, 9.10, 9.11, 9.12, 14), `decisions.tsv`,
  the README, plan 4 (new Task 7c after Task 7b; Tasks 8, 9) and the
  plans index (plans 4, 5, 6); audit 230/230. `README.md` and
  `decisions.tsv` committed on `main` as `f5d6c66` (by path).
- **Harness-engineering direction** (2026-11-30): the user asked whether
  Sekisho could also be a "harness engineering platform" and wants both
  hooks (and subagents) across tools and evals. No roadmap decision yet,
  nothing in the design or `decisions.tsv`. Scope of a throwaway test,
  with the practice the user chose ("run the tests before finishing"):
  `.private/research/spike-harness-evals.md` (5 cells, 10 tasks, 3 runs:
  150 runs after a 26-run pilot; stage 0 uses the mock model). Each paid
  stage needs the user's cap first. **Stage 0 passed on 2026-11-30**
  (mock model; results in the note's section 10): 10 runs without
  Harbor, then 11 of 11 through Harbor 0.26.0, which the user installed
  in `~/harness-evals/venv` in WSL's `Ubuntu` (the distro's name; `uv`
  0.13.8 is in `~/harness-evals/bin`). A plugin hook delivered by Sekisho
  fires, Harbor keeps `use`'s setup without a fork but grades a run that
  hit a 402 as 0 (the runner calls it invalid), and Anthropic and OpenAI
  connect from the gateway's network with certificate checks on (401, no
  key). The pilot's ten tasks (`pilot/*.task`) were written and checked
  the same day (section 11): wrong changes, half-fixes and two correct
  solutions each score as they should, and Harbor's oracle scores 10 of
  10 and nop 0 of 10. They may be too easy for strong models, which only
  the pilot can show. The pilot's runner (`pilot_run.py`, section 12) was
  built the same day and tested on the mock: 14 unit tests, 38 of 38
  stop and failure checks (run before the last image fix), and all 26
  runs (`results/mock2` in WSL). It has its own stack, `sekisho-pilot`
  (random secrets, trials reach only a two-port `door`, a rolling
  budget), stopped, with mock data only; `./pilot-stack.sh reset-mock`
  deletes it. Found on the way: Codex's login shell drops `PATH`, so it
  couldn't run `python` (fixed in the base image; the scores hadn't
  shown it), and an answer cut off mid-stream is charged only once the
  gateway has read it to its end. Never run `sync.sh` while a pilot is
  under way. **Stage 1 isn't started, and no real provider has been
  called with a key**. The user put it off on 2026-11-30 ("Not now"), so
  don't bring it up unless they do. It needs the user's models, prices, keys (which
  the user enters at a hidden prompt) and cap; the README has the steps.
  The stack `sekisho-spike` is stopped with its
  data kept, uses e2e's ports, and its keys expire 2026-12-01; images are
  `sekisho-spike*:aa5dd01`. Found: the CLI ignores `CODEX_HOME`,
  `CLAUDE_CONFIG_DIR` and five more (`Vars::from_process` drops them;
  fixed after the spike, see "Tools' homes" below; the spike's images
  are still `aa5dd01`, so its workaround stays); Codex retries a 402 five
  times, though `docs/budgets-and-spend.md` says it stops at once (not
  corrected); the first Codex run fell back to `api.openai.com` with no
  credentials (401, toy prompt only), so trials now run on an internal
  network. In this shell, long heredocs holding backticks or quotes can
  fail to parse: write files with the Write tool. Harbor v0.26.0 (`3cb62739`) was read through `gh api`, not cloned: its
  `configure()` step can run `sekisho use`, but it sets its own
  `CLAUDE_CONFIG_DIR` and `CODEX_HOME` and sends telemetry unless
  `HARBOR_TELEMETRY=0`. The code is in `.private/spikes/harness-evals/`.
  ACH `7c29b8d`, Obot `aa885305a`, APM `99b65171a` and Cupcake `27b94b8`
  fetched that day.
- **Agent harness policies research** (2026-12-03, from UT Austin
  InfraAI's "Agent harnesses need their eBPF", 2026-12-01, and Hacker
  News 50740535): `.private/research/agent-harness-policies.md`. ACH
  `97dabcd` (current) and Obot pulled to `7424fe114` were read; Bifrost
  `framework/v1.12.2` (Obot's pricing) through `gh api`; agentgateway at
  `v1.7.0` and `v1.8.0` (`v1.8.1`, `b22a72a0`, tagged 2026-12-01, not
  read). Found: budgets are post-paid in Sekisho, ACH and Obot alike
  (spend can pass a limit by one request per concurrent stream; one
  uncached full-context Opus 5.5 call is $6.56 at the catalog's
  prices). Admin-priced models miss the catalog's long-context
  (`contextOver`, 132 entries in v1.8.0) and service-tier rates (Opus
  5.5 `fast` is double; agentgateway maps Anthropic's fast mode only
  from v1.8.0): set aside in plan 1c's review as our ruling. Estimates
  for early-ended streams miss them too (`catalog::parse` drops
  `tiers`), which plan 1c didn't list. With `allowPartialMessage`,
  agentgateway's `extAuthz` sends the body size as `-1`. The user
  decided both as recommended ("Yes, both", 2026-12-03): D284 (a budget
  can be a hard cap, opt-in, `extAuthz` holding each request's worst
  case; plan 6 after a spike) and D285 (admin prices follow the
  catalog's long-context and service-tier ratios, with admin
  overrides; reverses plan 1c's review ruling); our calls D286
  (estimates take those rates) and D287 (compactions per session in
  plan 6's reports). In design 9.3, 9.6 and 14, the plans index (plan
  6), `decisions.tsv` (D76 and D77 amended), the README, the comparison
  and the feasibility study; audit 287/287. Committed on `main` as
  `2f71f34` (2026-12-03), together with the `decisions.tsv` review; the
  push is the user's.
- **Hacker News sweep** (2026-12-06, the user's request):
  `.private/research/hacker-news-2026-12.md`, stories from 2026-10-07
  to 2026-12-06 through the Algolia API (curl works here; Python's
  urllib to Algolia and to HN's Firebase API is reset by the network).
  ACH `889ebdc` and Obot `ab950ea6e` (both current), agentgateway
  `v1.8.0` read. Findings: agentgateway v1.8.0 forwards upstream MCP
  servers' `instructions` unchanged (one target) or merged under
  `[server]` headings (several), and its only override replaces the
  preamble, so Sekisho's endpoint passes text like Notion's upsell to
  the model (plan 5 says nothing); Snap's MCP gateway matches D152–D161
  and adds read-only agent defaults, tool-owner approval for
  destructive tools and planned combination checks (plan 5b); people
  want budgets that leave cheaper models usable (Obot scopes budgets to
  models). Four questions for the user in its section 7. The user
  decided the first the same day ("Yes, add it"): D296, remote MCP
  servers' instructions dropped by default, `instructions: keep` per
  catalog entry; our call D297, an `mcpGuardrails` expression transform
  on `initialize` and `server/discover` (agentgateway runs it once on
  the merged answer, read at `v1.8.1`) writes `instructions` itself,
  never forwarding the merged text (a dropped server could fake a
  `[name]` heading), with kept servers' text from D289's connection
  check (migration 0019), passed base64 by `extAuthz` and decoded with
  CEL's `base64.decode`; fallback a remote `ext_mcp` processor. In
  design 9.7, 9.10 and 14, plan 5 (Global Constraints, Review Focus 9,
  Task 2 row 23, Tasks 6, 11, 14, 17, spec coverage), the plans index,
  `decisions.tsv` and the README (audit 297/297). Done after the "What's
  next?" session committed `03737cf`. README and `decisions.tsv`
  committed on `main` as `8078b12` (by path; the push is the user's).
  Questions 2–4 are still open.
  Then (2026-12-06) the Respan comment on stream usage was checked
  (note section 5; Respan cloned at `C:/Users/arind/Projects/respan-gateway`,
  `bba77bb6`, read only): agentgateway asks every Chat Completions stream
  for usage; Groq sends top-level `usage` when asked; Mistral sends it
  unasked. At the user's yes, the mock's `x-mock-usage: none` and
  `hosts.rs`'s `a_stream_without_usage_is_charged_an_estimate` (hosts
  19/19, e2e 27/27) were committed as `a98f84d`, with
  `docs/budgets-and-spend.md`. The image was built offline on the
  previous e2e image, since Docker Desktop's engine couldn't reach Docker
  Hub that day. Then Mistral on Azure Foundry was checked (reports: 422
  `extra_forbidden` on `stream_options` at Foundry's `/openai/v1`;
  unproven here, no Azure account) and the user chose option 1 (D298:
  a per-model setting leaves `stream_options` out; our call D299:
  `send_stream_options: false` for Azure and OpenAI-compatible models
  renders a failing `finalTransformation`, undocumented in agentgateway,
  proven by an e2e test at every bump; built in plan 6). In design 9.3
  and 14, the plans index (plan 6), README, `docs/providers-and-models.md`
  (known limit) and `decisions.tsv`; audit 299/299; committed on `main` as `bc23294` (README, the docs page and `decisions.tsv`, by path; the push is the user's). ACH pulled to
  `9e75cfb`. Draft upstream issue:
  `.private/research/agentgateway-issue-stream-options.md`, for the user
  to approve and post.
  Then Alter (HN 50176908) was checked: its servers' clone at
  `C:/Users/arind/Projects/multi-user-mcp-servers` (`b110204`, read only),
  ACH `9e75cfb`, Obot `ab950ea6e` (its ADR 2026-11-20, agents acting for
  users). The user decided D300 (only admins give Call; Managers give Run
  and Manage); our call D301 (an agent's memory is its own; plan 5b's docs
  tell builders to keep callers apart). Design 9.14 and 14, plan 5b's
  index row, README, `decisions.tsv` (D153, D159 reworded), README and `decisions.tsv` committed as `6cdaca9`; audit
  301/301; note section 7 question 5 decided. Questions 2-4 still open.
  Then (2026-12-07) Coral was checked (HN 50517803; the user's clone at
  `C:/Users/arind/Projects/coral`, `287b3abb`, read only): note section 5,
  and section 7 question 6 for the user (D297's instruction caps near
  4,096 characters; release 3's approvals by a signed-in page, not
  elicitation). The user decided both ("Yes, apply both"): D302 (kept
  instructions at most 4,096 characters in all, amends D297) and D303
  (release 3's approvals on a signed-in Sekisho page, never elicitation),
  in design 9.7, 11 and 14, plan 5 (Task 2 row 23, Task 11), the plans
  index, README and `decisions.tsv`; README and `decisions.tsv` committed as `d1576f0`.
  Then Stroq was checked (HN 50380704; the user's clone at
  `C:/Users/arind/Projects/Stroq`, `11693495`, read only): note section
  5. The user then decided D304: release 2's enforced settings include
  the settings that switch hooks off (design section 11 and 14, README,
  `decisions.tsv`); ACH pulled to `d74fb3c`, Obot `ab950ea6e` current
  (its device enforcement docs read); README and `decisions.tsv` committed as `0d5fcc2`.
  Then the user decided D305: release 3's guardrails start with one-way
  redaction on the model route, then reversible placeholders (Stroq's
  `--cloak` idea) as an opt-in per environment after a spike (design
  section 11 and 14, README, `decisions.tsv`; note question 7); README and `decisions.tsv` committed as `eb03dda`.
- **Tools' homes** (2026-11-30): the CLI now follows the seven variables
  that move a tool's home (`ToolHomes::variable` is the one list), and
  finds `claude` when Windows spells `PATH` as `Path`. The user decided
  D244 (`use` changes nothing when a tool's home moved, and says to run
  `uninstall` first); our call D245 (the lock's `homes`; `uninstall`,
  `status` and `held_elsewhere` use it; `run` refuses; relative folders
  are ignored). Tests: `sekisho-cli/tests/moved_homes.rs` and
  `sekisho-server/tests/cli_environment.rs`, the first to run the binary.
  ACH `19db221` and Obot `aa885305a` read. Audit 245/245. Based on
  `aa5dd01`, committed on `main` as `108e2dd` (14 files, by path;
  workspace 834 passed, Linux 136; the push is the user's). Known gap: Claude Code's plugin
  registrations for a project install stay in the old folder (documented).
- Deferred to plan 8, to raise with the user: the gateway agent speaks plain
  HTTP only (reqwest TLS needs aws-lc-rs with CMake/NASM, or ring plus a
  provider choice); it refuses `https://` server URLs.
  Database tests need Docker Desktop running: each test starts its own
  `postgres:18` container via `sekisho-testkit` (about 10 s per suite).
- **Rust 1.100.0 bump done** (2026-11-27, at the user's yes; no 1.100.x
  point release existed): `rust-toolchain.toml`, `Cargo.toml`
  `rust-version`, the `Dockerfile`, the pins table, `docs/cli.md` and the
  two Linux test pages; rustfmt 1.100 reformats `name_type!` calls in
  `sekisho-core/src/names.rs`. The user then decided D231: Cargo enforces
  the 14-day rule, `.cargo/config.toml` `registry.global-min-publish-age
  = "14 days"` (design 10 and 14, `.claude/CLAUDE.md`, `decisions.tsv`,
  audit 231/231); checked with `cargo update --dry-run`, which held
  `uuid` at 1.29.2 ("available: v1.29.3, published 11 days ago").
  Workspace 761 passed + the known flaky `git_mode_applies_the_repository`
  (3/3 alone), clippy clean, no build warnings; e2e image built offline
  on 1.100.0, e2e 65/65. The vendored crates in an older session's
  scratchpad had lost 346 files (`num-bigint-dig/src/macro.rs` among
  them): run `cargo vendor --locked` again when an offline build fails
  on a missing file. Committed on `main` as `6f8d6dd` (2026-11-27); the
  push is the user's.
- **PostgreSQL 19 bump done** (2026-12-03, the user's choice of
  2026-11-21: 14 days after 19.0's 2026-11-19 release, as for Rust). No
  19.x point release yet (postgresql.org `versions.json`: 19.0 latest,
  18.7 for 18); `postgres:19` is 19.0-2.pgdg13+1, its image built
  2026-11-24. Changed: the pins table in `.claude/CLAUDE.md`;
  `sekisho-testkit` (`lib.rs` image and docs, `leftovers.rs` test);
  `sekisho-auth`'s Dex helper (`tests/common/mod.rs`, also a
  `GenericImage::new("postgres", "19")`); `sekisho-store/tests/catalog.rs`
  doc line; `e2e/docker-compose.yml` (both Postgres services); the
  `Makefile`'s `docker pull`; `docs/running.md`, `docs/testing-on-linux.md`,
  `docs/testing-on-linux-by-hand.md`, `docs/testing-on-wsl.md`; plan 5's
  Tech Stack line. Older plans and the harness-evals spike
  (`.private/spikes/harness-evals/`, its stopped stack holds 18 data) stay
  on 18. Verified: workspace 834 passed (Dex v2.46.1 on 19 included),
  clippy clean; e2e 77/77 twice on a fresh stack (images built offline
  from `cargo vendor`, tools image by `docker buildx --build-context
  sekisho=docker-image://sekisho-e2e:dev`, then `up --no-build`), SIGTERM
  exit 0 in 2 s. The scale test failed after the two runs (+4.9 ms against
  its 2 ms limit); on fresh stacks alone it failed 1 of 5 on 19 and 1 of 5
  on 18, slow statements alike, so it is a flaky limit here, not
  PostgreSQL. `cargo fmt --check` still fails on `leftovers.rs` as at
  HEAD (since `f62b914`). Committed on `main` as `6a6fc0f` (2026-12-06,
  11 files by path, with `.claude/CLAUDE.md`'s status lines held back
  from `2f71f34`); the push is the user's.
- The user's workflow (since 2026-11-10): Claude works and commits directly
  on `main`, with no branches or merge step, still only after the user's yes;
  the user pushes `main` themselves.
- `github.com/arindamchoudhury/mooring` no longer resolves (renamed or
  deleted by the user).


## 2026-12-07: plan 5 Task 4

MCP clients register (`7d16936`): seven pre-registered clients, CIMD, dynamic registration, MCP settings, trusted proxies, `sekisho-outbound`. Rulings in the plan ledger.

## 2026-12-08: agentgateway fork, Node 24 actions

At the user's request, the image workflow's move to actions that run on Node 24 was committed in `../agentgateway-sekisho` as `7c706b39` and pushed by URL to `arindamchoudhury/agentgateway`, branch `sekisho/v1.8.1` (fast-forward from `a4e6d82b`). Earlier it had been held for the next tag; the user changed that. The new pins (setup-buildx v4.4.1, login v4.8.0, build-push v7.4.0, download-artifact v8.0.2) were checked against their tags with `git ls-remote`. No image was built: the workflow runs only on `sekisho-v*` tags, and `sekisho-v1.8.1-1` stays on `a4e6d82b`.

## 2026-12-08: the gateway agent writes each config once (D311)

At the user's request, the gateway agent's second write of the latest config 2 s after a burst (D162, 2026-11-16) was removed: the patched agentgateway (D310, `sekisho-v1.8.1-1`, fix `a9f9f245` = upstream PR 4429) re-arms its file watch before it reloads, so a version written during a reload is loaded next. D311 (decided) reverses D162: design 9.4, 11, risk 9 and section 14; plan 5 (risk 6, Task 1 note, Task 11 note, the scale row); the plans index (plan 8's deferred re-write item resolved); `decisions.tsv`; the agentgateway skill (bump check: keep the fix until a release has it; the watch row); `docs/running.md`; the e2e `wait_route` comment (its 3.5 s settle kept). Verified in WSL2 on an image built offline from `cargo vendor`: agent tests 11/11 (new `writes_each_version_once`, RED first on the old agent), e2e 86/86 and scale 1/1 on a fresh stack, then scale three times on one stack up to about 900 environments (3.5 MB): the last of a 300-change burst live within 1.6 s. Clippy clean, fmt only `leftovers.rs`, audit 311/311. Committed on `main` as `684b520` (7 files, by path); the push is the user's.

## 2026-12-11: plan 5 Task 15b (`sekisho mcp`)

The RFC 8693 exchange at `/oauth/token` (CLI token → one MCP endpoint's, same session, no refresh) and the stdio bridge `sekisho mcp <env> [--tool]`, with docs (cli, mcp, people-and-sign-in, api, gateway, running, docs index). Error codes moved to -32060..-32062 (MCP, its SDKs and agentgateway use -32001..-32003); the sign-in hint says `--device`, not the brief's `--no-browser`. e2e in WSL2: mcp 18/22 then the 4 bridge tests 4/4 after the e2e client announced 2025-11-25 (agentgateway refuses an `initialize` naming 2026-07-28 without the header, bridged or not); delivery's device-flow test 1/1 after it revoked a current token (an expired one is a 200 no-op). Overhead median +2.9 ms per call. Rulings in the plan ledger.

## 2026-12-11: plan 5 Task 16 (delivery and `sekisho connections`)

Every adapter writes the MCP endpoint `sekisho-<env>` in both modes of D280 (`tool`: URL, its client ID, `x-sekisho-tool`; `cli`: `sekisho mcp <env> --tool <tool>`), `--mcp-sign-in auto|tool|cli` with the choice kept in the lock, and `sekisho connections list|connect|disconnect`, with a new route `GET /api/v1/me/environments/{name}/connections`. Our calls D322 (one shared `.mcp.json` entry for Claude Code and Copilot CLI), D323 (the bridge's variables by name per tool; Gemini CLI's redaction allowed list, since 0.68.0 always hides `*KEY*` variables from MCP servers), D324 (`mcp` only with a remote server or agent; `client_ids` by tool name; the old `client_id` still read), D325 (the route; a key's choice never kept). Research `.private/research/mcp-delivery-per-tool.md` (ACH `a9d0384`, Obot `93411b823`). Docs: cli, mcp, api, environments-and-keys, docs index. Rulings in the plan ledger.

## 2026-12-12: Hacker News sweep, and ES384 tokens (D327)

At the user's request, a second Hacker News sweep (stories 2026-12-04 to
2026-12-12, an Opus research agent): `.private/research/hacker-news-2026-12-12.md`.
ACH `a9d0384` (current), Obot fast-forwarded to `d8f648939`, agentgateway
`v1.8.1` read at its tag. Findings: doubt over 256-bit elliptic curves
(Sekisho signs with Ed25519), GitLab's hidden text for agents, Gemini 4's
cache prices from 2027-01-12, late cloud budget alerts, hosts swapping
models. The user decided question 1 ("Yes, plan it"): D327, session,
MCP-endpoint and caller tokens move to ES384 as plan 5b's first task, by a
key rotation; our calls: one algorithm, not a setting, each key recording
its algorithm, `p384` (already in `Cargo.lock`). In design 9.1, 9.8 and 14,
the plans index and `decisions.tsv`. Public docs change with plan 5b.
Open: the TLS hybrid key exchange and D178's `ring`, and the note's
questions 2-4.

## 2026-12-12: Gemini 4 cache ratios in plan 6 (D328)

The user answered the sweep's question 3 ("Fix the Gemini cache ratios in
plan 6"): D328, an admin price for a Gemini 4 model fills in cache reads
at 0.05 and writes at 1.25 times input (Google's rates from 2027-01-12;
0.25 overcharged reads five times). Our calls: IDs starting with
`gemini-4`, older Gemini models keep 0.25 and 1, opted-out projects set
the write price by hand, plan 6 checks how Gemini reports cache writes
(agentgateway v1.8.1 reads none) and the catalog's Carbon price. In
design 9.3 and 14, plan 6's index row and `decisions.tsv`.

## 2026-12-12: release 3 checks MCP tool results (D329)

The user answered the sweep's question 2 ("add a check on MCP tool results
for hidden or agent-addressed text"): D329, release 3's guardrails check
remote MCP servers' tool results, resources and prompts. Our calls: hidden
content (hidden HTML, D168's hidden characters) removed and logged by
default; text addressed to agents (an extendable pattern list, a
third-party detector optional) logged by default; either settable per
environment to log, remove or block; findings recorded without the text;
the rewrite mechanism settled in release 3's spike. In design 13 and 14,
the README's release 3 row and `decisions.tsv`.

## 2026-12-12: release 2 enforced settings cover traffic around the gateway (D330)

The user answered the sweep's question 4 ("cover what tools send around
the gateway"): D330, in design 13's enforced settings beside D304. Our
calls: subscription and other-organization sign-ins, account connectors
and synced skills and plugins off by default; the tool's telemetry, error
and feedback reports to its vendor off by default, its OpenTelemetry
export pointable at Sekisho's OTLP receiver (as ACH `a9d0384` relays
metrics); each allowable per environment; auto-update left to the tool;
the network as the documented backstop. Obot (`d8f648939`) turns
claude.ai connectors off and pins the sign-in organization, but carries
subscription traffic through its gateway. In design 13 and 14, the
README's release 2 row and `decisions.tsv`. Left from the sweep: the
TLS hybrid key exchange and D178's `ring`.

## 2026-12-12: the hybrid key exchange first for providers (D331)

The user answered the sweep's TLS question ("Put the TLS hybrid key
exchange first for providers"): D331, in design 10. agentgateway v1.8.1
offers X25519MLKEM768 last (`DEFAULT_KEY_EXCHANGE_GROUPS`) and sends a
key share for its first group only; it keeps a backend's
`keyExchangeGroups` order (`provider_with_options`). Our calls: every
provider backend rendered with `X25519_MLKEM768`, `X25519`, `P-256`,
`P-384`, built-in providers included; remote MCP servers and A2A agents
too; an e2e test on a TLS mock provider; not a setting. Plan 5b's first
task, with D327. Obot (`d8f648939`, Go 1.27.5) gets the hybrid first
from Go's default; ACH (`a9d0384`) leaves it to LiteLLM. Sekisho's own
fetches keep `ring` (D178 not revisited). All the sweep's questions are
now answered.

## 2026-12-12: D331 through the fork

Asked whether D331 was necessary: not urgent (no break is known; it only
guards against someone recording gateway-to-provider traffic), and
rendering `keyExchangeGroups` on every backend grew the config. The user
chose the fork. Upstream agentgateway `main` merged #4670 (`bb98295b`,
2026-12-02, "prefer X25519MLKEM768 key exchange by default", not in a
release; rustls also sends an X25519 share, so no extra round trip); it
merges cleanly onto `sekisho/v1.8.1`. Plan 5b's first task cherry-picks
it, tags `sekisho-v1.8.1-2` and pins it by digest; the e2e test stays.
Clone fetched: agentgateway `origin/main` `4689b2f9`. No upstream issue
needed.

## 2026-12-21: plan 6 written, plan 5b closed out, plan 6 Task 1

- Plan 5b Tasks 9 (`ccbcb80`) and 10 (`6fbce74`) committed; plan 5b is complete. The standards comparison of agents
  (`.private/research/agents-standards-comparison.md`) found 0 High, 5 Medium, 12 Low gaps; M3 (refusals not
  recorded) and M4 (sessions slide forever) were folded into plan 6 (`c6b8aad`).
- Standing rule (user, 2026-12-21): planning always includes reading both ACH and Obot (inspiration, not a
  template) and a separate Opus research pass on current industry standards.
- Plan 6 written (17 tasks, D349–D369, audit 369/369) and plan 6b scoped (D367); planning artifacts `ae83ab6`.
  The user decided: traces in TimescaleDB (D349), PostgreSQL pin moves to 18 because TimescaleDB 2.32.3 supports
  16–18 only (D350), three retention classes (D351), conformant FOCUS 1.5 (D352), absolute 7-day sessions (D353).
- Execution: subagent-driven. Task 1 (PostgreSQL 18, `store_with_timescaledb` on
  `timescale/timescaledb:2.32.2-pg18-oss` by digest) committed as `c05ccfc`; Opus review clean; WSL2 workspace
  1641 passed, e2e people 13/13 and scale 1/1. Task 2 (spike) dispatched, then stopped by the user before it
  produced anything; restart it from `task-2-brief.md`.
- Plan 6 Task 2 (spike) built 2026-12-21: `backendAuth` reaches the trace channel; the request ID is set only where an ext_proc guard runs (model route today; MCP public hop and A2A call need it, the MCP inner hop and A2A card never have one); the forged `x-sekisho-peer` is overwritten for the hook only (Task 4 removes it on the model, MCP public and A2A call routes). Opus review 0 Critical, 1 Important (test races) fixed. Corrections filed under Tasks 4, 6, 7, 16 of the plan. Commit pending the user's yes.
- Plan 6 Task 3 (audit store and writer, migration 0026, D357–D359) built 2026-12-22: append-only partitioned `audit_events` and `tool_calls` (row and TRUNCATE triggers, no foreign keys), a bounded writer with client-side ids and collapsed refusals, `ensure_partitions` / `ensure_partition_for`, start-up wiring and an `audit.started` record. Two Opus reviews (0 Critical; 3 Important and 12 minors fixed in two fix rounds). WSL2: workspace 1666 passed, e2e people 13/13. The C: drive filled up during the fix round (Docker, WSL2 and a 100 GB Windows `target/debug`): freed by deleting Windows `target/debug` and two old task logs and pruning Docker's build cache and dangling images (131 GB free afterwards). Commit pending the user's yes.
- Plan 6 Task 4 (what `extAuthz` sees: coding tool, User-Agent, client address; D227–D229, D277) built 2026-12-22,
  the first task on Sonnet 5.6 with Opus 5.6 reviews (the user moved the models). Review: 2 Important (only the
  first `X-Forwarded-For` line reached the hook; Codex's current User-Agents unread), fixed in one round;
  re-review clean. WSL2: workspace 1682 passed, e2e hosts 21, mcp 30, a2a 18. Found, pre-existing: agentgateway's
  access log records `?key=sek_...` (now a step of Task 5). Committed as `3a9d2d4`.
- Plan 6 Task 5 (every refusal recorded; D354, D359) built 2026-12-22 by a Sonnet 5.6 agent, with the access-log
  `?key=` leak fixed. Opus 5.6 review: 3 Important (a collapsed row could name the wrong person; docs claimed every
  refusal was recorded; `tool_not_granted` and `server_quarantined` never recorded), fixed or ruled in one round;
  re-review clean. D359 amended (our call): the actor joins the collapse key; audit 369/369. `tool_not_granted`
  moved to Task 7, sign-in and consent page refusals to Task 8; `server_quarantined` stays unrecorded. WSL2: fmt
  and clippy clean, store, hooks, auth, server, gateway and mcp 1102 passed, e2e audit 2/2. Committed as `da1b7d8`.
- Plan 6 Task 5 gaps closed 2026-12-23: `server_quarantined` recorded (the hooks' cache carries held names that no allow
  decision reads), IPv6 counted by /64 in the collapse key (D359 amended), a row test for every recorded reason, and
  random-failure markers removed from audit row tests. Opus 5.6 review: no Critical or Important. WSL2: workspace 1733
  passed, e2e audit, mcp 30, a2a 18.
- Plan 6 Task 5, second round 2026-12-23: the quarantined agent tool and the idle stream are recorded, an answered
  call is no longer recorded as refused, and the snapshot query measured 38-43 ms at 3,000 environments. Opus 5.6
  review: 1 Important (docs), fixed; re-review clean. Found by reading, from plan 5, untested: a 2026-07-28
  `subscriptions/listen` stream is not cut by a quarantine.
  Both rounds committed as `9cb9e28` (2026-12-23).
- Plan 6 Task 5 follow-up 2026-12-23: MCP listen streams of the newer protocol (2026-07-28 `subscriptions/listen`) are
  now cut on quarantine, like every running request that went to all the environment's servers. The guard also reads
  the server from the other requests agentgateway sends to one server (`tasks/update`, `skills/get`,
  `resources/directory/read`, `completion/complete`, `ui://` and `skill://` URIs) and from a request with an HTTP
  trailer. A successful answer from a server quarantined before the gateway took the change becomes 403
  `server_removed` and is recorded, unless the quarantine was lifted meanwhile.
- Plan 6 Task 6 (one `model_calls` row per request, charged once; D364, migration 0027) built 2026-12-24 by an Opus 5.6
  agent at high effort (the user's choice for this task). Opus 5.6 review: 1 Important (with several replicas an
  incomplete report took the request ID and the full charge was refused), fixed in one round with a bound on
  concurrent charges, a warning per unpriced model and the month boundary test; re-review clean. New: D371 (our
  call); audit 371/371. WSL2: workspace 1830 passed, e2e spend 2/2. Tasks 12 and 13 got a "Left by Task 6" note.
  Second round the same day, at the user's request (undercharging with several replicas; hosts that send usage in
  every chunk): the replica that relays an answer charges it, another keeps an incomplete report until that one is
  gone (table `replicas`, in 0027), and D371 was rewritten. Opus 5.6 review: 1 Important (a translated answer without
  usage was free, older than the task), fixed; two fix rounds, both re-reviews approved. WSL2: workspace 1852 passed
  before the last small fix; on the final code e2e spend 4/4, hosts 22/22, mcp 33/33, a2a 19/19, e2e 28/28 (the
  builder's run). Deferred minors are in the ledger. Committed as `d4af1c7`.
- Plan 6 Task 7, before it starts (2026-12-25): the owner chose where an A2A call's request ID is made: `admit`, not
  the stream guard (D372). Read for it: ACH `16928ae` (its outermost layer makes the ID and ignores the client's) and
  Obot `145ca3fe1` (its MCP log uses the client's JSON-RPC ID). No code yet.
- The same day the owner decided how MCP tool calls are identified and recorded (D373), after three throwaway tests in
  WSL2 on the pinned gateway. The trace ID can't link a tool call to its agent calls: with tracing off and none sent by
  the client there is none (`spike-plan-6.md` corrected). `x-sekisho-request` can: 37 of 37 calls with the real own
  server, then several agent requests per call, cancels and a client that left. No code kept; Task 7 builds it.
- Plan 6 Task 7 (MCP and agent call records, 2026-12-25): built test-first by an Opus 5.6 agent, reviewed by another
  (0 Critical, 2 Important: agentgateway's own errors were recorded as the server's). Two fix rounds, then approved; how
  failed calls are recorded is D374. Migration 0028; audit 374/374. WSL2: seven crates 1344 passed before the fixes;
  after them hooks, testkit and mcp 600 passed, e2e a2a 21/21, and the builder's e2e mcp 38/38 and audit 3/3. The
  scale test wasn't run. Three deferred minors are in the ledger. Committed as `3a7a710`.

- **2026-12-25, plan 6 Task 8 revised before building:** a review of its
  text against the code found wrong session and disconnection reasons, idle
  sessions purged unrecorded, `migrate` pruning before the partitions
  exist, and failures with no transaction to join. Task 8 rewritten; Tasks
  9, 11 and 13 matched; D375 (the owner's) and D376 recorded; migrations
  renumbered (0030 records by target, 0031 webhooks, 0032 traces). No code
  changed.

- **2026-12-25, Dex doesn't report refused sign-ins:** checked live on
  v2.46.1: a wrong password, an unknown email, an identity provider's
  `access_denied` and a missing required group all end on Dex's own page. Task 8's text says so, and
  its docs will point to Dex's log.

- **2026-12-25, plan 6 Task 8 built (account and sign-in events):** by an
  Opus 5.6 agent, reviewed by another: 0 Critical, 2 Important (anyone
  could add permanent rows by denying device codes, so D376 is amended;
  a wrong meaning of `no_environment` in the docs), fixed with 7 of 9
  minors; re-review approved. WSL2: workspace 1937 passed, e2e people
  14/14 and audit 3/3 on the final code, mcp 38/38 before the fixes. Four
  minors deferred, in the ledger. Committed as `5351b6b`.

- **2026-12-25, plan 6 Task 9 revised before building:** a review of its
  text against `00aa67e` found 7 important and 6 smaller gaps: view types
  the store can't use, events nothing writes and changes with no event,
  ways to become an admin outside the API, changes with no single
  transaction (Dex's connectors, two-call handlers), and no word on whom a
  key's or group's record is about. Task 9 rewritten; Task 10 gains MCP
  client, agent credential and Git mode events and an environment's ended
  keys; Task 13 gains a `key` filter. The owner decided that people see
  admin changes to their keys and groups (D377); D378 is how admin changes
  are recorded. No code changed.

- **2026-12-25, plan 6 Task 9 built (admin changes, part 1):** by an Opus
  5.6 agent, reviewed by another: 0 Critical, 2 Important (a connector
  could change with no record when the caller hung up or Dex didn't answer;
  long group lists could hide the group that made someone an admin), fixed
  with 7 of 8 minors; re-review approved, D378 amended. WSL2 on the final
  code: fmt and clippy clean, workspace 1981 passed and 1 failed (an older
  race in an MCP test helper, fixed; sekisho-mcp then passed whole), e2e
  people 14/14, audit 4/4, a2a 21/21. Waiting on the owner: a connector Dex
  deleted without answering leaves people's sessions and keys working
  (older than this task, in the ledger). Committed as `d406382`.

- **2026-12-26, the connector gap closed (before plan 6 Task 10, the
  owner's word):** deleting a connector that Dex no longer has now ends its
  people's access (204), and answers 404 only when nobody is left; before,
  a retry after a lost answer or a failed database answered 404 and left
  sessions and keys working. The record commits with the change and holds
  `already_gone`, `people` and `sessions` (design 9.1, 9.11; D378). Built by
  the orchestrator, reviewed by an Opus agent: approved, minors fixed. WSL2:
  workspace 1984 passed, e2e people 14/14, audit 4/4. Committed as `1581a60`.

- **2026-12-26, nothing goes upstream to agentgateway (the user):** the
  project doesn't take AI-written issues or PRs, so the `stream_options`
  draft (D298) is not posted and is no longer an open item.

- **2026-12-26, small open items worked through:** the flaky tests fixed
  (a forged token that always differs, `git_mode_applies_the_repository`
  waits for the stored report, the gateway agent's and two Dex tests allow
  for a slow machine). WSL2: `authz` 41, `git_mode` 11, `agent` 11 and `dex`
  12 passed three times side by side, and the Git mode test six times
  alone. The Codex 402 docs note was already right since `3be0e50`;
  unpriced models are plan 6b's; connector deletions stay unretried.

- **2026-12-26, plan 6 Task 10 revised before building:** a review of its
  text against `67b5c15` found 5 important gaps: applying a source and
  changing an entry's owner had no event, two model events had no writer, an
  environment's earlier state was read without its lock (and its access
  groups could be cut from the record), and Git mode was turned on in two
  transactions. Task 10 rewritten, Task 11 matched, D378 extended (our
  call). No code changed.

- **2026-12-26, reviews use a judge (the user's rule):** every review is
  three independent Opus reviewers and a judge who tries to disprove their
  findings, from plan 6's Task 10 on. Written into plan 6's header, the
  `writing-sekisho-plans` skill and `CLAUDE.local.md`.

- **2026-12-26, plan 6 Task 10's text judged:** the first review under the
  judge rule. 23 findings became 13 upheld points (2 Important), all applied
  to the text, D378 extended (our call). No code changed.

- **2026-12-26, plan 6 Task 10 built (admin changes, part 2; the
  quarantine history, D177):** by an Opus 5.6 agent, reviewed by three
  others and a judge: 0 Critical, 1 Important (Git mode without a token no
  longer applied its commit again after the same settings were sent) and 9
  Minor upheld, 13 rejected; all ten fixed in one round, approved. WSL2 on
  the final code: fmt and clippy clean, workspace 2033 passed; e2e catalogs
  8/8, audit 5/5, a2a 21/21; mcp 38/38 on the code before the fixes, which
  don't touch it. Committed as `9e21adf`. The README and
  `.claude/CLAUDE.md` were out of date and are corrected; the design has
  the details settled while building (D378).
- **Plan 6, Task 11's text reviewed before building (2026-12-26):** three
  Opus reviewers and a judge; 36 raw findings, 4 Important and 13 Minor
  upheld, 11 rejected in whole or in part. Applied to the plan, the design
  (9.1, section 14) and D366: Dex's `absoluteLifetime` stays unset (720 h
  would have made people's keys invalid and deleted their connected
  accounts 30 days after their last sign-in); a task of its own ends
  sessions every minute, so streams stop within about a minute, not an
  hour; `expires_in` is capped with `exp`; one end instead of two. The
  owner chose one limit (D353): an unused session ends no sooner than one
  in use. No code changed.
- **Plan 6, Task 11 built (2026-12-26, `6bd650f`):** sessions end 7 days
  after sign-in by default (M4, D353, D366). An Opus 5.6 agent built it;
  three reviewers and a judge: 0 Critical, 0 Important, 7 Minor, fixed in
  one round and approved. WSL2 on the final code: fmt and clippy clean,
  workspace 2052 passed; e2e people 15/15, audit 5/5, mcp 38/38, a2a 21/21.
- **The fork's MCP race (2026-12-26, fork commit `3d250d1b`):** e2e `mcp`
  failed once because agentgateway read a target's path from one config and
  its host and token exchange from a newer one. A server added at that
  moment could even take another's place. Upstream v1.8.1 and `main` at
  `86fef7a4` have it too. Fixed in the fork, reviewed by three and a judge
  (2 Important, 4 Minor, fixed), 2651 library and 424 other tests passed.
  Not pushed, tagged or pinned yet. Both agentgateway folders now have the
  fork as `origin` and agentgateway's repository as `upstream` (the user).
- **Tests (the user, 2026-12-26):** quick checks on Windows, the full run in
  WSL2 before a commit.
- **Plan 6, Task 12's text reviewed before building (2026-12-26):** three
  Opus reviewers and a judge: 0 Critical, 11 Important and 6 Minor upheld,
  14 rejected. Rewritten: three settings instead of one document, so saving
  a log level can't lift a legal hold; each old month is dropped in one
  transaction with its record; a hold stops a run in progress; a rule for
  `model_call_ids`, so a repeat is never charged again; the log level is one
  of four words and leaves libraries at `info`, since `rmcp`'s `debug` lines
  hold prompts and answers; no extra month of margin. All our calls, within
  D351 and D354. No code changed.
- **Plan 6, Task 12 built (2026-12-26, `9dbb650`):** retention in three
  classes, a legal hold and the log level as a setting (D351, D354, D360).
  An Opus 5.6 agent built it; three reviewers and a judge: 0 Critical, 1
  Important, 9 Minor, fixed in one round and approved. WSL2 on the final
  code: fmt and clippy clean, workspace 2074 passed; e2e hosts 22/22, audit
  5/5, on the pinned gateway.
- **Plan 6, Task 13's text reviewed before building (2026-12-26):** three
  Opus reviewers and a judge: 0 Critical, 14 Important and 13 Minor points.
  D359 and D361 amended, D381 new: a pull waits for open writers of the
  audit instead of trusting 5 s; the 2-hour search limit is gone; exports
  read in short pages and never end cleanly when cut; the CLI only exports.
  Two choices the user may still change: a SIEM signs in with an admin's
  session, and people aren't told that an admin read their records.
- **Plan 6, Task 13 built (2026-12-27, `f4abd01`):** reading, paging and
  exporting audit (D360, D361, D381). An Opus 5.6 agent built it; three
  reviewers and a judge: 0 Critical, 3 Important, 23 Minor, fixed in one
  round and approved. WSL2 on the final code: fmt and clippy (every feature)
  clean, workspace 2123 passed; e2e audit 6/6, people 15/15, spend 4/4, on
  the pinned gateway.
- **Plan 6, Task 13b written (2026-12-27):** the owner settled how a SIEM
  signs in: an auditor role (D382) and audit keys, which expire and only read
  the audit (D383), replacing D360's "no auditor role in release 1". The
  design was approved as written
  (`.private/superpowers/specs/2026-12-27-auditor-role-and-audit-keys-design.md`);
  the plan names a key's end `expires_at`, as every other key route does.
  Migration 0031 is Task 13b's, so webhooks move to 0032 and trace spans to
  0033. Its text was then reviewed by three reviewers and a judge (1 Important,
  12 Minor, applied). Nothing is built.
- **Plan 6, Task 13b built (2026-12-27, `ba89829`):** by an Opus 5.6 agent, reviewed by
  three reviewers and a judge (3 Minor, fixed; approved). WSL2 on the final code: fmt and clippy (every feature) clean, workspace 2153 passed; e2e audit 8/8, people 15/15, on gateway 1.8.1-3.
  A first workspace run had two failures from a stale test binary: the
  checkout was copied to WSL2 mid-fix and Cargo went by file times. On
  Windows, `PoolTimedOut` appears under load, on the old code too.
- **GitHub Actions (2026-12-27):** the owner asked for the checks to run
  there and for WSL2 runs to stop, since they take too long (D386). A push
  runs lint, the workspace and `make unix`; the e2e suites run when the
  workflow is started and names them. The same day the owner added the
  builds: binaries and images, on each push. First runs, on `ca354c6`, all
  passed: lint 4 min; workspace 2153 passed in 48 min; `make unix` 4 min;
  e2e audit and people 23 passed in 9 min, after 26 min of image builds.
  Both machines ended with under 1 GB of disk free, so unused toolkits are
  now removed first. How to make it faster is being researched.
- **Antigravity and Kiro researched (2026-12-27):** two Opus passes, their
  main claims checked again at the source
  (`.private/research/antigravity-and-kiro.md`). The owner put both in
  release 2 (D384); how is our call (D385). Antigravity's CLI can send its
  models through Sekisho, Kiro can't. Nothing was tried on a real install.
- **Gateway pin moved to `1.8.1-3` (2026-12-27):** the user pushed the tag
  (fork `3d250d1b`: an MCP target read whole from one config); image index
  `sha256:2ab3e49a86e115058f598e7131a865bdc0cf82e5c01ed6a309fd08dd56dc8774`,
  config schema unchanged. Every e2e suite ran once in WSL2 on the code of
  `f4abd01`: 174 passed in the suites before `tool_mcp` (mcp 38/38), scale
  1/1, `tool_mcp` 97 of 99. The two failures,
  `kilo_cli::connects_a_server_mid_session` and
  `qwen_code::records_the_issuer_check`, came while another session's tests
  loaded the machine. Repeated under load (10-32): 4 of 5 and 2 of 5 passed.
  On a quiet machine: 3 of 3 and 5 of 5 on `1.8.1-3`, Qwen Code 5 of 5 on
  `1.8.1-2`. Kilo's first failure was a hook that passed the gateway's 2 s
  limit while database queries took 1-2.4 s; the Qwen Code test types into
  the tool on fixed delays, so a slow start misses them.
- **Going public again (the owner, 2026-12-27):** Actions minutes of a private
  repository cost money (92 a push, about 187 that day), and are free for a
  public one, on machines with 4 CPUs. The owner doesn't mind the notes being
  public as long as no token is (D326 amended), and made it public that day. Scanned before it: every Git
  object, pull request 1, the changed files and the three runs' logs, for 18
  token formats, for random-looking values beside a secret's name, and for this
  machine's real GitHub tokens. Found: AWS's example key, made-up
  test values, and two environment keys that `tests/authz.rs` had generated.
- **Faster test runs (2026-12-27, D387):** one PostgreSQL per run, a database
  per test. `DROP DATABASE` waits for every session on the server, also one
  still signing in: a test that waited for its drop held up its own half-open
  connection until PostgreSQL's 60 s limit, so a test waits one second at most
  and the server finishes alone.
- **Cache of the outside crates on GitHub (2026-12-27, D387):** for lint, build
  and test, at the owner's word. Tried here with `cargo check`: after
  `cargo clean --workspace` only our 14 crates were built, 29 s for 98 s.
- **Fewer jobs, and a cache for the images (2026-12-27, D386, D387):** run
  `52143868148` (`3808a06`, public, 4 CPUs) took 15 min: test 902 s, images
  914 s, build 864 s, lint 147 s; the private one before it 45 min. The
  `build` job is dropped at the owner's word, and the image builds get a
  cache of the outside crates. Tried on a small project only: the second
  machine built just our 2 crates, 0.7 s for 9.3 s. That trial also showed
  that `cargo clean --workspace` without `--release` leaves release builds
  alone, and the second machine then ran the first one's old code. The
  dropped `build` job's cache had that flaw (never restored); now the
  cleaning names the profile and a job fails if anything of ours is left.
- **No disk clean-up on GitHub (2026-12-27, the owner):** the workflow's jobs no
  longer delete unused toolkits first (102-131 s a job). Public machines have
  145 GB and ended with 97-99 GB free after the clean-up; not yet run without
  it, nor any end-to-end suite on those machines.
- **End-to-end jobs reuse the push's image (2026-12-27, D387, the owner):**
  run `52148291268` filled the outside crates' caches: 12.5 min, 2,155 tests,
  75-76 GB free without the clean-up. `sekisho-e2e:dev` (280 MB saved) took
  2 m 56 s to compile there, the tools image about 70 s, so only the first is
  kept. Not yet run on GitHub.
- **What the caches save (2026-12-27):** the same run again (attempt 2), all
  three loaded: lint 56 s for 1 m 43 s, images 7 m 13 s for 11 m 49 s (22
  crates compiled, all ours), test 12 m 31 s for 12 m 29 s. Compiling isn't
  what makes `test` slow: on Windows its 162 test programs ran one after
  another for 537 s, after 2 m 01 s of building.
- **First end-to-end run on the public machines (2026-12-27):** run
  `52153185121` (`f81bc08`), `audit people`, 23 of 23 passed in 9 m 59 s. The
  push's image was loaded, not compiled (1 m 38 s with the tools image), the
  suites took 7 m 47 s including compiling the test programs, 77 GB stayed
  free. Claude started it with `gh workflow run`, so the token's Actions
  permission works.
- **Plan 6 Task 14's text reviewed (2026-12-28):** three Opus reviewers and a
  judge against `fa87375`: 0 Critical, 13 Important, 18 Minor upheld. The
  task's text is replaced, and Tasks 15 and 17, design 9.6, the security
  section and section 14, D362 and D363 match. New: a queue apart from the
  attempt log, a lease on the endpoint, a `teams` format, a class for each
  address range, and budget alerts recorded and shown (Task 15). Nothing is
  built or committed.
- **Plan 6 Task 14 built (2026-12-28):** Part A, the address ranges
  (`1b2a8e9`), and Part B, the webhooks (`291a1c0`), each by Opus agents,
  reviewed by three and a judge. Part B: 1 Important (the advice for a leaked
  secret), 11 Minor, all fixed; core, store, testkit and server 1001 passed on
  Windows. Not run: the workspace and e2e `alerts` on GitHub, a delivery over
  HTTPS, any real chat tool. Left: Step 8 after the push, and follow-up F1
  (a failed DNS lookup removes an MCP server's tools for up to a day).
- **Workspace tests with cargo-nextest (2026-12-28, D388):** the owner asked
  how to make WSL2's tests faster and allowed runs there to measure it.
  nextest 0.9.152 and `cargo test` on `e9ca92e`, one build, a quiet machine
  (the Task 14 session paused): 187 s and 356 s, 2,156 passed both ways. On a
  busy machine nextest took 200, 226 and 359 s, with 1, 1 and 12 failures
  (the 12 while 16 compilers ran on Windows), and `cargo test` 440 s, with 1.
  Under nextest the leftover test lost its container to another test process,
  so it now has a label of its own: beside a competing remover the old test
  failed 25 of 25, the new one passed 25 of 25. Reviewed by three reviewers
  and a judge (8 Minor upheld, fixed; approved after fixes). The final code:
  160 s with nextest, 341 s with `NEXTEST=no` (before the next fix), 2,157
  passed each; `make unix` passed. An older flaky test turned up:
  `a_call_to_no_server_names_none` looked for "zq" in a record whose random
  key ID can hold it (9 of 592 runs failed); it now looks for whole names (600
  of 600), a fix made after the review. A cold build took 194 s. Of the
  end-to-end suites, `tool_mcp` takes 69-84 minutes, the others about 30
  together. Copying the test database is little of it: 126 ms a copy and
  drop, 32 ms each with 16 at once; keeping the server in memory saves about
  a tenth of one alone and a fifth with 16 at once.
- **Plan 6 Task 14 done (2026-12-28):** pushed as `272bdf4` with the nextest
  branch merged (D388). The push's run passed; e2e `alerts` 2 of 2 on its first
  run, 8 m 22 s in all.
- **`tool_mcp` split over GitHub's machines (2026-12-28, D389):** the owner
  asked to run its coding tools two at a time. On one stack they would disturb
  each other (one Sekisho session per keyring, one file of opened addresses,
  port 19876 for both OpenCode and Kilo CLI, the mock's `revokeAll` and
  `looseClients`), so the owner chose separate GitHub machines, each with its
  own stack; the four parts are our call. They hold each of the 99 tests once (checked with `--list`).
  On GitHub (run 52321906769, `04ffaac`) all 99 passed in 20 min 42 s; the
  tests alone took 15.2 min for Codex, 12.7 for Pi, Copilot CLI and Qwen
  Code, 10.5 for OpenCode and Kilo CLI and 8.9 for Claude Code and Gemini
  CLI, so one machine would need about 47 min plus 5 to prepare.
  Qwen Code's sign-in typed on fixed
  delays; now each key waits for the text it answers (`QWEN_SIGN_IN`). In its
  recorded session "Type your message" came after 6.6 s and sign-in ended at
  31.5 s, and the session stayed open for more than 30 s after. Local stack on
  Windows: the sign-in test took 103 s, now 23-27 s. With `tools-desk` held to
  half a CPU the old issuer check failed 2 of 2 and the new passed 3 of 3, but
  two of those took 135 s, probably a missed Ctrl+C, which is now repeated.
  After that all three Qwen sign-in tests passed, at full speed (25-29 s, one
  run each) and with half a CPU (45-72 s, 4 runs of 4). Three Opus reviewers
  and a judge then found nothing Critical or Important; the Minor findings
  that held are fixed. Copilot CLI's sign-in still waits a fixed 25 s.
- **Lost writes fixed: sqlx 0.9.1 (2026-12-29):** with sqlx 0.9.0, a caller
  dropped while it started a transaction (one await in `begin`) put its
  connection back in the pool inside the open transaction. Later single
  writes on it reported success and were committed only if some later
  transaction there committed; otherwise they were lost, and their row locks
  held others up until PostgreSQL ended the session after a minute idle.
  `Tools::run` drops its work when a long agent call becomes a task; any of
  the store's 118 `begin`s was exposed. Found reviewing the shorter
  `tasks.rs` test, which failed 26 of 80 with 40 at once ("There is no such
  conversation"). sqlx 0.9.1 (2026-11-18) has the fix (sqlx#4394): 0 of 80,
  and `pool.rs` has a test that fails on 0.9.0. No install is known to have
  lost a write, but it was silent. 0.9.1 also made `PgListener` reconnect
  without a pause after most errors (4,781 tries in 2.5 s against a proxy
  that closes), so the change listener now reconnects itself, a second
  apart, with a test. On Windows with other suites running, two
  `sekisho-hooks` tests timed out once and pass alone (5 of 5):
  `an_answer_with_more_ids_than_any_has_is_not_passed_on` (a 3 s limit, 2.8 s
  alone) and `a_complete_report_at_the_other_replica_is_the_only_charge`.
- **cargo-nextest on GitHub and three shorter waits (2026-12-28, D388):** the
  owner asked for both on one branch. With `cargo test` the push's `make test`
  took 575 s on GitHub (run 52321907906): 103 s compiling and 457 s running 152
  test programs one after another. The workflow now installs nextest 0.9.152,
  its release file checked by SHA-256. It saves almost nothing there (run
  52494178260, 2026-12-29): the tests ran in 441 s, 16 s less, with the three
  shorter waits in that. nextest runs four at a time on four CPUs, and all four
  were busy throughout (1,725 s of tests), as `cargo test`'s own threads must have
  been. `make test` took 677 s in all, since the newer sqlx was compiled anew
  (219 s). Three `sekisho-mcp` tests waited
  long: two sat out a real 10 s limit, the third slept 700 ms for each of nine
  cases in both protocol versions. `McpState` now holds the refresh and check limits (10 s each, as
  before), which two tests shorten; the third waits once for its nine cases,
  not nine times, for both protocol versions side by side. On Windows: 11.1,
  11.9 and 21.0 s, now 2.1, 3.1 and 6.3 s.
- **Weekly dependency check, and four security updates (2026-12-29, D390):** the
  first look with OSV's data found 15 of 502 locked crates with notices.
  Updated: serde_json 1.0.154 to 1.0.157 (RUSTSEC-2026-0650: with `raw_value`
  on, as the server has it, JSON in strings nested through the key
  `$serde_json::private::RawValue` overflows the stack and ends the process;
  reproduced on a 2 MiB stack with 4 KB in a debug build and between 27 and
  52 KB in a release build; nobody has to sign in, since `/oauth/revoke` and
  every bearer token's header are parsed before the signature is checked;
  `session_token.rs` has a test), url 2.5.9, rustix 1.1.6, pulldown-cmark
  0.13.6. serde, serde_core and serde_derive 1.0.229 and pin-project-lite
  0.2.17 had been withdrawn: now 1.0.230 and 0.2.19. Excepted in
  `deny.toml`: zbus, and rsa, crypto-bigint and curve25519-dalek until the
  upgrade to jsonwebtoken 12, p384 0.14 and ed25519-dalek 3. The rest are crates
  without a maintainer that others bring, and SQLite, which isn't built.
- **A request that can be read two ways is refused (2026-12-29, D391):** the
  review of the serde_json update found that 1.0.157's `RawValue` refuses an
  object that starts with the reserved key, which the MCP guard took as nothing
  to do. A reader of our own came first; its review showed that the gateway
  doesn't take the key as any other but reads the text under it, and takes
  arrays for objects, so `url` could be declared past D291 before this too (only
  its first layer: answers that ask for a URL are still replaced). Now the guard
  refuses such a request. The judge found that the first version looked only at
  an object's first key: behind `_meta` it passed, and beside `url` it made the
  guard panic. The key is now refused anywhere. **Open:** the gateway fork
  (`3d250d1b`) has serde_json 1.0.154 with `raw_value`. In a stand-in with the
  same parser, not the gateway itself, nested text under that key ended a
  release build at 28 KB (2 MiB stack). The guard refuses it on MCP routes, if
  the gateway doesn't read the body before; model and agent routes have no such
  check. The fork needs 1.0.157 and a new image.
- **Merged into `main` (2026-12-29, D388, D390, D391):** `weekly-dependency-check`,
  which holds `nextest-on-github`. On GitHub the first dependency check passed
  in 16 s (run 52506010975) and CI passed (run 52506010658: 2224 tests, none
  failed). The e2e suites haven't run on this code yet.
- **Gateway image `1.8.1-4` (2026-12-29, D392):** two commits on the fork's
  `sekisho/v1.8.1`, tag `sekisho-v1.8.1-4`, image index
  `sha256:fcf7a815d69b062e4011424b8bb391d51b741943b687f936c9f12199a429e404`,
  built by the fork's run 52517288231. Pinned here.
  - `126fc4c6`, upstream #4912 (`a67194a5`): serde_json 1.0.157 and
    jsonwebtoken 12. Reproduced on Windows in debug builds: with 1.0.154,
    nested text under the reserved key ended the test process on model routes
    (the caller isn't signed in, `extAuthz` hasn't answered), in MCP
    arguments, in answers of MCP servers and agents, and in `jwtAuth` tokens.
    Not run: a release build, the published image, Linux, Sekisho's stack.
    google-cloud-auth 1.20.0 and its two companions were taken up to six hours before
    they were 14 days old (the owner).
  - `3bb4f713` (D392): the first review found that the key also hides a second
    `model` from `extAuthz`. Reproduced: approved as `allowed`, sent on with
    `"model":"forbidden"` beside it, on Chat Completions, Responses and
    Messages. Which of the two a real provider runs isn't known. Upstream has
    no fix and wasn't told.
  - Each reviewed by three Opus reviewers and a judge: no Critical. On
    Windows 429 integration and 2,507 unit tests passed.
  - **Open, only read in the code by that review:** `"Model"` beside `"model"`
    is sent on, and so are fields that name another model (OpenRouter's
    `models`, a `model` in `tools[]`). A session of its own works on both.

  The first e2e run on it (52539315942 on `917e080`: `mcp a2a hosts spend
  people audit`) failed at two tests, neither likely the image's:
  - `an_audit_key_reads_the_audit_and_the_gateway_refuses_it`, which had
    failed on image `1.8.1-3` too; fixed by `f40a026` (D359, below).
  - `an_mcp_endpoint_stays_closed_when_the_hooks_may_fail_open`: two requests
    reached the server between the test's count and its end, though the
    gateway refused both of the test's own. Most likely Sekisho's own read of
    the tool list (every 5 s in this stack, two requests), as the test
    counted before it stopped Sekisho; the log doesn't show who sent them.
    The test counts after the stop now (`2633905`, 2026-12-30), and `mcp`
    passed 38 of 38 with it (run 52771160119); one pass doesn't prove the
    cause. Its twin for agents in `a2a.rs` counts before the stop too, and
    needs no change: Sekisho sends an agent nothing by itself but a read of
    its card, which the mock doesn't record (read in the code).
    It failed again on 2027-01-01 (run 53145653392, 9 then 11): the second
    replica, `sekisho-short`, kept running; the two share the 5 s probes, so
    it took them over. The
    gateway's log shows both of the test's requests refused (403) and none
    passed on while `sekisho` was down; a probe of this server is two
    requests. The mock records who sent each request, but the test printed
    only the counts; it prints the requests now. `sekisho-short` ran a round
    of probes at 13:39:08.70, between the two counts (about 07.37 and 09.39);
    its warning names another server, so that the round also asked this one is
    inferred. The helpers in `sekisho-e2e` stop and recreate both replicas
    now (`d23e911`), not run on GitHub yet. That also ends a second race:
    each replica publishes the gateway's config from its own settings, so
    with only `sekisho` recreated the two overwrote each other (versions 33
    to 37 of that run).

  With the first fixed and the second not, all suites passed on this image at
  `15a6e5c` (run 52722030494).
- **A second model in a request (2026-12-29, D393), on branch
  `second-model-check`:** closes the open point above. Reproduced on image
  `1.8.1-3` and with a real Ollama 0.40.26, then built: the gateway tells the
  hook what the body says of other models (`x-sekisho-fields`), and the hook
  lets a second model through only where the caller may use it (the owner's
  policy). Tests on Windows, after both reviews: 1207 passed in the hook, gateway,
  core, store and testkit crates, lint clean. The rendered expression was tried on `1.8.1-3` with mock
  servers, not on `1.8.1-4`. The e2e tests passed
  on GitHub on 2026-12-29 (`hosts` 24/24, run 52557777132).
  Findings: `.private/research/second-model-check.md`.
  - Reviewed by three Opus reviewers and a judge: no Critical, 6 Important, the
    rest Minor. Fixed: tools defined outside `tools` went unchecked (Responses
    `input` items, Anthropic messages, OpenRouter's nested tools), and so did a
    few tools that hide their model; the docs on spend were wrong. The fixed
    expression ran in the fork's CEL crates, not in a gateway.
  - Reviewed again after the fixes (three and a judge): 1 Critical, which this
    branch had added. A small body with a long list kept the gateway busy for
    minutes, before the key was checked. The expression now limits what it
    looks at; 13 Minor fixed too, 2 rejected.
  - That run's two failures, both seen on `main` before this branch: the audit
    test, which `f40a026` (branch `audit-by-environment`) should fix, and
    `copilot_cli::connects_a_server_mid_session` (2026-12-30). Copilot's new
    run offered its model the list without the newly connected server, in a
    run of 0 s. Most likely it is a list Copilot kept from the run before, as
    it offered tools early on 2026-12-12; not proven. The test now calls a
    tool of the first server before the new one's, and says on a failure what
    each request offered and whether the connection stands.
- **Refusals in two environments are two records (2026-12-29, D359 amended):**
  the first end-to-end run of `all` on GitHub (52509670670) failed twice at
  `an_audit_key_reads_the_audit_and_the_gateway_refuses_it`. A test of
  `agents_acceptance` about 40 s before sends forged tokens in an environment
  of its own; its refusal (`malformed_credential` on the model route, from the
  same address) held the group, so the audit test's was counted in a record
  that names the other environment. The suites had only run apart before.
  The environment is now in the grouping key. That run's other failure,
  `copilot_cli::connects_a_server_mid_session` (a new Copilot run had no tools
  of the server just connected), passed the second time and is unexplained:
  no container log was kept. An end-to-end run that fails or runs out of time
  now keeps them, followed from the start: the review found that a log read at
  the end lacks the containers that tests replaced.
- **The lost-write test failed once on GitHub (2026-12-29):** PostgreSQL
  answered BEGIN within the step that the test drops it in. It tries again
  now (`972c7b8`).
- **The end-to-end run split further (2026-12-30, D389 amended):** run
  52557777132 of `all` took 29 minutes, as fourteen suites shared a machine
  (22 minutes of tests); Codex took 21 and Copilot CLI, Pi and Qwen Code 18.
  Sixteen machines now, not seven (`4f9835e` had eleven, never pushed alone).
  By that run's times the longest should take about 12 to 13 minutes; not run
  yet.
- **The end-to-end image built once for a run (2026-12-30, D389 amended):**
  each machine built the same image when none was saved, 2.5 to 4 minutes
  each, and branches never saved one. The job `e2e-image` now looks for a saved
  one and builds it only when there is none. Not run on GitHub yet.
- **The first run of `all` on 16 machines passed (2026-12-30):** 52718875833,
  every suite, 13 minutes 52 seconds from start to end (29 before); the
  slowest machine, one of Codex's long tests, took 13 minutes 15 seconds.
  `an_audit_key_reads_the_audit_and_the_gateway_refuses_it` passed with
  the environment in the grouping key (D359), and so did the changed
  `copilot_cli::connects_a_server_mid_session`, once, which doesn't prove its
  cause. The push run 52718876854 passed too. Both ran `64f1bc3`, before the
  image was built once (`53ee2c3`).
- **A push and an end-to-end run share the image job (2026-12-30, D389
  amended):** started together, each still built the same image. `e2e-image`
  now runs for both, one at a time for each branch, and the push's `images`
  loads what it made. Not run on GitHub yet.
- **The shared image job works, and `second-model-check` is in `main`
  (2026-12-30):** at `15a6e5c` the push run 52722030518 built the image (3
  minutes 39 seconds) and the end-to-end run 52722030494, started with it,
  waited and compiled nothing. All suites passed in 12 minutes 55 seconds, the
  wait included; the slowest machine took 9 minutes 3 seconds. `main` was then
  fast-forwarded here from `917e080` to `15a6e5c` (D393, D359, D389).
- **jsonwebtoken 12, p384 0.14 and ed25519-dalek 3 (2026-12-30, D343):**
  Dependabot's security update for `rsa` couldn't do it (it needs a new major
  version of jsonwebtoken). `rsa` 0.10.0, `crypto-bigint` 0.7.12 and
  `curve25519-dalek` 5.1.0 close RUSTSEC-2023-0071, 2026-0387 and 2026-0620,
  whose exceptions left `deny.toml`. Tokens are byte for byte the same in both
  versions, so old and new replicas take each other's; ES384 is faster.
  jsonwebtoken now refuses unknown `crit` headers and empty HMAC keys. New
  tests: an RS256 ID token signed by OpenSSL, RFC 8037's Ed25519 signature, a
  `crit` header. Reviewed by three and a judge (0 Critical, 0 Important, 4
  Minor, fixed; approved). Windows, core, auth, hooks and store: 1225 passed; 2
  `ratelimit` tests with short time limits failed while another build ran and
  passed three times after. Not run on GitHub yet, nor cargo-deny. New the day
  before, on `main` too: RUSTSEC-2026-0740 (zbus) and 0741 (zvariant), whose
  fixes are 14 days old on 2027-01-12; excepted in `deny.toml` until
  2027-01-17 (the owner's yes, 2026-12-30).
- **Ten of Dependabot's eleven pull requests, redone on `main` (2026-12-30,
  D394):** PRs 2-10 and 12; 11 (p384) was in already. Each was reviewed by
  three and a judge, then the change itself again (0 Critical, 0 Important, 10
  Minor, fixed; approved). Versions are the pull requests', except tonic
  0.14.11 and rustls, held at 0.23.47. Two needed code: rmcp 3.14 answers an
  error for prompts and resources a server doesn't advertise, so Sekisho's own
  server now returns empty lists (new e2e check in `a2a`), and http 1.6's
  `from_str` refuses what isn't ASCII, so fixed headers, the personal prefix and
  the audit's User-Agent use `from_bytes`. tiktoken 5.9.2 counted 40,543 texts as
  4.1.2 did. PR 4's failed test was the old `pool.rs` test, which `972c7b8` had
  fixed: no lost write. Windows: lint clean; 720 tests in eight crates and 945
  in store, auth and server passed; hooks and mcp 563 passed alone, after 7
  tests with time limits had failed while the other groups ran (their files
  passed three times). Not run on GitHub yet, nor any e2e suite.
- **The push's `images` job split (2026-12-30, D387 and D389 amended):** the
  owner asked why it waits for `e2e-image`. In run 52756280609 (17 minutes) it
  took 8 minutes 7 seconds, of which only the last 1 minute 17 seconds, the
  tools image and the checks, need that image. `release-image` now starts at once
  and `e2e-images` waits. That run also compiled every outside crate twice,
  because Dependabot had changed `Cargo.lock` and the cache took only an exact
  match; an image build now starts from the newest older crates built in the
  same system image, except the one on `main` that saves them. Three reviewers
  and a judge: 0 Critical, 0 Important, 5 Minor, fixed. The crates' cache has a
  new name, so the first push compiles them all once more; the end-to-end
  image's name went to v3 so that this push builds it and saves them.
  Committed as `0381e7e`; its push run 52764339406 passed in 11 minutes 52
  seconds, with every outside crate compiled: `release-image` 9 minutes 6
  seconds, `e2e-image` 7 minutes 17 seconds, `e2e-images` 1 minute 35 seconds,
  `test` 11 minutes 48 seconds. It saved the crates under their new name; no run
  has used them yet.
- **cargo-nextest on Windows (2026-12-30, D388):** installed at the owner's word
  from the official release, SHA-256 checked. One build, one PostgreSQL, times
  include cargo's start: store, hooks and server (1,206 tests) took 359 and 351 s
  with `cargo test`, 224 and 229 s with nextest; hooks alone (424) 94 and 72 s,
  105 s with `-j 8`; `authz.rs` alone (46) 8.7 and 9.8 s. In the first nextest run
  `replicas.rs`'s `a_complete_report_at_the_other_replica_is_the_only_charge`
  failed: the estimate was charged before the other replica's report. It passed
  the nine nextest runs after. The next entry has the cause and the fix.
- **That test's race proven and fixed (2026-12-31):** the relaying Sekisho
  waited 300 ms (`tally_wait`; production 5 s, `TALLY_WAIT`) for the other's
  charge. Quiet, it failed 0 of 20 runs; beside 14 busy CPUs 1 of 12, 32 copies at
  once 8 of 64. PostgreSQL's log shows the estimate recorded first, the report's
  charge refused, and one charge each time. The other 88 charging tests
  (`replicas.rs`, `ratelimit.rs`, `tally.rs`) passed 8 runs each at 32 at once.
  This test alone now waits 2 s, and looks for a second charge after that: 209 of
  209 runs passed, 204 of them under the same loads, about 2 s slower each. In
  all 209 the relaying Sekisho's own check came before the test's last look.
- **The whole workspace on Windows, without Norton (2026-12-31):** Norton is
  gone and Defender runs instead. With nextest 2,235 tests passed in each of two
  runs, 296 and 317 s with cargo's start (281 skipped, the end-to-end ones
  among them); compiling our crates' tests before it took 313 s. The MCP probe
  tests that failed here before passed both times.
- **`make unix` in a container (2026-12-31, D395):** the owner asked for Docker
  in WSL2's place, for `make unix` only. `e2e/unix.yml` runs it on the checkout,
  mounted read-only. The first run, image build included, took 176 s and the
  second 15 s; all 7 groups (11 tests) passed in both. With an unreachable
  database it named the failing group and exited 2. The volumes hold 2.6 GB.
- **Follow-up F1 (2026-12-31, `c730ff7`):** an MCP server whose check ended
  in `Unsupported`, a failed name lookup included, is asked again after 1 and
  5 minutes, then every 30 (the owner's times), not a day later. Three
  reviewers and a judge: 6 Minor, 4 fixed, 2 left with the other open items in
  plan 6's ledger. `sekisho-store` and `sekisho-mcp`: 617 passed on Windows.
- **Follow-up F1b (2026-12-31, `bccfc87`):** an MCP server ruled out while its `sign_in`
  was `auto` stayed out for good once the entry set `oauth` or `none`. Its host
  and address are now checked again after 1, 5 and then every 30 minutes, and
  it comes back once they pass; each failed check logs a warning. Three
  reviewers and a judge: 8 Minor, 7 fixed, 1 left with plan 6's open item (d).
  `sekisho-store` and `sekisho-mcp`: 618 passed on Windows.
- **Follow-up F1c (2027-01-01, `5bc2e99`):** an MCP server whose entry settles its
  sign-in was never checked, so one at Sekisho's own address was served. Its
  host and address are now checked when it is new or its URL changes, daily (the
  owner's request), and after 1, 5 and then every 30 minutes when refused. A
  failed lookup changes nothing. Such a server at a private address leaves after
  the upgrade if its source lacks `allow_private_network`. Three reviewers and a
  judge: 1 Important, 10 Minor, 9 fixed, 2 left. `sekisho-store`, `sekisho-mcp`
  and `sekisho-catalog`: 716 passed on Windows. Open items are GitHub issues
  from this day (the owner).
- **Issue #73 (2027-01-01):** a tool's digest covers its whole definition but
  for the trace keys of `_meta` (D396); approvals of unchanged tools are moved
  to it at the first probe; `grants pending` lists stale grants; `sekisho grants
  approve` shows, asks and sends the digest. Three reviewers and a judge: 1
  Important, 14 Minor, all fixed (reports in `.superpowers/sdd/issue-73/`).
- **Issues #78 and #79 (2027-01-01):** revocations still arrive when a database
  connection dies (D397): quiet listeners are pinged, reloads and publishing
  have limits and retries, and each has a connection of its own. Rule 7 of
  `.claude/CLAUDE.md` now asks for the industry standard every time (the
  owner). Three reviewers and a judge: 3 Important, the rest Minor, all fixed
  but some missing tests (for #47) and what is separate
  work (reports in `.superpowers/sdd/issue-78-79/`).
- **Sign-in race (2027-01-01):** GitHub run 53128671640 failed
  `a_sign_in_during_a_refresh_ends_no_session` and the next passed. The bug was
  in Sekisho: a refresh or the daily check that met Dex's refusal between Dex
  replacing a person's token and Sekisho storing the new one ended all their
  access. Fixed with D398 (migration 0033, `dex_exchanges`), with tests that
  force the timing.
  Three reviewers and a judge: 2 Important (missing tests), the rest Minor;
  all fixed but a few missing tests (for #47) and the rarer cases in
  `.superpowers/sdd/sign-in-race/issue-drafts.md` (posted as issue #87).
- **zbus 5.19.3 before it was 14 days old (2027-01-01, the owner, this once):**
  GitHub run 53138653812 failed on RUSTSEC-2026-0752, a deadlock in D-Bus
  services, published the day before. The CLI is only a D-Bus client, so it
  wasn't affected. zbus and zbus_macros 5.19.3, zvariant 5.15.3 and
  zvariant_utils 4.2.2, all published 2026-12-31, also fix 0724, 0740 and
  0741, so `deny.toml` has no exceptions left (issue #60). Cargo's age rule was
  overridden for that one command; the setting is unchanged. The crates'
  changes were scanned first: no build script, no new dependency.
- **A replica's old copy (2027-01-01, issue #84):** the owner chose C and a
  trimmed D from `.private/research/silent-database-connections.md` (D399): a
  setting, off by default, to refuse with a 503 once the copy is too old, its
  age in the log, and an alert after Task 15. The metric (#92) and readiness
  (#91) wait. Recorded only; no code yet.
- **Issues #67, #74 and #64 (2027-01-01):** each confirmed by a failing test,
  one commit each; three reviewers and a judge found nothing Critical or
  Important in them, and the upheld Minors are fixed. #67: the daily check
  also takes the makers of active agent keys.
  #74: a delegated token sent to `/oauth/revoke` ends the person's session
  (our call).
  #64: `login` refuses an answer without `iss` when the metadata promises it.
- **Issue #61 (2027-01-01, D400, migration 0034):** with several replicas an
  older gateway config could be saved over a newer one; reproduced by a test
  that forces the order (`tests/publisher.rs`). A save is now refused when
  another replica saved or confirmed a version since the store was read. The
  old M2 patch wasn't used (see plan 1's note). Three reviewers and a judge: 1
  Important (the pause after three refusals was skipped while changes kept
  coming), 8 Minor, all fixed; approved.
- **Scale sizes (2027-01-01, D401):** the owner set 100 environments as the
  size to design for and 1,000 as only a stress check. The scale test adds 100
  instead of 300; not run at that size yet.
- **Issue #65 (2027-01-01, D402):** a replaced provider key stayed in up to ten
  saved gateway configs. Now every save deletes all versions but the newest;
  nothing used the older ones, and there never was a way back to one. The #61
  tests looked at every saved version, so they now record the saves themselves.
  Three reviewers and a judge: nothing Critical or Important, 6 Minor, fixed;
  approved.
- **Issue #62 (2027-01-01):** a person's running stream went on after they lost
  the environment; only keys and delegated tokens were asked about it. A
  session's stream now asks too, by the judgment a new request gets, so
  another of the environment's groups keeps it. Under 0.3 µs a chunk, in a
  debug build. Three reviewers and a judge: 1 Important (the docs promised
  the cut within a second for an identity provider's group), the Minors
  upheld are fixed; approved.
- **Issue #72 (2027-01-01, D403):** an MCP answer that repeats any key counts as
  unreadable, by A2A's parser with MCP's own limits. Adds 0.3 µs to a 200-byte
  answer, 14 µs at 10 KB, about 6 ms at 1 MB of small objects, where reading
  took 15 ms before (release build, the parser alone; not measured through
  the gateway). The same three reviewers and judge: `serde_json`'s key for a
  number could hide -32042 too, so an answer with it is refused; approved.
- **Issue #75 (2027-01-01):** one byte that isn't text in `X-Forwarded-For` made
  registration's limit ignore the whole line, so the client counted as the
  proxy. It now takes the address the refusal records read, where only the bad
  entry is lost. Three reviewers and a judge: 2 Minor, both in the wording of
  `docs/running.md`, fixed; approved.
- **Issue #63 (2027-01-01, D404):** limits per client address on new device
  codes, on failures at the token endpoint and on wrong user codes, with the
  owner's numbers. The issue asked for a limit per signed-in person on wrong
  codes, but codes are typed before sign-in, so it is per address.
  Registration's limiter moved to `limits.rs`; IPv6 counts by /64 there too.
  Three reviewers and a judge: 1 Important (a client hanging up during a slow
  refresh used up a slot; now it is given back) and Minor ones in tests, docs
  and notes, fixed. Left open: fetches of client metadata documents and
  `/oauth/revoke` have no limit.
- **Issue #69 (2027-01-01, D405, D406, migration 0035):** a person's key lasts
  at most 365 days; an admin sets 1 to 365, or no limit, with
  `PUT /api/v1/key-settings`. Keys past the limit end at the change plus the
  limit, and the migration does the same with 365 days. About 20 test files
  made keys with no end, and now give one.
- **Issue #70 (2027-01-01, D407, D408, D409, migration 0036):** lists show the
  UTC day a key was last used, which each replica remembers and saves once a
  minute; a key without access for 7 days is revoked, by an hourly check.
- **Review of both (2027-01-01):** three Opus reviewers and a judge: 3
  Important, about 20 Minor, fixed. Among them: a new limit takes keys in the
  order of their ids (deadlock with deleting an environment), a stop takes 29 s
  at most again, a later day of use is never replaced by an earlier one. Left
  on purpose: no e2e test of the two background tasks; no time limit on their
  database work; a clock a day ahead shows a wrong day of use.

## 2027-01-02: plans 5, 5b and 6 task by task, moved from CLAUDE.local.md

Moved word for word, as it stood on 2027-01-02; "next" and "in progress"
below are as of then.

- **Plans:** 1, 1b, 1c, 2, 1d, 3 and 4 are complete and reviewed; what
  they left open is in GitHub issues.
  **Plan 5 (MCP and A2A) is complete (2026-12-14)**, run Native (executing-plans) from
  `03737cf`: `.private/superpowers/plans/2026-12-01-plan-5-mcp-and-a2a.md`,
  ledger `.superpowers/sdd/2026-12-01-plan-5-mcp-and-a2a/progress.md`
  (rulings there). Task 1 (agentgateway v1.8.1) is committed as `f249780`. Task 2 (spike, `.private/research/spike-mcp.md`) is done: `b663006`, and D309 (a loopback inner MCP route). Task 3 (tokens for one MCP endpoint) is committed as `3851210`. Task 4 (MCP clients register) is committed as `7d16936`. Task 5 (consent and MCP sign-in) is committed as `bf4262a`. Task 6 (new catalog, environment and key fields) is committed as `cafb5ce`. Task 7 (connections in the store) is committed as `73a4959`; Task 8 (connecting accounts, new crate `sekisho-mcp`) is committed as `562eb80`; Task 9 (token exchange, services listener) is committed as `e3d96c7`; Task 10 (`extAuthz` for MCP routes) is committed as `c0b10ac`; Task 11 (the MCP route) is committed as `ac88616`; Task 12 (watching MCP streams) as `6a71bcf`, with its docs re-measure `1b47b23` and the skill's "run e2e once" `6648124`; its race fix (a 401 just after connecting no longer marks the connection, D312) is `7a84caf`; its final e2e pass and workspace run passed and `task-done` is recorded (leftovers `8f0753b`, `f1cfe3f`). Task 13 (A2A routes, D313-D315) is committed as `625fdcb` (e2e `a2a` 8/8 in WSL2). Task 14 (Sekisho's MCP server: agents as tools, `connect`, connection checks, kept instructions; D316-D318) is built and tested (e2e `a2a` 11/11, `mcp` 18/18 in WSL2), committed as `13077c9`; follow-up tests `525d8cc`. Task 15 (long agent calls as MCP tasks, D319-D321) is committed as `3bb430b` (e2e `a2a` 13/13 in WSL2); the by-hand Claude Code check was done by the user (2026-12-10). Task 15b (`sekisho mcp`, the RFC 8693 exchange; bridge errors -32060..-32062) is committed as `e81019a` (e2e bridge tests and the device-flow test pass in WSL2). Task 16 (delivery and `sekisho connections`, D322-D325) is committed as `3d393e2`, test fix `11134fb`. Task 17 (acceptance) is running: slices 1, 1.5 and 2 are committed (`96fcbcc`, `e500aaf`, `92ce6dc`), slice 3 (protocol rows) is committed as `33b74e7`; the per-tool rows pass in all eight tools and are committed; scale passes (2026-12-12) and is committed; step 2 (the full pass) passes and is committed; step 3 (`make check` minus the e2e target, which Step 2 already ran once) passed and `make e2e` now runs the suite once (`ef193af`); step 4 (docs) is committed as `3be0e50`; step 5 (the design risks' answers, audit) passed; step 6, the independent review, is done (2026-12-14): no Critical, two Important fixed (D332: a request that spells a key another way is refused, answers that are compressed or unreadable end with 502), three of four minors fixed after it (D333), the gateway's literal-host check left for plan 8 (ledger). Plan 5 is complete; the push is the user's. Rulings (the user, 2026-12-09): e2e suites run once, not twice. Before it, the move to a patched agentgateway (D310) was committed as `91083f1`; then the gateway agent's second write was removed (D311) as `684b520`. Open: at 3,000 environments a change takes 4.9–7.2 s, median 5.2 s (target 5 s; measured again 2026-12-09, after D311). Not planned (the user, 2026-12-09); ways to shrink it are in `.private/research/gateway-config-shrink.md`.
  **Plan 5b (agents and narrower keys) is written (2026-12-14, 10 tasks, D334–D347; each task a Sonnet 5.5 agent at high effort, research Opus 5.5 at high effort), in progress: Task 1 (ES384 signing keys) is committed as `6133723` (Opus review clean, e2e people 13/13 and a2a 18/18 in WSL2); Task 2 (the fork's hybrid key exchange) is committed as `5c6f9dd` and `0629f39` (fork tag `sekisho-v1.8.1-2`, pinned by digest; hybrid test and every e2e suite pass in WSL2); Task 3 (agents in the store, migration 0022) is committed as `734ff37`; Task 4 (agent keys, migration 0023) is committed as `39c78de`; Task 5 (agents API, access, budgets, CLI) is committed as `11e4b2b` (D347); Task 6 (Call, the A2A link and the caller token, D341) is committed as `f185843`; Task 7 (keys narrower than their environment, D337, D338, migration 0024) is committed as `0285277` (labelled wip), `53e5819` and `e0fa1a7`; Task 8 (agents start read-only, D339, D340, D346, D348, migration 0025) is committed as `a9d2579` (notes `475108d`); Task 9 (acting as an agent, `--as`, D342) is built, reviewed (Opus: no Critical, one Important fixed: A2A routes refuse the delegated token) and tested (WSL2: workspace 1639 passed; e2e once each), committed as `ccbcb80` (notes `f04e4bf`). Task 10 (acceptance): steps 1-5 built and tested, independent Opus review done (0 Critical, 1 Important: docs on stopping every old replica before the ES384 upgrade), its fix round landed (checked 2026-12-20, fmt and compile pass in WSL2), committed as `6fbce74` (notes `2558ff7`). Plan 5b is complete (2026-12-20); the push is the user's**: `.private/superpowers/plans/2026-12-14-plan-5b-agents-and-narrower-keys.md`, ledger `.superpowers/sdd/2026-12-14-plan-5b-agents-and-narrower-keys/progress.md`, research `.private/research/plan-5b-*.md`.
  **Plan 6 (audit and alerts) is written (2026-12-21, 18 tasks with 13b, D349–D369; plan 6b, money and spend, split off, D367) and in progress, run subagent-driven (from Task 7 on, every task, review and research an Opus 5.6 agent at high effort, the user 2026-12-25; Tasks 1-5 were built by Sonnet): planning artifacts are committed as `ae83ab6`; Task 1 (PostgreSQL 18, D350, `store_with_timescaledb`) is committed as `c05ccfc` (Opus review clean; WSL2 workspace 1641 passed, e2e people 13/13 and scale 1/1); Task 2 (spike: request IDs, hook headers, trace channel; `.private/research/spike-plan-6.md`; `backendAuth` reaches the trace channel) is committed as `8b0bad5` (notes `1c36540`; Opus review: 0 Critical, 1 Important fixed; WSL2 spike_plan6 3/3); Task 3 (the audit store and its writer, migration 0026, D357-D359) is built, reviewed twice (Opus: 0 Critical; 3 Important and 12 minors fixed) and tested (WSL2: workspace 1666 passed, e2e people 13/13), committed as `5d14969` (notes `b3c690e`); Task 4 (what extAuthz sees, D227–D229, D277) is built, reviewed (Opus: 2 Important, fixed; re-review clean) and tested (WSL2: workspace 1682 passed, e2e hosts 21, mcp 30, a2a 18), committed as `3a9d2d4`; Task 5 (every refusal recorded, the access-log `?key=` leak fixed; D359 amended: the actor joins the collapse key) is built, reviewed (Opus: 3 Important, fixed; re-review clean) and tested (WSL2: six touched crates 1102 passed, e2e audit 2/2), committed as `da1b7d8`; its gaps (quarantine recorded, IPv6 by /64, a row test per reason) closed 2026-12-23, committed as `9cb9e28`; a quarantine now also cuts the newer MCP protocol's listen streams (`subscriptions/listen`, 2026-12-23); Task 6 (one row per model call, charged once; migration 0027, D364, D371) is built by an Opus 5.6 agent (the user's choice for this task), extended at the user's request (2026-12-24: the replica that relays an answer charges it; usage in every chunk), reviewed (Opus: 1 Important in each round, fixed; last re-review approved) and tested (WSL2: workspace 1852 passed, e2e spend 4/4, hosts 22/22, mcp 33/33, a2a 19/19, e2e 28/28), committed as `d4af1c7`; Task 7 (MCP and agent call records, migration 0028, D365, D372-D374) is built, reviewed (Opus: 2 Important, fixed; re-review approved) and tested (WSL2: hooks, testkit and mcp 600 passed on the final code, seven crates 1344 before the fixes; e2e a2a 21/21, mcp 38/38, audit 3/3), committed as `3a7a710`; Task 8 (account and sign-in events, D375 the owner's, D376) is built, reviewed (Opus: 2 Important, fixed; re-review approved) and tested (WSL2: workspace 1937 passed; e2e people 14/14, mcp 38/38 before the fixes, audit 3/3), committed as `5351b6b`; Task 9 (admin changes, part 1; D377 the owner's, D378) is built, reviewed (Opus: 2 Important, fixed; re-review approved) and tested (WSL2: workspace 1981 passed and one older test race, fixed and passing since; e2e people 14/14, audit 4/4, a2a 21/21), committed as `d406382`; the older connector gap (deleting a connector Dex no longer has now ends its people's access) is fixed, reviewed (Opus, approved) and tested (WSL2 2026-12-26: workspace 1984 passed, e2e people 14/14, audit 4/4), committed as `1581a60`; Task 10 (admin changes, part 2, and the quarantine history; D378) is built, reviewed by three reviewers and a judge (1 Important and 9 Minor upheld, fixed; approved) and tested (WSL2 2026-12-26: workspace 2033 passed; e2e catalogs 8/8, audit 5/5, a2a 21/21, and mcp 38/38 before the fixes), committed as `9e21adf`; Task 11 (sessions end at an absolute limit; migration 0029, D353, D366) is built, reviewed by three reviewers and a judge (7 Minor, fixed; approved) and tested (WSL2 2026-12-26, with a gateway built from the fork's `3d250d1b`: workspace 2052 passed; e2e people 15/15, audit 5/5, mcp 38/38, a2a 21/21), committed as `6bd650f`; Task 12 (log level, retention by class, legal hold; D351, D354, D360) is built, its text and its code each reviewed by three reviewers and a judge (code: 1 Important, 9 Minor, fixed; approved) and tested (WSL2 2026-12-26: workspace 2074 passed; e2e hosts 22/22, audit 5/5), committed as `9dbb650`; Task 13 (reading and exporting audit; migration 0030, D381, D359 and D361 amended) is built, its text and its code each reviewed by three reviewers and a judge (code: 3 Important, 23 Minor, fixed; approved) and tested (WSL2 2026-12-27: workspace 2123 passed; e2e audit 6/6, people 15/15, spend 4/4), committed as `f4abd01`; Task 13b (an auditor role and audit keys; migration 0031; D382, D383, the owner's) is built, its text and its code each reviewed by three reviewers and a judge (code: 3 Minor, fixed; approved) and tested (WSL2 2026-12-27: workspace 2153 passed; e2e audit 8/8, people 15/15), committed as `ba89829`; follow-up F1 (a server ruled out by a failed check is asked again after 1, 5, then every 30 minutes) is committed as `c730ff7`, F1b (one ruled out comes back once its `sign_in` is set) as `bccfc87`, and F1c (one whose entry settles its sign-in has its address checked daily) as `5bc2e99`; **Task 15 (alerts) is next**; Task 14 (webhooks, migration 0032) is done, its text reviewed by three reviewers and a judge and corrected (2026-12-28: 13 Important, 18 Minor); its Part A, the address ranges, is built, reviewed (Opus, three and a judge: 1 Important, 10 Minor, fixed) and committed as `1b2a8e9` (Windows 860 passed in four crates); Part B, the webhooks, is built, reviewed (Opus, three and a judge: 1 Important, 11 Minor, fixed) and committed as `291a1c0` (Windows 1001 passed in four crates; GitHub: the push's run and e2e `alerts` 2/2, 2026-12-28): `.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`, ledger `.superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/progress.md`, research `.private/research/plan-6-*.md`. Plans 7–8 and 6b are each written just before they start.
- **Patched agentgateway, earlier heads of `sekisho/v1.8.1`** (the head then was
  `3bb4f713`, tag `sekisho-v1.8.1-4`): before it `3d250d1b` (a target read whole from one config,
  tag `sekisho-v1.8.1-3`, image index `sha256:2ab3e49a…8774`, pushed and pinned 2026-12-27); before it `ac3c24da` (#4670 cherry-picked, tag `sekisho-v1.8.1-2`, image index `sha256:60c48ac6…1de5`, pushed 2026-12-15; before it `7c706b39`, Node 24 actions, pushed
  2026-12-08); tag `sekisho-v1.8.1-1` is on `a4e6d82b`.

## 2027-01-02: issue #68, whole answers without usage (D410)

- A whole JSON answer without `usage` was charged for its prompt alone: the
  stream hook read only `data:` lines. `AnswerText` in
  `crates/sekisho-hooks/src/tally.rs` now keeps such an answer (at most
  1 MiB) and counts its text at its end, with a reader that takes an answer
  cut short as far as it came. In `ratelimit.rs`, a whole answer reported
  with 0 output tokens is decided at its end too, like a stream.
- The mock model leaves `usage` out of a whole answer with
  `x-mock-usage: none`, and compresses one with `x-mock-encoding: gzip`; the
  `spend` suite has a test of both.
- Research: `.private/research/whole-answer-estimates.md`.
- Three Opus reviewers and a judge: 11 findings, all upheld, none critical.
  The one that mattered: an answer whose output count really is 0 (a prompt
  cache filled with `max_tokens: 0`, a prompt Gemini blocks) lost
  agentgateway's own counts and catalog cost, up to 37.5% too little. Fixed,
  each with a test seen failing first.
- Left open: the same answer when its report reaches another replica (belongs
  to issue #39), and Gemini's stream as a JSON array (D210).
- Windows: 599 tests of `sekisho-hooks`, `sekisho-gateway` and
  `sekisho-testkit` passed. The `spend` suite passed
  on Windows with Docker Desktop (5 of 5, 2027-01-02), the new test included.

## 2027-01-02: project skills and context notes checked

- Checked `.claude/`, `CLAUDE.local.md` and the memory notes against the code,
  the clones and GitHub; audit 410/410 before and after.
- Fixed: the clone table (it was from 2026-11-15), `v1.7.0` where the pin is
  v1.8.1, the plan-writing skill's test order (GitHub Actions, D386), follow-ups
  (GitHub issues) and execution rule (Opus subagents), the audit skill's keys
  and accepted output, and the e2e suites named for an agentgateway bump.
- Plan 6's Task 16 named migration 0033, which D398 took; 0033 to 0036 are
  used, so it says 0037 now.
- agentgateway v1.9.0 (2026-12-30): what it has and lacks for Sekisho is in the
  `working-with-agentgateway` skill. No decision to move to it.
- The memory note on the project is now a pointer to these files; its history
  was already here, in the plans index, the design and Git.

## 2027-01-02: whole design read for contradictions

The reading pass of `auditing-sekisho-docs` that the check above left out:
the whole design, the plans index, and every plan's scope notes and Global
Constraints. Plans 1 to 5b are finished records and were left as written.
No decision changed. Corrected:

- Work that D367 moved to plan 6b still said plan 6: 28 places in the
  design, 8 rows of `decisions.tsv`.
- The architecture showed an OTLP audit receiver; the hooks write the audit
  (D355), and the receiver is for traces only.
- `sekisho login --no-browser` was given for machines without a browser in
  the design, the README and a comment; that is `--device`.
- The roles left out the auditor (D382); the CLI table left out `agents`,
  `grants` and `audit export`; audit exports are NDJSON or CSV, not JSON.
- D107's 30 s of progress is 20 s (D268, as built); D331's test proves the
  hybrid is offered, not negotiated (D344); an agent's key is revoked at
  offboarding, not only invalid (D336); D298's agentgateway issue isn't
  sent (D379); D316's check is the one for instructions, not skills.
- D312 to D325 are our calls but stood in the owner's list; moved. Wrong
  section numbers of D303, D304, D305 and D392 put right.

## 2027-01-02: sign-in events that left no record (issue #76)

- A password set with a setup link is now two records with one request ID:
  `unknown`, committed before Dex is asked, then how it ended (D411). The
  writer takes the second under its own ID when the link's transaction fails.
- A sign-in for a client gone meanwhile is `account.client_denied` with
  `not_found`; a device request for a resource is `access.refused` with
  `invalid_target`, at the start and at the poll.
- Research (Opus, high): Vault, the Kubernetes API server's `blocking-strict`,
  NIST SP 800-53 AU-2, AU-3 and AU-5, OWASP's logging cheat sheet, Keycloak,
  ACH `43a0c79`, Obot `ad06e3400`. Obot records such changes afterwards, best
  effort; that is the gap this closes.
- Each gap was confirmed by a failing test first.
- Three reviewers and a judge: one Important finding upheld. An error from Dex
  was recorded as `failure`, but Dex v2.46.1 answers the same when its database
  saved the password and only the answer was lost, so the `unknown` now stands
  alone there. Also from them: a client whose metadata document is no longer
  accepted is recorded too, and answered `access_denied`.
