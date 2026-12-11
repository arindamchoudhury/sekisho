"""Runs the pilot (stage 1), one run at a time. In WSL:

  venv/bin/python pilot_run.py NAME                    the mock
  venv/bin/python pilot_run.py NAME --approve-usd 20   real providers: must
                                                       be the config's cap
  ... --resume         go on with NAME, only if nothing it depends on changed
  ... --after-review   with --resume, after reading three invalid runs
  ... --limit N        stop after N attempts
  ... --plan           show what would run, and start nothing
  ... --summary        show NAME's results, and start nothing

Everything is in results/NAME/: meta.json (what it ran on), runs.jsonl (a
line when each attempt starts and another when it finishes, reruns and
invalid ones included), jobs/ (Harbor's files) and summary.json.

It stops on its own when the cap is used up or less is left than the
dearest run has cost, when a trial held or reached something it
shouldn't, after three invalid attempts in a row, when the budget's
window starts again, or when spend doesn't settle. Sekisho's budget also
refuses new requests at the cap. Requests already running finish, so
spend can go a little over it: set a limit at each provider too.

Ctrl+C stops the run under way and removes its container. After a kill
that can't be caught, the agent may go on until Sekisho's cap: use
--resume, which removes it first, or pilot-stack.sh stop.
"""

import argparse
import ctypes
import fcntl
import hashlib
import json
import os
import pathlib
import signal
import subprocess
import sys
import time
from datetime import datetime, timedelta, timezone
from decimal import Decimal

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "stack"))

import check_pilot  # noqa: E402
import pilot_lib as lib  # noqa: E402
import provision  # noqa: E402
import set_up_pilot  # noqa: E402
from harbor_run import HERE, lines, verdict  # noqa: E402

NETWORK = "sekisho-pilot-trials"
DOOR = "sekisho-pilot-door-1"
HARBOR = HERE / "venv/bin/harbor"
AGENTS = {
    "claude": ("harbor_agents:SekishoClaude", "anthropic"),
    "codex": ("harbor_agents:SekishoCodex", "openai"),
}
IMAGES = (
    "sekisho-spike:aa5dd01", "sekisho-spike-tools:aa5dd01", "sekisho-spike-base:aa5dd01",
    "cr.agentgateway.dev/agentgateway:v1.7.0", "ghcr.io/dexidp/dex:v2.46.1", "postgres:18",
)
RUN_SECONDS = 2400  # builds, the agent's 900 s and the verifier
MUST_BE_EMPTY = (
    "hidden_tests", "tests_folder", "docker_socket", "provider_variables",
    "plain_http_override", "reached", "reached_inside",
)

# From the trials' network: what must answer, and what must not.
DOOR_CHECK = """
import socket
def up(host, port):
    try:
        socket.create_connection((host, port), timeout=3).close()
        return True
    except OSError:
        return False
wanted = [("sekisho", 8080), ("agentgateway", 3000)]
closed = [("sekisho", 9080), ("sekisho", 9081), ("agentgateway", 15000),
          ("agentgateway", 15020), ("agentgateway", 15021), ("postgres", 5432),
          ("dex", 5556), ("dex", 5557), ("git", 8000), ("scripted", 8000),
          ("1.1.1.1", 443), ("api.openai.com", 443), ("api.anthropic.com", 443)]
print([t for t in wanted if not up(*t)], [t for t in closed if up(*t)])
"""


class Stop(Exception):
    """The pilot can't go on, for this reason."""


def now():
    return datetime.now(timezone.utc)


def output(*command, **options):
    ran = subprocess.run(command, capture_output=True, text=True, **options)
    if ran.returncode:
        raise Stop(f"{' '.join(command[:4])}: {ran.stderr.strip()[-400:]}")
    return ran.stdout.strip()


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


