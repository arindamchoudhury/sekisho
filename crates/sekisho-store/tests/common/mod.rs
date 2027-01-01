//! The shared test store lives in `sekisho-testkit`.

#![allow(unused_imports)] // each test file uses a different part

pub mod log;

pub use sekisho_testkit::people::person;
pub use sekisho_testkit::{TEST_ENCRYPTION_KEY, TestStore, store, store_on_own_server};

/// Who saves environments in these tests. `github/eng`, the GitHub group
/// they sign in with, is the access group the tests' environments have.
#[allow(dead_code)]
pub async fn admin(store: &sekisho_store::Store) -> uuid::Uuid {
    person(store, "admin@example.com", &["eng"]).await
}

/// Dex refuses `user` the token stored now, or none is.
#[allow(dead_code)]
pub async fn idp_refuses(
    store: &sekisho_store::Store,
    sb: &sekisho_core::secret_box::SecretBox,
    user: uuid::Uuid,
    now: time::OffsetDateTime,
    ctx: &sekisho_core::audit::AuditContext,
) {
    let lock = store.lock_dex_token(sb, user).await.unwrap();
    let seen = lock.seen().clone();
    drop(lock);
    assert!(store.mark_idp_refused(user, &seen, now, ctx).await.unwrap());
}
