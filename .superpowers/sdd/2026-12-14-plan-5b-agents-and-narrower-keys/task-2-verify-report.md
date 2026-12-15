# Task 2 verification (Steps 6-7): hybrid key exchange, gateway 1.8.1-2

Status: DONE. No repo edits, no commits (the only files written are in WSL `~/e2elogs`, `~/.dockercfg`, `~/sekisho` copy, and this report).

## Setup
- `rsync -a --delete --exclude .git --exclude target` from `/mnt/c/Users/arind/Projects/sekisho/` to WSL `Ubuntu:~/sekisho` (target dir kept).
- `DOCKER_CONFIG=~/.dockercfg` (holds `{}`).
- Pulled `ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-2@sha256:60c48ac62abab5e2ca00d496d3c1aa60558f97f81fdf9718bf207b8736381de5` (public pull worked, no login).
- `docker compose -f e2e/docker-compose.yml down -v`, then `up -d --build --wait` (the normal build worked, all layers CACHED because the e2e image `sekisho-e2e:dev` 11e070d4668f was built from this source; no vendoring needed). All services Healthy. Compose pins 1.8.1-2 for `agentgateway` and `agentgateway-2`.

## Hybrid test (run first, alone)
Command: `cargo test -p sekisho-e2e --locked --test hosts -- --ignored --test-threads=1 --nocapture the_gateway_offers_the_hybrid_key_exchange_first`

Result: `test the_gateway_offers_the_hybrid_key_exchange_first ... ok` (1 passed; 0 failed).

Recorded hello (`curl http://127.0.0.1:18000/_tls/hellos`, after the test):

    [{"sni":"mock-model","supported_groups":[4588,29,23,24],"key_shares":[{"group":4588,"len":1216},{"group":29,"len":32}]}]

Group 4588 = X25519MLKEM768, first in supported_groups and in key_shares (1216 bytes = 1184 ML-KEM-768 + 32 X25519). Against 1.8.1-1 it failed with groups [29,23,24,4588] and first share {29,32}.

## Full e2e run, once, same stack
Command (WSL): `cargo test -p sekisho-e2e --locked --no-fail-fast -- --ignored --test-threads=1 --skip many_environments_add_no_latency` (the Makefile e2e target's line), log `~/e2elogs/e2e.log`, EXIT=0.

| Suite | Passed | Failed | Time |
|---|---|---|---|
| a2a | 18 | 0 | 87 s |
| catalogs | 8 | 0 | 73 s |
| delivery | 13 | 0 | 348 s |
| e2e | 28 | 0 | 196 s |
| hosts | 20 | 0 | 117 s (includes the hybrid test) |
| mcp | 30 | 0 | 145 s |
| people | 13 | 0 | 61 s |
| tool_mcp | 99 | 0 | 4069 s |
| scale (skipped in this pass) | - | - | - |

Then `scale` last: `ulimit -S -n 4096; cargo test -p sekisho-e2e --locked --test scale -- --ignored --nocapture`: 1 passed, 0 failed, 86.9 s. Measured: one environment: model 1.19 ms without hooks, 3.56 ms with, MCP call 8.27 ms; with 300 more: 1.52 / 3.79 ms, MCP 9.55 ms; with 1000 streams: 1.70 / 4.38 ms, MCP 10.41 ms; a new environment live after 2.17 s (model), 2.21 s (MCP); 1000 streams opened in 13.8 s, none ended; gateway config 5,619,607 bytes, 71 configs written.

Totals: 229 e2e tests in the full pass plus 1 scale test, 0 failures. No timing-flaky test failed, so no repeats were needed. Nothing related to the new gateway image (no TLS, https provider, MCP or A2A upstream failure) showed up.

## Teardown
`docker compose -f e2e/docker-compose.yml down -v` done; only the unrelated `agentic-ai-notes-docs` container remains.

## Not done
The SIGTERM check of `make e2e` was not run (not requested). `make check`'s other targets (build, lint, unit tests) were not part of this task.
