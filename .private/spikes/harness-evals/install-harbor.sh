#!/bin/sh
# Installs Harbor for the spike into ~/harness-evals/venv, nowhere else.
# Every package, Harbor's dependencies included, was published before the
# cutoff (the 14-day rule, counted from 2026-11-30).
set -eu
cd "$HOME/harness-evals"
export UV_PYTHON_DOWNLOADS=never HARBOR_TELEMETRY=0
./bin/uv venv --python /usr/bin/python3 venv
./bin/uv pip install --python venv/bin/python \
  --exclude-newer 2026-11-16T00:00:00Z --only-binary :all: harbor==0.26.0
./bin/uv pip freeze --python venv/bin/python > harbor-freeze.txt
venv/bin/harbor --version
