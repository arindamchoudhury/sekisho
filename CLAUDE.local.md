# Personal notes for this checkout

Tracked in Git, and may be public (the user, 2026-12-27). Never a secret
here. Claude Code loads this after
`.claude/CLAUDE.md`. Anything personal or machine-specific goes here, never in
`.claude/`, which is public.

**Keep this file short: it is loaded into every session.** The full history
of past tasks (commits, plan runs, research, decisions) is in
`.private/state-log.md`; read it when you need background. Add new dated
history entries there, never here, and update "Current state" below in place.

## Current state (2026-12-26)

- **Git:** `origin` is `github.com/arindamchoudhury/sekisho`, public again since 2026-12-27
  (private repositories' Actions minutes cost money). The notes
  stay in Git; a scan of the history, notes and Actions logs found no secret;
  GitHub has only `main`. Claude works and commits directly on `main` (no
  branches), only after the user's yes; the user pushes. When another
  session has uncommitted work in this checkout, commit by path
  (`git commit -- <paths>`).
- **Plans:** 1, 1b, 1c, 2, 1d, 3 and 4 are complete and reviewed; their
  deferred minors are in each plan's ledger and the plans index.
  **Plan 5 (MCP and A2A) is complete (2026-12-14)**, run Native (executing-plans) from
  `03737cf`: `.private/superpowers/plans/2026-12-01-plan-5-mcp-and-a2a.md`,
  ledger `.superpowers/sdd/2026-12-01-plan-5-mcp-and-a2a/progress.md`
  (rulings there). Task 1 (agentgateway v1.8.1) is committed as `f249780`. Task 2 (spike, `.private/research/spike-mcp.md`) is done: `b663006`, and D309 (a loopback inner MCP route). Task 3 (tokens for one MCP endpoint) is committed as `3851210`. Task 4 (MCP clients register) is committed as `7d16936`. Task 5 (consent and MCP sign-in) is committed as `bf4262a`. Task 6 (new catalog, environment and key fields) is committed as `cafb5ce`. Task 7 (connections in the store) is committed as `73a4959`; Task 8 (connecting accounts, new crate `sekisho-mcp`) is committed as `562eb80`; Task 9 (token exchange, services listener) is committed as `e3d96c7`; Task 10 (`extAuthz` for MCP routes) is committed as `c0b10ac`; Task 11 (the MCP route) is committed as `ac88616`; Task 12 (watching MCP streams) as `6a71bcf`, with its docs re-measure `1b47b23` and the skill's "run e2e once" `6648124`; its race fix (a 401 just after connecting no longer marks the connection, D312) is `7a84caf`; its final e2e pass and workspace run passed and `task-done` is recorded (leftovers `8f0753b`, `f1cfe3f`). Task 13 (A2A routes, D313-D315) is committed as `625fdcb` (e2e `a2a` 8/8 in WSL2). Task 14 (Sekisho's MCP server: agents as tools, `connect`, connection checks, kept instructions; D316-D318) is built and tested (e2e `a2a` 11/11, `mcp` 18/18 in WSL2), committed as `13077c9`; follow-up tests `525d8cc`. Task 15 (long agent calls as MCP tasks, D319-D321) is committed as `3bb430b` (e2e `a2a` 13/13 in WSL2); the by-hand Claude Code check was done by the user (2026-12-10). Task 15b (`sekisho mcp`, the RFC 8693 exchange; bridge errors -32060..-32062) is committed as `e81019a` (e2e bridge tests and the device-flow test pass in WSL2). Task 16 (delivery and `sekisho connections`, D322-D325) is committed as `3d393e2`, test fix `11134fb`. Task 17 (acceptance) is running: slices 1, 1.5 and 2 are committed (`96fcbcc`, `e500aaf`, `92ce6dc`), slice 3 (protocol rows) is committed as `33b74e7`; the per-tool rows pass in all eight tools and are committed; scale passes (2026-12-12) and is committed; step 2 (the full pass) passes and is committed; step 3 (`make check` minus the e2e target, which Step 2 already ran once) passed and `make e2e` now runs the suite once (`ef193af`); step 4 (docs) is committed as `3be0e50`; step 5 (the design risks' answers, audit) passed; step 6, the independent review, is done (2026-12-14): no Critical, two Important fixed (D332: a request that spells a key another way is refused, answers that are compressed or unreadable end with 502), three of four minors fixed after it (D333), the gateway's literal-host check left for plan 8 (ledger). Plan 5 is complete; the push is the user's. Rulings (the user, 2026-12-09): e2e suites run once, not twice. Before it, the move to a patched agentgateway (D310) was committed as `91083f1`; then the gateway agent's second write was removed (D311) as `684b520`. Open: at 3,000 environments a change takes 4.9–7.2 s, median 5.2 s (target 5 s; measured again 2026-12-09, after D311). Not planned (the user, 2026-12-09); ways to shrink it are in `.private/research/gateway-config-shrink.md`.
  **Plan 5b (agents and narrower keys) is written (2026-12-14, 10 tasks, D334–D347; each task a Sonnet 5.5 agent at high effort, research Opus 5.5 at high effort), in progress: Task 1 (ES384 signing keys) is committed as `6133723` (Opus review clean, e2e people 13/13 and a2a 18/18 in WSL2); Task 2 (the fork's hybrid key exchange) is committed as `5c6f9dd` and `0629f39` (fork tag `sekisho-v1.8.1-2`, pinned by digest; hybrid test and every e2e suite pass in WSL2); Task 3 (agents in the store, migration 0022) is committed as `734ff37`; Task 4 (agent keys, migration 0023) is committed as `39c78de`; Task 5 (agents API, access, budgets, CLI) is committed as `11e4b2b` (D347); Task 6 (Call, the A2A link and the caller token, D341) is committed as `f185843`; Task 7 (keys narrower than their environment, D337, D338, migration 0024) is committed as `0285277` (labelled wip), `53e5819` and `e0fa1a7`; Task 8 (agents start read-only, D339, D340, D346, D348, migration 0025) is committed as `a9d2579` (notes `475108d`); Task 9 (acting as an agent, `--as`, D342) is built, reviewed (Opus: no Critical, one Important fixed: A2A routes refuse the delegated token) and tested (WSL2: workspace 1639 passed; e2e once each), committed as `ccbcb80` (notes `f04e4bf`). Task 10 (acceptance): steps 1-5 built and tested, independent Opus review done (0 Critical, 1 Important: docs on stopping every old replica before the ES384 upgrade), its fix round landed (checked 2026-12-20, fmt and compile pass in WSL2), committed as `6fbce74` (notes `2558ff7`). Plan 5b is complete (2026-12-20); the push is the user's**: `.private/superpowers/plans/2026-12-14-plan-5b-agents-and-narrower-keys.md`, ledger `.superpowers/sdd/2026-12-14-plan-5b-agents-and-narrower-keys/progress.md`, research `.private/research/plan-5b-*.md`.
  **Plan 6 (audit and alerts) is written (2026-12-21, 18 tasks with 13b, D349–D369; plan 6b, money and spend, split off, D367) and in progress, run subagent-driven (from Task 7 on, every task, review and research an Opus 5.6 agent at high effort, the user 2026-12-25; Tasks 1-5 were built by Sonnet): planning artifacts are committed as `ae83ab6`; Task 1 (PostgreSQL 18, D350, `store_with_timescaledb`) is committed as `c05ccfc` (Opus review clean; WSL2 workspace 1641 passed, e2e people 13/13 and scale 1/1); Task 2 (spike: request IDs, hook headers, trace channel; `.private/research/spike-plan-6.md`; `backendAuth` reaches the trace channel) is committed as `8b0bad5` (notes `1c36540`; Opus review: 0 Critical, 1 Important fixed; WSL2 spike_plan6 3/3); Task 3 (the audit store and its writer, migration 0026, D357-D359) is built, reviewed twice (Opus: 0 Critical; 3 Important and 12 minors fixed) and tested (WSL2: workspace 1666 passed, e2e people 13/13), committed as `5d14969` (notes `b3c690e`); Task 4 (what extAuthz sees, D227–D229, D277) is built, reviewed (Opus: 2 Important, fixed; re-review clean) and tested (WSL2: workspace 1682 passed, e2e hosts 21, mcp 30, a2a 18), committed as `3a9d2d4`; Task 5 (every refusal recorded, the access-log `?key=` leak fixed; D359 amended: the actor joins the collapse key) is built, reviewed (Opus: 3 Important, fixed; re-review clean) and tested (WSL2: six touched crates 1102 passed, e2e audit 2/2), committed as `da1b7d8`; its gaps (quarantine recorded, IPv6 by /64, a row test per reason) closed 2026-12-23, committed as `9cb9e28`; a quarantine now also cuts the newer MCP protocol's listen streams (`subscriptions/listen`, 2026-12-23); Task 6 (one row per model call, charged once; migration 0027, D364, D371) is built by an Opus 5.6 agent (the user's choice for this task), extended at the user's request (2026-12-24: the replica that relays an answer charges it; usage in every chunk), reviewed (Opus: 1 Important in each round, fixed; last re-review approved) and tested (WSL2: workspace 1852 passed, e2e spend 4/4, hosts 22/22, mcp 33/33, a2a 19/19, e2e 28/28), committed as `d4af1c7`; Task 7 (MCP and agent call records, migration 0028, D365, D372-D374) is built, reviewed (Opus: 2 Important, fixed; re-review approved) and tested (WSL2: hooks, testkit and mcp 600 passed on the final code, seven crates 1344 before the fixes; e2e a2a 21/21, mcp 38/38, audit 3/3), committed as `3a7a710`; Task 8 (account and sign-in events, D375 the owner's, D376) is built, reviewed (Opus: 2 Important, fixed; re-review approved) and tested (WSL2: workspace 1937 passed; e2e people 14/14, mcp 38/38 before the fixes, audit 3/3), committed as `5351b6b`; Task 9 (admin changes, part 1; D377 the owner's, D378) is built, reviewed (Opus: 2 Important, fixed; re-review approved) and tested (WSL2: workspace 1981 passed and one older test race, fixed and passing since; e2e people 14/14, audit 4/4, a2a 21/21), committed as `d406382`; the older connector gap (deleting a connector Dex no longer has now ends its people's access) is fixed, reviewed (Opus, approved) and tested (WSL2 2026-12-26: workspace 1984 passed, e2e people 14/14, audit 4/4), committed as `1581a60`; Task 10 (admin changes, part 2, and the quarantine history; D378) is built, reviewed by three reviewers and a judge (1 Important and 9 Minor upheld, fixed; approved) and tested (WSL2 2026-12-26: workspace 2033 passed; e2e catalogs 8/8, audit 5/5, a2a 21/21, and mcp 38/38 before the fixes), committed as `9e21adf`; Task 11 (sessions end at an absolute limit; migration 0029, D353, D366) is built, reviewed by three reviewers and a judge (7 Minor, fixed; approved) and tested (WSL2 2026-12-26, with a gateway built from the fork's `3d250d1b`: workspace 2052 passed; e2e people 15/15, audit 5/5, mcp 38/38, a2a 21/21), committed as `6bd650f`; Task 12 (log level, retention by class, legal hold; D351, D354, D360) is built, its text and its code each reviewed by three reviewers and a judge (code: 1 Important, 9 Minor, fixed; approved) and tested (WSL2 2026-12-26: workspace 2074 passed; e2e hosts 22/22, audit 5/5), committed as `9dbb650`; Task 13 (reading and exporting audit; migration 0030, D381, D359 and D361 amended) is built, its text and its code each reviewed by three reviewers and a judge (code: 3 Important, 23 Minor, fixed; approved) and tested (WSL2 2026-12-27: workspace 2123 passed; e2e audit 6/6, people 15/15, spend 4/4), committed as `f4abd01`; Task 13b (an auditor role and audit keys; migration 0031; D382, D383, the owner's) is built, its text and its code each reviewed by three reviewers and a judge (code: 3 Minor, fixed; approved) and tested (WSL2 2026-12-27: workspace 2153 passed; e2e audit 8/8, people 15/15), committed as `ba89829`; **Task 15 (alerts) is next**, after follow-up F1 (a failed DNS lookup removes an MCP server's tools for up to a day); Task 14 (webhooks, migration 0032) is done, its text reviewed by three reviewers and a judge and corrected (2026-12-28: 13 Important, 18 Minor); its Part A, the address ranges, is built, reviewed (Opus, three and a judge: 1 Important, 10 Minor, fixed) and committed as `1b2a8e9` (Windows 860 passed in four crates); Part B, the webhooks, is built, reviewed (Opus, three and a judge: 1 Important, 11 Minor, fixed) and committed as `291a1c0` (Windows 1001 passed in four crates; GitHub: the push's run and e2e `alerts` 2/2, 2026-12-28): `.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`, ledger `.superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/progress.md`, research `.private/research/plan-6-*.md`. Plans 7–8 and 6b are each written just before they start.
