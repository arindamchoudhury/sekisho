//! People through the API: who may call it, their own environments and
//! keys, users, groups, local accounts, connectors, signing keys and
//! offboarding.

mod common;

use std::time::{Duration, Instant};

use common::*;
use sekisho_auth::dex::{Dex, DexError};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::ConnectorId;
use sekisho_server::app::start_session_ends;
use sekisho_testkit::FakeDex;
use sekisho_testkit::keys::in_a_month_text;
use serde_json::{Value, json};
use uuid::Uuid;

fn field(reply: &Reply) -> &Value {
    &reply.body["fields"][0]["field"]
}

#[tokio::test]
async fn admin_routes_need_an_admin_session() {
    let app = app().await;
    let path = "/api/v1/environments";

    let none = app.call("GET", path, None, None).await;
    assert_eq!(
        (none.status, &none.body["error"]),
        (401, &json!("unauthorized"))
    );
    assert!(
        none.headers
            .get("www-authenticate")
            .is_some_and(|v| v.to_str().unwrap().starts_with("Bearer")),
        "{:?}",
        none.headers
    );
    let bootstrap = app.call("GET", path, Some(BOOTSTRAP), None).await;
    assert_eq!(bootstrap.status, 401);
    assert!(
        bootstrap.body["message"]
            .as_str()
            .unwrap()
            .contains("the bootstrap token only works on /setup"),
        "{}",
        bootstrap.text
    );
    for token in ["not-a-token", "sek_abcdefghijkl_xyz", GATEWAY] {
        assert_eq!(
            app.call("GET", path, Some(token), None).await.status,
            401,
            "{token}"
        );
    }

    // A person who isn't an admin may use their own routes only.
    let (ada, ada_token) = app.sign_in("ada@example.com", &["eng"]).await;
    let refused = app.by(&ada_token, "GET", path, None).await;
    assert_eq!(
        (refused.status, &refused.body["error"]),
        (403, &json!("forbidden"))
    );
    assert_eq!(
        app.by(&ada_token, "GET", "/api/v1/me", None).await.status,
        200
    );

    // A marked admin, and members of SEKISHO_ADMIN_GROUPS through their
    // identity provider or a Sekisho group.
    assert_eq!(app.admin("GET", path, None).await.status, 200);
    let (_, ops) = app.sign_in("ops@example.com", &[ADMIN_GROUP]).await;
    assert_eq!(app.by(&ops, "GET", path, None).await.status, 200);
    // Only through the connector the admin group names: the same group name
    // from another identity provider makes no one an admin (D124).
    let gitlab = sekisho_store::SignIn {
        subject: "gitlab|eve".into(),
        email: "eve@example.com".into(),
        name: "Eve".into(),
        groups: vec![ADMIN_GROUP.into()],
        connector_id: "gitlab".into(),
        connector_user_id: "eve".into(),
    };
    let eve = match app
        .store
        .sign_in(&gitlab, time::OffsetDateTime::now_utc())
        .await
        .unwrap()
    {
        sekisho_store::SignInOutcome::User(user) => user.id,
        other => panic!("{other:?}"),
    };
    let (eve_token, _) =
        sekisho_testkit::people::session_token(&app.store, &app.sb, ISSUER, eve).await;
    assert_eq!(app.by(&eve_token, "GET", path, None).await.status, 403);
    let (lee, lee_token) = app.sign_in("lee@example.com", &[]).await;
    assert_eq!(
        app.admin(
            "POST",
            "/api/v1/groups",
            Some(json!({ "name": ADMIN_GROUP }))
        )
        .await
        .status,
        201
    );
    let added = app
        .admin(
            "PUT",
            &format!("/api/v1/groups/{ADMIN_GROUP}/members/{lee}"),
            None,
        )
        .await;
    assert_eq!(added.status, 204, "{}", added.text);
    assert_eq!(app.by(&lee_token, "GET", path, None).await.status, 200);

    // Marks apply at the next request, both ways.
    let marked = app
        .admin(
            "PATCH",
            &format!("/api/v1/users/{ada}"),
            Some(json!({ "admin": true })),
        )
        .await;
    assert_eq!(marked.status, 200, "{}", marked.text);
    assert_eq!(app.by(&ada_token, "GET", path, None).await.status, 200);
    app.admin(
        "PATCH",
        &format!("/api/v1/users/{ada}"),
        Some(json!({ "admin": false })),
    )
    .await;
    assert_eq!(app.by(&ada_token, "GET", path, None).await.status, 403);
}

/// An auditor reads the audit and is an ordinary person everywhere else. The
/// routes are read from the router's source, so a new one is here by itself.
#[tokio::test]
async fn an_auditor_changes_and_reads_nothing_else() {
    let app = app().await;
    let (eve, token) = app.sign_in("eve@example.com", &[AUDITOR_GROUP]).await;
    let me = app.by(&token, "GET", "/api/v1/me", None).await;
    assert_eq!(
        (&me.body["auditor"], &me.body["admin"]),
        (&json!(true), &json!(false)),
        "{}",
        me.text
    );
    let mut tried = 0;
    for route in routes(ROUTER) {
        if route.router != "admin" {
            continue;
        }
        let r = app.by(&token, &route.method, &route.filled(), None).await;
        assert_eq!(r.status, 403, "{route:?}: {}", r.text);
        assert_eq!(r.body["message"], "only admins may do this", "{route:?}");
        tried += 1;
    }
    assert!(tried > 70, "found only {tried} methods");

    // Another person's agent and its keys aren't there for them.
    let made = app
        .admin("POST", "/api/v1/agents", Some(json!({ "name": "bot" })))
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    for path in ["/api/v1/agents/bot", "/api/v1/agents/bot/keys"] {
        assert_eq!(app.admin("GET", path, None).await.status, 200, "{path}");
        let r = app.by(&token, "GET", path, None).await;
        assert_eq!(r.status, 404, "{path}: {}", r.text);
    }
    let r = app.by(&token, "GET", "/api/v1/me/agents", None).await;
    assert_eq!(r.body, json!([]));
    let mark = json!({ "auditor": true });
    let path = format!("/api/v1/users/{eve}");
    assert_eq!(app.admin("PATCH", &path, Some(mark)).await.status, 200);
}

#[tokio::test]
async fn only_an_admin_makes_an_auditor() {
    let app = app().await;
    let (eve, eves) = app.sign_in("eve@example.com", &["eng"]).await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let set = async |token: &str, who: Uuid, auditor: bool| {
        let path = format!("/api/v1/users/{who}");
        app.by(token, "PATCH", &path, Some(json!({ "auditor": auditor })))
            .await
    };
    let shown = async |who: Uuid| {
        let r = app
            .admin("GET", &format!("/api/v1/users/{who}"), None)
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
        let field = |name: &str| {
            r.body[name]
                .as_bool()
                .unwrap_or_else(|| panic!("no {name}"))
        };
        (field("auditor"), field("auditor_by_group"))
    };
    let made = set(&app.token, eve, true).await;
    assert_eq!(made.status, 200, "{}", made.text);
    assert_eq!(
        (&made.body["auditor"], &made.body["auditor_by_group"]),
        (&json!(true), &json!(false))
    );
    // Not by an auditor, on themselves or on another.
    for (who, auditor) in [(eve, false), (eve, true), (ada, true)] {
        let r = set(&eves, who, auditor).await;
        assert_eq!(r.status, 403, "{}", r.text);
    }
    assert_eq!(shown(eve).await, (true, false));
    assert_eq!(shown(ada).await, (false, false));

    // An admin sets and removes even their own, which takes nothing from them.
    for auditor in [true, false] {
        let r = set(&app.token, app.owner, auditor).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(shown(app.owner).await, (auditor, false));
    }
    // An admin who is neither says so, and reads everything all the same.
    let me = app.admin("GET", "/api/v1/me", None).await;
    assert_eq!(
        (&me.body["admin"], &me.body["auditor"]),
        (&json!(true), &json!(false))
    );

    // By a group: the identity provider's, or Sekisho's.
    let (lee, lees) = app.sign_in("lee@example.com", &[AUDITOR_GROUP]).await;
    assert_eq!(shown(lee).await, (false, true));
    let me = app.by(&lees, "GET", "/api/v1/me", None).await;
    assert_eq!(me.body["auditor"], true);
    let group = json!({ "name": AUDITOR_GROUP });
    let r = app.admin("POST", "/api/v1/groups", Some(group)).await;
    assert_eq!(r.status, 201, "{}", r.text);
    let member = format!("/api/v1/groups/{AUDITOR_GROUP}/members/{ada}");
    assert_eq!(app.admin("PUT", &member, None).await.status, 204);
    assert_eq!(shown(ada).await, (false, true));
    // Their mark goes and the group stays, for the list as for the person.
    let r = app.admin("GET", "/api/v1/users", None).await;
    let users = r.body.as_array().unwrap();
    let of = |who: Uuid| users.iter().find(|u| u["id"] == json!(who)).unwrap();
    assert_eq!(of(eve)["auditor"], true);
    assert_eq!(of(ada)["auditor_by_group"], true);
    // A new local account shows both too.
    let body = json!({ "email": "local@example.com" });
    let r = app
        .admin("POST", "/api/v1/local-accounts", Some(body))
        .await;
    assert_eq!(r.body["user"]["auditor"], false, "{}", r.text);
    assert_eq!(r.body["user"]["auditor_by_group"], false);

    // Each change is on the record, with the admin's session.
    for (event, n) in [("user.auditor_granted", 2), ("user.auditor_revoked", 1)] {
        let rows = app.events(event).await;
        assert_eq!(rows.len(), n, "{event}: {rows:#?}");
        assert!(rows.iter().all(|row| row.actor_id == Some(app.owner)));
    }
}

