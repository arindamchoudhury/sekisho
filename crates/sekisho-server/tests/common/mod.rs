//! Sekisho's server on a real listener: a throwaway store, a Dex in memory,
//! and session tokens for the people the tests sign in.

#![allow(dead_code)]

pub mod audit;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use reqwest::header::HeaderMap;
use sekisho_core::audit::AuditContext;
use sekisho_core::secret_box::SecretBox;
use sekisho_gateway::{HookTargets, RenderOptions};
use sekisho_hooks::cache::AuthCache;
use sekisho_server::app::{AppState, Settings, register_with_dex, service, start_publisher};
use sekisho_server::catalog::CatalogSettings;
use sekisho_testkit::keys::in_a_month_text;
use sekisho_testkit::people::{person, session_token};
use sekisho_testkit::proxy::Proxy;
use sekisho_testkit::{FakeDex, TestStore};
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

pub const BOOTSTRAP: &str = "bootstrap-token-0123456789";
pub const GATEWAY: &str = "gateway-token-0123456789";
pub const ISSUER: &str = "https://sekisho.test";
/// The Sekisho group `SEKISHO_ADMIN_GROUPS` names in these tests. It also
/// names GitHub's group of that name, `github/sekisho-admins` (people sign in
/// through GitHub here).
pub const ADMIN_GROUP: &str = "sekisho-admins";
/// The same for `SEKISHO_AUDITOR_GROUPS`.
pub const AUDITOR_GROUP: &str = "sekisho-auditors";

/// The source of the API's router, which tests read so that a new route is in
/// them by itself.
pub const ROUTER: &str = include_str!("../../src/api/mod.rs");
const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];

/// One method of one path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Route {
    /// The variable that holds its router, such as `admin`.
    pub router: String,
    pub method: String,
    pub path: String,
}

impl Route {
    /// The path with something in the place of each parameter.
    pub fn filled(&self) -> String {
        let parts = self.path.split('/').map(|part| match part {
            _ if part.starts_with('{') => "x",
            _ => part,
        });
        parts.collect::<Vec<_>>().join("/")
    }
}

/// The text from an opening parenthesis' inside to its closing one, with
/// parentheses in string literals skipped.
pub fn inside(text: &str) -> &str {
    let (mut depth, mut quoted, mut escaped) = (1, false, false);
    for (at, c) in text.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => {
                depth -= 1;
                if depth == 0 {
                    return &text[..at];
                }
            }
            _ => {}
        }
    }
    panic!("a route without an end: {}", &text[..80.min(text.len())]);
}

/// Every route of a router's source, each in the router begun last before it.
pub fn routes(source: &str) -> BTreeSet<Route> {
    let mut routes = BTreeSet::new();
    for (at, call) in source.match_indices(".route(") {
        let begun = source[..at].rsplit_once("= Router::new()");
        let router = begun.and_then(|(before, _)| before.rsplit("let ").next());
        let router = router.expect("a route is in a router").trim();
        let route = inside(&source[at + call.len()..]);
        let path = route.split('"').nth(1).expect("a route has a path");
        let handlers = &route[route.find(path).unwrap() + path.len()..];
        // `post(…)` alone or `.post(…)` chained. `x::post(` and `my_post(`
        // could be either a route's method or something else, so they fail.
        let mut read = 0;
        for method in METHODS {
            let call = format!("{method}(");
            for (at, _) in handlers.match_indices(&call) {
                let before = handlers[..at].chars().next_back();
                let part = before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == ':');
                assert!(!part, "{path}: write `{call}` by its own name");
                read += 1;
                routes.insert(Route {
                    router: router.to_owned(),
                    method: method.to_uppercase(),
                    path: path.to_owned(),
                });
            }
        }
        for other in [
            "any(",
            "on(",
            "head(",
            "options(",
            "trace(",
            "connect(",
            "_service(",
            "MethodRouter",
            "method_routing",
        ] {
            assert!(!handlers.contains(other), "{path}: unread method {other}");
        }
        assert!(read > 0, "{path}: no method is read");
    }
    routes
}

pub struct TestApp {
    pub base: String,
    pub http: reqwest::Client,
    pub store: TestStore,
    pub sb: SecretBox,
    pub dex: Arc<FakeDex>,
    pub state: AppState,
    pub audit: sekisho_store::audit::AuditWriter,
    /// An admin in the group `eng`, which `put_env` gives environments: the
    /// owner of the tests' environments, and the caller of `admin`.
    pub owner: Uuid,
    /// The owner's session token.
    pub token: String,
}

pub struct Reply {
    pub status: u16,
    pub headers: HeaderMap,
    pub body: Value,
    pub text: String,
}

