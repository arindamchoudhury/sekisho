//! The A2A routes (D265–D267, D293): a call route and a card route for each
//! agent an environment can call.

use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_gateway::{
    A2aAgentRoute, A2aCredential, A2aRoute, GatewaySnapshot, HookTargets, RenderOptions, render,
    validate,
};
use serde_json::{Value, json};

const REMOVED: [&str; 23] = [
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
    "x-sekisho-subject",
    "x-sekisho-mcp",
    "x-sekisho-instructions",
    "x-sekisho-mcp-tools",
    "x-sekisho-request",
];

fn card(name: &str) -> Value {
    json!({ "name": name, "supportedInterfaces": [], "description": "Has a $ in it: ${NOT_EXPANDED}" })
}

fn agent(target: &str, url: &str) -> A2aAgentRoute {
    A2aAgentRoute {
        target: target.into(),
        url: url.into(),
        card: Some(card(target)),
        credential: None,
    }
}

fn env(name: &str, agents: Vec<A2aAgentRoute>) -> A2aRoute {
    A2aRoute {
        env: EnvName::parse(name).unwrap(),
        agents,
    }
}

fn snapshot(a2a: Vec<A2aRoute>) -> GatewaySnapshot {
    GatewaySnapshot {
        providers: vec![],
        models: vec![],
        priced_models: vec![],
        mcp: vec![],
        a2a,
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

fn rendered_with(snapshot: &GatewaySnapshot, options: &RenderOptions) -> Value {
    let yaml = render(snapshot, options);
    assert_eq!(validate(&yaml), Ok(()), "{yaml}");
    serde_yaml_ng::from_str(&expanded(&yaml)).unwrap()
}

fn rendered(a2a: Vec<A2aRoute>) -> Value {
    rendered_with(&snapshot(a2a), &RenderOptions::default())
}

fn routes(doc: &Value) -> Vec<&Value> {
    doc["routes"]
        .as_array()
        .map(|r| r.iter().collect())
        .unwrap_or_default()
}

fn route<'a>(doc: &'a Value, name: &str) -> &'a Value {
    routes(doc)
        .into_iter()
        .find(|r| r["name"] == name)
        .unwrap_or_else(|| panic!("no route {name}"))
}

fn names(doc: &Value) -> Vec<&str> {
    routes(doc)
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect()
}

fn one() -> Vec<A2aRoute> {
    vec![env(
        "data-team",
        vec![agent("weather", "https://agent.example.com/a2a")],
    )]
}

#[test]
fn each_agent_gets_a_call_route_and_a_card_route_with_stable_names() {
    let doc = rendered(vec![
        env(
            "ml-team",
            vec![agent("planner", "http://planner.internal:8080/")],
        ),
        env(
            "data-team",
            vec![
                agent("weather", "https://agent.example.com/a2a"),
                agent("calendar", "https://cal.example.com/rpc"),
            ],
        ),
    ]);
    assert_eq!(
        names(&doc),
        [
            "a2a.data-team.calendar",
            "a2a.data-team.calendar.card",
            "a2a.data-team.weather",
            "a2a.data-team.weather.card",
            "a2a.ml-team.planner",
            "a2a.ml-team.planner.card",
        ]
    );
    // The same snapshot always renders the same file.
    let again = rendered(vec![
        env(
            "data-team",
            vec![
                agent("calendar", "https://cal.example.com/rpc"),
                agent("weather", "https://agent.example.com/a2a"),
            ],
        ),
        env(
            "ml-team",
            vec![agent("planner", "http://planner.internal:8080/")],
        ),
    ]);
    assert_eq!(doc, again);
}

#[test]
fn no_agents_no_routes() {
    let doc = rendered(vec![]);
    assert!(doc.get("routes").is_none());
}

#[test]
fn a_call_goes_to_exactly_one_path_by_post() {
    let doc = rendered(one());
    let call = route(&doc, "a2a.data-team.weather");
    assert_eq!(call["gateways"], "sekisho");
    assert_eq!(
        call["matches"],
        json!([{ "path": { "exact": "/env/data-team/a2a/weather" }, "method": "POST" }])
    );
    assert_eq!(
        call["policies"]["authorization"]["rules"],
        json!([{ "require": "request.method == 'POST' && has(extauthz.person)" }])
    );
    assert_eq!(call["policies"]["a2a"], json!({}));
}

