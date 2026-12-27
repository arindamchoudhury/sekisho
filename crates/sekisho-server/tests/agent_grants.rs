//! Tool grants through the API (D339, D340, D346): a Manager of an agent asks
//! for a tool, the owner of the server's entry (or an admin) decides, and
//! nobody learns of an agent, entry or grant they hold no standing on.

mod common;

use common::*;
use sekisho_catalog::model::{
    CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, ServerInstructions, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_store::{EntryKey, FoundEntry, NewSource, SyncFound, SyncOutcome, SyncRecord, ToolDef};
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

const ALPHA: &str = "mcp-servers/tools/alpha";
const URL: &str = "https://mcp.example.com/alpha";

struct World {
    app: TestApp,
    alpha: Uuid,
    /// Owns `alpha`.
    owen: (Uuid, String),
    /// Manages `bot`.
    ada: (Uuid, String),
    /// Runs `bot` and no more.
    rob: (Uuid, String),
    /// Holds nothing.
    eve: (Uuid, String),
}

fn tool(name: &str, read_only: bool, version: u32) -> ToolDef {
    ToolDef::from_json(&json!({
        "name": name,
        "description": format!("{name} v{version}"),
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": read_only},
    }))
    .unwrap()
}

async fn world() -> World {
    let app = app().await;
    let source = SourceName::parse("tools").unwrap();
    app.store
        .add_source(
            &app.sb,
            NewSource {
                name: source.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/tools.git", false).unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            app.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let entry = FoundEntry::from_checked(CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse("alpha").unwrap(),
        path: "alpha.yaml".into(),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: String::new(),
            runtime: McpRuntime::Remote { url: URL.into() },
            config: Vec::new(),
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in: SignIn::None,
            instructions: ServerInstructions::Drop,
        }),
        files: Vec::new(),
    });
    let now = OffsetDateTime::now_utc();
    app.store
        .record_sync(
            &app.sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: vec![entry],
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
    let key = EntryKey {
        kind: EntryKind::McpServer,
        source,
        name: EntryName::parse("alpha").unwrap(),
    };
    let alpha: Uuid = sqlx::query_scalar(
        "select e.id from catalog_entries e join catalog_sources s on s.id = e.source_id \
         where s.name = 'tools' and e.name = 'alpha'",
    )
    .fetch_one(app.store.pool())
    .await
    .unwrap();
    let owen = app.sign_in("owen@example.com", &["eng"]).await;
    let ada = app.sign_in("ada@example.com", &["eng"]).await;
    let rob = app.sign_in("rob@example.com", &["eng"]).await;
    let eve = app.sign_in("eve@example.com", &["sales"]).await;
    app.store
        .set_entry_owner(&key, owen.0, &AuditContext::system())
        .await
        .unwrap();
    let made = app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "bot", "description": "" })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    for (level, who) in [("manage", ada.0), ("run", rob.0)] {
        let r = app
            .admin(
                "PUT",
                &format!("/api/v1/agents/bot/access/{level}"),
                Some(json!({ "user": who })),
            )
            .await;
        assert_eq!(r.status, 204, "{}", r.text);
    }
    let w = World {
        app,
        alpha,
        owen,
        ada,
        rob,
        eve,
    };
    w.probe(&[
        tool("echo", true, 1),
        tool("wipe", false, 1),
        tool("save", false, 1),
    ])
    .await;
    w
}

