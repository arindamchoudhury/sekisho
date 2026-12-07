//! Client ID Metadata Documents (D253): a client whose ID is an `https` URL
//! is what the document there says it is.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use axum::http::{HeaderMap, header};
use sekisho_outbound::Outbound;
use serde_json::Value;
use time::OffsetDateTime;
use url::Url;

use crate::clients::{Client, ClientError, ClientKind};

const MAX_DOCUMENT: usize = 5 * 1024;
const FETCH_TIME: Duration = Duration::from_secs(5);
/// How long a document is kept: its `max-age`, within these, in seconds.
const MIN_AGE: i64 = 5 * 60;
const MAX_AGE: i64 = 24 * 60 * 60;
const MAX_CACHED: usize = 1000;

/// Fetches and caches metadata documents.
pub struct Documents {
    /// Plain HTTP and this computer's addresses too: tests only.
    allow_local: bool,
    cache: Mutex<HashMap<String, (Client, OffsetDateTime)>>,
}

/// A client name as people are shown it: 1 to 64 characters, none that is
/// invisible or reorders the text around it.
pub(crate) fn is_name(name: &str) -> bool {
    (1..=64).contains(&name.chars().count())
        && !name.trim().is_empty()
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                    | '\u{2060}'..='\u{2069}' | '\u{feff}')
        })
}

fn refused(why: &str) -> ClientError {
    ClientError::Refused(format!("the client's metadata document: {why}"))
}

/// The client in the document fetched from `id`.
fn read(id: &str, body: &[u8]) -> Result<Client, ClientError> {
    let document: Value = serde_json::from_slice(body).map_err(|_| refused("not JSON"))?;
    if document["client_id"].as_str() != Some(id) {
        return Err(refused("its client_id isn't its own URL"));
    }
    let name = document["client_name"]
        .as_str()
        .filter(|n| is_name(n))
        .ok_or_else(|| refused("client_name needs 1 to 64 visible characters"))?;
    let redirects: Vec<String> = document["redirect_uris"]
        .as_array()
        .filter(|uris| !uris.is_empty())
        .and_then(|uris| uris.iter().map(|u| u.as_str().map(str::to_owned)).collect())
        .ok_or_else(|| refused("it needs redirect_uris"))?;
    let method = document.get("token_endpoint_auth_method");
    if document.get("client_secret").is_some() || method.is_some_and(|m| m.as_str() != Some("none"))
    {
        return Err(refused("only public clients are accepted"));
    }
    Ok(Client::new(
        id,
        name,
        ClientKind::MetadataDocument,
        redirects,
    ))
}

/// The `max-age` the answer gives, within Sekisho's limits.
fn age(headers: &HeaderMap) -> i64 {
    headers
        .get_all(header::CACHE_CONTROL)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .find_map(|d| d.trim().strip_prefix("max-age=")?.parse::<i64>().ok())
        .unwrap_or(MIN_AGE)
        .clamp(MIN_AGE, MAX_AGE)
}

impl Documents {
    pub(crate) fn new(allow_local: bool) -> Self {
        Self {
            allow_local,
            cache: Mutex::default(),
        }
    }

    /// The client `id` names. `hosts`, when set, are the only ones fetched
    /// from.
    pub(crate) async fn client(
        &self,
        id: &str,
        hosts: Option<&[String]>,
        now: OffsetDateTime,
    ) -> Result<Client, ClientError> {
        let url = Url::parse(id).map_err(|_| refused("the client ID isn't a URL"))?;
        let scheme = url.scheme() == "https" || (self.allow_local && url.scheme() == "http");
        // `as_str() == id` also refuses dot segments, which parsing removes.
        if !scheme
            || url.as_str() != id
            || url.path() == "/"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(refused(
                "the client ID must be an https URL with a path, without a user name, \
                 fragment or dot segments",
            ));
        }
        let host = url.host_str().unwrap_or_default();
        if hosts.is_some_and(|hosts| !hosts.iter().any(|h| h.eq_ignore_ascii_case(host))) {
            return Err(refused("its host isn't allowed"));
        }
        if let Some((client, until)) = self.cached().get(id)
            && now < *until
        {
            return Ok(client.clone());
        }
        let out = Outbound::new(self.allow_local);
        let fetched = tokio::time::timeout(
            FETCH_TIME,
            out.get(&url, self.allow_local, HeaderMap::new(), MAX_DOCUMENT),
        )
        .await
        .map_err(|_| ClientError::Unavailable("the metadata document took too long".to_owned()))?
        .map_err(|why| {
            if why.starts_with("the answer is larger") {
                refused("it is larger than 5 KiB")
            } else {
                ClientError::Unavailable(format!("couldn't fetch the metadata document: {why}"))
            }
        })?;
        if fetched.status != 200 {
            return Err(ClientError::Unavailable(format!(
                "the metadata document answered {}",
                fetched.status
            )));
        }
        let client = read(id, &fetched.body)?;
        let until = now + time::Duration::seconds(age(&fetched.headers));
        let mut cache = self.cached();
        if cache.len() >= MAX_CACHED && !cache.contains_key(id) {
            cache.retain(|_, (_, until)| now < *until);
            let soonest = (cache.len() >= MAX_CACHED)
                .then(|| cache.iter().min_by_key(|(_, (_, until))| *until))
                .flatten()
                .map(|(id, _)| id.clone());
            if let Some(soonest) = soonest {
                cache.remove(&soonest);
            }
        }
        cache.insert(id.to_owned(), (client.clone(), until));
        Ok(client)
    }

    fn cached(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Client, OffsetDateTime)>> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }
}
