//! A store with one environment of mock servers, and a person.

// Each test binary uses part of it.
#![allow(dead_code)]

use std::sync::Arc;

use sekisho_catalog::card::check_card;
use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    A2aAgentSpec, CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, SignIn,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz};
use sekisho_hooks::cache::AuthCache;
use sekisho_mcp::McpState;
use sekisho_mcp::flow::{self, Answer, Started};
use sekisho_mcp::tools::Tools;
use sekisho_outbound::{Outbound, OwnAddresses};
use sekisho_store::{
    ConnectionKey, EnvironmentSpec, FoundEntry, NewSource, SyncFound, SyncOutcome, SyncRecord,
};
use sekisho_testkit::upstream_oauth::OAuth;
use sekisho_testkit::{TestStore, a2a_agent, mcp_server, upstream_oauth};
use serde_json::{Value, json};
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
    let app = mcp_server::router(oauth.clone())
        .merge(upstream_oauth::router(oauth.clone()))
        .merge(a2a_agent::router());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, oauth)
}

/// An agent at the mock, as a catalog entry says it.
pub struct Agent<'a> {
    pub name: &'a str,
    /// Speaks v1.0, else v0.3.
    pub v10: bool,
    pub streaming: bool,
    pub caller_identity: bool,
    pub description: String,
}

impl<'a> Agent<'a> {
    pub fn new(name: &'a str) -> Self {
        Self {
            name,
            v10: true,
            streaming: false,
            caller_identity: false,
            description: format!("The {name} agent."),
        }
    }

    pub fn v03(mut self) -> Self {
        self.v10 = false;
        self
    }

    pub fn streaming(mut self) -> Self {
        self.streaming = true;
        self
    }

    pub fn knowing_the_caller(mut self) -> Self {
        self.caller_identity = true;
        self
    }

    pub fn described(mut self, description: &str) -> Self {
        self.description = description.to_owned();
        self
    }
}

fn card_of(agent: &Agent<'_>, url: &str) -> Value {
    if agent.v10 {
        json!({
            "name": agent.name,
            "description": agent.description,
            "version": "1.0.0",
            "supportedInterfaces": [
                {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
            ],
            "capabilities": {"streaming": agent.streaming},
            "skills": [{
                "id": "forecast", "name": "Forecast",
                "description": "Says what the weather will be.", "tags": []
            }],
        })
    } else {
        json!({
            "name": agent.name,
            "description": agent.description,
            "version": "1.0.0",
            "protocolVersion": "0.3.0",
            "url": url,
            "preferredTransport": "JSONRPC",
            "capabilities": {"streaming": agent.streaming},
            "skills": [{
                "id": "forecast", "name": "Forecast",
                "description": "Says what the weather will be.", "tags": []
            }],
        })
    }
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
            &AuditContext::system(),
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
            &AuditContext::system(),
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
            &AuditContext::system(),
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

pub const ISSUER: &str = "https://sekisho.test";

pub fn env() -> EnvName {
    EnvName::parse("dev").unwrap()
}

impl World {
    /// The hooks' state, as the gateway's hooks would hold it.
    pub async fn hooks(&self) -> HooksState {
        let cache = AuthCache::load(&self.store, ISSUER.into(), ISSUER.into())
            .await
            .unwrap();
        HooksState {
            cache,
            store: (*self.store).clone(),
            clock: Arc::new(OffsetDateTime::now_utc),
            mcp: McpAuthz {
                subject_key: SubjectKey::new([7; 32]),
                gateway_url: ISSUER.into(),
            },
            a2a: A2aAuthz {
                signer: CallerSigner::new(self.sb.clone()),
            },
            audit: sekisho_store::audit::AuditWriter::start((*self.store).clone(), 1_000).0,
            trusted_proxies: Vec::new().into(),
        }
    }

    /// The tools of Sekisho's own server.
    pub async fn tools(
        &self,
        settings: sekisho_a2a::client::Settings,
        shutdown: tokio::sync::watch::Receiver<bool>,
    ) -> Tools {
        Tools::new(self.state.clone(), self.hooks().await, settings, shutdown)
    }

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
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.store
            .apply_source(&source, now, &AuditContext::system())
            .await
            .unwrap();
        self.set_servers(uses).await;
    }

    /// `agents` at the mock, in the environment next to its servers.
    pub async fn set_agents(&self, agents: &[Agent<'_>]) {
        let source = SourceName::parse("agents").unwrap();
        let _ = self
            .store
            .add_source(
                &self.sb,
                NewSource {
                    name: source.clone(),
                    kind: SourceKind::Catalog,
                    url: SourceUrl::parse("https://git.example.com/agents.git", false).unwrap(),
                    git_ref: None,
                    folder: Folder::default(),
                    username: None,
                    token: None,
                    allow_private_network: true,
                },
                self.user,
                &AuditContext::system(),
            )
            .await;
        let entries = agents
            .iter()
            .map(|agent| {
                let url = format!("{}/a2a/{}", self.mock, agent.name);
                FoundEntry::from_checked(CheckedEntry {
                    kind: EntryKind::A2aAgent,
                    name: EntryName::parse(agent.name).unwrap(),
                    path: format!("{}.yaml", agent.name),
                    spec: EntrySpec::A2aAgent(A2aAgentSpec {
                        description: agent.description.clone(),
                        url: url.clone(),
                        card_url: Some(format!("{url}/.well-known/agent-card.json")),
                        card: Some(
                            check_card(card_of(agent, &url).to_string().as_bytes()).unwrap(),
                        ),
                        caller_identity: agent.caller_identity,
                    }),
                    files: Vec::new(),
                })
            })
            .collect();
        let now = OffsetDateTime::now_utc();
        let report = self
            .store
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
                &AuditContext::system(),
            )
            .await
            .unwrap();
        assert!(report.refused.is_empty(), "{:?}", report.refused);
        let _ = self
            .store
            .apply_source(&source, now, &AuditContext::system())
            .await;
        let mut spec = self.store.get_environment(&env()).await.unwrap().spec;
        spec.a2a_agents = agents
            .iter()
            .map(|a| EntryRef::parse(a.name).unwrap())
            .collect();
        self.store
            .upsert_environment(spec, self.user, &AuditContext::system())
            .await
            .unwrap();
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
                &AuditContext::system(),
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
        flow::finish(
            &self.state,
            &answer,
            Some(&started.browser),
            &AuditContext::system(),
        )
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
        let ctx = AuditContext::system();
        let started = flow::start(&self.state, &link, sha, None, &ctx)
            .await
            .unwrap();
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
        flow::finish(
            &self.state,
            &answer,
            Some(&started.browser),
            &AuditContext::system(),
        )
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