impl World {
    async fn probe(&self, tools: &[ToolDef]) {
        self.app
            .store
            .record_probe(
                self.alpha,
                URL,
                tools,
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }

    async fn ask(&self, token: &str, tools: &[&str]) -> Reply {
        self.app
            .by(
                token,
                "POST",
                "/api/v1/agents/bot/grants",
                Some(json!({ "entry": ALPHA, "tools": tools })),
            )
            .await
    }

    async fn decide(&self, token: &str, tool: &str, action: &str) -> Reply {
        self.app
            .by(
                token,
                "POST",
                &format!("/api/v1/grants/bot/{ALPHA}/{tool}/{action}"),
                None,
            )
            .await
    }

    async fn revoke(&self, token: &str, tool: &str) -> Reply {
        self.app
            .by(
                token,
                "DELETE",
                &format!("/api/v1/agents/bot/grants/{ALPHA}/{tool}"),
                None,
            )
            .await
    }

    async fn pending(&self, token: &str) -> Vec<String> {
        let r = self
            .app
            .by(token, "GET", "/api/v1/grants/pending", None)
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
        r.body
            .as_array()
            .unwrap()
            .iter()
            .map(|g| {
                format!(
                    "{}:{}",
                    g["agent"].as_str().unwrap(),
                    g["tool"].as_str().unwrap()
                )
            })
            .collect()
    }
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
async fn a_manager_asks_and_the_answer_names_the_tool_and_who_asked() {
    let w = world().await;
    let r = w.ask(&w.ada.1, &["wipe"]).await;
    assert_eq!(r.status, 200, "{}", r.text);
    let g = &r.body[0];
    assert_eq!(g["agent"], "bot");
    assert_eq!(g["entry"], ALPHA);
    assert_eq!(g["tool"], "wipe");
    assert_eq!(g["state"], "requested");
    assert_eq!(g["requested_by_email"], "ada@example.com");
    assert_eq!(g["description"], "wipe v1");
    assert_eq!(g["stale"], false);
    // Asking again changes nothing.
    let again = w.ask(&w.ada.1, &["wipe"]).await;
    assert_eq!(again.status, 200, "{}", again.text);
    let list = w
        .app
        .by(&w.ada.1, "GET", "/api/v1/agents/bot/grants", None)
        .await;
    assert_eq!(list.status, 200, "{}", list.text);
    assert_eq!(list.body.as_array().unwrap().len(), 1, "{}", list.text);
}

#[tokio::test]
async fn only_a_manager_asks_or_lists_and_a_stranger_gets_not_found() {
    let w = world().await;
    // Run is not enough: the agent is there for them, so they are told so.
    let r = w.ask(&w.rob.1, &["wipe"]).await;
    assert_eq!((r.status, &r.body["error"]), (403, &json!("forbidden")));
    let r = w
        .app
        .by(&w.rob.1, "GET", "/api/v1/agents/bot/grants", None)
        .await;
    assert_eq!(r.status, 403, "{}", r.text);
    // No level: the answer for an agent that isn't there, the same.
    let ghost = w
        .app
        .by(
            &w.eve.1,
            "POST",
            "/api/v1/agents/ghost/grants",
            Some(json!({ "entry": ALPHA, "tools": ["wipe"] })),
        )
        .await;
    let stranger = w.ask(&w.eve.1, &["wipe"]).await;
    assert_eq!(stranger.status, 404);
    assert_eq!((ghost.status, &ghost.body), (404, &stranger.body));
    assert_eq!(
        w.app
            .call("GET", "/api/v1/grants/pending", None, None)
            .await
            .status,
        401
    );
    assert!(w.pending(&w.owen.1).await.is_empty());
}

#[tokio::test]
async fn requests_that_name_nothing_real_are_422_and_change_nothing() {
    let w = world().await;
    for (body, field) in [
        (json!({ "entry": ALPHA, "tools": [] }), "tools"),
        // Already in the read-only default.
        (json!({ "entry": ALPHA, "tools": ["echo"] }), "tools"),
        // Never seen.
        (json!({ "entry": ALPHA, "tools": ["nope"] }), "tools"),
        // `*` is for an A2A agent.
        (json!({ "entry": ALPHA, "tools": ["*"] }), "tools"),
        (
            json!({ "entry": "mcp-servers/tools/ghost", "tools": ["wipe"] }),
            "entry",
        ),
        (
            json!({ "entry": "mcp-servers/tools", "tools": ["wipe"] }),
            "entry",
        ),
        (
            json!({ "entry": "skills/tools/alpha", "tools": ["wipe"] }),
            "entry",
        ),
    ] {
        let r = w
            .app
            .by(
                &w.ada.1,
                "POST",
                "/api/v1/agents/bot/grants",
                Some(body.clone()),
            )
            .await;
        assert_eq!(r.status, 422, "{body}: {}", r.text);
        assert_eq!(fields(&r), [field], "{body}: {}", r.text);
    }
    let r = w
        .app
        .by(
            &w.ada.1,
            "POST",
            "/api/v1/agents/bot/grants",
            Some(json!({ "entry": ALPHA, "tools": ["wipe"], "approved": true })),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text);
    let list = w
        .app
        .by(&w.ada.1, "GET", "/api/v1/agents/bot/grants", None)
        .await;
    assert_eq!(list.body, json!([]));
}

#[tokio::test]
async fn pending_requests_show_only_to_the_entrys_owner_and_to_admins() {
    let w = world().await;
    w.ask(&w.ada.1, &["wipe", "save"]).await;
    assert_eq!(w.pending(&w.owen.1).await, ["bot:save", "bot:wipe"]);
    assert_eq!(w.pending(&w.app.token).await, ["bot:save", "bot:wipe"]);
    // The one who asked, and everybody else, see none of it.
    assert!(w.pending(&w.ada.1).await.is_empty());
    assert!(w.pending(&w.rob.1).await.is_empty());
    assert!(w.pending(&w.eve.1).await.is_empty());
    // An auditor is an ordinary person here.
    let (_, auditors) = w.app.sign_in("lee@example.com", &[AUDITOR_GROUP]).await;
    assert!(w.pending(&auditors).await.is_empty());
    let r = w
        .app
        .by(&w.owen.1, "GET", "/api/v1/grants/pending", None)
        .await;
    assert_eq!(r.body[0]["requested_by_email"], "ada@example.com");
    assert_eq!(r.body[0]["description"], "save v1");
}

#[tokio::test]
async fn only_the_entrys_owner_or_an_admin_decides_and_others_get_not_found() {
    let w = world().await;
    w.ask(&w.ada.1, &["wipe"]).await;
    let missing = w.decide(&w.eve.1, "nope", "approve").await;
    assert_eq!(missing.status, 404);
    // The one who asked, the agent's manager, a bystander: each gets the
    // answer for a grant that isn't there.
    for token in [&w.ada.1, &w.rob.1, &w.eve.1] {
        for action in ["approve", "refuse"] {
            let r = w.decide(token, "wipe", action).await;
            assert_eq!((r.status, &r.body), (404, &missing.body), "{action}");
        }
    }
    let still = w
        .app
        .by(&w.ada.1, "GET", "/api/v1/agents/bot/grants", None)
        .await;
    assert_eq!(still.body[0]["state"], "requested", "{}", still.text);

    let r = w.decide(&w.owen.1, "wipe", "approve").await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["state"], "approved");
    assert_eq!(r.body["approved_by_email"], "owen@example.com");
    assert!(w.pending(&w.owen.1).await.is_empty());
    // Nothing else is an action.
    assert_eq!(w.decide(&w.owen.1, "wipe", "grant").await.status, 404);
}

#[tokio::test]
async fn nobody_but_an_admin_approves_their_own_request() {
    let w = world().await;
    // The owner is a Manager of the agent too, and asks.
    let r = w
        .app
        .admin(
            "PUT",
            "/api/v1/agents/bot/access/manage",
            Some(json!({ "user": w.owen.0 })),
        )
        .await;
    assert_eq!(r.status, 204, "{}", r.text);
    let asked = w.ask(&w.owen.1, &["wipe"]).await;
    assert_eq!(asked.status, 200, "{}", asked.text);
    let own = w.decide(&w.owen.1, "wipe", "approve").await;
    assert_eq!(own.status, 403, "{}", own.text);
    // An admin asks and approves: they are the control.
    let asked = w.ask(&w.app.token, &["save"]).await;
    assert_eq!(asked.status, 200, "{}", asked.text);
    let r = w.decide(&w.app.token, "save", "approve").await;
    assert_eq!(r.status, 200, "{}", r.text);
}

#[tokio::test]
async fn a_refused_request_can_be_asked_again_and_a_revoke_takes_any_grant() {
    let w = world().await;
    w.ask(&w.ada.1, &["wipe", "save"]).await;
    let r = w.decide(&w.owen.1, "wipe", "refuse").await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["state"], "refused");
    let again = w.ask(&w.ada.1, &["wipe"]).await;
    assert_eq!(again.body[0]["state"], "requested", "{}", again.text);
    w.decide(&w.owen.1, "wipe", "approve").await;
    // Someone with no standing can't take it, and can't tell it is there.
    let ghost = w.revoke(&w.eve.1, "nope").await;
    let real = w.revoke(&w.eve.1, "wipe").await;
    assert_eq!((real.status, &real.body), (404, &ghost.body));
    let run_only = w.revoke(&w.rob.1, "wipe").await;
    assert_eq!(run_only.status, 404, "{}", run_only.text);
    // The agent's manager takes one, the entry's owner another.
    assert_eq!(w.revoke(&w.ada.1, "wipe").await.status, 204);
    assert_eq!(w.revoke(&w.owen.1, "save").await.status, 204);
    assert_eq!(w.revoke(&w.ada.1, "wipe").await.status, 404);
    let list = w
        .app
        .by(&w.ada.1, "GET", "/api/v1/agents/bot/grants", None)
        .await;
    assert_eq!(list.body, json!([]));
}