#[tokio::test]
async fn me_lists_only_usable_environments() {
    let app = app().await;
    app.provider_and_model().await;
    for (name, groups) in [
        ("team-a", json!(["github/eng"])),
        ("team-b", json!(["ops"])),
        ("nobody", json!([])),
    ] {
        let r = app
            .admin(
                "PUT",
                &format!("/api/v1/environments/{name}"),
                Some(json!({ "models": ["mock-model"], "access_groups": groups, "notice": "Be kind" })),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
    let (ada, token) = app.sign_in("ada@example.com", &["eng"]).await;
    let me = app.by(&token, "GET", "/api/v1/me", None).await;
    assert_eq!(me.body["id"], json!(ada));
    assert_eq!(me.body["email"], "ada@example.com");
    assert_eq!(me.body["local"], false);
    assert_eq!(me.body["admin"], false);
    assert_eq!(me.body["groups"], json!(["github/eng"]));

    let envs = app.by(&token, "GET", "/api/v1/me/environments", None).await;
    assert_eq!(
        envs.body,
        json!([{ "name": "team-a", "description": "", "notice": "Be kind", "models": ["mock-model"] }])
    );
    // Admins have no implicit access either.
    let envs = app.admin("GET", "/api/v1/me/environments", None).await;
    assert_eq!(envs.body.as_array().unwrap().len(), 1, "{}", envs.text);
}

#[tokio::test]
async fn keys_are_created_by_their_owner() {
    let app = app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("team-a", &["mock-model"]).await.status, 200);
    let ops = app
        .admin(
            "PUT",
            "/api/v1/environments/team-b",
            Some(json!({ "access_groups": ["ops"] })),
        )
        .await;
    assert_eq!(ops.status, 200);
    let (ada, ada_token) = app.sign_in("ada@example.com", &["eng"]).await;
    let (_, bob_token) = app.sign_in("bob@example.com", &["eng"]).await;

    let made = app
        .by(
            &ada_token,
            "POST",
            "/api/v1/me/keys",
            Some(json!({ "environment": "team-a", "name": "laptop", "expires_at": in_a_month_text() })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    assert!(made.body["token"].as_str().unwrap().starts_with("sek_"));
    assert_eq!(
        (&made.body["owner"], &made.body["owner_email"]),
        (&json!(ada), &json!("ada@example.com"))
    );
    let id = made.body["id"].as_str().unwrap().to_owned();
    let mine = app.by(&ada_token, "GET", "/api/v1/me/keys", None).await;
    assert_eq!(mine.body.as_array().unwrap().len(), 1);
    assert!(mine.body[0].get("token").is_none(), "{}", mine.text);

    // Only for themselves, and only where they may go; an environment they
    // can't use looks the same as one that doesn't exist.
    let owner_field = app
        .by(
            &ada_token,
            "POST",
            "/api/v1/me/keys",
            Some(json!({ "environment": "team-a", "name": "x", "owner": app.owner })),
        )
        .await;
    assert_eq!(owner_field.status, 400, "{}", owner_field.text);
    let mut said = Vec::new();
    for environment in ["team-b", "no-such-env"] {
        let r = app
            .by(
                &ada_token,
                "POST",
                "/api/v1/me/keys",
                Some(json!({ "environment": environment, "name": "x", "expires_at": in_a_month_text() })),
            )
            .await;
        assert_eq!(
            (r.status, field(&r)),
            (422, &json!("environment")),
            "{environment}: {}",
            r.text
        );
        said.push(
            r.body["fields"][0]["message"]
                .as_str()
                .unwrap()
                .replace(environment, "ENV"),
        );
    }
    assert_eq!(said[0], said[1]);

    // Someone else's key is not there for them.
    for action in ["suspend", "resume", "revoke"] {
        let r = app
            .by(
                &bob_token,
                "POST",
                &format!("/api/v1/me/keys/{id}/{action}"),
                None,
            )
            .await;
        assert_eq!(r.status, 404, "{action}");
    }
    assert_eq!(
        app.by(
            &ada_token,
            "POST",
            &format!("/api/v1/me/keys/{id}/suspend"),
            None
        )
        .await
        .status,
        204
    );
    assert_eq!(
        app.by(
            &ada_token,
            "POST",
            &format!("/api/v1/me/keys/{id}/resume"),
            None
        )
        .await
        .status,
        204
    );

    // A key an admin suspended stays suspended until an admin resumes it.
    let own = |action: &'static str| {
        let (app, token, id) = (&app, &ada_token, id.clone());
        async move {
            app.by(
                token,
                "POST",
                &format!("/api/v1/me/keys/{id}/{action}"),
                None,
            )
            .await
        }
    };
    let admin_does = |action: &'static str| {
        let (app, id) = (&app, id.clone());
        async move {
            app.admin("POST", &format!("/api/v1/keys/{id}/{action}"), None)
                .await
                .status
        }
    };
    assert_eq!(admin_does("suspend").await, 204);
    let refused = own("resume").await;
    assert_eq!(
        (refused.status, &refused.body["error"]),
        (409, &json!("conflict")),
        "{}",
        refused.text
    );
    let mine = app.by(&ada_token, "GET", "/api/v1/me/keys", None).await;
    assert_eq!(
        (&mine.body[0]["state"], &mine.body[0]["suspended_by_admin"]),
        (&json!("suspended"), &json!(true)),
        "{}",
        mine.text
    );
    // Suspending it again themselves changes nothing.
    assert_eq!(own("suspend").await.status, 204);
    assert_eq!(own("resume").await.status, 409);
    assert_eq!(admin_does("resume").await, 204);
    assert_eq!(own("suspend").await.status, 204);
    assert_eq!(own("resume").await.status, 204);

    // Admins see and revoke everyone's keys, but create none for others.
    let listed = app
        .admin("GET", "/api/v1/environments/team-a/keys", None)
        .await;
    assert_eq!(
        listed.body[0]["owner_email"], "ada@example.com",
        "{}",
        listed.text
    );
    assert_eq!(
        app.admin("POST", &format!("/api/v1/keys/{id}/revoke"), None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.by(&ada_token, "GET", "/api/v1/me/keys", None)
            .await
            .body[0]["state"],
        "revoked"
    );
    let gone = app
        .admin(
            "POST",
            "/api/v1/environments/team-a/keys",
            Some(json!({ "owner": ada, "name": "x" })),
        )
        .await;
    assert_eq!(gone.status, 405, "{}", gone.text);
}

#[tokio::test]
async fn environment_owner_defaults_to_the_creator() {
    let app = app().await;
    let r = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "access_groups": ["github/eng"] })),
        )
        .await;
    assert_eq!(r.status, 200, "{}", r.text);
    assert_eq!(
        (&r.body["owner"], &r.body["owner_email"]),
        (&json!(app.owner), &json!("admin@example.com"))
    );

    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let r = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "access_groups": ["github/eng"], "owner": ada })),
        )
        .await;
    assert_eq!(r.body["owner"], json!(ada));
    // owner_email is ignored on the way in; a save without an owner keeps it.
    let r = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "access_groups": ["github/eng"], "owner_email": "someone@else.com" })),
        )
        .await;
    assert_eq!(
        (r.status, &r.body["owner"]),
        (200, &json!(ada)),
        "{}",
        r.text
    );

    for owner in [Uuid::from_u128(7), {
        let (lee, _) = app.sign_in("lee@example.com", &[]).await;
        app.store
            .set_disabled(
                &lee,
                true,
                time::OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        lee
    }] {
        let r = app
            .admin(
                "PUT",
                "/api/v1/environments/team-a",
                Some(json!({ "owner": owner })),
            )
            .await;
        assert_eq!((r.status, field(&r)), (422, &json!("owner")), "{}", r.text);
    }
}

