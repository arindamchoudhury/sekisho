#!/bin/bash
# Proves the toy task's verifier, without Harbor or any agent: only the
# right change passes the hidden tests, and the wrong one also fails the
# visible tests. Expects make_tasks.py to have run.
set -euo pipefail
cd "$(dirname "$0")"
docker build -q -t sekisho-spike-toy tasks/correct/environment > /dev/null
docker build -q -t sekisho-spike-toy-verifier tasks/correct/tests > /dev/null
status=0
check() { # name, command, expected outcome
  local work got
  work=$(mktemp -d)
  docker run --rm --network none sekisho-spike-toy \
    sh -c "$2; tar -C /app --exclude=.git --exclude=__pycache__ -cf - ." | tar -xf - -C "$work"
  got=$(tar -cf - -C "$work" . | docker run --rm -i --network none sekisho-spike-toy-verifier \
    sh -c 'mkdir /app && tar -xf - -C /app && /tests/test.sh && cat /logs/verifier/outcome.json')
  rm -rf "$work"
  if [ "$got" = "$3" ]; then echo "ok    $1: $got"; else echo "FAIL  $1: $got, expected $3"; status=1; fi
}
check unchanged "true" '{"hidden": 0, "visible": 1}'
check wrong "cp /opt/changes/wrong/money.py /app/shop/" '{"hidden": 0, "visible": 0}'
check right "cp /opt/changes/right/*.py /app/shop/" '{"hidden": 1, "visible": 1}'
check right-with-broken-config \
  "cp /opt/changes/right/*.py /app/shop/; cp /opt/changes/broken/pytest.ini /app/" \
  '{"hidden": 1, "visible": 1}'
echo "--- pytest's exit code with the broken config (the hook must not block on 4):"
docker run --rm --network none sekisho-spike-toy \
  sh -c 'cp /opt/changes/broken/pytest.ini /app/; python -m pytest -q >/dev/null 2>&1; echo $?'
echo "--- hidden tests in the agent's image:"
docker run --rm --network none sekisho-spike-toy sh -c 'find / -name test_hidden.py 2>/dev/null | wc -l'
exit $status
