//! Each environment's MCP endpoint: two routes (D309), because a policy
//! that changes headers can't run on the route that has the MCP backend, and
//! one route for every endpoint's protected resource metadata.

use std::net::Ipv6Addr;

use sekisho_core::REQUEST_HEADER;
use sekisho_core::routes::{mcp_resource, resource_metadata_url};
use sekisho_store::{EnvServer, ServerSignIn};
use serde_json::{Map, Value, json};
use url::{Host, Url};

use super::{
    ENV_HEADER, GATEWAY as PUBLIC, cel_string, from_hook, hook_headers, removed_headers,
    with_client_address, with_tool_metadata,
};
use crate::{GatewaySnapshot, McpRoute};

/// The gateway only the public routes reach.
pub(super) const GATEWAY: &str = "inner";
const PORT: u16 = 3001;
const LOOPBACK: &str = "127.0.0.1";
/// How much of a request the hook is shown, to read its method from.
const REQUEST_BODY: u32 = 32_768;

/// What the hook answers with, handed to the inner route in headers: its
/// values don't cross the hop.
pub(super) const SUBJECT: &str = "x-sekisho-subject";
pub(super) const SERVERS: &str = "x-sekisho-mcp";
pub(super) const INSTRUCTIONS: &str = "x-sekisho-instructions";
/// What the caller's tools are (D337): `,*,`, or `,<target>/*,<target>/<tool>,...,`,
/// or `,,`. The `require` rule on every inner route reads it.
pub(super) const TOOLS: &str = sekisho_core::key_limits::TOOLS_HEADER;

/// Sekisho's own server, on the services listener.
const OWN: &str = sekisho_core::OWN_MCP_SERVER;
const KINDS: [&str; 4] = ["tool", "prompt", "resource", "task"];
/// The tool names a key's list may hold (and so the header): see
/// `sekisho_core::key_limits::safe_tool_name`.
const TOOL_NAME_PATTERN: &str = "^[A-Za-z0-9_.-]{1,128}$";

/// Replaces every server's instructions with what the hook sent, or none
/// (D297).
const SET_INSTRUCTIONS: &str = "mcp.result.merge({'instructions': (\"x-sekisho-instructions\" in request.headers) ? string(base64.decode(request.headers[\"x-sekisho-instructions\"])) : ''})";

pub(super) fn gateway() -> Value {
    json!({ "port": PORT, "bindAddress": LOOPBACK })
}

/// Nothing when there is no environment.
pub(super) fn routes(snapshot: &GatewaySnapshot) -> Vec<Value> {
    let mut environments: Vec<&McpRoute> = snapshot.mcp.iter().collect();
    environments.sort_by(|a, b| a.env.as_str().cmp(b.env.as_str()));
    let mut routes = Vec::new();
    for environment in &environments {
        let servers = usable(environment);
        routes.push(public_route(snapshot, environment));
        routes.push(inner_route(snapshot, environment, &servers));
    }
    if let Some(first) = environments.first() {
        routes.push(metadata_route(snapshot, first));
    }
    routes
}

/// The environment's servers the gateway can call, by name on the endpoint.
fn usable(environment: &McpRoute) -> Vec<&EnvServer> {
    let mut servers: Vec<&EnvServer> = environment
        .servers
        .iter()
        .filter(|server| {
            if matches!(
                server.sign_in,
                ServerSignIn::Unknown | ServerSignIn::Unsupported(_)
            ) {
                return false;
            }
            let Some(reason) = refusal(&server.url) else {
                return true;
            };
            tracing::warn!(
                env = environment.env.as_str(),
                server = server.target,
                reason,
                "this MCP server is left out of the gateway config"
            );
            false
        })
        .collect();
    servers.sort_by(|a, b| a.target.cmp(&b.target));
    servers
}

/// Why the gateway can't be given `url`, read as agentgateway reads it.
pub(super) fn refusal(url: &str) -> Option<&'static str> {
    const UNREADABLE: &str = "its URL can't be read";
    let (Ok(uri), Ok(parsed)) = (url.parse::<http::Uri>(), Url::parse(url)) else {
        return Some(UNREADABLE);
    };
    if !matches!(uri.scheme_str(), Some("http" | "https")) {
        return Some("its URL is not http or https");
    }
    let Some(authority) = uri.authority() else {
        return Some(UNREADABLE);
    };
    if authority.as_str().contains('@') {
        return Some("its URL has a user name");
    }
    if uri.query().is_some() || url.contains('#') {
        return Some("its URL has a query or a fragment (D294)");
    }
    // The inner gateway listens on the loopback address and trusts the
    // headers it gets (D309).
    let local = match parsed.host() {
        None => return Some(UNREADABLE),
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name == "localhost" || name.ends_with(".localhost")
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => local_v6(ip),
    };
    local.then_some("its address is the gateway's own computer (D309)")
}

