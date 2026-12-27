# Faster GitHub Actions runs that still prove what was pushed

Research note, 2026-12-27, for the checks of D386 (design, section 10): how to make the runs fast
without making them less trustworthy, and whether the draft proposal is right. Every
recommendation is a proposal **(our call)** until the owner decides. Nothing was built or run for
this note.

Marks: **[v]** checked a second time at the source on 2026-12-27; **[m]** measured on our own runs
or machines; **[r]** the author's own figure, not checked; **[e]** our estimate; **[i]** our
inference.

## 1. The answer

The time goes to starting about 1,300 database containers and to compiling the same code several
times, on a machine with 2 CPUs. In order:

1. **Free the disk first.** Both long jobs ended with under 1 GB left.
2. **One PostgreSQL server per run, one cloned database per test.** The largest saving, no new
   dependency, and it lowers the bill.
3. **Compile each thing once:** no release image on end-to-end machines, no repeat in `make unix`,
   and the owner's choice on the `build` job.
4. **One test binary per crate** instead of 116 files linked one by one.
5. **Cache outside crates** with GitHub's own `actions/cache`, never ours.
6. **Then split the tests** over machines, if they are still too slow.

Items 1 to 5 should bring the test job from 53 minutes to 20–32, and a push to about 27–32
**[e]**; section 7 has the arithmetic.

