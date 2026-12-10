//! The one interface Sekisho uses for an agent, and the card it serves.
//!
//! A card is the agent's own word, so Sekisho takes from it only what it
//! needs: where the agent speaks JSON-RPC, on which version, and the plain
//! fields a person reads. The card Sekisho serves points at Sekisho's route,
//! never at the agent (D265).

use std::fmt;

use sekisho_catalog::model::PinnedCard;
use serde_json::{Map, Value, json};
use url::Url;

use crate::rules::A2aVersion;

/// The binding Sekisho speaks.
const JSONRPC: &str = "JSONRPC";
/// The name of the one security scheme the served card offers.
const SCHEME: &str = "sekisho";
/// Fields copied from the pinned card, as they are.
const COPIED: [&str; 9] = [
    "name",
    "description",
    "version",
    "provider",
    "skills",
    "defaultInputModes",
    "defaultOutputModes",
    "documentationUrl",
    "iconUrl",
];

/// The interface the route and Task 14's client both use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub url: String,
    pub version: A2aVersion,
}

/// Why an agent has no interface Sekisho can use, in words for its entry's
/// page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoInterface {
    /// Its card hasn't been fetched.
    NoCard,
    NoJsonRpc {
        bindings: Vec<String>,
    },
    NoVersion {
        versions: Vec<String>,
    },
    /// Its JSON-RPC interface is not where its entry says the agent is.
    OtherOrigin {
        url: String,
    },
    /// The agent is at one of Sekisho's own addresses, which would loop.
    OwnAddress,
}

impl fmt::Display for NoInterface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let list = |items: &[String]| {
            if items.is_empty() {
                "none".to_owned()
            } else {
                items.join(", ")
            }
        };
        match self {
            NoInterface::NoCard => write!(f, "its card hasn't been fetched yet"),
            NoInterface::NoJsonRpc { bindings } => write!(
                f,
                "its card lists no JSON-RPC interface (it lists: {}), and Sekisho speaks \
                 only JSON-RPC",
                list(bindings)
            ),
            NoInterface::NoVersion { versions } => write!(
                f,
                "its JSON-RPC interface speaks no A2A version Sekisho does (it lists: {}; \
                 Sekisho speaks 1.0 and 0.3)",
                list(versions)
            ),
            NoInterface::OtherOrigin { url } => write!(
                f,
                "its card's JSON-RPC interface ({url}) is not on the same origin as the \
                 agent's URL, so a credential could be sent elsewhere"
            ),
            NoInterface::OwnAddress => write!(
                f,
                "the agent is at one of Sekisho's own addresses, which would loop"
            ),
        }
    }
}

struct Candidate {
    url: String,
    binding: String,
    version: String,
}

/// What a card says about where it can be called, in either layout.
fn candidates(card: &Value) -> Vec<Candidate> {
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    if let Some(list) = card.get("supportedInterfaces").and_then(Value::as_array) {
        return list
            .iter()
            .filter_map(|i| {
                Some(Candidate {
                    url: text(i, "url")?,
                    binding: text(i, "protocolBinding")?,
                    version: text(i, "protocolVersion")?,
                })
            })
            .collect();
    }
    // v0.3: the card's own URL and transport, and the others it lists.
    let version = text(card, "protocolVersion").unwrap_or_else(|| "0.3".to_owned());
    let mut out = Vec::new();
    if let Some(url) = text(card, "url") {
        out.push(Candidate {
            url,
            binding: text(card, "preferredTransport").unwrap_or_else(|| JSONRPC.to_owned()),
            version: version.clone(),
        });
    }
    for i in card
        .get("additionalInterfaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let (Some(url), Some(binding)) = (text(i, "url"), text(i, "transport")) {
            out.push(Candidate {
                url,
                binding,
                version: version.clone(),
            });
        }
    }
    out
}

fn version_of(text: &str) -> Option<A2aVersion> {
    if text == "1" || text.starts_with("1.") {
        Some(A2aVersion::V10)
    } else if text == "0.3" || text.starts_with("0.3.") {
        Some(A2aVersion::V03)
    } else {
        None
    }
}

