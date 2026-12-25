//! Each A2A agent's routes (D265–D267, D293): one for calls, one for its
//! card. They are rendered together or not at all, and both fail closed
//! whatever the install lets the model routes do.
//!
//! The call route takes a POST at exactly `/env/<env>/a2a/<agent>`. `extAuthz`
//! gets up to [`MAX_BODY`] bytes of the request, since the hook reads what it
//! asks for and whose tasks it names, and a larger body is answered 413 by the
//! gateway itself. The route's `ext_proc` reads each answer to record the task
//! and context IDs it names before releasing it, and records how the call
//! ended under the ID the hook gave it (D372). The client's credentials
//! never reach the agent; the admin's credential for it, if any, is added at
//! the backend, after they are removed.
//!
//! The card route answers with the card Sekisho serves, as static text,
//! behind the same `extAuthz`: nothing of the agent's own card is passed on.

use sekisho_a2a::rules::MAX_BODY;
use sekisho_core::REQUEST_HEADER;
use serde_json::{Map, Value, json};

use super::mcp::refusal;
use super::{
    CLIENT_PATH, GATEWAY, PATH_METADATA, Upstream, cel_string, from_hook, from_hook_if_any,
    hook_headers, removed_headers, with_client_address, with_tool_metadata,
};
use crate::{A2aAgentRoute, A2aRoute, GatewaySnapshot};

/// The header that tells the agent who is calling (D266).
pub(super) const CALLER: &str = "x-sekisho-caller";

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

/// What the hook tells the gateway about who is calling.
fn metadata() -> Value {
    json!({
        "key": from_hook("x-sekisho-key"),
        "person": from_hook("x-sekisho-person"),
    })
}

/// The same for a call, with what the hook answers for calls alone. The
/// caller token is asked for on every call route, so the hooks alone decide
/// whether an agent gets one (D266, D341): it is null when the hook sends
/// none. The request's ID is the one its record has (D372), and empty from an
/// older hook. Both have defaults because the gateway logs an error for an
/// expression that finds nothing.
fn call_metadata() -> Value {
    let mut metadata = metadata();
    metadata["caller"] = json!(format!("default({}, null)", from_hook(CALLER)));
    metadata["request"] = json!(from_hook_if_any(REQUEST_HEADER));
    metadata
}

/// What the call route's guard is told: the ID the call is recorded under,
/// and the charge secret, which shows that this config said so (D372).
fn call_attributes(charge_secret: &str) -> Value {
    json!({
        "request": "default(extauthz.request, \"\")",
        "secret": cel_string(charge_secret),
    })
}

/// Checks the request with Sekisho, which never fails open here (D293): the
/// hook's answer must have named a person. Only a call has a `body` to read.
fn authz(snapshot: &GatewaySnapshot, metadata: Value, body: bool) -> Value {
    let mut authz = json!({
        "host": snapshot.hooks.authz_http,
        "protocol": { "http": {
            "addRequestHeaders": with_client_address(json!({})),
            "metadata": with_tool_metadata(metadata),
        } },
        "includeRequestHeaders": hook_headers(&["authorization", "origin"]),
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
    let removed = removed_headers(&["cookie", "proxy-authorization"], &[CALLER]);
    let mut set = Map::new();
    // The guard reads each answer to record its task IDs, which it can't in
    // a compressed one: ask the agent for none, whatever the client asked.
    set.insert("accept-encoding".into(), json!("'identity'"));
    // The token the hooks signed for this call, whatever the client sent. When
    // the hooks sent none, it is null, which is no header's value, and the
    // gateway removes the header (a `set` that fails never leaves the client's
    // copy), so an agent that isn't told who calls, or isn't yet, never sees
    // one.
    set.insert(CALLER.into(), json!("extauthz.caller"));
    let mut transformation = Map::new();
    transformation.insert("remove".into(), json!(removed));
    transformation.insert("set".into(), Value::Object(set));
    // Read before `urlRewrite` replaces the path, for the access log.
    transformation.insert("metadata".into(), json!({ PATH_METADATA: CLIENT_PATH }));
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
            "extAuthz": authz(snapshot, call_metadata(), true),
            "authorization": { "rules": [{
                "require": "request.method == 'POST' && has(extauthz.person)",
            }] },
            // Records the IDs each answer names before releasing it, ends the
            // answer when the credential or the agent goes, and records how
            // the call ended. Never fails open: an answer nobody read could
            // name another person's task.
            "extProc": {
                "host": snapshot.hooks.grpc,
                "failureMode": "failClosed",
                "requestAttributes": call_attributes(&snapshot.hooks.charge_secret),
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
            "extAuthz": authz(snapshot, metadata(), false),
            "authorization": { "rules": [{
                "require": "request.method == 'GET' && has(extauthz.person)",
            }] },
            "directResponse": { "status": 200, "body": card.to_string() },
            "responseHeaderModifier": { "set": { "content-type": "application/json" } },
        },
    })
}
