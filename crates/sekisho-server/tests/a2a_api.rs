//! An A2A agent's entry in the admin API: whether Sekisho can call it and
//! why not, and the one credential an admin gives it (D267).

mod common;

use common::*;
use sekisho_catalog::card::check_card;
use sekisho_catalog::model::{A2aAgentSpec, CheckedEntry, EntrySpec};
use sekisho_catalog::names::{EntryKind, EntryName, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_store::{FoundEntry, NewSource, SyncFound, SyncOutcome, SyncRecord};
use serde_json::{Value, json};
use time::OffsetDateTime;

const VALUE: &str = "agent-secret-value-1234";
const PATH: &str = "/api/v1/catalog/a2a-agents/agents/weather/credential";

fn agent(name: &str, url: &str, card: Option<Value>) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: format!("The {name} agent."),
            url: url.into(),
            card_url: None,
            card: card.map(|c| check_card(c.to_string().as_bytes()).unwrap()),
            caller_identity: false,
        }),
        files: Vec::new(),
    }
}

fn v10(url: &str) -> Value {
    json!({
        "name": "Agent", "description": "An agent.", "version": "1.0.0",
        "supportedInterfaces": [
            {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ],
        "capabilities": {}, "skills": [],
    })
}

fn grpc_only(url: &str) -> Value {
    json!({
        "name": "Agent", "description": "An agent.", "version": "1.0.0",
        "supportedInterfaces": [
            {"url": url, "protocolBinding": "GRPC", "protocolVersion": "1.0"}
        ],
        "capabilities": {}, "skills": [],
    })
}

/// A source with a good agent, one without a card and one with only gRPC.
async fn world() -> TestApp {
    let t = app().await;
    let source = SourceName::parse("agents").unwrap();
    t.store
        .add_source(
            &t.sb,
            NewSource {
                name: source.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/agents.git", false).unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            t.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let url = "https://agent.example.com/a2a";
    let entries = vec![
        agent("weather", url, Some(v10(url))),
        agent("nocard", url, None),
        agent("grpc", url, Some(grpc_only(url))),
    ];
    let now = OffsetDateTime::now_utc();
    t.store
        .record_sync(
            &t.sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: entries.into_iter().map(FoundEntry::from_checked).collect(),
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: Value::Null,
                }),
            },
            now + time::Duration::hours(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    t
}

fn fields(reply: &Reply) -> Vec<String> {
    reply.body["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("no fields in {}", reply.text))
        .iter()
        .map(|f| f["field"].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn an_entrys_page_says_whether_sekisho_can_call_the_agent_and_why_not() {
    let t = world().await;
    let page = |name: &str| format!("/api/v1/catalog/a2a-agents/agents/{name}");
    let weather = t.admin("GET", &page("weather"), None).await;
    assert_eq!(weather.status, 200, "{}", weather.text);
    assert_eq!(
        weather.body["a2a"],
        json!({ "callable": true, "version": "1.0", "reason": null, "credential_header": null })
    );
    let nocard = t.admin("GET", &page("nocard"), None).await;
    assert_eq!(nocard.body["a2a"]["callable"], false);
    assert_eq!(nocard.body["a2a"]["version"], Value::Null);
    assert_eq!(
        nocard.body["a2a"]["reason"],
        "its card hasn't been fetched yet"
    );
    let grpc = t.admin("GET", &page("grpc"), None).await;
    assert_eq!(grpc.body["a2a"]["callable"], false);
    let reason = grpc.body["a2a"]["reason"].as_str().unwrap();
    assert!(reason.contains("GRPC"), "{reason}");
    // The list says the same.
    let list = t.admin("GET", "/api/v1/catalog/a2a-agents", None).await;
    assert_eq!(list.status, 200, "{}", list.text);
    assert_eq!(list.body.as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn an_admin_sets_and_removes_an_agents_credential_and_its_value_is_never_answered() {
    let t = world().await;
    let set = t
        .admin(
            "PUT",
            PATH,
            Some(json!({ "header": "x-agent-key", "value": VALUE })),
        )
        .await;
    assert_eq!(set.status, 200, "{}", set.text);
    assert_eq!(set.body, json!({ "header": "x-agent-key" }));
    assert!(!set.text.contains(VALUE));

    let page = t
        .admin("GET", "/api/v1/catalog/a2a-agents/agents/weather", None)
        .await;
    assert_eq!(page.body["a2a"]["credential_header"], "x-agent-key");
    assert!(!page.text.contains(VALUE), "{}", page.text);
    let list = t.admin("GET", "/api/v1/catalog/a2a-agents", None).await;
    assert!(!list.text.contains(VALUE));

    // Sealed at rest.
    let sealed: Vec<u8> = sqlx::query_scalar("select value_ciphertext from a2a_agent_credentials")
        .fetch_one(t.store.pool())
        .await
        .unwrap();
    assert!(!sealed.windows(VALUE.len()).any(|w| w == VALUE.as_bytes()));

    // One credential: a second PUT replaces it, header and all.
    let again = t
        .admin(
            "PUT",
            PATH,
            Some(json!({ "header": "authorization", "value": "Bearer t0k3n" })),
        )
        .await;
    assert_eq!(again.body, json!({ "header": "authorization" }));
    let count: i64 = sqlx::query_scalar("select count(*) from a2a_agent_credentials")
        .fetch_one(t.store.pool())
        .await
        .unwrap();
    assert_eq!(count, 1);

    assert_eq!(t.admin("DELETE", PATH, None).await.status, 204);
    assert_eq!(t.admin("DELETE", PATH, None).await.status, 404);
    let page = t
        .admin("GET", "/api/v1/catalog/a2a-agents/agents/weather", None)
        .await;
    assert_eq!(page.body["a2a"]["credential_header"], Value::Null);
}

#[tokio::test]
async fn only_admins_set_credentials_and_only_for_agents_that_exist() {
    let t = world().await;
    let (_, ops) = t.sign_in("ops@example.com", &["ops"]).await;
    let body = json!({ "header": "x-agent-key", "value": VALUE });
    assert_eq!(
        t.by(&ops, "PUT", PATH, Some(body.clone())).await.status,
        403
    );
    assert_eq!(t.by(&ops, "DELETE", PATH, None).await.status, 403);
    assert_eq!(
        t.call("PUT", PATH, None, Some(body.clone())).await.status,
        401
    );

    let missing = "/api/v1/catalog/a2a-agents/agents/nobody/credential";
    assert_eq!(
        t.admin("PUT", missing, Some(body.clone())).await.status,
        404
    );
    assert_eq!(t.admin("DELETE", missing, None).await.status, 404);
    // Other kinds have no credential here.
    let other = "/api/v1/catalog/mcp-servers/agents/weather/credential";
    assert_eq!(t.admin("PUT", other, Some(body)).await.status, 404);
    let count: i64 = sqlx::query_scalar("select count(*) from a2a_agent_credentials")
        .fetch_one(t.store.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn a_credential_that_could_do_harm_is_refused_per_field() {
    let t = world().await;
    let put = |header: &str, value: &str| {
        t.admin(
            "PUT",
            PATH,
            Some(json!({ "header": header, "value": value })),
        )
    };
    // Sekisho's own headers and the ones that frame the request.
    for header in [
        "x-sekisho-person",
        "Host",
        "content-length",
        "cookie",
        "bad header",
        "",
    ] {
        let reply = put(header, VALUE).await;
        assert_eq!(reply.status, 422, "{header}: {}", reply.text);
        assert_eq!(fields(&reply), ["header"], "{header}");
    }
    // A value that would split the header, or is empty.
    for value in ["", "two\r\nlines", "tab\there", "naïve"] {
        let reply = put("x-agent-key", value).await;
        assert_eq!(reply.status, 422, "{value:?}: {}", reply.text);
        assert_eq!(fields(&reply), ["value"], "{value:?}");
    }
    let both = put("x-sekisho-key", "").await;
    let mut got = fields(&both);
    got.sort();
    assert_eq!(got, ["header", "value"]);
    let unknown = t
        .admin(
            "PUT",
            PATH,
            Some(json!({ "header": "x", "value": "y", "extra": 1 })),
        )
        .await;
    assert!(
        unknown.status == 400 || unknown.status == 422,
        "{}",
        unknown.text
    );
    let count: i64 = sqlx::query_scalar("select count(*) from a2a_agent_credentials")
        .fetch_one(t.store.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}
