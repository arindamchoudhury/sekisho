//! `sekisho token --as` and the token `sekisho run --as` sends (D342),
//! against Sekisho's real server on a loopback port: a Run holder gets a
//! token for one agent in one environment, everyone else the same refusal,
//! and the token works where the agent's rules say and nowhere else.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::Request;
use axum::http::header;
use common::{Harness, server};
use sekisho_cli::act_as::{self, exchange};
use sekisho_cli::commands::{ActAs, Context, token_as};
use sekisho_cli::config::{Dirs, ServerUrl, Vars};
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_cli::endpoint_token::for_endpoint;
use sekisho_cli::output::{CliError, Exit};
use sekisho_cli::run::{self, TokenFn};
use sekisho_cli::server::Server;
use sekisho_cli::token::Sources;
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::delegated_token::{self, DelegatedClaims};
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_store::EnvironmentSpec;
use sekisho_testkit::people::{person, session_token};
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

/// A person signed in to the harness: the folders the CLI uses and its
/// store, holding their session.
struct Signed {
    user: Uuid,
    session: Uuid,
    access: String,
    store: MemoryStore,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
    vars: Vars,
}

impl Signed {
    fn context(&self) -> Context<'_> {
        Context {
            vars: self.vars.clone(),
            dirs: Dirs::at(self.config.path().to_owned()),
            store: &self.store,
            folder: self.folder.path().to_owned(),
            home: self.folder.path().join("home"),
            sekisho: "sekisho".into(),
            now: OffsetDateTime::now_utc(),
        }
    }

    /// Installs `envs` in this folder, as `sekisho use` does.
    fn install(&self, envs: &[&str]) {
        let environments: serde_json::Map<String, Value> = envs
            .iter()
            .map(|e| {
                (
                    (*e).to_owned(),
                    json!({"revision": "r", "order": 0, "entries": [], "tools": {}}),
                )
            })
            .collect();
        let lock: sekisho_cli::install::lock::Lock = serde_json::from_value(json!({
            "version": 1,
            "environments": environments,
            "models": {},
        }))
        .unwrap();
        let key = sekisho_cli::install::lock::LockKey::load_or_create(self.config.path()).unwrap();
        std::fs::create_dir_all(self.folder.path().join(".sekisho")).unwrap();
        std::fs::write(
            self.folder.path().join(".sekisho/lock.json"),
            lock.signed_bytes(&key),
        )
        .unwrap();
    }

    fn server(&self, h: &Harness) -> Server {
        let _ = self;
        Server::new(ServerUrl::parse(&h.base).unwrap()).unwrap()
    }
}

async fn sign_in(h: &Harness, email: &str, groups: &[&str]) -> Signed {
    let user = person(&h.store, email, groups).await;
    let (access, session) = session_token(&h.store, &h.sb, &h.base, user).await;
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
    let config = tempfile::tempdir().unwrap();
    let vars = Vars::from_pairs(&[
        ("SEKISHO_URL", &h.base),
        ("SEKISHO_CONFIG_DIR", config.path().to_str().unwrap()),
    ]);
    Signed {
        user,
        session,
        access,
        store,
        config,
        folder: tempfile::tempdir().unwrap(),
        vars,
    }
}

