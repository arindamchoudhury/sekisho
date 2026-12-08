//! Sekisho's client at a server (D260): the admin's, else its own metadata
//! document, else a dynamic registration, each kept per issuer.

use http::Method;
use http::header::{CONTENT_TYPE, HeaderValue};
use sekisho_core::secret::Secret;
use sekisho_store::{OAuthServerClient, RegisteredKind, RemoteServer};
use serde_json::{Value, json};
use url::Url;

use crate::discovery::{Discovered, LIMIT, json_headers};
use crate::{ConnectError, McpState};

fn at(public_url: &Url, path: &str) -> String {
    format!("{}{path}", public_url.as_str().trim_end_matches('/'))
}

/// Where servers send Sekisho their answers.
pub fn redirect_uri(public_url: &Url) -> String {
    at(public_url, "/connect/callback")
}

/// What a dynamic registration asks for (RFC 7591).
pub fn registration(public_url: &Url) -> Value {
    json!({
        "client_name": "Sekisho",
        "redirect_uris": [redirect_uri(public_url)],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    })
}

/// `/oauth/mcp-client.json`: Sekisho's client ID metadata document.
pub fn metadata_document(public_url: &Url) -> Value {
    let mut document = registration(public_url);
    document["client_id"] = at(public_url, "/oauth/mcp-client.json").into();
    document["client_uri"] = public_url.as_str().into();
    document
}

/// The client to sign in with at the server `found` describes.
pub async fn client_for(
    s: &McpState,
    server: &RemoteServer,
    found: &Discovered,
) -> Result<OAuthServerClient, ConnectError> {
    if let Some(expected) = s.store.admin_client_issuer(server.entry).await?
        && expected != found.issuer
    {
        tracing::warn!(server = %server.key.name, %expected, found = %found.issuer,
            "a server's authorization server isn't the admin client's");
        return Err(ConnectError::OtherIssuer {
            expected,
            found: found.issuer.clone(),
        });
    }
    let kept = || {
        s.store
            .server_oauth_client(&s.secret_box, server.entry, &found.issuer)
    };
    if let Some(client) = kept().await? {
        return Ok(client);
    }
    if server.spec.static_oauth {
        return Err(ConnectError::NoClient);
    }
    if found.cimd_supported && s.public_url.scheme() == "https" {
        let id = at(&s.public_url, "/oauth/mcp-client.json");
        return Ok(s
            .store
            .save_registered_client(
                &s.secret_box,
                server.entry,
                &found.issuer,
                RegisteredKind::Cimd,
                &id,
                None,
            )
            .await?);
    }
    let Some(endpoint) = &found.registration_endpoint else {
        return Err(ConnectError::NoClient);
    };
    let _one = s.registering.lock().await;
    if let Some(client) = kept().await? {
        return Ok(client);
    }
    let (client_id, secret) = register(s, endpoint, server.allow_private)
        .await
        .map_err(|e| ConnectError::Server(format!("registering failed: {e}")))?;
    Ok(s.store
        .save_registered_client(
            &s.secret_box,
            server.entry,
            &found.issuer,
            RegisteredKind::Dynamic,
            &client_id,
            secret.as_ref(),
        )
        .await?)
}

async fn register(
    s: &McpState,
    endpoint: &str,
    allow_private: bool,
) -> Result<(String, Option<Secret>), String> {
    let url = Url::parse(endpoint).map_err(|_| "the endpoint isn't a URL".to_owned())?;
    let mut headers = json_headers();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    let body = registration(&s.public_url).to_string().into_bytes();
    let fetched = s
        .outbound
        .send(
            Method::POST,
            &url,
            allow_private,
            headers,
            Some(body),
            LIMIT,
        )
        .await?;
    if !matches!(fetched.status, 200 | 201) {
        return Err(format!("the server answered {}", fetched.status));
    }
    let answer: Value =
        serde_json::from_slice(&fetched.body).map_err(|_| "the answer isn't JSON".to_owned())?;
    let id = answer["client_id"]
        .as_str()
        .ok_or("the answer has no client_id")?;
    let secret = answer["client_secret"].as_str().map(Secret::new);
    Ok((id.to_owned(), secret))
}
