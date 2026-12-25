//! Probing a server's tools (D339): every page, all or nothing, the
//! annotations as hints and a definition's digest.

mod common;
#[path = "common/world.rs"]
mod world;

use http::HeaderMap;
use sekisho_catalog::model::{McpServerSpec, SignIn};
use sekisho_core::tool_defs::ToolDef;
use sekisho_mcp::probe::{self, ToolsError};
use sekisho_store::EntryKey;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use world::{World, world};

fn plain(_: &mut McpServerSpec) {}

fn open(spec: &mut McpServerSpec) {
    spec.sign_in = SignIn::None;
}

async fn probe(w: &World, path: &str) -> Result<Vec<ToolDef>, ToolsError> {
    let url = Url::parse(&format!("{}{path}", w.mock)).unwrap();
    probe::list_tools(&w.state, &url, true, HeaderMap::new()).await
}

fn by_name(tools: &[ToolDef], name: &str) -> ToolDef {
    tools.iter().find(|t| t.name == name).unwrap().clone()
}

#[tokio::test]
async fn two_pages_are_both_stored() {
    let w = world(vec![], true).await;
    let tools = probe(&w, "/mcp/pages/many-7-3").await.unwrap();
    assert_eq!(tools.len(), 7);
    assert_eq!(tools[0].name, "g0");
    assert_eq!(tools[6].name, "g6");
    assert!(tools.iter().all(|t| t.read_only));
}

#[tokio::test]
async fn the_twenty_first_page_fails_the_probe_and_keeps_nothing() {
    let w = world(vec![], true).await;
    // 20 pages are fine; a 21st is not.
    assert_eq!(probe(&w, "/mcp/p20/many-40-2").await.unwrap().len(), 40);
    assert_eq!(
        probe(&w, "/mcp/p21/many-42-2").await,
        Err(ToolsError::TooManyPages)
    );
}

#[tokio::test]
async fn the_2001st_tool_fails_the_probe() {
    let w = world(vec![], true).await;
    assert_eq!(
        probe(&w, "/mcp/full/many-2000-500").await.unwrap().len(),
        2000
    );
    assert_eq!(
        probe(&w, "/mcp/over/many-2001-500").await,
        Err(ToolsError::TooManyTools)
    );
}

#[tokio::test]
async fn a_page_over_1_mib_fails_the_probe() {
    let w = world(vec![], true).await;
    let error = probe(&w, "/mcp/big/big-page").await.unwrap_err();
    assert_eq!(error, ToolsError::Unreachable, "{error}");
}

#[tokio::test]
async fn a_server_that_lists_a_name_twice_fails_the_probe() {
    let w = world(vec![], true).await;
    let error = probe(&w, "/mcp/dup/duplicate").await.unwrap_err();
    assert!(
        matches!(&error, ToolsError::Unreadable(why) if why.contains("\"twice\" is listed twice")),
        "{error:?}"
    );
}

#[tokio::test]
async fn annotations_are_hints_that_set_a_default_only_when_they_say_read_only() {
    let w = world(vec![], true).await;
    let tools = probe(&w, "/mcp/hints/annotated").await.unwrap();
    // readOnlyHint alone.
    assert!(by_name(&tools, "echo").read_only);
    assert!(by_name(&tools, "whoami").read_only);
    // No annotations at all.
    assert!(!by_name(&tools, "count").read_only);
    // readOnlyHint true with destructiveHint true.
    assert!(!by_name(&tools, "wipe").read_only);
    // readOnlyHint false.
    assert!(!by_name(&tools, "save").read_only);
    // A server of the old kind, with no annotations anywhere, has none.
    let plain = probe(&w, "/mcp/plain").await.unwrap();
    assert_eq!(plain.len(), 6);
    assert!(plain.iter().all(|t| !t.read_only));
}

#[tokio::test]
async fn the_digest_follows_the_definition() {
    let w = world(vec![], true).await;
    let before = by_name(&probe(&w, "/mcp/moods/annotated").await.unwrap(), "echo");
    let again = by_name(&probe(&w, "/mcp/moods/annotated").await.unwrap(), "echo");
    assert_eq!(before.digest, again.digest);
    // The server changes the description.
    let changed = w
        .http
        .post(format!("{}/mcp-tools/moods", w.mock))
        .json(&json!({ "tool": "echo", "description": "Echoes, and more" }))
        .send()
        .await
        .unwrap();
    assert_eq!(changed.status(), 204);
    let after = by_name(&probe(&w, "/mcp/moods/annotated").await.unwrap(), "echo");
    assert_ne!(before.digest, after.digest);
    assert!(after.read_only);
    // Then its annotations: the same tool is no longer read-only.
    w.http
        .post(format!("{}/mcp-tools/moods", w.mock))
        .json(&json!({ "tool": "echo", "annotations": { "readOnlyHint": false } }))
        .send()
        .await
        .unwrap();
    let flipped = by_name(&probe(&w, "/mcp/moods/annotated").await.unwrap(), "echo");
    assert_ne!(after.digest, flipped.digest);
    assert!(!flipped.read_only);
}

