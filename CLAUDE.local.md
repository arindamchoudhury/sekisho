# Personal notes for this checkout

Tracked in Git, and may be public (the user, 2026-12-27). Never a secret
here. Claude Code loads this after
`.claude/CLAUDE.md`. Anything personal or machine-specific goes here, never in
`.claude/`, which is public.

**Keep this file short: it is loaded into every session.** The full history
of past tasks (commits, plan runs, research, decisions) is in
`.private/state-log.md`; read it when you need background. Add new dated
history entries there, never here, and update "Current state" below in place.

## Current state (2027-01-02)

- **Git:** `origin` is `github.com/arindamchoudhury/sekisho`, public again since 2026-12-27
  (private repositories' Actions minutes cost money). The notes
  stay in Git; a scan of the history, notes and Actions logs found no secret;
  GitHub has only `main`. Claude works and commits directly on `main` (no
  branches), only after the user's yes; the user pushes. When another
  session has uncommitted work in this checkout, commit by path
  (`git commit -- <paths>`).
- **Plans:** 1, 1b, 1c, 2, 1d, 3, 4, 5 and 5b are complete and reviewed; what
  they left open is in GitHub issues. Each task's commits, reviews and test
  results are in `.private/state-log.md` (2027-01-02) and the plans' ledgers.
  - **Plan 6 (audit and alerts, D349–D369) is in progress**, run
    subagent-driven: every task, review and research an Opus 5.6 agent at high
    effort (the user, 2026-12-25). Tasks 1–14 with 13b, and the follow-ups F1,
    F1b and F1c, are committed. **Task 15 (alerts) is next.** Plan:
    `.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`, ledger
    `.superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/progress.md`,
    research `.private/research/plan-6-*.md`.
  - Plans 6b (money and spend, D367), 7 and 8 are each written just before
    they start.
  - e2e suites run once, not twice (the user, 2026-12-09).
  - Not planned (the user, 2026-12-09): at 3,000 environments a change takes
    4.9–7.2 s, median 5.2 s, against a target of 5 s. Ways to shrink it are in
    `.private/research/gateway-config-shrink.md`.
- **GitHub Actions (D386):** `.github/workflows/ci.yml` runs lint,
  the image builds, the workspace tests and `make unix` on a push,
  and e2e suites when started with `suites` = `audit people` (or `all`). Claude
  starts those with `gh workflow run ci.yml -f suites="..."` (the user gave
  the `gh` token Actions: Read and write, 2026-12-27; it works).
  `dependencies.yml` runs cargo-deny each Monday and Dependabot opens update
  pull requests (D390), both only from `main`; the owner has switched on
  Dependabot alerts and security updates (2026-12-29).
- **Decisions:** D1–D409, audit 409/409 (2027-01-01; a worktree needs `AUDIT_MEMORY_DIR` for the memory notes) (`audit.sh` takes about 5 s).
  The Hacker News sweep's questions 1–7 are all decided. No issues or
  PRs go to agentgateway (the user, 2026-12-26: the project doesn't take
  AI-written ones), so the drafts in `.private/research/` stay unposted;
  what Sekisho needs is fixed in the fork (D310) or worked around.
- **Harness-evals spike** (`.private/spikes/harness-evals/`, note
  `.private/research/spike-harness-evals.md`): stage 0 passed; stage 1
  (real providers) was put off by the user on 2026-11-30, so don't bring
  it up unless they do. Its stack `sekisho-spike` is stopped, on
  PostgreSQL 18.
- **Open items are GitHub issues** on the Sekisho repository (the user,
  2027-01-01): `gh issue list`. Add new ones there, not here or in a ledger.
- **Worth knowing, not open work:**
  - Deleting a connector isn't retried by Sekisho: after a 5xx an admin
    deletes it again (our call, 2026-12-26: ending access by itself whenever
    Dex lacks a connector would lock everyone out if Dex lost its storage).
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
  2026-12-29); earlier heads and tags are in the state log. The image
  workflow runs only on a `sekisho-v*` tag.
- In WSL, `docker-credential-desktop.exe` fails ("exec format error", seen
  2026-12-08): set `DOCKER_CONFIG` to a directory holding `{}`.

- **e2e:** `docker compose -f e2e/docker-compose.yml up -d --build --wait`,
  then `cargo test -p sekisho-e2e -- --ignored --test-threads=1`, then
  `down -v`. The e2e image is built with `sekisho-server/e2e`; tests name
  entries `name@source`, since the stack keeps earlier runs' entries.
  `make check` runs prereqs, build, lint, test, unix, images and e2e.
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
  The whole workspace takes about 5 minutes once compiled (2026-12-31).
- **Linux:** WSL distro `Ubuntu` (24.04) at `~/sekisho` runs `make check`
  (`docs/testing-on-wsl.md`). Symlink tests skip on Windows; run them,
  and the rest of `make unix`, with `docker compose -f e2e/unix.yml up --build
  --attach unix --exit-code-from unix` (D395; 15 s with nothing to compile).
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
  clean. Read only; never run their code. Last fetched: ACH
  `9f72ecb` (2027-01-01), Obot `ad06e3400` (2026-12-31).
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
- **Norton is gone** (the user, 2026-12-31); Microsoft Defender runs instead.
  HTTPS is no longer re-signed, on the host or in containers (certificates
  checked that day), so a Docker build shouldn't need crates vendored on the
  host any more; no build tried yet. The old way is in this file's history,
  before 2026-12-31.
- MCP tests over loopback count on Windows again: without Norton all of
  `sekisho-mcp`'s 139 tests passed twice, the probe tests that used to fail
  included (2026-12-31).
- **Every review uses three reviewers and a judge** (the user, 2026-12-26):
  plan and decisions; correctness; tests and docs; then a judge who tries to
  disprove each finding. All Opus at high effort; never a single reviewer.
- **Quick tests on Windows, the full run on GitHub Actions** (the user,
  2026-12-27, replacing WSL2, which took too long; D386): iterate on Windows;
  commit and push at the user's yes; the push runs the workspace, and the e2e
  suites the task changes are started with `gh workflow run`. Don't start
  runs in WSL2. Builds go there too (the user, 2026-12-27): release
  binaries and images aren't built here, only what a quick test compiles.
- The user's `gh` token is refused by the `ackstorm` org, so clone its repos
  with `git clone`. It also can't change repo settings: `gh repo edit` on
  `arindamchoudhury/sekisho` returns HTTP 403, so the user sets the
  description and topics themselves.
- Auto mode refuses to install tools from PyPI (for example `apm-cli`); ask
  the user instead.
