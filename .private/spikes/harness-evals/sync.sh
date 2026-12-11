#!/bin/bash
# Run in WSL: copies the spike from the Windows checkout to
# ~/harness-evals, where it runs, and writes the tasks. Keeps what only
# exists there (venv, bin, jobs, results, keys).
set -euo pipefail
src=/mnt/c/Users/arind/Projects/sekisho/.private/spikes/harness-evals
rsync -rt --delete --exclude /venv --exclude /bin --exclude /jobs --exclude /keys.json \
  --exclude /setup.json --exclude /harbor-freeze.txt --exclude /results --exclude __pycache__ \
  --exclude /pilot.env --exclude /pilot-keys.json --exclude /pilot-setup.json \
  --exclude /pilot-config.json --exclude /.pilot.lock \
  "$src/" "$HOME/harness-evals/"
cd "$HOME/harness-evals"
chmod +x ./*.sh toy/test.sh
python3 make_tasks.py
python3 make_pilot.py
