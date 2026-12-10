use sekisho_a2a::rules::A2aVersion;
use sekisho_a2a::{Interface, NoInterface, interface, served_card};
use sekisho_catalog::card::check_card;
use sekisho_catalog::model::PinnedCard;
use serde_json::{Value, json};

const ROUTE_DEV_WEATHER: &str = "https://gw.example.com/env/dev/a2a/weather";
const ROUTE_DEV_HELPER: &str = "https://gw.example.com/env/dev/a2a/helper";
const ISSUER: &str = "https://sekisho.example.com";

fn pin(json: Value) -> PinnedCard {
    // Through the same check a sync makes.
    check_card(json.to_string().as_bytes()).unwrap()
}

fn golden(name: &str) -> Value {
    let path = format!("{}/tests/golden/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_v10_card_is_served_as_the_golden_file_says() {
    let pinned = pin(golden("card_v10.json"));
    let served = served_card(
        &pinned,
        "https://agent.example.com/a2a",
        ROUTE_DEV_WEATHER,
        ISSUER,
    )
    .unwrap();
    assert_eq!(served, golden("served_v10.json"));
}

#[test]
fn a_v03_card_is_served_as_the_golden_file_says() {
    let pinned = pin(golden("card_v03.json"));
    let served = served_card(
        &pinned,
        "https://agent.example.com/rpc",
        ROUTE_DEV_HELPER,
        ISSUER,
    )
    .unwrap();
    assert_eq!(served, golden("served_v03.json"));
}

/// Every string anywhere in `v`, with the path it was found at.
fn strings(v: &Value, path: String, out: &mut Vec<(String, String)>) {
    match v {
        Value::String(s) => out.push((path, s.clone())),
        Value::Array(list) => {
            for (i, item) in list.iter().enumerate() {
                strings(item, format!("{path}/{i}"), out);
            }
        }
        Value::Object(map) => {
            for (k, item) in map {
                strings(item, format!("{path}/{k}"), out);
            }
        }
        _ => {}
    }
}

#[test]
fn the_served_card_never_holds_the_agents_url_security_or_signatures() {
    for (card, entry, route) in [
        (
            golden("card_v10.json"),
            "https://agent.example.com/a2a",
            ROUTE_DEV_WEATHER,
        ),
        (
            golden("card_v03.json"),
            "https://agent.example.com/rpc",
            ROUTE_DEV_HELPER,
        ),
    ] {
        let served = served_card(&pin(card), entry, route, ISSUER).unwrap();
        let text = served.to_string();
        for banned in [
            "agent.example.com/a2a",
            "agent.example.com/rpc",
            "agent.example.com/grpc",
            "other.example.com",
            "x-agent-key",
            "signatures",
            "extensions",
            "pushNotifications",
            "stateTransitionHistory",
            "extendedAgentCard",
            "supportsAuthenticatedExtendedCard",
            "additionalInterfaces",
            "apiKey",
        ] {
            // The description is plain text the agent wrote and is copied;
            // the golden v1.0 one names the agent's docs on purpose.
            let found = text.matches(banned).count();
            let in_description = served["description"]
                .as_str()
                .map_or(0, |d| d.matches(banned).count());
            assert_eq!(found, in_description, "{banned} in {text}");
        }
        let mut all = Vec::new();
        strings(&served, String::new(), &mut all);
        // Only Sekisho's own URLs appear outside the copied text fields.
        for (path, value) in all {
            let copied = [
                "/name",
                "/description",
                "/version",
                "/provider",
                "/skills",
                "/documentationUrl",
                "/iconUrl",
            ]
            .iter()
            .any(|p| path.starts_with(p));
            if !copied && (value.starts_with("http://") || value.starts_with("https://")) {
                assert!(
                    value == route || value == ISSUER || value.contains(ISSUER),
                    "{path}: {value}"
                );
            }
        }
    }
}

#[test]
fn a_card_without_streaming_says_so_and_nothing_else_survives_in_capabilities() {
    let mut card = golden("card_v10.json");
    card["capabilities"] = json!({"pushNotifications": true});
    let served = served_card(
        &pin(card),
        "https://agent.example.com/a2a",
        ROUTE_DEV_WEATHER,
        ISSUER,
    )
    .unwrap();
    assert_eq!(served["capabilities"], json!({"streaming": false}));
}

#[test]
fn only_the_named_fields_are_copied() {
    let mut card = golden("card_v10.json");
    card["somethingNew"] = json!({"url": "https://agent.example.com/secret"});
    card["metadata"] = json!("x");
    let served = served_card(
        &pin(card),
        "https://agent.example.com/a2a",
        ROUTE_DEV_WEATHER,
        ISSUER,
    )
    .unwrap();
    assert!(served.get("somethingNew").is_none());
    assert!(served.get("metadata").is_none());
}

#[test]
fn a_skills_own_security_is_dropped_in_both_spellings() {
    let mut card = golden("card_v10.json");
    card["skills"][0]["security"] = json!([{"agent": []}]);
    let served = served_card(
        &pin(card),
        "https://agent.example.com/a2a",
        ROUTE_DEV_WEATHER,
        ISSUER,
    )
    .unwrap();
    let skill = served["skills"][0].as_object().unwrap();
    assert!(!skill.contains_key("security"));
    assert!(!skill.contains_key("securityRequirements"));
    assert_eq!(skill["id"], "forecast");
}

// ---- the interface ----

#[test]
fn v10_comes_before_v03_and_the_card_decides_the_url() {
    let got = interface(
        &pin(golden("card_v10.json")),
        "https://agent.example.com/a2a",
    )
    .unwrap();
    assert_eq!(
        got,
        Interface {
            url: "https://agent.example.com/a2a".into(),
            version: A2aVersion::V10
        }
    );
    let got = interface(
        &pin(golden("card_v03.json")),
        "https://agent.example.com/anything",
    )
    .unwrap();
    assert_eq!(
        got,
        Interface {
            url: "https://agent.example.com/rpc".into(),
            version: A2aVersion::V03
        }
    );
}

#[test]
fn a_v03_interface_listed_in_a_v10_card_is_used_when_there_is_no_v10_one() {
    let card = json!({
        "name": "x",
        "supportedInterfaces": [
            {"url": "https://a.example.com/rpc", "protocolBinding": "JSONRPC", "protocolVersion": "0.3"},
            {"url": "https://a.example.com/grpc", "protocolBinding": "GRPC", "protocolVersion": "1.0"}
        ]
    });
    let got = interface(&pin(card), "https://a.example.com").unwrap();
    assert_eq!(got.version, A2aVersion::V03);
    assert_eq!(got.url, "https://a.example.com/rpc");
}

#[test]
fn an_interface_on_another_origin_is_refused_and_says_where() {
    let card = json!({
        "name": "x",
        "supportedInterfaces": [
            {"url": "https://evil.example.com/rpc", "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ]
    });
    let err = interface(&pin(card.clone()), "https://a.example.com/a2a").unwrap_err();
    assert_eq!(
        err,
        NoInterface::OtherOrigin {
            url: "https://evil.example.com/rpc".into()
        }
    );
    assert!(err.to_string().contains("same origin"));
    // A different port, scheme or host is another origin.
    for entry in [
        "https://evil.example.com:8443/a2a",
        "http://evil.example.com/a2a",
        "https://evil.example.org/a2a",
        "https://sub.evil.example.com/a2a",
    ] {
        assert!(
            matches!(
                interface(&pin(card.clone()), entry),
                Err(NoInterface::OtherOrigin { .. })
            ),
            "{entry}"
        );
    }
    assert!(interface(&pin(card), "https://evil.example.com/other/path").is_ok());
}

#[test]
fn another_origin_does_not_hide_one_on_the_agents_origin() {
    let card = json!({
        "name": "x",
        "supportedInterfaces": [
            {"url": "https://evil.example.com/rpc", "protocolBinding": "JSONRPC", "protocolVersion": "1.0"},
            {"url": "https://a.example.com/rpc", "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ]
    });
    let got = interface(&pin(card), "https://a.example.com").unwrap();
    assert_eq!(got.url, "https://a.example.com/rpc");
}

#[test]
fn only_rest_and_grpc_is_no_interface() {
    let card = json!({
        "name": "x",
        "supportedInterfaces": [
            {"url": "https://a.example.com/grpc", "protocolBinding": "GRPC", "protocolVersion": "1.0"},
            {"url": "https://a.example.com/rest", "protocolBinding": "HTTP+JSON", "protocolVersion": "1.0"}
        ]
    });
    let err = interface(&pin(card.clone()), "https://a.example.com").unwrap_err();
    assert_eq!(
        err,
        NoInterface::NoJsonRpc {
            bindings: vec!["GRPC".into(), "HTTP+JSON".into()]
        }
    );
    assert!(err.to_string().contains("GRPC, HTTP+JSON"));
    assert_eq!(
        served_card(
            &pin(card),
            "https://a.example.com",
            ROUTE_DEV_WEATHER,
            ISSUER
        )
        .unwrap_err(),
        err
    );
    // A v0.3 card whose preferred transport is not JSON-RPC.
    let card = json!({"name": "x", "url": "https://a.example.com/g", "preferredTransport": "GRPC"});
    assert!(matches!(
        interface(&pin(card), "https://a.example.com"),
        Err(NoInterface::NoJsonRpc { .. })
    ));
}

#[test]
fn an_unknown_version_is_no_interface() {
    let card = json!({
        "name": "x",
        "supportedInterfaces": [
            {"url": "https://a.example.com/rpc", "protocolBinding": "JSONRPC", "protocolVersion": "2.0"}
        ]
    });
    assert_eq!(
        interface(&pin(card), "https://a.example.com").unwrap_err(),
        NoInterface::NoVersion {
            versions: vec!["2.0".into()]
        }
    );
}

#[test]
fn a_v03_card_with_no_transport_or_version_speaks_jsonrpc_v03() {
    let card = json!({"name": "x", "url": "https://a.example.com/rpc"});
    let got = interface(&pin(card), "https://a.example.com").unwrap();
    assert_eq!(
        got,
        Interface {
            url: "https://a.example.com/rpc".into(),
            version: A2aVersion::V03
        }
    );
}

#[test]
fn an_interface_that_is_not_http_is_not_used() {
    let card = json!({
        "name": "x",
        "supportedInterfaces": [
            {"url": "ftp://a.example.com/rpc", "protocolBinding": "JSONRPC", "protocolVersion": "1.0"},
            {"url": "not a url", "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ]
    });
    assert!(interface(&pin(card), "ftp://a.example.com/rpc").is_err());
}

#[test]
fn the_reasons_read_as_sentences_for_an_entry_page() {
    for reason in [
        NoInterface::NoCard,
        NoInterface::OwnAddress,
        NoInterface::NoVersion { versions: vec![] },
        NoInterface::NoJsonRpc { bindings: vec![] },
    ] {
        let text = reason.to_string();
        assert!(text.len() > 20 && !text.ends_with('.'), "{text}");
    }
}
