### Task 1: PostgreSQL 18 everywhere (D350)

Every place that names PostgreSQL 19 moves to 18, and the test kit gains
a store on the TimescaleDB image for Task 16.

**Found while writing this plan (2026-12-21):** no migration or query
needs PostgreSQL 19. Migrations 0001–0025 use `now()`, `length()`,
`gen_random_uuid()`, `uuidv7()` (new in **18**, so it stays),
`jsonb_typeof()`, `lower()`, `cardinality()` and `get_byte()`; a search of
`crates/` for 19-only syntax (`GROUP BY ALL`, `IGNORE NULLS`, `ON CONFLICT
DO SELECT`, `REPACK`, `array_sort`) and for 18's `RETURNING OLD/NEW` and
`WITHOUT OVERLAPS` found nothing. Dex v2.46.1 ran on 18 before (design
section 12, plan 2 Task 2). The 19 bump (2026-12-03, `.private/state-log.md`)
lists the files; this task reverses it.

**Files:**
- Modify: `.claude/CLAUDE.md` (pins table: PostgreSQL 18, and a TimescaleDB
  row "2.32, Apache-2.0 features, optional, traces only (D349, D356)"; the
  Money row's "(plan 6)" becomes "(plan 6b)"), `e2e/docker-compose.yml`
  (both `postgres:19` → `postgres:18`), `Makefile` (the `docker pull`),
  `crates/sekisho-testkit/src/{lib,leftovers}.rs` (image, docs, the
  leftovers test's two `docker create`), `crates/sekisho-auth/tests/common/mod.rs`
  (Dex's database), `crates/sekisho-store/tests/catalog.rs` (doc line)
- Test: `crates/sekisho-testkit/tests/timescaledb.rs` (new)
- Docs: `docs/running.md` (PostgreSQL 18; what a PostgreSQL 19 data
  directory needs, below), `docs/testing-on-linux.md`,
  `docs/testing-on-linux-by-hand.md`, `docs/testing-on-wsl.md` (every
  `postgres:19` and "PostgreSQL 19")
- Not committed with the code: `CLAUDE.local.md` ("Database tests start
  their own `postgres:19`" → 18)

**Interfaces:**
- Produces, in `sekisho_testkit`: `store()` starts `postgres:18` (no
  extension, as every database test but the trace tests needs);
  `store_with_timescaledb() -> (TestStore, SecretBox)` starts
  `timescale/timescaledb:<v>-pg18-oss` with `-c
  shared_preload_libraries=timescaledb -c timescaledb.telemetry_level=off
  -c fsync=off`, runs `CREATE EXTENSION timescaledb` as the container's
  superuser (the operator's step, D356), then migrates. `<v>` is the
  newest 2.32.x at least 14 days old on the day (2.32.3 from 2026-12-24),
  pinned by digest in a `TIMESCALEDB_IMAGE` constant.

- [ ] **Step 1: Write the failing tests** `timescaledb_store_has_the_extension`
  (`select extversion from pg_extension where extname = 'timescaledb'`
  starts with `2.32.`; `show timescaledb.telemetry_level` is `off`) and
  `plain_store_has_no_extension` (no row).
- [ ] **Step 2: Run** `cargo test -p sekisho-testkit --test timescaledb`
  in WSL2. Expected: FAIL to compile (no `store_with_timescaledb`).
- [ ] **Step 3: Re-pin** every file above; add `store_with_timescaledb`
  beside `store` (same retry, label and leftovers handling). Then `grep -rn
  -E "postgres:19|PostgreSQL 19|\"postgres\", \"19\"" --exclude-dir=target
  --exclude-dir=.private .` finds nothing.
- [ ] **Step 4: Docs.** `running.md`: PostgreSQL 18. A data directory
  made by PostgreSQL 19 can't be opened by 18 (no downgrade): dev and e2e
  stacks are thrown away with `down -v`, and nothing was released on 19,
  so only someone who kept a 19 volume is affected; they remove it, or
  dump it with 19's `pg_dump` and restore into 18. The three testing
  pages: `postgres:18` and its `docker pull`.
- [ ] **Step 5: Run** `cargo test --workspace` in WSL2 (`docker pull
  postgres:18` first), then e2e `people` and `scale` once on a fresh
  stack. Expected: PASS, the same counts as before.
- [ ] **Step 6:** Ask, then commit `build: pin PostgreSQL 18 (D350)` with
  this task's paths.

---

