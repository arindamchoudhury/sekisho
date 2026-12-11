"""Minors: a reused authorisation code ends the session it issued."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-store/src/sessions.rs', [
    ('''async fn end_session_in(''', '''pub(crate) async fn end_session_in('''),
])

s = open('crates/sekisho-store/src/oauth_state.rs', encoding='utf-8').read()
start = s.index('    /// What the code grants, once, within [`CODE_LIFETIME`].')
end = s.index('    /// Starts the device flow for a client.')
new = '''    /// What the code grants, once, within [`CODE_LIFETIME`]. A code that
    /// comes back used ends the session it issued (RFC 6749 section 4.1.2),
    /// or, if that isn't recorded yet, is marked so that recording it ends it
    /// ([`Store::record_code_session`]).
    pub async fn take_code(&self, code: &str, now: OffsetDateTime) -> Result<Option<CodeGrant>> {
        let code_sha256 = hash_secret(code);
        let mut tx = self.pool.begin().await?;
        let row: Option<(String, String, String, Uuid)> = sqlx::query_as(
            "update auth_codes set used_at = $2 \\
             where code_sha256 = $1 and used_at is null and expires_at > $2 \\
             returning client_id, redirect_uri, code_challenge, user_id",
        )
        .bind(&code_sha256[..])
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some((client_id, redirect_uri, code_challenge, user)) = row {
            tx.commit().await?;
            return Ok(Some(CodeGrant {
                client_id,
                redirect_uri,
                code_challenge,
                user,
            }));
        }
        let reused: Option<Option<Uuid>> = sqlx::query_scalar(
            "update auth_codes set reused_at = coalesce(reused_at, $2) \\
             where code_sha256 = $1 and used_at is not null returning session_id",
        )
        .bind(&code_sha256[..])
        .bind(now)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(Some(session)) = reused {
            end_session_in(&mut tx, &session, "code_reused", now).await?;
        }
        tx.commit().await?;
        Ok(None)
    }

    /// Records the session a code issued. `false` if the code came back
    /// meanwhile: the session has then ended (`code_reused`).
    pub async fn record_code_session(
        &self,
        code: &str,
        session: Uuid,
        now: OffsetDateTime,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let reused: Option<Option<OffsetDateTime>> = sqlx::query_scalar(
            "update auth_codes set session_id = $2 where code_sha256 = $1 returning reused_at",
        )
        .bind(&hash_secret(code)[..])
        .bind(session)
        .fetch_optional(&mut *tx)
        .await?;
        let kept = !matches!(reused, Some(Some(_)));
        if !kept {
            end_session_in(&mut tx, &session, "code_reused", now).await?;
        }
        tx.commit().await?;
        Ok(kept)
    }

'''
s = s[:start] + new + s[end:]
open('crates/sekisho-store/src/oauth_state.rs', 'w', encoding='utf-8', newline='\n').write(s)

edit('crates/sekisho-auth/src/tokens.rs', [
    ('''    info!(user = %grant.user, session = %session.id, "opened a session");''', '''    match state.store.record_code_session(code, session.id, now).await {
        Ok(true) => {}
        Ok(false) => {
            warn!(user = %grant.user, "an authorisation code came back while it was redeemed: its session has ended");
            return invalid_grant();
        }
        Err(e) => return server_error(&e),
    }
    info!(user = %grant.user, session = %session.id, "opened a session");'''),
])
print('ok')
