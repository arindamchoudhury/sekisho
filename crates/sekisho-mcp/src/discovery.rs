//! How a server signs people in, as the 2026-07-28 authorization
//! specification finds it: the server's protected resource metadata (RFC
//! 9728), then its authorization server's metadata (RFC 8414 or OpenID).
//! Every request is checked with the server's own source's
//! `allow_private_network`.

use http::header::{ACCEPT, HeaderMap, HeaderValue};
use sekisho_outbound::Outbound;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

/// The most one answer may be.
pub(crate) const LIMIT: usize = 1 << 20;

/// A `WWW-Authenticate: Bearer` challenge, as far as it can be trusted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Challenge {
    pub resource_metadata: Option<String>,
    pub scopes: Option<Vec<String>>,
    /// RFC 6750's `error`, such as `insufficient_scope`.
    pub error: Option<String>,
}

/// The most of a challenge that is read: a longer one says nothing.
const CHALLENGE_LIMIT: usize = 8 * 1024;

/// Whether `scope` is a scope token (RFC 6749 section 3.3): visible ASCII
/// but for the quote and the backslash.
fn is_scope_token(scope: &str) -> bool {
    scope
        .bytes()
        .all(|b| b == 0x21 || (0x23..=0x5b).contains(&b) || (0x5d..=0x7e).contains(&b))
}

/// Reads a challenge, and believes only what is clear: one that is too long
/// or ends mid-quote says nothing, a parameter given twice is dropped, and
/// scopes that aren't scope tokens are dropped. `None` where it isn't a
/// `Bearer` challenge.
pub fn parse_challenge(value: &str) -> Option<Challenge> {
    let (scheme, mut rest) = value.split_once(' ').unwrap_or((value, ""));
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    if value.len() > CHALLENGE_LIMIT {
        return Some(Challenge::default());
    }
    let mut challenge = Challenge::default();
    let mut seen: Vec<String> = Vec::new();
    let mut repeated: Vec<String> = Vec::new();
    while let Some((name, after)) = rest.split_once('=') {
        let name = name.trim_matches([' ', ',']).to_ascii_lowercase();
        let after = after.trim_start();
        let parsed = match after.strip_prefix('"') {
            Some(quoted) => quoted.split_once('"'),
            None => Some(after.split_once(',').unwrap_or((after, ""))),
        };
        let Some((value, left)) = parsed else {
            return Some(Challenge::default());
        };
        if seen.contains(&name) {
            repeated.push(name.clone());
        } else {
            seen.push(name.clone());
        }
        match name.as_str() {
            "resource_metadata" => challenge.resource_metadata = Some(value.to_owned()),
            "error" => challenge.error = Some(value.to_owned()),
            "scope" => {
                challenge.scopes = Some(value.split_whitespace().map(str::to_owned).collect());
            }
            _ => {}
        }
        rest = left;
    }
    for name in repeated {
        match name.as_str() {
            "resource_metadata" => challenge.resource_metadata = None,
            "error" => challenge.error = None,
            "scope" => challenge.scopes = None,
            _ => {}
        }
    }
    if challenge
        .scopes
        .as_ref()
        .is_some_and(|scopes| !scopes.iter().all(|s| is_scope_token(s)))
    {
        challenge.scopes = None;
    }
    Some(challenge)
}

/// What was found and checked. Kept with a sign-in, so its answer is
/// exchanged at the same endpoints.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discovered {
    /// The `resource` to ask tokens for.
    pub resource: String,
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
    /// The resource's `scopes_supported`.
    pub resource_scopes: Vec<String>,
    /// The authorization server's.
    pub server_scopes: Vec<String>,
    /// It sends `iss` with its answers (RFC 9207).
    pub iss_supported: bool,
    pub cimd_supported: bool,
    /// Send a client's secret in the body, not in `Authorization`.
    pub secret_in_body: bool,
}

pub(crate) fn json_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    headers
}

/// The first of `urls` that answers 200 with a JSON object.
async fn first(
    outbound: &Outbound,
    urls: &[Url],
    allow_private: bool,
    what: &str,
) -> Result<Value, String> {
    let mut last = String::from("nothing to ask");
    for url in urls {
        let fetched = outbound
            .get(url, allow_private, json_headers(), LIMIT)
            .await
            .map_err(|e| format!("couldn't read the {what}: {e}"))?;
        if fetched.status != 200 {
            last = format!("{} answered {}", url.path(), fetched.status);
            continue;
        }
        match serde_json::from_slice::<Value>(&fetched.body) {
            Ok(value) if value.is_object() => return Ok(value),
            _ => last = format!("{} isn't a JSON object", url.path()),
        }
    }
    Err(format!("there is no {what}: {last}"))
}

fn text(value: &Value, field: &str) -> Option<String> {
    value[field].as_str().map(str::to_owned)
}

