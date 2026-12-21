# Task 1 report: PostgreSQL 18 everywhere (D350)

Nothing is committed or staged. Base: `c6b8aad`.

## Files changed
- `.claude/CLAUDE.md`: PostgreSQL pin 18; new TimescaleDB row; Money row "(plan 6b)".
- `CLAUDE.local.md`: `postgres:18` (not committed with the code).
- `e2e/docker-compose.yml`: both `postgres:18`.
- `Makefile`: `docker pull postgres:18`.
- `crates/sekisho-testkit/src/lib.rs`: `store()` on postgres:18; new `store_with_timescaledb()`, `TIMESCALEDB_IMAGE`, shared private `start_store()` (same retry, label, leftovers handling). The extension is created as the superuser before `migrate`.
- `crates/sekisho-testkit/Cargo.toml` and `Cargo.lock`: `sqlx` added as a normal dependency of testkit (no new crate; the lock gains one dependency edge, so `Cargo.lock` must be committed or `--locked` fails).
- `crates/sekisho-testkit/src/leftovers.rs`, `crates/sekisho-auth/tests/common/mod.rs` (image and comments), `crates/sekisho-store/tests/catalog.rs` (doc line).
- New: `crates/sekisho-testkit/tests/timescaledb.rs` (two tests, plus a licence check: `show timescaledb.license` = `apache`).
- Docs: `docs/running.md` (18, plus a note that a 19 data directory can't be opened by 18: remove the volume, or `pg_dump` with 19 and restore into 18), `docs/testing-on-linux.md`, `docs/testing-on-linux-by-hand.md`, `docs/testing-on-wsl.md`.

The error text for a failed start is now `start postgres:18 (is Docker running?): <error>`; the troubleshooting tables still match as a prefix.

## TimescaleDB image
`timescale/timescaledb:2.32.2-pg18-oss@sha256:4e2d8b924908e1c8f7a35278c1d80a95b2368c7d98202bffcf4d50f15b4806b5`

Docker Hub tags `2.32.0` to `2.32.3-pg18-oss` all exist, with last_updated 2026-11-12, 11-19, 12-01 and 12-10. 2.32.3 is 11 days old (too new). 2.32.2, pushed 2026-12-01, is 20 days old, so it is the newest at least 14 days old. 2.32.1 would also have been allowed, but 2.32.2 is newer. The digest is the multi-arch index digest; `docker pull` in WSL2 confirmed it matches. The image has PG 18.7 and `default_version = '2.32.2'`. Its init scripts also create the extension in the default database, so `create extension if not exists` is the right form.

## RED
`cargo test -p sekisho-testkit --test timescaledb` in WSL2:
`error[E0432]: unresolved import sekisho_testkit::store_with_timescaledb` (could not compile test "timescaledb"). After implementing: 2 passed.

## Results (WSL2, Ubuntu, `~/sekisho` copy)
- `cargo fmt --all -- --check`: clean. `cargo clippy --workspace --all-targets --locked -- -D warnings`: clean.
- `cargo test --workspace --locked --no-fail-fast`: 1641 passed, 0 failed, 247 ignored (the e2e and similar ignored tests). Before this task it was about 1639, so +2 is the new tests. No flaky test failed.
- e2e on a fresh stack (`down -v`, then `up -d --build --wait`, which built without needing the offline vendor workaround): `people` 13/13 passed, `scale` 1/1 passed. Stack torn down with `down -v`.
- The final grep for `postgres:19|PostgreSQL 19|"postgres", "19"|pg19|postgres 19|-pg19` (excluding target, .private, .git, .superpowers) finds only the one intended sentence in `docs/running.md` about 19 data directories. A looser search (`PostgreSQL.{0,6}19`, `postgres.{0,12}19`) found nothing else, including in `.claude/`, `README.md`, `e2e/` and the Makefile.

## Surprises and concerns
- `sqlx` had to become a dependency of testkit (it already is in the workspace), which touches `Cargo.lock`. No crate version changed, so `pin-versions.sh` isn't needed (I did not run it).
- A process started with `&` inside `wsl -- bash -lc` is killed when the wsl call returns; long runs have to stay in the foreground of the wsl call.
- The Docker build of the e2e image worked online here; no vendoring was needed this time.
- `store_with_timescaledb` runs `create extension if not exists timescaledb` itself. That is the operator's step (D356) done by the test kit as the container superuser. Task 16 should not expect migrations to do it.
- `git status` at the start showed other modified files (audit.sh, decisions.tsv and so on); they no longer show as modified, so someone committed them meanwhile. They are not mine.
