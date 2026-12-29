//! The token a call carries, refreshed when needed, and revocation.

use std::time::Duration;

use sekisho_core::audit::AuditContext;
use sekisho_core::secret::Secret;
use sekisho_store::{
    ConnectionKey, ConnectionLock, Disconnected, IssuedBy, NewConnection, ScopeCap,
};
use time::OffsetDateTime;
use tracing::{error, warn};
use uuid::Uuid;

use crate::McpState;
use crate::http_client::{ClientAuth, post_form};
use crate::scopes::OFFLINE_ACCESS;

/// Under agentgateway's exchange timeout.
pub(crate) const REFRESH_TIMEOUT: Duration = Duration::from_secs(10);
/// Refresh a token with less than this left.
const MARGIN: time::Duration = time::Duration::seconds(60);

#[derive(Debug)]
pub enum Upstream {
    Token(Secret),
    NotConnected,
    NeedsSignIn,
    Unavailable,
}

/// Granted scopes outside the cap; `offline_access` never counts.
pub(crate) fn beyond(cap: &ScopeCap, granted: &[String]) -> Vec<String> {
    let Some(cap) = &cap.0 else {
        return Vec::new();
    };
    granted
        .iter()
        .filter(|s| *s != OFFLINE_ACCESS && !cap.contains(s))
        .cloned()
        .collect()
}

/// Tries each token once (RFC 7009). Whether the server took them all.
pub(crate) async fn revoke(
    s: &McpState,
    by: &IssuedBy,
    client: &ClientAuth<'_>,
    allow_private: bool,
    tokens: &[Secret],
) -> bool {
    let Some(endpoint) = &by.revocation_endpoint else {
        return false;
    };
    let mut all = true;
    for token in tokens {
        let params = [("token", token.expose())];
        let answer = post_form(s, endpoint.as_str(), allow_private, client, &params).await;
        if !matches!(answer, Ok((200, _))) {
            warn!(issuer = %by.issuer, "couldn't revoke a token");
            all = false;
        }
    }
    all
}

async fn revoke_gone(s: &McpState, gone: &Disconnected) -> bool {
    let (Some(by), Some(client)) = (&gone.issued_by, &gone.client) else {
        return false;
    };
    let auth = ClientAuth {
        id: &client.client_id,
        secret: client.secret.as_ref(),
        secret_in_body: by.secret_in_body,
    };
    revoke(s, by, &auth, gone.allow_private, &gone.tokens).await
}

/// Deletes the person's connection, then revokes at the server. `None` when
/// they have no such connection; else whether the server revoked it.
pub async fn disconnect(
    s: &McpState,
    user: Uuid,
    id: Uuid,
    ctx: &AuditContext,
) -> Result<Option<bool>, sekisho_store::StoreError> {
    let Some(gone) = s.store.disconnect(&s.secret_box, user, id, ctx).await? else {
        return Ok(None);
    };
    Ok(Some(revoke_gone(s, &gone).await))
}

/// Revokes the tokens of connections retired since the last time.
pub async fn revoke_retired(s: &McpState) -> Result<(), sekisho_store::StoreError> {
    loop {
        let batch = s.store.take_revocations(&s.secret_box, 20).await?;
        if batch.is_empty() {
            return Ok(());
        }
        for gone in &batch {
            revoke_gone(s, gone).await;
        }
    }
}

/// The token to call the server with. Refreshes first when it has under
/// 60 s left, on a task the caller can't cancel.
pub async fn upstream_token(s: &McpState, key: &ConnectionKey) -> Upstream {
    let (s, key) = (s.clone(), key.clone());
    tokio::spawn(async move { token(&s, &key).await })
        .await
        .unwrap_or(Upstream::Unavailable)
}

async fn signed_out(lock: ConnectionLock) -> Upstream {
    match lock.needs_sign_in(None).await {
        Ok(()) => Upstream::NeedsSignIn,
        Err(e) => {
            error!(error = %e, "couldn't mark a connection");
            Upstream::Unavailable
        }
    }
}

