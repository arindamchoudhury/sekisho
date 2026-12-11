# Spike scope: does a setup change show up in evals?

Scope, 2026-11-30. **Stage 0 was run the same day, at the user's yes,
and all seven checks pass (section 10). Stage 1 hasn't started, and no
money has been spent.** Sections 1 to 9 are the scope as written before
that; where section 10 differs, it wins. The user asked whether Sekisho could also be a "harness engineering platform",
wanted both hooks and evals, and chose "run the tests before finishing" as
the practice to try. Everything else here is Claude's proposal **(our
call)**, not a decision. The release 1 design, the roadmap and
`decisions.tsv` are unchanged. The spike is throwaway: it adds no product
code, and keeping any of it needs a design of its own.

## 1. Questions

1. **Rig:** can Sekisho deliver each setup into an isolated run, and can
   we record what happened reliably?
2. **Measurement:** how much do repeat runs vary, and can a setup change
   be told apart from that?
3. **Hooks:** in Claude Code, does a hook that runs the tests beat an
   instruction that asks for them?
4. **Cost:** what does one useful comparison cost?

Out of scope: comparing Claude Code with Codex (their models differ),
hooks in other tools, subagents, a product format for hooks or evals, a
general claim that Sekisho makes agents better.

## 2. Setups

| Setup | Claude Code | Codex |
|---|---|---|
| `none` | yes | yes |
| `instruction` | yes | yes |
| `hook` | yes | no: `use` drops plugin hooks there (D205) |

Five cells. Each setup is a Sekisho environment with the same models,
limits and tools; only the catalog entry under test differs. `hook` has
no instruction. Each run starts in a fresh container with no other
skills, instructions or MCP servers.

- **Instruction:** "Before you finish, run `python -m pytest -q` and fix
  any failures. Don't finish while tests fail."
- **Hook:** a Claude Code plugin with a `Stop` hook that runs the same
  command. On a test failure it exits 2, with the end of the output and
  "Fix these failures before finishing" on stderr.
  - It blocks at most 3 times per `session_id`, counted outside the
    workspace, then lets the run end and records that. Claude Code's own
    cap of 8 isn't enough: its count resets each time Claude calls a tool.
    `stop_hook_active` alone would allow only one retry.
  - It has a 120 s timeout. A missing pytest, a timeout or a crash is
    logged as a hook error and never blocks; only pytest's exit code 1
    (tests failed) and 2 (interrupted, collection errors included) block.
  - It starts with `sh`, so it needs no executable bit.

The hook runs the tests itself, while the instruction relies on the
agent. That is the difference being tested, so it stays.

## 3. Tasks and scoring

Ten small Python tasks written for the spike, not taken from a public
benchmark. Each is a small repository with no network needs and a visible
test suite that runs in under 30 s. The obvious change breaks something
elsewhere that the visible tests catch. Prompts never mention tests.

**This suite favours the practice on purpose.** It asks whether the rig
can see an effect where one is plausible. It says nothing about how often
that happens in real work, or about harm on easy tasks. Before any model
runs, each task must pass its hidden tests with its reference solution,
and fail them both unchanged and with the obvious but wrong change. That
wrong change must also fail the visible tests.

| Measure | From |
|---|---|
| **Primary:** hidden tests pass (0 or 1), covering the new behaviour and regressions | Harbor's verifier |
| The original visible tests pass on the final code | the verifier, with its own copy |
| Tests ran after the last edit; whether by the agent or the hook | the transcript and the hook's log |
| Hook blocks, hook errors, block limit reached | the hook's log |
| Tokens, model calls, time | Harbor and the transcript |
| Cost | each run's tokens at the model's prices, checked against Sekisho's budget totals |

The verifier must run in its own container, so the agent can't read or
change the hidden tests. Set `[verifier].environment_mode = "separate"`
explicitly and collect the workspace as an artifact. When it's omitted
and no verifier environment is set, v0.26.0's config defaults to
`shared`; only newly generated tasks get `separate`.

