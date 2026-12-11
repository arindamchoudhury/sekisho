### Task 2: Keys and secret encryption

**Files:**
- Create: `crates/sekisho-core/src/keys.rs`, `crates/sekisho-core/src/secret_box.rs`

**Interfaces:**
- Produces:
  - `keys::EnvKeyId(String)` (12 chars, lowercase base32).
  - `keys::GeneratedKey { id: EnvKeyId, token: String, secret_sha256: [u8; 32] }`, where the token is `sek_<id>_<secret>` and the secret is 32 random bytes, base64url without padding.
  - `keys::generate_key() -> GeneratedKey`; `keys::parse_token(&str) -> Option<(EnvKeyId, String)>`; `keys::hash_secret(&str) -> [u8; 32]`; `keys::verify_secret(&str, &[u8; 32]) -> bool` (constant-time).
  - `keys::KeyState { Active, Suspended, Expired, Revoked }`; `keys::effective_state(revoked_at: Option<OffsetDateTime>, suspended: bool, expires_at: Option<OffsetDateTime>, now: OffsetDateTime) -> KeyState`, with priority Revoked → Expired → Suspended → Active.
  - `secret_box::SecretBox::from_base64_key(&str) -> Result<SecretBox, SecretError>`; `.seal(&[u8]) -> Vec<u8>` (12-byte nonce ‖ ciphertext); `.open(&[u8]) -> Result<Vec<u8>, SecretError>`.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn token_round_trip() {
    let k = generate_key();
    assert!(k.token.starts_with("sek_"));
    let (id, secret) = parse_token(&k.token).unwrap();
    assert_eq!(id, k.id);
    assert!(verify_secret(&secret, &k.secret_sha256));
    assert!(!verify_secret("wrong", &k.secret_sha256));
}
#[test] fn parse_rejects_garbage() { for t in ["", "sek_", "Bearer sek_x", "sek_short_secret!", "ek_abcdefghijkl_x"] { assert!(parse_token(t).is_none(), "{t}"); } }
#[test] fn state_priority() {
    let now = datetime!(2026-11-08 12:00 UTC);
    assert_eq!(effective_state(Some(now), true, Some(now), now), KeyState::Revoked);
    assert_eq!(effective_state(None, true, Some(now), now), KeyState::Expired); // expiry instant counts as expired
    assert_eq!(effective_state(None, true, None, now), KeyState::Suspended);
    assert_eq!(effective_state(None, false, None, now), KeyState::Active);
}
#[test] fn secret_box_round_trip_and_tamper() {
    let b = SecretBox::from_base64_key(&B64.encode([7u8; 32])).unwrap();
    let sealed = b.seal(b"sk-test");
    assert_eq!(b.open(&sealed).unwrap(), b"sk-test");
    let mut bad = sealed.clone(); *bad.last_mut().unwrap() ^= 1;
    assert!(b.open(&bad).is_err());
    assert!(SecretBox::from_base64_key("too-short").is_err());
}
```

- [ ] **Step 2: Run** `cargo test -p sekisho-core keys secret_box` — Expected: FAIL.
- [ ] **Step 3: Implement** with `rand` (OS RNG), `sha2`, `base64` (URL_SAFE_NO_PAD), `aes-gcm` (random nonce per seal).
- [ ] **Step 4: Run** `cargo test -p sekisho-core` — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-core` — `feat(core): environment keys and secret box`.

