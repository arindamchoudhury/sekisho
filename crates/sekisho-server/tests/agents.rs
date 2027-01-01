//! Agents through the API (D334-D336, D300, D345): admins make them; people
//! Run, Call and Manage them within their level; their keys, budgets and
//! offboarding follow.

mod common;

use std::time::{Duration, Instant};

use common::*;
use sekisho_catalog::model::{A2aAgentSpec, CheckedEntry, EntrySpec};
use sekisho_catalog::names::{EntryKind, EntryName, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::EnvKeyId;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName};
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_server::app::{LOST_ACCESS_EVERY, start_lost_access};
use sekisho_store::{
    BudgetScope, FoundEntry, NewBudget, NewSource, SyncFound, SyncOutcome, SyncRecord,
};
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

/// An agent `bot` that reaches `team-a` (through the group `bots`), and
/// people: ada, bob and cy may use `team-a`; eve may not.
struct World {
    app: TestApp,
    bot: Uuid,
    ada: (Uuid, String),
    bob: (Uuid, String),
    cy: (Uuid, String),
    eve: (Uuid, String),
}

async fn world() -> World {
    let app = app().await;
    app.provider_and_model().await;
    let made = app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "bot", "description": "Writes the reports" })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    let bot: Uuid = made.body["id"].as_str().unwrap().parse().unwrap();
    let group = app
        .admin("POST", "/api/v1/groups", Some(json!({ "name": "bots" })))
        .await;
    assert_eq!(group.status, 201, "{}", group.text);
    let member = app
        .admin("PUT", &format!("/api/v1/groups/bots/members/{bot}"), None)
        .await;
    assert_eq!(member.status, 204, "{}", member.text);
    let env = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "models": ["mock-model"], "access_groups": ["github/eng", "bots"] })),
        )
        .await;
    assert_eq!(env.status, 200, "{}", env.text);
    let ada = app.sign_in("ada@example.com", &["eng"]).await;
    let bob = app.sign_in("bob@example.com", &["eng"]).await;
    let cy = app.sign_in("cy@example.com", &["eng"]).await;
    let eve = app.sign_in("eve@example.com", &["sales"]).await;
    World {
        app,
        bot,
        ada,
        bob,
        cy,
        eve,
    }
}

impl World {
    /// The admin gives `level` to the person.
    async fn give(&self, level: &str, who: Uuid) {
        let r = self
            .app
            .admin(
                "PUT",
                &format!("/api/v1/agents/bot/access/{level}"),
                Some(json!({ "user": who })),
            )
            .await;
        assert_eq!(r.status, 204, "{level} to {who}: {}", r.text);
    }

    async fn by(&self, token: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.app.by(token, method, path, body).await
    }

    /// A key for `bot` in `team-a`, made by the holder of `token`.
    async fn key(&self, token: &str, name: &str) -> Reply {
        self.by(
            token,
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({ "environment": "team-a", "name": name })),
        )
        .await
    }
}

fn names(reply: &Reply) -> Vec<String> {
    reply
        .body
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {}", reply.text))
        .iter()
        .map(|a| a["name"].as_str().unwrap().to_owned())
        .collect()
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
async fn admins_make_and_list_agents_and_nobody_else_does() {
    let w = world().await;
    // The made agent, as the admin sees it.
    let one = w.app.admin("GET", "/api/v1/agents/bot", None).await;
    assert_eq!(one.status, 200, "{}", one.text);
    assert_eq!(one.body["name"], "bot");
    assert_eq!(one.body["description"], "Writes the reports");
    assert_eq!(one.body["entry"], Value::Null);
    assert_eq!(one.body["disabled"], false);
    assert_eq!(one.body["groups"], json!(["bots"]));
    assert_eq!(one.body["grants"], json!([]));
    assert_eq!(one.body["levels"], json!(["run", "call", "manage"]));

    let dup = w
        .app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "bot", "description": "" })),
        )
        .await;
    assert_eq!(dup.status, 409, "{}", dup.text);
    for (body, field) in [
        (json!({ "name": "Bad Name", "description": "" }), "name"),
        (
            json!({ "name": "long", "description": "x".repeat(501) }),
            "description",
        ),
    ] {
        let r = w.app.admin("POST", "/api/v1/agents", Some(body)).await;
        assert_eq!(r.status, 422, "{}", r.text);
        assert_eq!(fields(&r), [field], "{}", r.text);
    }
    // An unknown field is a mistake, not ignored.
    let r = w
        .app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "x", "description": "", "admin": true })),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text);

    let second = w
        .app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "alpha", "description": "" })),
        )
        .await;
    assert_eq!(second.status, 201, "{}", second.text);
    let all = w.app.admin("GET", "/api/v1/agents", None).await;
    assert_eq!(all.status, 200, "{}", all.text);
    assert_eq!(names(&all), ["alpha", "bot"]);
    assert_eq!(all.body[1]["groups"], json!(["bots"]));
    assert_eq!(all.body[1]["grants"], json!([]));

    // Only admins make or list them all; and nobody is admin by being an agent.
    for (method, path, body) in [
        (
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "mine", "description": "" })),
        ),
        ("GET", "/api/v1/agents", None),
    ] {
        let r = w.by(&w.ada.1, method, path, body).await;
        assert_eq!((r.status, &r.body["error"]), (403, &json!("forbidden")));
        assert_eq!(w.app.call(method, path, None, None).await.status, 401);
    }
    // Agents are not people: not in /users, and they don't make people.
    let users = w.app.admin("GET", "/api/v1/users", None).await;
    assert!(
        !users.text.contains("bot") && !users.text.contains(&w.bot.to_string()),
        "{}",
        users.text
    );
}

#[tokio::test]
async fn a_stranger_gets_the_answer_for_an_agent_that_does_not_exist() {
    let w = world().await;
    let routes: [(&str, &str, Option<Value>); 10] = [
        ("GET", "/api/v1/agents/NAME", None),
        (
            "PATCH",
            "/api/v1/agents/NAME",
            Some(json!({ "description": "x" })),
        ),
        (
            "PUT",
            "/api/v1/agents/NAME/access/run",
            Some(json!({ "group": "eng" })),
        ),
        (
            "DELETE",
            "/api/v1/agents/NAME/access/run",
            Some(json!({ "group": "eng" })),
        ),
        ("GET", "/api/v1/agents/NAME/keys", None),
        (
            "POST",
            "/api/v1/agents/NAME/keys",
            Some(json!({ "environment": "team-a", "name": "k" })),
        ),
        (
            "POST",
            "/api/v1/agents/NAME/keys/sek_abcdefghijkl/revoke",
            None,
        ),
        (
            "POST",
            "/api/v1/agents/NAME/keys/sek_abcdefghijkl/rotate",
            Some(json!({ "name": "k2" })),
        ),
        (
            "POST",
            "/api/v1/agents/NAME/budgets",
            Some(json!({ "name": "b", "limit": "5", "window": "day" })),
        ),
        (
            "DELETE",
            "/api/v1/agents/NAME/budgets/00000000-0000-0000-0000-000000000000",
            None,
        ),
    ];
    for (method, path, body) in routes {
        let real = path.replace("NAME", "bot");
        let missing = path.replace("NAME", "no-such-agent");
        let bad = path.replace("NAME", "Not%20A%20Name");
        let a = w.by(&w.eve.1, method, &real, body.clone()).await;
        let b = w.by(&w.eve.1, method, &missing, body.clone()).await;
        let c = w.by(&w.eve.1, method, &bad, body).await;
        assert_eq!(a.status, 404, "{method} {real}: {}", a.text);
        assert_eq!(
            (a.status, &a.body, &a.text),
            (b.status, &b.body, &b.text),
            "{method} {path}"
        );
        assert_eq!((a.status, &a.body), (c.status, &c.body), "{method} {path}");
    }
}

#[tokio::test]
async fn levels_decide_what_a_person_sees_of_an_agent() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    w.give("call", w.bob.0).await;
    w.give("manage", w.cy.0).await;

    let ada = w.by(&w.ada.1, "GET", "/api/v1/agents/bot", None).await;
    assert_eq!(ada.status, 200, "{}", ada.text);
    assert_eq!(ada.body["levels"], json!(["run"]));
    assert_eq!(ada.body["name"], "bot");
    // Not who else holds what, nor which groups it is in, nor its budgets.
    for secret in ["grants", "groups", "budgets"] {
        assert!(ada.body.get(secret).is_none(), "{secret}: {}", ada.text);
    }
    let bob = w.by(&w.bob.1, "GET", "/api/v1/agents/bot", None).await;
    assert_eq!((bob.status, &bob.body["levels"]), (200, &json!(["call"])));
    assert!(bob.body.get("grants").is_none(), "{}", bob.text);

    let cy = w.by(&w.cy.1, "GET", "/api/v1/agents/bot", None).await;
    assert_eq!(cy.status, 200, "{}", cy.text);
    assert_eq!(cy.body["levels"], json!(["manage"]));
    assert_eq!(
        cy.body["grants"],
        json!([
            { "level": "run", "user": w.ada.0, "email": "ada@example.com" },
            { "level": "call", "user": w.bob.0, "email": "bob@example.com" },
            { "level": "manage", "user": w.cy.0, "email": "cy@example.com" },
        ])
    );
    assert_eq!(cy.body["groups"], json!(["bots"]));
    assert_eq!(cy.body["budgets"], json!([]));
    let admin = w.app.admin("GET", "/api/v1/agents/bot", None).await;
    assert_eq!(admin.body["grants"], cy.body["grants"]);
}