#[tokio::test]
async fn a_changed_definition_shows_as_stale_until_approved_again() {
    let w = world().await;
    w.ask(&w.ada.1, &["wipe"]).await;
    w.decide(&w.owen.1, "wipe", "approve").await;
    let stale_of = |list: &Reply| list.body[0]["stale"].clone();
    let list = w
        .app
        .by(&w.ada.1, "GET", "/api/v1/agents/bot/grants", None)
        .await;
    assert_eq!(stale_of(&list), json!(false), "{}", list.text);
    w.probe(&[
        tool("echo", true, 1),
        tool("wipe", false, 2),
        tool("save", false, 1),
    ])
    .await;
    let list = w
        .app
        .by(&w.ada.1, "GET", "/api/v1/agents/bot/grants", None)
        .await;
    assert_eq!(stale_of(&list), json!(true), "{}", list.text);
    assert_eq!(list.body[0]["description"], "wipe v2");
    let renewed = w.decide(&w.owen.1, "wipe", "approve").await;
    assert_eq!(renewed.status, 200, "{}", renewed.text);
    assert_eq!(renewed.body["stale"], false);
}

#[tokio::test]
async fn requests_and_decisions_are_recorded_without_secrets() {
    let w = world().await;
    w.ask(&w.ada.1, &["wipe", "save"]).await;
    w.decide(&w.owen.1, "wipe", "approve").await;
    w.decide(&w.owen.1, "save", "refuse").await;
    w.revoke(&w.ada.1, "wipe").await;
    // Refused and unauthorised answers are not events.
    w.decide(&w.eve.1, "save", "approve").await;
    for (action, count) in [
        ("tool_grant.requested", 2),
        ("tool_grant.approved", 1),
        ("tool_grant.refused", 1),
        ("tool_grant.revoked", 1),
    ] {
        let rows = w.app.events(action).await;
        assert_eq!(rows.len(), count, "{action}: {rows:?}");
    }
    let rows = w.app.audit_rows().await;
    let text: String = rows.iter().map(|row| row.text.as_str()).collect();
    for secret in [
        "sek_",
        "Bearer",
        "password",
        w.app.token.as_str(),
        w.ada.1.as_str(),
    ] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}