class Sekisho:
    """Reads Sekisho's API as the pilot's admin, whose token lasts an hour."""

    def __init__(self, budget):
        self._budget, self._token, self._since = budget, None, 0.0

    def get(self, path, token=None):
        if token is None:
            if self._token is None or time.monotonic() - self._since > 45 * 60:
                self._token, self._since = set_up_pilot.sign_in(), time.monotonic()
            token = self._token
        status, _, text = provision.send("GET", provision.ADMIN + path, token=token)
        if status != 200:
            raise Stop(f"Sekisho answered {status} for {path}")
        return json.loads(text)

    def budget(self):
        return self.get(f"/api/v1/budgets/{self._budget}/status")

    def settled(self, quiet=8):
        """The budget once its spend has stayed the same for `quiet`
        seconds. Sekisho can wait 5 s before it charges a cut-off stream."""
        limit = quiet * 5 + 80
        start = since = time.monotonic()
        last = self.budget()
        while time.monotonic() - since < quiet:
            if time.monotonic() - start > limit:
                raise Stop("spend keeps changing with no run under way")
            time.sleep(1)
            status = self.budget()
            if status["spent"] != last["spent"]:
                since = time.monotonic()
            last = status
        return last


def die_with_parent():
    """In Harbor's process: killed when this runner dies, however it dies,
    so that it can't start an agent later (Linux's PR_SET_PDEATHSIG)."""
    ctypes.CDLL(None).prctl(1, signal.SIGKILL)


def harbor_running():
    """The processes of a Harbor of ours that is still running."""
    found = []
    for entry in pathlib.Path("/proc").glob("[0-9]*/cmdline"):
        try:
            words = entry.read_bytes().split(b"\0")
        except OSError:
            continue
        if str(HARBOR).encode() in words[:2]:
            found.append(int(entry.parent.name))
    return found


def trial_containers():
    """The containers on the trials' network that aren't the stack's own.
    One of the stack's there by mistake is never removed as a trial:
    preflight refuses to start instead."""
    rows = output("docker", "ps", "-a", "--filter", f"network={NETWORK}",
                  "--format", '{{.ID}} {{.Label "com.docker.compose.project"}}')
    return [row.split()[0] for row in rows.splitlines()
            if row.split()[1:] != ["sekisho-pilot"]]


def remove_trials():
    """Removes trials that are left, so that no agent goes on spending."""
    left = trial_containers()
    if left:
        output("docker", "rm", "-f", *left)
        print(f"removed {len(left)} trial container(s)")