#[tokio::test]
async fn me_agents_shows_only_the_callers_own_levels() {
    let w = world().await;
    let other = w
        .app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "other", "description": "" })),
        )
        .await;
    assert_eq!(other.status, 201, "{}", other.text);
    // A level from a group, and one of their own.
    let runners = w
        .app
        .admin("POST", "/api/v1/groups", Some(json!({ "name": "runners" })))
        .await;
    assert_eq!(runners.status, 201);
    let ada_in = w
        .app
        .admin(
            "PUT",
            &format!("/api/v1/groups/runners/members/{}", w.ada.0),
            None,
        )
        .await;
    assert_eq!(ada_in.status, 204);
    let by_group = w
        .app
        .admin(
            "PUT",
            "/api/v1/agents/bot/access/run",
            Some(json!({ "group": "runners" })),
        )
        .await;
    assert_eq!(by_group.status, 204, "{}", by_group.text);
    w.give("manage", w.ada.0).await;
    w.give("call", w.bob.0).await;
    w.give("run", w.cy.0).await;

    let ada = w.by(&w.ada.1, "GET", "/api/v1/me/agents", None).await;
    assert_eq!(ada.status, 200, "{}", ada.text);
    assert_eq!(names(&ada), ["bot"]);
    assert_eq!(ada.body[0]["levels"], json!(["run", "manage"]));
    // Others' grants never appear: not their IDs, not their emails.
    for hidden in ["grants", "groups"] {
        assert!(ada.body[0].get(hidden).is_none(), "{}", ada.text);
    }
    for text in [&ada.text] {
        for leaked in [
            w.bob.0.to_string(),
            w.cy.0.to_string(),
            "bob@example.com".to_owned(),
            "cy@example.com".to_owned(),
        ] {
            assert!(!text.contains(&leaked), "{text}");
        }
    }
    let bob = w.by(&w.bob.1, "GET", "/api/v1/me/agents", None).await;
    assert_eq!(bob.body[0]["levels"], json!(["call"]));
    assert_eq!(names(&bob), ["bot"]);
    let cy = w.by(&w.cy.1, "GET", "/api/v1/me/agents", None).await;
    assert_eq!(cy.body[0]["levels"], json!(["run"]));
    let eve = w.by(&w.eve.1, "GET", "/api/v1/me/agents", None).await;
    assert_eq!((eve.status, &eve.body), (200, &json!([])));
    // An admin holds every level on every agent.
    let admin = w.app.admin("GET", "/api/v1/me/agents", None).await;
    assert_eq!(names(&admin), ["bot", "other"]);
    assert_eq!(admin.body[1]["levels"], json!(["run", "call", "manage"]));
    assert_eq!(
        w.app
            .call("GET", "/api/v1/me/agents", None, None)
            .await
            .status,
        401
    );

    // Leaving the group takes that level, at the next request.
    let left = w
        .app
        .admin(
            "DELETE",
            &format!("/api/v1/groups/runners/members/{}", w.ada.0),
            None,
        )
        .await;
    assert_eq!(left.status, 204);
    let ada = w.by(&w.ada.1, "GET", "/api/v1/me/agents", None).await;
    assert_eq!(ada.body[0]["levels"], json!(["manage"]));
}

/// A2A entries `agents/weather` and `agents/other`, for an agent's address.
async fn with_a2a_entries(app: &TestApp) {
    let source = SourceName::parse("agents").unwrap();
    app.store
        .add_source(
            &app.sb,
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
            app.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let entry = |name: &str| CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: format!("The {name} agent."),
            url: "https://agent.example.com/a2a".into(),
            card_url: None,
            card: None,
            caller_identity: false,
        }),
        files: Vec::new(),
    };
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
                    entries: [entry("weather"), entry("other")]
                        .into_iter()
                        .map(FoundEntry::from_checked)
                        .collect(),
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
}

#[tokio::test]
async fn managers_and_admins_edit_an_agent_and_nobody_else_does() {
    let w = world().await;
    with_a2a_entries(&w.app).await;
    w.give("run", w.ada.0).await;
    w.give("call", w.bob.0).await;
    w.give("manage", w.cy.0).await;
    let patch = |token: &str, body: Value| {
        let token = token.to_owned();
        let w = &w;
        async move {
            w.by(&token, "PATCH", "/api/v1/agents/bot", Some(body))
                .await
        }
    };

    // Run and Call alone may not edit.
    for token in [&w.ada.1, &w.bob.1] {
        let r = patch(token, json!({ "description": "mine now" })).await;
        assert_eq!((r.status, &r.body["error"]), (403, &json!("forbidden")));
    }
    assert_eq!(
        w.app.admin("GET", "/api/v1/agents/bot", None).await.body["description"],
        "Writes the reports"
    );
    // A Manager changes the description and the A2A link.
    let r = patch(&w.cy.1, json!({ "description": "Reports, weekly" })).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["description"], "Reports, weekly");
    assert_eq!(r.body["entry"], Value::Null);
    let r = patch(&w.cy.1, json!({ "entry": "a2a-agents/agents/weather" })).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["entry"], "a2a-agents/agents/weather");
    // The description stays when only the link changes, and the other way.
    assert_eq!(r.body["description"], "Reports, weekly");
    let r = patch(&w.cy.1, json!({ "description": "Weekly" })).await;
    assert_eq!(r.body["entry"], "a2a-agents/agents/weather");
    // An admin edits too, and null takes the link away.
    let r = patch(&w.app.token, json!({ "entry": null })).await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(r.body["entry"], Value::Null);
    assert_eq!(r.body["description"], "Weekly");

    // What is no address, or isn't valid, is refused naming the field.
    for entry in [
        json!("skills/agents/weather"),
        json!("a2a-agents/agents/nowhere"),
        json!("a2a-agents/nosuch/weather"),
        json!("a2a-agents/agents"),
        json!("weather"),
        json!(""),
        json!(7),
    ] {
        let r = patch(&w.cy.1, json!({ "entry": entry })).await;
        assert!(
            r.status == 422 || r.status == 400,
            "{entry}: {} {}",
            r.status,
            r.text
        );
        if r.status == 422 {
            assert_eq!(fields(&r), ["entry"], "{entry}");
        }
    }
    let r = patch(&w.cy.1, json!({ "description": "x".repeat(501) })).await;
    assert_eq!(
        (r.status, fields(&r)),
        (422, vec!["description".to_owned()])
    );
    // The name, the groups and the environments are not for a Manager to
    // edit: those fields don't exist.
    for body in [
        json!({ "name": "renamed" }),
        json!({ "groups": ["bots"] }),
        json!({ "environments": ["team-a"] }),
        json!({ "admin": true }),
        json!({ "disabled": false }),
    ] {
        let r = patch(&w.cy.1, body.clone()).await;
        assert_eq!(r.status, 400, "{body}: {}", r.text);
    }
    // An entry is one agent's address.
    let other = w
        .app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "other", "description": "" })),
        )
        .await;
    assert_eq!(other.status, 201);
    let link = |name: &str| {
        let name = name.to_owned();
        let w = &w;
        async move {
            w.app
                .admin(
                    "PATCH",
                    &format!("/api/v1/agents/{name}"),
                    Some(json!({ "entry": "a2a-agents/agents/weather" })),
                )
                .await
        }
    };
    assert_eq!(link("bot").await.status, 200);
    let clash = link("other").await;
    assert_eq!(clash.status, 409, "{}", clash.text);
}

