//! Each A2A agent's routes (D265–D267, D293): one for calls, one for its
//! card. They are rendered together or not at all, and both fail closed
//! whatever the install lets the model routes do.
//!
//! The call route takes a POST at exactly `/env/<env>/a2a/<agent>`. `extAuthz`
//! gets up to [`MAX_BODY`] bytes of the request, since the hook reads what it
//! asks for and whose tasks it names, and a larger body is answered 413 by the
//! gateway itself. The route's `ext_proc` reads each answer to record the task
//! and context IDs it names before releasing it. The client's credentials
//! never reach the agent; the admin's credential for it, if any, is added at
//! the backend, after they are removed.
//!
//! The card route answers with the card Sekisho serves, as static text,
//! behind the same `extAuthz`: nothing of the agent's own card is passed on.

use sekisho_a2a::rules::MAX_BODY;
use serde_json::{Map, Value, json};

use super::mcp::{INSTRUCTIONS, SERVERS, SUBJECT, TOOLS, refusal};
use super::{CLIENT_CREDENTIAL_HEADERS, ENV_HEADER, GATEWAY, MODEL_HEADER, Upstream, cel_string};
use crate::{A2aAgentRoute, A2aRoute, GatewaySnapshot};

/// The header that tells the agent who is calling (D266).
const CALLER: &str = "x-sekisho-caller";

/// Nothing when no environment has an agent.
pub(super) fn routes(snapshot: &GatewaySnapshot) -> Vec<Value> {
    let mut environments: Vec<&A2aRoute> = snapshot.a2a.iter().collect();
    environments.sort_by(|a, b| a.env.as_str().cmp(b.env.as_str()));
    let mut routes = Vec::new();
    for environment in environments {
        let mut agents: Vec<&A2aAgentRoute> = environment.agents.iter().collect();
        agents.sort_by(|a, b| a.target.cmp(&b.target));
        for agent in agents {
            let Some(pair) = pair(snapshot, environment, agent) else {
                continue;
            };
            routes.extend(pair);
        }
    }
    routes
}

/// The call route and the card route, or neither when the gateway can't be
/// given the agent.
fn pair(
    snapshot: &GatewaySnapshot,
    environment: &A2aRoute,
    agent: &A2aAgentRoute,
) -> Option<[Value; 2]> {
    let log = |reason: &str| {
        tracing::warn!(
            env = environment.env.as_str(),
            agent = agent.target,
            reason,
            "this A2A agent is left out of the gateway config"
        );
    };
    let Some(card) = &agent.card else {
        log("it has no card to serve");
        return None;
    };
    if let Some(reason) = refusal(&agent.url) {
        log(reason);
        return None;
    }
    let Some(upstream) = Upstream::parse(&agent.url) else {
        log("its URL can't be read");
        return None;
    };
    Some([
        call_route(snapshot, environment, agent, &upstream),
        card_route(snapshot, environment, agent, card),
    ])
}

fn path(environment: &A2aRoute, agent: &A2aAgentRoute) -> String {
    format!("/env/{}/a2a/{}", environment.env, agent.target)
}

fn route_name(environment: &A2aRoute, agent: &A2aAgentRoute) -> String {
    // `.` can't be in either name, so no two routes share one.
    format!("a2a.{}.{}", environment.env, agent.target)
}

/// What the hook tells the gateway about who is calling. The caller token is
/// asked for on every route, so the hooks alone decide whether an agent gets
/// one (D266, D341): it is absent from the metadata when the hook sends none,
/// as an expression that finds no header is left out.
fn metadata() -> Value {
    json!({
        "key": "response.headers[\"x-sekisho-key\"]",
        "person": "response.headers[\"x-sekisho-person\"]",
        "caller": format!("response.headers[{}]", cel_string(CALLER)),
    })
}

/// Checks the request with Sekisho, which never fails open here (D293): the
/// hook's answer must have named a person.
fn authz(snapshot: &GatewaySnapshot, body: bool) -> Value {
    let mut authz = json!({
        "host": snapshot.hooks.authz_http,
        "protocol": { "http": { "metadata": metadata() } },
        "includeRequestHeaders": ["authorization", "origin"],
        "failureMode": "deny",
    });
    if body {
        authz["includeRequestBody"] = json!({ "maxRequestBytes": MAX_BODY });
    }
    authz
}

