"""Minors, RED: a reused authorisation code ends the session it issued."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-auth/tests/oauth.rs', [
    ('''    // Used twice.
    let (code, verifier) = t.code(ada()).await;
    assert_eq!(t.redeem(&code, &verifier).await.status, StatusCode::OK);
    assert_eq!(
        t.redeem(&code, &verifier).await.oauth_error(),
        invalid_grant
    );''', '''    // Used twice: the session it issued ends too (RFC 6749 section 4.1.2),
    // since the code may have been stolen.
    let (code, verifier) = t.code(ada()).await;
    let first = t.redeem(&code, &verifier).await;
    assert_eq!(first.status, StatusCode::OK);
    let first = tokens(&first);
    assert_eq!(
        t.redeem(&code, &verifier).await.oauth_error(),
        invalid_grant
    );
    assert_eq!(t.refresh(&first.refresh).await.oauth_error(), invalid_grant);
    assert_eq!(
        t.end_reason(&first.access).await.as_deref(),
        Some("code_reused")
    );'''),
])

edit('crates/sekisho-store/tests/sign_in_state.rs', [
    ('''    assert_eq!(store.take_code(&code, t).await.unwrap(), None);
    let late = store.save_code(new_code(), t).await.unwrap();''', '''    assert_eq!(store.take_code(&code, t).await.unwrap(), None);
    // The code came back before its session was recorded: recording it ends
    // the session.
    let (session, _) = store.create_session(ada, CLI, t).await.unwrap();
    assert!(
        !store
            .record_code_session(&code, session.id, t)
            .await
            .unwrap()
    );
    let reason: Option<String> =
        sqlx::query_scalar("select end_reason from sessions where id = $1")
            .bind(session.id)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(reason.as_deref(), Some("code_reused"));
    let late = store.save_code(new_code(), t).await.unwrap();'''),
])
print('ok')