#[tokio::test]
async fn only_admins_disable_and_enable_an_agent() {
    let w = world().await;
    w.give("manage", w.cy.0).await;
    w.give("run", w.ada.0).await;
    for action in ["disable", "enable"] {
        for token in [&w.cy.1, &w.ada.1, &w.eve.1] {
            let r = w
                .by(token, "POST", &format!("/api/v1/agents/bot/{action}"), None)
                .await;
            assert_eq!(r.status, 403, "{action}: {}", r.text);
        }
    }
    let gone = w
        .app
        .admin("POST", "/api/v1/agents/nowhere/disable", None)
        .await;
    assert_eq!(gone.status, 404);
    let off = w
        .app
        .admin("POST", "/api/v1/agents/bot/disable", None)
        .await;
    assert_eq!(off.status, 200, "{}", off.text);
    assert_eq!(off.body["disabled"], true);
    for token in [&w.cy.1, &w.ada.1] {
        let shown = w.by(token, "GET", "/api/v1/agents/bot", None).await;
        assert_eq!(shown.body["disabled"], true, "{}", shown.text);
    }
    let on = w.app.admin("POST", "/api/v1/agents/bot/enable", None).await;
    assert_eq!((on.status, &on.body["disabled"]), (200, &json!(false)));
}

#[tokio::test]
async fn a_disabled_agent_is_shown_as_disabled_and_its_keys_as_invalid() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    let made = w.key(&w.ada.1, "nightly").await;
    assert_eq!(made.status, 201, "{}", made.text);
    let token = made.body["token"].as_str().unwrap().to_owned();
    let state = || async {
        let listed = w.by(&w.ada.1, "GET", "/api/v1/agents/bot/keys", None).await;
        assert_eq!(listed.status, 200, "{}", listed.text);
        listed.body[0]["state"].as_str().unwrap().to_owned()
    };
    let spend = || async {
        w.app
            .by(&token, "GET", "/api/v1/me/spend", None)
            .await
            .status
    };
    assert_eq!((state().await.as_str(), spend().await), ("active", 200));

    let off = w
        .app
        .admin("POST", "/api/v1/agents/bot/disable", None)
        .await;
    assert_eq!(off.status, 200, "{}", off.text);
    let all = w.app.admin("GET", "/api/v1/agents", None).await;
    assert_eq!(all.body[0]["disabled"], true, "{}", all.text);
    assert_eq!((state().await.as_str(), spend().await), ("invalid", 401));
    // The same in the environment's list.
    let env_keys = w
        .app
        .admin("GET", "/api/v1/environments/team-a/keys", None)
        .await;
    assert_eq!(env_keys.body[0]["state"], "invalid", "{}", env_keys.text);
    // A new key for it is refused while it is disabled.
    let again = w.key(&w.ada.1, "second").await;
    assert_eq!(again.status, 422, "{}", again.text);
    assert_eq!(fields(&again), ["agent"]);

    let on = w.app.admin("POST", "/api/v1/agents/bot/enable", None).await;
    assert_eq!(on.status, 200, "{}", on.text);
    assert_eq!((state().await.as_str(), spend().await), ("active", 200));
}

#[tokio::test]
async fn run_and_manage_are_given_by_managers_and_call_only_by_admins() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    w.give("manage", w.bob.0).await;
    let put = |who: &str, token: &str, level: &str, body: Value| {
        let (who, token, level) = (who.to_owned(), token.to_owned(), level.to_owned());
        let w = &w;
        async move {
            w.by(
                &token,
                "PUT",
                &format!("/api/v1/agents/{who}/access/{level}"),
                Some(body),
            )
            .await
        }
    };
    let held = |token: &str| {
        let token = token.to_owned();
        let w = &w;
        async move { w.by(&token, "GET", "/api/v1/me/agents", None).await.body[0]["levels"].clone() }
    };

    // A Run holder holds Run, not Manage: they give nothing.
    for level in ["run", "manage", "call"] {
        let r = put("bot", &w.ada.1, level, json!({ "user": w.cy.0 })).await;
        assert_eq!(r.status, 403, "{level}: {}", r.text);
    }
    assert_eq!(held(&w.cy.1).await, Value::Null);
    // A Manager gives Run and Manage, to a person and to a group...
    let r = put("bot", &w.bob.1, "run", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 204, "{}", r.text);
    assert_eq!(held(&w.cy.1).await, json!(["run"]));
    let r = put("bot", &w.bob.1, "manage", json!({ "group": "github/eng" })).await;
    assert_eq!(r.status, 204, "{}", r.text);
    assert_eq!(held(&w.cy.1).await, json!(["run", "manage"]));
    // ...and giving what one already has is fine.
    let r = put("bot", &w.bob.1, "run", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 204);
    // ...but never Call: D300, only admins give it.
    for body in [json!({ "user": w.cy.0 }), json!({ "group": "github/eng" })] {
        let r = put("bot", &w.bob.1, "call", body).await;
        assert_eq!((r.status, &r.body["error"]), (403, &json!("forbidden")));
    }
    // An admin does.
    let r = put("bot", &w.app.token, "call", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 204, "{}", r.text);
    assert_eq!(held(&w.cy.1).await, json!(["run", "call", "manage"]));

    // Who is given must be a person, or a group name that can exist.
    let r = put("bot", &w.bob.1, "run", json!({ "user": w.bot })).await;
    assert_eq!((r.status, fields(&r)), (422, vec!["user".to_owned()]));
    let r = put("bot", &w.bob.1, "run", json!({ "user": Uuid::new_v4() })).await;
    assert_eq!((r.status, fields(&r)), (422, vec!["user".to_owned()]));
    let r = put("bot", &w.bob.1, "run", json!({ "user": "not-an-id" })).await;
    assert_eq!(r.status, 422, "{}", r.text);
    let r = put("bot", &w.bob.1, "run", json!({ "group": "Not A Group" })).await;
    assert_eq!((r.status, fields(&r)), (422, vec!["group".to_owned()]));
    for body in [
        json!({}),
        json!({ "user": w.cy.0, "group": "eng" }),
        json!({ "user": null, "group": null }),
    ] {
        let r = put("bot", &w.bob.1, "run", body.clone()).await;
        assert_eq!(r.status, 422, "{body}: {}", r.text);
    }
    let r = put("bot", &w.bob.1, "owner", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 404, "{}", r.text);
    let r = put("bot", &w.eve.1, "run", json!({ "user": w.eve.0 })).await;
    assert_eq!(r.status, 404, "a stranger can't give themselves access");

    // Taking: the same rules.
    let take = |token: &str, level: &str, body: Value| {
        let (token, level) = (token.to_owned(), level.to_owned());
        let w = &w;
        async move {
            w.by(
                &token,
                "DELETE",
                &format!("/api/v1/agents/bot/access/{level}"),
                Some(body),
            )
            .await
        }
    };
    // Ada is a Manager now, through the group; Dee only Runs it.
    let (dee, dee_token) = w.app.sign_in("dee@example.com", &["ops"]).await;
    w.give("run", dee).await;
    let r = take(&dee_token, "run", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 403, "{}", r.text);
    let r = take(&dee_token, "run", json!({ "user": dee })).await;
    assert_eq!(
        r.status, 403,
        "a Run holder can't even take their own: {}",
        r.text
    );
    let r = take(&w.bob.1, "call", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 403, "{}", r.text);
    let r = take(&w.bob.1, "run", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 204, "{}", r.text);
    assert_eq!(held(&w.cy.1).await, json!(["call", "manage"]));
    // Not holding it is fine.
    let r = take(&w.bob.1, "run", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 204, "{}", r.text);
    let r = take(&w.app.token, "call", json!({ "user": w.cy.0 })).await;
    assert_eq!(r.status, 204, "{}", r.text);
    assert_eq!(held(&w.cy.1).await, json!(["manage"]));
    // Taking needs exactly one subject, too.
    let r = take(&w.bob.1, "run", json!({})).await;
    assert_eq!(r.status, 422, "{}", r.text);
}

