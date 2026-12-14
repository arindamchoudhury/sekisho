# Plan 5b, task 1: ES384 signing (D327) and hybrid PQ TLS in the fork (D331)

Research for the first task of plan 5b, 2026-12-14. Read-only: nothing in the
repository changed except this note. Sekisho at `6665edc`; agentgateway clone
fetched 2026-12-14 (`origin/main` `4689b2f9`); fork branch `sekisho/v1.8.1` at
`7c706b39` (same on the fork remote, checked with `git ls-remote`).

What was decided (do not re-decide):

- **D327 (decided 2026-12-12; design 9.1 line ~407, section 14 line ~3831).**
  Session tokens, tokens for one MCP endpoint and caller tokens are signed
  with ES384 (ECDSA P-384 + SHA-384, RFC 7518 section 3.4) instead of
  Ed25519, after the Hacker News sweep of 2026-12-12: the NSA's advisory on
  elliptic-curve cryptography, Anthropic's and OpenAI's joint statement,
  Chrome dropping P-256 CA keys and OpenSSH moving to P-384; whether
  Curve25519 is affected isn't known; chosen over keeping Ed25519 and
  waiting. The design records no separate ES256-vs-ES384 comparison; P-384
  follows the cited moves (Chrome away from P-256, OpenSSH to P-384). Our
  calls: one algorithm, not an admin setting; each signing key records its
  algorithm (so ML-DSA later is a rotation); the switch is a rotation, the
  last Ed25519 key staying published until its tokens expire; the key comes
  from `p384` (already in `Cargo.lock`) through `jsonwebtoken`.
- **D331 (decided 2026-12-12; design section 10 line ~2855).** The fork
  cherry-picks upstream #4670 (`bb98295b`) onto `sekisho/v1.8.1`, tag
  `sekisho-v1.8.1-2`, pinned by digest; nothing rendered per backend; not an
  admin setting; an e2e test with a TLS mock provider proves the hybrid; the
  patch is dropped at the first release carrying #4670; Sekisho's own
  fetches keep rustls + `ring`.

---

## Part A: ES384 signing keys

### Where everything is today

