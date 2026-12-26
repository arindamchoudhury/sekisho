mod common;

use sekisho_core::audit::AuditContext;
use sekisho_store::{McpSettings, RefreshCheck, Store};
use time::{Duration, OffsetDateTime};

async fn there(store: &Store, id: &str) -> bool {
    store.oauth_client(id).await.unwrap().is_some()
}

#[tokio::test]
async fn a_registered_client_is_found_by_its_random_id() {
    let (store, _) = common::store().await;
    let now = OffsetDateTime::now_utc();
    let uris = vec!["http://localhost/cb".to_owned()];
    let first = store
        .register_oauth_client("Tool", &uris, now, &AuditContext::system())
        .await
        .unwrap();
    let second = store
        .register_oauth_client("Tool", &uris, now, &AuditContext::system())
        .await
        .unwrap();
    assert_ne!(first, second);
    let found = store.oauth_client(&first).await.unwrap().unwrap();
    assert_eq!((found.name.as_str(), found.redirect_uris), ("Tool", uris));
    assert!(!there(&store, "other").await);
}

#[tokio::test]
async fn unused_clients_go_after_a_day_and_used_ones_30_days_after_their_last_session() {
    let (store, _) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let t = OffsetDateTime::now_utc();
    let uris = vec!["http://localhost/cb".to_owned()];
    let unused = store
        .register_oauth_client("A", &uris, t, &AuditContext::system())
        .await
        .unwrap();
    let used = store
        .register_oauth_client("B", &uris, t, &AuditContext::system())
        .await
        .unwrap();
    let (_, token) = store
        .create_session(ada, &used, t, &AuditContext::system())
        .await
        .unwrap();

    let system = AuditContext::system();
    let purge = |at| store.purge_sign_in_records(at, &system);
    purge(t + Duration::hours(23)).await.unwrap();
    assert!(there(&store, &unused).await);
    purge(t + Duration::hours(25)).await.unwrap();
    assert!(!there(&store, &unused).await);
    assert!(there(&store, &used).await);

    // A refresh counts as use.
    let later = t + Duration::days(20);
    let RefreshCheck::Live(mut lock) = store
        .begin_refresh(&token, &used, later, &AuditContext::system())
        .await
        .unwrap()
    else {
        panic!("the session is live");
    };
    lock.rotate(later).await.unwrap();
    lock.commit().await.unwrap();
    purge(later + Duration::days(29)).await.unwrap();
    assert!(there(&store, &used).await);
    purge(later + Duration::days(31)).await.unwrap();
    assert!(!there(&store, &used).await);
}

#[tokio::test]
async fn mcp_settings_have_defaults_and_are_replaced_whole() {
    let (store, _) = common::store().await;
    let defaults = store.mcp_settings().await.unwrap();
    assert_eq!(defaults, McpSettings::default());
    assert!(defaults.dynamic_registration);
    assert!(defaults.allowed_redirect_hosts.is_empty());
    assert_eq!(defaults.metadata_document_hosts, None);
    let changed = McpSettings {
        allowed_redirect_hosts: vec!["ide.example.com".to_owned()],
        metadata_document_hosts: Some(Vec::new()),
        dynamic_registration: false,
    };
    store
        .set_mcp_settings(&changed, OffsetDateTime::now_utc(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(store.mcp_settings().await.unwrap(), changed);
}
