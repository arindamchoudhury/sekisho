"""Stage 0 through Harbor: the same runs as direct.py, with Harbor's oracle
first (the reference change, no agent). Run in WSL with the venv's Python:

  ~/harness-evals/venv/bin/python ~/harness-evals/harbor_run.py [run...]

Harbor gets an almost empty environment, so no provider key on this
machine can reach a trial, and its telemetry is off.
"""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
JOBS = HERE / "jobs"
MOCK = "http://127.0.0.1:18001"
CLAUDE = ("harbor_agents:SekishoClaude", "anthropic/spike-claude")
CODEX = ("harbor_agents:SekishoCodex", "openai/spike-gpt")

# name: (agent and model, environment, scenario, expected reward)
RUNS = {
    "oracle": (("oracle", None), "spike-none", "correct", 1),
    "claude-none": (CLAUDE, "spike-none", "wrong-then-fix", 0),
    "claude-instruction": (CLAUDE, "spike-instruction", "wrong-then-fix", 0),
    "claude-hook": (CLAUDE, "spike-hook", "wrong-then-fix", 1),
    "codex-none": (CODEX, "spike-none", "wrong-then-fix", 0),
    "codex-instruction": (CODEX, "spike-instruction", "wrong-then-fix", 0),
    "hook-correct": (CLAUDE, "spike-hook", "correct", 1),
    "hook-stubborn": (CLAUDE, "spike-hook", "stubborn", 0),
    "hook-pytest-error": (CLAUDE, "spike-hook", "pytest-error", 0),
    "broke-claude": (CLAUDE, "spike-broke", "wrong-then-fix", "invalid"),
    "broke-codex": (CODEX, "spike-broke", "wrong-then-fix", "invalid"),
}


def call(method, path):
    data = b"{}" if method == "POST" else None
    request = urllib.request.Request(MOCK + path, data=data, method=method)
    return json.loads(urllib.request.urlopen(request, timeout=10).read())


def lines(job, name):
    return [
        json.loads(line)
        for path in sorted(job.rglob(name))
        for line in path.read_text().splitlines()
        if line.strip()
    ]


def verdict(trials):
    """What a run counts as, from Harbor's own records only, never from
    text an agent could print. Harbor gives a failed run reward 0, so the
    exception comes first: the agent's time running out is a failed task,
    and any other error (a 402, a provider or rig fault) is invalid."""
    if len(trials) != 1:
        return "invalid"
    error = (trials[0].get("exception_info") or {}).get("exception_type")
    if error == "AgentTimeoutError":
        return 0
    if error:
        return "invalid"
    rewards = (trials[0].get("verifier_result") or {}).get("rewards") or {}
    return rewards.get("reward", "invalid")


def probe_ok(name, job):
    """The live container held and reached nothing it shouldn't have."""
    if name == "oracle":
        return True
    facts = lines(job, "probe.json")
    bad = ("hidden_tests", "tests_folder", "docker_socket", "provider_variables",
           "plain_http_override", "reached")
    return len(facts) == 1 and facts[0]["user"] != 0 and not any(facts[0][k] for k in bad)


def run(name):
    (agent, model), env, scenario, expected = RUNS[name]
    job = JOBS / name
    shutil.rmtree(job, ignore_errors=True)
    command = [
        str(HERE / "venv/bin/harbor"), "run", "-p", str(HERE / "tasks" / scenario),
        "--agent", agent, "--jobs-dir", str(JOBS), "--job-name", name,
        "-k", "1", "-n", "1", "--max-retries", "0", "--skip-credential-checks", "--yes",
    ]
    if model:
        command += ["-m", model, "--ak", "skip_install=true"]
    clean = {
        "HOME": os.environ["HOME"], "PATH": f"{HERE}/venv/bin:/usr/local/bin:/usr/bin:/bin",
        "LANG": "C.UTF-8", "HARBOR_TELEMETRY": "0", "PYTHONPATH": str(HERE), "SPIKE_ENV": env,
    }
    call("POST", "/_reset")
    ran = subprocess.run(command, env=clean, cwd=HERE, stdin=subprocess.DEVNULL,
                         capture_output=True, text=True, timeout=900)
    seen = call("GET", "/_requests")
    if job.exists():
        (job / "spike-requests.json").write_text(json.dumps(seen, indent=1))
        (job / "spike-harbor.log").write_text(ran.stdout + ran.stderr)
    trials = [r for r in (json.loads(p.read_text()) for p in job.rglob("result.json"))
              if r.get("trial_name")]
    got = verdict(trials)
    isolated = probe_ok(name, job)
    ok = got == expected and isolated
    print(f"    probe: {'ok' if isolated else 'FAILED'}", lines(job, "probe.json"))
    print(f"=== {name}: {'ok' if ok else 'UNEXPECTED'}: {got}, expected {expected} "
          f"({env}, {scenario}; harbor exit {ran.returncode})")
    print("   ", [(r.get("model"), r["action"], r.get("tool")) for r in seen])
    print("    instruction:", sorted({r.get("instruction") for r in seen}, key=str),
          "feedback:", [r.get("feedback_count") for r in seen],
          "leaks:", any(r.get("sekisho_key_reached_provider") for r in seen),
          "provider key ok:", all(r.get("provider_key_ok") for r in seen))
    calls = [r for r in lines(job, "relay.jsonl") if "/messages" in r["path"] or r["path"].endswith("/responses")]
    print("    relay:", len(calls), "calls,",
          sorted({(r["x-sekisho-tool"], r["bearer_sek"]) for r in calls}, key=str))
    print("    hook:", [(h["decision"], h.get("blocks")) for h in lines(job, "hook.jsonl")])
    print("    outcome:", [p.read_text().strip() for p in job.rglob("outcome.json")])
    for path in job.rglob("result.json"):
        result = json.loads(path.read_text())
        if result.get("trial_name"):
            agent_result = result.get("agent_result") or {}
            print("    tokens:", agent_result.get("n_input_tokens"), agent_result.get("n_output_tokens"),
                  "verifier:", result.get("verifier_environment_mode"),
                  "exception:", (result.get("exception_info") or {}).get("exception_type"))
    if not ok:
        print((ran.stdout + ran.stderr)[-2500:])
    return ok


def keys_in(folder):
    tokens = [k["token"].encode() for k in json.loads((HERE / "keys.json").read_text()).values()]
    return [str(p.relative_to(HERE)) for p in folder.rglob("*")
            if p.is_file() and any(t in p.read_bytes() for t in tokens)]


if __name__ == "__main__":
    wanted = sys.argv[1:] or list(RUNS)
    results = {name: run(name) for name in wanted}
    found = keys_in(JOBS)
    print("keys in saved files:", found or "none")
    print(sum(results.values()), "of", len(results), "as expected")
    sys.exit(0 if all(results.values()) and not found else 1)