#[tokio::test]
async fn person_budgets_take_a_user_id() {
    let app = app().await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let budget = |person: Value| json!({ "name": "monthly", "scope": "person", "person": person, "limit": "50", "window": "month" });
    let r = app
        .admin("POST", "/api/v1/budgets", Some(budget(json!(ada))))
        .await;
    assert_eq!(
        (r.status, &r.body["person"]),
        (201, &json!(ada)),
        "{}",
        r.text
    );
    for person in [json!(Uuid::from_u128(7)), json!("ada@example.com")] {
        let r = app
            .admin("POST", "/api/v1/budgets", Some(budget(person.clone())))
            .await;
        assert_eq!(
            (r.status, field(&r)),
            (422, &json!("person")),
            "{person}: {}",
            r.text
        );
    }
}

#[tokio::test]
async fn offboarding_needs_a_new_owner_when_the_person_owns_environments() {
    let app = app().await;
    app.provider_and_model().await;
    let (ada, ada_token) = app.sign_in("ada@example.com", &["eng"]).await;
    let (bob, _) = app.sign_in("bob@example.com", &["eng"]).await;
    for name in ["team-a", "team-c"] {
        let r = app
            .admin(
                "PUT",
                &format!("/api/v1/environments/{name}"),
                Some(json!({ "access_groups": ["github/eng"], "owner": ada })),
            )
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
    }
    let key = app
        .by(
            &ada_token,
            "POST",
            "/api/v1/me/keys",
            Some(json!({ "environment": "team-a", "name": "laptop", "expires_at": in_a_month_text() })),
        )
        .await;
    let offboard = format!("/api/v1/users/{ada}/offboard");

    let refused = app.admin("POST", &offboard, Some(json!({}))).await;
    assert_eq!(
        (refused.status, field(&refused)),
        (422, &json!("new_owner")),
        "{}",
        refused.text
    );
    let message = refused.body["fields"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("team-a") && message.contains("team-c"),
        "{message}"
    );
    for bad in [json!(ada), json!(Uuid::from_u128(7))] {
        let r = app
            .admin("POST", &offboard, Some(json!({ "new_owner": bad })))
            .await;
        assert_eq!((r.status, field(&r)), (422, &json!("new_owner")), "{bad}");
    }
    // Nothing happened yet.
    assert_eq!(
        app.by(&ada_token, "GET", "/api/v1/me", None).await.status,
        200
    );

    let done = app
        .admin("POST", &offboard, Some(json!({ "new_owner": bob })))
        .await;
    assert_eq!(done.status, 200, "{}", done.text);
    assert_eq!(done.body["ended_sessions"], 1);
    assert_eq!(done.body["revoked_keys"], json!([key.body["id"]]));
    assert_eq!(done.body["handed_over"], json!(["team-a", "team-c"]));
    assert_eq!(done.body["dex_refresh_revoked"], true);
    assert_eq!(app.dex.revoked(), vec!["test|ada@example.com".to_owned()]);

    assert_eq!(
        app.by(&ada_token, "GET", "/api/v1/me", None).await.status,
        401
    );
    let env = app.admin("GET", "/api/v1/environments/team-a", None).await;
    assert_eq!(env.body["owner"], json!(bob));
    let user = app
        .admin("GET", &format!("/api/v1/users/{ada}"), None)
        .await;
    assert_eq!(user.body["disabled"], true);
}

#[tokio::test]
async fn offboarding_completes_when_dex_is_down() {
    let app = app().await;
    let (ada, ada_token) = app.sign_in("ada@example.com", &["eng"]).await;
    app.dex
        .fail_grpc(Some(DexError::Unreachable("gRPC call timed out".into())));
    let done = app
        .admin(
            "POST",
            &format!("/api/v1/users/{ada}/offboard"),
            Some(json!({})),
        )
        .await;
    assert_eq!(done.status, 200, "{}", done.text);
    assert_eq!(done.body["dex_refresh_revoked"], false);
    assert_eq!(done.body["ended_sessions"], 1);
    assert_eq!(
        app.by(&ada_token, "GET", "/api/v1/me", None).await.status,
        401
    );
}

