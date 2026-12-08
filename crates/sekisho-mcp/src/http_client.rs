//! Form requests to an authorization server, authenticated as Sekisho's
//! client there.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use http::Method;
use http::header::{AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use sekisho_core::secret::Secret;
use serde_json::Value;
use url::Url;
use url::form_urlencoded::{Serializer, byte_serialize};

use crate::McpState;
use crate::discovery::{LIMIT, json_headers};

/// How Sekisho is known at the server.
pub(crate) struct ClientAuth<'a> {
    pub id: &'a str,
    pub secret: Option<&'a Secret>,
    pub secret_in_body: bool,
}

/// The status and the JSON answer (`Null` when it isn't JSON). The error
/// never holds a parameter.
pub(crate) async fn post_form(
    s: &McpState,
    endpoint: &str,
    allow_private: bool,
    client: &ClientAuth<'_>,
    params: &[(&str, &str)],
) -> Result<(u16, Value), String> {
    let url = Url::parse(endpoint).map_err(|_| "the endpoint isn't a URL".to_owned())?;
    // The serializer isn't Send, so it lives only inside this block.
    let (headers, body) = {
        let mut form = Serializer::new(String::new());
        form.extend_pairs(params);
        let mut headers = json_headers();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/x-www-form-urlencoded"),
        );
        match client.secret {
            Some(secret) if !client.secret_in_body => {
                let encode = |s: &str| byte_serialize(s.as_bytes()).collect::<String>();
                let pair = format!("{}:{}", encode(client.id), encode(secret.expose()));
                let mut value = HeaderValue::from_str(&format!("Basic {}", STANDARD.encode(pair)))
                    .map_err(|_| "the client's credentials can't be sent".to_owned())?;
                value.set_sensitive(true);
                headers.insert(AUTHORIZATION, value);
            }
            secret => {
                form.append_pair("client_id", client.id);
                if let Some(secret) = secret {
                    form.append_pair("client_secret", secret.expose());
                }
            }
        }
        (headers, form.finish().into_bytes())
    };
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
    let body = serde_json::from_slice(&fetched.body).unwrap_or(Value::Null);
    Ok((fetched.status, body))
}
