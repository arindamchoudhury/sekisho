"""Minors, RED: path-inserted discovery, and 429 for bootstrap guesses while
one is being checked."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-auth/tests/oauth.rs', [
    ('''#[tokio::test]
async fn jwks_publishes_the_signing_keys() {''', '''/// With a path in `SEKISHO_PUBLIC_URL`, the metadata is also where RFC 8414
/// section 3.1 puts it: the issuer's path after the well-known name.
#[tokio::test]
async fn metadata_is_found_for_an_issuer_with_a_path() {
    let t = setup().await;
    let mut state = t.state.clone();
    state.public_url = url::Url::parse("https://example.test/sekisho").unwrap();
    let app = sekisho_auth::router(state);
    let get = |uri: &'static str| {
        let app = app.clone();
        async move {
            let request = axum::http::Request::get(uri)
                .body(axum::body::Body::empty())
                .unwrap();
            app.oneshot(request).await.unwrap()
        }
    };
    let found = get("/.well-known/oauth-authorization-server/sekisho").await;
    assert_eq!(found.status(), StatusCode::OK);
    let body = axum::body::to_bytes(found.into_body(), 1 << 16).await.unwrap();
    let metadata: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(metadata["issuer"], "https://example.test/sekisho");
    assert_eq!(
        metadata["token_endpoint"],
        "https://example.test/sekisho/oauth/token"
    );
    assert_eq!(
        get("/.well-known/oauth-authorization-server").await.status(),
        StatusCode::OK
    );
    for elsewhere in [
        "/.well-known/oauth-authorization-server/other",
        "/.well-known/oauth-authorization-server/sekisho/more",
    ] {
        assert_eq!(get(elsewhere).await.status(), StatusCode::NOT_FOUND, "{elsewhere}");
    }
    // An issuer without a path has no path-inserted form.
    assert_eq!(
        t.get("/.well-known/oauth-authorization-server/sekisho")
            .await
            .status,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn jwks_publishes_the_signing_keys() {'''),
])

s = open('crates/sekisho-auth/tests/local.rs', encoding='utf-8').read()
start = s.index('#[tokio::test]\nasync fn wrong_bootstrap_tokens_wait_their_turn() {')
end = s.index('#[tokio::test]\nasync fn a_setup_link_sets_the_password_in_dex_once() {')
s = s[:start] + '''/// One bootstrap token is checked at a time, and a wrong one keeps the
/// check busy for a second. A try while one is being checked is answered
/// 429 at once, so parallel guesses gain nothing and wait on nothing.
#[tokio::test]
async fn bootstrap_guesses_are_refused_while_one_is_checked() {
    let t = setup().await;
    let started = Instant::now();
    let email = "root@example.com";
    let replies = tokio::join!(
        first_admin(&t, "guess one", email, PASSWORD, PASSWORD),
        first_admin(&t, "guess two", email, PASSWORD, PASSWORD),
        first_admin(&t, "guess three", email, PASSWORD, PASSWORD),
    );
    let replies = [replies.0, replies.1, replies.2];
    let mut statuses: Vec<u16> = replies.iter().map(|r| r.status.as_u16()).collect();
    statuses.sort();
    assert_eq!(statuses, [401, 429, 429]);
    for busy in replies.iter().filter(|r| r.status == StatusCode::TOO_MANY_REQUESTS) {
        assert_eq!(busy.header(header::RETRY_AFTER), Some("1"));
        assert_page(busy, "busy setup page");
    }
    let took = started.elapsed();
    assert!(
        took < StdDuration::from_secs(2),
        "the guesses took {took:?}"
    );
    assert!(took >= StdDuration::from_secs(1), "a wrong token took {took:?}");
}

''' + s[end:]
open('crates/sekisho-auth/tests/local.rs', 'w', encoding='utf-8', newline='\n').write(s)
print('ok')
