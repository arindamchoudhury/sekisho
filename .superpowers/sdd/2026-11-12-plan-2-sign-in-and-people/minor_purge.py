"""Minors: the hourly purge of old sign-in records."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-store/src/oauth_state.rs', [
    ('const EXPIRED_DEVICES_KEPT: Duration = Duration::hours(1);',
     'pub(crate) const EXPIRED_DEVICES_KEPT: Duration = Duration::hours(1);'),
])

edit('crates/sekisho-store/src/sessions.rs', [
    ('''pub const SESSION_IDLE: Duration = Duration::days(30);''', '''pub const SESSION_IDLE: Duration = Duration::days(30);
/// How long sessions that ended or went idle, and setup links used or
/// expired, are kept before [`Store::purge_sign_in_records`] removes them.
pub const SIGN_IN_RECORDS_KEPT: Duration = Duration::days(7);'''),
    ('''    /// Purges sign-in records past use (a first, empty version).
    pub async fn purge_sign_in_records(&self, _now: OffsetDateTime) -> Result<()> {
        Ok(())
    }''', '''    /// Deletes what signing in no longer needs: sessions that ended, or
    /// passed their idle limit, more than [`SIGN_IN_RECORDS_KEPT`] ago; setup
    /// links used or expired as long ago; expired authorisation requests and
    /// codes; device codes an hour past expiry. Returns how many rows went.
    pub async fn purge_sign_in_records(&self, now: OffsetDateTime) -> Result<u64> {
        let kept_since = now - SIGN_IN_RECORDS_KEPT;
        let mut purged = 0;
        for (statement, before) in [
            (
                "delete from sessions \\
                 where ended_at < $1 or (ended_at is null and idle_expires_at < $1)",
                kept_since,
            ),
            (
                "delete from setup_links where used_at < $1 or expires_at < $1",
                kept_since,
            ),
            ("delete from auth_requests where expires_at <= $1", now),
            ("delete from auth_codes where expires_at <= $1", now),
            (
                "delete from device_codes where expires_at <= $1",
                now - EXPIRED_DEVICES_KEPT,
            ),
        ] {
            purged += sqlx::query(statement)
                .bind(before)
                .execute(&self.pool)
                .await?
                .rows_affected();
        }
        Ok(purged)
    }'''),
    ('use crate::notify::{ChangeKind, notify};\n',
     'use crate::notify::{ChangeKind, notify};\nuse crate::oauth_state::EXPIRED_DEVICES_KEPT;\n'),
])

edit('crates/sekisho-store/src/lib.rs', [
    ('''    ENDED_SESSIONS_KEPT, REUSE_GRACE, RefreshCheck, RefreshLock, SESSION_IDLE, Session,''',
     '''    ENDED_SESSIONS_KEPT, REUSE_GRACE, RefreshCheck, RefreshLock, SESSION_IDLE,
    SIGN_IN_RECORDS_KEPT, Session,'''),
])

edit('crates/sekisho-server/src/app.rs', [
    ('''                _ = rotation.tick() => {
                    let now = OffsetDateTime::now_utc();
                    let rotated = state.store().rotate_signing_key(state.secret_box(), now, false).await;
                    if let Err(error) = rotated {
                        tracing::error!(%error, "rotating the signing key failed");
                    }
                }''', '''                _ = rotation.tick() => {
                    let now = OffsetDateTime::now_utc();
                    let rotated = state.store().rotate_signing_key(state.secret_box(), now, false).await;
                    if let Err(error) = rotated {
                        tracing::error!(%error, "rotating the signing key failed");
                    }
                    // Hourly too: what signing in no longer needs.
                    match state.store().purge_sign_in_records(now).await {
                        Ok(0) => {}
                        Ok(purged) => tracing::info!(purged, "purged old sign-in records"),
                        Err(error) => tracing::error!(%error, "purging old sign-in records failed"),
                    }
                }'''),
])
print('ok')
