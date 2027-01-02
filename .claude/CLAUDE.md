# Sekisho: project notes for Claude

Sekisho is an open-source control plane for coding agents (release 1: Claude
Code, Codex, Gemini CLI, OpenCode, GitHub Copilot CLI, Pi, Qwen Code, Kilo
CLI). It decides which models, MCP servers, skills and plugins
each team's agents get, keeps provider keys, caps spend in USD and records what
happened. It is built in Rust on a patched fork of agentgateway, shaped like Obot,
and aims for all of ACH's features over time.

**Status:** release 1 design approved. Plan 1 (the governed gateway core:
store, admin API, agentgateway config and gateway agent, hooks, e2e tests),
plan 1b (Bedrock and Azure providers), plan 1c (spend accuracy), plan 2
(sign-in through Dex, session tokens through the gateway, people, groups,
local accounts and offboarding), plan 1d (open-weight hosts, providers
chosen by model, one `llm:` block, Sekisho's model checks), plan 3
(catalogs, toolkits, environments listing entries, Git mode), plan 4
(the delivery CLI for the eight coding tools), plan 5 (MCP and A2A) and
plan 5b (agents and narrower keys) are built and merged. Plan 6 (audit and
alerts) is in progress; plans 6b, 7 and 8 are next, each written just
before it starts.

## Maintainers' private notes

The design and plans are working notes in `.private/`. They are tracked in
Git since 2026-12-11, and may be public (the owner, 2026-12-27),
with `CLAUDE.local.md` and the plans' ledgers in `.superpowers/`. They are
still never part of the public documentation. Where they are:

| What | Path |
|---|---|
| Release 1 design. Section 14 lists every decision: **(decided)** = the owner decided; **(our call)** = can still change | `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md` |
| Plans index (1–8, with 1b, 1c, 1d, 5b and 6b) | `.private/superpowers/plans/README.md` |
| Plan 1, governed gateway core | `.private/superpowers/plans/2026-11-08-plan-1-governed-gateway-core.md` |
| Research: feature inventory, feasibility study, market research, building on agentgateway, spike results | `.private/research/` |
| Comparison with ACH, Blue, Obot | `.private/comparison.md` |
| Superseded first idea (history only, don't build from it) | `.private/architecture.md`, `.private/environment-spec.md` |

## Rules

1. **Private notes stay out of the public documentation.** They live in
   `.private/` and are committed like the code, but never linked from
   the README or `docs/`. The superpowers skills save specs and plans to
   `docs/superpowers/` by default: save them to `.private/superpowers/`
   instead. `.git/info/exclude` keeps `/docs/superpowers/` as a safety
   net. The notes may be public and stay in Git and its history (the
   owner, 2026-12-27), so **no token or other secret is ever in them**:
   check logs and test output for one before committing them.
2. **Tracked files:** `README.md`; `LICENSE` (the official Apache-2.0 text,
   SHA-256 `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30`);
   `.claude/` (this file and the project skills); `docs/`, the public
   documentation of what works today (never `docs/superpowers/`); the code;
   `.github/`, the checks GitHub Actions runs (D386);
   `.private/`, `CLAUDE.local.md` and `.superpowers/` (rule 1).
   Each change updates the pages it affects in `docs/`, in the same
   commit; the README describes the whole release and links there.
3. **`.claude/` is tracked in Git: write it for the public.** Keep secrets, personal details and notes about one
   person's machine out of it. Put those in `CLAUDE.local.md` at the repo
   root, which Claude Code loads after this file. No file in Git, private
   notes included, ever holds a secret.
4. **Ask before acting on Git or GitHub:** commit, push, force-push, add a
   remote, or create, rename or delete a GitHub repo only after the user's
   explicit yes.
5. **Record a new decision** in the relevant design section and in section 14,
   in the same change. Then run the `auditing-sekisho-docs` skill.
6. Mark something **(decided)** only when the user decided it. Choices Claude
   makes are **(our call)**.
7. **Always look for the industry standard and the best approach; learn from
   ACH and Obot, don't copy them.** Before settling a choice in a design, a
   plan, a bug fix or the code (an API shape, a security detail, how a
   feature behaves), and before writing the code for it:
   - research the industry standards and the best current approach, every
     time: the RFCs and specifications that apply, the official
     documentation, and how mature projects solve it. Use primary sources
     and name them with their version or date. ACH and Obot alone are never
     enough;
   - fetch the latest of [ACH](https://github.com/ackstorm/ach) and
     [Obot](https://github.com/obot-platform/obot) before reading them. Use the local
     clones `CLAUDE.local.md` names, if any (`git fetch`, then
     `git pull --ff-only` when clean); otherwise `git clone`;
   - read how both do it, at which commit: what their users expect, and
     what went wrong for them. One of them, or a checkout that wasn't
     fetched, isn't enough;
   - then choose the best design on its own merits: the standards, security,
     simplicity, what Sekisho's users need. ACH's and Obot's way is
     evidence, not a template. Improve on both where they fall short, and
     say where Sekisho differs from them or from a standard, and why;
   - only read their code, never run it. Decisions still follow rules 5
     and 6.

## Names and conventions

| Thing | Convention |
|---|---|
| Product name | Sekisho (関所). Not Mooring, which was the old name |
| Crates | `sekisho-*` |
| Binary | `sekisho` |
| Environment variables | `SEKISHO_*` |
| HTTP headers | `x-sekisho-*` |
| Environment key tokens | `sek_<id>_<secret>`. Never `sk_`, which OpenAI and Stripe use |
| Audit key tokens | `sekaudit_<id>_<secret>` (D383), a kind of their own |
| Money | Integer micro-USD; prices per 1,000,000 tokens. Budgets are entered and shown in a per-install display currency with an admin-set rate (plan 6b); spend stays USD |
| Line endings | LF, even where Git has `core.autocrlf=true`; `.gitattributes` sets `* text=auto eol=lf` |

## Pins

| What | Pin |
|---|---|
| Rust | 1.100.0, edition 2024; crate versions in the root `Cargo.toml` |
| New dependency versions | Must be at least 14 days old, indirect ones in `Cargo.lock` too. Cargo enforces it at resolution: `.cargo/config.toml` sets `registry.global-min-publish-age = "14 days"`. After any lockfile change, still run `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD` and apply the pins it prints |
| agentgateway | `ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-4` by digest (`e2e/docker-compose.yml`): v1.8.1 plus our fixes (D310), from the fork's branch `sekisho/v1.8.1`. v1.8.1 was used before it was 14 days old for v1.8.0's MCP session fixes (D246, D288). Run with `AGENTGATEWAY_BEDROCK_RUNTIME_CONVERSE=true` |
| PostgreSQL | 18 |
| TimescaleDB | 2.32, Apache-2.0 features, optional, traces only (D349, D356) |
| Dex | v2.46.1, the sign-in layer behind Sekisho's own OAuth 2.1 server |
| Web UI | React + TypeScript; everything else Rust |

## Tips

On Windows with Git Bash and Docker Desktop:

- Use `127.0.0.1`, not `localhost`, for published ports: curl tries `::1`
  first and hangs.
- Set `MSYS_NO_PATHCONV=1` when passing `/var/run/docker.sock` or container
  paths to `docker`. Use `pwd -W` for Windows paths in bind mounts.
- File-change events from Windows bind mounts don't reach Linux containers.
  Put watched files in a Docker volume and copy them in.
- Docker Desktop's memory is limited; don't run two big stacks at once.

Anywhere:

- GitHub's search API allows 30 requests a minute; space searches out.

## Project skills

- `auditing-sekisho-docs`: check that every document reflects every decision.
- `writing-sekisho-plans`: write or revise a plan, or choose crate versions.
- `working-with-agentgateway`: config, hooks, validation and version bumps.