fn list(value: &Value, field: &str) -> Vec<String> {
    value[field]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

/// `url`'s origin and then `path`.
fn at(url: &Url, path: &str) -> Url {
    let mut out = url.clone();
    out.set_path(path);
    out.set_query(None);
    out.set_fragment(None);
    out
}

/// Whether `resource` names the server at `server` or a path above it. A
/// path that proxies may read differently than written is refused.
fn names_server(resource: &str, server: &Url) -> bool {
    let Ok(url) = Url::parse(resource) else {
        return false;
    };
    // As written: parsing would resolve dot segments away.
    let path = resource
        .split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|i| &rest[i..]))
        .unwrap_or_default();
    if resource.contains(['?', '#', '\\'])
        || path.contains(['%', ';'])
        || path.split('/').any(|s| s == "." || s == "..")
        || url.origin() != server.origin()
    {
        return false;
    }
    let parent = url.path().trim_end_matches('/');
    server
        .path()
        .strip_prefix(parent)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// An endpoint Sekisho or a browser may be sent to.
fn endpoint(outbound: &Outbound, value: &Value, field: &str) -> Result<Option<String>, String> {
    let Some(raw) = text(value, field) else {
        return Ok(None);
    };
    let ok = Url::parse(&raw).is_ok_and(|u| {
        (u.scheme() == "https" || (u.scheme() == "http" && outbound.allow_plain_http))
            && u.fragment().is_none()
            && u.username().is_empty()
            && u.password().is_none()
    });
    if ok {
        Ok(Some(raw))
    } else {
        Err(format!("its {field} isn't a usable https:// URL"))
    }
}

/// Finds and checks how the server at `server` signs people in. The error
/// says why not, for an admin.
pub async fn discover(
    outbound: &Outbound,
    server: &Url,
    allow_private: bool,
    challenge: Option<&Challenge>,
) -> Result<Discovered, String> {
    let urls = match challenge.and_then(|c| c.resource_metadata.as_deref()) {
        Some(named) => {
            vec![Url::parse(named).map_err(|_| "its resource_metadata isn't a URL".to_owned())?]
        }
        None => {
            let path = server.path().trim_end_matches('/');
            let well_known = "/.well-known/oauth-protected-resource";
            let mut urls = vec![at(server, &format!("{well_known}{path}"))];
            if !path.is_empty() {
                urls.push(at(server, well_known));
            }
            urls
        }
    };
    let protected = first(
        outbound,
        &urls,
        allow_private,
        "protected resource metadata",
    )
    .await?;
    let resource = text(&protected, "resource")
        .filter(|r| names_server(r, server))
        .ok_or("the metadata's resource isn't this server's URL")?;
    let issuer = list(&protected, "authorization_servers")
        .into_iter()
        .next()
        .ok_or("the metadata names no authorization server")?;
    let url = Url::parse(&issuer)
        .ok()
        .filter(|u| u.query().is_none() && u.fragment().is_none())
        .ok_or("the authorization server's issuer isn't a URL")?;
    let path = url.path().trim_end_matches('/').to_owned();
    let mut urls = vec![
        at(
            &url,
            &format!("/.well-known/oauth-authorization-server{path}"),
        ),
        at(&url, &format!("/.well-known/openid-configuration{path}")),
    ];
    if !path.is_empty() {
        urls.push(at(
            &url,
            &format!("{path}/.well-known/openid-configuration"),
        ));
    }
    let what = "authorization server metadata";
    let metadata = first(outbound, &urls, allow_private, what).await?;
    if text(&metadata, "issuer").as_deref() != Some(issuer.as_str()) {
        return Err("the authorization server's metadata is for another issuer".into());
    }
    if !list(&metadata, "code_challenge_methods_supported")
        .iter()
        .any(|m| m == "S256")
    {
        return Err("the authorization server doesn't support PKCE with S256".into());
    }
    let required = |field: &str| {
        endpoint(outbound, &metadata, field)?.ok_or_else(|| format!("the metadata has no {field}"))
    };
    let methods = list(&metadata, "token_endpoint_auth_methods_supported");
    Ok(Discovered {
        authorization_endpoint: required("authorization_endpoint")?,
        token_endpoint: required("token_endpoint")?,
        registration_endpoint: endpoint(outbound, &metadata, "registration_endpoint")?,
        revocation_endpoint: endpoint(outbound, &metadata, "revocation_endpoint")?,
        resource_scopes: list(&protected, "scopes_supported"),
        server_scopes: list(&metadata, "scopes_supported"),
        iss_supported: metadata["authorization_response_iss_parameter_supported"] == true,
        cimd_supported: metadata["client_id_metadata_document_supported"] == true,
        // RFC 8414: absent means client_secret_basic.
        secret_in_body: !methods.iter().any(|m| m == "client_secret_basic")
            && methods.iter().any(|m| m == "client_secret_post"),
        resource,
        issuer,
    })
}