pub fn settings() -> Settings {
    Settings {
        bootstrap_token: BOOTSTRAP.into(),
        gateway_token: GATEWAY.into(),
        hooks: HookTargets {
            authz_http: "sekisho:9080".into(),
            grpc: "sekisho:9081".into(),
            services: "sekisho:9082".into(),
            charge_secret: "test-charge-secret".into(),
            exchange_secret: "test-exchange-secret".into(),
        },
        render: RenderOptions::default(),
        long_poll: Duration::from_secs(1),
        republish: Duration::from_millis(300),
        public_url: Url::parse(ISSUER).unwrap(),
        gateway_url: Url::parse(ISSUER).unwrap(),
        admin_groups: vec![ADMIN_GROUP.to_owned(), format!("github/{ADMIN_GROUP}")],
        auditor_groups: vec![AUDITOR_GROUP.to_owned(), format!("github/{AUDITOR_GROUP}")],
        // The tests' Git hosts, registries and agents speak plain HTTP.
        catalog: CatalogSettings {
            allow_plain_http: true,
            ..CatalogSettings::default()
        },
        access_token_lifetime: sekisho_core::session_token::ACCESS_TOKEN_LIFETIME,
        trusted_proxies: Vec::new(),
        export_stall: Duration::from_secs(30),
    }
}

/// The server, registered with a Dex that works.
pub async fn app() -> TestApp {
    app_from(settings()).await
}

/// [`app`] with these settings.
pub async fn app_from(settings: Settings) -> TestApp {
    let app = app_with_settings(FakeDex::new(), settings).await;
    app.eventually(Duration::from_secs(5), "registered with Dex", || {
        app.state.dex_ready()
    })
    .await;
    app
}

/// The server with this Dex; it registers with Dex in the background,
/// trying again every 100 ms.
pub async fn app_with(dex: Arc<FakeDex>) -> TestApp {
    app_with_settings(dex, settings()).await
}

/// [`app_with`] with these settings.
pub async fn app_with_settings(dex: Arc<FakeDex>, settings: Settings) -> TestApp {
    serve_over(dex, settings, async |store| (**store).clone()).await
}

/// [`app_from`] for the tests that read the audit: pulls and exports have what
/// was just written, and the server's pool holds `connections`.
pub async fn app_for_audit(settings: Settings, connections: u32) -> TestApp {
    serve_over(FakeDex::new(), settings, async |store| {
        let options = sekisho_store::StoreOptions {
            max_connections: connections,
        };
        sekisho_store::Store::connect(store.database_url(), options)
            .await
            .unwrap()
            .with_audit_delay(Duration::ZERO)
    })
    .await
}

/// [`app`], whose server reaches the database through a proxy.
pub async fn app_behind_proxy() -> (TestApp, Proxy) {
    let mut kept = None;
    let app = serve_over(FakeDex::new(), settings(), async |store| {
        let options = sekisho_store::StoreOptions::default();
        let (proxy, through) = Proxy::before(store, options).await;
        kept = Some(proxy);
        through
    })
    .await;
    (app, kept.unwrap())
}

