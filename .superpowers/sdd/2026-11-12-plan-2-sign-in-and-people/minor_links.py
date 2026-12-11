"""Minors: a setup link is held from its check to its use, and unused links
go when the account is disabled."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-store/src/setup_links.rs', [
    ('''use sekisho_core::keys::{hash_secret, random_secret};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::users::{User, read_user};
use crate::{Result, Store, StoreError};''', '''use std::fmt;

use sekisho_core::keys::{hash_secret, random_secret};
use sqlx::{PgConnection, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::users::{User, read_user};
use crate::{Result, Store, StoreError};

/// A setup link held for its use: another claim of the same link waits
/// until this one is used up, then finds it used, or until this one is
/// dropped, which leaves the link as it was.
pub struct SetupClaim {
    tx: Transaction<'static, Postgres>,
    token_sha256: [u8; 32],
    pub user: User,
    pub make_admin: bool,
}

/// Shows the user and the admin mark only.
impl fmt::Debug for SetupClaim {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetupClaim")
            .field("user", &self.user.id)
            .field("make_admin", &self.make_admin)
            .finish_non_exhaustive()
    }
}

impl SetupClaim {
    /// Uses the link up.
    pub async fn use_up(mut self, now: OffsetDateTime) -> Result<()> {
        sqlx::query("update setup_links set used_at = $2 where token_sha256 = $1")
            .bind(&self.token_sha256[..])
            .bind(now)
            .execute(&mut *self.tx)
            .await?;
        self.tx.commit().await?;
        Ok(())
    }
}

/// Deletes the user's unused links, inside the caller's transaction: when
/// they are disabled, after their sessions.
pub(crate) async fn delete_unused_in(conn: &mut PgConnection, user: &Uuid) -> Result<()> {
    sqlx::query("delete from setup_links where user_id = $1 and used_at is null")
        .bind(user)
        .execute(conn)
        .await?;
    Ok(())
}'''),
    ('''    /// The user an unused, unexpired link is for, and whether it makes them
    /// an admin.
    pub async fn setup_link(
        &self,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<Option<(User, bool)>> {
        let mut conn = self.pool.acquire().await?;
        let link: Option<(Uuid, bool)> = sqlx::query_as(
            "select user_id, make_admin from setup_links \\
             where token_sha256 = $1 and used_at is null and expires_at > $2",
        )''', '''    /// The enabled user an unused, unexpired link is for, and whether it
    /// makes them an admin.
    pub async fn setup_link(
        &self,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<Option<(User, bool)>> {
        let mut conn = self.pool.acquire().await?;
        let link: Option<(Uuid, bool)> = sqlx::query_as(
            "select l.user_id, l.make_admin from setup_links l join users u on u.id = l.user_id \\
             where l.token_sha256 = $1 and l.used_at is null and l.expires_at > $2 \\
             and u.disabled_at is null",
        )'''),
    ('''    /// Uses a link up; `false` if it was used, expired or unknown.
    pub async fn use_setup_link(&self, token: &str, now: OffsetDateTime) -> Result<bool> {
        let used = sqlx::query(
            "update setup_links set used_at = $2 \\
             where token_sha256 = $1 and used_at is null and expires_at > $2",
        )
        .bind(&hash_secret(token)[..])
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(used > 0)
    }''', '''    /// Holds an unused, unexpired link of an enabled user for its use
    /// ([`SetupClaim`]); `None` if there is none.
    pub async fn claim_setup_link(
        &self,
        token: &str,
        now: OffsetDateTime,
    ) -> Result<Option<SetupClaim>> {
        let token_sha256 = hash_secret(token);
        let mut tx = self.pool.begin().await?;
        let link: Option<(Uuid, bool)> = sqlx::query_as(
            "select l.user_id, l.make_admin from setup_links l join users u on u.id = l.user_id \\
             where l.token_sha256 = $1 and l.used_at is null and l.expires_at > $2 \\
             and u.disabled_at is null for update of l",
        )
        .bind(&token_sha256[..])
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((user, make_admin)) = link else {
            return Ok(None);
        };
        let user = read_user(&mut tx, &user).await?;
        Ok(Some(SetupClaim {
            tx,
            token_sha256,
            user,
            make_admin,
        }))
    }'''),
])

edit('crates/sekisho-store/src/lib.rs', [
    ('pub use setup_links::SETUP_LINK_LIFETIME;', 'pub use setup_links::{SETUP_LINK_LIFETIME, SetupClaim};'),
])

edit('crates/sekisho-store/src/users.rs', [
    ('''        if disabled {
            end_user_sessions(&mut tx, id, "disabled", now).await?;
        }''', '''        if disabled {
            end_user_sessions(&mut tx, id, "disabled", now).await?;
            setup_links::delete_unused_in(&mut tx, id).await?;
        }'''),
    ('use crate::sessions::end_user_sessions;\n', 'use crate::sessions::end_user_sessions;\nuse crate::setup_links;\n'),
])

edit('crates/sekisho-store/src/offboarding.rs', [
    ('''        dex_tokens::delete_in(&mut tx, user).await?;
''', '''        dex_tokens::delete_in(&mut tx, user).await?;
        setup_links::delete_unused_in(&mut tx, user).await?;
'''),
    ('use crate::dex_tokens;\n', 'use crate::{dex_tokens, setup_links};\n'),
])

edit('crates/sekisho-auth/src/local.rs', [
    ('''/// `POST /setup/{token}`: the password to Dex, then the link used up.
pub(crate) async fn set_link_password(
    State(state): State<AuthState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let (user, make_admin) = match link_user(&state, &token).await {
        Ok(Some(found)) => found,
        Ok(None) => return link_gone(),
        Err(e) => return store_failed(&e),
    };''', '''/// `POST /setup/{token}`: the password to Dex, then the link used up. The
/// link is held from the start, so a second submission waits and finds it
/// used; a failure leaves it as it was.
pub(crate) async fn set_link_password(
    State(state): State<AuthState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let claim = match state.store.claim_setup_link(&token, state.now()).await {
        Ok(Some(claim)) if claim.user.local && claim.user.local_dex_user_id.is_some() => claim,
        Ok(_) => return link_gone(),
        Err(e) => return store_failed(&e),
    };
    let (user, make_admin) = (claim.user.clone(), claim.make_admin);'''),
    ('''    match state.store.use_setup_link(&token, state.now()).await {
        Ok(true) => {}
        Ok(false) => return link_gone(),
        Err(e) => return store_failed(&e),
    }''', '''    if let Err(e) = claim.use_up(state.now()).await {
        return store_failed(&e);
    }'''),
])

edit('crates/sekisho-store/tests/sign_in_state.rs', [
    ('''    assert!(
        store
            .use_setup_link(&second, t + Duration::days(2))
            .await
            .unwrap()
    );
    assert!(
        !store
            .use_setup_link(&second, t + Duration::days(2))
            .await
            .unwrap()
    );''', '''    let claim = store
        .claim_setup_link(&second, t + Duration::days(2))
        .await
        .unwrap()
        .expect("an unused link");
    assert_eq!((claim.user.id, claim.make_admin), (ada.id, false));
    claim.use_up(t + Duration::days(2)).await.unwrap();
    assert!(
        store
            .claim_setup_link(&second, t + Duration::days(2))
            .await
            .unwrap()
            .is_none()
    );'''),
    ('''    assert!(!store.use_setup_link(&third, late).await.unwrap());''', '''    assert!(store.claim_setup_link(&third, late).await.unwrap().is_none());
    // A dropped claim leaves the link as it was.
    drop(store.claim_setup_link(&third, t).await.unwrap().expect("unused"));
    assert!(store.setup_link(&third, t).await.unwrap().is_some());'''),
])
print('ok')
