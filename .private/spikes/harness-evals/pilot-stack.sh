#!/bin/bash
# The pilot's stack, in WSL: pilot-stack.sh up | up-mock | stop | reset-mock
# `up-mock` also starts the scripted model. `stop` keeps all data;
# `reset-mock` deletes a mock stack's data, and refuses for a real one.
set -euo pipefail
cd "$(dirname "$0")"
compose() { docker compose --env-file pilot.env -f stack/pilot.yaml "$@" < /dev/null; }
case "${1:-}" in
  up | up-mock)
    if docker ps --format '{{.Names}} {{.Ports}}' | grep -v '^sekisho-pilot-' \
      | grep -E ':(18080|3000|18000|18001|5556)->'; then
      echo "another stack uses these ports: stop it first" >&2
      exit 1
    fi
    python3 stack/make_env.py
    profile=()
    [ "$1" = up-mock ] && profile=(--profile mock)
    if ! out=$(compose "${profile[@]}" up -d --wait 2>&1); then
      echo "$out" | tail -15 >&2
      exit 1
    fi
    for _ in $(seq 1 60); do
      curl -s -o /dev/null http://127.0.0.1:18080/setup && exit 0
      sleep 0.5
    done
    echo "Sekisho doesn't answer" >&2
    exit 1
    ;;
  stop) compose --profile mock stop 2>&1 | tail -1 ;;
  reset-mock)
    # Deletes the stack's data. Only after a mock setup: a real one may
    # hold provider keys and spend.
    if ! python3 -c 'import json, sys; sys.exit(json.load(open("pilot-setup.json"))["config"].get("mock") is not True)'; then
      echo "not a mock setup: nothing deleted" >&2
      exit 1
    fi
    compose --profile mock down -v > /dev/null 2>&1
    rm -f pilot.env pilot-keys.json pilot-setup.json
    ;;
  *) sed -n '2,4p' "$0" >&2; exit 2 ;;
esac
