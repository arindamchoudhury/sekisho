//! Finding how a server signs people in, and every refusal on the way.

mod common;

use common::Site;
use sekisho_mcp::discovery::{Challenge, Discovered, discover, parse_challenge};
use sekisho_outbound::Outbound;
use serde_json::json;
use url::Url;

async fn find(site: &Site, server: &str) -> Result<Discovered, String> {
    let url = Url::parse(&site.url(server)).unwrap();
    discover(&Outbound::new(true), &url, true, None).await
}

#[test]
fn a_challenge_names_its_metadata_and_scopes() {
    assert_eq!(
        parse_challenge(
            "Bearer error=\"insufficient_scope\", scope=\"a b\", \
             resource_metadata=\"https://x/y\""
        ),
        Some(Challenge {
            resource_metadata: Some("https://x/y".into()),
            scopes: Some(vec!["a".into(), "b".into()]),
            error: Some("insufficient_scope".into()),
        })
    );
    assert_eq!(parse_challenge("Basic realm=\"x\""), None);
    assert_eq!(parse_challenge("Bearer"), Some(Challenge::default()));
}

/// A challenge that can't be read cleanly says nothing: no scopes, no
/// pointer, no error. What it said is never half-believed.
#[test]
fn a_challenge_that_cannot_be_trusted_says_nothing() {
    let nothing = Some(Challenge::default());
    // A parameter given twice, even with the same value.
    assert_eq!(
        parse_challenge("Bearer scope=\"read\", scope=\"admin\", error=\"insufficient_scope\""),
        Some(Challenge {
            error: Some("insufficient_scope".into()),
            ..Challenge::default()
        })
    );
    assert_eq!(
        parse_challenge(
            "Bearer resource_metadata=\"https://a/x\", resource_metadata=\"https://a/x\""
        ),
        nothing
    );
    assert_eq!(
        parse_challenge("Bearer error=\"insufficient_scope\", error=\"invalid_token\""),
        nothing
    );
    // A quote that never ends.
    assert_eq!(parse_challenge("Bearer scope=\"read write"), nothing);
    // Longer than 8 KiB.
    let long = format!("Bearer scope=\"{}\"", "read ".repeat(2000));
    assert!(long.len() > 8 * 1024);
    assert_eq!(parse_challenge(&long), nothing);
    // Just under it is read.
    let fits = format!("Bearer scope=\"{}\"", "r".repeat(8 * 1024 - 20));
    assert!(parse_challenge(&fits).unwrap().scopes.is_some());
    // Scopes that aren't scope tokens are not believed; the rest is.
    for bad in ["read w\u{e9}", "a\\b", "a\u{7}b", "a\u{20ac}"] {
        assert_eq!(
            parse_challenge(&format!(
                "Bearer error=\"insufficient_scope\", scope=\"{bad}\""
            )),
            Some(Challenge {
                error: Some("insufficient_scope".into()),
                ..Challenge::default()
            }),
            "{bad}"
        );
    }
    // Whatever else comes, it neither panics nor believes anything.
    for odd in [
        "Bearer =",
        "Bearer ,,,=,,",
        "Bearer =\"\"",
        "Bearer scope=",
        "Bearer scope=\"\"",
        "Bearer \"",
        "Bearer \u{0}=\u{0}",
        "Bearer scope=\"é\u{1F600}\", \u{1F600}=\"x\"",
        "Bearer scope = \"a\"",
        "bearer SCOPE=a",
        "",
        " ",
    ] {
        let _ = parse_challenge(odd);
    }
    assert_eq!(
        parse_challenge("bearer SCOPE=a"),
        Some(Challenge {
            scopes: Some(vec!["a".into()]),
            ..Challenge::default()
        })
    );
    assert_eq!(
        parse_challenge("Bearer scope=\"\""),
        Some(Challenge {
            scopes: Some(Vec::new()),
            ..Challenge::default()
        })
    );
}