#[test]
fn a_call_reaches_the_agent_at_its_own_host_and_path() {
    let doc = rendered(vec![env(
        "data-team",
        vec![
            agent("secure", "https://agent.example.com/a2a/v1"),
            agent("plain", "http://plain.internal:8080/rpc"),
            agent("root", "https://root.example.com"),
        ],
    )]);
    let secure = route(&doc, "a2a.data-team.secure");
    assert_eq!(secure["backends"][0]["host"], "agent.example.com:443");
    assert_eq!(secure["backends"][0]["policies"]["backendTLS"], json!({}));
    assert_eq!(
        secure["policies"]["urlRewrite"],
        json!({ "authority": { "full": "agent.example.com" }, "path": { "full": "/a2a/v1" } })
    );
    let plain = route(&doc, "a2a.data-team.plain");
    assert_eq!(plain["backends"][0]["host"], "plain.internal:8080");
    assert!(plain["backends"][0].get("policies").is_none());
    assert_eq!(
        plain["policies"]["urlRewrite"],
        json!({ "authority": { "full": "plain.internal:8080" }, "path": { "full": "/rpc" } })
    );
    let root = route(&doc, "a2a.data-team.root");
    assert_eq!(
        root["policies"]["urlRewrite"]["path"],
        json!({ "full": "/" })
    );
}

#[test]
fn the_hook_reads_the_body_up_to_the_limit_and_never_fails_open() {
    let hostile = RenderOptions {
        fail_open_authz: true,
        fail_open_ratelimit: true,
        fail_open_extproc: true,
        bare_route: false,
        ratelimit_target: None,
    };
    for options in [RenderOptions::default(), hostile] {
        let doc = rendered_with(&snapshot(one()), &options);
        for name in ["a2a.data-team.weather", "a2a.data-team.weather.card"] {
            assert_eq!(
                route(&doc, name)["policies"]["extAuthz"]["failureMode"],
                "deny",
                "{name}"
            );
            assert_eq!(
                route(&doc, name)["policies"]["extAuthz"]["host"],
                "sekisho:9080"
            );
        }
        let call = route(&doc, "a2a.data-team.weather");
        assert_eq!(
            call["policies"]["extAuthz"]["includeRequestBody"],
            json!({ "maxRequestBytes": 2 * 1024 * 1024 })
        );
        assert_eq!(call["policies"]["extProc"]["failureMode"], "failClosed");
        assert_eq!(call["policies"]["extProc"]["host"], "sekisho:9081");
        assert_eq!(
            call["policies"]["extProc"]["processingOptions"],
            json!({ "requestBodyMode": "none", "responseBodyMode": "fullDuplexStreamed" })
        );
    }
}

#[test]
fn the_clients_credentials_and_sekisho_headers_never_reach_the_agent() {
    let doc = rendered(one());
    let call = route(&doc, "a2a.data-team.weather");
    let removed: Vec<&str> = call["policies"]["transformations"]["request"]["remove"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h.as_str().unwrap())
        .collect();
    // Every header name Sekisho uses but the caller token's, which is set from
    // the hook's answer: agentgateway removes after it sets, and a set that
    // fails (the hook sent no token) leaves no header either.
    assert_eq!(removed, REMOVED);
    assert_eq!(
        call["policies"]["transformations"]["request"]["set"],
        json!({ "accept-encoding": "'identity'", "x-sekisho-caller": "extauthz.caller" })
    );
}