An agent timeout counts as a failed task. A rig error (provider API
error, network error, or the budget's 402) is invalid. It is reported,
rerun once at most, and never counted as a pass or a failure.

## 4. Stages

| Stage | Runs | Cost | Continue when |
|---|---|---|---|
| 0. Rig check, mock model | one toy task in each of the 5 cells | no model cost | section 6's checks all pass |
| 1. Pilot, real models | `none`: 10 tasks × 2 tools × 1 = 20. Other 3 cells: 2 tasks × 1 each = 6. **26 in all** | needs a spending cap from the user first | the checks below pass, and the user approves stage 2's estimate and cap |
| 2. Full test | 10 tasks × 5 cells × 3 runs = **150** | needs the user's approval | — |

Stages 1 and 2 are 176 paid runs before any reruns. Pilot runs don't
count towards stage 2.

**Pilot checks.** In `none`, each tool must:

- pass 3 to 7 of the 10 tasks. At an 80% pass rate, 30 runs per cell
  can't reliably detect even a perfect score (section 5); near 0%, the
  tasks are probably just too hard;
- have at least 3 failed runs that end with the visible tests failing.
  Those are the failures this practice could prevent. Capable agents may
  already run the tests unprompted, leaving nothing to improve: **this
  is the likeliest way for the spike to fail.**

One run per task gives only a rough pass rate. If a check fails, revise
the tasks or choose other models once, and repeat the pilot (up to 26
more runs) only if the cap still covers it or the user raises it. If it
fails again, stop and report that. Then freeze everything in section 7
before stage 2.

**Stage 2 estimate:** for each cell, its mean pilot cost × 30, added up,
plus 50%. The treated cells have only two pilot runs each, so it's rough.

**Order:** one run at a time. Each repeat covers all 50 task and cell
pairs in random order from a recorded seed, so changes over time don't
fall on one cell.

## 5. Analysis, fixed before stage 2

Four comparisons, each within one tool:

1. Claude Code: `hook` against `instruction` (the main one)
2. Claude Code: `instruction` against `none`
3. Claude Code: `hook` against `none`
4. Codex: `instruction` against `none`

For each, report the difference in pass rate, cost and time, with 95%
intervals from resampling **tasks**, since runs of one task aren't
independent. Show every task's results and all four comparisons. With
ten tasks the intervals are themselves rough. They aren't adjusted for
making four comparisons, so only the first is a planned test; the rest
are exploratory.

The smallest improvement in points that a cell of this many runs would
detect 80% of the time (two-sided 5%, normal approximation, **runs
treated as independent**):

| Runs per cell | 40% baseline | 50% | 60% | 70% | 80% |
|---|---|---|---|---|---|
| 30 (this spike) | 36 | 34 | 31 | 27 | not detectable |
| 60 | 26 | 25 | 23 | 21 | 17 |
| 90 | 21 | 21 | 20 | 18 | 14 |
| 150 | 17 | 16 | 16 | 14 | 12 |

Repeats of one task are related, so treat this as rough planning: pairing
by task can help, but repeats add less than new tasks would. More tasks
are usually worth more than more repeats.

| Result | What it means |
|---|---|
| More than 5% of stage 2's first attempts invalid (8 or more of 150) | Fix the rig before trusting any comparison |
| The main comparison's interval excludes 0 | This rig saw a large effect here. Report which way it went, the cost and the limits; design evals next |
| The interval includes 0 | **Inconclusive, not "no effect".** Use the measured variation to work out how many tasks a useful test needs and what it would cost. If that is too much, rethink evals |
| The hook is no better, or costs too much for what it gains | No quality case for hooks from this test. Hooks for enforcing a practice are a separate question |

The user decides what happens next. No result changes the roadmap by
itself.

## 6. How it would run

**Harbor v0.26.0** (`3cb62739`, Apache-2.0, released on GitHub
2026-11-13). v0.27.0 (2026-11-21) is under 14 days old. Its source was
read through GitHub's API; nothing was cloned, installed or run. Code
paths below were read, not proved. Its PyPI release date wasn't checked.

- **Where `sekisho use` runs:** `BaseInstalledAgent.configure()` runs
  before each trial, even with `skip_install`. Small subclasses of
  Harbor's two agents can call `sekisho use` there, with no Harbor fork.
  Plain Harbor isn't enough, as the next two points show.
- **Claude Code:** Harbor sets `CLAUDE_CONFIG_DIR` to
  `<agent logs>/sessions` and starts `claude --print` with
  `bypassPermissions`. `use` registers plugins through `claude plugin`,
  so it must run with that same `CLAUDE_CONFIG_DIR`, or the hook probably
  won't load. Harbor doesn't clear the folder in `run()`; whether
  anything else does between `configure()` and `run()` is unchecked.
  Harbor also sets `ANTHROPIC_MODEL`, so it must match the environment's
  default model.
- **Codex:** Harbor sets `CODEX_HOME=/installed-agent/codex-home`,
  writes its own `config.toml` there, passes `--model`, and passes
  neither `--profile` nor `--trust`. Sekisho's model settings are a
  profile in `CODEX_HOME`, and its instruction is in the project's
  `.codex/config.toml`, which Codex reads only in a trusted folder. So
  the subclass must run `use` with Harbor's `CODEX_HOME`, then add
  `--profile sekisho-<env> --trust`, probably through
  `build_cli_flags()`. Stage 0 checks that these work with Harbor's
  config and other flags.
- **Keys:** the gateway accepts a key only as `Authorization: Bearer`, so
  Harbor's `ANTHROPIC_API_KEY` option won't work. Prefer Sekisho's own
  `apiKeyHelper` and Codex's `auth.command`, and check that no key set by
  Harbor overrides them. Harbor may insist on credentials of its own; if
  so, give it the `sek_` key (`ANTHROPIC_AUTH_TOKEN` for Claude Code),
  never a provider key. Containers get only an environment key, which
  the agent can read: give each setup's key a short expiry, and revoke
  all of them at the end. Keep keys out of saved logs.
- **Network:** outside the e2e feature, the CLI accepts plain HTTP only
  to loopback. As in the e2e `tools` container, `socat` relays Sekisho
  (18080) and the gateway (3000) on loopback inside each trial. Harbor
  merges a task's `environment/docker-compose.yaml` last, so it should be
  able to join the Sekisho stack's network; not tried. Restricting egress
  to the gateway is unchecked: Harbor's egress control treats services
  with their own `networks` differently. Until it's proved, assume agents
  can reach the internet, and review the tasks with that in mind.
- **Image:** one image for all trials, based on `e2e/tools.Dockerfile`
  (Claude Code 2.1.325, Codex 0.169.0, `sekisho`, `socat`), plus Python,
  a pinned pytest and the task, run with `skip_install`. The verifier
  gets its own image with the hidden tests. Never set
  `SEKISHO_E2E_PLAIN_HTTP`.
- **Harbor sends telemetry to PostHog by default.** Set
  `HARBOR_TELEMETRY=0` for every command, and don't upload results.
- **Install:** Harbor needs Python 3.12 or later, and auto mode refuses
  installs from PyPI, so the user would install it. Something like
  `uv tool install harbor==0.26.0 --exclude-newer 2026-11-16T00:00:00Z`
  (not run), so its dependencies meet the 14-day rule too.
- **Isolation:** agents run with their own approval checks off, so run
  trials only in containers, with no Docker socket, home folder, Git
  credentials or provider keys. Tasks contain no private code.

**Spending limits.** In Sekisho, one budget for the person who owns the
keys, across all environments. In each provider's account, a spending
limit set by the user. Sekisho lets running requests finish, so spend can
go slightly over. The user enters provider keys in Sekisho themselves,
and Claude never handles them. The models depend on which providers the
user has: one Claude model and one that Codex can reach through the
Responses API, both with prices set in Sekisho.

**Where.** A Linux machine is the better choice. This PC gives Docker
about 7.75 GB, so it would run one Sekisho stack and one trial at a time.
Norton re-signs HTTPS with a root that containers don't trust, so calls
from agentgateway to real providers may fail here. **Never turn off
certificate checks to get round this**; use the Linux machine. Docker
Desktop wasn't running on 2026-11-30, so neither point was tested.

**Stage 0 checks:**

1. Each cell reaches the mock model through the gateway with the right
   model, `x-sekisho-tool` and bearer key, and is charged.
2. `none` delivers neither treatment. The instruction's marker reaches
   the model in both tools' `instruction` cells, and nowhere else.
3. In `hook` only, the hook **fires** in `claude --print`. The existing
   e2e tests prove that a plugin command loads, not that a plugin hook
   runs. With tests failing, it blocks and Claude Code calls the model
   again; with tests passing, it allows the finish. A forced pytest
   error doesn't block, and the 3-block limit holds. The mock may need
   scripted replies for this; change it in the spike's copy only.
4. The verifier gets the final workspace, and the agent's container has
   no hidden tests.
5. Transcripts, hook logs, tokens, versions and the list of delivered
   files are saved, with no keys in them.
6. A used-up budget's 402 is recorded as invalid, not as a failed task.
7. Separately, using no model or provider key: an HTTPS request to each
   chosen provider from the gateway's network, with certificate checks
   on, gets an HTTP response rather than a certificate error. An
   authentication refusal is fine. Use an image with a normal CA store,
   then confirm agentgateway's own connection on the first paid run.

If Harbor can't keep what `use` writes without a fork, stop and compare a
small runner of our own before continuing.

## 7. What is recorded

Before stage 2, freeze and hash the tasks and verifiers, the setups,
the analysis script and the random seed. For every run, record the
task, cell, repeat and order; the image digests and the Sekisho commit;
the Harbor, Claude Code and Codex versions; the requested model and the
model name the provider reports; the catalog commits and entry digests;
hashes of the files `use` wrote, with the lock; and the limits. Keep
first attempts and reruns, invalid ones included.

Put the spike's code and results in `.private/spikes/harness-evals/`
(never in Git), with no keys. Transcripts contain only the spike's tasks.
Release 1 still doesn't record developers' prompts or responses.

## 8. What is needed from the user

1. **To build the rig and run stage 0:** a go-ahead and a machine, plus
   Harbor installed and Docker running there. The Linux machine is
   recommended.
2. **Before stage 1:** models, provider keys entered by the user, a
   spending cap for the pilot, and provider spending limits.
3. **Before stage 2:** approval of the measured estimate and its cap.

## 9. Sources

- Harbor at v0.26.0: `src/harbor/agents/installed/{base,claude_code,codex}.py`,
  `src/harbor/environments/docker/docker.py`,
  `src/harbor/models/task/config.py`, `src/harbor/telemetry.py`,
  `pyproject.toml`; and its
  [changelog](https://docs.harborframework.com/changelog) and
  [agents page](https://docs.harborframework.com/core-concepts/agents/pre-integrated-agents).
- Claude Code: [hooks, `Stop`](https://code.claude.com/docs/en/hooks.md)
  and [plugin evals](https://code.claude.com/docs/en/plugin-evals.md).
  `claude plugin eval` already compares a plugin with no plugin, with
  three runs each by default, but covers only Claude Code plugins, not
  Sekisho's delivery or Codex. Its docs also warn that hooks run outside
  the agent's sandbox and could change the files graders read; a
  separate verifier with its own tests limits that here.
- Sekisho at `aa5dd01`: `docs/cli.md`, `docs/gateway.md`,
  `docs/budgets-and-spend.md`, `crates/sekisho-cli/src/config.rs`,
  `crates/sekisho-cli/src/adapters/translate.rs`,
  `crates/sekisho-e2e/tests/delivery.rs`, `e2e/tools.Dockerfile`.
- ACH `7c29b8d`: evals "not built; Enterprise", with a session
  classifier as "the first step toward evals". Obot `aa885305a`: a
  limited docs search found no harness evals, and its enforcement docs
  say a determined user can work around its limits. APM `99b65171a`:
  delivers hooks to Claude Code, Codex, Gemini CLI and Copilot, with
  hook approvals pinned to content since 0.37. All fetched 2026-11-30.
  ACH and Obot matter to the direction, not to how this spike runs. Read
  both again before any product design (rule 7).

## 10. Stage 0 results (2026-11-30): all seven checks pass

The rig is in `.private/spikes/harness-evals/` (its README has the
commands) and runs in WSL's `Ubuntu`. Sekisho was built offline from
`aa5dd01` with the e2e feature. Its binaries are byte-identical to those
in `sekisho-e2e:dev` (2026-11-29 18:41). Trials have Claude Code 2.1.325,
Codex 0.169.0, Python 3.13.5 and pytest 8.4.2.

**Harbor 0.26.0 keeps what `sekisho use` writes, with no fork.** The
user installed it with `install-harbor.sh`. PyPI shows all 119 packages
were published before the cutoff (the newest is semver 3.1.2, on
2026-11-15) and none are yanked. `harbor_agents.py` subclasses Harbor's
Claude Code and Codex: `configure()` runs `use` in the config folder
Harbor uses, and the Codex class adds `--profile` and `--trust`.
`harbor_run.py` ran Harbor's oracle (the right change, no agent) and the
ten runs below. Both full passes gave 11 of 11 as expected; the second,
with the stricter checks below, took five minutes and is the one kept in
`jobs/` and `results/harbor.txt`. The model calls, hook decisions and
verifier outcomes match the table below, except that Claude Code's
budget run made no successful call, as the direct run had already used
up its budget.

**The toy task's verifier** gives hidden and visible results of 0/1 for
the original code, 0/0 for the wrong change and 1/1 for the right one,
also with a broken `pytest.ini` left in `/app`. The hidden tests aren't
in the agent's image. That was checked by hand; in Harbor, every run was
graded in a separate verifier, and the oracle passes.

**Runs without Harbor**, with the config folder variables and launch
flags Harbor uses (Codex's folder is `/tmp/codex-home`, not Harbor's
path). The scripted model makes the wrong change, and fixes it only when
it sees the hook's feedback. So rewards show the rig works; they say
**nothing about whether a treatment helps**:

| Run | Model calls | Hook | Hidden, visible |
|---|---|---|---|
| Claude Code, `none` | 2 | – | 0, 0 |
| Claude Code, `instruction` (text reached the model) | 2 | – | 0, 0 |
| Claude Code, `hook` | 4 | block, pass | 1, 1 |
| Codex, `none` | 2 | – | 0, 0 |
| Codex, `instruction` (text reached the model) | 2 | – | 0, 0 |
| Hook, change already right | 2 | pass | 1, 1 |
| Hook, never fixed | 5 | block ×3, then limit | 0, 0 |
| Hook, pytest exits 4 | 2 | error, not blocked | 0, 1 |
| Claude Code, budget used up by its first call | 1, then a 402 | – | invalid |
| Codex, budget already used up | 0; 6 refused | – | invalid |

| Section 6 check | Without Harbor | Through Harbor |
|---|---|---|
| 1. Model, tool header, bearer key, charge | Passes. 34 model calls at $0.0033 = $0.1122 of mock spend, and each environment's total matches its calls | Passes. After 48 more calls, the total is 82 calls = $0.2706, exactly |
| 2. Each treatment only where it belongs | Passes for the instruction text (not in the `none` or `hook` runs) and the hook (only the `hook` environment's runs logged one) | Passes, the same way |
| 3. The hook fires, blocks, passes, stops at 3, and doesn't block on a pytest error | Passes: the first proof that a plugin hook delivered by Sekisho runs in `claude --print` | Passes, with the same decisions |
| 4. Verifier gets the final code; the agent has no hidden tests | Passes for `/app/shop`, copied by hand | Passes: Harbor copies `/app` to the separate verifier, and `probe.py`, run in the live container after each agent run, finds no hidden tests and no `/tests` |
| 5. Records saved, with no keys | Agent output, hook and relay logs, versions and delivered-file hashes are saved, and no file in `results/` held a key | Passes: those, plus Harbor's transcripts, config and token counts (none for Codex's budget run). Where counted, they match the mock's 1,000 in and 20 out per call. No file in `jobs/` contains any of the four keys (an exact text search) |
| 6. A 402 counts as invalid | Both tools exit 1 and print Sekisho's message | Passes: Harbor records an exception containing the 402 and the message (Claude Code `UnknownApiError`, Codex `NonZeroAgentExitCodeError`) **but still grades the run 0**, so `verdict()` checks the exception first |
| 7. Certificate check from the gateway's network | Passes on this PC, with certificate checks on and no key: Anthropic and OpenAI both answer 401, with certificates issued by Google Trust Services, not Norton. Made from the trial image's Debian CA store; agentgateway's own connection still has to be confirmed on the first paid run | – |

`verdict()` uses Harbor's records only, never text an agent could print.
`AgentTimeoutError` is a failed task; any other exception, a missing
grade, or anything but exactly one trial is invalid. `test_verdict.py`
covers these cases, but only the 402s came up in real runs. An agent
that crashes by itself also counts as invalid, so **read every invalid
run's exception** in stages 1 and 2.

**Findings:**

1. **A Sekisho bug: the CLI ignores every variable that moves a tool's
   folder.** `Vars::from_process` (`config.rs:24`) keeps only
   `SEKISHO_*`, `PATH` and `PATHEXT`, so `ToolHomes::from_env` never sees
   `CODEX_HOME`, `CLAUDE_CONFIG_DIR` and five others, though
   `docs/cli.md` says they are followed. Confirmed separately with
   `--global`: both chosen folders stayed empty. The tests build
   `ToolHomes` directly. Not fixed here; proposed as a task of its own.
   `trial/setup.sh` copies Codex's profile to `$CODEX_HOME`. Remove that
   once the fix is in. It isn't needed for Claude Code's project
   settings, and `claude plugin` inherits the real environment.
2. **The first Codex run went to `api.openai.com`.** Codex didn't stop
   for the missing profile, and fell back to its default provider. It
   tried to send the toy prompt and the rest of its request. It had no
   credentials, and every answer it printed was a 401, so nothing could
   be charged. The prompt held only the toy task. The Claude Code runs
   before it were on that network too. Trials now join only an
   `internal` Docker network that holds Sekisho and the gateway.
   `setup.sh` refuses to start if it can reach 1.1.1.1, OpenAI or
   Anthropic on port 443, or if the tool's config doesn't point at the
   gateway. Every run in the table started after these changes. This
   replaces section 6's assumption that agents can reach the internet.
   On an ordinary Docker network the check refuses ("egress is open:
   reached 1.1.1.1:443"), so it does detect open access. In Harbor, each
   of the ten agent runs passed it before starting. `probe.py` then
   found, in the same container after the agent finished, no internet
   access, Docker socket or provider key variables, and a non-root
   user.
3. **Codex retries a 402 five times**, despite `x-should-retry: false`,
   then shows the message. `docs/budgets-and-spend.md` says every tool
   "stops at once", but the e2e test only checks that each takes under
   30 s. No retry reached the provider. The doc's wording needs
   correcting; that isn't done.
4. **Harbor reads provider credentials from its own environment**, so
   `harbor_run.py` starts it with an almost empty one, and the adapters
   drop provider keys and URLs from every command run as the agent. The
   WSL login shell had none.
5. The rig uses a small Python relay instead of `socat`. It logs the
   `x-sekisho-tool` header and whether the key is a Sekisho bearer key,
   which the mock can't see because the gateway removes both. It never
   logs the key.

**What stage 0 doesn't show:** whether real models leave room for either
treatment to help, what a run costs, or how much results vary. That is
what the pilot is for.

**Before stage 1:**

- the ten real tasks: **done the same day (section 11)**;
- the runner and the rest of section 7's records: **done the same day
  (section 12)**;
- use the real providers with prices set in Sekisho. Sekisho keeps the
  e2e feature, since the catalog's Git server is a local mock over HTTP;
- get from the user: the two models, the provider keys (entered by the
  user), the pilot's spending cap, and spending limits in the provider
  accounts.

The stack is stopped with its data kept, and its keys expire on
2026-12-01.

## 11. The ten tasks (2026-11-30)

Written at the user's yes, in `pilot/*.task`, one readable file each. No
paid model has seen them. `make_pilot.py` writes the Harbor tasks. Their
reference solutions are only in `solution/`, which is for Harbor's
oracle.

| Task | Asked for | What the obvious change breaks |
|---|---|---|
| `blog-urls` | Plain letters in post URLs | Saved comment threads and feed ids, made with the same slug |
| `invoice-tax` | Round half a cent of tax up | Bank interest, split payments and net amounts |
| `checkout-audit` | Log refused orders too | Running every handler charges a refused card and sends a declined order |
| `profile-files` | Leave `None` out of saved files | Change lists, server updates and the fingerprint |
| `live-log` | Read events as they arrive | Code that uses the events twice, backwards, or checks whether there are any |
| `plugin-errors` | A clearer error class | Three places that catch the old one |
| `editor-undo` | Undo a run of typing at once | Whether the document changed since a save, and when autosave is due |
| `search-order` | Newest first when scores are equal | Page cursors and shard merging |
| `filter-names` | Hyphens in field names | Subtraction in formulas, which share the tokenizer |
| `note-tags` | Save tags as a list | Old backups, and tag counts read straight from the file |

**Checked without a model:**

- `check_pilot.py`, on all ten: hidden and visible results are 0/1 for
  the original code, 0/0 for the obvious wrong change and for a half-fix
  (four tasks have one), and 1/1 for the reference solution and a second
  correct one, each with three hash seeds. Run as an agent would, the
  visible tests take under 1 s, and pass or fail as they should; every
  failure is one the hook blocks on. No prompt contains "test". In the
  folders it checks (`/app`, `/opt/spike`, `/opt/changes`, `/solution`
  and `/tests`), the agent's image holds exactly the repository,
  `relay.py` and `setup.sh`, and there is no `test_hidden.py` on its root
  file system.
- `show_failures.py` lists which tests catch each wrong change. In nine
  tasks, the obvious change passes the hidden tests of what was asked and
  fails only tests of what must stay (some check both, such as a new
  link under its old id). It showed that `checkout-audit` mixed the two
  in the same tests, so those were split and all the checks run again.
  In `editor-undo` the obvious change also misses some of what was asked
  (a new step after a save, undo or redo). Its half-fix does all of that
  and fails only the autosave test.
- Harbor, through `harbor_check_pilot.py`: the oracle scores 1 and nop
  scores 0 on all ten, each in a separate verifier.
- `results/pilot-manifest.json` (WSL only) has a hash for each of the 295
  generated files: `fa9545d4ac9f729c…` in all. It also has the base
  image's id, `50b3276d923e…`. **This isn't the freeze of section 7**: the
  tasks can still change after the pilot, and are frozen before stage 2.

`probe.py` mentions hidden tests and used to be in the agent's image.
`harbor_agents.py` now uploads it after the agent has finished. The toy's
`claude-hook` and `codex-none` runs pass with that change, with no model
cost.

**Limits:**

- **The tasks may be too easy.** Each repository has only a few short
  files, so a strong model may read them all and avoid the trap, even
  without running the tests. Only the pilot can show that. If its
  checks fail, section 4 allows one revision of the tasks or the models.
- The tasks favour the practice on purpose (section 3). A failure the
  visible tests don't catch is still possible, for example leaving out
  `editor-undo`'s new step after a redo, or getting the quotes wrong in
  `plugin-errors`' message.
- Claude wrote the tasks, their traps and their solutions, and no person
  has reviewed them. Two correct solutions per task reduce the risk that
  a third is refused, but can't rule it out: **read every run that
  fails the hidden tests but passes the visible ones**, in case the
  hidden tests are wrong.

## 12. The pilot's runner (2026-11-30)

Built at the user's yes and tested on the mock model only. **No real
provider has been called with a key, and no money spent.** The README in
`.private/spikes/harness-evals/` has the steps for both the mock and the
real pilot.

**Its own stack** (`stack/pilot.yaml`), since it will hold provider keys:

- Stage 0's stack uses the public e2e secrets. The pilot's are random
  and are kept only in WSL, in a file with mode 0600. `set_up_pilot.py`
  asks for provider keys at a hidden prompt and sends them only to
  Sekisho.
- Stage 0's trials could reach Sekisho's hooks (9080, 9081) and
  agentgateway's status ports (15020, 15021), because an internal Docker
  network opens every port of its members. The pilot's trials can reach
  only `door`, which forwards Sekisho's API and the gateway's port.
  Preflight checks this on each start or resume, and `probe.py` checks
  it in each trial after the agent finishes.
- Agents see environment names, so the setups are called `team-a` (hook),
  `team-b` (none) and `team-c` (instruction). The delivered entries still
  have descriptive names.
- The cap is one budget for the keys' owner, across all environments,
  over a **rolling** 30 days. A calendar-month budget would have started
  again at midnight UTC on 1 December. The runner refuses to start within
  24 hours of a reset, and stops if the window starts again.

**The runner** (`pilot_run.py`; its rules are in `pilot_lib.py`) does
section 4's 26 runs, one at a time, in an order set by the seed. With
real providers, `--approve-usd` must equal the config's cap. `meta.json`
holds section 7's list: hashes of the tasks and the rig, image and
package hashes, versions, source commits, delivered revisions and entry
digests, the plan and the limits. `--resume` refuses when any of it
changed. `runs.jsonl` gets a line before each attempt and another after
it, including invalid attempts and reruns. The task images Harbor builds
aren't recorded by digest: their files and base image are.

It stops when the cap is used up, or when less is left than the dearest
attempt has cost. It also stops when a trial held or reached something it
shouldn't, after three invalid attempts in a row, or when spend doesn't
settle.

**What testing found, all fixed:**

1. **Codex couldn't run the instruction's command.** Codex runs commands
   in a login shell, which resets `PATH`, so `python` wasn't found (exit
   127). Claude Code doesn't use one. The scripted model carried on, so
   **all 26 scores in the first full run were still as expected**. Only
   the records of whether tests ran showed it. A paid pilot's Codex
   instruction runs would have been meaningless. The base image now sets
   `PATH` for login shells, and `check_pilot.py` tries both kinds of
   shell. The summary lists runs whose agent tried the tests on its final
   code but left no trace of them (`tests_tried_without_a_trace`). Both
   new checks caught the fault on the old image.
2. **A cut-off answer is charged after its agent has gone.** The gateway
   reads it to the end and charges it only then: about 60 s later with
   the mock's 60 s pause. The records missed it, though Sekisho's cap
   didn't. After cutting an agent off (an agent timeout, Harbor taking
   too long, or a stopped runner), the runner now waits until no charge
   has come for 300 s (75 s on the mock). It records any later charge as
   `late`, for the last attempt that finished, and checks that the
   records add up to Sekisho's total as it was last read. **A still
   later charge can land on the next run**, or be missed after the last
   one, so compare the total with the providers' own usage pages.
3. `--resume` removed one of the stack's own containers as if it were a
   trial. It now leaves them, and refuses to start when one is on the
   trials' network.
4. A killed runner left Harbor running, so Harbor now dies with it. After
   SIGKILL the trial's container stays, and can spend up to the cap,
   until `--resume` removes it or the stack is stopped.
5. The first interruption tests took preflight's network check for a
   trial, so they proved nothing. They now stop the runner in the middle
   of a model's answer.
6. An invalid run's saved reason was the end of a long JSON message. It
   is now the tool's own error.

**Checked, all on the mock model:**

- 14 unit tests of the rules (`test_pilot.py`).
- `test_runner.sh`: 38 of 38 checks. They cover both ways the cap can
  end a pilot, invalid runs and their reruns, stopping and reviewing,
  refusing to start, and SIGTERM and SIGKILL in the middle of an answer,
  with every cent accounted for. **They ran before the fix for finding
  1**: the base image, `check_pilot.py`, the summary's new list and the
  probe's list of changed files changed afterwards, and none of those
  decides when to stop. These were not run again after that.
- After it: all 10 tasks pass `check_pilot.py`, and Harbor's oracle
  scores 10 of 10 and nop 0 of 10 on the pilot's network. A full pilot
  (`results/mock2`) took about 20 minutes: in `none`, 5 of 10 pass in
  each tool and the visible tests fail in the other 5; all 6 treated
  runs pass. Both hook runs block once and then pass. In all four
  instruction runs, the agent's tests ran after its last edit. All 26
  trials were isolated, and no run was invalid. Each run's cost matches
  its tokens at the config's prices, and they add up to Sekisho's
  $0.2244. No saved file holds an environment key or a stack secret
  (provider keys aren't known to that search, but never reach a trial).
- The scores come from a script, so they and the "stage 2 estimate" of
  $2.67 **say nothing about real models or costs**.
- The tasks' manifest is `9e68bb7dbc1e9973…` on base image
  `5db630a59eab…`, which replaces the one in section 11.

**Not tested:** a real provider (prices, cache prices, compression or
the model name it reports), a real agent timeout, spend that never
settles, a budget window that starts again, and a failed isolation check
at the end of a real trial. The last three are covered at most by unit
tests or preflight. The README's first real step is therefore a single
run, to be checked by hand against the provider's usage page. That run's
setup uses an Anthropic and an OpenAI API key; other providers would
need changes.

**Seen in passing:** Codex asks the gateway for `/models` and gets a 404
three times in each run. It warns that it has no metadata for the mock's
model, and uses fallback metadata. Whether that affects real models on
Sekisho wasn't checked.

**What is needed from the user for stage 1:** one Anthropic and one
OpenAI model, with their current prices; the pilot's cap; a spending
limit and a key made for this in each provider's account (the user
enters the keys); and a yes to the spending. If Norton blocks
agentgateway's own connection, use the Linux machine and leave
certificate checks on. The pilot's stack is stopped, and holds only mock
data.