#[tokio::test]
async fn a_manager_cannot_widen_what_an_agent_reaches() {
    let w = world().await;
    w.give("manage", w.cy.0).await;
    let before = w.app.admin("GET", "/api/v1/agents/bot", None).await;
    assert_eq!(before.body["groups"], json!(["bots"]));
    let envs_before = w.app.admin("GET", "/api/v1/environments", None).await;

    // The only routes that put an agent in a group or give it an
    // environment are the groups and environments routes, which are for
    // admins; and an agent route has no field for either.
    let eng = w
        .app
        .admin("POST", "/api/v1/groups", Some(json!({ "name": "wide" })))
        .await;
    assert_eq!(eng.status, 201);
    for (method, path, body) in [
        (
            "PUT",
            format!("/api/v1/groups/wide/members/{}", w.bot),
            None,
        ),
        (
            "PUT",
            "/api/v1/environments/team-a".to_owned(),
            Some(json!({ "access_groups": ["github/eng", "bots", "wide"] })),
        ),
        (
            "PATCH",
            "/api/v1/environments/team-a".to_owned(),
            Some(json!({ "access_groups": ["wide"] })),
        ),
        (
            "POST",
            "/api/v1/groups".to_owned(),
            Some(json!({ "name": "mine" })),
        ),
    ] {
        let r = w.by(&w.cy.1, method, &path, body).await;
        assert_eq!(r.status, 403, "{method} {path}: {}", r.text);
    }
    // No agent route does it.
    for (method, path, body) in [
        ("PUT", "/api/v1/agents/bot/groups/wide", Some(json!({}))),
        (
            "POST",
            "/api/v1/agents/bot/groups",
            Some(json!({ "group": "wide" })),
        ),
        (
            "PUT",
            "/api/v1/agents/bot/environments/team-a",
            Some(json!({})),
        ),
        (
            "POST",
            "/api/v1/agents/bot/environments",
            Some(json!({ "environment": "team-a" })),
        ),
    ] {
        let r = w.by(&w.cy.1, method, path, body.clone()).await;
        assert!(
            r.status == 404 || r.status == 405,
            "{method} {path}: {} {}",
            r.status,
            r.text
        );
        let r = w.app.admin(method, path, body).await;
        assert!(
            r.status == 404 || r.status == 405,
            "{method} {path} even for an admin: {} {}",
            r.status,
            r.text
        );
    }
    let after = w.app.admin("GET", "/api/v1/agents/bot", None).await;
    assert_eq!(after.body["groups"], before.body["groups"]);
    assert_eq!(
        w.app.admin("GET", "/api/v1/environments", None).await.body,
        envs_before.body
    );
    // A person can't be turned into an agent: names are for agents only.
    for path in [
        format!("/api/v1/agents/{}", w.ada.0),
        "/api/v1/agents/ada@example.com".to_owned(),
    ] {
        assert_eq!(w.app.admin("GET", &path, None).await.status, 404, "{path}");
    }
}

