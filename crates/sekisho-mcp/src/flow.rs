//! The sign-in at a server (D259): from a used link to a stored connection.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sekisho_core::audit::{Actor, AuditContext};
use sekisho_core::keys::{hash_secret, random_secret, verify_secret};
use sekisho_core::secret::Secret;
use sekisho_store::{
    ConnectFlow, ConnectLink, ConnectionKey, EntryKey, IssuedBy, NewConnection, RemoteServer,
    ScopeCap, ServerSignIn, StoreError,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use url::Url;
use uuid::Uuid;

use crate::clients::{client_for, redirect_uri};
use crate::connections::{beyond, revoke};
use crate::discovery::{Discovered, discover};
use crate::http_client::{ClientAuth, post_form};
use crate::{About, BeyondCap, ConnectError, McpState, choose_scopes};

/// Where to send the browser, and the cookie that binds the answer to it.
#[derive(Debug)]
pub struct Started {
    pub location: Url,
    /// Names the flow, and its cookie.
    pub state: String,
    pub browser: String,
}

/// What the server's redirect carried.
#[derive(Clone, Debug)]
pub struct Answer {
    pub state: String,
    pub code: Option<String>,
    pub error: Option<String>,
    pub iss: Option<String>,
}

#[derive(Debug)]
pub struct Done {
    /// The server's name.
    pub server: String,
    /// The consent page to return to.
    pub consent: Option<String>,
}

/// What a flow keeps besides its secrets.
#[derive(Serialize, Deserialize)]
struct Kept {
    found: Discovered,
    client: Uuid,
    scopes: Vec<String>,
    user: Uuid,
    entry: Uuid,
    url: String,
    cap: Option<Vec<String>>,
    consent: Option<String>,
}

pub(crate) fn s256(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

async fn remote(s: &McpState, entry: Uuid) -> Result<RemoteServer, ConnectError> {
    s.store
        .remote_server(entry)
        .await?
        .ok_or(ConnectError::NoSuchServer)
}

/// Finds the server's sign-in and starts one for the person of `link`,
/// which the caller has used up. `ctx` is that person's; a refusal is
/// recorded here.
pub async fn start(
    s: &McpState,
    link: &ConnectLink,
    link_sha256: [u8; 32],
    consent: Option<String>,
    ctx: &AuditContext,
) -> Result<Started, ConnectError> {
    let mut server = None;
    let started = begin(s, link, link_sha256, consent, &mut server).await;
    if let Err(why) = &started {
        let about = About {
            person: Some(link.user),
            server: server.as_ref().map(|(key, url)| (key, url.as_str())),
        };
        s.connect_failed(why, about, ctx).await;
    }
    started
}

/// [`start`], filling in the server once it is known.
async fn begin(
    s: &McpState,
    link: &ConnectLink,
    link_sha256: [u8; 32],
    consent: Option<String>,
    known: &mut Option<(EntryKey, String)>,
) -> Result<Started, ConnectError> {
    let target = s.server_of(link.environment, link.entry).await?;
    *known = Some((target.entry.clone(), target.url.clone()));
    if target.sign_in != ServerSignIn::OAuth {
        return Err(ConnectError::NotNeeded);
    }
    let server = remote(s, link.entry).await?;
    let url = Url::parse(&server.url).map_err(|_| ConnectError::NoSuchServer)?;
    let found = discover(&s.outbound, &url, server.allow_private, None)
        .await
        .map_err(ConnectError::Server)?;
    let client = client_for(s, &server, &found).await?;
    let key = ConnectionKey {
        user: link.user,
        entry: link.entry,
        url: target.url.clone(),
        cap: target.cap.clone(),
    };
    let held = s
        .store
        .connections(link.user)
        .await?
        .into_iter()
        .find(|c| c.entry == server.key && c.url == key.url && c.cap == key.cap)
        .map(|c| c.scopes)
        .unwrap_or_default();
    let wanted = (!link.wanted_scopes.is_empty()).then_some(link.wanted_scopes.as_slice());
    let scopes = choose_scopes(
        wanted,
        &found.resource_scopes,
        &held,
        &key.cap,
        &found.server_scopes,
    )
    .map_err(ConnectError::BeyondCap)?;

    let authorize = Url::parse(&found.authorization_endpoint)
        .map_err(|_| ConnectError::Server("its authorization endpoint isn't a URL".into()))?;
    // The browser goes there, but under the same rule as Sekisho's requests.
    let host = authorize
        .host()
        .ok_or_else(|| ConnectError::Server("its authorization endpoint has no host".into()))?;
    let port = authorize.port_or_known_default().unwrap_or(443);
    sekisho_store::address::resolve_checked(&host.to_owned(), port, server.allow_private)
        .await
        .map_err(|why| ConnectError::Server(why.to_string()))?;

    let (state, verifier, browser) = (random_secret(), random_secret(), random_secret());
    let redirect = redirect_uri(&s.public_url);
    let kept = Kept {
        client: client.id,
        scopes: scopes.clone(),
        user: link.user,
        entry: link.entry,
        url: key.url.clone(),
        cap: key.cap.0.clone(),
        consent,
        found,
    };
    let flow = ConnectFlow {
        link: link_sha256,
        browser_sha256: hash_secret(&browser),
        verifier: Secret::new(verifier.clone()),
        issuer: kept.found.issuer.clone(),
        redirect_uri: redirect.clone(),
        generation: s.store.connection_generation(&key).await?,
        metadata: serde_json::to_value(&kept).map_err(|_| ConnectError::NoSuchServer)?,
    };
    s.store
        .save_connect_flow(&s.secret_box, &state, &flow, OffsetDateTime::now_utc())
        .await?;
    let mut location = authorize;
    {
        let mut query = location.query_pairs_mut();
        query.extend_pairs([
            ("response_type", "code"),
            ("client_id", &client.client_id),
            ("redirect_uri", &redirect),
            ("state", &state),
            ("code_challenge", &s256(&verifier)),
            ("code_challenge_method", "S256"),
            ("resource", &kept.found.resource),
        ]);
        if !scopes.is_empty() {
            query.append_pair("scope", &scopes.join(" "));
        }
    }
    Ok(Started {
        location,
        state,
        browser,
    })
}

/// What is known of an answer so far, for its record.
struct Known {
    /// Nobody, until the browser proves to be the one that started.
    ctx: AuditContext,
    person: Option<Uuid>,
    server: Option<(EntryKey, String)>,
}

/// Takes the server's answer, once, in the browser that started. `ctx` names
/// nobody yet: only the browser's cookie says who it is. A refusal is
/// recorded here.
pub async fn finish(
    s: &McpState,
    answer: &Answer,
    cookie: Option<&str>,
    ctx: &AuditContext,
) -> Result<Done, ConnectError> {
    let mut known = Known {
        ctx: ctx.clone(),
        person: None,
        server: None,
    };
    let done = complete(s, answer, cookie, &mut known).await;
    if let Err(why) = &done {
        let about = About {
            person: known.person,
            server: known.server.as_ref().map(|(key, url)| (key, url.as_str())),
        };
        s.connect_failed(why, about, &known.ctx).await;
    }
    done
}

async fn complete(
    s: &McpState,
    answer: &Answer,
    cookie: Option<&str>,
    known: &mut Known,
) -> Result<Done, ConnectError> {
    let flow = s
        .store
        .take_connect_flow(&s.secret_box, &answer.state, OffsetDateTime::now_utc())
        .await?
        .ok_or(ConnectError::Gone)?;
    let kept: Option<Kept> = serde_json::from_value(flow.metadata.clone()).ok();
    if let Some(kept) = &kept {
        known.person = Some(kept.user);
        known.server = s
            .store
            .remote_server(kept.entry)
            .await?
            .map(|server| (server.key, kept.url.clone()));
    }
    if !cookie.is_some_and(|c| verify_secret(c, &flow.browser_sha256)) {
        return Err(ConnectError::OtherBrowser);
    }
    let kept = kept.ok_or(ConnectError::Gone)?;
    let person = match s.store.user(&kept.user).await {
        Ok(person) => person,
        Err(StoreError::NotFound) => return Err(ConnectError::Gone),
        Err(e) => return Err(e.into()),
    };
    known.ctx = known
        .ctx
        .acting(Actor::person(person.id, person.email), None);
    // RFC 9207, before anything else of the answer is looked at.
    match &answer.iss {
        Some(iss) if *iss != flow.issuer => return Err(ConnectError::WrongAnswer),
        None if kept.found.iss_supported => return Err(ConnectError::WrongAnswer),
        _ => {}
    }
    if answer.error.is_some() {
        return Err(ConnectError::Refused);
    }
    let code = answer.code.as_deref().ok_or(ConnectError::Refused)?;
    let server = remote(s, kept.entry).await?;
    let client = s
        .store
        .oauth_client_by_id(&s.secret_box, kept.client)
        .await?
        .ok_or(ConnectError::Gone)?;
    let auth = ClientAuth {
        id: &client.client_id,
        secret: client.secret.as_ref(),
        secret_in_body: kept.found.secret_in_body,
    };
    let (status, body) = post_form(
        s,
        &kept.found.token_endpoint,
        server.allow_private,
        &auth,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &flow.redirect_uri),
            ("code_verifier", flow.verifier.expose()),
            ("resource", &kept.found.resource),
        ],
    )
    .await
    .map_err(ConnectError::Server)?;
    let Some(access) = body["access_token"].as_str().filter(|_| status == 200) else {
        return Err(ConnectError::Refused);
    };
    // RFC 6749 section 5.1: no scope means what was asked for.
    let granted: Vec<String> = match body["scope"].as_str() {
        Some(scope) => scope.split_whitespace().map(str::to_owned).collect(),
        None => kept.scopes.clone(),
    };
    let cap = ScopeCap(kept.cap.clone());
    let issued_by = IssuedBy {
        client: client.id,
        issuer: flow.issuer.clone(),
        token_endpoint: Url::parse(&kept.found.token_endpoint).map_err(|_| ConnectError::Gone)?,
        revocation_endpoint: kept
            .found
            .revocation_endpoint
            .as_deref()
            .and_then(|u| Url::parse(u).ok()),
        resource: kept.found.resource.clone(),
        secret_in_body: kept.found.secret_in_body,
    };
    let new = NewConnection {
        access: Secret::new(access),
        refresh: body["refresh_token"].as_str().map(Secret::new),
        expires_at: body["expires_in"]
            .as_i64()
            .map(|secs| OffsetDateTime::now_utc() + Duration::seconds(secs)),
        scopes: granted,
        issued_by: Some(issued_by.clone()),
    };
    let tokens: Vec<Secret> = new.refresh.iter().chain([&new.access]).cloned().collect();
    let drop_tokens = || revoke(s, &issued_by, &auth, server.allow_private, &tokens);
    let over = beyond(&cap, &new.scopes);
    if !over.is_empty() {
        drop_tokens().await;
        return Err(ConnectError::BeyondCap(BeyondCap {
            refused: over,
            cap: cap.0.unwrap_or_default(),
        }));
    }
    let key = ConnectionKey {
        user: kept.user,
        entry: kept.entry,
        url: kept.url,
        cap,
    };
    if let Err(e) = s
        .store
        .save_connection(&s.secret_box, &key, new, flow.generation, &known.ctx)
        .await
    {
        drop_tokens().await;
        return Err(match e {
            StoreError::Conflict(_) => ConnectError::Superseded,
            StoreError::NotFound => ConnectError::NoSuchServer,
            e => e.into(),
        });
    }
    Ok(Done {
        server: server.key.name.as_str().to_owned(),
        consent: kept.consent,
    })
}