**"Can't we make the build incremental?"** Not safely with stable Rust. Cargo decides what to
rebuild by file times, and a fresh checkout gives every file a new time. Its fix, `-Z
checksum-freshness`, is still nightly-only **[v]** ([Cargo
book](https://doc.rust-lang.org/cargo/reference/unstable.html#checksum-freshness); [issue
14136](https://github.com/rust-lang/cargo/issues/14136), open). uv does it anyway: it switches
nightly features on in stable Rust (`RUSTC_BOOTSTRAP=1`), adds that flag and [an action of its
own](https://github.com/astral-sh/github-actions/tree/main/rust-workspace-cache) that restores
file times for build scripts, which the flag doesn't cover **[v]**. That is much machinery around
the exact mistake that once gave us wrong results. Look again when the flag is stable. Cargo
itself turns incremental compilation off under CI since 1.99
([changelog](https://doc.rust-lang.org/1.100.0/cargo/CHANGELOG.html), #17220).

## 2. What we measured

Runs of commit `ca354c6` on 2026-12-27, `ubuntu-24.04`, everything cold **[m]**:

| Step | Time |
|---|---|
| `make lint` | 4 m 03 s |
| `make test` (2,153 passed) | **48 m 21 s** |
| `make unix` (11 tests, mostly recompiling) | 4 m 03 s |
| `make images` | **26 m 25 s** |
| – the release image's `cargo build` | 15 m 57 s |
| – the end-to-end image's second `cargo build` | 7 m 18 s |
| – the tools image and the rest | about 3 min |
| suites `audit` and `people`, stack and compile included | 8 m 50 s |

- **Disk left, of 72 GB: 457 MB after the test job, 711 MB after the end-to-end job.** Memory: 7.9
  GB, never short.
- The release build takes 3 m 53 s in WSL2, so this machine compiles about four times slower (957
  / 233 = 4.1).
- Both image builds share the Dockerfile's cache mount within one job, so the second recompiles
  only our crates. Outside crates, and the four of ours the feature doesn't touch, cost at most
  957 − 438 = **519 s** of a release build.
- `make test` doesn't show how its 48 minutes divide. Our own crates took 142 s in WSL2, so about
  10 min here, plus 2–4 min for outside crates. That leaves **about 35 min of tests [e]**.

The tests in the last full WSL2 run (16 threads, 2,123 tests, 1,157 s) **[m]**:

| Crate | Seconds | Tests | Binaries |
|---|---|---|---|
| store | 341 | 443 | 23 |
| hooks | 291 | 413 | 15 |
| server | 182 | 249 | 18 |
| mcp, auth, cli | 316 | 526 | 42 |
| all others | 27 | | |

- 85 binaries use a database. They hold about 1,315 database tests and 1,135 of the 1,157 seconds.
- A straight-line fit over them gives 2.5 s per binary plus **0.70 s per database test** (R²
  0.79), about 925 s in all. That includes each test's own work, so it is an upper bound for what
  containers cost **[i]**.
- A binary with one database test takes 2.5 s: `initdb`, a temporary server, the real one, then 31
  migrations.
- `start_store` in `crates/sekisho-testkit/src/lib.rs` does this for every test. One change there
  reaches almost all of them. Container start-up is probably most of the test time.

## 3. The machines, the prices and the limits

- A standard Linux machine for a **private** repository: 2 CPUs, 8 GB of memory, 14 GB of disk.
  For a public one: 4 CPUs, 16 GB, free of charge **[v]**
  ([runners](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)).
- $0.006 a minute on x64, $0.005 on arm64, each job rounded up to a minute **[v]**
  ([prices](https://docs.github.com/en/billing/reference/actions-runner-pricing)).
- Included each month: $12 on Free, $18 on Pro, so 2,000 or 3,000 minutes **[v]**
  ([billing](https://docs.github.com/en/billing/concepts/product-billing/github-actions)).
- Larger machines are only for organizations and enterprises on Team or Enterprise Cloud **[v]**
  ([larger runners](https://docs.github.com/en/actions/concepts/runners/larger-runners)).
- Caches: 10 GB a repository; unused ones go after 7 days, then the least recently used. A run
  reads those of its own branch and the default branch. `cache-mode` limits a job to `read`,
  `write-only`, `write` or `none` **[v]**
  ([caching](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching)).

**What we pay today [m, e]:** the pushed workflow costs 5 + 53 = 58 minutes a push. With the
`build` and `images` jobs added since, about 5 + 53 + 30 + 27 = **115 minutes, $0.69**: 17 pushes
a month on Free, 26 on Pro. A full end-to-end start costs 4 × 27 = 108 minutes for images alone.

## 4. Disk: the hard limit

**What GitHub promises is 14 GB.** The disk shows 72 GB, but the machine image fills most of it.
An image maintainer's check on 2026-07-16 showed 16 GB free, with the advice to design for the
guaranteed 14 **[v]** ([runner-images
14405](https://github.com/actions/runner-images/issues/14405)). Both our jobs use all of it.

**What fills it.** Sizes from this machine's Docker and WSL2 **[m]**; the GitHub disk itself
wasn't broken down:

| What | Size | Job |
|---|---|---|
| debug build of all workspace tests, 11 GB of it our own crates | 13 GB in WSL2 with line tables; less on GitHub, which leaves them out | test |
| `postgres:18`, TimescaleDB, Dex | 1.7 GB | test |
| tools image (eight coding tools) | 5.4 GB | end-to-end |
| base images for Node and Rust; the end-to-end tests' debug build | 2.2 GB; about 1.5 GB | end-to-end |
| BuildKit's caches: two release builds, the crate registry | not measured | end-to-end |

**What others do.** There is no standard, but two habits:

- *Delete preinstalled toolchains.* After a release died with a full disk, ACH's `release.yml`
  (`16928ae`) removes Android, CodeQL, GHC, .NET and Swift with a plain `rm -rf`, about 25 GB
  **[r]**, and says why it uses no third-party action for it. Deno's `ci.ts` does the same.
- *Delete your own leftovers between steps.* Cargo's own workflow (`547f5f31`) clears its test
  output twice for this reason.

**What it means for the other ideas:**

- A cache of outside crates adds little: those files would be compiled anyway (about 2 GB for the
  debug build in WSL2). Its packed copy is extra only while it unpacks, at the start, when there
  is room.
- Handing 13 GB of test binaries to other machines doesn't fit.
- Docker's containerd image store keeps each layer packed **and** unpacked. Jobs that moved to
  `ubuntu-26.04`, where it is the default, ran out of disk **[v]** ([runner-images
  15233](https://github.com/actions/runner-images/issues/15233), a maintainer, 2026-11-04). Stay
  on `ubuntu-24.04`.
- Cloned databases must be dropped after each test: 1,315 copies of roughly 8 MB **[e]** would
  take over 10 GB.

## 5. What others do today (workflow files read on 2026-12-27)

| Project | Commit | Test runner | Cache of compiled crates |
|---|---|---|---|
| Cargo | `547f5f31` | `cargo test` | none |
| rust-analyzer | `28ea2896` | nextest | switched off |
| nextest | `b24dbd1a` | nextest | rust-cache; one job writes, only on `main` |
| Tokio | `5b726c6f` | nextest | rust-cache; pull requests don't write |
| uv | `26bb5c78` | nextest, 16 CPUs | its own crates too (section 1); `main` only; `none` for releases |
| Ruff | `1bc40e75` | nextest, up to 16 CPUs | rust-cache, mostly `main` only |
| Vector | `a95afb8c` | nextest, 8 CPUs | filled on the main branch when the lockfile changes |
| SQLx | `main` | `cargo test` | rust-cache |
| agentgateway | `86fef7a4` | nextest, 8 CPUs | whole `target` on a rented disk |
| ACH, Obot (Go) | `16928ae`, `145ca3fe1` | `go test` | Go's |

- **Common ground:** incremental off, caches mostly written only from the main branch and
  only for outside crates, and none for releases where we saw a release job. The two that also reuse their own crates, uv and agentgateway, need
  special code for it. agentgateway needs about 50 lines of shell because an older cache could
  make Cargo accept output that doesn't match the source. The fastest ones rent machines we can't
  get from GitHub on a personal account.
- **PostgreSQL:** agentgateway, Obot and SQLx start **one** server and give each test a database
  or schema of its own. agentgateway also sets `AGW_TEST_REQUIRE_POSTGRES=1`, so a missing server
  fails instead of skipping.

## 6. The tools

| Tool | Newest at least 14 days old | Verdict |
|---|---|---|
| [actions/cache](https://github.com/actions/cache) | v6.1.0, 2026-06-26, `55cc8345863c7cc4c66a329aec7e433d2d1c52a9` | **use** (item 5) |
| [rust-cache](https://github.com/Swatinem/rust-cache) | v2.9.3, 2026-10-20 | good, knows Cargo 1.100's new `target` layout since v2.9.2, but a third party we don't need |
| [nextest](https://nexte.st) | 0.9.152, 2026-11-13 | later, for splitting (item 6) |
| [sccache](https://github.com/mozilla/sccache) | 0.21.0, 2026-12-04 | no: it can't cache linked binaries, and it needs a server and the cache token |
| [cargo-chef](https://github.com/LukeMathWalker/cargo-chef) | 0.1.78, 2026-08-12 | **no: unsafe with Rust 1.100** |
| mold | 3.0.0, 2026-10-05 | no: Rust links with LLD on x86-64 Linux since 1.90 **[v]** ([blog](https://blog.rust-lang.org/2025/09/01/rust-lld-on-1.90.0-stable/)) |

- **cargo-chef** compiles outside crates against empty stand-ins for ours. With Rust 1.100 it left
  the stand-ins' build scripts behind, so a later build could silently run an empty one **[v]**
  ([376](https://github.com/LukeMathWalker/cargo-chef/issues/376)). We have two build scripts. The
  fix is only in 0.1.79, usable from 2027-01-05. Stand-ins written by hand carry the same danger.
- **nextest** is 1.4 to 3.4 times faster on 32 threads, by running binaries side by side
  ([benchmarks](https://nexte.st/docs/benchmarks/)); expect less on two CPUs **[i]**. Each test is
  its own process, so our leftover check (`docker ps`) would run 2,150 times, and `make test`
  counts lines it doesn't print. It skips doc tests; we have none.
- **cargo-hakari** (0.9.39) helps many different `-p` builds, which item 3 removes. **Retries** turn a race into a green run. Keep zero.

## 7. Recommendations, in order

### 1. Make room on the disk
- After `make images`, `docker builder prune -af`: the images stay, the compile caches go. In both
  jobs, first remove Android, .NET and CodeQL with `rm -rf`. Print `df -h /` before and after each
  large step.
- **Saves** no time. It prevents a failure that is close: a few more test files, or a suite list
  that writes more, would fill the disk **[i]**.
- **Trust:** no risk. **New dependencies:** none. **Effort:** an hour.

### 2. One PostgreSQL per run, one cloned database per test
- **What:** `make test` starts one `postgres:18` and passes its address in a variable.
  `start_store` builds a migrated template once, under an advisory lock, named after a hash of the
  migrations. Each test gets `CREATE DATABASE … TEMPLATE …`, dropped `WITH (FORCE)` at the end.
  Without the variable a test starts a container as now; a second variable makes a missing server
  an error.
- **Evidence:** PostgreSQL supports it, if nobody is connected to the template during the copy
  **[v]** ([manual](https://www.postgresql.org/docs/18/manage-ag-templatedbs.html)). One project
  reports 70 ms a copy **[r]** ([comic-pile
  6048](https://github.com/JoshCLWren/comic-pile/pull/6048)). The closest match to us, locksmith
  (2,202 Rust tests, a `postgres:18` container and 91 migrations a test), did it in [PR
  1125](https://github.com/locksmith-hq/locksmith/pull/1125) (2026-12-14). Its three machines'
  test steps fell from 1,248 s together (mean of two runs) to 938 s (four runs on `main`):
  **25%**, compiling three times included. We read those times from its public runs.
- **Saves [e]:** if 0.70 s a test becomes 0.15–0.35 s, WSL2's 1,157 s becomes 434–697 s (1,157 −
  1,315 × 0.55 or 0.35). The same share of 35 min here leaves 13–21, so **14–22 minutes**.
  locksmith's 25% would be 12. The bill falls by the same.
- **Trust:** low risk. Each test still has its own database, made by the same migrations. NOTIFY
  and advisory locks stay within one database **[v]**
  ([1](https://www.postgresql.org/docs/18/sql-notify.html),
  [2](https://www.postgresql.org/docs/18/view-pg-locks.html)). What the server shares needs care,
  and these tests need a filter, a unique name or a container of their own:
  - `pg_stat_activity` without a database filter: auth `device.rs:709`, gateway `snapshot.rs:503`,
    store `audit.rs:1157` and `admin_changes.rs:2414`;
  - store `providers_models.rs:649` ends every `LISTEN` on the server;
  - store `audit_query.rs:517` creates a role; `audit_keys.rs:104`, `people.rs:336`,
    `providers_models.rs:2063` and `sign_in_state.rs:379` use fixed database names;
  - TimescaleDB and Dex tests keep their containers;
  - a store may open 20 connections, so raise `max_connections` (Obot: 200).
- **New dependencies:** none. **Effort:** one to two days.

### 3. Compile each thing once
- **End-to-end machines** skip the release image, which the Compose file doesn't use. Saves **7 m
  18 s** a machine **[m]**, 29 min of bill for `all`, and disk.
- **`make unix`** repeats 11 tests that `make test` has just run on Linux. `-p` makes Cargo pick
  other features and recompile. On GitHub, check instead that the test log says `ok` for each of
  the 11 names, and that the symlink case wasn't skipped. Saves **4 minutes [m]**.
- **The `build` job** repeats the debug build of `make test` and the Dockerfile's release command.
  Its only check of its own, that `sekisho --help` lists every command, can run in the release
  image. Saves its bill, about 30 min a push **[e]**, and no waiting. **The owner decided that
  each push runs `build` (D386), so this is his choice.**
- **Later, for `all`:** build the end-to-end image once and hand it to the four machines (275 MB
  unpacked) with GitHub's `upload-artifact` and `download-artifact`, checking its digest. Saves
  about 3 × 16 = 48 min of bill, none of waiting. Two more actions; keep the artifact one day.
- **Trust:** no risk in the first two. **Effort:** half a day.

### 4. One test binary per crate
- **What:** `tests/a.rs` and `tests/b.rs` become modules of `tests/it/main.rs`. We have 116 such
  files, and `make test` also links the end-to-end crate's 17.
- **Why:** each is linked on its own with most of Sekisho inside, and Cargo runs them one after
  another. When Cargo did this to its own tests, compiling took a third of the time and the files
  a fifth of the disk **[r]** ([matklad,
  2021](https://matklad.github.io/2021/02/27/delete-cargo-integration-tests.html)). agentgateway
  does it too (`tests/integration.rs`).
- **Saves:** no figure for us yet. Do `sekisho-store` first (23 files) and measure time and disk.
  It is the lasting answer to the test job's disk.
- **Trust:** low risk. More tests share a process; none of ours sets environment variables, the
  usual trap. `--test <name>` changes in the Makefile and docs.
- **New dependencies:** none. **Effort:** a day, mechanical.

### 5. Cache outside crates, never ours
- **What:** restore; **`cargo clean --workspace`, right after restoring and again before saving**;
  save only on `main`. That command removes only our own crates' output, in stable Cargo since
  1.93 **[v]** (#16263). A dry run here listed all 14 of our crates and no outside crate's build
  folder **[m]**. Key: `Cargo.lock`, `rust-toolchain.toml`, `.cargo/config.toml`, the job and the
  machine image. No fallback keys: a changed lockfile starts cold. Paths: `target`, and Cargo's
  `registry/index` and `registry/cache` ([Cargo
  book](https://doc.rust-lang.org/1.100.0/cargo/guide/cargo-home.html)).
- **Saves [e]:** one to two minutes of `lint`, two to four of `test`; the bill falls by the same.
  About 2 GB a job before packing, well within 10 GB.
- **Trust:** low risk. Outside crates have checksums in `Cargo.lock` and never change under a
  version; ours are always compiled from the checkout. Run once a week without the cache, to prove
  it. Never for release builds (section 9).
- **New dependencies:** one GitHub action. D386's "only GitHub's own checkout action" (our call)
  needs an update. **Effort:** half a day.

### 6. Split the tests, only if still too slow
- Prefer nextest's `--partition slice:1/2`, which deals out all tests evenly **[v]**
  ([docs](https://nexte.st/docs/ci-features/partitioning/)). If by crate, use `-p sekisho-store -p
  sekisho-hooks` on one machine and `--workspace` with `--exclude` for those two on the other, so
  a new crate is never left out.
- **Saves [e]:** half of the remaining test minutes, so 7–10. **Bill:** up by 8–13 min a machine,
  since each compiles again. **Effort:** half a day to a day.

**One free experiment** after item 2: `RUST_TEST_THREADS=4`. Two tests run at a time now, and many
of them wait. Watch the timing-sensitive ones.

### The target

| | Now | After items 1–5 [e] |
|---|---|---|
| test job | 53 min | 20–32 min: 13–21 of tests, 7–11 of compiling |
| images job | 27 min | 27 min |
| waiting for a push | 53 min | **27–32 min** |
| bill for a push, with all four jobs | 115 min | 50–62 without `build`, 80–92 with |

After that the images job sets the pace. A push that builds only the release image, leaving the
other two to end-to-end starts, would take 17 minutes. That is again the owner's choice.

## 8. The draft proposal, point by point

1. **Three machines split by crate: the wrong first step.** It shortens the wait but raises the
   bill, keeps the containers, is uneven (store and hooks are 55% of the time), and a new crate
   can fall out of every list unseen.
2. **The end-to-end job builds only its two images: right.** It saves 7 m 18 s a machine, not
   half: the second build already reuses the first's outside crates.
3. **Cache outside crates, saved from `main`, ours rebuilt: right**, but worth minutes, not tens
   of minutes. The missing part is `cargo clean --workspace` on both sides and an exact key.
4. **A dependency step in the Dockerfile with a layer cache: not now.** It could save up to 519 s
   an images job **[m]**. But Docker's GitHub cache is experimental and needs the containerd store
   (more disk) or another build driver **[v]**
   ([Docker](https://docs.docker.com/build/cache/backends/gha/)), so more actions. It doesn't keep
   cache mounts, which our Dockerfile uses **[v]**
   ([Docker](https://docs.docker.com/build/ci/github-actions/cache/)). And the step needs
   cargo-chef or stand-ins: a silent stale binary, in the image we ship. Look again when
   cargo-chef 0.1.79 is usable, for the end-to-end image only.

**Missing from the draft:** the containers, the disk, the repeats in `make unix` and `build`, and
one binary per crate.

**Also not worth it:** arm64 is 17% cheaper but proves another architecture. A public repository
gets 4 CPUs free, but the private notes must leave Git's history first. A lighter build profile
for the end-to-end image would test a different build than the one we ship.

## 9. Trust: what the standards say

- **SLSA 1.2, Build level 3:** a build must not be able to put false entries in a cache another
  build uses, and the output must be the same with or without the cache **[v]**
  ([requirements](https://slsa.dev/spec/v1.2/build-requirements)). Our test cache is fine. Plan
  8's release builds get no cache and `cache-mode: none`, as uv does; agentgateway dropped its
  release caches too (`098c61d0`).
- **OWASP CI/CD Top 10:** [poisoned
  pipelines](https://owasp.org/www-project-top-10-ci-cd-security-risks/CICD-SEC-04-Poisoned-Pipeline-Execution)
  and unchecked artifacts (CICD-SEC-9). Hence: save only from `main`, and check a passed image's
  digest.
- **Pinning** by full commit is asked for by
  [GitHub](https://docs.github.com/en/actions/reference/security/secure-use) and [OpenSSF
  Scorecard](https://github.com/ossf/scorecard/blob/main/docs/checks.md). We do it. We found no
  Scorecard check about caches.

## 10. Not confirmed

- The account's plan, so how many minutes are included.
- How `make test`'s 48 minutes divide into compiling and testing: its log stays on the machine.
  Print its `Finished` line and the slowest binaries first; it is the cheapest way to check this
  note.
- How much of a database test is the container and how much its own work. Time one test against a
  ready server before starting item 2.
- What exactly filled the two disks, and how much an `rm -rf` frees on today's machine image (ACH
  says about 25 GB).
- Everything marked **[e]**. Do one item at a time and measure it on GitHub.
