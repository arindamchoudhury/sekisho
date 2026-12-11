"""The connector test: an admin can't delete the connector they signed in
through; another admin (signed in through GitLab) can, which ends the
sessions of everyone who came through it."""

P = 'crates/sekisho-server/tests/people.rs'
s = open(P, encoding='utf-8').read()
start = s.index('    // Deleting it ends the sessions of the people who signed in through it.')
end = s.index('#[tokio::test]\nasync fn users_api_disables_and_ends_sessions() {')
s = s[:start] + '''    // The owner signed in through GitHub: deleting it would end their own
    // session, so another admin has to.
    let own = app.admin("DELETE", "/api/v1/connectors/github", None).await;
    assert_eq!((own.status, &own.body["error"]), (409, &json!("conflict")), "{}", own.text);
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
    assert_eq!(app.by(&kim_token, "GET", "/api/v1/me", None).await.status, 200);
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

''' + s[end:]
open(P, 'w', encoding='utf-8', newline='\n').write(s)
print('test updated')