#[tokio::test]
async fn an_agent_cannot_be_added_to_an_admin_group() {
    let w = world().await;
    // `sekisho-admins` is in SEKISHO_ADMIN_GROUPS.
    let made = w
        .app
        .admin(
            "POST",
            "/api/v1/groups",
            Some(json!({ "name": ADMIN_GROUP })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    let refused = w
        .app
        .admin(
            "PUT",
            &format!("/api/v1/groups/{ADMIN_GROUP}/members/{}", w.bot),
            None,
        )
        .await;
    assert_eq!(refused.status, 422, "{}", refused.text);
    assert_eq!(fields(&refused), ["user"]);
    let listed = w.app.admin("GET", "/api/v1/groups", None).await;
    let admins = listed
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == ADMIN_GROUP)
        .unwrap();
    assert_eq!(admins["members"], json!([]), "{}", listed.text);
    let user = w.app.store.user(&w.bot).await.unwrap();
    assert!(user.agent && !user.admin);
    assert!(
        !sekisho_core::access::is_admin(user.admin, &user.access(), &["sekisho-admins".into()]),
        "an agent in no admin group is no admin"
    );
    // A person may be added; and the agent may be in any other group.
    let person = w
        .app
        .admin(
            "PUT",
            &format!("/api/v1/groups/{ADMIN_GROUP}/members/{}", w.ada.0),
            None,
        )
        .await;
    assert_eq!(person.status, 204, "{}", person.text);
    let other = w
        .app
        .admin("POST", "/api/v1/groups", Some(json!({ "name": "helpers" })))
        .await;
    assert_eq!(other.status, 201);
    let ok = w
        .app
        .admin(
            "PUT",
            &format!("/api/v1/groups/helpers/members/{}", w.bot),
            None,
        )
        .await;
    assert_eq!(ok.status, 204, "{}", ok.text);
}

/// It would gain nothing, since an agent never signs in to the API; the
/// refusal is there so that nobody expects otherwise.
#[tokio::test]
async fn an_agent_cannot_be_added_to_an_auditor_group() {
    let w = world().await;
    let group = json!({ "name": AUDITOR_GROUP });
    let made = w.app.admin("POST", "/api/v1/groups", Some(group)).await;
    assert_eq!(made.status, 201, "{}", made.text);
    let path = |who: Uuid| format!("/api/v1/groups/{AUDITOR_GROUP}/members/{who}");
    let refused = w.app.admin("PUT", &path(w.bot), None).await;
    assert_eq!(refused.status, 422, "{}", refused.text);
    assert_eq!(fields(&refused), ["user"]);
    assert_eq!(
        refused.body["fields"][0]["message"],
        "an agent can't be in an auditor group"
    );
    assert_eq!(w.app.admin("PUT", &path(w.ada.0), None).await.status, 204);
}

#[tokio::test]
async fn only_someone_holding_run_makes_an_agents_key() {
    let w = world().await;
    w.give("manage", w.bob.0).await;
    w.give("call", w.cy.0).await;
    // Run from a group that the person leaves.
    let runners = w
        .app
        .admin("POST", "/api/v1/groups", Some(json!({ "name": "runners" })))
        .await;
    assert_eq!(runners.status, 201);
    let member = format!("/api/v1/groups/runners/members/{}", w.ada.0);
    assert_eq!(w.app.admin("PUT", &member, None).await.status, 204);
    let given = w
        .app
        .admin(
            "PUT",
            "/api/v1/agents/bot/access/run",
            Some(json!({ "group": "runners" })),
        )
        .await;
    assert_eq!(given.status, 204, "{}", given.text);

    // Manage is not Run; Call is not Run; a stranger doesn't see the agent.
    for token in [&w.bob.1, &w.cy.1] {
        let r = w.key(token, "k").await;
        assert_eq!(r.status, 403, "{}", r.text);
    }
    assert_eq!(w.key(&w.eve.1, "k").await.status, 404);
    // A Run holder by group makes one; the agent owns it; they made it.
    let made = w.key(&w.ada.1, "ci").await;
    assert_eq!(made.status, 201, "{}", made.text);
    assert!(made.body["token"].as_str().unwrap().starts_with("sek_"));
    assert_eq!(made.body["agent"], "bot");
    assert_eq!(made.body["owner"], json!(w.bot));
    assert_eq!(made.body["creator"], json!(w.ada.0));
    assert_eq!(made.body["creator_email"], "ada@example.com");
    assert_eq!(made.body["personal_connections"], false);
    assert_eq!(made.body["state"], "active");
    assert_eq!(made.body["environment"], "team-a");
    // It expires in 90 days unless the request says sooner.
    let expires = OffsetDateTime::parse(
        made.body["expires_at"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let in_90 = OffsetDateTime::now_utc() + time::Duration::days(90);
    assert!(
        (expires - in_90).abs() < time::Duration::minutes(1),
        "{expires}"
    );
    let token = made.body["token"].as_str().unwrap().to_owned();
    // The key works at the server's machine routes while Ada keeps Run.
    assert_eq!(
        w.app
            .by(&token, "GET", "/api/v1/me/spend", None)
            .await
            .status,
        200
    );

    // Ada leaves the group: no longer a Run holder, no longer anything to
    // the agent, and the key stops working.
    assert_eq!(w.app.admin("DELETE", &member, None).await.status, 204);
    let none = w.key(&w.ada.1, "again").await;
    assert_eq!(none.status, 404, "{}", none.text);
    assert_eq!(
        w.app
            .by(&token, "GET", "/api/v1/me/spend", None)
            .await
            .status,
        401
    );
    // Rotating needs Run as well.
    let id = made.body["id"].as_str().unwrap();
    let rotate = w
        .by(
            &w.ada.1,
            "POST",
            &format!("/api/v1/agents/bot/keys/{id}/rotate"),
            Some(json!({ "name": "ci-2" })),
        )
        .await;
    assert_eq!(rotate.status, 404, "{}", rotate.text);
    let rotate = w
        .by(
            &w.bob.1,
            "POST",
            &format!("/api/v1/agents/bot/keys/{id}/rotate"),
            Some(json!({ "name": "ci-2" })),
        )
        .await;
    assert_eq!(rotate.status, 403, "{}", rotate.text);
    // Admins hold Run on every agent.
    let by_admin = w.key(&w.app.token, "ops").await;
    assert_eq!(by_admin.status, 201, "{}", by_admin.text);
    assert_eq!(by_admin.body["creator"], json!(w.app.owner));
    // And an admin sees Ada's key `invalid`, as the gateway judges it.
    let listed = w.app.admin("GET", "/api/v1/agents/bot/keys", None).await;
    let states: Vec<(String, String)> = listed
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            (
                k["name"].as_str().unwrap().to_owned(),
                k["state"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("ci".to_owned(), "invalid".to_owned()),
            ("ops".to_owned(), "active".to_owned())
        ]
    );
}

#[tokio::test]
async fn a_key_for_an_environment_the_caller_cannot_use_is_refused() {
    let w = world().await;
    w.give("run", w.eve.0).await;
    w.give("run", w.ada.0).await;
    for (name, group) in [("sales-only", "github/sales"), ("eng-only", "github/eng")] {
        let r = w
            .app
            .admin(
                "PUT",
                &format!("/api/v1/environments/{name}"),
                Some(json!({ "access_groups": [group] })),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
    let make = |token: &str, environment: &str| {
        let (token, environment) = (token.to_owned(), environment.to_owned());
        let w = &w;
        async move {
            w.by(
                &token,
                "POST",
                "/api/v1/agents/bot/keys",
                Some(json!({ "environment": environment, "name": "k" })),
            )
            .await
        }
    };
    // Eve Runs the agent but may not use team-a; an environment that doesn't
    // exist gets the same answer, so the answer names no environment.
    let hidden = make(&w.eve.1, "team-a").await;
    let missing = make(&w.eve.1, "nowhere").await;
    assert_eq!(hidden.status, 422, "{}", hidden.text);
    assert_eq!(fields(&hidden), ["environment"]);
    assert_eq!(
        hidden.text.replace("team-a", "X"),
        missing.text.replace("nowhere", "X")
    );
    assert_eq!(missing.status, 422);
    // Ada may use eng-only but the agent may not (it is in no group there):
    // the agent is what's refused.
    let agent_side = make(&w.ada.1, "eng-only").await;
    assert_eq!(agent_side.status, 422, "{}", agent_side.text);
    assert_eq!(fields(&agent_side), ["agent"]);
    // And an environment she can use but never heard of: the same as missing.
    let missing = make(&w.ada.1, "nowhere").await;
    assert_eq!(fields(&missing), ["environment"]);
    // A bad name or expiry is a field error, whoever asks.
    for (body, field) in [
        (json!({ "environment": "team-a", "name": "" }), "name"),
        (
            json!({ "environment": "team-a", "name": "k", "expires_at": "2000-01-01T00:00:00Z" }),
            "expires_at",
        ),
        (
            json!({ "environment": "team-a", "name": "k", "expires_at": "2099-01-01T00:00:00Z" }),
            "expires_at",
        ),
    ] {
        let r = w
            .by(&w.ada.1, "POST", "/api/v1/agents/bot/keys", Some(body))
            .await;
        assert_eq!(r.status, 422, "{}", r.text);
        assert_eq!(fields(&r), [field], "{}", r.text);
    }
    // No personal connections, however the request asks.
    let r = w
        .by(
            &w.ada.1,
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({ "environment": "team-a", "name": "k", "personal_connections": true })),
        )
        .await;
    assert_eq!(r.status, 400, "{}", r.text);
    let ok = w
        .by(
            &w.ada.1,
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({
                "environment": "team-a",
                "name": "short",
                "expires_at": (OffsetDateTime::now_utc() + time::Duration::days(30))
                    .format(&time::format_description::well_known::Rfc3339).unwrap(),
            })),
        )
        .await;
    assert_eq!(ok.status, 201, "{}", ok.text);
    // The same name twice in one environment is a conflict.
    let again = make(&w.ada.1, "team-a").await;
    assert_eq!(again.status, 201, "{}", again.text);
    let twice = make(&w.ada.1, "team-a").await;
    assert_eq!(twice.status, 409, "{}", twice.text);
}

#[tokio::test]
async fn run_holders_list_and_manage_an_agents_keys_and_nobody_else_does() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    w.give("run", w.bob.0).await;
    w.give("manage", w.cy.0).await;
    let by_ada = w.key(&w.ada.1, "ada-key").await;
    let id = by_ada.body["id"].as_str().unwrap().to_owned();
    let token = by_ada.body["token"].as_str().unwrap().to_owned();
    let secret = token.splitn(3, '_').nth(2).unwrap().to_owned();
    // A key of the agent's own other agent, and a person's key: not these.
    let other = w
        .app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "other", "description": "" })),
        )
        .await;
    assert_eq!(other.status, 201);
    let other_id = other.body["id"].as_str().unwrap().to_owned();
    let joined = w
        .app
        .admin(
            "PUT",
            &format!("/api/v1/groups/bots/members/{other_id}"),
            None,
        )
        .await;
    assert_eq!(joined.status, 204, "{}", joined.text);
    let others_key = w
        .app
        .admin(
            "POST",
            "/api/v1/agents/other/keys",
            Some(json!({ "environment": "team-a", "name": "o-key" })),
        )
        .await;
    assert_eq!(others_key.status, 201, "{}", others_key.text);
    let others_key_id = others_key.body["id"].as_str().unwrap().to_owned();
    let personal = w.app.owners_key("team-a", "mine").await;
    let personal_id = personal.body["id"].as_str().unwrap().to_owned();

    // Run, Manage and admins list the keys; the token is never in the list.
    for token in [&w.ada.1, &w.bob.1, &w.cy.1, &w.app.token] {
        let listed = w.by(token, "GET", "/api/v1/agents/bot/keys", None).await;
        assert_eq!(listed.status, 200, "{}", listed.text);
        assert_eq!(listed.body.as_array().unwrap().len(), 1, "{}", listed.text);
        assert_eq!(listed.body[0]["name"], "ada-key");
        assert_eq!(listed.body[0]["creator"], json!(w.ada.0));
        assert_eq!(listed.body[0]["agent"], "bot");
        assert!(listed.body[0]["expires_at"].is_string());
        assert!(!listed.text.contains(&secret), "{}", listed.text);
    }
    // Call alone doesn't, and a stranger doesn't see the agent.
    w.give("call", w.eve.0).await;
    let r = w.by(&w.eve.1, "GET", "/api/v1/agents/bot/keys", None).await;
    assert_eq!(r.status, 403, "{}", r.text);
    let r = w
        .by(
            &w.cy.1,
            "POST",
            &format!("/api/v1/agents/bot/keys/{id}/suspend"),
            None,
        )
        .await;
    assert_eq!(r.status, 403, "a Manager who doesn't Run it: {}", r.text);

    // Another Run holder acts on Ada's key.
    let act = |token: &str, id: &str, action: &str, body: Option<Value>| {
        let (token, id, action) = (token.to_owned(), id.to_owned(), action.to_owned());
        let w = &w;
        async move {
            w.by(
                &token,
                "POST",
                &format!("/api/v1/agents/bot/keys/{id}/{action}"),
                body,
            )
            .await
        }
    };
    let state = || async {
        w.app
            .admin("GET", "/api/v1/agents/bot/keys", None)
            .await
            .body[0]["state"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(act(&w.bob.1, &id, "suspend", None).await.status, 204);
    assert_eq!(state().await, "suspended");
    assert_eq!(act(&w.bob.1, &id, "resume", None).await.status, 204);
    assert_eq!(state().await, "active");
    // An admin's suspension is only an admin's to lift.
    assert_eq!(act(&w.app.token, &id, "suspend", None).await.status, 204);
    let r = act(&w.bob.1, &id, "resume", None).await;
    assert_eq!(r.status, 409, "{}", r.text);
    assert_eq!(act(&w.app.token, &id, "resume", None).await.status, 204);
    // Not a key of this agent: not found, however the ID is spelled.
    for who in [&w.bob.1, &w.app.token] {
        for wrong in [
            personal_id.as_str(),
            others_key_id.as_str(),
            "sek_aaaaaaaaaaaa",
            "nonsense",
        ] {
            for action in ["revoke", "suspend", "resume"] {
                let r = act(who, wrong, action, None).await;
                assert_eq!(r.status, 404, "{action} {wrong}: {}", r.text);
            }
            let r = act(who, wrong, "rotate", Some(json!({ "name": "x" }))).await;
            assert_eq!(r.status, 404, "rotate {wrong}: {}", r.text);
        }
    }
    // Nothing happened to the other agent's key or the person's, or made one.
    let others = w.app.admin("GET", "/api/v1/agents/other/keys", None).await;
    assert_eq!(others.body.as_array().unwrap().len(), 1, "{}", others.text);
    assert_eq!(others.body[0]["id"], others_key_id.as_str());
    assert_eq!(others.body[0]["state"], "active", "{}", others.text);
    let all = w
        .app
        .admin("GET", "/api/v1/environments/team-a/keys", None)
        .await;
    let state_of = |id: &str| {
        all.body
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["id"] == id)
            .map(|k| k["state"].as_str().unwrap().to_owned())
    };
    assert_eq!(
        state_of(&personal_id).as_deref(),
        Some("active"),
        "{}",
        all.text
    );
    let bots = w.app.store.list_user_keys(&w.bot).await.unwrap().len();
    assert_eq!(bots, 1, "no key was made for bot");
    let r = act(&w.bob.1, &id, "explode", None).await;
    assert_eq!(r.status, 404, "{}", r.text);

    // Rotating: a new key by Bob, the old one ending within 24 hours.
    let rotated = act(
        &w.bob.1,
        &id,
        "rotate",
        Some(json!({ "name": "ada-key-2" })),
    )
    .await;
    assert_eq!(rotated.status, 201, "{}", rotated.text);
    let new_token = rotated.body["token"].as_str().unwrap();
    assert!(new_token.starts_with("sek_") && new_token != token);
    assert_eq!(rotated.body["creator"], json!(w.bob.0));
    assert_eq!(rotated.body["environment"], "team-a");
    assert_eq!(rotated.body["agent"], "bot");
    let listed = w.app.admin("GET", "/api/v1/agents/bot/keys", None).await;
    let old = listed
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == id)
        .unwrap();
    let ends = OffsetDateTime::parse(
        old["expires_at"].as_str().unwrap(),
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    assert!(
        ends <= OffsetDateTime::now_utc() + time::Duration::hours(24),
        "{ends}"
    );
    // Rotating needs a name; a revoked key is not rotated.
    let r = act(&w.bob.1, &id, "rotate", Some(json!({}))).await;
    assert_eq!(r.status, 400, "{}", r.text);
    assert_eq!(act(&w.bob.1, &id, "revoke", None).await.status, 204);
    let r = act(&w.bob.1, &id, "rotate", Some(json!({ "name": "again" }))).await;
    assert_eq!(r.status, 409, "{}", r.text);
    let revoked = w.app.admin("GET", "/api/v1/agents/bot/keys", None).await;
    let old = revoked
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == id)
        .unwrap();
    assert_eq!(old["state"], "revoked");
    // The ex-key doesn't work any more; the new one does.
    assert_eq!(
        w.app
            .by(&token, "GET", "/api/v1/me/spend", None)
            .await
            .status,
        401
    );
    assert_eq!(
        w.app
            .by(new_token, "GET", "/api/v1/me/spend", None)
            .await
            .status,
        200
    );
    let id_new = rotated.body["id"].as_str().unwrap();
    assert!(EnvKeyId::parse(id_new).is_some());
}