#[tokio::test]
async fn a_server_that_wants_a_sign_in_has_no_tools_for_agents() {
    let w = world(vec![], true).await;
    assert_eq!(
        probe(&w, "/mcp/closed/auth-oauth").await,
        Err(ToolsError::SignIn)
    );
    assert_eq!(
        probe(&w, "/mcp/broken/broken").await,
        Err(ToolsError::Unreachable)
    );
}

#[tokio::test]
async fn a_probe_pass_stores_what_a_server_lists_and_a_failed_one_changes_nothing() {
    let w = world(
        vec![
            ("hints", "/mcp/hints/annotated".to_owned(), &open),
            ("huge", "/mcp/huge/big-page".to_owned(), &open),
            ("twice", "/mcp/twice/duplicate".to_owned(), &open),
            ("needs", "/mcp/needs/auth-oauth".to_owned(), &plain),
        ],
        true,
    )
    .await;
    let source = sekisho_catalog::names::SourceName::parse("tools").unwrap();
    let key = |name: &str| EntryKey {
        kind: sekisho_catalog::names::EntryKind::McpServer,
        source: source.clone(),
        name: sekisho_catalog::names::EntryName::parse(name).unwrap(),
    };
    let id = |entry: EntryKey| {
        let store = w.store.clone();
        async move {
            sqlx::query_scalar::<_, Uuid>(
                "select e.id from catalog_entries e join catalog_sources s on s.id = e.source_id \
                 where e.kind = 'mcp_server' and s.name = $1 and e.name = $2",
            )
            .bind(entry.source.as_str())
            .bind(entry.name.as_str())
            .fetch_one(store.pool())
            .await
            .unwrap()
        }
    };
    // Only the servers that need no sign-in are asked.
    probe::probe_tools_due(&w.state, time::Duration::minutes(10))
        .await
        .unwrap();
    let hints = w.store.probed_tools(id(key("hints")).await).await.unwrap();
    assert_eq!(hints.len(), 5);
    assert_eq!(hints.iter().filter(|t| t.read_only).count(), 2);
    // A server that lists a name twice stored nothing either, and the pass
    // went on to the others: each failure is counted for the back-off.
    assert!(
        w.store
            .probed_tools(id(key("twice")).await)
            .await
            .unwrap()
            .is_empty()
    );
    let failures = async |name: &str| -> i32 {
        sqlx::query_scalar("select failures from mcp_tool_probes where entry_id = $1")
            .bind(id(key(name)).await)
            .fetch_one(w.store.pool())
            .await
            .unwrap()
    };
    assert_eq!(failures("hints").await, 0);
    assert_eq!(failures("huge").await, 1);
    assert_eq!(failures("twice").await, 1);
    // The server with a page over the cap stored nothing, and the one that
    // needs a sign-in was not asked.
    assert!(
        w.store
            .probed_tools(id(key("huge")).await)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        w.store
            .probed_tools(id(key("needs")).await)
            .await
            .unwrap()
            .is_empty()
    );
    let asked: Vec<serde_json::Value> = w
        .http
        .get(format!("{}/mcp-requests/needs", w.mock))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(asked.is_empty(), "{asked:?}");
}

#[tokio::test]
async fn a_failed_probe_is_an_audit_event_without_the_servers_words() {
    let mut w = world(
        vec![
            ("hints", "/mcp/hints/annotated".to_owned(), &open),
            ("twice", "/mcp/twice/duplicate".to_owned(), &open),
            ("closed", "/mcp/closed/auth-oauth".to_owned(), &open),
        ],
        true,
    )
    .await;
    let audit = sekisho_store::audit::AuditWriter::start((*w.store).clone(), 100).0;
    w.state = w.state.clone().with_audit(audit.clone());
    probe::probe_tools_due(&w.state, time::Duration::minutes(10))
        .await
        .unwrap();
    audit.flush().await;
    let mut rows = sekisho_testkit::audit::rows_but_changes(w.store.pool()).await;
    rows.retain(|row| row.event == "tool_probe.failed");
    let mut seen: Vec<_> = rows
        .iter()
        .map(|row| {
            let whole: serde_json::Value = serde_json::from_str(&row.text).unwrap();
            assert_eq!(row.outcome, "failure");
            assert_eq!(row.actor_kind, "system");
            assert_eq!(whole["target_kind"], "mcp_server");
            assert!(whole["target_id"].is_string(), "{whole}");
            let details: serde_json::Value = serde_json::from_str(&row.details).unwrap();
            (whole["target_name"].clone(), details["why"].clone())
        })
        .collect();
    seen.sort_by_key(|(name, _)| name.to_string());
    assert_eq!(
        seen,
        [
            (json!("closed"), json!("sign_in")),
            (json!("twice"), json!("unreadable")),
        ]
    );
}
