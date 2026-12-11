"""Grades every real task through Harbor with no model: the oracle (the
reference solution) must score 1, and nop (no change) must score 0. Run in
WSL with the venv's Python. Needs the stack's internal network to exist,
but not its services."""

import json
import os
import shutil
import subprocess
import sys

from harbor_run import HERE, JOBS, verdict

TASKS = HERE / "pilot-tasks"
names = sorted(p.name for p in TASKS.iterdir())
failed = False
for agent, expected in (("oracle", 1), ("nop", 0)):
    job = JOBS / f"pilot-{agent}"
    shutil.rmtree(job, ignore_errors=True)
    ran = subprocess.run(
        [str(HERE / "venv/bin/harbor"), "run", "-p", str(TASKS), "--agent", agent,
         "--jobs-dir", str(JOBS), "--job-name", job.name, "-k", "1", "-n", "2",
         "--max-retries", "0", "--yes"],
        env={"HOME": os.environ["HOME"], "LANG": "C.UTF-8", "HARBOR_TELEMETRY": "0",
             "PATH": f"{HERE}/venv/bin:/usr/local/bin:/usr/bin:/bin"},
        cwd=HERE, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=1500,
    )
    trials = {}
    for path in job.rglob("result.json"):
        result = json.loads(path.read_text())
        if result.get("trial_name"):
            trials.setdefault(result["task_name"].split("/")[-1], []).append(result)
    got = {name: verdict(trials.get(name, [])) for name in names}
    modes = {t.get("verifier_environment_mode") for ts in trials.values() for t in ts}
    wrong = {name: score for name, score in got.items() if score != expected}
    print(f"{agent}: {len(names) - len(wrong)} of {len(names)} score {expected};",
          "verifier:", modes, "harbor exit", ran.returncode)
    if wrong or modes != {"separate"} or ran.returncode:
        failed = True
        print("  unexpected:", wrong, "tasks seen:", sorted(trials))
        print((ran.stdout + ran.stderr)[-2000:])
sys.exit(failed)