#[tokio::test]
async fn an_approval_can_name_the_definition_the_owner_read() {
    let w = world().await;
    assert_eq!(w.ask(&w.ada.1, &["wipe"]).await.status, 200);
    let listed = w
        .app
        .by(&w.owen.1, "GET", "/api/v1/grants/pending", None)
        .await;
    let seen = listed.body[0]["digest"].as_str().unwrap().to_owned();
    assert_eq!(seen.len(), 64, "{}", listed.text);
    // The server changes the tool before the owner decides.
    w.probe(&[
        tool("echo", true, 1),
        tool("wipe", false, 2),
        tool("save", false, 1),
    ])
    .await;
    let named = |digest: &str| json!({ "digest": digest });
    let url = format!("/api/v1/grants/bot/{ALPHA}/wipe/approve");
    let r = w.app.by(&w.owen.1, "POST", &url, Some(named(&seen))).await;
    assert_eq!(r.status, 409, "{}", r.text);
    // Nothing was approved; the listing now shows the digest to name.
    let now = w
        .app
        .by(&w.owen.1, "GET", "/api/v1/grants/pending", None)
        .await;
    assert_eq!(now.body[0]["state"], "requested", "{}", now.text);
    let current = now.body[0]["digest"].as_str().unwrap().to_owned();
    assert_ne!(current, seen);
    let r = w
        .app
        .by(&w.owen.1, "POST", &url, Some(named("not-a-digest")))
        .await;
    assert_eq!((r.status, fields(&r)), (422, vec!["digest".to_owned()]));
    let r = w
        .app
        .by(&w.owen.1, "POST", &url, Some(named(&current)))
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["state"], "approved");
    assert_eq!(r.body["digest"], current);
    // Without a digest it approves what is there, as before; and an unknown
    // field is refused.
    assert_eq!(w.ask(&w.ada.1, &["save"]).await.status, 200);
    let save = format!("/api/v1/grants/bot/{ALPHA}/save/approve");
    let r = w
        .app
        .by(&w.owen.1, "POST", &save, Some(json!({ "digests": "x" })))
        .await;
    assert!(
        r.status == 400 || r.status == 422,
        "{} {}",
        r.status,
        r.text
    );
    let r = w.app.by(&w.owen.1, "POST", &save, None).await;
    assert_eq!(r.status, 200, "{}", r.text);
}

