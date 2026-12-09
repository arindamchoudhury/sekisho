//! A store with one environment of mock servers, and a person.

// Each test binary uses part of it.
#![allow(dead_code)]

use std::sync::Arc;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, SignIn};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_mcp::McpState;
use sekisho_mcp::flow::{self, Answer, Started};
use sekisho_outbound::{Outbound, OwnAddresses};
use sekisho_store::{
    ConnectionKey, EnvironmentSpec, FoundEntry, NewSource, SyncFound, SyncOutcome, SyncRecord,
};
use sekisho_testkit::upstream_oauth::OAuth;
use sekisho_testkit::{TestStore, mcp_server, upstream_oauth};
use time::OffsetDateTime;
use url::Url;
use uuid::Uuid;

pub struct World {
    pub store: TestStore,
    pub sb: SecretBox,
    pub state: McpState,
    pub user: Uuid,
    pub mock: String,
    pub oauth: OAuth,
    pub http: reqwest::Client,
}

fn entry(name: &str, url: String, change: &dyn Fn(&mut McpServerSpec)) -> CheckedEntry {
    let mut spec = McpServerSpec {
        description: format!("The {name} server."),
        runtime: McpRuntime::Remote { url },
        config: Vec::new(),
        tool_preview: Vec::new(),
        unsupported_tools: Vec::new(),
        static_oauth: false,
        oauth_scopes: None,
        sign_in: SignIn::Oauth,
        instructions: Default::default(),
    };
    change(&mut spec);
    CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::McpServer(spec),
        files: Vec::new(),
    }
}

/// The mock MCP servers with their authorization server.
pub async fn mock() -> (String, OAuth) {
    let oauth = OAuth::default();
    let app = mcp_server::router(oauth.clone()).merge(upstream_oauth::router(oauth.clone()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, oauth)
}

pub type Server<'a> = (&'a str, String, &'a dyn Fn(&mut McpServerSpec));

/// `servers` at their URLs, in the environment `dev`.
pub async fn world(servers: Vec<Server<'_>>, allow_private: bool) -> World {
    let (mock, oauth) = mock().await;
    let (store, sb) = sekisho_testkit::store().await;
    let user = sekisho_testkit::people::person(&store, "ada@example.com", &["eng"]).await;
    let source = SourceName::parse("tools").unwrap();
    store
        .add_source(
            &sb,
            NewSource {
                name: source.clone(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/tools.git", false).unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: allow_private,
            },
            user,
        )
        .await
        .unwrap();
    let entries: Vec<CheckedEntry> = servers
        .iter()
        .map(|(name, path, change)| {
            let url = if path.starts_with("http") {
                path.clone()
            } else {
                format!("{mock}{path}")
            };
            entry(name, url, *change)
        })
        .collect();
    let now = OffsetDateTime::now_utc();
    store
        .record_sync(
            &sb,
            &source,
            SyncRecord {
                settings_at: None,
                commit: Some("c1".into()),
                started_at: now,
                finished_at: now,
                outcome: SyncOutcome::Ok(SyncFound {
                    entries: entries.into_iter().map(FoundEntry::from_checked).collect(),
                    refused: Vec::new(),
                    warnings: Vec::new(),
                    vmcps: Vec::new(),
                    environments: serde_json::Value::Null,
                }),
            },
            now + time::Duration::hours(1),
        )
        .await
        .unwrap();
    let uses = servers
        .iter()
        .map(|(name, ..)| McpServerUse {
            server: EntryRef::parse(name).unwrap(),
            tools: None,
            scopes: None,
        })
        .collect();
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                mcp_servers: uses,
                ..EnvironmentSpec::new(EnvName::parse("dev").unwrap())
            },
            user,
        )
        .await
        .unwrap();
    let state = McpState::new(
        (*store).clone(),
        sb.clone(),
        Outbound::new(true),
        Url::parse("http://sekisho.test").unwrap(),
        Arc::new(OwnAddresses::default()),
    );
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    World {
        store,
        sb,
        state,
        user,
        mock,
        oauth,
        http,
    }
}

pub fn env() -> EnvName {
    EnvName::parse("dev").unwrap()
}

