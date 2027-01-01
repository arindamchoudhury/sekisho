//! Agent keys at the hooks (D336, D345): an agent's key works only while the
//! person who made it still holds Run on the agent and may use the
//! environment, on every route and for every kind of change.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, LazyLock, Mutex, Once};
use std::time::Duration;

use axum::http::Request;
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::formats::ProviderKind;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::{AgentName, EnvName, GroupName, ModelName, ProviderName};
use sekisho_core::request_fields::FIELDS_HEADER;
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sekisho_core::window::{BudgetWindow, WindowKind};
use sekisho_hooks::a2a::CallerSigner;
use sekisho_hooks::authz::{A2aAuthz, HooksState, McpAuthz, ROUTE_MODEL_HEADER, router};
use sekisho_hooks::cache::AuthCache;
use sekisho_store::{BudgetScope, EnvironmentSpec, NewBudget, NewModel, NewProvider, Store};
use sekisho_testkit::TestStore;
use sekisho_testkit::keys::in_a_month;
use sekisho_testkit::people::person;
use sekisho_testkit::route_fields::ONLY_MODEL;
use serde_json::Value;
use time::OffsetDateTime;
use tokio::time::{Instant, sleep};
use tower::ServiceExt;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};
use uuid::Uuid;

const ISSUER: &str = "https://sekisho.test";
const MODEL: &str = "gpt-5";
const MODEL_PATH: &str = "/env/team/openai/v1/chat/completions";
const MCP_PATH: &str = "/env/team/mcp";
const A2A_CARD: &str = "/env/team/a2a/weather/.well-known/agent-card.json";

/// The hook's clock: a day after the real now, as in the other hook tests.
static NOW: LazyLock<OffsetDateTime> = LazyLock::new(|| {
    (OffsetDateTime::now_utc() + time::Duration::DAY)
        .replace_nanosecond(0)
        .unwrap()
});

type Fields = BTreeMap<String, String>;

/// Captures the events of target `audit` the current thread emits.
#[derive(Clone, Default)]
struct Audit {
    events: Arc<Mutex<Vec<Fields>>>,
}

struct Collect<'a>(&'a mut Fields);

impl Visit for Collect<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}

thread_local! {
    static SINK: RefCell<Option<Audit>> = const { RefCell::new(None) };
}

/// The test binary's one subscriber: it hands each `audit` event to the
/// capture of the thread that emitted it (a scoped subscriber per test loses
/// events while other tests run: `tracing` caches call sites across threads).
struct Router;

impl Subscriber for Router {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "audit"
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        SINK.with(|sink| {
            if let Some(audit) = sink.borrow().as_ref() {
                let mut fields = Fields::new();
                event.record(&mut Collect(&mut fields));
                audit.events.lock().unwrap().push(fields);
            }
        });
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

/// Ends the capture when dropped.
struct Capture;

impl Drop for Capture {
    fn drop(&mut self) {
        SINK.with(|sink| *sink.borrow_mut() = None);
    }
}

impl Audit {
    fn capture() -> (Self, Capture) {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            let _ = tracing::subscriber::set_global_default(Router);
        });
        let audit = Self::default();
        SINK.with(|sink| *sink.borrow_mut() = Some(audit.clone()));
        (audit, Capture)
    }

    fn of(&self, action: &str) -> Vec<Fields> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f.get("action").is_some_and(|a| a == action))
            .cloned()
            .collect()
    }
}

struct Reply {
    status: u16,
    json: Value,
    text: String,
}

struct World {
    store: TestStore,
    secret_box: SecretBox,
    cache: Arc<AuthCache>,
    routes: axum::Router,
    /// Made the key; in `github/eng`, which the environment admits.
    ada: Uuid,
    /// Runs `report-bot` through the group `runners`.
    runners: GroupName,
    agent: sekisho_store::Agent,
    key: sekisho_store::EnvKey,
    token: String,
}

fn env(name: &str) -> EnvName {
    EnvName::parse(name).unwrap()
}