#[test]
fn every_call_route_passes_the_caller_token_the_hooks_send_and_none_otherwise() {
    // The render doesn't depend on whether an agent is linked or told who
    // calls (D341): a link made a moment ago needs no new config, because the
    // hooks alone decide whether a token is sent.
    let doc = rendered(vec![env(
        "data-team",
        vec![
            agent("who", "https://who.example.com/a2a"),
            agent("weather", "https://w.example.com/a2a"),
        ],
    )]);
    for name in ["a2a.data-team.who", "a2a.data-team.weather"] {
        let call = route(&doc, name);
        let transformation = &call["policies"]["transformations"]["request"];
        assert_eq!(
            transformation["set"]["x-sekisho-caller"], "extauthz.caller",
            "{name}"
        );
        assert!(
            !transformation["remove"]
                .as_array()
                .unwrap()
                .contains(&json!("x-sekisho-caller")),
            "{name}"
        );
        // Null when the hook sends none, which `set` can't make a header of:
        // it removes the client's. Without the default the gateway would log
        // an error for each such call.
        assert_eq!(
            call["policies"]["extAuthz"]["protocol"]["http"]["metadata"]["caller"],
            "default(response.headers[\"x-sekisho-caller\"], null)",
            "{name}"
        );
    }
}

/// D372: the ID the hook recorded the call under goes to the guard, which
/// writes the call's end with it, and proves itself with the charge secret.
/// An older hook sends none, which must not fail the call.
#[test]
fn the_guard_of_a_call_route_is_told_the_calls_id() {
    let doc = rendered(one());
    let policies = &route(&doc, "a2a.data-team.weather")["policies"];
    assert_eq!(
        policies["extAuthz"]["protocol"]["http"]["metadata"]["request"],
        "default(response.headers[\"x-sekisho-request\"], \"\")"
    );
    assert_eq!(
        policies["extProc"]["requestAttributes"],
        json!({
            "request": "default(extauthz.request, \"\")",
            "secret": "\"test-charge-secret\"",
        })
    );
    // The agent isn't told it.
    let transformation = &policies["transformations"]["request"];
    assert!(transformation["set"].get("x-sekisho-request").is_none());
    assert!(
        transformation["remove"]
            .as_array()
            .unwrap()
            .contains(&json!("x-sekisho-request"))
    );
}

/// A card's hook answers neither who calls nor a request ID, so the gateway
/// asks for neither: it logs an error for each expression that finds nothing.
#[test]
fn a_card_route_asks_for_no_caller_and_no_request_id() {
    let doc = rendered(one());
    let policies = &route(&doc, "a2a.data-team.weather.card")["policies"];
    let metadata = policies["extAuthz"]["protocol"]["http"]["metadata"]
        .as_object()
        .unwrap();
    let mut asked: Vec<_> = metadata.keys().map(String::as_str).collect();
    asked.sort_unstable();
    assert_eq!(asked, ["key", "person", "session", "tool", "tool_version"]);
    assert!(policies.get("extProc").is_none());
}

#[test]
fn an_admins_credential_is_added_at_the_backend_after_the_clients_are_removed() {
    let mut weather = agent("weather", "https://agent.example.com/a2a");
    weather.credential = Some(A2aCredential {
        header: "Authorization".into(),
        value: Secret::new("Bearer abc${HOME}$x"),
    });
    let doc = rendered(vec![env("data-team", vec![weather])]);
    let call = route(&doc, "a2a.data-team.weather");
    // Still removed from the client's request, whatever the credential's name.
    let removed = call["policies"]["transformations"]["request"]["remove"]
        .as_array()
        .unwrap();
    assert!(removed.contains(&json!("authorization")));
    assert_eq!(
        call["backends"][0]["policies"]["requestHeaderModifier"],
        json!({ "set": { "Authorization": "Bearer abc${HOME}$x" } })
    );
    // And only there: no route policy carries it.
    let policies = serde_json::to_string(&call["policies"]).unwrap();
    assert!(!policies.contains("abc"));
}

#[test]
fn an_agents_credential_stays_out_of_the_card_route() {
    let mut weather = agent("weather", "https://agent.example.com/a2a");
    weather.credential = Some(A2aCredential {
        header: "x-agent-key".into(),
        value: Secret::new("s3cr3t-value"),
    });
    let doc = rendered(vec![env("data-team", vec![weather])]);
    let card = serde_json::to_string(route(&doc, "a2a.data-team.weather.card")).unwrap();
    assert!(!card.contains("s3cr3t-value"));
    assert!(!card.contains("x-agent-key"));
}

