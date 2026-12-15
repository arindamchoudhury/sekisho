# Task 1 report: ES384 signing keys (D327, D343)

Status: DONE_WITH_CONCERNS (concerns are small; see the end). No commits, no staging, no Git history touched.

## What was implemented

- **Migration** `crates/sekisho-store/migrations/0021_signing_key_algorithms.sql`: adds `alg text NOT NULL` (`EdDSA` | `ES384`, existing rows become `EdDSA`, default dropped), drops `signing_keys_public_x_check`, adds `signing_keys_public_key_length` (EdDSA = 32 bytes; ES384 = 97 bytes starting `0x04`). Column names `public_x` and `seed_ciphertext` are kept. Migrations 0001-0020 untouched.
- **`sekisho-core::session_token`**: `SigningAlgorithm {EdDsa, Es384}`, `SIGNING_ALGORITHM = Es384`; `SigningKey` (generate, `generate_with`, strict `from_private` for 32/48 byte keys, `private_bytes()` as `Zeroizing`, `Debug` shows kid and alg only); `PublicKey` (validating `from_bytes`; `to_jwk` EC/P-384 with 48-byte x and y, OKP for EdDSA; strict `from_jwk`). The algorithm always comes from the stored key: `pinned_key()` rejects a header `alg` that differs from the key's (`Invalid`); `alg: none` and algorithms unknown to jsonwebtoken are `Malformed`.
- **`caller_token`**: issues and verifies with the key's algorithm (ES384 now, EdDSA still accepted for old keys); same pinning; errors never quote the token.
- **`sekisho-store::signing_keys`**: stores and reads `alg`; `rotate_signing_key` (real signature `(secret_box, now, force)` kept) also rotates when the newest unretired key's alg is not ES384, so the first `serve` after the upgrade creates an ES384 key that signs 60 s later; the EdDSA key stays published for the 65-minute tail. Wrong-length stored keys are an error, not a panic.
- **`sekisho-hooks`** (D343): verified-token cache in `AuthCache` (10,000 entries, keyed by SHA-256 of the token, dropped at `exp` and when the kid is no longer published; audience re-checked on a hit). Used through `credential::authenticate` (extAuthz and ext_proc). Session-end, user and revocation checks stay live.
- **Dependency**: `p384` 0.13.1 (`default-features = false`, `ecdsa`, `pkcs8`, `std`) in `sekisho-core` only. `Zeroizing` is taken from the `p384::elliptic_curve::zeroize` re-export, so no `zeroize` dependency was added.
- **Docs**: `docs/people-and-sign-in.md` (ES384, JWKS shape, switch, cache), `docs/a2a-agents.md` (ES384, PyJWT sample, agents pinned to `EdDSA` must change, caller token may still be EdDSA about 1.5 min after the upgrade), `docs/running.md` (upgrade all replicas together), `.claude/skills/working-with-agentgateway/SKILL.md`.
- **Design and decisions**: design file wording (sessions section, caller-token line, D327 line, D83-area line) says ES384 as built; `decisions.tsv` D83 text and D266 regex updated.

## TDD evidence

- RED, core: `cargo test -p sekisho-core --lib` failed to compile with 83 errors (new API absent). GREEN: `cargo test -p sekisho-core` 111 passed, including the RFC 6979 A.2.6 P-384 known-answer test.
- RED, store: `cargo test -p sekisho-store --test sign_in_state --no-run` failed to compile (`PublicKey.x`, `seed`, `from_seed` errors). GREEN: 20 passed.
- Honest caveat: for the hooks cache tests (Step 7), the auth tests and the e2e JWKS test I did NOT run a separate RED run before implementing. They could not compile without the new cache methods, and I wrote them with the implementation. They were GREEN afterwards (hooks `cache` 13 passed, `authz` 39 passed; auth all passed incl. `a_session_started_before_the_switch_keeps_working` and the JWKS test; e2e below).

## Verification (all in WSL2 Ubuntu, checkout rsynced to `~/sekisho`)