#[tokio::test]
async fn admins_cannot_remove_themselves() {
    let app = app().await;
    let me = format!("/api/v1/users/{}", app.owner);
    for body in [json!({ "admin": false }), json!({ "disabled": true })] {
        let r = app.admin("PATCH", &me, Some(body.clone())).await;
        assert_eq!(
            (r.status, &r.body["error"]),
            (409, &json!("conflict")),
            "{body}"
        );
    }
    let r = app
        .admin("POST", &format!("{me}/offboard"), Some(json!({})))
        .await;
    assert_eq!(r.status, 409);
    assert_eq!(
        app.admin("GET", "/api/v1/users", None).await.status,
        200,
        "still an admin"
    );

    // An admin only through a Sekisho group can't leave or delete it.
    let (ops, ops_token) = app.sign_in("ops@example.com", &[]).await;
    app.admin(
        "POST",
        "/api/v1/groups",
        Some(json!({ "name": ADMIN_GROUP })),
    )
    .await;
    let member = format!("/api/v1/groups/{ADMIN_GROUP}/members/{ops}");
    assert_eq!(app.admin("PUT", &member, None).await.status, 204);
    assert_eq!(
        app.by(&ops_token, "DELETE", &member, None).await.status,
        409
    );
    let r = app
        .by(
            &ops_token,
            "DELETE",
            &format!("/api/v1/groups/{ADMIN_GROUP}"),
            None,
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text);
    assert_eq!(
        app.by(&ops_token, "GET", "/api/v1/users", None)
            .await
            .status,
        200
    );
    // Another admin may.
    assert_eq!(app.admin("DELETE", &member, None).await.status, 204);
    assert_eq!(
        app.by(&ops_token, "GET", "/api/v1/users", None)
            .await
            .status,
        403
    );

    // Nor delete their own local account.
    let local = app
        .admin(
            "POST",
            "/api/v1/local-accounts",
            Some(json!({ "email": "root@example.com" })),
        )
        .await;
    let root = local.body["user"]["id"]
        .as_str()
        .unwrap()
        .parse::<Uuid>()
        .unwrap();
    app.store
        .set_admin(
            &root,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (root_token, _) =
        sekisho_testkit::people::session_token(&app.store, &app.sb, ISSUER, root).await;
    let r = app
        .by(
            &root_token,
            "DELETE",
            &format!("/api/v1/local-accounts/{root}"),
            None,
        )
        .await;
    assert_eq!(r.status, 409, "{}", r.text);
}

#[tokio::test]
async fn local_accounts_api() {
    let app = app().await;
    let made = app
        .admin(
            "POST",
            "/api/v1/local-accounts",
            Some(json!({ "email": " Lee@Example.com ", "name": "Lee" })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    assert_eq!(
        (&made.body["user"]["email"], &made.body["user"]["local"]),
        (&json!("lee@example.com"), &json!(true))
    );
    let setup = made.body["setup_url"].as_str().unwrap().to_owned();
    assert!(setup.starts_with(&format!("{ISSUER}/setup/")), "{setup}");
    assert!(made.body["expires_at"].is_string());
    let id = made.body["user"]["id"].as_str().unwrap().to_owned();
    // The setup page is served by the same server.
    let path = setup.strip_prefix(ISSUER).unwrap();
    assert_eq!(app.call("GET", path, None, None).await.status, 200);

    let again = app
        .admin(
            "POST",
            "/api/v1/local-accounts",
            Some(json!({ "email": "lee@example.com" })),
        )
        .await;
    assert_eq!(again.status, 409, "{}", again.text);
    let bad = app
        .admin(
            "POST",
            "/api/v1/local-accounts",
            Some(json!({ "email": "not an address" })),
        )
        .await;
    assert_eq!((bad.status, field(&bad)), (422, &json!("email")));

    let reset = app
        .admin("POST", &format!("/api/v1/local-accounts/{id}/reset"), None)
        .await;
    assert_eq!(reset.status, 200, "{}", reset.text);
    let new_setup = reset.body["setup_url"].as_str().unwrap();
    assert_ne!(new_setup, setup);
    assert_eq!(
        app.call("GET", path, None, None).await.status,
        404,
        "the old link"
    );

    app.dex
        .fail_grpc(Some(DexError::Unreachable("gRPC call timed out".into())));
    let down = app
        .admin("POST", &format!("/api/v1/local-accounts/{id}/reset"), None)
        .await;
    assert_eq!(
        (down.status, &down.body["error"]),
        (503, &json!("unavailable"))
    );
    app.dex.fail_grpc(None);

    let (github, _) = app.sign_in("ada@example.com", &[]).await;
    for path in [
        format!("/api/v1/local-accounts/{github}/reset"),
        format!("/api/v1/local-accounts/{}/reset", Uuid::from_u128(7)),
    ] {
        assert_eq!(app.admin("POST", &path, None).await.status, 404, "{path}");
    }

    assert_eq!(
        app.admin("DELETE", &format!("/api/v1/local-accounts/{id}"), None)
            .await
            .status,
        204
    );
    let user = app.admin("GET", &format!("/api/v1/users/{id}"), None).await;
    assert_eq!(user.body["disabled"], true);
}

#[tokio::test]
async fn groups_api() {
    let app = app().await;
    let (ada, ada_token) = app.sign_in("ada@example.com", &["eng"]).await;
    let made = app
        .admin(
            "POST",
            "/api/v1/groups",
            Some(json!({ "name": "data-team" })),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    assert_eq!(
        app.admin(
            "POST",
            "/api/v1/groups",
            Some(json!({ "name": "data-team" }))
        )
        .await
        .status,
        409
    );
    for name in ["Data", "acme:team", "-x", ""] {
        let r = app
            .admin("POST", "/api/v1/groups", Some(json!({ "name": name })))
            .await;
        assert_eq!((r.status, field(&r)), (422, &json!("name")), "{name:?}");
    }
    let member = format!("/api/v1/groups/data-team/members/{ada}");
    assert_eq!(app.admin("PUT", &member, None).await.status, 204);
    assert_eq!(
        app.admin("PUT", &member, None).await.status,
        204,
        "again is fine"
    );
    let listed = app.admin("GET", "/api/v1/groups", None).await;
    assert_eq!(
        listed.body,
        json!([{ "name": "data-team", "members": [ada] }])
    );
    let me = app.by(&ada_token, "GET", "/api/v1/me", None).await;
    assert_eq!(me.body["groups"], json!(["data-team", "github/eng"]));

    let unknown = app
        .admin(
            "PUT",
            &format!("/api/v1/groups/data-team/members/{}", Uuid::from_u128(7)),
            None,
        )
        .await;
    assert_eq!(unknown.status, 422, "{}", unknown.text);
    assert_eq!(
        app.admin(
            "PUT",
            &format!("/api/v1/groups/no-group/members/{ada}"),
            None
        )
        .await
        .status,
        404
    );

    assert_eq!(app.admin("DELETE", &member, None).await.status, 204);
    assert_eq!(
        app.admin("DELETE", "/api/v1/groups/data-team", None)
            .await
            .status,
        204
    );
    assert_eq!(
        app.admin("DELETE", "/api/v1/groups/data-team", None)
            .await
            .status,
        404
    );
    assert_eq!(
        app.admin("GET", "/api/v1/groups", None).await.body,
        json!([])
    );
}

#[tokio::test]
async fn a_connectors_changes_are_recorded_without_its_config() {
    let app = app().await;
    let put = async |kind: &str, name: &str, secret: &str| {
        let config = json!({ "clientID": "abc", "clientSecret": secret, "orgs": ["acme-org"] });
        app.admin(
            "PUT",
            "/api/v1/connectors/gitlab",
            Some(json!({ "type": kind, "name": name, "config": config })),
        )
        .await
    };
    assert_eq!(
        put("gitlab", "GitLab", "first-client-secret").await.status,
        200
    );
    assert_eq!(
        put("gitlab", "GitLab", "second-client-secret").await.status,
        200
    );
    assert_eq!(put("oidc", "Ours", "third-client-secret").await.status, 200);
    let gone = app.admin("DELETE", "/api/v1/connectors/gitlab", None).await;
    assert_eq!(gone.status, 204);

    let gitlab = json!({ "id": "gitlab", "type": "gitlab", "name": "GitLab" });
    let ours = json!({ "id": "gitlab", "type": "oidc", "name": "Ours" });
    let created = app.events("connector.created").await;
    let updated = app.events("connector.updated").await;
    let deleted = app.events("connector.deleted").await;
    assert_eq!((created.len(), updated.len(), deleted.len()), (1, 2, 1));
    assert_eq!(
        (&created[0].before, &created[0].after),
        (&None, &Some(gitlab.clone()))
    );
    // Only the client secret is new: the states are alike, and the row says
    // that the config was replaced.
    assert_eq!(
        (&updated[0].before, &updated[0].after),
        (&Some(gitlab.clone()), &Some(gitlab.clone()))
    );
    assert_eq!(updated[0].detail(), json!({ "config_replaced": true }));
    assert_eq!(
        (&updated[1].before, &updated[1].after),
        (&Some(gitlab), &Some(ours.clone()))
    );
    assert_eq!(
        (&deleted[0].before, &deleted[0].after),
        (&Some(ours), &None)
    );
    for row in created.iter().chain(&updated).chain(&deleted) {
        assert_eq!(row.actor_id, Some(app.owner));
        assert_eq!(row.credential_kind.as_deref(), Some("session"));
        assert_eq!(row.target_kind.as_deref(), Some("connector"));
        assert_eq!(row.target_id.as_deref(), Some("gitlab"));
        for of_config in ["client-secret", "clientID", "acme-org"] {
            assert!(!row.text.contains(of_config), "{}", row.text);
        }
    }

    // Dex can't say what is there: nothing changes, and nothing is written.
    let n = app.audit_rows().await.len();
    app.dex
        .fail_grpc(Some(DexError::Unavailable("gRPC Internal".into())));
    assert_eq!(put("gitlab", "GitLab", "x").await.status, 503);
    let down = app.admin("DELETE", "/api/v1/connectors/gitlab", None).await;
    assert_eq!(down.status, 503);
    app.dex.fail_grpc(None);
    let missing = app.admin("DELETE", "/api/v1/connectors/gitlab", None).await;
    assert_eq!(missing.status, 404);
    let refused = put("keystone", "x", "x").await;
    assert_eq!(refused.status, 422);
    assert_eq!(app.audit_rows().await.len(), n);
}

/// `app` with someone signed in through `id`, a connector that is there.
async fn someone_through(app: &TestApp, id: &str) -> Uuid {
    let path = format!("/api/v1/connectors/{id}");
    let body = json!({ "type": "oidc", "name": id, "config": {} });
    let saved = app.admin("PUT", &path, Some(body)).await;
    assert_eq!(saved.status, 200, "{}", saved.text);
    let (user, _) = app.sign_in(&format!("{id}@example.com"), &["eng"]).await;
    sqlx::query("update users set dex_connector = $2 where id = $1")
        .bind(user)
        .bind(id)
        .execute(app.store.pool())
        .await
        .unwrap();
    user
}

/// Whoever asks for a change and hangs up once Dex has it leaves its record
/// and all it entails.
#[tokio::test]
async fn a_connector_changed_by_someone_who_hangs_up_is_recorded() {
    let app = app().await;
    let kim = someone_through(&app, "old").await;
    app.dex.stall_after_changes(Duration::from_millis(500));
    let config = json!({ "clientSecret": "x" });
    let body = json!({ "type": "oidc", "name": "New", "config": config });
    let changes = [
        ("PUT", "new", Some(body), "connector.created"),
        ("DELETE", "old", None, "connector.deleted"),
    ];
    for (method, id, body, event) in changes {
        let path = format!("/api/v1/connectors/{id}");
        let changed = async {
            while app.dex.has_connector(id) != (method == "PUT") {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            reply = app.admin(method, &path, body) => panic!("{method}: {}", reply.text),
            () = changed => {}
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let rows: Vec<_> = app.events(event).await;
            if let Some(row) = rows.iter().find(|r| r.target_id.as_deref() == Some(id)) {
                assert_eq!(row.outcome, "success");
                assert_eq!(row.actor_id, Some(app.owner));
                break;
            }
            assert!(Instant::now() < deadline, "no {event}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.events("session.ended").await.is_empty() {
        assert!(Instant::now() < deadline, "the session wasn't ended");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let ended = app.events("session.ended").await;
    assert_eq!(ended[0].target_id, Some(kim.to_string()));
}

/// Dex makes the change and doesn't answer in time: what is known is
/// recorded, and nobody's sessions end for a deletion that may not have been.
#[tokio::test]
async fn a_connector_change_dex_never_answers_is_recorded_as_unknown() {
    let app = app().await;
    someone_through(&app, "was").await;
    let gone = someone_through(&app, "gone").await;
    let n = app.audit_rows().await.len();
    app.dex
        .stall_after_changes(sekisho_auth::dex::DEX_TIMEOUT + Duration::from_secs(5));
    let put = |id: &str| {
        let body = json!({ "type": "oidc", "name": "Now", "config": { "clientSecret": "x" } });
        let path = format!("/api/v1/connectors/{id}");
        let app = &app;
        async move { app.admin("PUT", &path, Some(body)).await }
    };
    let (created, updated, deleted) = tokio::join!(
        put("made"),
        put("was"),
        app.admin("DELETE", "/api/v1/connectors/gone", None)
    );
    for reply in [created, updated, deleted] {
        assert_eq!(reply.status, 503, "{}", reply.text);
    }
    let state = |id: &str, name: &str| Some(json!({ "id": id, "type": "oidc", "name": name }));
    for (event, id, before, after) in [
        ("connector.created", "made", None, state("made", "Now")),
        (
            "connector.updated",
            "was",
            state("was", "was"),
            state("was", "Now"),
        ),
        ("connector.deleted", "gone", state("gone", "gone"), None),
    ] {
        let mut rows = app.events(event).await;
        rows.retain(|row| row.target_id.as_deref() == Some(id));
        assert_eq!(rows.len(), 1, "{event}: {rows:#?}");
        assert_eq!(rows[0].outcome, "unknown");
        assert_eq!((&rows[0].before, &rows[0].after), (&before, &after));
        assert_eq!(rows[0].actor_id, Some(app.owner));
    }
    // Those three and nothing else: no session has ended.
    assert_eq!(app.audit_rows().await.len(), n + 3);

    // Dex had deleted it. Asking again ends the access of its people.
    app.dex.stall_after_changes(Duration::ZERO);
    let again = app.admin("DELETE", "/api/v1/connectors/gone", None).await;
    assert_eq!(again.status, 204, "{}", again.text);
    let ended = app.events("session.ended").await;
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0].target_id, Some(gone.to_string()));
}

/// Dex deleted the connector and Sekisho couldn't finish: a deletion of what
/// is no longer there still ends its people's access, once.
#[tokio::test]
async fn deleting_a_connector_dex_no_longer_has_ends_its_peoples_access() {
    let app = app().await;
    let kim = someone_through(&app, "gone").await;
    let lee = someone_through(&app, "kept").await;
    let id = ConnectorId::parse("gone").unwrap();
    assert!(app.dex.delete_connector(&id).await.unwrap());

    let path = "/api/v1/connectors/gone";
    // While Dex can't say whether it has the connector, nothing changes.
    app.dex
        .fail_grpc(Some(DexError::Unavailable("gRPC Internal".into())));
    assert_eq!(app.admin("DELETE", path, None).await.status, 503);
    app.dex.fail_grpc(None);
    let refused = async |user: Uuid| {
        let user = app.store.user(&user).await.unwrap();
        user.idp_refused_at.is_some()
    };
    assert!(!refused(kim).await);

    let reply = app.admin("DELETE", path, None).await;
    assert_eq!(reply.status, 204, "{}", reply.text);
    assert!(refused(kim).await);
    assert!(!refused(lee).await);
    let ended = app.events("session.ended").await;
    assert_eq!(ended.len(), 1, "{ended:#?}");
    assert_eq!(ended[0].target_id, Some(kim.to_string()));
    assert_eq!(ended[0].reason.as_deref(), Some("connector_deleted"));
    assert_eq!(ended[0].actor_id, Some(app.owner));
    let deleted = app.events("connector.deleted").await;
    assert_eq!(deleted.len(), 1, "{deleted:#?}");
    assert_eq!(deleted[0].target_id.as_deref(), Some("gone"));
    assert_eq!((&deleted[0].before, &deleted[0].after), (&None, &None));
    assert_eq!(
        deleted[0].detail(),
        json!({ "already_gone": true, "people": 1, "sessions": 1 })
    );

    // Someone with no session may still have keys: theirs are refused too.
    sqlx::query("update users set dex_connector = 'gone' where id = $1")
        .bind(lee)
        .execute(app.store.pool())
        .await
        .unwrap();
    sqlx::query("delete from sessions where user_id = $1")
        .bind(lee)
        .execute(app.store.pool())
        .await
        .unwrap();
    assert_eq!(app.admin("DELETE", path, None).await.status, 204);
    assert!(refused(lee).await);
    let deleted = app.events("connector.deleted").await;
    assert_eq!(
        deleted.last().unwrap().detail(),
        json!({ "already_gone": true, "people": 1, "sessions": 0 })
    );

    // Nobody is left: it is an unknown connector, and nothing is written.
    let n = app.audit_rows().await.len();
    assert_eq!(app.admin("DELETE", path, None).await.status, 404);
    assert_eq!(app.audit_rows().await.len(), n);
}

/// Dex's own password sign-in is no connector to delete, though local
/// accounts sign in through it.
#[tokio::test]
async fn local_sign_in_cannot_be_deleted_as_a_connector() {
    let app = app().await;
    let kim = someone_through(&app, "github").await;
    sqlx::query("update users set dex_connector = 'local' where id = $1")
        .bind(kim)
        .execute(app.store.pool())
        .await
        .unwrap();
    let reply = app.admin("DELETE", "/api/v1/connectors/local", None).await;
    assert_eq!(reply.status, 404);
    let user = app.store.user(&kim).await.unwrap();
    assert!(user.idp_refused_at.is_none());
}

/// Dex refused a change, or was never asked: nothing changed.
#[tokio::test]
async fn a_connector_change_dex_didnt_make_is_not_recorded() {
    let app = app().await;
    someone_through(&app, "gitlab").await;
    let n = app.audit_rows().await.len();
    let path = "/api/v1/connectors/gitlab";
    let body = json!({ "type": "oidc", "name": "x", "config": {} });
    for (error, put, delete) in [
        (DexError::Invalid("gRPC Unknown".into()), 422, 422),
        (DexError::Unavailable("gRPC Aborted".into()), 503, 503),
        (DexError::Unreachable("connection refused".into()), 503, 503),
    ] {
        app.dex.fail_connector_changes(Some(error));
        let reply = app.admin("PUT", path, Some(body.clone())).await;
        assert_eq!(reply.status, put, "{}", reply.text);
        assert_eq!(app.admin("DELETE", path, None).await.status, delete);
    }
    assert_eq!(app.audit_rows().await.len(), n);
}

/// A `PATCH` is one change: each field it changed is a row, and one that is
/// refused changes and records nothing.
#[tokio::test]
async fn a_persons_patch_writes_a_row_for_each_change() {
    let app = app().await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let path = format!("/api/v1/users/{ada}");
    let n = app.audit_rows().await.len();
    let both = json!({ "admin": true, "disabled": true });
    let r = app.admin("PATCH", &path, Some(both.clone())).await;
    assert_eq!(r.status, 200, "{}", r.text);
    for (event, field) in [
        ("user.admin_granted", "admin"),
        ("user.disabled", "disabled"),
    ] {
        let row = app.events(event).await.pop().expect(event);
        assert_eq!(row.actor_id, Some(app.owner));
        assert_eq!(
            row.credential_id.as_deref(),
            Some(app.session_of(app.owner).await.as_str())
        );
        assert_eq!(row.target_id, Some(ada.to_string()));
        assert_eq!(row.before.unwrap()[field], false);
        assert_eq!(row.after.unwrap()[field], true);
    }
    // The two, and the end of Ada's session.
    assert_eq!(app.audit_rows().await.len(), n + 3);
    assert_eq!(app.admin("PATCH", &path, Some(both)).await.status, 200);
    let own = format!("/api/v1/users/{}", app.owner);
    let refused = json!({ "admin": true, "disabled": true });
    assert_eq!(app.admin("PATCH", &own, Some(refused)).await.status, 409);
    assert_eq!(app.audit_rows().await.len(), n + 3);
}

#[tokio::test]
async fn connectors_api_never_returns_config() {
    let app = app().await;
    let secret = "github-client-secret-value";
    let config = json!({ "clientID": "abc", "clientSecret": secret, "redirectURI": "https://dex.test/callback" });
    let put = app
        .admin(
            "PUT",
            "/api/v1/connectors/github",
            Some(json!({ "type": "github", "name": "GitHub", "config": config })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    assert_eq!(
        put.body,
        json!({ "id": "github", "type": "github", "name": "GitHub" })
    );
    let listed = app.admin("GET", "/api/v1/connectors", None).await;
    assert_eq!(
        listed.body,
        json!([{ "id": "github", "type": "github", "name": "GitHub" }])
    );
    assert!(!listed.text.contains(secret) && !put.text.contains(secret));

    for (id, kind, config, wrong) in [
        ("local", "github", json!({}), "id"),
        ("Git-Hub", "github", json!({}), "id"),
        ("keystone", "keystone", json!({}), "type"),
        // Release 1 has no SAML (D123): Dex v2.46.1 can't refresh a SAML sign-in.
        ("corp-saml", "saml", json!({}), "type"),
        ("github", "github", json!("not an object"), "config"),
    ] {
        let r = app
            .admin(
                "PUT",
                &format!("/api/v1/connectors/{id}"),
                Some(json!({ "type": kind, "name": "x", "config": config })),
            )
            .await;
        assert_eq!(
            (r.status, field(&r)),
            (422, &json!(wrong)),
            "{id} {kind}: {}",
            r.text
        );
    }

    // The owner signed in through GitHub: deleting it would end their own
    // session, so another admin has to.
    let own = app.admin("DELETE", "/api/v1/connectors/github", None).await;
    assert_eq!(
        (own.status, &own.body["error"]),
        (409, &json!("conflict")),
        "{}",
        own.text
    );
    let sign_in = sekisho_store::SignIn {
        subject: "gitlab|kim".into(),
        email: "kim@example.com".into(),
        name: "Kim".into(),
        groups: vec![ADMIN_GROUP.into()],
        connector_id: "gitlab".into(),
        connector_user_id: "kim".into(),
    };
    let kim = match app
        .store
        .sign_in(&sign_in, time::OffsetDateTime::now_utc())
        .await
        .unwrap()
    {
        sekisho_store::SignInOutcome::User(user) => user.id,
        other => panic!("{other:?}"),
    };
    // Through GitLab, her group isn't one SEKISHO_ADMIN_GROUPS names (D124).
    app.store
        .set_admin(
            &kim,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (kim_token, _) =
        sekisho_testkit::people::session_token(&app.store, &app.sb, ISSUER, kim).await;

    // Deleting it ends the sessions of the people who signed in through it.
    let (_, ada_token) = app.sign_in("ada@example.com", &["eng"]).await;
    assert_eq!(
        app.by(&kim_token, "DELETE", "/api/v1/connectors/github", None)
            .await
            .status,
        204
    );
    for token in [&ada_token, &app.token] {
        assert_eq!(app.until_status(token, "/api/v1/me", 401).await.status, 401);
    }
    assert_eq!(
        app.by(&kim_token, "GET", "/api/v1/me", None).await.status,
        200
    );
    assert_eq!(
        app.by(&kim_token, "DELETE", "/api/v1/connectors/github", None)
            .await
            .status,
        404
    );

    app.dex
        .fail_grpc(Some(DexError::Unavailable("gRPC Internal".into())));
    let down = app.by(&kim_token, "GET", "/api/v1/connectors", None).await;
    assert_eq!(down.status, 503);
}

#[tokio::test]
async fn users_api_disables_and_ends_sessions() {
    let app = app().await;
    let (ada, ada_token) = app.sign_in("ada@example.com", &["eng"]).await;
    let (_, ops_token) = app.sign_in("ops@example.com", &[ADMIN_GROUP]).await;
    let users = app.admin("GET", "/api/v1/users", None).await;
    assert_eq!(users.body.as_array().unwrap().len(), 3, "{}", users.text);
    let one = app
        .admin("GET", &format!("/api/v1/users/{ada}"), None)
        .await;
    for field in [
        "id",
        "email",
        "name",
        "local",
        "admin",
        "admin_by_group",
        "groups",
        "connector",
        "disabled",
        "disabled_at",
        "idp_refused_at",
        "last_sign_in_at",
        "created_at",
    ] {
        assert!(one.body.get(field).is_some(), "{field}: {}", one.text);
    }
    assert_eq!(
        (&one.body["connector"], &one.body["admin"]),
        (&json!("github"), &json!(false))
    );
    let ops = app.by(&ops_token, "GET", "/api/v1/me", None).await;
    let ops_user = app
        .admin(
            "GET",
            &format!("/api/v1/users/{}", ops.body["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(
        (&ops_user.body["admin"], &ops_user.body["admin_by_group"]),
        (&json!(false), &json!(true))
    );

    let off = app
        .admin(
            "PATCH",
            &format!("/api/v1/users/{ada}"),
            Some(json!({ "disabled": true })),
        )
        .await;
    assert_eq!(
        (off.status, &off.body["disabled"]),
        (200, &json!(true)),
        "{}",
        off.text
    );
    assert_eq!(
        app.by(&ada_token, "GET", "/api/v1/me", None).await.status,
        401
    );
    // Enabled again, the person signs in again: the old session stays ended.
    let on = app
        .admin(
            "PATCH",
            &format!("/api/v1/users/{ada}"),
            Some(json!({ "disabled": false })),
        )
        .await;
    assert_eq!(on.body["disabled"], false);
    assert_eq!(
        app.until_status(&ada_token, "/api/v1/me", 401).await.status,
        401
    );
    assert_eq!(
        app.admin(
            "GET",
            &format!("/api/v1/users/{}", Uuid::from_u128(7)),
            None
        )
        .await
        .status,
        404
    );
    let unknown_field = app
        .admin(
            "PATCH",
            &format!("/api/v1/users/{ada}"),
            Some(json!({ "email": "x@y.z" })),
        )
        .await;
    assert_eq!(unknown_field.status, 400);
}

#[tokio::test]
async fn signing_key_rotation_on_demand() {
    let app = app().await;
    let keys = |r: &Reply| r.body["keys"].as_array().unwrap().len();
    let before = app.call("GET", "/oauth/jwks", None, None).await;
    assert_eq!(keys(&before), 1);
    let (_, ada_token) = app.sign_in("ada@example.com", &[]).await;
    assert_eq!(
        app.by(&ada_token, "POST", "/api/v1/signing-keys/rotate", None)
            .await
            .status,
        403
    );
    assert_eq!(
        app.admin("POST", "/api/v1/signing-keys/rotate", None)
            .await
            .status,
        204
    );
    // The new key is published before it signs; tokens of the old one work.
    let after = app.call("GET", "/oauth/jwks", None, None).await;
    assert_eq!(keys(&after), 2, "{}", after.text);
    assert_eq!(app.admin("GET", "/api/v1/users", None).await.status, 200);
}

#[tokio::test]
async fn sign_in_waits_for_dex_registration() {
    let dex = FakeDex::new();
    dex.fail_grpc(Some(DexError::Unreachable("gRPC call timed out".into())));
    let app = app_with(dex.clone()).await;
    let authorize = "/oauth/authorize?response_type=code&client_id=sekisho-cli\
                     &redirect_uri=http%3A%2F%2F127.0.0.1%3A9%2Fcb\
                     &code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM\
                     &code_challenge_method=S256";
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(app.call("GET", authorize, None, None).await.status, 503);
    let device = app
        .http
        .post(format!("{}/oauth/device_authorization", app.base))
        .form(&[("client_id", "sekisho-cli")])
        .send()
        .await
        .unwrap();
    assert_eq!(device.status().as_u16(), 503);
    // Metadata and the signing keys are there meanwhile.
    assert_eq!(
        app.call("GET", "/.well-known/oauth-authorization-server", None, None)
            .await
            .status,
        200
    );

    dex.fail_grpc(None);
    app.eventually(Duration::from_secs(5), "registered with Dex", || {
        app.state.dex_ready()
    })
    .await;
    assert_eq!(app.call("GET", authorize, None, None).await.status, 302);
}

#[tokio::test]
async fn users_api_leaves_agents_out() {
    let app = app().await;
    let before = app.admin("GET", "/api/v1/users", None).await;
    let people = before.body.as_array().unwrap().len();
    let agent = app
        .store
        .create_agent(
            &sekisho_core::names::AgentName::parse("bot").unwrap(),
            "",
            app.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // Agents aren't people: not listed, and not found as one to read, change
    // or offboard.
    let after = app.admin("GET", "/api/v1/users", None).await;
    assert_eq!(
        after.body.as_array().unwrap().len(),
        people,
        "{}",
        after.text
    );
    let one = format!("/api/v1/users/{}", agent.id);
    for (method, path, body) in [
        ("GET", one.clone(), None),
        ("PATCH", one.clone(), Some(json!({ "admin": true }))),
        ("PATCH", one.clone(), Some(json!({ "disabled": true }))),
        (
            "POST",
            format!("{one}/offboard"),
            Some(json!({ "new_owner": null })),
        ),
    ] {
        let r = app.admin(method, &path, body).await;
        assert_eq!(r.status, 404, "{method} {path}: {}", r.text);
    }
    let user = app.store.user(&agent.id).await.unwrap();
    assert!(user.agent && !user.admin && user.disabled_at.is_none());
}

/// D336: a key an agent owns shows the agent's name where a person's shows an
/// email, and who made it; offboarding the person revokes it and names who
/// else Runs and Manages the agent.
#[tokio::test]
async fn an_agents_keys_show_its_name_and_creator_and_offboarding_revokes_them() {
    use sekisho_core::agents::{AgentLevel, Subject};
    use sekisho_core::names::{AgentName, EnvName, GroupName};

    let app = app().await;
    app.provider_and_model().await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let (bob, _) = app.sign_in("bob@example.com", &["eng"]).await;
    let name = AgentName::parse("report-bot").unwrap();
    let agent = app
        .store
        .create_agent(&name, "", app.owner, &AuditContext::system())
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    app.store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    app.store
        .add_member(&bots, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    let put = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "access_groups": ["github/eng", "bots"] })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    let (key, token) = app
        .store
        .create_agent_key(
            &name,
            &EnvName::parse("team-a").unwrap(),
            ada,
            "nightly",
            time::OffsetDateTime::now_utc() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    for (level, who) in [
        (AgentLevel::Run, ada),
        (AgentLevel::Run, bob),
        (AgentLevel::Manage, ada),
    ] {
        app.store
            .grant_access(
                &name,
                level,
                &Subject::User(who),
                app.owner,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }

    let listed = app
        .admin("GET", "/api/v1/environments/team-a/keys", None)
        .await;
    assert_eq!(listed.status, 200, "{}", listed.text);
    let entry = &listed.body[0];
    assert_eq!(
        (
            &entry["owner"],
            &entry["owner_email"],
            &entry["agent"],
            &entry["creator"],
            &entry["creator_email"],
            &entry["personal_connections"],
        ),
        (
            &json!(agent.id),
            &json!(null),
            &json!("report-bot"),
            &json!(ada),
            &json!("ada@example.com"),
            &json!(false),
        ),
        "{}",
        listed.text
    );
    // Nothing of the secret, and no email of the agent's (it has none).
    assert!(!listed.text.contains(token.splitn(3, '_').nth(2).unwrap()));

    let done = app
        .admin(
            "POST",
            &format!("/api/v1/users/{ada}/offboard"),
            Some(json!({})),
        )
        .await;
    assert_eq!(done.status, 200, "{}", done.text);
    assert_eq!(
        done.body["revoked_agent_keys"],
        json!([{ "key": key.id.to_string(), "agent": "report-bot" }]),
        "{}",
        done.text
    );
    assert_eq!(
        done.body["agents"],
        json!([{
            "agent": "report-bot",
            "run": [{ "user": bob }],
            "manage": [],
            "admins_only": false,
        }]),
        "{}",
        done.text
    );
    let after = app
        .admin("GET", "/api/v1/environments/team-a/keys", None)
        .await;
    assert_eq!(after.body[0]["state"], "revoked", "{}", after.text);
}

/// D336: the server judges an agent's key by its creator too: the machines'
/// routes refuse it and the key list calls it `invalid`, as the gateway does.
#[tokio::test]
async fn an_agent_key_follows_its_creators_standing_in_the_server_too() {
    use sekisho_core::agents::{AgentLevel, Subject};
    use sekisho_core::names::{AgentName, EnvName};

    let app = app().await;
    app.provider_and_model().await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let name = AgentName::parse("report-bot").unwrap();
    let agent = app
        .store
        .create_agent(&name, "", app.owner, &AuditContext::system())
        .await
        .unwrap();
    let bots = sekisho_core::names::GroupName::parse("bots").unwrap();
    app.store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    app.store
        .add_member(&bots, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    let put = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "access_groups": ["github/eng", "bots"] })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    app.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(ada),
            app.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (key, token) = app
        .store
        .create_agent_key(
            &name,
            &EnvName::parse("team-a").unwrap(),
            ada,
            "nightly",
            time::OffsetDateTime::now_utc() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let state = || async {
        let listed = app
            .admin("GET", "/api/v1/environments/team-a/keys", None)
            .await;
        assert_eq!(listed.body[0]["id"], key.id.to_string());
        listed.body[0]["state"].clone()
    };
    let spend = || async { app.by(&token, "GET", "/api/v1/me/spend", None).await.status };

    assert_eq!((spend().await, state().await), (200, json!("active")));
    // The creator loses Run: refused, and the list says so.
    app.store
        .revoke_access(
            &name,
            AgentLevel::Run,
            &Subject::User(ada),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!((spend().await, state().await), (401, json!("invalid")));
    app.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(ada),
            app.owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!((spend().await, state().await), (200, json!("active")));
    // The creator is disabled.
    app.store
        .set_disabled(
            &ada,
            true,
            time::OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!((spend().await, state().await), (401, json!("invalid")));
    app.store
        .set_disabled(
            &ada,
            false,
            time::OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!((spend().await, state().await), (200, json!("active")));
    // The creator may no longer use the environment (the agent still can).
    let put = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "access_groups": ["bots"] })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    assert_eq!((spend().await, state().await), (401, json!("invalid")));
    // An admin creator needs no grant.
    let put = app
        .admin(
            "PUT",
            "/api/v1/environments/team-a",
            Some(json!({ "access_groups": ["github/eng", "bots"] })),
        )
        .await;
    assert_eq!(put.status, 200, "{}", put.text);
    let (root, _) = app.sign_in("root@example.com", &["eng"]).await;
    app.store
        .set_admin(
            &root,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (_, root_token) = app
        .store
        .create_agent_key(
            &name,
            &EnvName::parse("team-a").unwrap(),
            root,
            "by-admin",
            time::OffsetDateTime::now_utc() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let by_admin = app.by(&root_token, "GET", "/api/v1/me/spend", None).await;
    assert_eq!(by_admin.status, 200, "{}", by_admin.text);
}

/// Whoever ends someone's session is the record's actor, with the session
/// they did it from; the person whose session it was is its target.
#[tokio::test]
async fn sessions_admins_end_name_the_admin_and_the_person() {
    let app = app().await;
    let session = app.session_of(app.owner).await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let (bo, _) = app.sign_in("bo@example.com", &["eng"]).await;
    let made = app
        .admin(
            "POST",
            "/api/v1/local-accounts",
            Some(json!({ "email": "lee@example.com", "name": "Lee" })),
        )
        .await;
    let lee: Uuid = made.body["user"]["id"].as_str().unwrap().parse().unwrap();
    sekisho_testkit::people::session_token(&app.store, &app.sb, ISSUER, lee).await;
    let ended = [
        ("disabled", ada, "ada@example.com"),
        ("offboarded", bo, "bo@example.com"),
        ("password_reset", lee, "lee@example.com"),
    ];
    let mut sessions = Vec::new();
    for (_, user, _) in ended {
        sessions.push(app.session_of(user).await);
    }
    for (method, path, body) in [
        (
            "PATCH",
            format!("/api/v1/users/{ada}"),
            Some(json!({ "disabled": true })),
        ),
        (
            "POST",
            format!("/api/v1/users/{bo}/offboard"),
            Some(json!({})),
        ),
        ("POST", format!("/api/v1/local-accounts/{lee}/reset"), None),
    ] {
        let r = app.admin(method, &path, body).await;
        assert_eq!(r.status, 200, "{path}: {}", r.text);
    }

    let rows = app.events("session.ended").await;
    assert_eq!(rows.len(), 3, "{rows:#?}");
    for ((row, (reason, user, email)), theirs) in rows.iter().zip(ended).zip(&sessions) {
        assert_eq!(row.reason.as_deref(), Some(reason));
        assert_eq!(row.actor_kind, "person");
        assert_eq!(row.actor_id, Some(app.owner));
        assert_eq!(row.actor_name.as_deref(), Some("admin@example.com"));
        assert_eq!(row.credential_kind.as_deref(), Some("session"));
        assert_eq!(row.credential_id.as_ref(), Some(&session));
        assert_eq!(row.client_address.as_deref(), Some("127.0.0.1"));
        assert_eq!(row.target_kind.as_deref(), Some("person"));
        assert_eq!(row.target_id, Some(user.to_string()));
        assert_eq!(row.target_name.as_deref(), Some(email));
        assert!(row.details.contains(theirs), "{}", row.details);
    }

    // A session whose time is up is ended for nobody.
    let later = time::OffsetDateTime::now_utc() + time::Duration::days(8);
    app.store.ensure_partitions(later).await.unwrap();
    app.store
        .end_expired_sessions(later, &AuditContext::system())
        .await
        .unwrap();
    let rows = app.events("session.ended").await;
    assert_eq!(rows.len(), 4, "{rows:#?}");
    let expired = rows.last().unwrap();
    assert_eq!(expired.reason.as_deref(), Some("absolute_limit"));
    assert_eq!(expired.actor_kind, "system");
    assert_eq!(expired.credential_id, None);
    assert_eq!(expired.target_id, Some(app.owner.to_string()));
}

/// Moves the end of `user`'s session to a second ago.
async fn time_is_up(app: &TestApp, user: Uuid) {
    sqlx::query(
        "update sessions set absolute_expires_at = now() - interval '1 second' \
         where user_id = $1",
    )
    .bind(user)
    .execute(app.store.pool())
    .await
    .unwrap();
}

/// Waits until the audit says that the sessions of `users`, and no other,
/// ended at their limit.
async fn ended_at_their_limit(app: &TestApp, users: &[Uuid]) {
    let start = Instant::now();
    loop {
        let rows = app.events("session.ended").await;
        if rows.len() >= users.len() {
            for (row, user) in rows.iter().zip(users) {
                assert_eq!(row.reason.as_deref(), Some("absolute_limit"));
                assert_eq!(row.actor_kind, "system");
                assert_eq!(row.target_id, Some(user.to_string()));
            }
            assert_eq!(rows.len(), users.len(), "{rows:#?}");
            return;
        }
        let waited = start.elapsed();
        assert!(waited < Duration::from_secs(5), "{} ended", rows.len());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// With no refresh and no purge: at the start of `serve`, and at each tick
/// after it, also after one that failed.
#[tokio::test]
async fn sessions_past_their_end_are_ended_by_themselves() {
    let app = app().await;
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    let (bo, _) = app.sign_in("bo@example.com", &["eng"]).await;
    let (cy, _) = app.sign_in("cy@example.com", &["eng"]).await;
    let start = |every| start_session_ends((*app.store).clone(), every);

    time_is_up(&app, ada).await;
    let hourly = start(Duration::from_secs(3600));
    ended_at_their_limit(&app, &[ada]).await;
    hourly.abort();

    let often = start(Duration::from_millis(50));
    time_is_up(&app, bo).await;
    ended_at_their_limit(&app, &[ada, bo]).await;

    let rename = async |from: &str, to: &str| {
        let sql = format!("alter table {from} rename to {to}");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(app.store.pool())
            .await
            .unwrap();
    };
    rename("sessions", "away").await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    rename("away", "sessions").await;
    time_is_up(&app, cy).await;
    ended_at_their_limit(&app, &[ada, bo, cy]).await;
    often.abort();
}

#[tokio::test]
async fn deleting_a_connector_ends_its_sessions_as_that_admin() {
    let app = app().await;
    let saved = app
        .admin(
            "PUT",
            "/api/v1/connectors/gitlab",
            Some(json!({ "type": "gitlab", "name": "GitLab", "config": {} })),
        )
        .await;
    assert_eq!(saved.status, 200, "{}", saved.text);
    let (ada, _) = app.sign_in("ada@example.com", &["eng"]).await;
    sqlx::query("update users set dex_connector = 'gitlab' where id = $1")
        .bind(ada)
        .execute(app.store.pool())
        .await
        .unwrap();
    let gone = app.admin("DELETE", "/api/v1/connectors/gitlab", None).await;
    assert_eq!(gone.status, 204, "{}", gone.text);
    let rows = app.events("session.ended").await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].reason.as_deref(), Some("connector_deleted"));
    assert_eq!(rows[0].actor_id, Some(app.owner));
    assert_eq!(rows[0].target_id, Some(ada.to_string()));
}
