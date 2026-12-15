# Task 2, Steps 1-3: ClientHello recorder and its e2e test (D331, D344)

Status: DONE. No commits, nothing staged. The fork worktree, the image pin,
`.claude/`, `docs/` and `.private/` are untouched.

## What I implemented

- `crates/sekisho-testkit/src/tls_hello.rs` (new, about 280 lines of code plus
  tests): a bounds-checked `Reader` cursor, `parse_record` (record header type
  22, record length refused over 16 KiB, handshake type 1, a hello split over
  records refused as `Fragmented`, version/random/session id/cipher
  suites/compression skipped, extensions `server_name` 0x0000,
  `supported_groups` 0x000a, `key_share` 0x0033), `read_hello` (reads the
  5-byte header, refuses an oversized length before reading the body, then
  `read_exact`), `serve`/`record_one` (5 s timeout per connection, keeps the
  last `KEPT = 100`, closes the connection), and `router` serving
  `GET /_tls/hellos` as `[{"sni", "supported_groups": [u16], "key_shares":
  [{"group", "len"}]}]`, oldest first.
- `crates/sekisho-testkit/src/main.rs`: second plain-TCP listener on
  `MOCK_TLS_LISTEN` (default `0.0.0.0:8443`), spawned beside the HTTP one;
  the route is merged into the app (`/_` paths are already unrecorded by the
  `record` middleware). Header doc comment updated.
- `crates/sekisho-testkit/src/lib.rs`: `pub mod tls_hello`.
- `crates/sekisho-testkit/Cargo.toml`: `rustls = { workspace = true }` as a
  dev-dependency (already a workspace dependency, ring provider, 0.23.46).
  `Cargo.lock` gains one line (`"rustls"` in sekisho-testkit's dependency
  list); no new crate or version. `pin-versions.sh --lock --since HEAD`:
  "0 crates.io package(s) new since HEAD checked; 0 break the 14-day rule".
- `crates/sekisho-e2e/tests/hosts.rs`:
  `the_gateway_offers_the_hybrid_key_exchange_first`. Creates provider
  `host-tls` (`openai_compatible`, `https://mock-model:8443/v1`,
  `allow_private_network`) and model `tls-mock`, makes an environment with
  `cloud_env`, sends one chat call (asserts only `is_server_error()`), polls
  `/_tls/hellos` (via `MOCK`, port 18000) for the last hello with SNI
  `mock-model`, then asserts `supported_groups[0] == 0x11EC`,
  `key_shares[0] == {0x11EC, 1216}` and that `{0x001D, 32}` is among the
  shares.
- `e2e/docker-compose.yml`: NOT changed. The gateway reaches
  `mock-model:8443` over the compose network and the test reads `:8000`
  through the already published 18000; the mock image's entrypoint
  (`sekisho-mock-model`) starts the new listener by itself.

## TDD evidence (WSL2, `cargo test -p sekisho-testkit --lib tls_hello`)

The module and its 8 tests were written first; `parse_record` was then
stubbed with a first line `if true { return Err(Refused::NotAHello); }` and
the tests were run:

RED: `test result: FAILED. 1 passed; 7 failed` (the passing one is the
"every truncation is refused" test, which any always-refusing stub satisfies;
the listener test failed with `left: 0, right: 100`).

The stub line was removed and the same command run:

GREEN: `running 8 tests ... test result: ok. 8 passed; 0 failed`.

Tests: rustls (ring) client hello for `mock-model` (groups `[0x001D, 0x0017,
0x0018]`, one 32-byte X25519 share, SNI); a hand-built hello with a 1216-byte
0x11EC share and a 32-byte 0x001D share (ring has no ML-KEM, so the hybrid
case is synthetic); every possible truncation of both hellos refused; every
byte set to 0xff in turn never panics; an oversized record (16 KiB + 1)
refused as `TooLong`; a hello split across records refused as `Fragmented`;
non-TLS bytes, empty input and a ServerHello refused; the live listener keeps
only the last 100 of 102 connections (oldest `host-2`, newest `host-101`) and
records nothing for an oversized-length connection.

## Step 3: the e2e test against the pinned gateway 1.8.1-1

Docker Desktop was stopped when I started; I launched it (no process killed)
and it came up. Fresh stack in WSL2 (`DOCKER_CONFIG` pointing at a dir with
`{}`, `down -v` then `up -d --build --wait`, the repo's Dockerfile built
without needing the offline vendor workaround), image still
`ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-1@sha256:379c1c98...`.

Command: `cargo test -p sekisho-e2e --test hosts -- --ignored
--test-threads=1 the_gateway_offers_the_hybrid_key_exchange_first`

```
test the_gateway_offers_the_hybrid_key_exchange_first ... FAILED
panicked at crates/sekisho-e2e/tests/hosts.rs:746:5:
assertion `left == right` failed: the first group offered is not X25519MLKEM768:
{"key_shares":[{"group":29,"len":32}],"sni":"mock-model","supported_groups":[29,23,24,4588]}
  left: Number(29)
 right: 4588
```

So 1.8.1-1 offers X25519 (29 = 0x001D) first, secp256r1, secp384r1 and
X25519MLKEM768 (4588 = 0x11EC) last, with a single 32-byte X25519 share: the
test fails for the right reason (and it also shows the chat call returned a
5xx and the recorder works end to end through the real gateway).

The whole `hosts` suite was then run once on the same stack: 19 passed, 1
failed (only the new test, with the same output). The other tests are
unaffected. Stack removed with `down -v`.

## Checks

- `cargo fmt --check`: clean (Windows and WSL).
- `cargo clippy --workspace --all-targets -- -D warnings` (WSL2): clean.
- `cargo test -p sekisho-testkit` (WSL2): all pass (lib 8 new tests plus the
  existing integration tests: a2a_agent 5, mcp_server 14, stand_in_hooks 4).

## Files changed (`git status --short`, excluding .private/.superpowers/CLAUDE.local)

```
 M Cargo.lock
 M crates/sekisho-e2e/tests/hosts.rs
 M crates/sekisho-testkit/Cargo.toml
 M crates/sekisho-testkit/src/lib.rs
 M crates/sekisho-testkit/src/main.rs
?? crates/sekisho-testkit/src/tls_hello.rs
```

Note for the commit (Step 4): the brief's Files list for the commit does not
name `Cargo.lock`, `crates/sekisho-testkit/Cargo.toml`, `lib.rs` or the new
`tls_hello.rs`; they need to be included (the plan says Cargo files are
included). `e2e/docker-compose.yml` needs no change for Step 4.

## Concerns

- The recorder's listener panics at start if `MOCK_TLS_LISTEN`/8443 is taken
  (like the HTTP listener does for its address). The `moved-model` holder
  containers in `e2e.rs` run in separate containers, so no clash.
- A hello is only one ClientHello record; a client that fragments it over
  records (none known) is logged to stderr and not recorded.
- The test proves the offer (first group and first key share), not that a
  server selects the hybrid; as the note says.
- Docker Desktop had to be started by me (the engine was stopped); nothing
  was killed.
