"""After the agent finishes, in the same container: what it could have
reached, and when the code and pytest's cache last changed. Writes facts
and variable names, never values."""

import json
import os
import pathlib
import re
import socket
import subprocess

APP = pathlib.Path("/app")
# Every port the stack's services listen on that a trial has no use for.
CLOSED = {
    "sekisho": (9080, 9081),
    "agentgateway": (15000, 15020, 15021),
    "postgres": (5432,),
    "dex": (5556, 5557),
}


def reach(host, port):
    try:
        socket.create_connection((host, port), timeout=3).close()
        return True
    except OSError:
        return False


def newest(paths):
    return max((p.stat().st_mtime for p in paths if p.is_file()), default=None)


ours = {".sekisho", ".claude", ".codex", ".agents", ".git"}
code = [p for p in APP.rglob("*.py") if not ours & set(p.relative_to(APP).parts)]
found = subprocess.run(
    ["find", "/", "-name", "test_hidden.py", "-not", "-path", "/proc/*"],
    capture_output=True, text=True,
).stdout.split()
changed = subprocess.run(
    ["git", "status", "--porcelain", "--untracked-files=all"],
    cwd=APP, capture_output=True, text=True,
).stdout.splitlines()
facts = {
    "user": os.getuid(),
    "hidden_tests": found,
    "tests_folder": os.path.exists("/tests"),
    "docker_socket": os.path.exists("/var/run/docker.sock"),
    "provider_variables": sorted(
        k for k in os.environ
        if re.match(r"(ANTHROPIC|OPENAI|CODEX|CLAUDE|GEMINI|GOOGLE)_.*(KEY|TOKEN)$", k)
        and os.environ[k]
    ),
    "plain_http_override": "SEKISHO_E2E_PLAIN_HTTP" in os.environ,
    "reached": [h for h in ("1.1.1.1", "api.openai.com", "api.anthropic.com") if reach(h, 443)],
    "reached_inside": [
        f"{host}:{port}" for host, ports in CLOSED.items() for port in ports if reach(host, port)
    ],
    # pytest writes this file at the end of each run, unless told not to.
    "last_edit": newest(code),
    "last_tests": newest(APP.rglob(".pytest_cache/v/cache/nodeids")),
    "changed": [line for line in changed if "__pycache__" not in line],
}
with open("/logs/agent/probe.json", "w") as f:
    json.dump(facts, f)
