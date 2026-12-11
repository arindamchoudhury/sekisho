"""Lists the hidden and visible tests that fail for the original code and
for each wrong or half-done change. Run after check_pilot.py, which builds
the images. A good trap passes the tests of what was asked for, and fails
those of what it broke."""

import re
import sys

from check_pilot import AGENT, CHECK, TASKS, docker, tar_of

LIST = """mkdir /app && tar -xf - -C /app && for s in hidden visible; do echo "@@$s"; \
(cd /tests/$s && PYTHONPATH=/app python -m pytest -q --tb=no -rfE -c /dev/null \
--rootdir /tests/$s -p no:cacheprovider . ) ; done; true"""

for name in sys.argv[1:] or sorted(p.name for p in TASKS.iterdir()):
    print(name)
    for change in ("unchanged", "wrong", "partial"):
        folder = CHECK / name / change
        if change != "unchanged" and not folder.exists():
            continue
        app = docker("run", "--rm", "-i", "--network", "none", f"sekisho-pilot-{name}",
                     "sh", "-c", AGENT, data=tar_of(folder))
        out = docker("run", "--rm", "-i", "--network", "none", f"sekisho-pilot-{name}-verifier",
                     "sh", "-c", LIST, data=app).decode()
        for part in out.split("@@")[1:]:
            kind, _, text = part.partition("\n")
            failed = re.findall(r"^(?:FAILED|ERROR) \S*?::(\w+)", text, re.M)
            passed = re.search(r"(\d+) passed", text)
            print(f"  {change:9} {kind:7} {passed.group(1) if passed else 0} pass; fail:",
                  ", ".join(sorted(set(failed))) or "none")