/// The agent `bot` (in `bots`), and the environments `pay` and `ops`, which
/// `eng` and `bots` may use. Ada holds Run on `bot`; Carol only Call.
async fn world(h: &Harness, owner: Uuid) -> Uuid {
    let agent = h
        .store
        .create_agent(
            &AgentName::parse("bot").unwrap(),
            "Writes reports",
            owner,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let group = GroupName::parse("bots").unwrap();
    let _ = h.store.create_group(&group, &AuditContext::system()).await;
    h.store
        .add_member(&group, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    for name in ["pay", "ops"] {
        let mut spec = EnvironmentSpec::new(EnvName::parse(name).unwrap());
        spec.access_groups = vec!["github/eng".into(), "bots".into()];
        spec.owner = Some(owner);
        h.store
            .upsert_environment(spec, owner, &AuditContext::system())
            .await
            .unwrap();
    }
    agent.id
}

async fn give(h: &Harness, level: AgentLevel, who: Uuid, by: Uuid) {
    h.store
        .grant_access(
            &AgentName::parse("bot").unwrap(),
            level,
            &Subject::User(who),
            by,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    h.cache.reload(&h.store).await.unwrap();
}

fn claims(h: &Harness, token: &str) -> DelegatedClaims {
    delegated_token::verify(
        token,
        |kid| h.cache.public_key(kid),
        &h.base,
        &h.base,
        OffsetDateTime::now_utc(),
        None,
    )
    .unwrap()
}

fn act(env: Option<&str>) -> ActAs {
    ActAs {
        agent: "bot".into(),
        env: env.map(str::to_owned),
    }
}

#[tokio::test]
async fn a_run_holder_gets_the_agents_token_for_the_current_environment() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    let bot = world(&h, ada.user).await;
    give(&h, AgentLevel::Run, ada.user, ada.user).await;

    // No `--env`: the one environment installed here.
    ada.install(&["pay"]);
    let printed = token_as(&ada.context(), &act(None)).await.unwrap();
    assert_eq!(printed.lines().count(), 1, "only the token on stdout");
    let token = printed.trim_end();
    assert!(delegated_token::is_delegated(token));
    let c = claims(&h, token);
    assert_eq!(
        (c.sub, c.act.sub, c.sid),
        (
            bot.to_string(),
            ada.user.to_string(),
            ada.session.to_string()
        )
    );
    assert_eq!(c.env, "pay");
    let left = c.exp - OffsetDateTime::now_utc().unix_timestamp();
    assert!((3000..=3600).contains(&left), "{left}");

    // `--env` says which, installed or not.
    let ops = token_as(&ada.context(), &act(Some("ops"))).await.unwrap();
    assert_eq!(claims(&h, ops.trim_end()).env, "ops");

    // It is no key to Sekisho's API, nor the person's own token.
    assert_eq!(h.me_status(token).await, 401);
    assert_eq!(h.me_status(&ada.access).await, 200);
    let d = act_as::exchange(&ada.server(&h), &ada.access, "bot", "pay")
        .await
        .unwrap();
    assert!(!format!("{d:?}").contains(d.secret()));
}

#[tokio::test]
async fn without_env_it_needs_one_environment_to_mean() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada.user).await;
    give(&h, AgentLevel::Run, ada.user, ada.user).await;

    let none = token_as(&ada.context(), &act(None)).await.unwrap_err();
    assert_eq!(none.exit, Exit::Usage, "{none:?}");
    assert!(
        none.hint.as_deref().unwrap_or("").contains("--env"),
        "{none:?}"
    );

    ada.install(&["pay", "ops"]);
    let two = token_as(&ada.context(), &act(None)).await.unwrap_err();
    assert_eq!(two.exit, Exit::Usage, "{two:?}");
    assert!(
        two.hint.as_deref().unwrap_or("").contains("--env"),
        "{two:?}"
    );
}