async fn token(s: &McpState, key: &ConnectionKey) -> Upstream {
    let locked = match s.store.lock_connection(key).await {
        Ok(Some(lock)) => lock,
        Ok(None) => return Upstream::NotConnected,
        Err(e) => {
            error!(error = %e, "couldn't read a connection");
            return Upstream::Unavailable;
        }
    };
    let held = locked
        .signed_out()
        .and_then(|out| Ok((out, locked.tokens(&s.secret_box)?)));
    let (out, held) = match held {
        Ok(held) => held,
        Err(e) => {
            error!(error = %e, "couldn't read a connection");
            return Upstream::Unavailable;
        }
    };
    if out {
        return Upstream::NeedsSignIn;
    }
    let now = OffsetDateTime::now_utc();
    let expires = held.expires_at;
    if held.issued_by.is_none() || expires.is_none_or(|at| at - now > MARGIN) {
        return Upstream::Token(held.access);
    }
    let still_good = expires.is_some_and(|at| at > now);
    let (Some(by), Some(refresh)) = (held.issued_by.clone(), held.refresh.clone()) else {
        return if still_good {
            Upstream::Token(held.access)
        } else {
            signed_out(locked).await
        };
    };
    let old = |access: Secret| {
        if still_good {
            Upstream::Token(access)
        } else {
            Upstream::Unavailable
        }
    };
    let client = s.store.oauth_client_by_id(&s.secret_box, by.client).await;
    let server = s.store.remote_server(key.entry).await;
    let (Ok(Some(client)), Ok(Some(server))) = (client, server) else {
        return old(held.access);
    };
    let auth = ClientAuth {
        id: &client.client_id,
        secret: client.secret.as_ref(),
        secret_in_body: by.secret_in_body,
    };
    let params = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.expose()),
        ("resource", by.resource.as_str()),
    ];
    let request = post_form(
        s,
        by.token_endpoint.as_str(),
        server.allow_private,
        &auth,
        &params,
    );
    let (status, body) = match tokio::time::timeout(s.refresh_timeout, request).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(e)) => {
            warn!(error = %e, "couldn't refresh a connection");
            return old(held.access);
        }
        Err(_) => {
            warn!("a refresh timed out");
            return old(held.access);
        }
    };
    if body["error"] == "invalid_grant" {
        return signed_out(locked).await;
    }
    let Some(access) = body["access_token"].as_str().filter(|_| status == 200) else {
        warn!(status, "a refresh wasn't answered with a token");
        return old(held.access);
    };
    let new = NewConnection {
        access: Secret::new(access),
        refresh: body["refresh_token"]
            .as_str()
            .map(Secret::new)
            .or(Some(refresh.clone())),
        expires_at: body["expires_in"]
            .as_i64()
            .map(|secs| now + time::Duration::seconds(secs)),
        scopes: body["scope"].as_str().map_or(held.scopes, |scope| {
            scope.split_whitespace().map(str::to_owned).collect()
        }),
        issued_by: Some(by.clone()),
    };
    if !beyond(&key.cap, &new.scopes).is_empty() {
        let tokens: Vec<Secret> = new.refresh.iter().chain([&new.access]).cloned().collect();
        revoke(s, &by, &auth, server.allow_private, &tokens).await;
        return signed_out(locked).await;
    }
    save(s, locked, &new).await;
    Upstream::Token(new.access)
}

/// Keeps a rotated token, trying again after 100 ms and 400 ms, with the
/// row held throughout so nothing sends the old one again.
async fn save(s: &McpState, mut lock: ConnectionLock, new: &NewConnection) {
    for wait in [100, 400, 0] {
        match lock.try_replace(&s.secret_box, new).await {
            Ok(()) => break,
            Err(e) if wait == 0 => {
                error!(error = %e, "couldn't save a refreshed connection");
                return;
            }
            Err(e) => {
                warn!(error = %e, "couldn't save a refreshed connection; trying again");
                tokio::time::sleep(Duration::from_millis(wait)).await;
            }
        }
    }
    if let Err(e) = lock.commit().await {
        error!(error = %e, "couldn't save a refreshed connection");
    }
}