/// The server over the handle of the throwaway store that `served` makes.
async fn serve_over(
    dex: Arc<FakeDex>,
    settings: Settings,
    served: impl AsyncFnOnce(&TestStore) -> sekisho_store::Store,
) -> TestApp {
    let (store, sb) = sekisho_testkit::store().await;
    let handle = served(&store).await;
    let owner = person(&store, "admin@example.com", &["eng"]).await;
    store
        .set_admin(
            &owner,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (token, _) = session_token(&store, &sb, ISSUER, owner).await;
    let cache = AuthCache::load(&store, ISSUER.to_owned(), ISSUER.to_owned())
        .await
        .unwrap();
    cache.spawn_refresh((*store).clone());
    let audit = sekisho_store::audit::AuditWriter::start((*store).clone(), 1_000).0;
    let state = AppState::new(
        handle,
        sb.clone(),
        settings,
        cache,
        dex.clone(),
        audit.clone(),
    );
    start_publisher(&state).await.unwrap();
    register_with_dex(&state, Duration::from_millis(100));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let served = state.clone();
    tokio::spawn(async move { axum::serve(listener, service(served)).await.unwrap() });
    TestApp {
        base: format!("http://{addr}"),
        http: reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap(),
        store,
        sb,
        dex,
        state,
        audit,
        owner,
        token,
    }
}

impl TestApp {
    /// The audit records written so far.
    pub async fn audit_rows(&self) -> Vec<sekisho_testkit::audit::AuditRow> {
        self.audit.flush().await;
        sekisho_testkit::audit::rows(self.store.pool()).await
    }

    /// Every record but those of the sessions the test itself opens and ends
    /// and of the changes that set it up.
    pub async fn records_but_changes(&self) -> Vec<sekisho_testkit::audit::AuditRow> {
        self.audit.flush().await;
        sekisho_testkit::audit::rows_but_changes(self.store.pool()).await
    }

    /// The records of `event`, oldest first.
    pub async fn events(&self, event: &str) -> Vec<sekisho_testkit::audit::AuditRow> {
        let mut rows = self.audit_rows().await;
        rows.retain(|row| row.event == event);
        for reason in rows.iter().filter_map(|row| row.reason.as_deref()) {
            assert!(sekisho_core::audit::REASONS.contains(&reason), "{reason}");
        }
        rows
    }

    /// The session `user` holds, their only one.
    pub async fn session_of(&self, user: Uuid) -> String {
        let id: Uuid = sqlx::query_scalar("select id from sessions where user_id = $1")
            .bind(user)
            .fetch_one(self.store.pool())
            .await
            .unwrap();
        id.to_string()
    }

    /// How many records say that a caller did something, of those saved with
    /// what they are about. The others go through the writer, which isn't
    /// flushed here: that would end the minute in which refusals are one row.
    async fn deeds(&self) -> usize {
        let mut rows = sekisho_testkit::audit::rows(self.store.pool()).await;
        rows.retain(|row| {
            let queued =
                row.event.starts_with("connector.") || row.event == "token.delegated_issued";
            row.outcome != "failure" && row.actor_kind != "system" && !queued
        });
        rows.len()
    }

    /// One request. A change that is refused must leave no record of having
    /// been made, which is checked here for every test.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<Value>,
    ) -> Reply {
        let mut req = self
            .http
            .request(method.parse().unwrap(), format!("{}{path}", self.base));
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        if let Some(body) = body {
            req = req.json(&body);
        }
        let deeds = match method {
            "GET" => None,
            _ => Some(self.deeds().await),
        };
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        let headers = resp.headers().clone();
        let text = resp.text().await.unwrap();
        if let Some(before) = deeds
            && (400..500).contains(&status)
        {
            let after = self.deeds().await;
            assert_eq!(after, before, "{method} {path}: {status}, yet recorded");
        }
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or(Value::Null)
        };
        Reply {
            status,
            headers,
            body,
            text,
        }
    }

    /// A call by the owner, an admin.
    pub async fn admin(&self, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.call(method, path, Some(&self.token), body).await
    }

    /// A call by whoever holds `token`.
    pub async fn by(&self, token: &str, method: &str, path: &str, body: Option<Value>) -> Reply {
        self.call(method, path, Some(token), body).await
    }

    /// Signs `email` in through GitHub with these groups: their user ID and
    /// a session token.
    pub async fn sign_in(&self, email: &str, groups: &[&str]) -> (Uuid, String) {
        let user = person(&self.store, email, groups).await;
        let (token, _) = session_token(&self.store, &self.sb, ISSUER, user).await;
        (user, token)
    }

    /// Waits up to `within` for `done`, checking every 20 ms.
    pub async fn eventually(&self, within: Duration, what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < within,
                "{what} not seen within {within:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Calls until the status is `status`, for changes the hooks' cache
    /// learns of from a notification.
    pub async fn until_status(&self, token: &str, path: &str, status: u16) -> Reply {
        let start = Instant::now();
        loop {
            let r = self.by(token, "GET", path, None).await;
            if r.status == status || start.elapsed() > Duration::from_secs(3) {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The newest published version, or 0. With `after`, long-polls past it.
    pub async fn version_after(&self, after: i64) -> Option<i64> {
        let r = self
            .call(
                "GET",
                &format!("/internal/gateway/config?after={after}"),
                Some(GATEWAY),
                None,
            )
            .await;
        match r.status {
            200 => Some(r.body["version"].as_i64().unwrap()),
            204 => None,
            other => panic!("unexpected {other}: {}", r.text),
        }
    }

    pub async fn latest_version(&self) -> i64 {
        self.version_after(0).await.unwrap_or(0)
    }

    /// The latest version once publishing has settled: earlier writes render
    /// in the background, so wait until a poll past the latest times out.
    pub async fn settled_version(&self) -> i64 {
        let mut latest = self.latest_version().await;
        while let Some(newer) = self.version_after(latest).await {
            latest = newer;
        }
        latest
    }

    pub async fn provider_and_model(&self) {
        let p = self
            .admin("POST", "/api/v1/providers", Some(json!({
                "name": "mock", "kind": "openai_compatible", "base_url": "http://mock:8000/v1", "api_key": "mock-secret-key",
                // `mock` doesn't resolve.
                "allow_private_network": true
            })))
            .await;
        assert_eq!(p.status, 201, "{}", p.text);
        let m = self
            .admin("POST", "/api/v1/models", Some(json!({
                "name": "mock-model", "provider": "mock", "input_price": "3", "output_price": "15"
            })))
            .await;
        assert_eq!(m.status, 201, "{}", m.text);
    }

    /// An environment for the group `eng`, owned by the owner.
    pub async fn put_env(&self, name: &str, models: &[&str]) -> Reply {
        self.admin(
            "PUT",
            &format!("/api/v1/environments/{name}"),
            Some(json!({ "models": models, "access_groups": ["github/eng"], "owner": self.owner })),
        )
        .await
    }

    /// A key for the owner in `environment`, made by the owner: the key's
    /// answer, with its token.
    pub async fn owners_key(&self, environment: &str, name: &str) -> Reply {
        let r = self
            .admin(
                "POST",
                "/api/v1/me/keys",
                Some(json!({ "environment": environment, "name": name, "expires_at": in_a_month_text() })),
            )
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
        r
    }
}
