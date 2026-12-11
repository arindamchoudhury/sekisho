"""Stage 0 without Harbor: each cell in a container, with the config folders
and flags Harbor v0.26.0 uses, then the verifier. Run in WSL."""

import json
import os
import pathlib
import shutil
import subprocess
import sys
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
KEYS = json.loads((HERE / "keys.json").read_text())
MOCK = "http://127.0.0.1:18001"
OUT = HERE / "results" / "direct"

CLAUDE = (
    'printf "%s" "$PROMPT" | claude --verbose --output-format=stream-json '
    "--permission-mode=bypassPermissions --print"
)
CODEX = (
    "codex exec --dangerously-bypass-approvals-and-sandbox --skip-git-repo-check "
    "--model spike-gpt --json --enable unified_exec "
    '--profile sekisho-$SPIKE_ENV --trust -- "$PROMPT" < /dev/null'
)

# (name, tool, environment, scenario)
RUNS = [
    ("claude-none", "claude-code", "spike-none", "wrong-then-fix"),
    ("claude-instruction", "claude-code", "spike-instruction", "wrong-then-fix"),
    ("claude-hook", "claude-code", "spike-hook", "wrong-then-fix"),
    ("codex-none", "codex", "spike-none", "wrong-then-fix"),
    ("codex-instruction", "codex", "spike-instruction", "wrong-then-fix"),
    ("hook-correct", "claude-code", "spike-hook", "correct"),
    ("hook-stubborn", "claude-code", "spike-hook", "stubborn"),
    ("hook-pytest-error", "claude-code", "spike-hook", "pytest-error"),
    # The first call uses up spike-broke's budget.
    ("broke-claude", "claude-code", "spike-broke", "wrong-then-fix"),
    ("broke-codex", "codex", "spike-broke", "wrong-then-fix"),
]


def call(method, path):
    request = urllib.request.Request(MOCK + path, data=b"{}" if method == "POST" else None, method=method)
    return json.loads(urllib.request.urlopen(request, timeout=10).read())


def lines(path):
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def run(name, tool, env, scenario):
    out = OUT / name
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    image = f"sekisho-spike-task:{scenario}"
    prompt = (HERE / "tasks" / scenario / "instruction.md").read_text()
    if tool == "claude-code":
        config, command = "CLAUDE_CONFIG_DIR=/logs/agent/sessions", CLAUDE
    else:
        config, command = "CODEX_HOME=/tmp/codex-home", CODEX
    script = (
        f'export {config}; mkdir -p "${{{config.split("=")[0]}}}" && '
        "/bin/sh /opt/spike/setup.sh $SPIKE_ENV $SPIKE_TOOL && "
        f"{{ {command}; }} > /logs/agent/agent.txt 2>&1; echo $? > /logs/agent/exit.txt"
    )
    variables = {
        "SEKISHO_URL": "http://127.0.0.1:18080", "SEKISHO_KEY": KEYS[env]["token"],
        "SPIKE_ENV": env, "SPIKE_TOOL": tool, "PROMPT": prompt, "IS_SANDBOX": "1",
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
    }
    flags = [f for v in variables for f in ("-e", v)]  # values come from our environment
    box = f"spike-direct-{name}"
    subprocess.run(["docker", "rm", "-f", box], capture_output=True)
    call("POST", "/_reset")
    ran = subprocess.run(
        ["docker", "run", "--init", "--name", box, "--network", "sekisho-spike-trials", *flags, image,
         "timeout", "240", "sh", "-c", script],
        env={**os.environ, **variables}, capture_output=True, text=True,
    )
    (out / "setup.txt").write_text(ran.stdout + ran.stderr)
    seen = call("GET", "/_requests")
    (out / "requests.json").write_text(json.dumps(seen, indent=1))
    subprocess.run(["docker", "cp", f"{box}:/logs/agent", str(out / "agent")], capture_output=True)
    pack = subprocess.run(["docker", "cp", f"{box}:/app/shop", "-"], capture_output=True).stdout
    graded = subprocess.run(
        ["docker", "run", "--rm", "-i", "--network", "none", "sekisho-spike-toy-verifier", "sh", "-c",
         "mkdir /app && tar -xf - -C /app && /tests/test.sh && cat /logs/verifier/outcome.json"],
        input=pack, capture_output=True,
    ).stdout.decode()
    subprocess.run(["docker", "rm", "-f", box], capture_output=True)

    agent = out / "agent"
    relay = lines(agent / "relay.jsonl")
    calls = [r for r in relay if "/messages" in r["path"] or r["path"].endswith("/responses")]
    exit_code = (agent / "exit.txt").read_text().strip() if (agent / "exit.txt").exists() else "none"
    print(f"=== {name} ({env}, {scenario}) container={ran.returncode} agent={exit_code} verifier={graded.strip()}")
    print("   ", [(r.get("model"), r["action"], r.get("tool")) for r in seen])
    print("    instruction:", sorted({r.get("instruction") for r in seen}, key=str),
          "feedback:", [r.get("feedback_count") for r in seen],
          "provider key ok:", all(r.get("provider_key_ok") for r in seen),
          "leaks:", any(r.get("sekisho_key_reached_provider") or r.get("tool_header_reached_provider") for r in seen))
    print("    relay:", len(calls), "calls,", sorted({(r["x-sekisho-tool"], r["bearer_sek"]) for r in calls}, key=str))
    print("    hook:", [{k: h[k] for k in h if k != "blocks"} | {"blocks": h.get("blocks")} for h in lines(agent / "hook.jsonl")])
    if not seen or ran.returncode:
        print(ran.stdout[-1500:], ran.stderr[-800:])
        if (agent / "agent.txt").exists():
            print((agent / "agent.txt").read_text()[-1500:])


for scenario in sorted({r[3] for r in RUNS}):
    subprocess.run(
        ["docker", "build", "-q", "-t", f"sekisho-spike-task:{scenario}",
         str(HERE / "tasks" / scenario / "environment")],
        check=True, stdout=subprocess.DEVNULL,
    )
wanted = sys.argv[1:]
for r in RUNS:
    if not wanted or r[0] in wanted:
        run(*r)
