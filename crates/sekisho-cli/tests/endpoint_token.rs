//! The token `sekisho mcp` sends (D281), from Sekisho's real server on a
//! loopback port: the CLI's session token exchanged for one endpoint, an
//! environment key as it is, and what each refusal becomes.

mod common;

use common::server;
use sekisho_cli::config::ServerUrl;
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_cli::endpoint_token::for_endpoint;
use sekisho_cli::output::Exit;
use sekisho_cli::server::Server;
use sekisho_cli::token::Sources;
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_store::EnvironmentSpec;
use sekisho_testkit::people::{person, session_token};
use time::OffsetDateTime;

#[tokio::test]
async fn the_session_token_is_exchanged_for_one_endpoint_and_refusals_say_why() {
    let h = server().await;
    let ada = person(&h.store, "ada@example.com", &["eng"]).await;
    for (name, group) in [("pay", "github/eng"), ("hr", "github/sales")] {
        let mut spec = EnvironmentSpec::new(EnvName::parse(name).unwrap());
        spec.access_groups = vec![group.into()];
        spec.owner = Some(ada);
        h.store
            .upsert_environment(spec, ada, &AuditContext::system())
            .await
            .unwrap();
    }
    let (access, sid) = session_token(&h.store, &h.sb, &h.base, ada).await;
    let store = MemoryStore::default();
    store
        .save(
            ServerUrl::parse(&h.base).unwrap().key(),
            &Tokens {
                access: access.clone(),
                access_expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
                refresh: "never-used".into(),
            },
        )
        .unwrap();
    let sekisho = Server::new(ServerUrl::parse(&h.base).unwrap()).unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let lock = tmp.path().join("refresh.lock");
    let endpoint = |env: &str| ServerUrl::parse(&format!("{}/env/{env}/mcp", h.base)).unwrap();
    let none = Sources::default();

    let token = for_endpoint(&sekisho, &store, &none, &lock, &endpoint("pay"))
        .await
        .unwrap();
    assert_ne!(token.secret(), access);
    let expires = token.expires_at.unwrap();
    let left = expires - OffsetDateTime::now_utc();
    assert!(
        left <= time::Duration::hours(1) && left > time::Duration::minutes(55),
        "{left}"
    );
    // It works on that endpoint alone: not on Sekisho's API.
    assert_eq!(h.me_status(token.secret()).await, 401);
    assert_eq!(h.me_status(&access).await, 200);
    assert!(!format!("{token:?}").contains(token.secret()));

    let refused = for_endpoint(&sekisho, &store, &none, &lock, &endpoint("hr"))
        .await
        .unwrap_err();
    assert_ne!(refused.exit, Exit::NotSignedIn);
    assert!(
        refused.message.contains("no longer be allowed"),
        "{}",
        refused.message
    );

    // An environment key is sent as it is: nothing is asked.
    let key = Sources {
        key: Some("sek_x_secret".into()),
        run: None,
    };
    let as_is = for_endpoint(&sekisho, &store, &key, &lock, &endpoint("hr"))
        .await
        .unwrap();
    assert_eq!((as_is.secret(), as_is.expires_at), ("sek_x_secret", None));

    // The session ended: sign in again.
    h.store
        .end_session(
            &sid,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let ended = for_endpoint(&sekisho, &store, &none, &lock, &endpoint("pay"))
        .await
        .unwrap_err();
    assert_eq!(ended.exit, Exit::NotSignedIn, "{}", ended.message);
}