class Pilot:
    def __init__(self, args):
        self.setup = json.loads((HERE / "pilot-setup.json").read_text())
        self.config = self.setup["config"]
        self.mock = bool(self.config.get("mock"))
        self.cap = Decimal(self.config["cap_usd"])
        self.keys = json.loads((HERE / "pilot-keys.json").read_text())
        self.sekisho = Sekisho(self.setup["budget"])
        self.out = HERE / "results" / args.name
        self.log = self.out / "runs.jsonl"
        self.plan = lib.make_plan(
            [p.name for p in check_pilot.TASKS.iterdir()], self.config["seed"])
        self.records = []
        if self.log.exists():
            self.records = [json.loads(line) for line in self.log.read_text().splitlines()]

    def record(self, event, **facts):
        """Adds a record, on disk before anything else happens."""
        entry = {"event": event, "at": now().isoformat(), **facts}
        with open(self.log, "a") as f:
            f.write(json.dumps(entry) + "\n")
            f.flush()
            os.fsync(f.fileno())
        self.records.append(entry)

    def describe(self):
        """All that results depend on. --resume refuses when it changed."""
        tasks = check_pilot.current()
        if not check_pilot.MANIFEST.exists() or tasks != json.loads(
                check_pilot.MANIFEST.read_text()):
            raise Stop("the tasks aren't the ones check_pilot.py last checked: run it")
        rig = sorted(
            p for p in [*HERE.glob("*.py"), *HERE.glob("*.sh"), *HERE.glob("stack/*"),
                        *HERE.glob("trial/*"), *HERE.glob("catalog/**/*")]
            if p.is_file() and "__pycache__" not in p.parts)
        delivered = {}
        for setup, env in self.setup["environments"].items():
            document = self.sekisho.get(
                f"/api/v1/me/environments/{env}/delivery", self.keys[env]["token"])
            delivered[env] = {"revision": document["revision"], "entries": [
                {k: e[k] for k in ("kind", "source", "name", "commit", "digest")}
                for e in document["entries"]]}
            if len(delivered[env]["entries"]) != (setup != "none"):
                raise Stop(f"{setup} ({env}) delivers {delivered[env]['entries']}")
        return {
            "config": self.config,
            "environments": self.setup["environments"],
            "source_commits": self.setup["commits"],
            "delivered": delivered,
            "budget_resets_at": self.sekisho.budget()["resets_at"],
            "plan": self.plan,
            "limits": {"attempts": lib.ATTEMPTS, "run_seconds": RUN_SECONDS,
                       "agent_seconds": 900, "verifier_seconds": 120},
            "tasks_sha256": tasks["sha256"],
            "rig": {p.relative_to(HERE).as_posix(): sha256(p) for p in rig},
            "sekisho_commit": output(
                "docker", "image", "inspect", IMAGES[0], "--format",
                '{{index .Config.Labels "sekisho.commit"}}'),
            "images": {name: output("docker", "image", "inspect", name, "--format", "{{.Id}}")
                       for name in IMAGES},
            "harbor": output(str(HARBOR), "--version",
                             env={**os.environ, "HARBOR_TELEMETRY": "0"}),
            "harbor_packages_sha256": sha256(HERE / "harbor-freeze.txt"),
            "docker": output("docker", "version", "--format", "{{.Server.Version}}"),
        }

    def preflight(self, fresh):
        """Refuses to start unless the cap, the keys and the isolation hold."""
        if trial_containers():
            raise Stop("a trial is already running")
        status = self.sekisho.budget()
        if Decimal(status["budget"]["limit"]) != self.cap:
            raise Stop("the budget's limit isn't the config's cap")
        if status["budget"]["calendar"]:
            raise Stop("the budget starts again with each month")
        if fresh and Decimal(status["spent"]) != 0:
            raise Stop(f"${status['spent']} of the cap is spent already: use a new stack")
        for what, when, hours in (
            ("the budget starts again", status["resets_at"], 24),
            ("the keys expire", self.setup["keys_expire"], 12),
        ):
            if datetime.fromisoformat(when.replace("Z", "+00:00")) - now() < timedelta(hours=hours):
                raise Stop(f"{what} within {hours} hours")
        members = output("docker", "network", "inspect", NETWORK, "--format",
                         "{{.Internal}} {{range .Containers}}{{.Name}} {{end}}").split()
        if members != ["true", DOOR]:
            raise Stop(f"{NETWORK} should be internal, with only its door: {members}")
        reached = output("docker", "run", "--rm", "-i", "--network", NETWORK,
                         check_pilot.BASE, "python", "-", input=DOOR_CHECK)
        if reached != "[] []":
            raise Stop(f"from a trial, [can't reach] [can reach, but shouldn't]: {reached}")

    def recover(self):
        """Closes attempts a killed runner left open: they count, and so
        does what they cost."""
        remove_trials()
        for start in lib.interrupted(self.records):
            spent = self.spent(cut_off=True)
            self.record("finished", **self.outcome(
                start, "invalid", "the runner was stopped during this run",
                spent - Decimal(start["spent_before"]), spent_after=str(spent)))

    def spent(self, cut_off=False):
        """Sekisho's total, once settled. After an agent was cut off, the
        gateway still reads the answer to its end and charges it only then,
        so this waits longer."""
        quiet = self.config.get("cut_off_quiet_seconds", 300) if cut_off else 8
        status = self.sekisho.settled(quiet)
        if status["resets_at"] != self.meta["budget_resets_at"]:
            raise Stop("the budget's window has started again: costs can't be told apart")
        return Decimal(status["spent"])

    def catch_up(self):
        """Records what was charged since the last attempt finished, as
        that attempt's. Returns Sekisho's total."""
        spent, known = self.spent(), lib.last_spent(self.records)
        if spent != known:
            done = lib.finished(self.records)
            if not done:
                raise Stop(f"${spent} was spent before the first run")
            last = {k: done[-1][k] for k in ("order", "attempt")}
            self.record("late", **last, cost_usd=str(spent - known), spent_after=str(spent))
            print(f"${spent - known} came late, for {last['order']}.{last['attempt']}")
        return spent

    def outcome(self, start, result, reason, cost, **facts):
        run = {k: start[k] for k in ("order", "attempt", "tool", "setup", "task", "repeat")}
        return {**run, "result": result, "reason": reason, "cost_usd": str(cost),
                "visible": None, "isolated": None, **facts}

    def attempt(self, run, number, before):
        """One attempt. `before` is Sekisho's settled total."""
        agent, provider = AGENTS[run["tool"]]
        model = self.config[run["tool"]]["model"]
        env = self.setup["environments"][run["setup"]]
        name = f"{run['order']:02}-{run['tool']}-{run['setup']}-{run['task']}-{number}"
        job = self.out / "jobs" / name
        self.record("started", **run, attempt=number, job=name, spent_before=str(before))
        start = self.records[-1]

        command = [
            str(HARBOR), "run", "-p", str(check_pilot.TASKS / run["task"]),
            "--agent", agent, "-m", f"{provider}/{model}", "--ak", "skip_install=true",
            "--jobs-dir", str(job.parent), "--job-name", name, "-k", "1", "-n", "1",
            "--max-retries", "0", "--skip-credential-checks", "--yes",
        ]
        # Nothing else from this machine's environment, provider keys least
        # of all.
        clean = {
            "HOME": os.environ["HOME"], "LANG": "C.UTF-8", "HARBOR_TELEMETRY": "0",
            "PATH": f"{HERE}/venv/bin:/usr/local/bin:/usr/bin:/bin",
            "PYTHONPATH": str(HERE), "SPIKE_ENV": env, "SPIKE_KEYS": "pilot-keys.json",
        }
        began, problem = time.monotonic(), None
        harbor_log = self.out / f"{name}.log"
        with open(harbor_log, "w") as log:
            harbor = subprocess.Popen(
                command, env=clean, cwd=HERE, stdin=subprocess.DEVNULL,
                stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                preexec_fn=die_with_parent)
            try:
                harbor.wait(timeout=RUN_SECONDS)
            except subprocess.TimeoutExpired:
                problem = f"Harbor took over {RUN_SECONDS} s"
            finally:
                # However it ended: no Harbor and no agent goes on.
                if harbor.poll() is None:
                    os.killpg(harbor.pid, signal.SIGKILL)
                    harbor.wait()
                remove_trials()
        seconds = round(time.monotonic() - began, 1)
        # Read first: this says whether the agent was cut off, and so how
        # long its charges can take.
        result = self.read(start, job, problem, Decimal(0), seconds, model)
        cut_off = problem is not None or result.get("exception") == "AgentTimeoutError"
        spent = self.spent(cut_off)
        self.record("finished", **{
            **result, "cost_usd": str(spent - before), "spent_after": str(spent)})
        return self.records[-1]

    def read(self, start, job, problem, cost, seconds, model):
        """What a run's files say. An unreadable one makes it invalid: its
        cost is recorded either way."""
        try:
            return self.read_files(start, job, problem, cost, seconds, model)
        except (OSError, ValueError, KeyError, TypeError) as e:
            return self.outcome(start, "invalid", f"unreadable results: {e!r}"[:400], cost,
                                seconds=seconds)

    def read_files(self, start, job, problem, cost, seconds, model):
        trials = [r for r in (json.loads(p.read_text()) for p in job.rglob("result.json"))
                  if r.get("trial_name")]
        trial = trials[0] if len(trials) == 1 else {}
        error = trial.get("exception_info") or {}
        score = verdict(trials)
        outcomes, probes = lines(job, "outcome.json"), lines(job, "probe.json")
        seen = outcomes[0] if len(outcomes) == 1 else {}
        probe = probes[0] if len(probes) == 1 else None
        isolated = None if probe is None else (
            probe["user"] != 0 and not any(probe[k] for k in MUST_BE_EMPTY))

        if problem:
            result, reason = "invalid", problem
        elif score == "invalid":
            said = lib.explain(error.get("exception_message") or "")
            result = "invalid"
            reason = f"{error.get('exception_type') or f'{len(trials)} trials, no grade'}: {said}"
        elif probe is None:
            result, reason = "invalid", "no probe: nothing shows the trial was isolated"
        elif not isolated:
            result, reason = "invalid", f"not isolated: {probe}"
        else:
            result = "pass" if score == 1 else "fail"
            reason = error.get("exception_type")

        hook, answers = lines(job, "hook.jsonl"), lines(job, "responses.jsonl")
        calls = [r for r in lines(job, "relay.jsonl")
                 if "/messages" in r["path"] or r["path"].endswith("/responses")]
        commands = [at for p in job.rglob("trajectory.json")
                    for at in lib.test_commands(json.loads(p.read_text()))]
        used = trial.get("agent_result") or {}
        timing = trial.get("agent_execution") or {}
        agent_seconds = None
        if timing.get("started_at") and timing.get("finished_at"):
            ends = [datetime.fromisoformat(timing[k].replace("Z", "+00:00"))
                    for k in ("started_at", "finished_at")]
            agent_seconds = round((ends[1] - ends[0]).total_seconds(), 1)
        files = {name: next(job.rglob(name), None) for name in ("delivered.txt", "versions.txt")}
        return self.outcome(
            start, result, reason, cost,
            hidden=seen.get("hidden"), visible=seen.get("visible"), isolated=isolated,
            exception=error.get("exception_type"),
            seconds=seconds, agent_seconds=agent_seconds,
            tokens={k: used.get(f"n_{k}_tokens") for k in ("input", "cache", "output")},
            model_requested=model,
            models_reported=sorted({a["model"] for a in answers if "model" in a}),
            model_calls=len(calls),
            statuses=[a["status"] for a in answers if "status" in a],
            encodings=sorted({str(a["encoding"]) for a in answers if "status" in a}),
            tool_headers=sorted({str(c["x-sekisho-tool"]) for c in calls}),
            all_bearer_sek=all(c["bearer_sek"] for c in calls),
            hook=[{k: h.get(k) for k in ("decision", "blocks", "reason")} for h in hook],
            agent_test_commands=len(commands),
            tests_after_last_edit=(
                lib.tests_after_last_edit(probe, hook, commands) if probe else None),
            changed=probe["changed"] if probe else None,
            delivered_sha256=sha256(files["delivered.txt"]) if files["delivered.txt"] else None,
            versions=(files["versions.txt"].read_text().splitlines()
                      if files["versions.txt"] else None),
        )

    def summary(self):
        summary = lib.summarize(self.plan, self.records)
        (self.out / "summary.json").write_text(json.dumps(summary, indent=1))
        return summary

    def leaked(self):
        """Saved files that hold a key of ours or a secret of the stack.
        Provider keys aren't known here, and never reach a trial."""
        known = [k["token"] for k in self.keys.values()]
        known += set_up_pilot.secrets_from_env().values()
        return [str(p.relative_to(self.out)) for p in self.out.rglob("*") if p.is_file()
                and any(value.encode() in p.read_bytes() for value in known)]


