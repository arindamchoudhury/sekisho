#!/bin/sh
# The verifier: its own copies of the hidden and the original visible
# tests, against the collected /app, without /app's pytest configuration.
mkdir -p /logs/verifier
run() {
  if (cd "$1" && PYTHONPATH=/app PYTHONDONTWRITEBYTECODE=1 \
    python -m pytest -q -c /dev/null --rootdir "$1" -p no:cacheprovider .) \
    > "/logs/verifier/$2.txt" 2>&1; then echo 1; else echo 0; fi
}
hidden=$(run /tests/hidden hidden)
visible=$(run /tests/visible visible)
echo "$hidden" > /logs/verifier/reward.txt
echo "{\"hidden\": $hidden, \"visible\": $visible}" > /logs/verifier/outcome.json