/// The interface Sekisho uses: JSON-RPC, version 1.0 before 0.3, and on the
/// same origin as `entry_url`, because a card is the agent's word and must
/// not be able to send a credential somewhere else.
pub fn interface(pinned: &PinnedCard, entry_url: &str) -> Result<Interface, NoInterface> {
    let all = candidates(&pinned.json);
    let rpc: Vec<&Candidate> = all
        .iter()
        .filter(|c| c.binding.eq_ignore_ascii_case(JSONRPC))
        .collect();
    if rpc.is_empty() {
        let mut bindings: Vec<String> = Vec::new();
        for c in &all {
            if !bindings.contains(&c.binding) {
                bindings.push(c.binding.clone());
            }
        }
        if bindings.is_empty() {
            bindings.clone_from(&pinned.bindings);
        }
        return Err(NoInterface::NoJsonRpc { bindings });
    }
    let known: Vec<(&Candidate, A2aVersion)> = rpc
        .iter()
        .filter_map(|c| Some((*c, version_of(&c.version)?)))
        .collect();
    if known.is_empty() {
        let mut versions: Vec<String> = Vec::new();
        for c in &rpc {
            if !versions.contains(&c.version) {
                versions.push(c.version.clone());
            }
        }
        return Err(NoInterface::NoVersion { versions });
    }
    let entry = Url::parse(entry_url).ok();
    let mut elsewhere = None;
    for wanted in [A2aVersion::V10, A2aVersion::V03] {
        for (c, _) in known.iter().filter(|(_, v)| *v == wanted) {
            let Ok(url) = Url::parse(&c.url) else {
                continue;
            };
            if !matches!(url.scheme(), "http" | "https") {
                continue;
            }
            if entry.as_ref().is_some_and(|e| e.origin() == url.origin()) {
                return Ok(Interface {
                    url: url.to_string(),
                    version: wanted,
                });
            }
            elsewhere.get_or_insert_with(|| c.url.clone());
        }
    }
    Err(NoInterface::OtherOrigin {
        url: elsewhere.unwrap_or_default(),
    })
}

/// The pinned card's text, if it is text.
fn copied(card: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    for key in COPIED {
        if let Some(value) = card.get(key) {
            out.insert(key.to_owned(), value.clone());
        }
    }
    // Each skill's own security is the agent's, not Sekisho's.
    if let Some(Value::Array(skills)) = out.get_mut("skills") {
        for skill in skills {
            if let Value::Object(skill) = skill {
                skill.remove("security");
                skill.remove("securityRequirements");
            }
        }
    }
    out
}

fn scheme_description(issuer: &str) -> String {
    format!(
        "A Sekisho access token for the environment: an environment key, or a token from \
         signing in to {issuer}."
    )
}

/// The card Sekisho serves for an agent: the fields of the pinned card that
/// people read, then Sekisho's one interface (at `route_url`, speaking the
/// version the agent's interface does), `capabilities` with only
/// `streaming`, and Sekisho's own bearer scheme. No signatures, extensions or
/// per-skill security, and nothing of the agent's URL or security.
pub fn served_card(
    pinned: &PinnedCard,
    entry_url: &str,
    route_url: &str,
    issuer: &str,
) -> Result<Value, NoInterface> {
    let interface = interface(pinned, entry_url)?;
    let mut card = copied(&pinned.json);
    let streaming = pinned
        .json
        .pointer("/capabilities/streaming")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    card.insert("capabilities".into(), json!({ "streaming": streaming }));
    let description = scheme_description(issuer);
    match interface.version {
        A2aVersion::V10 => {
            card.insert(
                "supportedInterfaces".into(),
                json!([{
                    "url": route_url,
                    "protocolBinding": JSONRPC,
                    "protocolVersion": "1.0",
                }]),
            );
            card.insert(
                "securitySchemes".into(),
                json!({SCHEME: {"httpAuthSecurityScheme": {
                    "scheme": "Bearer",
                    "bearerFormat": "JWT",
                    "description": description,
                }}}),
            );
            card.insert(
                "securityRequirements".into(),
                json!([{"schemes": {SCHEME: {"list": []}}}]),
            );
        }
        A2aVersion::V03 => {
            card.insert("protocolVersion".into(), json!("0.3.0"));
            card.insert("url".into(), json!(route_url));
            card.insert("preferredTransport".into(), json!(JSONRPC));
            card.insert(
                "securitySchemes".into(),
                json!({SCHEME: {
                    "type": "http",
                    "scheme": "bearer",
                    "bearerFormat": "JWT",
                    "description": description,
                }}),
            );
            card.insert("security".into(), json!([{ SCHEME: [] }]));
        }
    }
    Ok(Value::Object(card))
}
