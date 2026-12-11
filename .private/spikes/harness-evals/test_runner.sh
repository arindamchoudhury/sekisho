#!/bin/bash
# Tests how pilot_run.py fails and stops, on mock stacks, which it deletes
# and makes again: test_runner.sh [cap|faults]. Run in WSL. Refuses when
# the pilot's stack isn't a mock one.
set -uo pipefail
cd "$(dirname "$0")"
failures=0
py=venv/bin/python

say() { if [ "$1" = 0 ]; then echo "ok    $2"; else echo "FAIL  $2"; failures=$((failures + 1)); fi; }
has() { grep -q -- "$2" <<< "$1"; say $? "$3"; [ $failures = 0 ] || true; }
fail_next() {
  curl -sf -o /dev/null -X POST http://127.0.0.1:18001/_fail -d "{\"count\": $1, \"status\": 400}"
}
finished() { # NAME: order.attempt:result of each finished attempt
  $py - "$1" <<'E'
import json, sys
rows = [json.loads(line) for line in open(f"results/{sys.argv[1]}/runs.jsonl")]
print(" ".join(f"{r['order']}.{r['attempt']}:{r['result']}" for r in rows if r["event"] == "finished"))
E
}
pause() {
  curl -sf -o /dev/null -X POST http://127.0.0.1:18001/_pause -d "{\"seconds\": $1}"
}
trials() { # Harbor's only: not the stack's, nor preflight's network check
  docker ps -a --filter network=sekisho-pilot-trials \
    --format '{{.Label "com.docker.compose.project"}}' | grep -v -c -E '^(sekisho-pilot)?$'
}
model_calls() {
  curl -s http://127.0.0.1:18001/_requests | python3 -c 'import json, sys; print(len(json.load(sys.stdin)))'
}
new_stack() { # CAP
  if [ -e pilot-setup.json ]; then ./pilot-stack.sh reset-mock || exit 1; fi
  ./pilot-stack.sh up-mock || exit 1
  python3 - "$1" <<'E' > /tmp/pilot-test-config.json
import json, sys
print(json.dumps({**json.load(open("pilot-config.mock.json")), "cap_usd": sys.argv[1]}))
E
  python3 stack/set_up_pilot.py /tmp/pilot-test-config.json < /dev/null || exit 1
}
run() { $py pilot_run.py "$@" < /dev/null 2>&1; }

test_cap() {
  echo "== The cap runs out between runs (each costs \$0.0066)"
  rm -rf results/t-between
  new_stack 0.019
  out=$(run t-between)
  has "$out" 'STOPPED: $0.0058 of the cap is left, less than one run' "stops when less than a run's cost is left"
  [ "$(finished t-between | grep -c 'invalid')" = 0 ] && [ "$(finished t-between | wc -w)" = 2 ]
  say $? "after two valid runs: $(finished t-between)"
  out=$(run t-between --resume)
  has "$out" 'STOPPED: $0.0058 of the cap is left' "and doesn't go on when resumed"

  echo "== Sekisho refuses with a 402 in the middle of a run"
  rm -rf results/t-402
  new_stack 0.003
  out=$(run t-402)
  has "$out" 'STOPPED: the cap is used up: $0.0033 of $0.003' "stops at once, without a rerun"
  [ "$(finished t-402)" = "1.1:invalid" ]; say $? "the run is invalid, not failed: $(finished t-402)"
  has "$out" 'is used up until' "and its reason is Sekisho's message"
}

