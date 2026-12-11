# Eval rig and pilot (throwaway, never in Git)

Scope and results: `../../research/spike-harness-evals.md` (section 10 has
stage 0's results, 11 the pilot's tasks, 12 its runner). This folder is
the source. It runs from `~/harness-evals` in WSL's `Ubuntu`, which
`sync.sh` fills from here. **Don't run `sync.sh` while a pilot is under
way**: if it changes any of the rig's files, the pilot can't be resumed.

| File | What it does |
|---|---|
| `install-harbor.sh` | Installs Harbor 0.26.0 in `~/harness-evals/venv` (the user runs it) |
| `stack/` | Both stacks, their setup scripts, the scripted model, the pilot's `door.py`, the trial base image |
| `catalog/` | The two treatments: an instruction, and a plugin with a Stop hook |
| `trial/` | What runs in a trial: egress check, relay, `sekisho use`, and afterwards `probe.py` |
| `harbor_agents.py` | Harbor's Claude Code and Codex, set up by `sekisho use` |
| **Stage 0** | |
| `toy/`, `make_tasks.py`, `check_task.sh` | The toy task, and a check of its verifier |
| `direct.py`, `harbor_run.py` | All stage 0's runs, without and through Harbor |
| `test_verdict.py` | Tests how a run is scored |
| **The pilot** | |
| `pilot/*.task`, `make_pilot.py` | The ten tasks, and what writes them for Harbor (`sync.sh` runs it) |
| `check_pilot.py` | Checks every task's right and wrong changes, prompt and image, and writes the manifest `pilot_run.py` needs (about 2 minutes). Run it after any change to the tasks or `trial/` |
| `show_failures.py` | Lists the tests that catch each wrong change. Run `check_pilot.py` first |
| `harbor_check_pilot.py` | Harbor's oracle and nop on every task (about 3 minutes; `venv/bin/python`). Needs the pilot's stack to have been started, for its network |
| `pilot-stack.sh` | Starts and stops the pilot's stack, and deletes a mock one |
| `pilot_run.py`, `pilot_lib.py` | The runner, and its rules |
| `test_pilot.py` | Tests those rules |
| `test_runner.sh` | Tests how the runner fails and stops. It **deletes the pilot's stack** and makes mock ones, and refuses if the stack isn't a mock |

Images: `sekisho-spike:aa5dd01` (Sekisho with the e2e feature),
`sekisho-spike-tools:aa5dd01` and `sekisho-spike-base:aa5dd01`.

The two stacks use the same ports as the e2e stack: run one at a time.

## The pilot on the mock model

In WSL, from `~/harness-evals`:

    ./pilot-stack.sh up-mock
    python3 stack/set_up_pilot.py pilot-config.mock.json
    python3 check_pilot.py
    venv/bin/python pilot_run.py mock1
    ./pilot-stack.sh reset-mock     # deletes the mock stack's data

A new pilot needs an unused budget, so a new stack.

## The pilot with real models (costs money)

1. In each provider's account, use a key made for this and set a spending
   limit. Sekisho's cap can be passed by a little: requests already
   running when it is reached still finish.
2. Delete the mock stack: `./pilot-stack.sh reset-mock`.
3. `cp pilot-config.example.json pilot-config.json`, then set the cap, the
   two models (the providers' own IDs) and their prices. Use the
   providers' current prices: a price that is too low makes the cap too
   high. `cache_read_price` and `cache_write_price` are optional.
4. `./pilot-stack.sh up`, without the scripted model.
5. `python3 stack/set_up_pilot.py pilot-config.json`, in your own
   terminal. It asks for the Anthropic and OpenAI keys at a hidden
   prompt. They go only to Sekisho on this machine, which encrypts them.
   Never put them in the config, a command or a chat. If it stops halfway,
   the stack may already hold a key, and `reset-mock` refuses: delete it
   with `docker compose --env-file pilot.env -f stack/pilot.yaml down -v`
   and go back to step 4.
6. `python3 check_pilot.py`
7. Try one run before the rest:
   `venv/bin/python pilot_run.py pilot1 --approve-usd <cap> --limit 1`,
   then read its line in `results/pilot1/runs.jsonl`. Check the model
   reported, the cost against the provider's own usage page, and
   `encodings`: if it isn't `["None"]`, the answers are compressed and the
   relay can't read the model's name.
8. `venv/bin/python pilot_run.py pilot1 --approve-usd <cap> --resume`
9. Afterwards: `pilot_run.py pilot1 --summary`, and read every run it
   lists under `read_these`. Revoke both provider keys, then delete the
   stack with the command in step 5.

The setup's keys last three days, and a run needs 12 hours left. The
budget's window is a rolling 30 days.

## Stage 0

    docker compose -f stack/compose.yaml up -d --wait
    python3 direct.py
    venv/bin/python harbor_run.py
    docker compose -f stack/compose.yaml down -v    # at the end

`provision.py` runs once on an empty stack. Its keys (`keys.json`, only in
WSL, mode 0600) expire a day after it runs; for new ones, `down -v`, `up`,
then run it again. Stage 0's stack uses the e2e fixtures' public test
secrets: **never put a real provider key in it**. Run `harbor_run.py` as
it is: it clears the environment Harbor starts with, so a provider key on
the machine can't reach a trial.
