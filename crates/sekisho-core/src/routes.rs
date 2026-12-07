//! The gateway's paths, and the URL each MCP endpoint is known by.

use crate::names::{EntryName, EnvName};

/// What a gateway path is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteKind {
    /// A model endpoint, `/env/<env>/<api path>`.
    Model,
    /// An environment's MCP endpoint, `/env/<env>/mcp`.
    Mcp(EnvName),
    /// An agent's A2A endpoint, or its card.
    A2a {
        env: EnvName,
        agent: EntryName,
        card: bool,
    },
}

impl RouteKind {
    /// What `path`, without its query, is for. `None` for anything the
    /// gateway has no route for.
    pub fn of(path: &str) -> Option<RouteKind> {
        let (env, rest) = path.strip_prefix("/env/")?.split_once('/')?;
        let env = EnvName::parse(env).ok()?;
        if rest == "mcp" {
            return Some(RouteKind::Mcp(env));
        }
        if rest.starts_with("mcp/") || rest == "a2a" {
            return None;
        }
        let Some(agent) = rest.strip_prefix("a2a/") else {
            return (!rest.is_empty()).then_some(RouteKind::Model);
        };
        let (agent, card) = match agent.strip_suffix("/.well-known/agent-card.json") {
            Some(agent) => (agent, true),
            None => (agent, false),
        };
        let agent = EntryName::parse(agent).ok()?;
        Some(RouteKind::A2a { env, agent, card })
    }
}

/// `<gateway_url>/env/<env>/mcp`
pub fn mcp_resource(gateway_url: &str, env: &EnvName) -> String {
    format!("{}/env/{env}/mcp", gateway_url.trim_end_matches('/'))
}

/// The environment `resource` names, if it is exactly what [`mcp_resource`]
/// builds for it.
pub fn parse_mcp_resource(gateway_url: &str, resource: &str) -> Option<EnvName> {
    let env = resource
        .strip_prefix(gateway_url.trim_end_matches('/'))?
        .strip_prefix("/env/")?
        .strip_suffix("/mcp")?;
    EnvName::parse(env).ok()
}

/// Where the endpoint's protected resource metadata is (RFC 9728 §3.1):
/// `<origin>/.well-known/oauth-protected-resource<path of the resource>`.
pub fn resource_metadata_url(gateway_url: &str, env: &EnvName) -> String {
    let resource = mcp_resource(gateway_url, env);
    // The path starts at the first `/` after `scheme://`.
    let authority = resource.find("://").map_or(0, |at| at + 3);
    let path = resource[authority..]
        .find('/')
        .map_or(resource.len(), |at| authority + at);
    let (origin, path) = resource.split_at(path);
    format!("{origin}/.well-known/oauth-protected-resource{path}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const GATEWAY: &str = "https://gw.example.com";

    fn env(name: &str) -> EnvName {
        EnvName::parse(name).unwrap()
    }

    fn agent(name: &str) -> EntryName {
        EntryName::parse(name).unwrap()
    }

    #[test]
    fn paths_are_told_apart() {
        assert_eq!(RouteKind::of("/env/a/mcp"), Some(RouteKind::Mcp(env("a"))));
        for (path, card) in [
            ("/env/a/a2a/triage", false),
            ("/env/a/a2a/triage/.well-known/agent-card.json", true),
        ] {
            let want = RouteKind::A2a {
                env: env("a"),
                agent: agent("triage"),
                card,
            };
            assert_eq!(RouteKind::of(path), Some(want), "{path}");
        }
        for path in [
            "/env/a/openai/v1/chat/completions",
            "/env/a/anthropic/v1/messages",
        ] {
            assert_eq!(RouteKind::of(path), Some(RouteKind::Model), "{path}");
        }
        for path in [
            "/env/a/mcp/",
            "/env/A/mcp",
            "/env/a%2Fb/mcp",
            "/env/a/mcp/x",
            "/env//mcp",
            "/env/a/a2a/",
            "/env/a/a2a/x/y",
            "/env/a/a2a",
            "/env/a",
            "/mcp",
            "",
        ] {
            assert_eq!(RouteKind::of(path), None, "{path}");
        }
    }

    #[test]
    fn an_mcp_endpoint_is_its_exact_url() {
        let resource = mcp_resource(GATEWAY, &env("a"));
        assert_eq!(resource, "https://gw.example.com/env/a/mcp");
        // A URL's own trailing slash doesn't double.
        assert_eq!(mcp_resource("https://gw.example.com/", &env("a")), resource);
        assert_eq!(parse_mcp_resource(GATEWAY, &resource), Some(env("a")));
        for other in [
            "https://gw.example.com/env/a/mcp/",
            "https://evil.example.com/env/a/mcp",
            "https://gw.example.com.evil/env/a/mcp",
            "https://GW.example.com/env/a/mcp",
            "https://gw.example.com/env/A/mcp",
            "https://gw.example.com/env/a/mcp?x=1",
            "https://gw.example.com/env/a/mcp#x",
            "https://gw.example.com/env/a/b/mcp",
            "sekisho",
        ] {
            assert_eq!(parse_mcp_resource(GATEWAY, other), None, "{other}");
        }
    }

    #[test]
    fn metadata_sits_between_the_origin_and_the_path() {
        assert_eq!(
            resource_metadata_url(GATEWAY, &env("a")),
            "https://gw.example.com/.well-known/oauth-protected-resource/env/a/mcp"
        );
        assert_eq!(
            resource_metadata_url("https://gw.example.com:8443/ai", &env("a")),
            "https://gw.example.com:8443/.well-known/oauth-protected-resource/ai/env/a/mcp"
        );
    }
}
