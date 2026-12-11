### Task 1: Workspace and core domain types

**Files:**
- Create: `Cargo.toml`, `rust-toolchain.toml`, `crates/sekisho-core/Cargo.toml`, `crates/sekisho-core/src/{lib,names,money,window,formats}.rs`

**Interfaces:**
- Produces:
  - `names::EnvName::parse(&str) -> Result<EnvName, NameError>`, `.as_str()`; same for `ProviderName`. `ModelName::parse` allows `^[A-Za-z0-9][A-Za-z0-9._:/-]{0,127}$`.
  - `money::MicroUsd(pub i64)`, deriving `Copy, Debug, PartialEq, Eq, PartialOrd, Ord`; `MicroUsd::from_usd_str(&str) -> Result<MicroUsd, MoneyError>`; `Display` prints `$0.004500`.
  - `window::WindowKind { Day, Week, Month }`; `window::BudgetWindow { kind: WindowKind, calendar: bool }`; `BudgetWindow::current(&self, now: OffsetDateTime, created_at: OffsetDateTime) -> (OffsetDateTime, OffsetDateTime)` returning `[start, end)`.
  - `formats::ApiFormat { Anthropic, OpenAi, Gemini }` with `path_segment() -> &'static str` (`anthropic`, `openai`, `gemini`); `formats::ProviderKind { Anthropic, OpenAi, Gemini, OpenAiCompatible }` with `api_format() -> ApiFormat` (`OpenAiCompatible → OpenAi`) and serde `snake_case`.

- [ ] **Step 1: Write the failing tests** in each module's `#[cfg(test)]`:

```rust
#[test] fn env_name_rules() {
    assert!(EnvName::parse("data-team").is_ok());
    for bad in ["", "Data", "-x", "x-", "a_b", &"a".repeat(64)] { assert!(EnvName::parse(bad).is_err(), "{bad}"); }
}
#[test] fn usd_parsing() {
    assert_eq!(MicroUsd::from_usd_str("0.0045").unwrap(), MicroUsd(4500));
    assert_eq!(MicroUsd::from_usd_str("250").unwrap(), MicroUsd(250_000_000));
    assert!(MicroUsd::from_usd_str("0.0000001").is_err()); // below 1 micro-USD
    assert!(MicroUsd::from_usd_str("-1").is_err());
    assert_eq!(MicroUsd(4500).to_string(), "$0.004500");
}
#[test] fn calendar_month_rolls_over_at_utc_midnight() {
    let w = BudgetWindow { kind: WindowKind::Month, calendar: true };
    let (s, e) = w.current(datetime!(2027-01-31 23:59:59 UTC), datetime!(2026-06-15 0:00 UTC));
    assert_eq!((s, e), (datetime!(2027-01-01 0:00 UTC), datetime!(2027-02-01 0:00 UTC)));
}
#[test] fn calendar_week_starts_monday() {
    let w = BudgetWindow { kind: WindowKind::Week, calendar: true };
    assert_eq!(w.current(datetime!(2026-11-08 12:00 UTC), datetime!(2026-01-01 0:00 UTC)).0, datetime!(2026-11-02 0:00 UTC));
}
#[test] fn rolling_window_aligns_to_creation() {
    let w = BudgetWindow { kind: WindowKind::Day, calendar: false };
    let (s, e) = w.current(datetime!(2026-11-08 09:00 UTC), datetime!(2026-11-01 10:30 UTC));
    assert_eq!((s, e), (datetime!(2026-11-07 10:30 UTC), datetime!(2026-11-08 10:30 UTC)));
}
#[test] fn provider_formats() {
    assert_eq!(ProviderKind::OpenAiCompatible.api_format(), ApiFormat::OpenAi);
    assert_eq!(ApiFormat::Gemini.path_segment(), "gemini");
}
```

- [ ] **Step 2: Run** `cargo test -p sekisho-core` — Expected: FAIL (modules not defined).
- [ ] **Step 3: Implement** the types above. Rolling windows use fixed lengths (1 d, 7 d, 30 d) counted from `created_at`; calendar windows use UTC. Use `time` with the `macros` feature for tests.
- [ ] **Step 4: Run** `cargo test -p sekisho-core` — Expected: PASS. Also `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean.
- [ ] **Step 5: Commit** `Cargo.toml rust-toolchain.toml crates/sekisho-core` — `feat(core): workspace and domain types`.

