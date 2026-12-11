"""Minors: a key an admin suspended holds against its owner."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-store/src/keys.rs', [
    ('''    pub suspended: bool,
    pub revoked_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    /// Whether the owner may use''', '''    pub suspended: bool,
    /// An admin suspended the key: only an admin resumes it.
    pub suspended_by_admin: bool,
    pub revoked_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    /// Whether the owner may use'''),
    ('''         k.suspended, k.revoked_at, k.created_at, k.secret_sha256 \\''',
     '''         k.suspended, k.suspended_by_admin, k.revoked_at, k.created_at, k.secret_sha256 \\'''),
    ('''        suspended: row.try_get("suspended")?,
        revoked_at: row.try_get("revoked_at")?,''', '''        suspended: row.try_get("suspended")?,
        suspended_by_admin: row.try_get("suspended_by_admin")?,
        revoked_at: row.try_get("revoked_at")?,'''),
    ('''    /// Suspends or resumes a key. A revoked key stays revoked: `Conflict("revoked")`.
    pub async fn set_suspended(&self, id: &EnvKeyId, suspended: bool) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let revoked_at: Option<OffsetDateTime> =
            sqlx::query_scalar("select revoked_at from env_keys where id = $1 for update")
                .bind(id.as_str())
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(StoreError::NotFound)?;
        if revoked_at.is_some() {
            return Err(StoreError::Conflict("revoked".into()));
        }
        sqlx::query("update env_keys set suspended = $2 where id = $1")
            .bind(id.as_str())
            .bind(suspended)
            .execute(&mut *tx)
            .await?;
        notify(&mut tx, ChangeKind::Keys).await?;
        tx.commit().await?;
        Ok(())
    }''', '''    /// An admin suspends or resumes a key. An admin's suspension holds
    /// against the key's owner ([`Store::set_suspended_by_owner`]). A revoked
    /// key stays revoked: `Conflict("revoked")`.
    pub async fn set_suspended(&self, id: &EnvKeyId, suspended: bool) -> Result<()> {
        self.suspend(id, suspended, true).await
    }

    /// The key's owner suspends or resumes it. A key an admin suspended stays
    /// suspended: `Conflict`.
    pub async fn set_suspended_by_owner(&self, id: &EnvKeyId, suspended: bool) -> Result<()> {
        self.suspend(id, suspended, false).await
    }

    async fn suspend(&self, id: &EnvKeyId, suspended: bool, by_admin: bool) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let (revoked_at, admin_suspended): (Option<OffsetDateTime>, bool) = sqlx::query_as(
            "select revoked_at, suspended_by_admin from env_keys where id = $1 for update",
        )
        .bind(id.as_str())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        if revoked_at.is_some() {
            return Err(StoreError::Conflict("revoked".into()));
        }
        if !by_admin && !suspended && admin_suspended {
            return Err(StoreError::Conflict(
                "an admin suspended this key; an admin can resume it".into(),
            ));
        }
        // An admin's suspension is kept when the owner suspends the key too.
        let by_admin_now = if by_admin { suspended } else { admin_suspended };
        sqlx::query("update env_keys set suspended = $2, suspended_by_admin = $3 where id = $1")
            .bind(id.as_str())
            .bind(suspended)
            .bind(by_admin_now)
            .execute(&mut *tx)
            .await?;
        notify(&mut tx, ChangeKind::Keys).await?;
        tx.commit().await?;
        Ok(())
    }'''),
])
edit('crates/sekisho-server/src/api/me.rs', [
    ('''        "suspend" => store.set_suspended(&id, true).await?,
        "resume" => store.set_suspended(&id, false).await?,''', '''        "suspend" => store.set_suspended_by_owner(&id, true).await?,
        "resume" => store.set_suspended_by_owner(&id, false).await?,'''),
])
edit('crates/sekisho-server/src/api/keys.rs', [
    ('''    suspended: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    expires_at''', '''    suspended: bool,
    /// An admin suspended it: only an admin resumes it.
    suspended_by_admin: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    expires_at'''),
    ('''            suspended: k.suspended,
            expires_at''', '''            suspended: k.suspended,
            suspended_by_admin: k.suspended_by_admin,
            expires_at'''),
])
print('ok')