fn local_v6(ip: Ipv6Addr) -> bool {
    let ip = ip.to_canonical();
    ip.is_loopback() || ip.is_unspecified()
}

fn path_match(environment: &McpRoute) -> Value {
    json!([{ "path": { "exact": format!("/env/{}/mcp", environment.env) } }])
}

/// Checks the request with Sekisho, which never fails open here (D293),
/// removes the client's credentials and passes the answer to the inner route.
/// The headers the `set` below writes are not in the removed list:
/// agentgateway removes after it sets, so listing one would delete the hook's
/// answer. The `set` overwrites whatever the client sent under those names.
fn public_route(snapshot: &GatewaySnapshot, environment: &McpRoute) -> Value {
    let removed = removed_headers(
        &["cookie", "proxy-authorization"],
        &[SUBJECT, SERVERS, INSTRUCTIONS, TOOLS, REQUEST_HEADER],
    );
    json!({
        "name": format!("mcp-{}", environment.env),
        "gateways": PUBLIC,
        "matches": path_match(environment),
        "policies": {
            "extAuthz": {
                "host": snapshot.hooks.authz_http,
                "protocol": { "http": {
                    "addRequestHeaders": with_client_address(json!({
                        ENV_HEADER: cel_string(environment.env.as_str()),
                    })),
                    "metadata": with_tool_metadata(json!({
                        "subject": from_hook(SUBJECT),
                        "mcp": from_hook(SERVERS),
                        // Absent when the hook sends none: no tool at all.
                        "tools": format!("default({}, \"\")", from_hook(TOOLS)),
                        // Absent when the hook sends none.
                        "instructions": format!("default({}, \"\")", from_hook(INSTRUCTIONS)),
                    })),
                } },
                "includeRequestHeaders": hook_headers(&[
                    "authorization",
                    "mcp-session-id",
                    "mcp-protocol-version",
                    "origin",
                    "mcp-method",
                    "mcp-name",
                ]),
                // The hook reads the method to tell `initialize` (D297); a
                // longer body is cut, not refused.
                "includeRequestBody": {
                    "maxRequestBytes": REQUEST_BODY,
                    "allowPartialMessage": true,
                },
                "failureMode": "deny",
            },
            // Ties sessions to people, ends streams, answers a server's
            // refusals and keeps URL-mode elicitation from the client. Like
            // `extAuthz` it never fails open, whatever the model routes do
            // (D293): a request it didn't see could carry another person's
            // session.
            "extProc": {
                "host": snapshot.hooks.grpc,
                "failureMode": "failClosed",
                "processingOptions": {
                    "requestBodyMode": "buffered",
                    "responseBodyMode": "fullDuplexStreamed",
                },
            },
            "transformations": { "request": {
                "remove": removed,
                // Overwrites whatever the client sent under these names. The
                // guard can't read a compressed answer: ask servers for none,
                // whatever the client asked.
                "set": {
                    "accept-encoding": "'identity'",
                    SUBJECT: "extauthz.subject",
                    SERVERS: "extauthz.mcp",
                    INSTRUCTIONS: "extauthz.instructions",
                    TOOLS: "extauthz.tools",
                    // The ID the guard gave the request (D373), for
                    // Sekisho's own server. An older hook gives none, and the
                    // header is then removed.
                    REQUEST_HEADER: "extproc.sekisho_request",
                },
            } },
        },
        // The hook's answer rides in a header up to 64 KiB, which an HTTP/2
        // server of the inner gateway would cap at 16 KiB, as it passes a
        // plaintext client's HTTP/2 on: the hop is always HTTP/1.1.
        "backends": [{
            "host": format!("{LOOPBACK}:{PORT}"),
            "policies": { "http": { "version": "HTTP/1.1" } },
        }],
    })
}

fn request_header(header: &str) -> String {
    format!("request.headers[{}]", cel_string(header))
}

/// Whether the hook listed `target` for this person.
fn listed(target: &str) -> String {
    format!(
        "(\",\" + {} + \",\").contains({})",
        request_header(SERVERS),
        cel_string(&format!(",{target},"))
    )
}

