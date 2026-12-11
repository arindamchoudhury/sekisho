"""Minors: path-inserted discovery, and 429 for bootstrap guesses while one
is being checked."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-auth/src/lib.rs', [
    ('''        .route(
            "/.well-known/oauth-authorization-server",
            get(oauth::metadata),
        )''', '''        .route(
            "/.well-known/oauth-authorization-server",
            get(oauth::metadata),
        )
        .route(
            "/.well-known/oauth-authorization-server/{*path}",
            get(oauth::metadata_at_path),
        )'''),
])

edit('crates/sekisho-auth/src/oauth.rs', [
    ('use axum::http::{HeaderMap, HeaderValue, StatusCode, header};',
     'use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};'),
    ('''pub(crate) async fn metadata(State(state): State<AuthState>) -> Response {''',
     '''/// The metadata where RFC 8414 section 3.1 puts it for an issuer with a
/// path, `/.well-known/oauth-authorization-server/<path>`; nothing for any
/// other path, or for an issuer without one.
pub(crate) async fn metadata_at_path(State(state): State<AuthState>, uri: Uri) -> Response {
    let path = state.public_url.path().trim_end_matches('/');
    if path.is_empty() || uri.path() != format!("/.well-known/oauth-authorization-server{path}") {
        return StatusCode::NOT_FOUND.into_response();
    }
    metadata(State(state)).await
}

pub(crate) async fn metadata(State(state): State<AuthState>) -> Response {'''),
])

edit('crates/sekisho-auth/src/local.rs', [
    ('use axum::http::{HeaderMap, StatusCode};', 'use axum::http::{HeaderMap, HeaderValue, StatusCode, header};'),
    ('''/// How long a wrong bootstrap token holds the queue.
const WRONG_TOKEN_DELAY: Duration = Duration::from_secs(1);

/// Bootstrap tokens are checked one at a time, and a wrong one keeps the
/// next waiting a second, so parallel guesses gain nothing.
static BOOTSTRAP_TURNS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());''',
     '''/// How long a wrong bootstrap token keeps the check busy.
const WRONG_TOKEN_DELAY: Duration = Duration::from_secs(1);

/// Bootstrap tokens are checked one at a time, and a wrong one keeps the
/// check busy for a second. A try while one is being checked is answered
/// 429 at once, so parallel guesses gain nothing and nobody queues behind a
/// flood of them.
static BOOTSTRAP_CHECK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());'''),
    ('''        let _turn = BOOTSTRAP_TURNS.lock().await;''', '''        let Ok(_checking) = BOOTSTRAP_CHECK.try_lock() else {
            let mut busy = form(
                StatusCode::TOO_MANY_REQUESTS,
                "Another try is being checked. Try again in a second.",
            );
            busy.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("1"));
            return busy;
        };'''),
])
print('ok')
