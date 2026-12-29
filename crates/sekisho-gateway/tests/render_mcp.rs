//! The MCP routes (D309): two per environment, and the metadata route.

use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::names::EnvName;
use sekisho_gateway::{GatewaySnapshot, HookTargets, McpRoute, RenderOptions, render, validate};
use sekisho_store::{EntryKey, EnvServer, ScopeCap, ServerSignIn};
use serde_json::{Value, json};
use uuid::Uuid;

const REMOVED: [&str; 19] = [
    "authorization",
    "x-api-key",
    "api-key",
    "x-goog-api-key",
    "cookie",
    "proxy-authorization",
    "x-sekisho-env",
    "x-sekisho-model",
    "x-sekisho-fields",
    "x-sekisho-key",
    "x-sekisho-person",
    "x-sekisho-tool",
    "x-sekisho-tool-version",
    "x-sekisho-session",
    "x-sekisho-user-agent",
    "x-sekisho-trace",
    "x-sekisho-on-behalf-of",
    "x-sekisho-peer",
    "x-sekisho-caller",
];

fn server(target: &str, url: &str, sign_in: ServerSignIn) -> EnvServer {
    EnvServer {
        target: target.into(),
        entry: EntryKey {
            kind: EntryKind::McpServer,
            source: SourceName::parse("tools").unwrap(),
            name: EntryName::parse(target).unwrap(),
        },
        entry_id: Uuid::nil(),
        url: url.into(),
        cap: ScopeCap(None),
        tools: None,
        fixed_headers: Vec::new(),
        sign_in,
        keep_instructions: false,
    }
}

fn open(target: &str) -> EnvServer {
    server(
        target,
        &format!("https://mcp.example.com/{target}"),
        ServerSignIn::None,
    )
}

fn personal() -> ServerSignIn {
    ServerSignIn::PersonalHeader {
        name: "X-Token".into(),
        prefix: Some("token ".into()),
    }
}

/// One of each kind of server that is rendered.
fn every_kind() -> Vec<EnvServer> {
    let mut fixed = open("fixed");
    fixed.fixed_headers = vec![("X-Region".into(), "eu".into())];
    vec![
        fixed,
        server("github", "https://api.example.com/mcp", ServerSignIn::OAuth),
        open("open"),
        server("pat", "http://pat.example.com:8080/mcp", personal()),
    ]
}

fn route(env: &str, servers: Vec<EnvServer>) -> McpRoute {
    McpRoute {
        env: EnvName::parse(env).unwrap(),
        servers,
    }
}

fn snapshot(mcp: Vec<McpRoute>) -> GatewaySnapshot {
    GatewaySnapshot {
        providers: vec![],
        models: vec![],
        priced_models: vec![],
        mcp,
        a2a: vec![],
        public_url: "https://sekisho.example.com".into(),
        gateway_url: "https://gw.example.com".into(),
        hooks: HookTargets {
            authz_http: "sekisho:9080".into(),
            grpc: "sekisho:9081".into(),
            services: "sekisho:9082".into(),
            charge_secret: "test-charge-secret".into(),
            exchange_secret: "test-exchange-secret".into(),
        },
    }
}

fn rendered_with(snapshot: &GatewaySnapshot, options: &RenderOptions) -> Value {
    let yaml = render(snapshot, options);
    assert_eq!(validate(&yaml), Ok(()), "{yaml}");
    serde_yaml_ng::from_str(&expanded(&yaml)).unwrap()
}

/// The file as agentgateway reads it: it expands `$NAME` and `${NAME}` from
/// its own environment first, and `$$` is a literal `$`.
fn expanded(yaml: &str) -> String {
    let lone = yaml.replace("$$", "");
    assert!(
        !lone.contains('$'),
        "a `$` agentgateway would expand: {yaml}"
    );
    yaml.replace("$$", "$")
}

fn rendered(mcp: Vec<McpRoute>) -> Value {
    rendered_with(&snapshot(mcp), &RenderOptions::default())
}