/// What one server's `kind` may be used: only `allow` rules, so nothing else
/// gets through (D258).
fn allow(kind: &str, target: &str) -> String {
    format!(
        "has(mcp.{kind}) && mcp.{kind}.target == {}",
        cel_string(target)
    )
}

/// The one rule every inner route has (D337): what the caller's tools header
/// names, and Sekisho's own server, which applies the key's scope itself. A
/// server's prompts, resources and tasks need `<target>/*,`; a tool needs
/// its own name (written only in the safe set, so a name can't end the
/// token early) or `<target>/*,`. The header is the hook's, never the
/// client's: the public route removes the client's and sets it. A request
/// that lacks it reaches only Sekisho's own server.
fn require() -> String {
    let tools = format!("default({}, \"\")", request_header(TOOLS));
    let own = KINDS
        .iter()
        .map(|kind| {
            format!(
                "(has(mcp.{kind}) && mcp.{kind}.target == {})",
                cel_string(OWN)
            )
        })
        .collect::<Vec<_>>()
        .join(" || ");
    let wildcard = format!("{tools}.contains(\",*,\")");
    let tool = format!(
        "(has(mcp.tool) && ({tools}.contains(\",\" + mcp.tool.target + \"/*,\") || (mcp.tool.name.matches({}) && {tools}.contains(\",\" + mcp.tool.target + \"/\" + mcp.tool.name + \",\"))))",
        cel_string(TOOL_NAME_PATTERN)
    );
    let others = ["prompt", "resource", "task"].map(|kind| {
        format!("(has(mcp.{kind}) && {tools}.contains(\",\" + mcp.{kind}.target + \"/*,\"))")
    });
    let mut parts = vec![own, wildcard, tool];
    parts.extend(others);
    parts.join(" || ")
}

fn rules(servers: &[&EnvServer]) -> Vec<Value> {
    let mut rules: Vec<Value> = vec![json!({ "require": require() })];
    rules.extend(allow_rules(servers).into_iter().map(Value::String));
    rules
}

fn allow_rules(servers: &[&EnvServer]) -> Vec<String> {
    let mut rules: Vec<String> = KINDS.iter().map(|kind| allow(kind, OWN)).collect();
    for server in servers {
        let listed = listed(&server.target);
        match &server.tools {
            // An allow-list names tools, so nothing else of the server's.
            Some(tools) => {
                let names: Vec<String> = tools.iter().map(|t| cel_string(t)).collect();
                rules.push(format!(
                    "{listed} && {} && mcp.tool.name in [{}]",
                    allow("tool", &server.target),
                    names.join(", ")
                ));
            }
            None => rules.extend(
                KINDS
                    .iter()
                    .map(|kind| format!("{listed} && {}", allow(kind, &server.target))),
            ),
        }
    }
    rules
}

fn inner_route(
    snapshot: &GatewaySnapshot,
    environment: &McpRoute,
    servers: &[&EnvServer],
) -> Value {
    let mut targets = vec![own_target(snapshot, environment)];
    targets.extend(servers.iter().map(|s| target(snapshot, environment, s)));
    json!({
        "name": format!("mcp-{}-inner", environment.env),
        "gateways": GATEWAY,
        "matches": path_match(environment),
        "policies": {
            // A call to Sekisho's own tools waits up to 270 seconds for an
            // agent; agentgateway's default of 10 would cut it short.
            "timeout": { "backendRequestTimeout": "300s" },
            "mcpAuthorization": { "rules": rules(servers) },
            "mcpGuardrails": { "processors": [{
                "kind": "expression",
                "methods": { "initialize": "response", "server/discover": "response" },
                "transform": SET_INSTRUCTIONS,
            }] },
        },
        "backends": [{ "mcp": {
            "targets": targets,
            "prefixMode": "always",
            // A server that is down doesn't take the others with it.
            "failureMode": "failOpen",
            "sseKeepAlive": "1s",
            "statefulMode": "stateful",
        } }],
    })
}

fn own_target(snapshot: &GatewaySnapshot, environment: &McpRoute) -> Value {
    json!({
        "name": OWN,
        "mcp": { "host": format!("http://{}/mcp/{}", snapshot.hooks.services, environment.env) },
        "policies": {
            "transformations": { "request": { "set": {
                SUBJECT: request_header(SUBJECT),
                // The request's ID: the calls it makes to agents are recorded
                // as part of this one (D373).
                REQUEST_HEADER: request_header(REQUEST_HEADER),
            } } },
            "requestHeaderModifier": { "remove": [SERVERS, INSTRUCTIONS, TOOLS] },
        },
    })
}

