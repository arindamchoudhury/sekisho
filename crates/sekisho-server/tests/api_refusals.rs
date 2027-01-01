//! The admin API's refusals are recorded (D354, D359): a credential that
//! doesn't authenticate is `auth.refused`, a signed-in caller's 403 is
//! `access.refused`. No row holds what was presented (D357).

mod common;

use common::*;
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_testkit::audit::AuditRow;
use sekisho_testkit::keys::in_a_month;
use serde_json::json;

fn absent(rows: &[AuditRow], secrets: &[&str]) {
    for row in rows {
        for secret in secrets {
            assert!(!row.text.contains(secret), "{}", row.text);
        }
    }
}

#[tokio::test]
async fn a_non_admins_403_is_recorded() {
    let app = app().await;
    let (mia, token) = app.sign_in("mia@example.com", &["eng"]).await;
    let reply = app.by(&token, "GET", "/api/v1/providers", None).await;
    assert_eq!(
        (reply.status, &reply.body["error"]),
        (403, &json!("forbidden"))
    );

    let rows = app.records_but_changes().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    let row = &rows[0];
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("not_admin"));
    assert_eq!(row.outcome, "failure");
    assert_eq!(row.actor_kind, "person");
    assert_eq!(row.actor_id, Some(mia));
    assert_eq!(row.actor_name.as_deref(), Some("mia@example.com"));
    assert_eq!(row.credential_kind.as_deref(), Some("session"));
    assert!(row.credential_id.is_some());
    assert_eq!(row.client_address.as_deref(), Some("127.0.0.1"));
    assert_eq!(row.route.as_deref(), Some("api"));
    absent(&rows, &[&token]);
}

#[tokio::test]
async fn a_presented_credential_refused_with_401_is_recorded() {
    let app = app().await;
    app.provider_and_model().await;
    assert_eq!(app.put_env("team", &["mock-model"]).await.status, 200);
    let env = EnvName::parse("team").unwrap();
    let (key, token) = app
        .store
        .create_key(&env, app.owner, "ci", in_a_month(), &AuditContext::system())
        .await
        .unwrap();
    app.store
        .revoke_key(&key.id, &AuditContext::system())
        .await
        .unwrap();

    // No credential at all is a sign-in prompt, not a refusal to record.
    let none = app.call("GET", "/api/v1/me/spend", None, None).await;
    assert_eq!(none.status, 401);
    let revoked = app.by(&token, "GET", "/api/v1/me/spend", None).await;
    assert_eq!(revoked.status, 401);
    let junk = app
        .by("junk-token-zq4711", "GET", "/api/v1/users", None)
        .await;
    assert_eq!(junk.status, 401);
    let gateway = app
        .by(
            "gateway-guess-zq4711",
            "GET",
            "/internal/gateway/config",
            None,
        )
        .await;
    assert_eq!(gateway.status, 401);

    let rows = app.records_but_changes().await;
    let seen: Vec<_> = rows
        .iter()
        .map(|r| {
            (
                r.event.as_str(),
                r.reason.as_deref().unwrap(),
                r.route.as_deref().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            ("auth.refused", "revoked", "api"),
            ("auth.refused", "invalid_token", "api"),
            ("auth.refused", "invalid_token", "internal"),
        ]
    );
    assert_eq!(rows[0].credential_kind.as_deref(), Some("key"));
    assert_eq!(rows[0].credential_id.as_deref(), Some(key.id.as_str()));
    assert_eq!(rows[0].actor_id, Some(app.owner));
    assert_eq!(rows[1].actor_kind, "anonymous");
    let secret = token.splitn(3, '_').nth(2).unwrap();
    absent(&rows, &[&token, secret, "zq4711"]);
}

/// A 403 a handler gives (a level on an agent the caller lacks) is recorded
/// too.
#[tokio::test]
async fn a_handlers_403_is_recorded() {
    let app = app().await;
    let (mia, token) = app.sign_in("mia@example.com", &["eng"]).await;
    let made = app
        .admin(
            "POST",
            "/api/v1/agents",
            Some(json!({"name": "report-bot"})),
        )
        .await;
    assert_eq!(made.status, 201, "{}", made.text);
    let given = app
        .admin(
            "PUT",
            "/api/v1/agents/report-bot/access/call",
            Some(json!({"user": mia})),
        )
        .await;
    assert_eq!(given.status, 204, "{}", given.text);
    let refused = app
        .by(
            &token,
            "PATCH",
            "/api/v1/agents/report-bot",
            Some(json!({"description": "mine"})),
        )
        .await;
    assert_eq!(refused.status, 403, "{}", refused.text);

    let rows = app.records_but_changes().await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].event, "access.refused");
    assert_eq!(rows[0].reason.as_deref(), Some("forbidden"));
    assert_eq!(rows[0].actor_id, Some(mia));
    // What was refused is not a change.
    assert!(app.events("agent.updated").await.is_empty());
}