| Concern | File and function |
|---|---|
| Key type, generation, JWK, sign, verify (session and MCP-endpoint tokens) | `crates/sekisho-core/src/session_token.rs`: `SigningKey { kid, seed: [u8;32] }`, `generate()`, `from_seed()`, `seed()`, `public()`, `encoding_key()` (hand-built PKCS#8 from `PKCS8_ED25519_PREFIX`), `PublicKey { kid, x: [u8;32] }`, `PublicKey::to_jwk()` (OKP/Ed25519/EdDSA), `issue()` (`Header::new(Algorithm::EdDSA)`, `typ: JWT`), `verify()` / `verify_for_resource()` (checks `header.alg != EdDSA`, then kid, then `DecodingKey::from_ed_der(&public.x)`, `Validation::new(EdDSA)`, leeway 0, exp checked against `now`) |
| Caller tokens (D266) | `crates/sekisho-core/src/caller_token.rs`: `issue()` (EdDSA, `typ: sekisho-caller+jwt`), `verify()` (same pattern, `from_ed_der`) |
| Subject token (internal, gateway to exchange) | `crates/sekisho-core/src/subject_token.rs`: **HS256**, not affected; only its test uses `SigningKey` |
| Table | `crates/sekisho-store/migrations/0006_sign_in_state.sql`: `signing_keys (kid text PK CHECK '^[0-9a-f]{16}$', seed_ciphertext bytea NOT NULL, public_x bytea NOT NULL CHECK (length(public_x) = 32), not_before timestamptz NOT NULL, retired_at timestamptz, created_at)`. No later migration touches it. Latest migration: **0020_mcp_instructions.sql**, so the new one is **0021** |
| Store | `crates/sekisho-store/src/signing_keys.rs`: `x()` (32-byte check), `published()` (kid + public_x, `retired_at is null or retired_at > now - KEY_TAIL`), `insert()` (`SigningKey::generate()`, `secret_box.seal(key.seed())`), `Store::rotate_signing_key(secret_box, now, force)`, `Store::active_signing_key()` (newest `not_before <= now`, opens the seed), `Store::published_keys()`. Constants `KEY_ROTATION` 30 d, `KEY_LEAD` 60 s, `KEY_TAIL` 65 min, advisory lock `0x5e4b_1501` |
| Snapshot for the hooks | `crates/sekisho-store/src/keys.rs:352` (`signing_keys::published` inside the snapshot transaction; `public_keys: Vec<PublicKey>`) |
| Sealing | `SecretBox::seal/open` (`crates/sekisho-core/src/secret_box.rs`), AES-GCM, no AAD: the ciphertext holds raw seed bytes |
| JWKS | `crates/sekisho-auth/src/oauth.rs` `jwks()` at `/oauth/jwks` (`lib.rs:123`), `application/jwk-set+json`, no Cache-Control; `jwks_uri` in metadata (`oauth.rs:183`) |
| Signing sites | `crates/sekisho-auth/src/tokens.rs` `signing_key()` + `tokens()` (token endpoint, refresh, device, MCP sign-in); `crates/sekisho-auth/src/exchange.rs` (RFC 8693, issues and verifies); `crates/sekisho-hooks/src/a2a.rs` `CallerSigner` (keeps the active key 30 s, `KEY_KEPT`), `crates/sekisho-testkit/src/people.rs` |
| Verify sites (all through `session_token::verify*` with a `kid -> PublicKey` closure) | `crates/sekisho-hooks/src/credential.rs:113` `authenticate()` (used by `authz.rs:283,423,522` **and `extproc.rs:209`**, so a model call with a session token is verified twice), `crates/sekisho-server/src/auth.rs:63` (admin API), `crates/sekisho-auth/src/tokens.rs:444`, `crates/sekisho-auth/src/exchange.rs:88` |
| Key cache in the hooks | `crates/sekisho-hooks/src/cache.rs`: `Data.public_keys: HashMap<String, PublicKey>`, `public_key(kid)`, reload on `ChangeKind::SigningKeys` (NOTIFY `signing_keys`, `crates/sekisho-store/src/notify.rs`) |
| Rotation triggers | `crates/sekisho-server/src/main.rs:555` (startup, `force=false`), `crates/sekisho-server/src/app.rs:373` `start_sign_in_upkeep` (hourly tick, `force=false`), `crates/sekisho-server/src/api/signing_keys.rs` `rotate` (`POST /api/v1/signing-keys/rotate`, admin, `force=true`) |
| CLI `sekisho` | `crates/sekisho-cli/src`: no JWT parsing or verification (nothing to change); `crates/sekisho-mcp/src/exchange.rs` only names the token type |
| agentgateway | No `jwtAuth`/JWKS rendered anywhere (`crates/sekisho-gateway/src/render/`); the `oauthTokenExchange` in `render/mcp.rs:320` carries the HS256 subject token. **No gateway config change** |
| Dex ID tokens | `crates/sekisho-auth/src/dex.rs` `verify_id_token` is generic (alg pinned from the JWK); only its **tests** (`dex.rs:712-830`) use Sekisho's `SigningKey`, `seed()`, `public().x` and their own Ed25519 PKCS#8 prefix |

### How rotation works now

- `rotate_signing_key` under `pg_advisory_xact_lock`: deletes keys retired
  `<= now - KEY_TAIL`; if no unretired key, inserts one with
  `not_before = now`; if `force` or the newest unretired key is 30 days old,
  sets `retired_at = now + 60 s` on all unretired keys and inserts a new key
  with `not_before = now + 60 s`; NOTIFY `signing_keys` when anything changed.
- Published (JWKS and the hooks' cache) = every key not retired for longer
  than 65 min, including one that doesn't sign yet. `active_signing_key` =
  newest `not_before <= now`. So the old key signs for the 60 s lead, and its
  tokens (1 h, caller tokens 120 s) verify until 65 min after its retirement.
- `kid` = 16 random hex characters; the cache is replaced whole on reload.
- Grace for old tokens = `KEY_TAIL` (65 min). Nothing else.

### Libraries (Cargo.lock at `6665edc`)

| Crate | Locked | Direct dep of the workspace? | pin-versions "use" (2026-12-14) |
|---|---|---|---|
| jsonwebtoken | 11.1.0, `default-features = false, features = ["rust_crypto"]` (`Cargo.toml:66`) | yes (core, auth, hooks) | 12.0.0 (2026-11-13), newest 12.0.0 |
| p384 | 0.13.1 (via jsonwebtoken; default features on there) | **no** | 0.14.0 (2026-07-06) |
| elliptic-curve | 0.13.8 | no | 0.14.3 (2026-10-25) |
| ecdsa | 0.16.9 | no | 0.16.9 (newest 0.17.1 too new) |
| ed25519-dalek | 2.2.0 | yes (core) | n/a |
| ring | 0.17.14 (rustls `ring` provider) | yes (via rustls/hyper-rustls) | n/a |
| aws-lc-rs | **not in Sekisho's lockfile** | no | n/a |

- jsonwebtoken 11.1.0 with only `rust_crypto` installs RustCrypto as the
  default provider automatically (`crypto/mod.rs` `from_crate_features`);
  enabling both backends would panic at first use. **ES384 is supported**:
  `rust_crypto/ecdsa.rs` `Es384Signer` (`p384::ecdsa::SigningKey::from_pkcs8_der`,
  `sign_recoverable` → `Signature::to_vec()` = fixed 96-byte R||S, RFC 6979
  deterministic nonce) and `Es384Verifier` (`VerifyingKey::from_sec1_bytes`,
  `Signature::from_slice`, so a DER signature is refused).
- **Recommendation: add `p384 = { version = "0.13.1", default-features = false, features = ["ecdsa", "pkcs8", "std"] }`** as a workspace dependency (sekisho-core only). Same version
  jsonwebtoken 11.1.0 already pulls, so `Cargo.lock` gains no new version
  (still run `pin-versions.sh --lock --since HEAD`). Do **not** take p384
  0.14 ("use" version): it would add a second p384/elliptic-curve beside
  jsonwebtoken's 0.13 and `from_pkcs8_der` types would not interoperate.
  jsonwebtoken 12.0.0 is old enough but is a separate bump (not this task).
- Key generation without a new RNG crate: `os_random::<48>()` (already
  `SysRng`, rand 0.10) → `p384::SecretKey::from_slice` (fails only for 0 or
  ≥ n, probability ~2^-190; loop). `p384`'s own `random()` wants rand_core
  0.6, which Sekisho doesn't use directly: avoid it.
- Encoding key: `EncodingKey::from_ec_der(secret.to_pkcs8_der()?.as_bytes())`.
- Public key: `secret.public_key().to_encoded_point(false)` → 97 bytes
  `0x04 || x(48) || y(48)`. **Pitfall: `DecodingKey::from_ec_der` takes the
  SEC1 point, not SPKI DER** (the verifier calls `from_sec1_bytes`); or use
  `DecodingKey::from_ec_components(x_b64, y_b64)`.
- JWK (RFC 7517, RFC 7518 6.2.1): `{"kty":"EC","crv":"P-384","use":"sig","alg":"ES384","kid":…,"x":b64url(48 bytes),"y":b64url(48 bytes)}`, 64 base64url characters each, full length even with leading zeros.
- Checked in a scratch program (not in the repo) with Sekisho's exact
  lockfile: the RFC 6979 A.2.6 P-384 key (x = `6B9D3DAD…60D2EDF5`) gives
  `Ux = EC3A4E41…5480BC13`, `Uy = 8015D9B7…33264720`, and signing `"sample"`
  gives exactly A.2.6's SHA-384 r = `94EDBB92…80FABE46`, s =
  `99EF4AEB…38628AC8`. So a known-answer test is possible:
  `jsonwebtoken::crypto::sign(b"sample", &key, Algorithm::ES384)` must equal
  base64url(r || s), 96 bytes (copy the full hex from RFC 6979 A.2.6).

### Cost (important)

Same scratch program, release build, this Windows machine, 200 iterations:

| Operation | Time per op |
|---|---|
| EdDSA sign / verify (jsonwebtoken + ed25519-dalek) | 36 µs / 38 µs |
| ES384 sign (jsonwebtoken rust_crypto) | **1.66 ms** |
| ES384 verify (jsonwebtoken rust_crypto) | **1.07 ms** |
| ES384 verify (ring 0.17.14 `ECDSA_P384_SHA384_FIXED`) | 0.67 ms |

A model call with a session token is verified in `extAuthz` and again in
`ext_proc` (`credential::authenticate` from `authz.rs` and `extproc.rs`), so
ES384 adds about 2 ms per call; e2e `session_hooks_add_under_5ms_median`
(`crates/sekisho-e2e/tests/people.rs:465`) already sees hooks add about 2 ms
and its key-based twin is flaky. MCP calls with MCP-endpoint tokens pay the
same. Caller tokens are signed per A2A call (+1.7 ms each).
**Recommended (our call, record it):** a verified-token cache in
`AuthCache`: key SHA-256 of the token, value (kid, claims), bounded (for
example 10,000 entries), an entry dropped at its `exp` and whenever its
`kid` is no longer published; the session-ended and user checks stay live
on every request, as now. Only a successful signature check is cached. The
alternative, ring for verification, still costs 0.67 ms and splits the
crypto between two libraries.

### Schema change: migration 0021 (0001–0014 never change; 0015–0020 also untouched here)

`0021_signing_key_algorithms.sql`, for example:

```sql
ALTER TABLE signing_keys ADD COLUMN alg text NOT NULL DEFAULT 'EdDSA'
    CHECK (alg IN ('EdDSA', 'ES384'));
ALTER TABLE signing_keys ALTER COLUMN alg DROP DEFAULT;  -- inserts must name it
ALTER TABLE signing_keys DROP CONSTRAINT signing_keys_public_x_check;
ALTER TABLE signing_keys ADD CONSTRAINT signing_keys_public_key_length CHECK (
    (alg = 'EdDSA' AND length(public_x) = 32) OR
    (alg = 'ES384' AND length(public_x) = 97 AND get_byte(public_x, 0) = 4));
```

Check the auto-generated constraint name in a test database first
(`\d signing_keys`; PostgreSQL names an inline column check
`signing_keys_public_x_check`). Optionally rename `public_x` →
`public_key` and `seed_ciphertext` → `private_ciphertext` (clearer; also
makes an old binary fail loudly). The sealed private part: Ed25519 32-byte
seed (as now) or the P-384 scalar, 48 bytes big-endian (`SecretKey::to_bytes`);
check the length per `alg` on load (`x()` becomes per-algorithm).
Rolling upgrade: an old binary reading a 97-byte key errors in `x()`
(`published`, the hooks' snapshot, JWKS), so all replicas must run the new
version before the first ES384 key exists. `sekisho migrate` runs before
`serve` (`docs/running.md`), and the first new `serve` makes the key, so say
"upgrade every replica together" in the docs, or make `x()` skip unknown rows.

### Code shape (suggested)

- `sekisho-core`: `pub enum SigningAlgorithm { EdDsa, Es384 }` with
  `as_str()` ("EdDSA"/"ES384"), `parse()`, `jwt() -> jsonwebtoken::Algorithm`,
  and `pub const SIGNING_ALGORITHM: SigningAlgorithm = Es384`.
  `SigningKey` becomes an enum (or holds `alg` + private bytes in
  `Zeroizing`), with `generate()` (ES384), a test-only/`#[doc(hidden)]`
  `generate_eddsa()` for transition tests, `from_private(kid, alg, bytes) -> Result`,
  `alg()`, `private_bytes()`, `public()`, `encoding_key()`. Debug still shows
  only kid (and alg). `PublicKey { kid, alg, key: Vec<u8> }` (32 or 97
  bytes) with `to_jwk()`, `decoding_key()`, and a new
  `PublicKey::from_jwk(&serde_json::Value) -> Option<PublicKey>` so the three
  tests that hand-parse JWKS use one function.
- `issue()` (both modules): `Header::new(key.alg().jwt())`; the `expect`
  messages stop saying Ed25519.
- `verify*()` (both modules): `decode_header` (alg `none` and unknown algs
  still fail here → `Malformed`), `typ` check, `kid` required, look the key
  up (`UnknownKey`), then **`header.alg == public.alg.jwt()` else
  `Invalid`**, then `Validation::new(public.alg.jwt())` with exactly one
  algorithm and `public.decoding_key()`. The algorithm comes from the
  stored key, never from the token (RFC 8725 section 3.1, 2.1).
- Store: `insert()` writes `alg`; `published()` and `active_signing_key()`
  read it; `rotate_signing_key()` also rotates (as if `force`) when the
  newest unretired key's `alg != SIGNING_ALGORITHM`. Then the first
  startup after the upgrade (`main.rs:555`) makes an ES384 key that signs
  60 s later; the Ed25519 key signs for that minute (so signing must still
  support EdDSA), is published 65 more minutes, and is deleted by the next
  hourly upkeep after that. No forced re-login: refresh tokens are opaque
  and unaffected; access tokens just get re-issued as ES384 at refresh.
- `ed25519-dalek` stays (EdDSA keys still verify and sign during the switch).

### Every file to change (Part A)

- `crates/sekisho-core/src/session_token.rs`, `caller_token.rs` (code,
  module docs, tests); `subject_token.rs` test (uses `SigningKey::generate`,
  probably fine as is); `crates/sekisho-core/Cargo.toml`, root `Cargo.toml`
  (`p384`).
- `crates/sekisho-store/migrations/0021_*.sql` (new),
  `crates/sekisho-store/src/signing_keys.rs` (module doc says Ed25519),
  `crates/sekisho-store/tests/sign_in_state.rs` (`signing_keys_rotate_and_publish_ahead`
  reads `seed_ciphertext`; add an EdDSA-to-ES384 switch test).
- `crates/sekisho-hooks/src/cache.rs` (verified-token cache if adopted),
  `credential.rs`; `crates/sekisho-hooks/tests/authz.rs:687-732`
  (`SigningKey::from_seed(kid, [7;32])` same-kid forgery → build an ES384
  same-kid key), `tests/a2a.rs:511-525`, `tests/cache.rs:301-325`.
- `crates/sekisho-auth/src/dex.rs` tests (keep EdDSA there by signing with
  `ed25519_dalek` directly, or switch to ES384; Dex itself signs RS256 by default),
  `crates/sekisho-auth/tests/oauth.rs:110-130` (asserts `OKP`/`Ed25519`),
  `tests/common/app.rs:385-405` (hand-parses `x`), `tests/exchange.rs`,
  `tests/mcp_sign_in.rs`.
- `crates/sekisho-e2e/tests/a2a.rs:396-418` (hand-parses `x` into
  `PublicKey`; use `PublicKey::from_jwk`); assert the e2e JWKS has
  `kty EC, crv P-384, alg ES384` somewhere (people suite).
- `crates/sekisho-server/tests/people.rs:978-1001` still holds (1 → 2 keys).
- Docs in the same commit: `docs/people-and-sign-in.md:106` ("EdDSA
  (Ed25519)"), `docs/a2a-agents.md:203` and the PyJWT sample at 226-237
  (`algorithms=["ES384"]`; `cryptography` is already named); mention that
  agents pinned to `EdDSA` must change, and that for about a minute after
  the upgrade (plus `CallerSigner`'s 30 s) caller tokens may still be EdDSA.
- `.claude/skills/working-with-agentgateway/SKILL.md:103` ("EdDSA JWTs").
- Design lines ~407, ~1737, ~4000 (say "ES384, Ed25519 until plan 5b"
  rather than "from plan 5b" once built). **Audit patterns:**
  `.claude/skills/auditing-sekisho-docs/decisions.tsv` D83 and D266 match on
  `EdDSA token in .x-sekisho-caller` etc.; if that wording changes, update
  the tsv pattern too, then run the `auditing-sekisho-docs` skill.

### Tests the implementer must add (pitfalls)

1. Known answer: RFC 6979 A.2.6 key → JWK `x`/`y`; `crypto::sign(b"sample")`
   = A.2.6 r||s, 96 bytes (proves fixed-size R||S, deterministic nonce).
2. JWK shape: exactly `kty, crv, use, alg, kid, x, y`; a third party
   (`DecodingKey::from_jwk` of the published JWK) verifies a token.
3. Algorithm pinned per key: EdDSA-signed token with an ES384 key's `kid` →
   `Invalid`; ES384 token with an EdDSA key's `kid` → `Invalid`; `ES256`
   and `ES512` headers with an ES384 `kid` → `Invalid`; `HS384`/`HS256`
   keyed with the SEC1 point, with the JWK's `x`, with the JWK JSON → `Invalid`;
   `alg: none` → `Malformed`; `RS256` → `Invalid`.
4. Signature shapes: DER-encoded ECDSA signature of the right message →
   `Invalid`; 95/97/64/132 bytes → `Invalid`; 96 zero bytes (r = s = 0, the
   "psychic signatures" CVE-2022-21449 class) → `Invalid`; r or s = n → `Invalid`.
5. Same-kid forgery: another P-384 key with the same `kid` → `Invalid`.
6. All existing claim cases (iss, aud, aud list, missing sid, typ, exp,
   expired-and-forged → `Invalid`) re-run with ES384, and errors never
   quote token pieces.
7. Store: a stored EdDSA key + `rotate_signing_key(force=false)` at startup
   → an ES384 key published at once, signing at +60 s; the EdDSA key signs
   until then, is published until +65 min after, gone after the next
   rotation call; replicas rotating at once make one key; a wrong-length
   stored key is an error, not a panic.
8. Upgrade path end to end (auth tests): a session started before the
   switch keeps working on its EdDSA access token until it expires, and its
   refresh gets an ES384 token.
9. Latency: `session_hooks_add_under_5ms_median` stays green in WSL2 (needs
   the verified-token cache, see Cost).

Note: ECDSA signatures are malleable ((r, n−s) also verifies; RustCrypto
doesn't enforce low-S for P-384). Harmless here (nothing keys on the
signature bytes; `jti` is in the claims), but a verified-token cache keyed
on the whole token simply misses on such a twin and verifies it again.

---

## Part B: hybrid X25519MLKEM768 first in the fork (D331)

### The upstream commit

- `bb98295bf7f96c89840e4ad5d678236202e87357`, John Howard, 2026-12-02,
  "tls: prefer X25519MLKEM768 key exchange by default (#4670)". Exists in the
  clone after `git fetch origin --tags`; on `origin/main` only, **in no
  tag** (latest upstream tags: v1.8.1, v1.8.0), so the cherry-pick is
  still needed.
- One file, `crates/agentgateway/src/transport/tls.rs`, +2 −2: moves
  `X25519_MLKEM768` to the front of `DEFAULT_KEY_EXCHANGE_GROUPS` for the
  `crypto-aws-lc` (non-FIPS) build and the FIPS build; SymCrypt unchanged.
- **Applies cleanly** to `sekisho/v1.8.1`: `tls.rs` is identical at v1.8.1
  and at `bb98295b~1`, none of the fork's four commits touch it, and
  `git merge-tree --write-tree --merge-base=bb98295b~1 sekisho/v1.8.1 bb98295b`
  succeeds (tree `d08af22f`, diff vs the branch: only that file). I used
  `merge-tree` (writes only objects) instead of a throwaway `git worktree`:
  **no worktree was created or removed, no checkout changed.**
- Later upstream changes in the area, not needed: `391cd3a1` (opt-in
  MLKEM1024, #4677), `cfe3c62a` (CEL `source.tls`, ingress handshake info,
  #4785). No later commit changes the default order again.

### TLS stack in the pinned agentgateway (v1.8.1 + fork)

- rustls 0.23.46, provider **aws-lc-rs 1.19.0** (aws-lc-sys 0.47.0),
  feature `crypto-aws-lc` is the crate default and the Dockerfile builds
  with default features (`CARGO_FEATURES=agentgateway-app/ui`), so the
  image is non-FIPS aws-lc. `X25519MLKEM768` exists there
  (`rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768`, mapped in
  `transport/tls.rs` `KeyExchangeGroup::to_supported_kx_group`); v1.8.1
  already offers it, last.
- All client TLS gets its provider from `crypto/tls.rs`
  `provider_with_options(&[], groups)`: an empty list means
  `DEFAULT_KEY_EXCHANGE_GROUPS`. Backend TLS is built in
  `http/backendtls.rs` (around line 390) from
  `settings.key_exchange_groups.unwrap_or_default()`; `SYSTEM_TRUST` is the
  default `ResolvedBackendTLS`. Built-in providers (`llm/mod.rs:1217`),
  Bedrock (`proxy/httpproxy.rs:2426`), guardrail callouts, https callouts
  (`client/callout.rs`, `control/mod.rs:315`) all use these defaults.
- Only override: `backendTLS.keyExchangeGroups` (per backend/policy; refused
  together with `spiffe`) and the listener-side `keyExchangeGroups`
  (server side, irrelevant: as a server rustls follows the client).
  **Sekisho renders neither**: only `backendTLS: {}` for https providers
  (`crates/sekisho-gateway/src/render/mod.rs:480`) and A2A agents
  (`render/a2a.rs:158`); MCP targets are `mcp: { host: server.url }`
  (`render/mcp.rs:350`), scheme-driven, defaults too.
- So the change reaches **LLM providers (built-in and custom https), remote
  MCP servers and A2A agents**, and any hook reached over https (in Sekisho's
  setups the hooks are plain HTTP/gRPC on the internal network). **Dex is
  not affected**: agentgateway never calls Dex; Sekisho calls Dex and all
  its own fetches with rustls + `ring` (no ML-KEM in ring), unchanged by
  design.
- Effect per #4670's message: the client sends key shares
  `[X25519MLKEM768, X25519]` (the X25519 share comes free from the hybrid's
  classical half), the ClientHello grows about 1.2 KB, a non-PQ server still
  answers without HelloRetryRequest. TLS codepoints: X25519MLKEM768 =
  0x11EC (4588), X25519 = 0x001D, secp256r1 = 0x0017, secp384r1 = 0x0018;
  the hybrid client share is 1216 bytes (1184 ML-KEM-768 key + 32 X25519).

### Proving it in e2e

The e2e stack has HTTP-only mocks: `mock-model` and `moved-model` run
`sekisho-mock-model` (`crates/sekisho-testkit/src/main.rs`, built into the
`sekisho-e2e:dev` image by the root `Dockerfile`); providers in tests use
`"base_url": "http://mock-model:8000/v1", "allow_private_network": true`
(`crates/sekisho-e2e/tests/hosts.rs:80,134`). Sekisho's workspace has no
aws-lc-rs (design 10: never, it needs CMake; and the offline vendored build
makes new native deps painful), and `ring` has no ML-KEM, so a Rust TLS
server that can *complete* a hybrid handshake isn't available cheaply.

**Recommended (cheapest, deterministic, no new dependency, no certificates):
a ClientHello recorder in `sekisho-mock-model`.**
- A second listener, for example `:8443`, plain TCP: read the 5-byte record
  header (type 22), `read_exact` the record, parse the ClientHello (skip
  version, random, session id, cipher suites, compression), walk the
  extensions: `server_name` (0x0000), `supported_groups` (0x000a, list of
  u16), `key_share` (0x0033: entries of group u16 + length u16 + bytes).
  Record `{sni, supported_groups, key_shares: [{group, len}]}`, then close.
  About 80 lines with bounds checks; unit-test the parser on a captured
  ClientHello. Expose `GET /_tls/hellos` on the existing `:8000` port.
- Certificates don't matter: the client sends the ClientHello before it sees
  any certificate.
- Test (e2e `hosts` suite): a provider `openai_compatible` at
  `https://mock-model:8443/v1`, `allow_private_network: true`; one chat call
  (expect a 5xx from the gateway; don't assert which); then read
  `http://127.0.0.1:18000/_tls/hellos` and assert, for SNI `mock-model`:
  `supported_groups[0] == 0x11EC`, `key_shares[0] == {0x11EC, 1216}`, and a
  `0x001D` share of 32 bytes is also present. Run it once against
  `1.8.1-1` first to see it fail (first share `0x001D`), so it is known to bite.
- By RFC 8446 4.2.8 a server that supports the hybrid can then select it
  without a retry, but this proves the **offer**, not the server's choice.

**If "negotiated" must be literal (open question for the user):** run
`openssl s_server` (OpenSSL ≥ 3.5 has X25519MLKEM768; check the version in
`e2e/tools.Dockerfile`'s `node:22-trixie` base, which may lack the `openssl`
CLI) with a throwaway self-signed certificate made at container start,
`-groups X25519MLKEM768:X25519 -trace`, and assert from
`docker compose logs` that the ServerHello's `key_share` names
X25519MLKEM768 and that there was no HelloRetryRequest. In TLS 1.3 the
ServerHello (with the chosen group) precedes the certificate, so this works
even though agentgateway then refuses the untrusted certificate; to have
the call succeed instead, give the agentgateway service
`SSL_CERT_FILE=<test CA>` (rustls-native-certs 0.8.5, the version in the
pinned agentgateway, honours it; it replaces all roots in that container).
Costs: log parsing, a new service, OpenSSL's server-side group choice rules.

### Fork release steps (exact)

1. In `C:\Users\arind\Projects\agentgateway-sekisho` (branch
   `sekisho/v1.8.1`, head `7c706b39`): `git cherry-pick -x bb98295b`
   (keeps John Howard as author; `-x` records the upstream commit).
2. **User:** push the branch by URL:
   `git push https://github.com/arindamchoudhury/agentgateway.git sekisho/v1.8.1`.
3. **User (or Claude after a yes):** `git tag sekisho-v1.8.1-2` on that
   commit and push the tag to the same URL. Never a `v*.*.*` tag. The tag
   triggers `.github/workflows/sekisho-image.yml` (on push of `sekisho-v*`):
   amd64 + arm64 builds pushed by digest, then
   `docker buildx imagetools create -t ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-2`
   (tag = ref name minus `sekisho-v`) and `imagetools inspect`.
   Note: `sekisho-v1.8.1-1` is on `a4e6d82b`; the Node 24 workflow change
   (`7c706b39`) has never run on a tag, so `-2` is its first run: watch it.
4. **User:** read the image index digest (`docker buildx imagetools inspect
   ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-2`, or the
   workflow's last step; use the index digest, not a per-arch one).
5. Pin: `e2e/docker-compose.yml:137`
   `ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-2@sha256:<index>`
   (comment at 136: three fixes). Update `.claude/CLAUDE.md` pin row;
   `.claude/skills/working-with-agentgateway/SKILL.md:20-24` (tag, digest,
   the fixes list + #4670) and its "After a bump" list (re-run the hybrid
   test; drop the #4670 patch at the first release containing it);
   `docs/running.md:15` ("v1.8.1 with two fixes"); `CLAUDE.local.md`
   "Patched agentgateway" (head, tag). No schema or catalog change
   (`crates/sekisho-gateway/schema/agentgateway-v1.8.1.config.schema.json`
   unchanged; the commit touches no `schema/`).
6. Re-run every e2e suite once in WSL2 (`e2e`, `hosts`, `people`, `mcp`,
   `a2a`, …, `scale` last on a fresh stack). In WSL set `DOCKER_CONFIG` to a
   directory holding `{}` (credential helper issue).

---

## Risks

- **ES384 latency** on the hooks' hot path (about +1 ms per verification,
  two per model call): without a verified-token cache the 5 ms latency
  tests may fail. Measured on Windows; re-measure in WSL2.
- Rolling upgrade: an old replica fails on a 97-byte public key.
- External A2A agents that pinned `EdDSA` break at the switch (docs note).
- Audit patterns in `decisions.tsv` tied to "EdDSA" wording.
- The image workflow's first run with the Node 24 actions.
- The recorder test proves the offer, not the server's choice (see above).

## Recommended task breakdown (Sonnet implementer)

1. **A1, core types (TDD):** `SigningAlgorithm`, `SigningKey`/`PublicKey`
   for both algorithms, `to_jwk`/`from_jwk`, `issue`/`verify` with the
   algorithm pinned per key, in `session_token.rs` and `caller_token.rs`;
   add `p384` 0.13.1; tests 1–6 above. `cargo test -p sekisho-core`.
2. **A2, store:** migration 0021, `signing_keys.rs` per-algorithm
   read/write, rotation on algorithm mismatch; test 7. Run
   `pin-versions.sh --lock --since HEAD`.
3. **A3, callers and tests:** fix every compile error in auth, hooks,
   server, testkit, e2e; replace hand-parsed JWKS with
   `PublicKey::from_jwk`; dex tests; oauth JWKS test asserts EC/P-384/ES384;
   test 8.
4. **A4, verified-token cache** in `AuthCache` (record as our call) and the
   latency e2e in WSL2.
5. **A5, docs:** people-and-sign-in, a2a-agents (PyJWT `ES384`), SKILL.md
   row, design wording, decisions.tsv patterns; run `auditing-sekisho-docs`.
6. **B1, fork:** cherry-pick (Claude, after the user's yes), push branch
   and tag (user), digest (user).
7. **B2, recorder + e2e test:** `sekisho-mock-model` `:8443` recorder and
   `/_tls/hellos`, compose port if needed, `hosts` test; prove it fails on
   `1.8.1-1`, passes on `1.8.1-2`.
8. **B3, pin and docs:** compose digest, CLAUDE.md, SKILL.md, running.md,
   CLAUDE.local.md; full e2e once in WSL2.

## Open questions for the user

1. Is a ClientHello recorder (proves the hybrid is offered first with a key
   share) enough for D331's "proves the hybrid is negotiated", or do you want
   the heavier `openssl s_server` check of the ServerHello?
2. Accept a verified-token cache to absorb ES384's ~1 ms verify cost, or
   prefer ring for verification, or accept the extra latency?
3. Upgrade rule: "all replicas together" in the docs, or make old-format
   readers tolerant?
4. jsonwebtoken 12.0.0 (old enough) exists; stay on 11.1.0 for this task?