impl World {
    /// The source's next commit with `servers`, applied, and `uses` of them
    /// in the environment.
    pub async fn resync(&self, servers: &[(&str, String)], uses: &[&str]) {
        let source = SourceName::parse("tools").unwrap();
        let entries = servers
            .iter()
            .map(|(name, url)| {
                FoundEntry::from_checked(entry(name, format!("{}{url}", self.mock), &|_| {}))
            })
            .collect();
        let now = OffsetDateTime::now_utc();
        self.store
            .record_sync(
                &self.sb,
                &source,
                SyncRecord {
                    settings_at: None,
                    commit: Some(Uuid::new_v4().to_string()),
                    started_at: now,
                    finished_at: now,
                    outcome: SyncOutcome::Ok(SyncFound {
                        entries,
                        refused: Vec::new(),
                        warnings: Vec::new(),
                        vmcps: Vec::new(),
                        environments: serde_json::Value::Null,
                    }),
                },
                now + time::Duration::hours(1),
            )
            .await
            .unwrap();
        self.store.apply_source(&source, now).await.unwrap();
        self.set_servers(uses).await;
    }

    pub async fn set_servers(&self, uses: &[&str]) {
        let mcp_servers = uses
            .iter()
            .map(|name| McpServerUse {
                server: EntryRef::parse(name).unwrap(),
                tools: None,
                scopes: None,
            })
            .collect();
        self.store
            .upsert_environment(
                EnvironmentSpec {
                    access_groups: vec!["github/eng".into()],
                    mcp_servers,
                    ..EnvironmentSpec::new(env())
                },
                self.user,
            )
            .await
            .unwrap();
    }

    /// A link, used as a signed-in browser would, up to the server's answer.
    pub async fn authorize(&self, target: &str) -> (Started, Answer) {
        let (url, _) = sekisho_mcp::connect_link(&self.state, self.user, &env(), target, None)
            .await
            .unwrap();
        self.authorize_url(&url).await
    }

    /// A link somebody was given, used the same way, and finished.
    pub async fn connect_url(&self, url: &Url) {
        let (started, answer) = self.authorize_url(url).await;
        flow::finish(&self.state, &answer, Some(&started.browser))
            .await
            .unwrap();
    }

    pub async fn authorize_url(&self, url: &Url) -> (Started, Answer) {
        let token = url.path().rsplit('/').next().unwrap().to_owned();
        let sha = sekisho_core::keys::hash_secret(&token);
        let now = OffsetDateTime::now_utc();
        let link = self
            .store
            .use_connect_link_hash(&sha, now)
            .await
            .unwrap()
            .unwrap();
        let started = flow::start(&self.state, &link, sha, None).await.unwrap();
        let answer = self.follow(&started.location).await;
        (started, answer)
    }

    /// What the authorization server redirects back with.
    pub async fn follow(&self, location: &Url) -> Answer {
        let response = self.http.get(location.clone()).send().await.unwrap();
        assert_eq!(response.status(), 302, "{location}");
        let back = Url::parse(response.headers()["location"].to_str().unwrap()).unwrap();
        let get = |name: &str| {
            back.query_pairs()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.into_owned())
        };
        Answer {
            state: get("state").unwrap(),
            code: get("code"),
            error: get("error"),
            iss: get("iss"),
        }
    }

    pub async fn connect(&self, target: &str) {
        let (started, answer) = self.authorize(target).await;
        flow::finish(&self.state, &answer, Some(&started.browser))
            .await
            .unwrap();
    }

    pub async fn key(&self, target: &str) -> ConnectionKey {
        let env = self.store.get_environment(&env()).await.unwrap().id;
        let server = self
            .store
            .env_servers(&[env])
            .await
            .unwrap()
            .remove(&env)
            .unwrap()
            .unwrap()
            .into_iter()
            .find(|s| s.target == target)
            .unwrap();
        ConnectionKey {
            user: self.user,
            entry: server.entry_id,
            url: server.url,
            cap: server.cap,
        }
    }

    pub async fn control(&self, body: serde_json::Value) {
        let url = format!("{}/upstream-oauth/control", self.mock);
        self.http.post(url).json(&body).send().await.unwrap();
    }
}
