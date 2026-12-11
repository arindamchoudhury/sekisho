"""Minors, RED: old sign-in records are purged."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-store/tests/sign_in_state.rs', [
    ('''#[tokio::test]
async fn install_settings_are_made_once() {''', '''/// Sessions that ended or went idle, and setup links used or expired, are
/// kept for a week, then purged; so are expired authorisation requests,
/// codes and device codes.
#[tokio::test]
async fn old_sign_in_records_are_purged() {
    let (store, _) = common::store().await;
    let user = |email: &'static str| {
        let store = store.clone();
        async move { store.create_local_user(email, "").await.unwrap().id }
    };
    let ada = user("ada@example.com").await;
    let t = t0();
    let (live, _) = store.create_session(ada, CLI, t).await.unwrap();
    let (ended_recently, _) = store.create_session(ada, CLI, t).await.unwrap();
    store
        .end_session(&ended_recently.id, "logout", t - Duration::days(6))
        .await
        .unwrap();
    let (ended_long_ago, _) = store.create_session(ada, CLI, t).await.unwrap();
    store
        .end_session(&ended_long_ago.id, "logout", t - Duration::days(8))
        .await
        .unwrap();
    // Idle since 38 days ago: 30 days for the idle limit, then a week.
    let (idle, _) = store
        .create_session(ada, CLI, t - Duration::days(38))
        .await
        .unwrap();

    let (fresh_link, _) = store
        .create_setup_link(user("bob@example.com").await, false, t)
        .await
        .unwrap();
    let (expired_link, _) = store
        .create_setup_link(user("cy@example.com").await, false, t - Duration::days(15))
        .await
        .unwrap();
    let (used_link, _) = store
        .create_setup_link(user("di@example.com").await, false, t - Duration::days(9))
        .await
        .unwrap();
    store
        .claim_setup_link(&used_link, t - Duration::days(8))
        .await
        .unwrap()
        .expect("unused")
        .use_up(t - Duration::days(8))
        .await
        .unwrap();

    store.purge_sign_in_records(t).await.unwrap();

    let sessions: BTreeSet<Uuid> = sqlx::query_scalar("select id from sessions")
        .fetch_all(store.pool())
        .await
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(sessions, [live.id, ended_recently.id].into());
    assert!(!sessions.contains(&idle.id) && !sessions.contains(&ended_long_ago.id));
    let links: Vec<Vec<u8>> = sqlx::query_scalar("select token_sha256 from setup_links")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert_eq!(links, [hash_secret(&fresh_link).to_vec()]);
    let _ = expired_link;
}

#[tokio::test]
async fn install_settings_are_made_once() {'''),
])
print('ok')
