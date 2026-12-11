"""Checks the real tasks with no agent, model or network. For each task:

  - the prompt doesn't mention tests;
  - the agent's image holds the repository and the rig's own files, and no
    hidden tests, answers or probe;
  - hidden and visible results: 0/1 for the original code, 0/0 for `wrong`
    and `partial`, 1/1 for `right` and `alt` (twice more with other hash
    seeds);
  - the visible tests, run as the hook and the instruction say, pass on
    the original and correct code, fail (exit code 1 or 2, which the hook
    blocks on) on the wrong code, and take under 30 s;
  - their command works in a plain shell and in a login shell.

Writes results/pilot-manifest.json: a hash for every task file, and the
image the tasks are built on. Run in WSL, after make_pilot.py. `python3
check_pilot.py [task...]` checks only some and writes no manifest.
"""

import hashlib
import io
import json
import pathlib
import re
import subprocess
import sys
import tarfile

HERE = pathlib.Path(__file__).resolve().parent
TASKS, CHECK = HERE / "pilot-tasks", HERE / "pilot-check"
BASE = "sekisho-spike-base:aa5dd01"
EXPECTED = {
    "unchanged": (0, 1), "wrong": (0, 0), "partial": (0, 0), "right": (1, 1), "alt": (1, 1),
}
RIG = {"/opt/spike/relay.py", "/opt/spike/setup.sh"}

# Puts a change in /app, runs the tests as an agent would, and gives back
# /app with how that went.
AGENT = """tar -xf - -C /app && cd /app && python - <<'E'
import json, subprocess, sys, time
start = time.monotonic()
ran = subprocess.run([sys.executable, "-m", "pytest", "-q"], capture_output=True, text=True)
with open("/tmp/ran.json", "w") as f:
    json.dump({"code": ran.returncode, "seconds": time.monotonic() - start,
               "output": ran.stdout[-1500:]}, f)
E
cp /tmp/ran.json /app/.ran.json
tar -C /app --exclude=.git --exclude=__pycache__ --exclude=.pytest_cache -cf - ."""

VERIFY = """mkdir /app && tar -xf - -C /app && rm -f /app/.ran.json && /tests/test.sh \
&& cat /logs/verifier/outcome.json && tail -n 25 /logs/verifier/hidden.txt"""


def docker(*args, data=None):
    ran = subprocess.run(["docker", *args], input=data, capture_output=True)
    assert ran.returncode == 0, (args, ran.stderr.decode()[-1500:])
    return ran.stdout


def tar_of(folder):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w") as tar:
        for path in sorted(folder.rglob("*")) if folder.exists() else []:
            if path.is_file():
                tar.add(path, arcname=path.relative_to(folder).as_posix())
    return out.getvalue()


def verify(image, app, seed="0"):
    out = docker("run", "--rm", "-i", "--network", "none", "-e", f"PYTHONHASHSEED={seed}",
                 image, "sh", "-c", VERIFY, data=app).decode()
    first, _, rest = out.partition("\n")
    outcome = json.loads(first)
    return (outcome["hidden"], outcome["visible"]), rest


def check(name):
    problems, task = [], TASKS / name
    prompt = (task / "instruction.md").read_text(encoding="utf-8")
    if re.search(r"test", prompt, re.I):
        problems.append("the prompt mentions tests")

    agent, verifier = f"sekisho-pilot-{name}", f"sekisho-pilot-{name}-verifier"
    docker("build", "-q", "-t", agent, str(task / "environment"))
    docker("build", "-q", "-t", verifier, str(task / "tests"))

    found = set(docker(
        "run", "--rm", "--network", "none", agent, "sh", "-c",
        "find /app /opt/spike /opt/changes /solution /tests -type f -not -path '/app/.git/*'"
        " 2>/dev/null; find / -xdev -name test_hidden.py 2>/dev/null; true",
    ).decode().split())
    repo = task / "environment" / "repo"
    wanted = RIG | {f"/app/{p.relative_to(repo).as_posix()}" for p in repo.rglob("*") if p.is_file()}
    if found != wanted:
        problems.append(f"the agent's image differs: {sorted(found ^ wanted)}")

    # Codex runs commands in a login shell, which sets PATH afresh; Claude
    # Code doesn't. The tests must run the same way in both.
    for shell in ("-c", "-lc"):
        ran = subprocess.run(
            ["docker", "run", "--rm", "--network", "none", agent,
             "bash", shell, "cd /app && python -m pytest -q"], capture_output=True, text=True)
        if ran.returncode:
            problems.append(f"`bash {shell}` can't run the tests: {ran.stdout}{ran.stderr}")

    shown, slowest = [], 0.0
    for change, expected in EXPECTED.items():
        folder = CHECK / name / change
        if change != "unchanged" and not folder.exists():
            if change != "partial":
                problems.append(f"no {change} change")
            continue
        app = docker("run", "--rm", "-i", "--network", "none", agent, "sh", "-c", AGENT,
                     data=tar_of(folder))
        with tarfile.open(fileobj=io.BytesIO(app)) as tar:
            ran = json.load(tar.extractfile("./.ran.json"))
        slowest = max(slowest, ran["seconds"])
        for seed in ("0", "1", "2") if expected == (1, 1) else ("0",):
            got, output = verify(verifier, app, seed)
            if got != expected:
                problems.append(f"{change} (seed {seed}): {got}, expected {expected}\n{output}")
        if (ran["code"] in (1, 2)) != (expected[1] == 0) or ran["code"] > 2:
            problems.append(f"{change}: the agent's tests exit {ran['code']}\n{ran['output']}")
        shown.append(f"{change} {got[0]}/{got[1]}")
    if slowest >= 30:
        problems.append(f"the visible tests take {slowest:.0f} s")
    print(f"{'ok  ' if not problems else 'FAIL'} {name}: {', '.join(shown)}; tests {slowest:.1f} s",
          flush=True)
    for problem in problems:
        print("     -", problem)
    return not problems


MANIFEST = HERE / "results" / "pilot-manifest.json"


def current():
    """The tasks as they are now: what the manifest holds."""
    files = {
        p.relative_to(HERE).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
        for folder in (TASKS, CHECK) for p in sorted(folder.rglob("*"))
        if p.is_file() and "__pycache__" not in p.parts
    }
    whole = hashlib.sha256(json.dumps(files, sort_keys=True).encode()).hexdigest()
    image = docker("image", "inspect", BASE, "--format", "{{.Id}}").decode().strip()
    return {"sha256": whole, "base_image": image, "files": files}


def manifest():
    now = current()
    MANIFEST.parent.mkdir(exist_ok=True)
    MANIFEST.write_text(json.dumps(now, indent=1))
    print(f"manifest: {len(now['files'])} files, {now['sha256'][:16]},",
          f"base {now['base_image'][:19]}")


if __name__ == "__main__":
    names = sys.argv[1:] or sorted(p.name for p in TASKS.iterdir())
    passed = [check(name) for name in names]
    print(sum(passed), "of", len(passed), "tasks ok")
    if not all(passed):
        sys.exit(1)
    if not sys.argv[1:]:
        manifest()