#[tokio::test]
async fn each_way_of_finding_the_metadata() {
    // The path-inserted well-known URL, then RFC 8414.
    let site = Site::start().await;
    site.standard("/mcp/a");
    let found = find(&site, "/mcp/a").await.unwrap();
    assert_eq!(found.issuer, site.url("/as"));
    assert_eq!(found.resource, site.url("/mcp/a"));
    assert_eq!(found.token_endpoint, site.url("/as/token"));

    // The root well-known URL, a parent resource, and OpenID discovery.
    let site = Site::start().await;
    site.put(
        "/.well-known/oauth-protected-resource",
        site.resource("/mcp"),
    );
    site.put("/as/.well-known/openid-configuration", site.metadata("/as"));
    let found = find(&site, "/mcp/a").await.unwrap();
    assert_eq!(found.resource, site.url("/mcp"));

    // The challenge's own pointer, wherever it points.
    let site = Site::start().await;
    site.put("/elsewhere", site.resource("/mcp/a"));
    site.put("/.well-known/openid-configuration/as", site.metadata("/as"));
    let challenge = Challenge {
        resource_metadata: Some(site.url("/elsewhere")),
        ..Challenge::default()
    };
    let url = Url::parse(&site.url("/mcp/a")).unwrap();
    discover(&Outbound::new(true), &url, true, Some(&challenge))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_resource_that_is_not_this_server_is_refused() {
    let site = Site::start().await;
    site.standard("/mcp/a");
    for bad in [
        "https://other.example.com/mcp/a".to_owned(),
        site.url("/mcp/b"),
        site.url("/mcp/a/deeper"),
        site.url("/mcp/ab"),
        site.url("/mcp/a?x=1"),
        site.url("/mcp/%61"),
        site.url("/mcp/a;x"),
        site.url("/mcp\\a"),
        site.url("/mcp/b/../a"),
        site.url("/mcp/./a"),
    ] {
        let mut resource = site.resource("/mcp/a");
        resource["resource"] = json!(bad);
        site.put("/.well-known/oauth-protected-resource/mcp/a", resource);
        let refused = find(&site, "/mcp/a").await.unwrap_err();
        assert!(refused.contains("resource"), "{bad}: {refused}");
    }
}

#[tokio::test]
async fn the_authorization_servers_metadata_is_checked() {
    let site = Site::start().await;
    site.standard("/mcp/a");
    let at = "/.well-known/oauth-authorization-server/as";
    let changes = [
        ("issuer", json!(format!("{}/", site.url("/as"))), "issuer"),
        ("code_challenge_methods_supported", json!(["plain"]), "S256"),
        ("token_endpoint", json!("ftp://x/token"), "token_endpoint"),
        (
            "authorization_endpoint",
            json!(null),
            "authorization_endpoint",
        ),
    ];
    for (field, value, why) in changes {
        let mut metadata = site.metadata("/as");
        metadata[field] = value;
        site.put(at, metadata);
        let refused = find(&site, "/mcp/a").await.unwrap_err();
        assert!(refused.contains(why), "{field}: {refused}");
    }
}

#[tokio::test]
async fn plain_http_redirects_private_addresses_and_huge_answers_are_refused() {
    let site = Site::start().await;
    site.standard("/mcp/a");
    let url = Url::parse(&site.url("/mcp/a")).unwrap();
    let refused = discover(&Outbound::new(false), &url, true, None)
        .await
        .unwrap_err();
    assert!(refused.contains("https"), "{refused}");
    let refused = discover(&Outbound::new(true), &url, false, None)
        .await
        .unwrap_err();
    assert!(refused.contains("allow_private_network"), "{refused}");
    assert_eq!(site.hits("/.well-known/oauth-protected-resource/mcp/a"), 0);

    let site = Site::start().await;
    site.standard("/mcp/a");
    site.redirect("/.well-known/oauth-protected-resource/mcp/a", "/moved");
    site.put("/moved", site.resource("/mcp/a"));
    find(&site, "/mcp/a").await.unwrap_err();
    assert_eq!(site.hits("/moved"), 0);

    let site = Site::start().await;
    site.standard("/mcp/a");
    let mut huge = site.resource("/mcp/a");
    huge["padding"] = json!("x".repeat(1 << 20));
    site.put("/.well-known/oauth-protected-resource/mcp/a", huge);
    let refused = find(&site, "/mcp/a").await.unwrap_err();
    assert!(refused.contains("larger"), "{refused}");
}