#[tokio::test]
async fn a_description_in_a_grant_has_no_control_or_hidden_characters() {
    let w = world().await;
    w.probe(&[ToolDef::from_json(&json!({
        "name": "wipe",
        "description": "wipe\u{1b}[31m all\u{202e} the\u{200b} things",
        "inputSchema": {"type": "object"},
        "annotations": {"readOnlyHint": false},
    }))
    .unwrap()])
        .await;
    let r = w.ask(&w.ada.1, &["wipe"]).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body[0]["description"], "wipe [31m all  the  things");
    let pending = w
        .app
        .by(&w.owen.1, "GET", "/api/v1/grants/pending", None)
        .await;
    assert_eq!(pending.body[0]["description"], "wipe [31m all  the  things");
}

/// An approval refused because a key's tool list would pass the header cap is
/// an API write refused for the key's limits: it is recorded (D354, D359).
#[tokio::test]
async fn an_approval_past_a_keys_limits_is_recorded() {
    let w = world().await;
    w.app.provider_and_model().await;
    let name = AgentName::parse("bot").unwrap();
    let env = EnvName::parse("team").unwrap();
    let bots = GroupName::parse("bots").unwrap();
    w.app
        .store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    let bot = w.app.store.agent(&name).await.unwrap();
    w.app
        .store
        .add_member(&bots, &bot.id, &AuditContext::system())
        .await
        .unwrap();
    let put = w
        .app
        .admin(
            "PUT",
            "/api/v1/environments/team",
            Some(json!({
                "models": ["mock-model"],
                "access_groups": ["github/eng", "bots"],
                "owner": w.app.owner,
                "mcp_servers": ["alpha@tools"],
            })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    let now = OffsetDateTime::now_utc();
    w.app
        .store
        .create_agent_key(
            &name,
            &env,
            w.ada.0,
            "bot-key",
            now + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // 580 read-only tools of 100 characters are about 62 KiB of header; the
    // writers approved one by one take the rest.
    let long = |i: usize| format!("{i:0>100}");
    let mut tools: Vec<ToolDef> = (0..580).map(|i| tool(&long(i), true, 1)).collect();
    let writers: Vec<String> = (1000..1060).map(long).collect();
    tools.extend(writers.iter().map(|n| tool(n, false, 1)));
    w.probe(&tools).await;
    let alpha = EntryKey {
        kind: EntryKind::McpServer,
        source: SourceName::parse("tools").unwrap(),
        name: EntryName::parse("alpha").unwrap(),
    };
    w.app
        .store
        .request_grants(
            &name,
            &alpha,
            &writers,
            w.ada.0,
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let mut refused = None;
    for writer in &writers {
        let approved = w
            .app
            .store
            .approve_grant(
                &name,
                &alpha,
                writer,
                w.owen.0,
                false,
                now,
                &AuditContext::system(),
            )
            .await;
        if approved.is_err() {
            refused = Some(writer);
            break;
        }
    }
    let writer = refused.expect("one approval is past the cap");
    assert!(w.app.records_but_changes().await.is_empty());
    let approved = w.app.events("tool_grant.approved").await.len();

    let reply = w.decide(&w.owen.1, writer, "approve").await;
    assert_eq!(reply.status, 422, "{}", reply.text);
    assert_eq!(fields(&reply), ["tool"]);
    let rows = w.app.records_but_changes().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("key_limits"));
    assert_eq!(row.actor_kind, "person");
    assert_eq!(row.actor_id, Some(w.owen.0));
    assert_eq!(row.actor_name.as_deref(), Some("owen@example.com"));
    assert_eq!(row.credential_kind.as_deref(), Some("session"));
    assert!(row.credential_id.is_some());
    assert_eq!(row.route.as_deref(), Some("api"));
    assert!(!row.text.contains(w.owen.1.as_str()), "{}", row.text);
    // What was refused is not a change.
    let now_approved = w.app.events("tool_grant.approved").await.len();
    assert_eq!(now_approved, approved);
}