test_faults() {
  echo "== Invalid runs"
  rm -rf results/t-faults results/t-other
  new_stack 5
  # All of the first attempt's calls fail: tools recover from just one.
  fail_next 99
  out=$(run t-faults --limit 1)
  fail_next 0
  run t-faults --resume --limit 1 > /dev/null
  [ "$(finished t-faults | tr ' ' '\n' | cut -d: -f1 | tr '\n' ' ')" = "1.1 1.2 " ]
  say $? "an invalid run is rerun: $(finished t-faults)"
  has "$(finished t-faults)" '^1.1:invalid 1.2:\(pass\|fail\)$' "and the rerun counts"
  has "$out" 'injected by the test' "the reason is the provider's error"

  fail_next 99
  out=$(run t-faults --resume)
  has "$out" 'STOPPED: 3 invalid attempts in a row' "three in a row stop the pilot: $(finished t-faults)"
  fail_next 0
  before=$(finished t-faults)
  out=$(run t-faults --resume)
  has "$out" 'STOPPED: 3 invalid attempts in a row' "it stays stopped when resumed"
  [ "$before" = "$(finished t-faults)" ]; say $? "with nothing more run"
  out=$(run t-faults --resume --after-review --limit 1)
  has "$(finished t-faults)" ':\(pass\|fail\)$' "and goes on after a review: $(finished t-faults | tail -c 12)"

  echo "== Refusing to start"
  out=$(run t-other --limit 1)
  has "$out" 'STOPPED: .* of the cap is spent already' "a new pilot on a used budget"
  [ ! -e results/t-other ]; say $? "which leaves nothing behind"
  out=$(run t-missing --resume)
  has "$out" "STOPPED: t-missing doesn't exist" "resuming one that doesn't exist"
  docker network connect sekisho-pilot-trials sekisho-pilot-git-1
  out=$(run t-faults --resume --limit 1)
  has "$out" 'STOPPED: sekisho-pilot-trials should be internal, with only its door' \
    "one of the stack's services on the trials' network"
  docker ps --format '{{.Names}}' | grep -q '^sekisho-pilot-git-1$'
  say $? "without removing that service"
  docker network disconnect sekisho-pilot-trials sekisho-pilot-git-1
  echo '# changed' >> catalog/instructions/run-tests.md
  out=$(run t-faults --resume --limit 1)
  has "$out" "STOPPED: can't resume: rig changed" "resuming after a file of the rig changed"
  sed -i '$d' catalog/instructions/run-tests.md
  echo '# changed' >> pilot-tasks/blog-urls/instruction.md
  out=$(run t-faults --resume --limit 1)
  has "$out" "STOPPED: the tasks aren't the ones" "resuming after a task changed"
  sed -i '$d' pilot-tasks/blog-urls/instruction.md

  for how in TERM KILL; do
    echo "== The runner gets SIG$how during a run"
    n=$(finished t-faults | wc -w)
    # Stopped in the middle of an answer, while the agent waits for it.
    pause 60
    calls=$(model_calls)
    $py pilot_run.py t-faults --resume --limit 1 < /dev/null > /tmp/pilot-test-out 2>&1 &
    pid=$!
    for _ in $(seq 1 360); do [ "$(model_calls)" -gt "$calls" ] && break; sleep 0.25; done
    sleep 1
    [ "$(model_calls)" -gt "$calls" ] && [ "$(trials)" -gt 0 ]
    say $? "an agent was in the middle of a model call"
    out=$(run t-faults --resume --limit 1)
    has "$out" 'another pilot_run.py is running' "a second runner refuses to start"
    [ "$(trials)" -gt 0 ]; say $? "and leaves the first one's trial alone"
    kill -"$how" $pid
    wait $pid 2> /dev/null
    code=$?
    sleep 2
    [ "$(pgrep -f 'venv/bin/harbor run' | wc -l)" = 0 ]; say $? "no Harbor goes on"
    if [ "$how" = TERM ]; then
      [ $code = 130 ]; say $? "it says it was interrupted"
      [ "$(trials)" = 0 ]; say $? "its trial is gone"
    else
      [ "$(trials)" -gt 0 ]; say $? "its trial is still there, as nothing could remove it"
    fi
    pause 0
    out=$(run t-faults --resume --limit 1)
    [ "$(trials)" = 0 ]; say $? "no trial is left after resuming"
    added=$(finished t-faults | tr ' ' '\n' | tail -n +$((n + 1)) | tr '\n' ' ')
    has "$added" '\.1:invalid .*\.2:\(pass\|fail\)' "the run counts as invalid, then is rerun: $added"
    has "$out" 'the runner was stopped during this run' "with that reason"
  done

  echo "== Money"
  $py - <<'E'
import json, sys
from decimal import Decimal
import pilot_run
setup = json.load(open("pilot-setup.json"))
# Longer than the mock's pause, so that a charge still to come is here.
spent = Decimal(pilot_run.Sekisho(setup["budget"]).settled(75)["spent"])
summary = json.load(open("results/t-faults/summary.json"))
recorded = Decimal(summary["cost_usd"])
rows = [json.loads(line) for line in open("results/t-faults/runs.jsonl")]
stopped = [r["cost_usd"] for r in rows if "was stopped" in str(r.get("reason"))]
print(f"      Sekisho ${spent}, records ${recorded}; the two stopped runs: {stopped}")
# Each stopped run made one call, whose charge came after the agent was
# gone. It is that run's, not the next one's.
sys.exit(not (spent == recorded and stopped == ["0.0033", "0.0033"]))
E
  say $? "every cent is in the records, invalid and interrupted runs included"
}

case "${1:-all}" in
  cap) test_cap ;;
  faults) test_faults ;;
  *) test_cap; test_faults ;;
esac
echo "$failures failure(s)"
[ $failures = 0 ]