#[test]
fn the_card_is_static_text_behind_the_same_check() {
    let doc = rendered(one());
    let card_route = route(&doc, "a2a.data-team.weather.card");
    assert_eq!(
        card_route["matches"],
        json!([{
            "path": { "exact": "/env/data-team/a2a/weather/.well-known/agent-card.json" },
            "method": "GET",
        }])
    );
    assert_eq!(
        card_route["policies"]["authorization"]["rules"],
        json!([{ "require": "request.method == 'GET' && has(extauthz.person)" }])
    );
    let direct = &card_route["policies"]["directResponse"];
    assert_eq!(direct["status"], 200);
    assert_eq!(
        serde_json::from_str::<Value>(direct["body"].as_str().unwrap()).unwrap(),
        card("weather")
    );
    assert_eq!(
        card_route["policies"]["responseHeaderModifier"],
        json!({ "set": { "content-type": "application/json" } })
    );
    // Same check, no body.
    let authz = &card_route["policies"]["extAuthz"];
    assert_eq!(authz["host"], "sekisho:9080");
    assert!(authz.get("includeRequestBody").is_none());
    // Nothing is sent to the agent for its card.
    assert!(card_route.get("backends").is_none());
}

#[test]
fn an_agent_that_cant_be_given_to_the_gateway_has_neither_route() {
    let mut no_card = agent("nocard", "https://agent.example.com/a2a");
    no_card.card = None;
    let doc = rendered(vec![env(
        "data-team",
        vec![
            no_card,
            // The gateway's own computer, where the inner gateway trusts headers.
            agent("loopback", "http://127.0.0.1:3001/mcp"),
            agent("local", "http://localhost:3001/mcp"),
            agent("query", "https://agent.example.com/a2a?x=1"),
            agent("fine", "https://agent.example.com/a2a"),
        ],
    )]);
    assert_eq!(
        names(&doc),
        ["a2a.data-team.fine", "a2a.data-team.fine.card"]
    );
}

/// Plan 6: the call's and the card's hook read the same things about the
/// client as the model route's, and answers them for the charges (D228).
#[test]
fn the_hook_reads_the_coding_tool_on_both_routes() {
    let doc = rendered(one());
    for name in ["a2a.data-team.weather", "a2a.data-team.weather.card"] {
        let authz = &route(&doc, name)["policies"]["extAuthz"];
        let http = &authz["protocol"]["http"];
        assert_eq!(
            http["addRequestHeaders"],
            json!({
                "x-sekisho-peer": "source.address",
                "x-forwarded-for": "request.headers.join()[\"x-forwarded-for\"]",
            }),
            "{name}"
        );
        assert_eq!(
            authz["includeRequestHeaders"],
            json!([
                "authorization",
                "origin",
                "user-agent",
                "x-sekisho-tool",
                "x-claude-code-session-id",
                "session-id",
                "traceparent"
            ]),
            "{name}"
        );
        let metadata = &http["metadata"];
        assert_eq!(
            metadata["tool"], "response.headers[\"x-sekisho-tool\"]",
            "{name}"
        );
        for (key, header) in [
            ("tool_version", "x-sekisho-tool-version"),
            ("session", "x-sekisho-session"),
        ] {
            assert_eq!(
                metadata[key],
                format!("default(response.headers[\"{header}\"], \"\")"),
                "{name}"
            );
        }
    }
}

/// The call route rewrites the path, so it keeps the client's, without its
/// query, for the access log.
#[test]
fn a_call_route_keeps_the_clients_path_for_the_access_log() {
    let doc = rendered(one());
    let call = routes(&doc)
        .into_iter()
        .find(|r| r["policies"]["urlRewrite"].is_object())
        .expect("a call route");
    assert_eq!(
        call["policies"]["transformations"]["request"]["metadata"],
        json!({ "sekisho_path": "request.path" })
    );
    assert_eq!(
        doc["frontendPolicies"]["accessLog"]["add"]["http.path"],
        "default(metadata.sekisho_path, request.path)"
    );
}
