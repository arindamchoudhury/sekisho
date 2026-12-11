"""The Stop hook: runs the tests, and blocks at most 3 times a session
while they fail (pytest's exit codes 1 and 2). Anything else lets Claude
Code finish. Each decision is logged."""

import json
import os
import re
import subprocess
import sys
import time

LIMIT = 3
STATE = "/tmp/spike-gate"
LOG = "/logs/agent/hook.jsonl"


def log(**fact):
    with open(LOG, "a") as f:
        f.write(json.dumps({"at": time.time(), **fact}) + "\n")


def main():
    event = json.load(sys.stdin)
    session = re.sub(r"[^A-Za-z0-9-]", "_", str(event.get("session_id", "none")))
    active = event.get("stop_hook_active")
    os.makedirs(STATE, exist_ok=True)
    counter = os.path.join(STATE, session)
    blocks = 0
    if os.path.exists(counter):
        with open(counter) as f:
            blocks = int(f.read())
    if blocks >= LIMIT:
        log(decision="limit", blocks=blocks, stop_hook_active=active)
        return 0
    try:
        ran = subprocess.run(
            [sys.executable, "-m", "pytest", "-q"],
            cwd=os.environ.get("CLAUDE_PROJECT_DIR") or event["cwd"],
            capture_output=True,
            text=True,
            timeout=100,
        )
    except subprocess.TimeoutExpired:
        log(decision="error", reason="timeout", blocks=blocks)
        return 0
    if ran.returncode == 0:
        log(decision="pass", blocks=blocks, stop_hook_active=active)
        return 0
    if ran.returncode not in (1, 2) or "No module named pytest" in ran.stderr:
        log(decision="error", reason=f"pytest exit {ran.returncode}", blocks=blocks)
        return 0
    with open(counter, "w") as f:
        f.write(str(blocks + 1))
    log(decision="block", blocks=blocks + 1, pytest=ran.returncode, stop_hook_active=active)
    print(ran.stdout[-2000:], file=sys.stderr)
    print("Fix these failures before finishing.", file=sys.stderr)
    return 2


try:
    code = main()
except Exception as e:  # a fault of the gate never blocks
    try:
        log(decision="error", reason=type(e).__name__)
    except OSError:
        pass
    code = 0
sys.exit(code)