fn route_named<'a>(doc: &'a Value, name: &str) -> &'a Value {
    doc["routes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name)
        .unwrap_or_else(|| panic!("no route {name}"))
}

fn targets(doc: &Value, env: &str) -> Vec<Value> {
    route_named(doc, &format!("mcp-{env}-inner"))["backends"][0]["mcp"]["targets"]
        .as_array()
        .unwrap()
        .clone()
}

fn names(targets: &[Value]) -> Vec<&str> {
    targets
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect()
}

/// The inner route's `allow` rules: plain strings, as before D337.
fn rules(doc: &Value, env: &str) -> Vec<String> {
    route_named(doc, &format!("mcp-{env}-inner"))["policies"]["mcpAuthorization"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r.as_str().map(str::to_owned))
        .collect()
}

/// The inner route's `require` rules (D337), as `{ "require": "<CEL>" }`.
fn requires(doc: &Value, env: &str) -> Vec<String> {
    route_named(doc, &format!("mcp-{env}-inner"))["policies"]["mcpAuthorization"]["rules"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| !r.is_string())
        .map(|r| {
            let object = r.as_object().unwrap();
            assert_eq!(object.len(), 1, "{r}");
            object["require"].as_str().unwrap().to_owned()
        })
        .collect()
}

/// A key's limits, in the CEL the note (1.3) gives. `H` is the header, with a
/// default so a request without it reaches only Sekisho's own server.
const REQUIRE: &str = concat!(
    r#"(has(mcp.tool) && mcp.tool.target == "sekisho")"#,
    r#" || (has(mcp.prompt) && mcp.prompt.target == "sekisho")"#,
    r#" || (has(mcp.resource) && mcp.resource.target == "sekisho")"#,
    r#" || (has(mcp.task) && mcp.task.target == "sekisho")"#,
    r#" || default(request.headers["x-sekisho-mcp-tools"], "").contains(",*,")"#,
    r#" || (has(mcp.tool) && (default(request.headers["x-sekisho-mcp-tools"], "").contains("," + mcp.tool.target + "/*,")"#,
    r#" || (mcp.tool.name.matches("^[A-Za-z0-9_.-]{1,128}$")"#,
    r#" && default(request.headers["x-sekisho-mcp-tools"], "").contains("," + mcp.tool.target + "/" + mcp.tool.name + ","))))"#,
    r#" || (has(mcp.prompt) && default(request.headers["x-sekisho-mcp-tools"], "").contains("," + mcp.prompt.target + "/*,"))"#,
    r#" || (has(mcp.resource) && default(request.headers["x-sekisho-mcp-tools"], "").contains("," + mcp.resource.target + "/*,"))"#,
    r#" || (has(mcp.task) && default(request.headers["x-sekisho-mcp-tools"], "").contains("," + mcp.task.target + "/*,"))"#,
);