fn target(snapshot: &GatewaySnapshot, environment: &McpRoute, server: &EnvServer) -> Value {
    let mut headers = Map::new();
    if !server.fixed_headers.is_empty() {
        let mut fixed = server.fixed_headers.clone();
        fixed.sort();
        let set: Map<String, Value> = fixed
            .into_iter()
            .map(|(name, value)| (name, Value::String(value)))
            .collect();
        headers.insert("set".into(), Value::Object(set));
    }
    headers.insert(
        "remove".into(),
        json!([SUBJECT, SERVERS, INSTRUCTIONS, TOOLS, REQUEST_HEADER]),
    );
    let mut policies = Map::new();
    let location = match &server.sign_in {
        ServerSignIn::OAuth => Some(None),
        ServerSignIn::PersonalHeader { name, prefix } => {
            let mut header = Map::new();
            header.insert("name".into(), json!(name));
            if let Some(prefix) = prefix {
                header.insert("prefix".into(), json!(prefix));
            }
            Some(Some(json!({ "header": header })))
        }
        _ => None,
    };
    if let Some(location) = location {
        let mut exchange = json!({
            "host": snapshot.hooks.services,
            "path": "/oauth/exchange",
            "subjectToken": {
                "source": { "expression": request_header(SUBJECT) },
                "tokenType": "urn:ietf:params:oauth:token-type:jwt",
            },
            "audiences": [format!("urn:sekisho:mcp:{}:{}", environment.env, server.target)],
            // The same string as the target's host: a token goes only to
            // the URL it was issued for (D292).
            "resources": [server.url],
            "clientAuth": {
                "method": "clientSecretBasic",
                "clientId": "sekisho-gateway",
                "clientSecret": snapshot.hooks.exchange_secret,
            },
            "cache": { "maxEntries": 0 },
        });
        if let Some(location) = location {
            exchange["authorizationLocation"] = location;
        }
        policies.insert(
            "backendAuth".into(),
            json!({ "oauthTokenExchange": exchange }),
        );
    }
    policies.insert("requestHeaderModifier".into(), Value::Object(headers));
    json!({
        "name": server.target,
        "mcp": { "host": server.url },
        "condition": listed(&server.target),
        "policies": policies,
    })
}

/// RFC 9728 metadata for every environment's endpoint, whether or not it
/// exists, so it reveals nothing. `first` only supplies a name to build the
/// shared address from.
fn metadata_route(snapshot: &GatewaySnapshot, first: &McpRoute) -> Value {
    let url = resource_metadata_url(&snapshot.gateway_url, &first.env);
    let path = Url::parse(&url).map_or_else(
        |_| "/.well-known/oauth-protected-resource/env/x/mcp".to_owned(),
        |u| u.path().to_owned(),
    );
    let (prefix, _) = path
        .rsplit_once("/env/")
        .expect("the metadata path ends with /env/<name>/mcp");
    // The name is the segment before the final `mcp`.
    let segment = path.split('/').count() - 2;
    let resource = mcp_resource(&snapshot.gateway_url, &first.env);
    let base = resource
        .rsplit_once("/env/")
        .map_or(resource.as_str(), |(base, _)| base);
    let body = format!(
        "toJson({{\"resource\": {} + request.path.split(\"/\")[{segment}] + \"/mcp\", \
         \"authorization_servers\": [{}], \"bearer_methods_supported\": [\"header\"]}})",
        cel_string(&format!("{base}/env/")),
        cel_string(&snapshot.public_url),
    );
    json!({
        "name": "mcp-resource-metadata",
        "gateways": PUBLIC,
        "matches": [{ "path": {
            "regex": format!("^{}/env/[a-z0-9-]{{1,63}}/mcp$", regex_literal(prefix)),
        } }],
        "policies": {
            "directResponse": { "status": 200, "bodyExpression": body },
            "responseHeaderModifier": { "set": { "content-type": "application/json" } },
        },
    })
}

/// `path` as a regular expression that matches only itself.
fn regex_literal(path: &str) -> String {
    let mut literal = String::new();
    for c in path.chars() {
        if r"\.+*?()|[]{}^$".contains(c) {
            literal.push('\\');
        }
        literal.push(c);
    }
    literal
}
