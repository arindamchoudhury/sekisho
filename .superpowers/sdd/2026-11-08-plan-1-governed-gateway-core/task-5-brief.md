### Task 5: Budgets and spend accounting

**Files:**
- Create: `crates/sekisho-store/src/budgets.rs`, `tests/budgets.rs`

**Interfaces:**
- Consumes: Task 1 `BudgetWindow`, `MicroUsd`.
- Produces:
  - `BudgetScope { Person { person: String, environment: Option<EnvName> }, Environment(EnvName), Key(EnvKeyId) }`
  - `NewBudget { name: String, scope: BudgetScope, limit: MicroUsd, window: BudgetWindow }`
  - `Budget { id: Uuid, name, scope, limit, window, created_at }`
  - `create_budget`, `list_budgets()`, `delete_budget(Uuid)`
  - `applicable_budgets(env: &EnvName, key: &EnvKeyId, person: &str) -> Result<Vec<Budget>>`: environment budgets for `env`, key budgets for `key`, person budgets for `person` with `environment` equal to `env` or `None`
  - `Charged { budget: Uuid, before: MicroUsd, after: MicroUsd }`, deriving `Clone, Debug, PartialEq, Eq`
  - `charge(&[Uuid], amount: MicroUsd, now: OffsetDateTime) -> Result<Vec<Charged>>`: one atomic `INSERT … ON CONFLICT DO UPDATE SET spent = spent + $amount … RETURNING spent_micro_usd` per budget and current window. `after` is the returned total and `before` is `after - amount`, so no second read is needed. Because each update is atomic, for any threshold `t` exactly one charge sees `before < t <= after`. Plan 6 uses this to send budget alerts (design 9.6); plan 1's callers ignore the value.
  - `BudgetStatus { budget: Budget, spent: MicroUsd, resets_at: OffsetDateTime }` with `exhausted() -> bool` (`spent >= limit`)
  - `status(&[Budget], now) -> Result<Vec<BudgetStatus>>`

- [ ] **Step 1: Write the failing tests:**

```rust
#[tokio::test] async fn applicable_budgets_by_scope() { /* env, key, person-in-env, person-global, person-other-env → first four apply */ }
#[tokio::test] async fn charge_and_exhaust() {
    let b = budget(&store, BudgetScope::Environment(env.clone()), "0.01", WindowKind::Month).await;
    for _ in 0..3 { store.charge(&[b.id], MicroUsd(4500), now).await.unwrap(); }
    let s = &store.status(&[b.clone()], now).await.unwrap()[0];
    assert_eq!(s.spent, MicroUsd(13500)); assert!(s.exhausted());
    assert_eq!(s.resets_at, datetime!(2026-12-01 0:00 UTC)); // now = 2026-11-08, calendar month
    let c = store.charge(&[b.id], MicroUsd(500), now).await.unwrap();
    assert_eq!(c, vec![Charged { budget: b.id, before: MicroUsd(13500), after: MicroUsd(14000) }]);
}
#[tokio::test] async fn concurrent_charges_are_not_lost() {
    let tasks: Vec<_> = (0..50).map(|_| { let s = store.clone(); let id = b.id; tokio::spawn(async move { s.charge(&[id], MicroUsd(100), now).await }) }).collect();
    for t in tasks { t.await.unwrap().unwrap(); }
    assert_eq!(store.status(&[b], now).await.unwrap()[0].spent, MicroUsd(5000));
}
#[tokio::test] async fn threshold_crossed_exactly_once() {
    // 50 concurrent charges of 100: exactly one sees spend pass 3200, standing in for any alert threshold
    let tasks: Vec<_> = (0..50).map(|_| { let s = store.clone(); let id = b.id; tokio::spawn(async move { s.charge(&[id], MicroUsd(100), now).await }) }).collect();
    let mut crossed = 0;
    for t in tasks { for c in t.await.unwrap().unwrap() { if c.before < MicroUsd(3200) && c.after >= MicroUsd(3200) { crossed += 1; } } }
    assert_eq!(crossed, 1);
}
#[tokio::test] async fn spend_resets_in_new_window() { /* charge in Nov, status at 2026-12-01 00:00 UTC → spent 0 */ }
```

- [ ] **Step 2: Run** `cargo test -p sekisho-store --test budgets` — Expected: FAIL.
- [ ] **Step 3: Implement.** The window start is computed in Rust with `BudgetWindow::current`, then stored as `window_start`.
- [ ] **Step 4: Run** the same command — Expected: PASS.
- [ ] **Step 5: Commit** `crates/sekisho-store` — `feat(store): budgets and spend accounting`.