fn call_route(
    snapshot: &GatewaySnapshot,
    environment: &A2aRoute,
    agent: &A2aAgentRoute,
    upstream: &Upstream,
) -> Value {
    let removed: Vec<&str> = CLIENT_CREDENTIAL_HEADERS
        .into_iter()
        .chain([
            "cookie",
            "proxy-authorization",
            ENV_HEADER,
            "x-sekisho-person",
            "x-sekisho-key",
            MODEL_HEADER,
            sekisho_core::TOOL_HEADER,
            // The inner MCP route's, which an agent has no use for.
            SUBJECT,
            SERVERS,
            INSTRUCTIONS,
            TOOLS,
        ])
        .collect();
    let mut set = Map::new();
    // The guard reads each answer to record its task IDs, which it can't in
    // a compressed one: ask the agent for none, whatever the client asked.
    set.insert("accept-encoding".into(), json!("'identity'"));
    // The token the hooks signed for this call, whatever the client sent. When
    // the hooks sent none, the expression fails and the gateway removes the
    // header (a `set` that fails never leaves the client's copy), so an agent
    // that isn't told who calls, or isn't yet, never sees one.
    set.insert(CALLER.into(), json!("extauthz.caller"));
    let mut transformation = Map::new();
    transformation.insert("remove".into(), json!(removed));
    transformation.insert("set".into(), Value::Object(set));
    let mut backend = Map::new();
    backend.insert("host".into(), json!(upstream.host_port));
    let mut policies = Map::new();
    if upstream.tls {
        policies.insert("backendTLS".into(), json!({}));
    }
    if let Some(credential) = &agent.credential {
        policies.insert(
            "requestHeaderModifier".into(),
            json!({ "set": { credential.header.as_str(): credential.value.expose() } }),
        );
    }
    if !policies.is_empty() {
        backend.insert("policies".into(), Value::Object(policies));
    }
    json!({
        "name": route_name(environment, agent),
        "gateways": GATEWAY,
        "matches": [{ "path": { "exact": path(environment, agent) }, "method": "POST" }],
        "policies": {
            "extAuthz": authz(snapshot, true),
            "authorization": { "rules": [{
                "require": "request.method == 'POST' && has(extauthz.person)",
            }] },
            // Records the IDs each answer names before releasing it, and ends
            // the answer when the credential or the agent goes. Never fails
            // open: an answer nobody read could name another person's task.
            "extProc": {
                "host": snapshot.hooks.grpc,
                "failureMode": "failClosed",
                "processingOptions": {
                    "requestBodyMode": "none",
                    "responseBodyMode": "fullDuplexStreamed",
                },
            },
            "a2a": {},
            "transformations": { "request": Value::Object(transformation) },
            // The agent's own host and path, whatever Sekisho's are.
            "urlRewrite": {
                "authority": { "full": authority(upstream) },
                "path": { "full": upstream.path_prefix.as_deref().unwrap_or("/") },
            },
        },
        "backends": [Value::Object(backend)],
    })
}

/// The `Host` the agent is called with: the port is left out when it is the
/// scheme's own.
fn authority(upstream: &Upstream) -> String {
    let own_port = if upstream.tls { ":443" } else { ":80" };
    upstream
        .host_port
        .strip_suffix(own_port)
        .unwrap_or(&upstream.host_port)
        .to_owned()
}

fn card_route(
    snapshot: &GatewaySnapshot,
    environment: &A2aRoute,
    agent: &A2aAgentRoute,
    card: &Value,
) -> Value {
    json!({
        "name": format!("{}.card", route_name(environment, agent)),
        "gateways": GATEWAY,
        "matches": [{
            "path": { "exact": format!("{}/.well-known/agent-card.json", path(environment, agent)) },
            "method": "GET",
        }],
        "policies": {
            "extAuthz": authz(snapshot, false),
            "authorization": { "rules": [{
                "require": "request.method == 'GET' && has(extauthz.person)",
            }] },
            "directResponse": { "status": 200, "body": card.to_string() },
            "responseHeaderModifier": { "set": { "content-type": "application/json" } },
        },
    })
}