#[tokio::test]
async fn a_stranger_a_call_only_holder_and_an_unknown_agent_get_the_same_refusal() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    let carol = sign_in(&h, "carol@example.com", &["eng"]).await;
    let bob = sign_in(&h, "bob@example.com", &["eng"]).await;
    world(&h, ada.user).await;
    give(&h, AgentLevel::Run, ada.user, ada.user).await;
    give(&h, AgentLevel::Call, carol.user, ada.user).await;

    let stranger = token_as(&bob.context(), &act(Some("pay")))
        .await
        .unwrap_err();
    let call_only = token_as(&carol.context(), &act(Some("pay")))
        .await
        .unwrap_err();
    let missing = token_as(
        &ada.context(),
        &ActAs {
            agent: "no-such-agent".into(),
            env: Some("pay".into()),
        },
    )
    .await
    .unwrap_err();
    for refused in [&stranger, &call_only, &missing] {
        assert_eq!(refused.exit, Exit::Refused, "{refused:?}");
        assert_eq!(refused.message, stranger.message);
    }
    assert!(
        stranger.message.starts_with("Sekisho answered 400"),
        "{}",
        stranger.message
    );
    assert!(!stranger.message.contains("bot"), "{}", stranger.message);

    // An environment the person may not use is refused the same way.
    let hr = {
        let mut spec = EnvironmentSpec::new(EnvName::parse("hr").unwrap());
        spec.access_groups = vec!["github/sales".into()];
        spec.owner = Some(ada.user);
        h.store
            .upsert_environment(spec, ada.user, &AuditContext::system())
            .await
            .unwrap();
        h.cache.reload(&h.store).await.unwrap();
        token_as(&ada.context(), &act(Some("hr")))
            .await
            .unwrap_err()
    };
    assert_eq!(hr.message, stranger.message);

    // A name that isn't one is the command line's mistake.
    let odd = token_as(
        &ada.context(),
        &ActAs {
            agent: "Not A Name".into(),
            env: Some("pay".into()),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(odd.exit, Exit::Usage, "{odd:?}");
}

#[tokio::test]
async fn no_session_or_an_ended_one_is_not_signed_in_and_a_key_cannot_act() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada.user).await;
    give(&h, AgentLevel::Run, ada.user, ada.user).await;

    let nobody = Signed {
        store: MemoryStore::default(),
        config: tempfile::tempdir().unwrap(),
        folder: tempfile::tempdir().unwrap(),
        access: String::new(),
        ..sign_in(&h, "dan@example.com", &["eng"]).await
    };
    let none = token_as(&nobody.context(), &act(Some("pay")))
        .await
        .unwrap_err();
    assert_eq!(none.exit, Exit::NotSignedIn, "{none:?}");

    let mut keyed = ada.context();
    keyed.vars = Vars::from_pairs(&[
        ("SEKISHO_URL", &h.base),
        ("SEKISHO_KEY", "sek_x_secret"),
        ("SEKISHO_CONFIG_DIR", ada.config.path().to_str().unwrap()),
    ]);
    let keyed = token_as(&keyed, &act(Some("pay"))).await.unwrap_err();
    assert_eq!(keyed.exit, Exit::NotSignedIn, "{keyed:?}");

    h.store
        .end_session(
            &ada.session,
            "revoked",
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let ended = token_as(&ada.context(), &act(Some("pay")))
        .await
        .unwrap_err();
    assert_eq!(ended.exit, Exit::NotSignedIn, "{ended:?}");
}

#[tokio::test]
async fn a_token_that_is_already_an_agents_is_no_subject_for_another() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada.user).await;
    give(&h, AgentLevel::Run, ada.user, ada.user).await;
    let server = ada.server(&h);
    let first = exchange(&server, &ada.access, "bot", "pay").await.unwrap();
    // The CLI won't ask, and Sekisho wouldn't answer if it did.
    let again = exchange(&server, first.secret(), "bot", "pay")
        .await
        .unwrap_err();
    assert_eq!(again.exit, Exit::Usage, "{again:?}");
    let raw = server
        .post_form::<Value>(
            "/oauth/token",
            &[
                (
                    "grant_type",
                    "urn:ietf:params:oauth:grant-type:token-exchange",
                ),
                ("client_id", sekisho_cli::login::CLIENT_ID),
                ("subject_token", first.secret()),
                (
                    "subject_token_type",
                    "urn:ietf:params:oauth:token-type:access_token",
                ),
                ("agent", "bot"),
                ("environment", "pay"),
            ],
        )
        .await
        .unwrap_err();
    assert!(raw.status().is_some_and(|s| s >= 400), "{raw:?}");
}

