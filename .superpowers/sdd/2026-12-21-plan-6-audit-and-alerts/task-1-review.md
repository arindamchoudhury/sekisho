# Task 1 review (Opus 5.5, high effort, 2026-12-21)

Range: working tree on `ae83ab6`, committed afterwards as `c05ccfc`
(`task-1-review-package.diff`).

**No Critical or Important findings.** The change can be committed as it is.

## Evidence

1. **Pins.** A case-insensitive search for `postgres:19`, `PostgreSQL 19`, `"19"`,
   `pg19`, `postgres.{0,12}19` (excluding `target/` and `.private/`) finds the
   intended sentence in `docs/running.md:13` and old review diffs under
   `.superpowers/` (history). README has no version, no `.github` folder. Both
   Compose services, the Makefile, the test kit, the auth test and the catalog
   doc line are on 18. The `.claude/CLAUDE.md` pins table matches the brief and
   holds nothing private.
2. **`lib.rs`.** `store()` behaves as before (same `retry_unreachable`,
   `CONTAINER_TRIES`, label, `remove_leftovers_once`, `fsync=off`, no
   extension). `store_with_timescaledb` passes the three `-c` flags, runs
   `create extension if not exists` as `postgres` before `migrate`, and pins the
   image by digest. `leftovers.rs` removes by label, so the TimescaleDB
   container is cleaned up. `Cargo.lock` gains one line (the `sqlx` edge); no
   crate version changes; `sqlx = { workspace = true }` as in six other crates.
   `cargo fmt --check` passes; LF endings.
3. **Tests.** Version starts with `2.32.`, `telemetry_level` is `off` (the
   image's default is `basic`, so the `-c` flag is what is tested), the plain
   store has no `pg_extension` row; plus a `license = apache` check.
4. **Docs.** Accurate. The troubleshooting rows in `testing-on-linux-by-hand.md:252`
   and `testing-on-wsl.md:147` still match the new panic text as a prefix.
5. **`plan-path`.** A one-line script artefact, not part of the change.
6. **Image.** Docker Hub shows `2.32.2-pg18-oss` pushed 2026-12-01T17:57Z with
   that digest: 20 days old. `2.32.3-pg18-oss` (2026-12-10) is 11 days old.

## Minor (not fixed)

- The `create extension` step is not really tested: the image's init scripts
  create the extension in `template1` and the default database. Task 16's test
  that `serve` refuses without the extension must `drop extension` first
  (filed under Task 16 in the plan).
- `lib.rs:127-129` splits the reference into a tag of
  `2.32.2-pg18-oss@sha256:…` for testcontainers. Works today; a later
  testcontainers release that checks tags could break it.
- Optional: `NO_TS_TUNE=true` (the image's variable, from memory, check it) stops
  `timescaledb-tune` adjusting memory to the host.
- Outside this task: the status line in `.claude/CLAUDE.md` says "plans 5–8 are
  next" (stale since plan 5 and 5b were built; fix when plan 6 completes, with
  the README status paragraph).
