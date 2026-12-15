### Task 1: ES384 signing keys (D327, D343)

Session tokens, tokens for one MCP endpoint and caller tokens are signed
with ES384; each signing key records its algorithm; the switch is a key
rotation. Read `.private/research/plan-5b-es384-and-pq-tls.md` Part A
first: it lists every file, the schema, the measured costs and the tests.

**Files:**
- Modify: `Cargo.toml`, `crates/sekisho-core/Cargo.toml` (`p384 = "0.13.1"`,
  features `ecdsa`, `pkcs8`, `std`, the version `jsonwebtoken` already
  uses), `crates/sekisho-core/src/{session_token,caller_token}.rs`,
  `crates/sekisho-store/src/signing_keys.rs`,
  `crates/sekisho-hooks/src/{cache,credential}.rs`, every caller and test
  that hand-parses `x` (the note's "Every file to change")
- Create: `crates/sekisho-store/migrations/0021_signing_key_algorithms.sql`
- Test: `crates/sekisho-core/tests/` (or the modules' tests),
  `crates/sekisho-store/tests/sign_in_state.rs`,
  `crates/sekisho-hooks/tests/{authz,a2a,cache}.rs`,
  `crates/sekisho-auth/tests/oauth.rs`, `crates/sekisho-e2e/tests/{a2a,people}.rs`
- Docs: `docs/people-and-sign-in.md` (the token's algorithm and JWKS),
  `docs/a2a-agents.md` (the PyJWT sample uses `algorithms=["ES384"]`; agents
  that pinned `EdDSA` change; for about a minute after an upgrade a caller
  token may still be EdDSA), `docs/running.md` (upgrade every replica
  together: an old one can't read the new key),
  `.claude/skills/working-with-agentgateway/SKILL.md` (its "EdDSA JWTs" line)

**Interfaces:**
- Produces, in `sekisho_core::session_token`:
  `pub enum SigningAlgorithm { EdDsa, Es384 }` (`as_str()`, `parse()`,
  `jwt()`), `pub const SIGNING_ALGORITHM: SigningAlgorithm = Es384`;
  `SigningKey::generate() -> Self` (ES384), `from_private(kid: String, alg:
  SigningAlgorithm, bytes: &[u8]) -> Result<Self, KeyError>`, `alg()`,
  `private_bytes() -> Zeroizing<Vec<u8>>`, `public() -> PublicKey`;
  `PublicKey { kid, alg, key: Vec<u8> }` (32 bytes EdDSA, 97-byte SEC1
  point ES384) with `to_jwk()`, `from_jwk(&Value) -> Option<PublicKey>`,
  `decoding_key()`. `issue`/`verify`/`verify_for_resource` keep their
  signatures. `caller_token` follows.
- Produces, in `AuthCache`: `verified_token(&self, sha256: [u8; 32], now)
  -> Option<SessionClaims>` and `remember_token(...)`: a bounded cache
  (10,000 entries) of tokens whose signature was checked, keyed by the
  token's SHA-256, dropped at `exp` and when its `kid` is no longer
  published. Revocation, session-ended and user checks stay live on every
  request.
- `Store::rotate_signing_key(force: bool, now)` also rotates when the
  newest unretired key's algorithm isn't `SIGNING_ALGORITHM`.

- [ ] **Step 1: Write the failing core tests** (note, "Tests the
  implementer must add" 1–6): `es384_known_answer_matches_rfc6979`
  (A.2.6's key gives the JWK `x`, `y`, and signing `"sample"` gives the
  note's 96-byte `r‖s`); `jwk_has_exactly_the_expected_members` (`kty, crv,
  use, alg, kid, x, y`; `DecodingKey::from_jwk` of it verifies a token);
  `the_algorithm_comes_from_the_key_not_the_token` (an EdDSA-signed token
  with an ES384 key's `kid`, an ES384 one with an EdDSA key's, `ES256`,
  `ES512`, `HS256` and `HS384` keyed with the SEC1 point, the JWK's `x` and
  the JWK's JSON: all `Invalid`; `alg: none` `Malformed`; `RS256`
  `Invalid`); `malformed_signatures_are_invalid` (DER-encoded, 95, 97, 64
  and 132 bytes, 96 zero bytes, `r` or `s` equal to the order: all
  `Invalid`); `same_kid_forgery_is_invalid`; and every existing claim case
  (`iss`, `aud`, aud list, missing `sid`, `typ`, expiry, expired and
  forged) re-run with ES384, errors never quoting token pieces.
- [ ] **Step 2: Run** `cargo test -p sekisho-core` in WSL2. Expected: FAIL
  to compile or fail.
- [ ] **Step 3: Implement** the interfaces above in `sekisho-core`.
  `DecodingKey::from_ec_der` takes the SEC1 point, not SPKI DER. Generate
  the key with `os_random::<48>()` and `p384::SecretKey::from_slice`
  (retry in the negligible case it is out of range); the signature is the
  fixed 96-byte `r‖s` jsonwebtoken makes. `verify` reads `decode_header`,
  requires `typ` and `kid`, looks the key up, **requires `header.alg ==
  key.alg.jwt()`**, then validates with exactly that one algorithm.
- [ ] **Step 4: Write the failing store tests** (note, tests 7 and 8):
  `an_eddsa_key_is_replaced_by_an_es384_key` (startup rotation after the
  upgrade publishes an ES384 key at once, signing 60 s later; the EdDSA key
  signs until then, stays published 65 minutes, and is gone after the next
  rotation), `replicas_rotating_at_once_make_one_key`,
  `a_stored_key_of_the_wrong_length_is_an_error_not_a_panic`, and in
  `crates/sekisho-auth` `a_session_started_before_the_switch_keeps_working`
  (its EdDSA access token verifies until it expires; its refresh gets an
  ES384 one).
- [ ] **Step 5: Migration `0021_signing_key_algorithms.sql`:** add
  `alg text NOT NULL` (existing rows `'EdDSA'`, then no default; `CHECK (alg
  IN ('EdDSA','ES384'))`); replace the 32-byte check on `public_x` with
  one per algorithm (EdDSA 32 bytes; ES384 97 bytes starting `0x04`); the
  sealed seed is 32 bytes (EdDSA) or the 48-byte scalar (ES384). Look up
  the generated constraint name in a test database first. Update
  `signing_keys.rs` (`insert`, `published`, the active-key load, the
  rotation condition) and its module docs. Run Step 4's tests.
- [ ] **Step 6: Callers.** Fix every compile error and hand-parse of the
  JWKS (`PublicKey::from_jwk`): `sekisho-auth` (dex tests, `oauth.rs`
  asserting `EC`/`P-384`/`ES384`), `sekisho-hooks` tests (the same-kid
  forgery tests build an ES384 key), `sekisho-server`, `sekisho-testkit`,
  `sekisho-e2e/tests/a2a.rs`. Add `jwks_publishes_an_ec_p384_key` to the
  e2e people suite.
- [ ] **Step 7: The verified-token cache.** Test first:
  `a_verified_token_is_not_verified_twice` (a counter), `a_cached_token_is_
  refused_after_its_session_ends`, `a_cached_token_is_dropped_when_its_key_
  retires`, `the_cache_is_bounded`. Then use it in
  `credential::authenticate` (and the `ext_proc` path). Run the e2e
  `people` suite's `session_hooks_add_under_5ms_median` in WSL2, alone, a
  handful of times: it must stay green; if not, stop and tell the user.
- [ ] **Step 8: Docs** as listed; design wording that says "from plan 5b"
  becomes "ES384" (`decisions.tsv` patterns on D83 and D266 match the old
  wording: update them with it). Run `pin-versions.sh --lock --since HEAD`.
- [ ] **Step 9:** `cargo fmt --check`, clippy, `cargo test --workspace`,
  e2e `people` and `a2a` once on a fresh stack. Ask, then commit
  `feat(auth): sign tokens with ES384 (D327)` with this task's paths.

---