#[tokio::test]
async fn the_runs_tokens_are_the_agents_and_stay_for_the_hour() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada.user).await;
    give(&h, AgentLevel::Run, ada.user, ada.user).await;

    let access = ada.access.clone();
    let sessions: TokenFn = Arc::new(move || {
        let access = access.clone();
        Box::pin(async move { Ok::<_, CliError>(access) })
    });
    let tokens = act_as::token_fn(ada.server(&h), sessions, "bot".into(), "pay".into());
    let first = tokens().await.unwrap();
    assert!(delegated_token::is_delegated(&first));
    // From memory, not another exchange: the same token.
    assert_eq!(tokens().await.unwrap(), first);

    // A gateway that records what the tool's requests carry once the proxy
    // has swapped its credential.
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let recorded = Arc::clone(&seen);
    let app = Router::new().fallback(move |req: Request| {
        let recorded = Arc::clone(&recorded);
        async move {
            let auth = req
                .headers()
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            recorded.lock().unwrap().push(auth);
            "{}"
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gateways: BTreeMap<String, ServerUrl> = [(
        "pay".to_owned(),
        ServerUrl::parse(&format!("{origin}/env/pay")).unwrap(),
    )]
    .into();
    let proxy = run::start(gateways, tokens, None).await.unwrap();
    let answer = reqwest::Client::new()
        .post(format!("{}/env/pay/v1/messages", proxy.url()))
        .bearer_auth(proxy.secret())
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    assert_eq!(seen.lock().unwrap().as_slice(), [format!("Bearer {first}")]);
    // The environment the token isn't for isn't served at all.
    let other = reqwest::Client::new()
        .post(format!("{}/env/ops/v1/messages", proxy.url()))
        .bearer_auth(proxy.secret())
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), 404);
    proxy.stop().await;
}

#[tokio::test]
async fn a_run_that_may_no_longer_act_is_refused_with_sekishos_words() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada.user).await;

    // Never held Run: the run ends before the tool starts.
    let access = ada.access.clone();
    let sessions: TokenFn = Arc::new(move || {
        let access = access.clone();
        Box::pin(async move { Ok::<_, CliError>(access) })
    });
    let tokens = act_as::token_fn(ada.server(&h), sessions, "bot".into(), "pay".into());
    let refused = tokens().await.unwrap_err();
    assert_eq!(refused.exit, Exit::Refused, "{refused:?}");
    assert!(
        refused.message.starts_with("Sekisho answered 400"),
        "{refused:?}"
    );
}

#[tokio::test]
async fn sekisho_mcp_inside_a_run_sends_the_agents_token_as_it_is() {
    let h = server().await;
    let ada = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada.user).await;
    give(&h, AgentLevel::Run, ada.user, ada.user).await;
    let server = ada.server(&h);
    let delegated = exchange(&server, &ada.access, "bot", "pay").await.unwrap();

    // The proxy hands out the agent's token; the CLI in the run holds only it.
    let store = MemoryStore::default();
    store
        .save(
            ServerUrl::parse(&h.base).unwrap().key(),
            &Tokens {
                access: delegated.secret().to_owned(),
                access_expires_at: delegated.expires_at,
                refresh: "never-used".into(),
            },
        )
        .unwrap();
    let lock = tempfile::tempdir().unwrap().keep().join("refresh.lock");
    let endpoint = ServerUrl::parse(&format!("{}/env/pay/mcp", h.base)).unwrap();
    let sent = for_endpoint(&server, &store, &Sources::default(), &lock, &endpoint)
        .await
        .unwrap();
    assert_eq!(sent.secret(), delegated.secret());
    let ends = sent.expires_at.unwrap();
    assert!(
        (ends - delegated.expires_at).whole_seconds().abs() <= 5,
        "{ends}"
    );
}