- **GitHub Actions (D386):** `.github/workflows/ci.yml` runs lint,
  the image builds, the workspace tests and `make unix` on a push,
  and e2e suites when started with `suites` = `audit people` (or `all`). Claude
  starts those with `gh workflow run ci.yml -f suites="..."` (the user gave
  the `gh` token Actions: Read and write, 2026-12-27; it works).
  `dependencies.yml` runs cargo-deny each Monday and Dependabot opens update
  pull requests (D390), both only from `main`; the owner has switched on
  Dependabot alerts and security updates (2026-12-29).
- **Decisions:** D1–D394, audit 394/394 (2026-12-30; a worktree needs `AUDIT_MEMORY_DIR` for the memory notes) (`audit.sh` takes about 5 s).
  The Hacker News sweep's questions 1–7 are all decided. No issues or
  PRs go to agentgateway (the user, 2026-12-26: the project doesn't take
  AI-written ones), so the drafts in `.private/research/` stay unposted;
  what Sekisho needs is fixed in the fork (D310) or worked around.
- **Harness-evals spike** (`.private/spikes/harness-evals/`, note
  `.private/research/spike-harness-evals.md`): stage 0 passed; stage 1
  (real providers) was put off by the user on 2026-11-30, so don't bring
  it up unless they do. Its stack `sekisho-spike` is stopped, on
  PostgreSQL 18.