- `cargo fmt --check`: OK.
- `cargo clippy --workspace --all-targets -- -D warnings`: first run found one error (`cloned_ref_to_slice_refs` in `crates/sekisho-store/tests/sign_in_state.rs:830`); fixed with `std::slice::from_ref(&new.kid)`; second run clean.
- `cargo test --workspace`: every suite `ok`, 0 failed (the output lists about 1,375 passed and 230 ignored, with some result lines possibly counted twice by my awk sum; the exact figure is not important: there were no failures and no re-runs needed). New e2e test file compiles.
- Latency (e2e stack, built normally; the Norton workaround was not needed): `cargo test -p sekisho-e2e --test people -- --ignored --test-threads=1 session_hooks_add_under_5ms_median` run 5 times alone: all pass. Medians without hooks / with hooks and a session token: 0.997/2.98 ms, 1.08/3.10 ms, 1.03/3.00 ms, 1.08/2.99 ms, 1.11/3.29 ms. Hooks add about 2 ms (limit 5 ms).
- e2e on a fresh stack (`down -v`, `up -d --build --wait`, then `down -v`): `people` 13 passed, 0 failed (includes the new `jwks_publishes_an_ec_p384_key`); `a2a` 18 passed, 0 failed.
- `pin-versions.sh --lock --since HEAD`: "0 crates.io package(s) new since HEAD checked; 0 break the 14-day rule" (nothing to apply; `Cargo.lock` only gains `"p384"` in sekisho-core's dependency list).
- `audit.sh`: "346 of 346 decisions present everywhere expected"; no broken links in public docs; no old names; "public docs linking private files: 0". The `PERSONAL DETAIL` lines it lists (`/home/node/...` in e2e code, `/home/ada` in `docs/cli.md`) are existing container or example paths, not from this change. `git add -A would add` lists only the new migration. Line endings: no CRs in changed files.

`git status --short` (after the work; nothing staged):

```
 M .claude/skills/auditing-sekisho-docs/decisions.tsv
 M .claude/skills/working-with-agentgateway/SKILL.md
 M .private/superpowers/specs/2026-11-08-sekisho-release-1-design.md
 M Cargo.lock
 M Cargo.toml
 M crates/sekisho-auth/src/dex.rs
 M crates/sekisho-auth/tests/common/app.rs
 M crates/sekisho-auth/tests/oauth.rs
 M crates/sekisho-core/Cargo.toml
 M crates/sekisho-core/src/caller_token.rs
 M crates/sekisho-core/src/session_token.rs
 M crates/sekisho-e2e/tests/a2a.rs
 M crates/sekisho-e2e/tests/people.rs
 M crates/sekisho-hooks/src/cache.rs
 M crates/sekisho-hooks/src/credential.rs
 M crates/sekisho-hooks/tests/authz.rs
 M crates/sekisho-hooks/tests/cache.rs
 M crates/sekisho-store/src/signing_keys.rs
 M crates/sekisho-store/tests/sign_in_state.rs
 M docs/a2a-agents.md
 M docs/people-and-sign-in.md
 M docs/running.md
?? .superpowers/sdd/2026-12-14-plan-5b-agents-and-narrower-keys/plan-path
?? .superpowers/sdd/2026-12-14-plan-5b-agents-and-narrower-keys/task-1-brief.md
?? crates/sekisho-store/migrations/0021_signing_key_algorithms.sql
```

(The two `.superpowers` untracked files existed before I started; this report is a third.)

## Deviations and concerns

1. jsonwebtoken 11's `Algorithm` enum has no ES512, so a header with `ES512` is `Malformed`, not `Invalid` as the brief expected. Both are refusals; tests expect `Malformed`. An empty signature segment is likewise `Malformed` (fails the JWT shape check).
2. The brief's `rotate_signing_key(force, now)` wording differs from the real signature `(secret_box, now, force)`; I kept the real one.
3. Extra API beyond the brief: `SigningKey::generate_with(alg)` (used by tests to make EdDSA keys, instead of a `#[doc(hidden)]` helper) and a validating `PublicKey::from_bytes`; `AuthCache::remember_token` takes a `now`; the cache has test counters `token_verifications()` and `remembered_tokens()`.
4. The verified-token cache is applied only in `credential::authenticate` (extAuthz and ext_proc). Other verify call sites (admin API, token endpoints) call `verify` directly and are unchanged, so they pay the 1.1 ms verify. I judged that fine; say if you want the cache wider.
5. TDD caveat above (no explicit RED for the cache, auth and e2e tests).
6. I edited the design file and `decisions.tsv` (allowed by Step 8) but not the plans index or `CLAUDE.local.md`; they will need updating by whoever owns bookkeeping (Task 1 status, migration 0021, the "upgrade all replicas together" rule).

## Fix round 1 (coordinator's six minor findings)

1. `session_token.rs`: the `none`/`ES512`/`"ES384 "`/`HS1`/empty-alg loop now builds tokens with signature `b"AAAA"`, so `looks_like_jwt` passes and the test reaches the header's alg handling. Expected result is still `Malformed` for each (jsonwebtoken cannot parse these algs), and the test passes.
2. `sekisho-store/src/signing_keys.rs`: `let plain = Zeroizing::new(secret_box.open(&sealed)?);` and `from_private(.., &plain)`. `Zeroizing` is re-exported from `sekisho_core::session_token` (`pub use`), so the store gains no dependency.
3. `sekisho-hooks/src/cache.rs`: new `last_sweep: AtomicI64` and `sweeps: AtomicU64`; `remember_token` sweeps expired entries at most once per second when full, otherwise just evicts one entry; `token_sweeps()` accessor for tests. New test `a_full_cache_of_live_tokens_is_not_swept_on_every_insert` (10,000 live fills with 0 sweeps; 10,000 more inserts in the same second give exactly 1 sweep and size stays 10,000; an insert 2 s later gives the second sweep). The existing `the_cache_is_bounded` still passes.
4. `SigningKey::generate_with` is `#[doc(hidden)]` and its doc says tests and the transition only (no cfg gate: other crates' tests use it).
5. `docs/running.md`: the PostgreSQL row now says going back to an older release once an ES384 key exists is not supported (older version can't read the key; no down migration).
6. `caller_token.rs`: module doc line rewrapped.

Commands (WSL2, after rsync) and results:
- `cargo fmt --check`: OK (after `cargo fmt` on Windows).
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo test -p sekisho-core -p sekisho-store -p sekisho-hooks -p sekisho-auth`: every suite ok, 0 failed (core 111, hooks authz 39, store sign_in_state 20, etc.).
- `cargo test --workspace`: 116 `test result: ok` lines, none failed, no FAILED or panicked lines.
- e2e not re-run (nothing here changes e2e behaviour). No commits, nothing staged.