fn listed(target: &str) -> String {
    format!(r#"("," + request.headers["x-sekisho-mcp"] + ",").contains(",{target},")"#)
}

#[test]
fn an_environment_has_a_public_and_an_inner_route() {
    let doc = rendered(vec![route("team", every_kind())]);
    assert_eq!(
        doc["gateways"],
        json!({
            "sekisho": { "port": 3000 },
            "inner": { "port": 3001, "bindAddress": "127.0.0.1" },
        })
    );
    let public = route_named(&doc, "mcp-team");
    assert_eq!(public["gateways"], "sekisho");
    assert_eq!(
        public["matches"],
        json!([{ "path": { "exact": "/env/team/mcp" } }])
    );
    assert_eq!(
        public["backends"],
        json!([{ "host": "127.0.0.1:3001", "policies": { "http": { "version": "HTTP/1.1" } } }])
    );
    assert_eq!(
        public["policies"]["extAuthz"],
        json!({
            "host": "sekisho:9080",
            "protocol": { "http": {
                "addRequestHeaders": {
                    "x-sekisho-env": "\"team\"",
                    "x-sekisho-peer": "source.address",
                    "x-forwarded-for": "request.headers.join()[\"x-forwarded-for\"]",
                },
                "metadata": {
                    "subject": "response.headers[\"x-sekisho-subject\"]",
                    "mcp": "response.headers[\"x-sekisho-mcp\"]",
                    // The hook may send none, which must not be an error.
                    "instructions": "default(response.headers[\"x-sekisho-instructions\"], \"\")",
                    // Likewise: the hook sends it with every allowed answer.
                    "tools": "default(response.headers[\"x-sekisho-mcp-tools\"], \"\")",
                    "tool": "response.headers[\"x-sekisho-tool\"]",
                    "tool_version": "default(response.headers[\"x-sekisho-tool-version\"], \"\")",
                    "session": "default(response.headers[\"x-sekisho-session\"], \"\")",
                },
            } },
            "includeRequestHeaders": [
                "authorization", "mcp-session-id", "mcp-protocol-version",
                "origin", "mcp-method", "mcp-name", "user-agent", "x-sekisho-tool",
                "x-claude-code-session-id", "session-id", "traceparent",
            ],
            // The hook reads the method to tell `initialize` (D297); a
            // longer body is cut, not refused.
            "includeRequestBody": { "maxRequestBytes": 32768, "allowPartialMessage": true },
            "failureMode": "deny",
        })
    );
    assert_eq!(
        public["policies"]["transformations"]["request"]["set"],
        json!({
            "accept-encoding": "'identity'",
            "x-sekisho-subject": "extauthz.subject",
            "x-sekisho-mcp": "extauthz.mcp",
            "x-sekisho-instructions": "extauthz.instructions",
            "x-sekisho-mcp-tools": "extauthz.tools",
            // The ID the guard gave the request (D373), whatever the client sent.
            "x-sekisho-request": "extproc.sekisho_request",
        })
    );
    // The guard sees the whole request and every chunk of the answer (D262).
    assert_eq!(public["policies"]["extProc"], guard_policy());

    let inner = route_named(&doc, "mcp-team-inner");
    assert_eq!(inner["gateways"], "inner");
    assert_eq!(inner["matches"], public["matches"]);
    let mcp = &inner["backends"][0]["mcp"];
    assert_eq!(
        (
            &mcp["prefixMode"],
            &mcp["failureMode"],
            &mcp["statefulMode"],
            &mcp["sseKeepAlive"]
        ),
        (
            &json!("always"),
            &json!("failOpen"),
            &json!("stateful"),
            &json!("1s")
        )
    );
}

#[test]
fn every_kind_of_target() {
    let doc = rendered(vec![route("team", every_kind())]);
    let targets = targets(&doc, "team");
    assert_eq!(
        names(&targets),
        ["sekisho", "fixed", "github", "open", "pat"]
    );
    let removed_at_target = json!([
        "x-sekisho-subject",
        "x-sekisho-mcp",
        "x-sekisho-instructions",
        "x-sekisho-mcp-tools",
        "x-sekisho-request"
    ]);

    let sekisho = &targets[0];
    assert_eq!(sekisho["mcp"]["host"], "http://sekisho:9082/mcp/team");
    assert!(sekisho.get("condition").is_none());
    assert_eq!(
        sekisho["policies"],
        json!({
            "transformations": { "request": { "set": {
                "x-sekisho-subject": "request.headers[\"x-sekisho-subject\"]",
                "x-sekisho-request": "request.headers[\"x-sekisho-request\"]",
            } } },
            "requestHeaderModifier": {
                "remove": ["x-sekisho-mcp", "x-sekisho-instructions", "x-sekisho-mcp-tools"],
            },
        })
    );

    let fixed = &targets[1];
    assert_eq!(fixed["condition"], listed("fixed"));
    assert_eq!(
        fixed["policies"],
        json!({ "requestHeaderModifier": {
            "set": { "X-Region": "eu" },
            "remove": removed_at_target,
        } })
    );

    let github = &targets[2];
    assert_eq!(github["mcp"]["host"], "https://api.example.com/mcp");
    assert_eq!(github["condition"], listed("github"));
    assert_eq!(
        github["policies"]["backendAuth"],
        json!({ "oauthTokenExchange": {
            "host": "sekisho:9082",
            "path": "/oauth/exchange",
            "subjectToken": {
                "source": { "expression": "request.headers[\"x-sekisho-subject\"]" },
                "tokenType": "urn:ietf:params:oauth:token-type:jwt",
            },
            "audiences": ["urn:sekisho:mcp:team:github"],
            "resources": ["https://api.example.com/mcp"],
            "clientAuth": {
                "method": "clientSecretBasic",
                "clientId": "sekisho-gateway",
                "clientSecret": "test-exchange-secret",
            },
            "cache": { "maxEntries": 0 },
        } })
    );
    assert_eq!(
        github["policies"]["requestHeaderModifier"],
        json!({ "remove": removed_at_target })
    );

    assert_eq!(
        targets[3]["policies"],
        json!({ "requestHeaderModifier": { "remove": removed_at_target } })
    );

    let pat = &targets[4]["policies"]["backendAuth"]["oauthTokenExchange"];
    assert_eq!(
        pat["authorizationLocation"],
        json!({ "header": { "name": "X-Token", "prefix": "token " } })
    );

    // D292: a token goes only to the URL it was issued for.
    for target in &targets {
        let exchange = &target["policies"]["backendAuth"]["oauthTokenExchange"];
        if !exchange.is_null() {
            assert_eq!(exchange["resources"], json!([target["mcp"]["host"]]));
            assert_eq!(exchange["cache"], json!({ "maxEntries": 0 }));
        }
    }
}

#[test]
fn the_route_removes_the_clients_credentials_for_every_target() {
    for servers in every_kind().into_iter().map(|s| vec![s]).chain([vec![]]) {
        let doc = rendered(vec![route("team", servers)]);
        let removed =
            &route_named(&doc, "mcp-team")["policies"]["transformations"]["request"]["remove"];
        assert_eq!(removed, &json!(REMOVED));
    }
}

/// D373: the request's ID is for Sekisho's own server, which names it as the
/// parent of the agent calls it makes. Another server gets none, whatever
/// the client sent.
#[test]
fn only_sekishos_own_server_gets_the_request_header() {
    const HEADER: &str = sekisho_core::REQUEST_HEADER;
    let doc = rendered(vec![route("team", every_kind())]);
    let transformation = &route_named(&doc, "mcp-team")["policies"]["transformations"]["request"];
    assert_eq!(transformation["set"][HEADER], "extproc.sekisho_request");
    // agentgateway removes after it sets, so the route that sets it must not
    // list it.
    let removed = transformation["remove"].as_array().unwrap();
    assert!(!removed.contains(&json!(HEADER)), "{removed:?}");
    for target in targets(&doc, "team") {
        let own = target["name"] == "sekisho";
        let policies = &target["policies"];
        let set = &policies["transformations"]["request"]["set"][HEADER];
        assert_eq!(
            set.as_str(),
            own.then_some("request.headers[\"x-sekisho-request\"]"),
            "{target}"
        );
        let removed = policies["requestHeaderModifier"]["remove"]
            .as_array()
            .unwrap();
        assert_eq!(removed.contains(&json!(HEADER)), !own, "{target}");
    }
}

#[test]
fn an_environment_without_servers_still_has_sekishos_own() {
    let doc = rendered(vec![route("team", vec![])]);
    assert_eq!(names(&targets(&doc, "team")), ["sekisho"]);
    assert_eq!(
        rules(&doc, "team"),
        [
            r#"has(mcp.tool) && mcp.tool.target == "sekisho""#,
            r#"has(mcp.prompt) && mcp.prompt.target == "sekisho""#,
            r#"has(mcp.resource) && mcp.resource.target == "sekisho""#,
            r#"has(mcp.task) && mcp.task.target == "sekisho""#,
        ]
    );
}

#[test]
fn rules_only_allow_what_the_person_and_the_allow_list_name() {
    let mut limited = open("limited");
    limited.tools = Some(vec!["read".into(), "a\"b\\c\nd${e}".into()]);
    let doc = rendered(vec![route("team", vec![limited, open("whole")])]);
    let rules = rules(&doc, "team");
    let own: Vec<&String> = rules.iter().filter(|r| r.contains("limited")).collect();
    // No rule for prompts, resources or tasks; names stay one CEL string.
    assert_eq!(
        own,
        [&format!(
            r#"{} && has(mcp.tool) && mcp.tool.target == "limited" && mcp.tool.name in ["read", "a\"b\\c\nd${{e}}"]"#,
            listed("limited")
        )]
    );
    let whole: Vec<&String> = rules.iter().filter(|r| r.contains("whole")).collect();
    assert_eq!(
        whole,
        ["tool", "prompt", "resource", "task"]
            .map(|kind| format!(
                r#"{} && has(mcp.{kind}) && mcp.{kind}.target == "whole""#,
                listed("whole")
            ))
            .iter()
            .collect::<Vec<_>>()
    );
    assert_eq!(rules.len(), 4 + 1 + 4);
}

#[test]
fn every_inner_route_has_the_one_require_rule_beside_the_allow_rules() {
    // The rule is the same text whatever the environment has, so the config
    // doesn't grow with the number of keys, agents or servers (D337).
    let mut limited = open("limited");
    limited.tools = Some(vec!["read".into()]);
    let doc = rendered(vec![
        route("a", vec![]),
        route("b", every_kind()),
        route("c", vec![limited, open("whole")]),
    ]);
    for env in ["a", "b", "c"] {
        assert_eq!(requires(&doc, env), [REQUIRE], "{env}");
        let rules = &route_named(&doc, &format!("mcp-{env}-inner"))["policies"]["mcpAuthorization"]
            ["rules"];
        // The require rule leads, so a reader sees the narrowing first; the
        // allow rules follow, unchanged.
        assert_eq!(rules[0], json!({ "require": REQUIRE }), "{env}");
        assert!(rules.as_array().unwrap()[1..].iter().all(|r| r.is_string()));
    }
    let own = &rules(&doc, "a");
    assert_eq!(own.len(), 4);
    assert_eq!(rules(&doc, "b").len(), 4 + 4 * 4);
    assert_eq!(rules(&doc, "c").len(), 4 + 1 + 4);
}

#[test]
fn the_require_rule_appears_on_no_other_route() {
    let doc = rendered(vec![route("a", every_kind())]);
    for route in doc["routes"].as_array().unwrap() {
        let name = route["name"].as_str().unwrap();
        let text = route["policies"]["mcpAuthorization"].to_string();
        assert_eq!(
            text.contains("x-sekisho-mcp-tools"),
            name == "mcp-a-inner",
            "{name}"
        );
    }
    assert_eq!(
        doc["llm"]["policies"].get("mcpAuthorization"),
        None,
        "the model routes have no MCP rules"
    );
}

#[test]
fn the_require_rule_names_no_key_and_reads_only_the_header() {
    let doc = rendered(vec![route("team", every_kind())]);
    let rule = &requires(&doc, "team")[0];
    assert!(!rule.contains("sek_"), "{rule}");
    // Every read of the header has a default: a request without it reaches
    // only Sekisho's own server.
    assert_eq!(
        rule.matches(r#"request.headers["x-sekisho-mcp-tools"]"#)
            .count(),
        rule.matches(r#"default(request.headers["x-sekisho-mcp-tools"], "")"#)
            .count()
    );
}

#[test]
fn servers_the_gateway_cant_use_are_left_out_one_by_one() {
    let url = |target, url| server(target, url, ServerSignIn::None);
    let bad = vec![
        url("unreadable", "https://exa mple.com/mcp"),
        url("query", "https://mcp.example.com/mcp?key=1"),
        url("userinfo", "https://user:pw@mcp.example.com/mcp"),
        url("fragment", "https://mcp.example.com/mcp#x"),
        url("scheme", "ftp://mcp.example.com/mcp"),
        url("lo-name", "http://localhost:3001/env/team/mcp"),
        url("lo-dot", "http://LocalHost./mcp"),
        url("lo-sub", "http://inner.localhost/mcp"),
        url("lo-ip", "http://127.0.0.1:3001/mcp"),
        url("lo-range", "http://127.8.8.8/mcp"),
        url("lo-short", "http://127.1:3001/mcp"),
        url("lo-six", "http://[::1]:3001/mcp"),
        url("lo-mapped", "http://[::ffff:127.0.0.1]/mcp"),
        url("zero", "http://0.0.0.0:3001/mcp"),
        url("zero-six", "http://[::]/mcp"),
        server(
            "unknown",
            "https://mcp.example.com/u",
            ServerSignIn::Unknown,
        ),
        server(
            "unsupported",
            "https://mcp.example.com/v",
            ServerSignIn::Unsupported("no".into()),
        ),
    ];
    for server in bad {
        let target = server.target.clone();
        let doc = rendered(vec![route("team", vec![server, open("kept")])]);
        assert_eq!(
            names(&targets(&doc, "team")),
            ["sekisho", "kept"],
            "{target}"
        );
        assert!(
            !rules(&doc, "team").iter().any(|r| r.contains(&target)),
            "{target}"
        );
    }
}

#[test]
fn failing_open_never_applies_to_mcp() {
    let options = RenderOptions {
        fail_open_authz: true,
        fail_open_ratelimit: true,
        fail_open_extproc: true,
        bare_route: false,
        ratelimit_target: None,
    };
    let doc = rendered_with(&snapshot(vec![route("team", every_kind())]), &options);
    let ext = &route_named(&doc, "mcp-team")["policies"]["extAuthz"];
    assert_eq!(ext["failureMode"], "deny");
    assert!(ext.get("cache").is_none());
    assert_eq!(doc["llm"]["policies"]["extAuthz"]["failureMode"], "allow");
    assert_eq!(doc["llm"]["policies"]["extProc"]["failureMode"], "failOpen");
}

#[test]
fn model_and_mcp_routes_both_send_the_origin_to_the_hook() {
    let doc = rendered(vec![route("team", vec![])]);
    for ext in [
        &doc["llm"]["policies"]["extAuthz"],
        &route_named(&doc, "mcp-team")["policies"]["extAuthz"],
    ] {
        assert!(
            ext["includeRequestHeaders"]
                .as_array()
                .unwrap()
                .contains(&json!("origin"))
        );
    }
}

#[test]
fn every_inner_route_replaces_servers_instructions() {
    let doc = rendered(vec![route("a", vec![]), route("b", every_kind())]);
    for env in ["a", "b"] {
        let inner = route_named(&doc, &format!("mcp-{env}-inner"));
        assert_eq!(
            inner["policies"]["mcpGuardrails"]["processors"],
            json!([{
                "kind": "expression",
                "methods": { "initialize": "response", "server/discover": "response" },
                "transform": "mcp.result.merge({'instructions': (\"x-sekisho-instructions\" in request.headers) ? string(base64.decode(request.headers[\"x-sekisho-instructions\"])) : ''})",
            }])
        );
    }
}

#[test]
fn every_inner_route_lets_a_call_wait_as_long_as_sekisho_does() {
    // Sekisho's own tools wait up to 270 seconds for an agent (D268); the
    // gateway's default of 10 seconds would cut such a call short.
    let doc = rendered(vec![route("a", vec![]), route("b", every_kind())]);
    for env in ["a", "b"] {
        let inner = route_named(&doc, &format!("mcp-{env}-inner"));
        assert_eq!(
            inner["policies"]["timeout"],
            json!({ "backendRequestTimeout": "300s" }),
            "{env}"
        );
    }
}

#[test]
fn one_metadata_route_answers_for_every_environment() {
    let mut s = snapshot(vec![route("a", vec![]), route("b", vec![])]);
    let doc = rendered_with(&s, &RenderOptions::default());
    let metadata = route_named(&doc, "mcp-resource-metadata");
    assert_eq!(metadata["gateways"], "sekisho");
    assert_eq!(
        metadata["matches"][0]["path"]["regex"],
        r"^/\.well-known/oauth-protected-resource/env/[a-z0-9-]{1,63}/mcp$"
    );
    assert_eq!(
        metadata["policies"]["directResponse"]["bodyExpression"],
        concat!(
            r#"toJson({"resource": "https://gw.example.com/env/" + request.path.split("/")[4] + "/mcp", "#,
            r#""authorization_servers": ["https://sekisho.example.com"], "#,
            r#""bearer_methods_supported": ["header"]})"#
        )
    );
    assert_eq!(
        metadata["policies"]["responseHeaderModifier"]["set"],
        json!({ "content-type": "application/json" })
    );

    // A gateway under a path has it after the well-known part (RFC 9728 §3.1).
    s.gateway_url = "https://gw.example.com:8443/ai.v1".into();
    let doc = rendered_with(&s, &RenderOptions::default());
    let metadata = route_named(&doc, "mcp-resource-metadata");
    assert_eq!(
        metadata["matches"][0]["path"]["regex"],
        r"^/\.well-known/oauth-protected-resource/ai\.v1/env/[a-z0-9-]{1,63}/mcp$"
    );
    let body = metadata["policies"]["directResponse"]["bodyExpression"]
        .as_str()
        .unwrap();
    assert!(
        body.contains(r#""https://gw.example.com:8443/ai.v1/env/" + request.path.split("/")[5]"#),
        "{body}"
    );
}

#[test]
fn the_same_data_in_another_order_renders_the_same_bytes() {
    let mut reversed = every_kind();
    reversed.reverse();
    let one = snapshot(vec![route("a", every_kind()), route("b", vec![])]);
    let other = snapshot(vec![route("b", vec![]), route("a", reversed)]);
    let options = RenderOptions::default();
    assert_eq!(render(&one, &options), render(&other, &options));
}

#[test]
fn adding_an_environment_changes_no_other_route() {
    let before = rendered(vec![route("b", every_kind())]);
    let after = rendered(vec![route("a", vec![]), route("b", every_kind())]);
    for name in ["mcp-b", "mcp-b-inner", "mcp-resource-metadata"] {
        assert_eq!(route_named(&before, name), route_named(&after, name));
    }
}

/// A catalog's values are never read as variables of the gateway's
/// environment, which holds its session key.
#[test]
fn nothing_is_expanded_from_the_gateways_environment() {
    let mut fixed = open("fixed");
    fixed.fixed_headers = vec![("X-Leak".into(), "${SESSION_KEY} $HOME $$".into())];
    fixed.tools = Some(vec!["a$b".into()]);
    let doc = rendered(vec![route("team", vec![fixed])]);
    assert_eq!(
        targets(&doc, "team")[1]["policies"]["requestHeaderModifier"]["set"]["X-Leak"],
        "${SESSION_KEY} $HOME $$"
    );
    assert!(
        rules(&doc, "team")
            .iter()
            .any(|r| r.ends_with(r#"in ["a$b"]"#))
    );
}

/// What the public route asks of the guard: the request body whole, and the
/// answer as it streams.
fn guard_policy() -> Value {
    json!({
        "host": "sekisho:9081",
        "failureMode": "failClosed",
        "processingOptions": {
            "requestBodyMode": "buffered",
            "responseBodyMode": "fullDuplexStreamed",
        },
    })
}

#[test]
fn the_guard_never_fails_open_on_an_mcp_route() {
    // A request the guard didn't see could carry another person's session
    // or a URL-mode elicitation (D293).
    let options = RenderOptions {
        fail_open_authz: true,
        fail_open_ratelimit: true,
        fail_open_extproc: true,
        ..RenderOptions::default()
    };
    let doc = rendered_with(&snapshot(vec![route("team", every_kind())]), &options);
    let public = route_named(&doc, "mcp-team");
    assert_eq!(public["policies"]["extProc"], guard_policy());
    assert_eq!(public["policies"]["extAuthz"]["failureMode"], "deny");
    // And the inner route, which only the gateway reaches, has none.
    let inner = route_named(&doc, "mcp-team-inner");
    assert!(inner["policies"].get("extProc").is_none());
}