async fn environment(store: &Store, groups: &[&str], by: Uuid) {
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: groups.iter().map(|g| (*g).to_owned()).collect(),
                models: vec![ModelName::parse(MODEL).unwrap()],
                ..EnvironmentSpec::new(env("team"))
            },
            by,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

fn state(store: &Store, secret_box: &SecretBox, cache: &Arc<AuthCache>) -> axum::Router {
    router(HooksState {
        cache: Arc::clone(cache),
        store: store.clone(),
        clock: Arc::new(|| *NOW),
        mcp: McpAuthz {
            subject_key: SubjectKey::new([7; 32]),
            gateway_url: ISSUER.into(),
        },
        a2a: A2aAuthz {
            signer: CallerSigner::new(secret_box.clone()),
        },
        audit: sekisho_store::audit::AuditWriter::start(store.clone(), 1_000).0,
        trusted_proxies: Vec::new().into(),
    })
}

/// An environment `team` open to `github/eng` and `bots`, an agent
/// `report-bot` in `bots`, whom the group `runners` may Run, and a key for it
/// that `ada` made, and the cache `admin_groups` makes admins by.
async fn world_with(admin_groups: &[&str]) -> World {
    let (store, secret_box) = sekisho_testkit::store().await;
    let ada = person(&store, "ada@example.com", &["eng"]).await;
    let operator = person(&store, "operator@example.com", &["eng"]).await;
    store
        .create_provider(
            &secret_box,
            NewProvider::keyed(
                ProviderName::parse("openai").unwrap(),
                ProviderKind::OpenAi,
                None,
                "k",
            ),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .create_model(
            NewModel {
                name: ModelName::parse(MODEL).unwrap(),
                provider: ProviderName::parse("openai").unwrap(),
                input_price: None,
                output_price: None,
                cache_read_price: None,
                cache_write_price: None,
            },
            &AuditContext::system(),
        )
        .await
        .unwrap();
    environment(&store, &["github/eng", "bots"], operator).await;
    let name = AgentName::parse("report-bot").unwrap();
    let agent = store
        .create_agent(&name, "", operator, &AuditContext::system())
        .await
        .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    store
        .add_member(&bots, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    let runners = GroupName::parse("runners").unwrap();
    store
        .create_group(&runners, &AuditContext::system())
        .await
        .unwrap();
    store
        .add_member(&runners, &ada, &AuditContext::system())
        .await
        .unwrap();
    store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::Group(runners.as_str().to_owned()),
            operator,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (key, token) = store
        .create_agent_key(
            &name,
            &env("team"),
            ada,
            "nightly",
            OffsetDateTime::now_utc() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let cache = AuthCache::load_with_admin_groups(
        &store,
        ISSUER.into(),
        ISSUER.into(),
        admin_groups.iter().map(|g| (*g).to_owned()).collect(),
    )
    .await
    .unwrap();
    let routes = state(&store, &secret_box, &cache);
    World {
        store,
        secret_box,
        cache,
        routes,
        ada,
        runners,
        agent,
        key,
        token,
    }
}

async fn world() -> World {
    world_with(&[]).await
}

impl World {
    async fn reload(&self) {
        self.cache.reload(&self.store).await.unwrap();
    }

    async fn send(&self, method: &str, path: &str, token: &str, extra: &[(&str, &str)]) -> Reply {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"));
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let resp = self
            .routes
            .clone()
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        let status = resp.status().as_u16();
        let body = axum::body::to_bytes(resp.into_body(), 1 << 20)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        Reply {
            status,
            json: serde_json::from_str(&text).unwrap_or(Value::Null),
            text,
        }
    }

    /// A model call, with the headers the gateway's route adds.
    async fn model(&self, token: &str) -> Reply {
        self.send(
            "POST",
            MODEL_PATH,
            token,
            &[
                ("x-sekisho-env", "team"),
                (ROUTE_MODEL_HEADER, MODEL),
                (FIELDS_HEADER, ONLY_MODEL),
            ],
        )
        .await
    }

    async fn mcp(&self, token: &str) -> Reply {
        self.send("POST", MCP_PATH, token, &[]).await
    }

    /// An A2A card request; the agent `weather` doesn't exist, so an allowed
    /// key gets a 404 and a refused one a 403.
    async fn a2a(&self, token: &str) -> Reply {
        self.send("GET", A2A_CARD, token, &[]).await
    }

    /// The status on each of the three routes: model, MCP, A2A.
    async fn statuses(&self) -> [u16; 3] {
        [
            self.model(&self.token).await.status,
            self.mcp(&self.token).await.status,
            self.a2a(&self.token).await.status,
        ]
    }
}

const WORKING: [u16; 3] = [200, 200, 404];
const REFUSED: [u16; 3] = [403, 403, 403];

#[tokio::test]
async fn an_agent_key_is_refused_while_its_creator_lacks_run() {
    let w = world().await;
    assert_eq!(w.statuses().await, WORKING);

    // Taking the creator out of the group that Runs the agent ends the key's
    // use at once, as the cache is reloaded...
    w.store
        .remove_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    let reply = w.model(&w.token).await;
    assert_eq!(
        (reply.status, &reply.json["reason"]),
        (403, &"invalid".into())
    );
    assert!(
        reply.json["message"]
            .as_str()
            .unwrap()
            .contains("the person who made it"),
        "{}",
        reply.text
    );
    assert_eq!(w.statuses().await, REFUSED);

    // ...and putting them back brings the same key back to life.
    w.store
        .add_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, WORKING);

    // A grant to the person instead of the group is as good as the group's,
    // and withdrawing the only grant ends the key.
    let name = w.agent.name.clone();
    w.store
        .remove_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Subject::User(w.ada),
            w.ada,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, WORKING);
    w.store
        .revoke_access(
            &name,
            AgentLevel::Run,
            &Subject::User(w.ada),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, REFUSED);
}

#[tokio::test]
async fn only_run_counts_not_call_or_manage() {
    let w = world().await;
    let name = w.agent.name.clone();
    w.store
        .remove_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    for level in [AgentLevel::Call, AgentLevel::Manage] {
        w.store
            .grant_access(
                &name,
                level,
                &Subject::User(w.ada),
                w.ada,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    w.reload().await;
    assert_eq!(w.statuses().await, REFUSED);
}

#[tokio::test]
async fn an_agent_key_is_refused_while_its_creator_is_disabled() {
    let w = world().await;
    w.store
        .set_disabled(&w.ada, true, *NOW, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, REFUSED);
    // Enabled again, with the same grants, the key works again: disabling
    // is not offboarding.
    w.store
        .set_disabled(&w.ada, false, *NOW, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, WORKING);
}

#[tokio::test]
async fn an_agent_key_is_refused_while_its_creator_cannot_use_the_environment() {
    let w = world().await;
    let operator = person(&w.store, "operator@example.com", &["eng"]).await;
    // The agent still can (it is in `bots`); ada, who is in `github/eng`
    // only, no longer can.
    environment(&w.store, &["bots"], operator).await;
    w.reload().await;
    assert_eq!(w.statuses().await, REFUSED);
    environment(&w.store, &["github/eng", "bots"], operator).await;
    w.reload().await;
    assert_eq!(w.statuses().await, WORKING);
}

#[tokio::test]
async fn an_admin_creator_holds_run_through_an_admin_group() {
    // `github/ops` makes admins; root made the key and has no grant at all.
    let w = world_with(&["github/ops"]).await;
    let root = person(&w.store, "root@example.com", &["eng", "ops"]).await;
    let (_, token) = w
        .store
        .create_agent_key(
            &w.agent.name,
            &env("team"),
            root,
            "root-made",
            OffsetDateTime::now_utc() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.model(&token).await.status, 200);
    assert_eq!(w.mcp(&token).await.status, 200);

    // Without the admin groups the same person holds nothing.
    let plain_cache = AuthCache::load(&w.store, ISSUER.into(), ISSUER.into())
        .await
        .unwrap();
    let mut plain = w;
    plain.routes = state(&plain.store, &plain.secret_box, &plain_cache);
    plain.cache = plain_cache;
    assert_eq!(plain.model(&token).await.status, 403);

    // A person marked as an admin holds Run too, with no admin groups.
    let marked = person(&plain.store, "marked@example.com", &["eng"]).await;
    plain
        .store
        .set_admin(
            &marked,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (_, marked_token) = plain
        .store
        .create_agent_key(
            &plain.agent.name,
            &env("team"),
            marked,
            "marked-made",
            OffsetDateTime::now_utc() + time::Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    plain.reload().await;
    assert_eq!(plain.model(&marked_token).await.status, 200);
    // Until the mark goes.
    plain
        .store
        .set_admin(
            &marked,
            false,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    plain.reload().await;
    assert_eq!(plain.model(&marked_token).await.status, 403);
}

#[tokio::test]
async fn the_same_judgment_on_models_mcp_and_a2a() {
    let w = world().await;
    let name = w.agent.name.clone();
    // Each change that must end the key, and how to undo it.
    for step in 0..3 {
        assert_eq!(w.statuses().await, WORKING, "step {step} before");
        match step {
            0 => w
                .store
                .remove_member(&w.runners, &w.ada, &AuditContext::system())
                .await
                .unwrap(),
            1 => w
                .store
                .set_disabled(&w.ada, true, *NOW, &AuditContext::system())
                .await
                .unwrap(),
            _ => w
                .store
                .revoke_access(
                    &name,
                    AgentLevel::Run,
                    &Subject::Group(w.runners.as_str().to_owned()),
                    &AuditContext::system(),
                )
                .await
                .unwrap(),
        }
        w.reload().await;
        // Every route says the same: forbidden, `invalid`.
        let replies = [
            w.model(&w.token).await,
            w.mcp(&w.token).await,
            w.a2a(&w.token).await,
        ];
        for reply in &replies {
            assert_eq!(
                (reply.status, &reply.json["reason"]),
                (403, &Value::from("invalid")),
                "step {step}: {}",
                reply.text
            );
        }
        match step {
            0 => w
                .store
                .add_member(&w.runners, &w.ada, &AuditContext::system())
                .await
                .unwrap(),
            1 => w
                .store
                .set_disabled(&w.ada, false, *NOW, &AuditContext::system())
                .await
                .unwrap(),
            _ => w
                .store
                .grant_access(
                    &name,
                    AgentLevel::Run,
                    &Subject::Group(w.runners.as_str().to_owned()),
                    w.ada,
                    &AuditContext::system(),
                )
                .await
                .unwrap(),
        }
        w.reload().await;
    }
    assert_eq!(w.statuses().await, WORKING);
}

#[tokio::test]
async fn a_revoked_creators_key_stays_revoked_after_they_return() {
    let w = world().await;
    assert_eq!(w.statuses().await, WORKING);
    w.store
        .offboard(&w.ada, None, *NOW, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    let reply = w.model(&w.token).await;
    assert_eq!(
        (reply.status, &reply.json["reason"]),
        (403, &Value::from("revoked"))
    );

    // They come back (enabled, still in the group, still holding Run): the
    // key does not.
    w.store
        .set_disabled(&w.ada, false, *NOW, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    for reply in [
        w.model(&w.token).await,
        w.mcp(&w.token).await,
        w.a2a(&w.token).await,
    ] {
        assert_eq!(
            (reply.status, &reply.json["reason"]),
            (403, &Value::from("revoked")),
            "{}",
            reply.text
        );
    }
}

#[tokio::test]
async fn an_agent_keys_spend_is_charged_to_the_agent() {
    let w = world().await;
    let ok = w.model(&w.token).await;
    assert_eq!(ok.status, 200);
    // The person the gateway charges is the agent, not whoever made the key.
    let resp = w
        .routes
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(MODEL_PATH)
                .header("authorization", format!("Bearer {}", w.token))
                .header("x-sekisho-env", "team")
                .header(ROUTE_MODEL_HEADER, MODEL)
                .header(FIELDS_HEADER, ONLY_MODEL)
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    assert_eq!(resp.headers()["x-sekisho-person"], w.agent.id.to_string());
    assert_eq!(resp.headers()["x-sekisho-key"], w.key.id.as_str());
    // Who made it is for the record of the call (D364).
    assert_eq!(resp.headers()["x-sekisho-on-behalf-of"], w.ada.to_string());

    let budget = |name: &str, person: Uuid| NewBudget {
        name: name.into(),
        scope: BudgetScope::Person {
            person,
            environment: None,
        },
        limit: MicroUsd::from_usd_str("0").unwrap(),
        window: BudgetWindow {
            kind: WindowKind::Month,
            calendar: true,
        },
    };
    // A used-up budget of the person who made the key doesn't touch it...
    w.store
        .create_budget(budget("ada-month", w.ada), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(w.model(&w.token).await.status, 200);
    // ...a person budget on the agent does.
    w.store
        .create_budget(budget("agent-month", w.agent.id), &AuditContext::system())
        .await
        .unwrap();
    let reply = w.model(&w.token).await;
    assert_eq!(
        (reply.status, &reply.json["budget"]),
        (402, &Value::from("agent-month"))
    );
}

#[tokio::test]
async fn an_agent_holds_no_agent_levels_and_is_never_admin() {
    // `bots` is both an admin group and the group that Runs the agent, and
    // the agent is in it.
    let w = world_with(&["bots"]).await;
    for level in [AgentLevel::Run, AgentLevel::Call] {
        w.store
            .grant_access(
                &w.agent.name,
                level,
                &Subject::Group("bots".to_owned()),
                w.ada,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    assert_eq!(w.statuses().await, WORKING);
    // A key whose creator is missing, on an agent's key, fails closed.
    sqlx::query("update env_keys set created_by = null where id = $1")
        .bind(w.key.id.as_str())
        .execute(w.store.pool())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, REFUSED);
    // Nothing in the API makes an agent a key's creator; if a row said so,
    // the key must not work.
    sqlx::query("update env_keys set created_by = $1 where id = $2")
        .bind(w.agent.id)
        .bind(w.key.id.as_str())
        .execute(w.store.pool())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, REFUSED);

    // A creator on a person's key (never made so) fails closed too.
    let (person_key, person_token) = w
        .store
        .create_key(
            &env("team"),
            w.ada,
            "personal",
            Some(OffsetDateTime::now_utc() + time::Duration::days(10)),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(person_key.creator, None);
    w.reload().await;
    assert_eq!(w.model(&person_token).await.status, 200);
    sqlx::query("update env_keys set created_by = $1, personal_connections = false where id = $2")
        .bind(w.ada)
        .bind(person_key.id.as_str())
        .execute(w.store.pool())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.model(&person_token).await.status, 403);
}

#[tokio::test]
async fn a_change_of_who_runs_an_agent_reaches_the_cache_by_notification() {
    let w = world().await;
    w.cache.spawn_refresh(w.store.clone());
    assert_eq!(w.model(&w.token).await.status, 200);
    w.store
        .revoke_access(
            &w.agent.name,
            AgentLevel::Run,
            &Subject::Group(w.runners.as_str().to_owned()),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let start = Instant::now();
    while w.model(&w.token).await.status != 403 {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the grant's removal was not cached within 10 s"
        );
        sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn each_use_of_an_agent_key_is_logged() {
    let w = world().await;
    let (audit, _guard) = Audit::capture();
    assert_eq!(w.model(&w.token).await.status, 200);
    assert_eq!(w.mcp(&w.token).await.status, 200);
    let used = audit.of("agent_key.used");
    assert_eq!(used.len(), 2, "{used:?}");
    for event in &used {
        assert_eq!(event["agent"], "report-bot");
        assert_eq!(event["key"], w.key.id.as_str());
        assert_eq!(event["creator"], w.ada.to_string());
        assert_eq!(event["environment"], "team");
    }
    // Never the secret.
    let secret = w.token.splitn(3, '_').nth(2).unwrap();
    assert!(
        audit
            .events
            .lock()
            .unwrap()
            .iter()
            .all(|e| e.values().all(|v| !v.contains(secret)))
    );

    // A refused call is not a use; nor is anyone else's key.
    w.store
        .remove_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.model(&w.token).await.status, 403);
    w.store
        .add_member(&w.runners, &w.ada, &AuditContext::system())
        .await
        .unwrap();
    let (_, person_token) = w
        .store
        .create_key(
            &env("team"),
            w.ada,
            "mine",
            in_a_month(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.model(&person_token).await.status, 200);
    assert_eq!(audit.of("agent_key.used").len(), 2);
}

/// The day the store has for the key after what was marked is saved.
async fn last_used_on(w: &World) -> Option<time::Date> {
    w.cache.key_uses().save(&w.store).await.unwrap();
    let (key, _) = w.store.find_key(&w.key.id).await.unwrap().unwrap();
    key.last_used_on
}

#[tokio::test]
async fn an_accepted_key_was_used_today_on_every_route() {
    for route in ["model", "mcp", "a2a"] {
        let w = world().await;
        assert_eq!(last_used_on(&w).await, None);
        match route {
            "model" => w.model(&w.token).await,
            "mcp" => w.mcp(&w.token).await,
            _ => w.a2a(&w.token).await,
        };
        assert_eq!(last_used_on(&w).await, Some(NOW.date()), "{route}");
    }
}

#[tokio::test]
async fn a_key_refused_for_what_it_asks_was_used() {
    let w = world().await;
    let headers = [
        ("x-sekisho-env", "team"),
        (ROUTE_MODEL_HEADER, "unlisted"),
        (FIELDS_HEADER, ONLY_MODEL),
    ];
    let reply = w.send("POST", MODEL_PATH, &w.token, &headers).await;
    assert_ne!(reply.status, 200, "{}", reply.text);
    assert_eq!(last_used_on(&w).await, Some(NOW.date()));
}

#[tokio::test]
async fn a_refused_key_was_not_used() {
    let w = world().await;
    let wrong_secret = format!("{}x", &w.token[..w.token.len() - 1]);
    for path in [MODEL_PATH, MCP_PATH, A2A_CARD] {
        let reply = w.send("POST", path, &wrong_secret, &[]).await;
        assert!(reply.status >= 400, "{}", reply.text);
    }
    w.store
        .set_suspended(&w.key.id, true, &AuditContext::system())
        .await
        .unwrap();
    w.reload().await;
    assert_eq!(w.statuses().await, REFUSED);
    assert_eq!(last_used_on(&w).await, None);
}

#[tokio::test]
async fn what_could_not_be_saved_is_saved_the_next_time() {
    let w = world().await;
    assert_eq!(w.model(&w.token).await.status, 200);
    let rename = async |from: &str, to: &str| {
        let sql = format!("alter table env_keys rename column {from} to {to}");
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .execute(w.store.pool())
            .await
            .unwrap();
    };
    rename("last_used_on", "away").await;
    w.cache.key_uses().save(&w.store).await.unwrap_err();
    rename("away", "last_used_on").await;

    let mut changing = w.store.pool().begin().await.unwrap();
    sqlx::query("select 1 from env_keys for update")
        .execute(&mut *changing)
        .await
        .unwrap();
    assert_eq!(last_used_on(&w).await, None);
    changing.rollback().await.unwrap();
    assert_eq!(last_used_on(&w).await, Some(NOW.date()));
}