#[tokio::test]
async fn managers_and_admins_budget_an_agent() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    w.give("manage", w.cy.0).await;
    let post = |token: &str, body: Value| {
        let token = token.to_owned();
        let w = &w;
        async move {
            w.by(&token, "POST", "/api/v1/agents/bot/budgets", Some(body))
                .await
        }
    };
    let across = json!({ "name": "monthly", "limit": "25.50", "window": "month" });
    // Run alone doesn't; a Manager does.
    let r = post(&w.ada.1, across.clone()).await;
    assert_eq!(r.status, 403, "{}", r.text);
    let made = post(&w.cy.1, across.clone()).await;
    assert_eq!(made.status, 201, "{}", made.text);
    assert_eq!(made.body["scope"], "person");
    assert_eq!(made.body["person"], json!(w.bot.to_string()));
    assert_eq!(made.body["limit"], "25.5");
    assert!(made.body.get("environment").is_none());
    let budget = made.body["id"].as_str().unwrap().to_owned();
    // In one environment, by an admin.
    let within = post(
        &w.app.token,
        json!({ "name": "daily", "limit": "1", "window": "day", "environment": "team-a", "calendar": false }),
    )
    .await;
    assert_eq!(within.status, 201, "{}", within.text);
    assert_eq!(within.body["environment"], "team-a");
    assert_eq!(within.body["calendar"], false);

    // The admin's budget list sees them as the agent's.
    let all = w.app.admin("GET", "/api/v1/budgets", None).await;
    assert_eq!(all.body.as_array().unwrap().len(), 2, "{}", all.text);
    // A Manager sees the agent's budgets on the agent.
    let one = w.by(&w.cy.1, "GET", "/api/v1/agents/bot", None).await;
    assert_eq!(
        one.body["budgets"].as_array().unwrap().len(),
        2,
        "{}",
        one.text
    );

    // What isn't a budget of this agent isn't one to take away.
    let others = w
        .app
        .admin(
            "POST",
            "/api/v1/budgets",
            Some(json!({ "name": "ada", "scope": "person", "person": w.ada.0, "limit": "5", "window": "day" })),
        )
        .await;
    assert_eq!(others.status, 201, "{}", others.text);
    let env_budget = w
        .app
        .admin(
            "POST",
            "/api/v1/budgets",
            Some(json!({ "name": "team", "scope": "environment", "environment": "team-a", "limit": "5", "window": "day" })),
        )
        .await;
    for foreign in [
        others.body["id"].as_str().unwrap(),
        env_budget.body["id"].as_str().unwrap(),
    ] {
        for token in [&w.cy.1, &w.app.token] {
            let r = w
                .by(
                    token,
                    "DELETE",
                    &format!("/api/v1/agents/bot/budgets/{foreign}"),
                    None,
                )
                .await;
            assert_eq!(r.status, 404, "{}", r.text);
        }
    }
    let r = w
        .by(
            &w.cy.1,
            "DELETE",
            "/api/v1/agents/bot/budgets/not-an-id",
            None,
        )
        .await;
    assert_eq!(r.status, 404);
    assert_eq!(
        w.app
            .admin("GET", "/api/v1/budgets", None)
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        4
    );
    // Run holders don't delete; Managers do.
    let r = w
        .by(
            &w.ada.1,
            "DELETE",
            &format!("/api/v1/agents/bot/budgets/{budget}"),
            None,
        )
        .await;
    assert_eq!(r.status, 403, "{}", r.text);
    let r = w
        .by(
            &w.cy.1,
            "DELETE",
            &format!("/api/v1/agents/bot/budgets/{budget}"),
            None,
        )
        .await;
    assert_eq!(r.status, 204, "{}", r.text);
    let r = w
        .by(
            &w.cy.1,
            "DELETE",
            &format!("/api/v1/agents/bot/budgets/{budget}"),
            None,
        )
        .await;
    assert_eq!(r.status, 404, "already gone");

    // Bad bodies name the field.
    for (body, field) in [
        (
            json!({ "name": "x", "limit": "lots", "window": "day" }),
            "limit",
        ),
        (
            json!({ "name": "x", "limit": "1", "window": "fortnight" }),
            "window",
        ),
        (
            json!({ "name": "x", "limit": "1", "window": "day", "environment": "nowhere" }),
            "environment",
        ),
        (json!({ "name": "", "limit": "1", "window": "day" }), "name"),
    ] {
        let r = post(&w.cy.1, body.clone()).await;
        assert_eq!(r.status, 422, "{body}: {}", r.text);
        assert_eq!(fields(&r), [field], "{}", r.text);
    }
    // The scope and the person are the agent's: not the body's to choose.
    for extra in [
        json!({ "name": "x", "limit": "1", "window": "day", "person": w.ada.0 }),
        json!({ "name": "x", "limit": "1", "window": "day", "scope": "environment" }),
        json!({ "name": "x", "limit": "1", "window": "day", "key": "sek_abcdefghijkl" }),
    ] {
        let r = post(&w.cy.1, extra.clone()).await;
        assert_eq!(r.status, 400, "{extra}: {}", r.text);
    }
}