- **Known open items:**
  - rustls is held at 0.23.47 (D394): 0.23.48 deprecates `ring`'s provider.
    Whether to move to aws-lc-rs, which would end the hold, is the owner's.
  - A second model's tokens may be charged at the wrong price (D393, merged
    2026-12-30; plan 6b).
  - `deny.toml`'s exceptions for zbus and zvariant (RUSTSEC-2026-0724, 0740,
    0741) end 2027-01-17, and the weekly check then fails: zbus 5.19.2 and
    zvariant 5.15.2 close all three and may be used from 2027-01-12.
  - Deleting a connector isn't retried by Sekisho: after a 5xx an admin
    deletes it again (our call, 2026-12-26: ending access by itself whenever
    Dex lacks a connector would lock everyone out if Dex lost its storage).
  - agentgateway v1.8.1's catalog drops 137 models v1.7.0 priced, so such
    a model without Sekisho prices is charged nothing (docs known limit;
    plan 6b).
  - The gateway agent speaks plain HTTP only and refuses `https://` server
    URLs (raise for plan 8).
  - Fails now and then when WSL2 is loaded (10–32), passes on a quiet machine
    (2026-12-27): `tool_mcp`'s `kilo_cli::connects_a_server_mid_session`
    (one hook passed the gateway's 2 s limit).
  - Flaky under a loaded full run: `sign_in_checks_the_verifier_and_the_nonce`
    (`sekisho-auth`) timed out at Dex once (2026-11); four others were fixed
    2026-12-26. The
    scale test's 2 ms limit fails about 1 run in 5 here. `hooks_add_under_5ms_median` (e2e) failed in 2 of 3 full passes of Task 12 (5.58 ms once) but passes alone (9 of 9); quiet, bare 1.1 ms and hooked 3.0-3.2 ms, so hooks add about 2 ms (2026-12-10). Task 12 changed nothing on the model path beyond one idle interval. Unexplained:
    `PortNotExposed` on the user's other Linux machine.

## How to run things

- **Patched agentgateway (D310):** worktree `../agentgateway-sekisho`, branch
  `sekisho/v1.8.1`, which tracks `origin`, the fork
  `https://github.com/arindamchoudhury/agentgateway.git`; `upstream` is
  `agentgateway/agentgateway` (the user, 2026-12-26; both folders share
  these remotes). Head `3bb4f713` (a model request with
  serde_json's reserved key refused, D392; on `126fc4c6`, upstream #4912;
  tag `sekisho-v1.8.1-4`, image index `sha256:fcf7a815…e404`, pushed and pinned
  2026-12-29); before it `3d250d1b` (a target read whole from one config,
  tag `sekisho-v1.8.1-3`, image index `sha256:2ab3e49a…8774`, pushed and pinned 2026-12-27); before it `ac3c24da` (#4670 cherry-picked, tag `sekisho-v1.8.1-2`, image index `sha256:60c48ac6…1de5`, pushed 2026-12-15; before it `7c706b39`, Node 24 actions, pushed
  2026-12-08); tag `sekisho-v1.8.1-1` is on `a4e6d82b`. The image
  workflow runs only on a `sekisho-v*` tag.
- In WSL, `docker-credential-desktop.exe` fails ("exec format error", seen
  2026-12-08): set `DOCKER_CONFIG` to a directory holding `{}`.

- **e2e:** `docker compose -f e2e/docker-compose.yml up -d --build --wait`,
  then `cargo test -p sekisho-e2e -- --ignored --test-threads=1`, then
  `down -v`. The e2e image is built with `sekisho-server/e2e`; tests name
  entries `name@source`, since the stack keeps earlier runs' entries.
  `make check` runs prereqs, build, lint, test, unix, images and e2e.
- **Offline image build** (Norton's TLS scanning, see "This machine"):
  `cargo vendor --locked` into the scratchpad's `build/vendor` (again if a
  build fails on a missing file); a copy of the Dockerfile with
  `COPY --from=vendor . /vendor`, `COPY --from=cargoconf config.toml
  /usr/local/cargo/config.toml` and `--offline`; then `docker buildx build
  --load -t sekisho-e2e:dev --build-arg SEKISHO_FEATURES=sekisho-server/e2e
  --build-context vendor=... --build-context cargoconf=...`, and
  `up -d --no-build --wait`. The tools image: `docker buildx
  --build-context sekisho=docker-image://sekisho-e2e:dev`.
- **Database tests share one PostgreSQL** (the user, 2026-12-28): start it
  once, `docker run --rm -d --name sekisho-test-postgres -e
  POSTGRES_PASSWORD=sekisho -p 127.0.0.1:55432:5432 postgres:18 -c fsync=off
  -c max_connections=500`, set `SEKISHO_TEST_POSTGRES_URL=postgres://postgres:sekisho@127.0.0.1:55432/postgres`
  on each `cargo test` (subagents too), and stop it after. Without the
  variable every test starts a container. They need Docker Desktop, which
  may be stopped at the start of a day. If its engine hangs, at the user's
  yes: `taskkill //F //T` its processes, `wsl --terminate docker-desktop`,
  start it again, check with `hello-world`.
- **cargo-nextest 0.9.152 is installed on Windows** (2026-12-30): for whole
  crates use `cargo nextest run --locked --retries 0 -p <crate>`, with the same
  PostgreSQL variable; for one test file `cargo test` is as fast. Never beside
  another build or test run: tests with short waits then fail.
- **Linux:** WSL distro `Ubuntu` (24.04) at `~/sekisho` runs `make check`
  (`docs/testing-on-wsl.md`). Symlink tests skip on Windows; run them in a
  `rust` slim image offline from `cargo vendor`, with the Docker volume
  `sekisho-linux-target` caching the build.
- **`validate.sh`** can't reach GitHub from this shell: seed
  `${TMPDIR:-/tmp}/sekisho-agw-schema/config-<tag>.schema.json` from
  `git -C ../agentgateway show <tag>:schema/config.json`.
- **By hand:** a check against the e2e stack needs a Compose override
  setting `SEKISHO_GATEWAY_URL=http://127.0.0.1:3000`. `claude -p` from the
  desktop app's shell needs `env -i` with only Windows' variables.
- **Shell:** Git Bash heredocs eat backslashes and break on backticks or
  quotes: write scripts with the Write tool. No `protoc` is needed
  (`protox`). curl here has no HTTP/2, so gRPC can't be called from the
  shell. curl reaches Hacker News' Algolia API; Python's urllib is reset.
- **Clones:** the agentgateway clone is on the user's branch
  `fix/config-watch-rearm-before-reload`: leave the checkout alone and read
  the pinned version at its tag (see "This machine"). Other read-only
  clones used for research: `C:/Users/arind/Projects/respan-gateway`,
  `multi-user-mcp-servers`, `coral` and `Stroq`.

## This machine

- Windows 11, Git Bash, Docker Desktop with about 7.75 GB of RAM.
- **ACH and Obot clones for `.claude/CLAUDE.md` rule 7:**
  `C:\Users\arind\Projects\ach` (`ackstorm/ach`) and
  `C:\Users\arind\Projects\obot` (`obot-platform/obot`), both on `main`. The
  user wants these used and kept current, not scratchpad copies: `git fetch
  origin`, then `git pull --ff-only` when `main` is behind and the tree is
  clean. Read only; never run their code. Last fetched 2026-11-15: ACH
  `f3e9348` (v1.1.17), Obot `7df51969c`.
- **Other reference clones (the user's instruction, 2026-11-15):** use
  these for every lookup, never a scratchpad copy or a fresh clone, and
  fetch each before use (the same steps as ACH and Obot; agentgateway from
  `upstream`, since its `origin` is our fork). Read only; never
  run their code.

  | Clone | Repository | Last fetched 2026-11-15 |
  |---|---|---|
  | `C:\Users\arind\Projects\agentgateway` | `agentgateway/agentgateway` | `main` `18f83707`; latest tag `v1.7.0` (`26f5aeb`) |
  | `C:\Users\arind\Projects\apm` | `microsoft/apm` | `main` `f574a62c`; `v0.35.1` |
  | `C:\Users\arind\Projects\agentic-identity-broker` | `zalando-incubator/agentic-identity-broker` | `main` `70759dc4`; `v0.1.146` |
  | `C:\Users\arind\Projects\cupcake` | `eqtylab/cupcake` | `main` `27b94b8`; `v0.5.2` |

  agentgateway facts for the pinned version are read at its tag without
  touching the checkout: `git -C <clone> show v1.7.0:<path>`,
  `git -C <clone> grep <pattern> v1.7.0`. Fetching with `--tags` also
  answers the pin-bump check: on 2026-11-15 no release after v1.7.0 had
  #4302 or #4304, which are on `main` only (`69843a6e`, `2faf7b45`). This
  replaces the notes above that say to re-clone agentgateway into a
  scratchpad.
- Git for Windows' system config (`C:/Program Files/Git/etc/gitconfig`) sets
  `core.autocrlf=true`. The repo's `.gitattributes` (`* text=auto eol=lf`)
  overrides it. Without it, every checkout or merge rewrote the changed files
  with CRLF, and `audit.sh` then reported every decision as `unknown-key`. If
  CRLF ever shows up again: `sed -i 's/\r$//'` on the files, then `git add`
  them. Count CRs with `tr -cd '\r' < f | wc -c`: `grep $'\r'` is unreliable
  in Git Bash.
- Norton's SSL/TLS scanning re-signs HTTPS with "Norton Web/Mail Shield
  Root", which Windows trusts but containers don't, so a Docker build can't
  download crates that aren't in BuildKit's cache (seen 2026-11-11 with
  `tiktoken`). The user chose to vendor on the host instead: `cargo vendor
  --locked <scratch>/vendor`, then build `sekisho-e2e:dev` from a scratch
  copy of the Dockerfile that adds `COPY --from=vendor . /vendor`, a cargo
  source replacement and `--offline`, with `docker buildx build
  --build-context vendor=<scratch>/vendor ...`, then `docker compose ... up
  -d --no-build --wait`. The repo's Dockerfile stays unchanged.
- Something here (likely Norton) mangles loopback HTTP responses to
  requests with an `mcp-protocol-version` header, so `sekisho-mcp`'s two
  probe tests fail on Windows: run them in WSL.
  Replies on `/mcp` paths are mangled too: test such routes in process
  (`oneshot`).
- **Every review uses three reviewers and a judge** (the user, 2026-12-26):
  plan and decisions; correctness; tests and docs; then a judge who tries to
  disprove each finding. All Opus at high effort; never a single reviewer.
- **Quick tests on Windows, the full run on GitHub Actions** (the user,
  2026-12-27, replacing WSL2, which took too long; D386): iterate on Windows;
  commit and push at the user's yes; the push runs the workspace, and the e2e
  suites the task changes are started with `gh workflow run`. Don't start
  runs in WSL2. Builds go there too (the user, 2026-12-27): release
  binaries and images aren't built here, only what a quick test compiles. MCP tests over loopback don't count on Windows (Norton,
  above).
- Norton AI Agent Protection flags `.git` deletions and some file reads. The
  user has to approve them; they have been false positives so far.
- The user's `gh` token is refused by the `ackstorm` org, so clone its repos
  with `git clone`. It also can't change repo settings: `gh repo edit` on
  `arindamchoudhury/sekisho` returns HTTP 403, so the user sets the
  description and topics themselves.
- Auto mode refuses to install tools from PyPI (for example `apm-cli`); ask
  the user instead.