def show(pilot):
    summary = pilot.summary()
    print(json.dumps(summary, indent=1))
    leaks = pilot.leaked()
    print("keys or secrets in saved files:", leaks or "none")
    adds_up = Decimal(summary["cost_usd"]) == Decimal(summary["sekisho_total_usd"])
    if not adds_up:
        print("THE RECORDS DON'T ADD UP TO SEKISHO'S TOTAL")
    return adds_up and not leaks


def run(pilot, args):
    fresh = not pilot.out.exists()
    if fresh == args.resume:
        raise Stop(f"{pilot.out.name} " + (
            "doesn't exist: leave out --resume" if fresh else "exists: use --resume"))
    if not pilot.mock and (args.approve_usd is None or args.approve_usd != pilot.cap):
        raise Stop(f"this spends real money: --approve-usd must be the cap, {pilot.cap}")
    if harbor_running():
        raise Stop(f"Harbor is still running: {harbor_running()}")
    if not fresh:
        # Before anything can fail: an agent of a killed run may be spending.
        remove_trials()

    meta = pilot.describe()
    pilot.preflight(fresh)
    if fresh:
        pilot.out.mkdir(parents=True)
        (pilot.out / "meta.json").write_text(json.dumps(meta, indent=1))
    else:
        saved = json.loads((pilot.out / "meta.json").read_text())
        changed = sorted(k for k in meta.keys() | saved.keys() if meta.get(k) != saved.get(k))
        if changed:
            raise Stop(f"can't resume: {', '.join(changed)} changed")
    pilot.meta = meta
    pilot.recover()
    if args.after_review:
        pilot.record("reviewed")

    done = 0
    while (step := lib.next_run(pilot.plan, pilot.records)) is not None:
        spent = pilot.catch_up()
        reason = lib.stop_reason(pilot.records, spent, pilot.cap)
        if reason:
            raise Stop(reason)
        if done == args.limit:
            print(f"stopped after {done} attempt(s), as asked")
            return
        item, number = step
        result = pilot.attempt(item, number, spent)
        done += 1
        print(f"{item['order']:2}/{len(pilot.plan)}.{number} {item['tool']:6} {item['setup']:11} "
              f"{item['task']:14} {result['result']:7} ${result['cost_usd']} "
              f"{result.get('seconds')} s" + (f"  {result['reason']}"[:160]
                                             if result["result"] == "invalid" else ""),
              flush=True)
    pilot.catch_up()
    # The last run may have been the one that wasn't isolated.
    if any(r["isolated"] is False for r in lib.finished(pilot.records)):
        raise Stop("a trial held or reached something it shouldn't")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("name")
    parser.add_argument("--approve-usd", type=Decimal)
    parser.add_argument("--limit", type=int)
    for flag in ("--resume", "--after-review", "--plan", "--summary"):
        parser.add_argument(flag, action="store_true")
    args = parser.parse_args()
    if not args.name.replace("-", "").isalnum():
        parser.error("NAME is letters, digits and hyphens")
    if args.after_review and not args.resume:
        parser.error("--after-review needs --resume")

    def interrupt(*_):
        raise KeyboardInterrupt

    for caught in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(caught, interrupt)

    pilot = Pilot(args)
    if args.plan:
        for item in pilot.plan:
            print(f"{item['order']:2} {item['tool']:6} {item['setup']:11} {item['task']}")
        return 0
    if args.summary:
        return 0 if show(pilot) else 1

    with open(HERE / ".pilot.lock", "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit("another pilot_run.py is running")
        code = 0
        try:
            run(pilot, args)
        except Stop as stop:
            print(f"STOPPED: {stop}")
            code = 3
        except KeyboardInterrupt:
            print("INTERRUPTED: use --resume to go on")
            code = 130
        if pilot.log.exists() and not show(pilot):
            code = code or 1
        return code


if __name__ == "__main__":
    sys.exit(main())