/// D300's note: an agent's model calls, and the work done when it is
/// called, are charged to the agent. The payer of a call through an agent's
/// key is the key's owner, the agent, so a budget on the agent counts its
/// calls and stops them.
#[tokio::test]
async fn a_budget_on_an_agent_stops_its_model_calls() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    let made = w.key(&w.ada.1, "ci").await;
    let key = EnvKeyId::parse(made.body["id"].as_str().unwrap()).unwrap();
    let budget = w
        .by(
            &w.app.token,
            "POST",
            "/api/v1/agents/bot/budgets",
            Some(json!({ "name": "cap", "limit": "1", "window": "day" })),
        )
        .await;
    assert_eq!(budget.status, 201, "{}", budget.text);
    let id: Uuid = budget.body["id"].as_str().unwrap().parse().unwrap();
    let env = EnvName::parse("team-a").unwrap();
    let store = &w.app.store;

    // The hooks charge the key's owner: its budgets include the agent's own.
    let owner = store.user(&w.bot).await.unwrap().id;
    let applicable = store
        .applicable_budgets(&env, Some(&key), owner)
        .await
        .unwrap();
    assert_eq!(
        applicable.iter().map(|b| b.id).collect::<Vec<_>>(),
        [id],
        "{applicable:?}"
    );
    assert_eq!(
        applicable[0].scope,
        BudgetScope::Person {
            person: w.bot,
            environment: None
        }
    );
    // A person's budget isn't the agent's, nor the agent's a person's.
    let ada_budget = store
        .create_budget(
            NewBudget {
                name: "ada".into(),
                scope: BudgetScope::Person {
                    person: w.ada.0,
                    environment: None,
                },
                limit: MicroUsd::from_usd_str("1").unwrap(),
                window: BudgetWindow {
                    kind: WindowKind::Day,
                    calendar: true,
                },
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let through_key = store
        .applicable_budgets(&env, Some(&key), w.bot)
        .await
        .unwrap();
    assert!(through_key.iter().all(|b| b.id != ada_budget.id));
    let ada_own = store.applicable_budgets(&env, None, w.ada.0).await.unwrap();
    assert!(ada_own.iter().all(|b| b.id != id), "{ada_own:?}");

    // Spend counts, and at the limit it is exhausted: the hooks refuse.
    let now = OffsetDateTime::now_utc();
    store
        .charge(&[id], MicroUsd::from_usd_str("1").unwrap(), now)
        .await
        .unwrap();
    let status = store.status(&applicable, now).await.unwrap();
    assert!(status[0].exhausted(), "{status:?}");
    let shown = w
        .app
        .admin("GET", &format!("/api/v1/budgets/{id}/status"), None)
        .await;
    assert_eq!(shown.status, 200, "{}", shown.text);
    assert_eq!(shown.body["spent"], "1");
    assert_eq!(shown.body["exhausted"], true);
}

#[tokio::test]
async fn grants_takes_disables_and_enables_are_recorded_without_secrets() {
    let w = world().await;
    // A Manager gives Run to a person and to a group, and takes the person's.
    w.give("manage", w.cy.0).await;
    let r = w
        .by(
            &w.cy.1,
            "PUT",
            "/api/v1/agents/bot/access/run",
            Some(json!({ "user": w.ada.0 })),
        )
        .await;
    assert_eq!(r.status, 204, "{}", r.text);
    let r = w
        .by(
            &w.cy.1,
            "PUT",
            "/api/v1/agents/bot/access/run",
            Some(json!({ "group": "github/eng" })),
        )
        .await;
    assert_eq!(r.status, 204);
    let r = w
        .by(
            &w.cy.1,
            "DELETE",
            "/api/v1/agents/bot/access/run",
            Some(json!({ "user": w.ada.0 })),
        )
        .await;
    assert_eq!(r.status, 204);
    // A refused grant is not an event.
    let r = w
        .by(
            &w.cy.1,
            "PUT",
            "/api/v1/agents/bot/access/call",
            Some(json!({ "user": w.ada.0 })),
        )
        .await;
    assert_eq!(r.status, 403);
    let r = w
        .app
        .admin(
            "PUT",
            "/api/v1/agents/bot/access/call",
            Some(json!({ "user": w.bob.0 })),
        )
        .await;
    assert_eq!(r.status, 204);
    assert_eq!(
        w.app
            .admin("POST", "/api/v1/agents/bot/disable", None)
            .await
            .status,
        200
    );
    assert_eq!(
        w.app
            .admin("POST", "/api/v1/agents/bot/enable", None)
            .await
            .status,
        200
    );
    let made = w.key(&w.app.token, "ci").await;
    let secret = made.body["token"]
        .as_str()
        .unwrap()
        .splitn(3, '_')
        .nth(2)
        .unwrap()
        .to_owned();

    let granted = w.app.events("agent_access.granted").await;
    assert_eq!(granted.len(), 4, "{granted:?}");
    // The Manager's first grant: actor, agent, level and subject.
    let first = &granted[1];
    assert_eq!(first.actor_id, Some(w.cy.0), "{first:?}");
    assert_eq!(first.target_kind.as_deref(), Some("agent"));
    assert_eq!(first.target_name.as_deref(), Some("bot"));
    assert_eq!(first.detail()["level"], "run");
    assert_eq!(first.detail()["person"], w.ada.0.to_string());
    assert_eq!(first.detail()["group"], Value::Null);
    assert_eq!(granted[2].detail()["group"], "github/eng");
    assert_eq!(granted[2].detail()["person"], Value::Null);
    assert_eq!(granted[3].detail()["level"], "call");
    assert_eq!(granted[3].actor_id, Some(w.app.owner));
    let taken = w.app.events("agent_access.taken").await;
    assert_eq!(taken.len(), 1, "{taken:?}");
    assert_eq!(taken[0].actor_id, Some(w.cy.0));
    assert_eq!(taken[0].detail()["level"], "run");
    assert_eq!(taken[0].detail()["person"], w.ada.0.to_string());
    // The one creation is the world's: nothing above makes an agent.
    for event in ["agent.disabled", "agent.enabled", "agent.created"] {
        let rows = w.app.events(event).await;
        assert_eq!(rows.len(), 1, "{event}: {rows:?}");
        assert_eq!(rows[0].actor_id, Some(w.app.owner));
        assert_eq!(rows[0].target_name.as_deref(), Some("bot"));
    }
    for row in w.app.audit_rows().await {
        assert!(!row.text.contains(&secret), "{row:?}");
        assert!(!row.text.contains("sek_"), "{row:?}");
    }
    // Giving what is held and taking what isn't change nothing and say so
    // only when something changed.
    let before = granted.len();
    let r = w
        .app
        .admin(
            "PUT",
            "/api/v1/agents/bot/access/call",
            Some(json!({ "user": w.bob.0 })),
        )
        .await;
    assert_eq!(r.status, 204);
    let granted = w.app.events("agent_access.granted").await;
    assert_eq!(granted.len(), before);
}

#[tokio::test]
async fn an_agent_is_not_a_holder_of_anything_through_the_api() {
    let w = world().await;
    // The agent as a user ID in a grant is refused for every level.
    for level in ["run", "call", "manage"] {
        let r = w
            .app
            .admin(
                "PUT",
                &format!("/api/v1/agents/bot/access/{level}"),
                Some(json!({ "user": w.bot })),
            )
            .await;
        assert_eq!(r.status, 422, "{level}: {}", r.text);
        assert_eq!(fields(&r), ["user"]);
    }
    // Nor does the store hold an access row for it.
    let grants = w
        .app
        .store
        .agent_grants(&AgentName::parse("bot").unwrap())
        .await
        .unwrap();
    assert!(grants.is_empty(), "{grants:?}");
    assert!(
        !grants
            .iter()
            .any(|g| g.subject == Subject::User(w.bot) && g.level == AgentLevel::Run)
    );
}

#[tokio::test]
async fn a_refused_edit_changes_nothing_and_only_a_change_is_an_event() {
    let w = world().await;
    with_a2a_entries(&w.app).await;
    w.give("manage", w.cy.0).await;
    w.give("run", w.ada.0).await;
    let patch = |body: Value| {
        let w = &w;
        async move {
            w.by(&w.cy.1, "PATCH", "/api/v1/agents/bot", Some(body))
                .await
        }
    };
    // A good link with a bad description: refused, and the link is not made.
    let r = patch(json!({ "entry": "a2a-agents/agents/weather", "description": "x".repeat(501) }))
        .await;
    assert_eq!(
        (r.status, fields(&r)),
        (422, vec!["description".to_owned()])
    );
    let bot = w.app.admin("GET", "/api/v1/agents/bot", None).await;
    assert_eq!(bot.body["entry"], Value::Null, "{}", bot.text);
    assert_eq!(bot.body["description"], "Writes the reports");
    assert_eq!(w.app.events("agent.linked").await.len(), 0);
    // The same value twice is one event.
    for _ in 0..2 {
        let r = patch(json!({ "entry": "a2a-agents/agents/weather", "description": "New" })).await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
    assert_eq!(w.app.events("agent.linked").await.len(), 1);
    assert_eq!(w.app.events("agent.updated").await.len(), 1);
    for _ in 0..2 {
        let r = patch(json!({ "entry": null })).await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
    assert_eq!(w.app.events("agent.unlinked").await.len(), 1);

    // A key suspended twice, resumed twice: two events.
    let made = w.key(&w.ada.1, "ci").await;
    let id = made.body["id"].as_str().unwrap().to_owned();
    for action in ["suspend", "suspend", "resume", "resume"] {
        let r = w
            .by(
                &w.ada.1,
                "POST",
                &format!("/api/v1/agents/bot/keys/{id}/{action}"),
                None,
            )
            .await;
        assert_eq!(r.status, 204, "{action}: {}", r.text);
    }
    assert_eq!(w.app.events("agent_key.suspended").await.len(), 1);
    assert_eq!(w.app.events("agent_key.resumed").await.len(), 1);
}

#[tokio::test]
async fn joining_or_leaving_a_group_is_recorded_once() {
    let w = world().await;
    let made = w
        .app
        .admin("POST", "/api/v1/groups", Some(json!({ "name": "helpers" })))
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    let member = |method: &'static str, user: Uuid| {
        let w = &w;
        async move {
            w.app
                .admin(
                    method,
                    &format!("/api/v1/groups/helpers/members/{user}"),
                    None,
                )
                .await
        }
    };
    for _ in 0..2 {
        assert_eq!(member("PUT", w.bot).await.status, 204);
    }
    for _ in 0..2 {
        assert_eq!(member("DELETE", w.bot).await.status, 204);
    }
    // A person's is recorded like an agent's.
    assert_eq!(member("PUT", w.ada.0).await.status, 204);
    assert_eq!(member("DELETE", w.ada.0).await.status, 204);
    // A user who isn't there is still the store's to refuse.
    assert_ne!(member("PUT", Uuid::new_v4()).await.status, 204);

    let mut moved = w.app.events("group.members_changed").await;
    moved.retain(|row| row.detail()["group"] == "helpers");
    let seen: Vec<_> = moved
        .iter()
        .map(|row| {
            assert_eq!(row.actor_id, Some(w.app.owner), "{row:?}");
            (
                row.target_kind.as_deref().unwrap(),
                row.target_id.as_deref().unwrap(),
                row.target_name.as_deref().unwrap(),
                row.detail()["change"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let (bot, ada) = (w.bot.to_string(), w.ada.0.to_string());
    assert_eq!(
        seen,
        [
            ("agent", bot.as_str(), "bot", "joined".to_owned()),
            ("agent", bot.as_str(), "bot", "left".to_owned()),
            ("person", ada.as_str(), "ada@example.com", "joined".into()),
            ("person", ada.as_str(), "ada@example.com", "left".into()),
        ]
    );
}

#[tokio::test]
async fn a_manager_learns_no_environment_or_agent_from_a_budget_or_a_link() {
    let w = world().await;
    with_a2a_entries(&w.app).await;
    w.give("manage", w.cy.0).await;
    // `sales-only` exists, and the agent (in `bots` only) can't use it.
    let r = w
        .app
        .admin(
            "PUT",
            "/api/v1/environments/sales-only",
            Some(json!({ "access_groups": ["github/sales"] })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    let budget = |token: &str, environment: &str| {
        let (token, environment) = (token.to_owned(), environment.to_owned());
        let w = &w;
        async move {
            w.by(
                &token,
                "POST",
                "/api/v1/agents/bot/budgets",
                Some(json!({ "name": "b", "limit": "1", "window": "day", "environment": environment })),
            )
            .await
        }
    };
    // An environment that doesn't exist and one the agent can't use: the same.
    let missing = budget(&w.cy.1, "nowhere").await;
    let hidden = budget(&w.cy.1, "sales-only").await;
    assert_eq!(missing.status, 422, "{}", missing.text);
    assert_eq!(fields(&missing), ["environment"]);
    assert_eq!(
        hidden.text.replace("sales-only", "X"),
        missing.text.replace("nowhere", "X")
    );
    assert_eq!(hidden.status, 422);
    // One the agent can use is made; an admin may budget either that exists
    // and still gets the 422 for one that doesn't.
    assert_eq!(budget(&w.cy.1, "team-a").await.status, 201);
    assert_eq!(budget(&w.app.token, "sales-only").await.status, 201);
    let r = budget(&w.app.token, "nowhere").await;
    assert_eq!(r.status, 422, "{}", r.text);
    assert_eq!(fields(&r), ["environment"]);
    assert!(r.text.contains("nowhere"), "{}", r.text);

    // The refusal of a link that is another agent's names no agent to a
    // Manager, and does to an admin.
    let other = w
        .app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({ "name": "rival", "description": "" })),
        )
        .await;
    assert_eq!(other.status, 201);
    let r = w
        .app
        .admin(
            "PATCH",
            "/api/v1/agents/rival",
            Some(json!({ "entry": "a2a-agents/agents/weather" })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    let manager = w
        .by(
            &w.cy.1,
            "PATCH",
            "/api/v1/agents/bot",
            Some(json!({ "entry": "a2a-agents/agents/weather" })),
        )
        .await;
    assert_eq!(manager.status, 409, "{}", manager.text);
    assert!(!manager.text.contains("rival"), "{}", manager.text);
    w.give("manage", w.cy.0).await;
    let admin = w
        .app
        .admin(
            "PATCH",
            "/api/v1/agents/bot",
            Some(json!({ "entry": "a2a-agents/agents/weather" })),
        )
        .await;
    assert_eq!(admin.status, 409, "{}", admin.text);
    assert!(admin.text.contains("rival"), "{}", admin.text);
}

/// An agent's key takes limits like a person's, shows them, and rotating
/// copies them (D337): what the environment doesn't list is a 422 naming the
/// field, and nothing is made.
#[tokio::test]
async fn an_agents_key_takes_limits_shows_them_and_rotating_copies_them() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    let made = w
        .by(
            &w.ada.1,
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({
                "environment": "team-a", "name": "narrow",
                "limits": {"models": ["mock-model"], "entries": []}
            })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    assert_eq!(
        made.body["limits"],
        json!({"models": ["mock-model"], "entries": [], "tools": null})
    );

    // A key without limits shows none.
    let plain = w.key(&w.ada.1, "plain").await;
    assert_eq!(plain.status, 201, "{}", plain.text);
    assert_eq!(
        plain.body["limits"],
        json!({"models": null, "entries": null, "tools": null})
    );

    // Refused: a model the environment doesn't list, and a malformed entry.
    let refused = w
        .by(
            &w.ada.1,
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({
                "environment": "team-a", "name": "bad",
                "limits": {"models": ["gpt-9"], "entries": ["nonsense"]}
            })),
        )
        .await;
    assert_eq!(refused.status, 422, "{}", refused.text);
    // What can't be read is refused first; what the environment doesn't list
    // is the store's answer.
    assert_eq!(fields(&refused), ["limits.entries[0]"]);
    let refused = w
        .by(
            &w.ada.1,
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({
                "environment": "team-a", "name": "bad",
                "limits": {"models": ["gpt-9"]}
            })),
        )
        .await;
    assert_eq!(refused.status, 422, "{}", refused.text);
    assert_eq!(fields(&refused), ["limits.models[0]"]);
    let unknown = w
        .by(
            &w.ada.1,
            "POST",
            "/api/v1/agents/bot/keys",
            Some(json!({
                "environment": "team-a", "name": "bad",
                "limits": {"nothing": true}
            })),
        )
        .await;
    assert_eq!(unknown.status, 400, "{}", unknown.text);

    // The list shows them, and rotating copies them to the new key.
    let list = w.by(&w.ada.1, "GET", "/api/v1/agents/bot/keys", None).await;
    let narrow: Vec<&Value> = list
        .body
        .as_array()
        .unwrap()
        .iter()
        .filter(|k| k["name"] == "narrow")
        .collect();
    assert_eq!(narrow[0]["limits"]["models"], json!(["mock-model"]));
    let id = made.body["id"].as_str().unwrap();
    let rotated = w
        .by(
            &w.ada.1,
            "POST",
            &format!("/api/v1/agents/bot/keys/{id}/rotate"),
            Some(json!({"name": "narrow-2"})),
        )
        .await;
    assert_eq!(rotated.status, 201, "{}", rotated.text);
    assert_eq!(rotated.body["limits"], made.body["limits"]);
}

/// The check of D408 and D409, as the server runs it: it knows the admin
/// groups, whose members hold Run on every agent.
#[tokio::test]
async fn keys_without_access_for_a_week_are_revoked_by_themselves() {
    let w = world().await;
    w.give("run", w.ada.0).await;
    let (_, boss) = w
        .app
        .sign_in("boss@example.com", &["eng", ADMIN_GROUP])
        .await;
    let id = |made: &Reply| made.body["id"].as_str().unwrap().to_owned();
    let (adas, bosses) = (w.key(&w.ada.1, "adas").await, w.key(&boss, "bosses").await);
    let gone = w
        .app
        .admin(
            "DELETE",
            "/api/v1/agents/bot/access/run",
            Some(json!({ "user": w.ada.0 })),
        )
        .await;
    assert_eq!(gone.status, 204, "{}", gone.text);
    sqlx::query("update env_keys set invalid_since = now() - interval '7 days'")
        .execute(w.app.store.pool())
        .await
        .unwrap();
    let revoked = async || -> Vec<String> {
        sqlx::query_scalar("select id from env_keys where revoked_at is not null")
            .fetch_all(w.app.store.pool())
            .await
            .unwrap()
    };

    // Not as the server starts: an admin who restored an old backup can give
    // access back first.
    let hourly = start_lost_access(&w.app.state, LOST_ACCESS_EVERY);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(revoked().await, Vec::<String>::new());
    hourly.abort();

    let often = start_lost_access(&w.app.state, Duration::from_millis(50));
    let started = Instant::now();
    while revoked().await.is_empty() {
        assert!(started.elapsed() < Duration::from_secs(10), "never revoked");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    often.abort();
    assert_eq!(revoked().await, [id(&adas)], "not {}", id(&bosses));
    let rows = w.app.events("agent_key.revoked").await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].reason.as_deref(), Some("no_access"));
    assert_eq!(rows[0].actor_kind, "system");
}
