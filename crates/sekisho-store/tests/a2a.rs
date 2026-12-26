//! The A2A agents an environment has, an agent's credential, and who owns
//! each task and context ID.

mod common;

use sekisho_a2a::rules::{A2aVersion, TaskIds};
use sekisho_a2a::{Interface, NoInterface};
use sekisho_catalog::card::check_card;
use sekisho_catalog::model::{A2aAgentSpec, CheckedEntry, EntrySpec};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sekisho_store::address::OwnAddresses;
use sekisho_store::{
    EntryKey, EnvAgent, EnvironmentSpec, FoundEntry, IdsAdmitted, NewSource, Store, StoreError,
    SyncFound, SyncOutcome, SyncRecord,
};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn v10_card(url: &str) -> Value {
    json!({
        "name": "Agent",
        "description": "An agent.",
        "version": "1.0.0",
        "supportedInterfaces": [
            {"url": url, "protocolBinding": "JSONRPC", "protocolVersion": "1.0"}
        ],
        "capabilities": {"streaming": true},
        "skills": []
    })
}

fn v03_card(url: &str) -> Value {
    json!({
        "name": "Agent",
        "description": "An agent.",
        "version": "1.0.0",
        "protocolVersion": "0.3.0",
        "url": url,
        "preferredTransport": "JSONRPC",
        "capabilities": {"streaming": false},
        "skills": []
    })
}

fn agent_at(name: &str, url: &str, card: Option<Value>) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: format!("The {name} agent."),
            url: url.into(),
            card_url: Some(format!("{url}/.well-known/agent-card.json")),
            card: card.map(|c| check_card(c.to_string().as_bytes()).unwrap()),
            caller_identity: false,
        }),
        files: Vec::new(),
    }
}

async fn catalog(store: &Store, sb: &SecretBox, source: &str, entries: Vec<CheckedEntry>) {
    let admin = common::admin(store).await;
    store
        .add_source(
            sb,
            NewSource {
                name: SourceName::parse(source).unwrap(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse(&format!("https://git.example.com/{source}.git"), false)
                    .unwrap(),
                git_ref: None,
                folder: Folder::default(),
                username: None,
                token: None,
                allow_private_network: false,
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let record = SyncRecord {
        settings_at: None,
        commit: Some("c1".into()),
        started_at: now(),
        finished_at: now(),
        outcome: SyncOutcome::Ok(SyncFound {
            entries: entries.into_iter().map(FoundEntry::from_checked).collect(),
            refused: Vec::new(),
            warnings: Vec::new(),
            vmcps: Vec::new(),
            environments: Value::Null,
        }),
    };
    let report = store
        .record_sync(
            sb,
            &SourceName::parse(source).unwrap(),
            record,
            now() + Duration::hours(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
}

async fn environment(store: &Store, name: &str, agents: &[&str]) -> Uuid {
    let admin = common::admin(store).await;
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                a2a_agents: agents.iter().map(|a| EntryRef::parse(a).unwrap()).collect(),
                ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .id
}

async fn agents(store: &Store, env: Uuid, with_cards: bool) -> Vec<EnvAgent> {
    store
        .env_agents(&[env], with_cards)
        .await
        .unwrap()
        .remove(&env)
        .unwrap()
        .unwrap()
}

fn key(source: &str, name: &str) -> EntryKey {
    EntryKey {
        kind: EntryKind::A2aAgent,
        source: SourceName::parse(source).unwrap(),
        name: EntryName::parse(name).unwrap(),
    }
}

fn ids(tasks: &[&str], contexts: &[&str]) -> TaskIds {
    TaskIds {
        tasks: tasks.iter().map(|s| (*s).to_owned()).collect(),
        contexts: contexts.iter().map(|s| (*s).to_owned()).collect(),
    }
}

async fn one_agent(store: &Store, sb: &SecretBox) -> (Uuid, EnvAgent) {
    catalog(
        store,
        sb,
        "agents",
        vec![agent_at(
            "weather",
            "https://agent.example.com/a2a",
            Some(v10_card("https://agent.example.com/a2a")),
        )],
    )
    .await;
    let env = environment(store, "dev", &["weather"]).await;
    let agent = agents(store, env, false).await.remove(0);
    (env, agent)
}

// ---- the agents of an environment ----

#[tokio::test]
async fn an_environment_names_each_agents_route_and_interface() {
    let (store, sb) = common::store().await;
    catalog(
        &store,
        &sb,
        "agents",
        vec![
            agent_at(
                "weather",
                "https://agent.example.com/a2a",
                Some(v10_card("https://agent.example.com/a2a")),
            ),
            agent_at(
                "helper",
                "https://old.example.com",
                Some(v03_card("https://old.example.com/rpc")),
            ),
            agent_at("nocard", "https://none.example.com", None),
            agent_at(
                "elsewhere",
                "https://here.example.com",
                Some(v10_card("https://there.example.com/a2a")),
            ),
        ],
    )
    .await;
    let env = environment(&store, "dev", &["weather", "helper", "nocard", "elsewhere"]).await;

    let list = agents(&store, env, false).await;
    let of = |t: &str| list.iter().find(|a| a.target == t).unwrap();
    assert_eq!(list.len(), 4);
    assert_eq!(
        of("weather").interface,
        Ok(Interface {
            url: "https://agent.example.com/a2a".into(),
            version: A2aVersion::V10
        })
    );
    assert_eq!(
        of("helper").interface,
        Ok(Interface {
            url: "https://old.example.com/rpc".into(),
            version: A2aVersion::V03
        })
    );
    assert_eq!(of("nocard").interface, Err(NoInterface::NoCard));
    assert!(matches!(
        of("elsewhere").interface,
        Err(NoInterface::OtherOrigin { .. })
    ));
    assert_eq!(of("weather").url, "https://agent.example.com/a2a");
    assert_eq!(of("weather").entry, key("agents", "weather"));
    assert!(!of("weather").caller_identity());
}

#[tokio::test]
async fn a_card_is_kept_only_when_asked_for() {
    let (store, sb) = common::store().await;
    let (env, without) = one_agent(&store, &sb).await;
    assert!(without.card.is_none());
    let with = agents(&store, env, true).await.remove(0);
    assert_eq!(with.card.unwrap().json["name"], "Agent");
}

#[tokio::test]
async fn an_agent_at_one_of_sekishos_own_addresses_has_no_interface() {
    let (store, sb) = common::store().await;
    catalog(
        &store,
        &sb,
        "agents",
        vec![
            agent_at(
                "loop",
                "https://sekisho.example.com/a2a",
                Some(v10_card("https://sekisho.example.com/a2a")),
            ),
            agent_at(
                "inside",
                "http://hooks:9001",
                Some(v10_card("http://hooks:9001/a2a")),
            ),
            agent_at(
                "fine",
                "https://agent.example.com",
                Some(v10_card("https://agent.example.com/a2a")),
            ),
        ],
    )
    .await;
    let env = environment(&store, "dev", &["loop", "inside", "fine"]).await;
    let aware = store.clone().with_own_addresses(OwnAddresses {
        urls: vec!["https://sekisho.example.com".parse().unwrap()],
        internal: vec![("hooks".into(), 9001)],
    });
    let list = aware.env_agents(&[env], false).await.unwrap().remove(&env);
    let list = list.unwrap().unwrap();
    let of = |t: &str| list.iter().find(|a| a.target == t).unwrap();
    assert_eq!(of("loop").interface, Err(NoInterface::OwnAddress));
    assert_eq!(of("inside").interface, Err(NoInterface::OwnAddress));
    assert!(of("fine").interface.is_ok());
    // The same agents on a store that doesn't know its addresses.
    assert!(
        agents(&store, env, false)
            .await
            .iter()
            .all(|a| a.interface.is_ok())
    );
}

#[tokio::test]
async fn a_quarantined_agent_is_not_listed() {
    let (store, sb) = common::store().await;
    let (env, agent) = one_agent(&store, &sb).await;
    let admin = common::admin(&store).await;
    store
        .quarantine(
            &agent.entry,
            "leaks tokens",
            admin,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(agents(&store, env, false).await.is_empty());
    // The snapshot names it apart, for the record of a refusal.
    let dev = EnvName::parse("dev").unwrap();
    let snapshot = store.auth_snapshot(now()).await.unwrap();
    assert!(snapshot.a2a_agents[&dev].is_empty());
    assert!(
        snapshot.quarantined[&dev]
            .a2a_agents
            .contains(&agent.target)
    );
    assert!(snapshot.quarantined[&dev].mcp_servers.is_empty());
    store
        .lift_quarantine(&agent.entry, admin, now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(agents(&store, env, false).await.len(), 1);
}

#[tokio::test]
async fn the_auth_snapshot_lists_each_environments_agents_without_cards() {
    let (store, sb) = common::store().await;
    let (_, agent) = one_agent(&store, &sb).await;
    let snapshot = store.auth_snapshot(now()).await.unwrap();
    let list = &snapshot.a2a_agents[&EnvName::parse("dev").unwrap()];
    assert_eq!(list, &[agent]);
    assert!(list[0].card.is_none());
}

// ---- an agent's credential ----

#[tokio::test]
async fn a_credential_is_sealed_replaced_and_deleted() {
    let (store, sb) = common::store().await;
    let (_, agent) = one_agent(&store, &sb).await;
    assert_eq!(
        store.agent_credential_header(&agent.entry).await.unwrap(),
        None
    );

    store
        .set_agent_credential(
            &sb,
            &agent.entry,
            "X-Agent-Key",
            &Secret::new("hunter2-secret"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .agent_credential_header(&agent.entry)
            .await
            .unwrap()
            .as_deref(),
        Some("X-Agent-Key")
    );
    let sealed: Vec<u8> = sqlx::query_scalar("select value_ciphertext from a2a_agent_credentials")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("hunter2"));
    let got = store
        .agent_credentials(&sb, &[agent.entry_id])
        .await
        .unwrap();
    assert_eq!(got[&agent.entry_id].header, "X-Agent-Key");
    assert_eq!(got[&agent.entry_id].value.expose(), "hunter2-secret");

    // A second one replaces the first.
    store
        .set_agent_credential(
            &sb,
            &agent.entry,
            "Authorization",
            &Secret::new("Bearer abc"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let got = store
        .agent_credentials(&sb, &[agent.entry_id])
        .await
        .unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[&agent.entry_id].header, "Authorization");

    store
        .delete_agent_credential(&agent.entry, &AuditContext::system())
        .await
        .unwrap();
    assert!(
        store
            .agent_credentials(&sb, &[agent.entry_id])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        store
            .delete_agent_credential(&agent.entry, &AuditContext::system())
            .await,
        Err(StoreError::NotFound)
    ));
}

#[tokio::test]
async fn a_credential_header_or_value_sekisho_would_not_send_is_refused() {
    let (store, sb) = common::store().await;
    let (_, agent) = one_agent(&store, &sb).await;
    for header in [
        "Host",
        "cookie",
        "Content-Length",
        "Transfer-Encoding",
        "Connection",
        "X-Sekisho-Caller",
        "x-sekisho-anything",
        "",
        "bad header",
        "bad\r\nheader",
        "naïve",
    ] {
        assert!(
            matches!(
                store
                    .set_agent_credential(
                        &sb,
                        &agent.entry,
                        header,
                        &Secret::new("v"),
                        &AuditContext::system()
                    )
                    .await,
                Err(StoreError::Conflict(_))
            ),
            "{header:?}"
        );
    }
    for value in ["", "two\nlines", "tab\there", "naïve"] {
        assert!(
            matches!(
                store
                    .set_agent_credential(
                        &sb,
                        &agent.entry,
                        "X-Key",
                        &Secret::new(value),
                        &AuditContext::system()
                    )
                    .await,
                Err(StoreError::Conflict(_))
            ),
            "{value:?}"
        );
    }
    let long = Secret::new("a".repeat(8 * 1024 + 1));
    assert!(matches!(
        store
            .set_agent_credential(&sb, &agent.entry, "X-Key", &long, &AuditContext::system())
            .await,
        Err(StoreError::Conflict(_))
    ));
    assert_eq!(
        store.agent_credential_header(&agent.entry).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn only_an_agent_has_a_credential() {
    let (store, sb) = common::store().await;
    let (_, agent) = one_agent(&store, &sb).await;
    let mut other = agent.entry.clone();
    other.kind = EntryKind::McpServer;
    assert!(
        store
            .set_agent_credential(
                &sb,
                &other,
                "X-Key",
                &Secret::new("v"),
                &AuditContext::system()
            )
            .await
            .is_err()
    );
}

// ---- who owns a task or context ID ----

struct Ids {
    store: Store,
    entry: Uuid,
    alice: Uuid,
    bob: Uuid,
}

async fn owners() -> (Ids, sekisho_testkit::TestStore) {
    let (store, sb) = common::store().await;
    let (_, agent) = one_agent(&store, &sb).await;
    let alice = common::person(&store, "alice@example.com", &["eng"]).await;
    let bob = common::person(&store, "bob@example.com", &["eng"]).await;
    let plain = store.clone();
    (
        Ids {
            store: plain,
            entry: agent.entry_id,
            alice,
            bob,
        },
        store,
    )
}

impl Ids {
    async fn admit(&self, user: Uuid, ids: &TaskIds, at: OffsetDateTime) -> IdsAdmitted {
        self.store
            .admit_a2a_ids(self.entry, "dev", user, ids, at)
            .await
            .unwrap()
    }
    async fn remember(
        &self,
        user: Uuid,
        ids: &TaskIds,
        at: OffsetDateTime,
    ) -> Result<(), StoreError> {
        self.store
            .remember_a2a_ids(self.entry, "dev", user, ids, at)
            .await
    }
    async fn rows(&self) -> i64 {
        sqlx::query_scalar("select count(*) from a2a_ids")
            .fetch_one(self.store.pool())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn a_task_belongs_to_the_person_it_was_first_recorded_for() {
    let (w, _guard) = owners().await;
    let t0 = now();
    w.remember(w.alice, &ids(&["t1"], &["c1"]), t0)
        .await
        .unwrap();

    assert_eq!(
        w.admit(w.alice, &ids(&["t1"], &["c1"]), t0).await,
        IdsAdmitted::Yes
    );
    assert_eq!(
        w.admit(w.bob, &ids(&["t1"], &[]), t0).await,
        IdsAdmitted::UnknownTask
    );
    assert_eq!(
        w.admit(w.bob, &ids(&[], &["c1"]), t0).await,
        IdsAdmitted::ForeignContext
    );
    // An ID nobody has recorded is no task, to anyone.
    assert_eq!(
        w.admit(w.alice, &ids(&["nope"], &[]), t0).await,
        IdsAdmitted::UnknownTask
    );
    // Recording the same ID again for someone else is refused, and it stays alice's.
    assert!(matches!(
        w.remember(w.bob, &ids(&["t1"], &[]), t0).await,
        Err(StoreError::Conflict(_))
    ));
    assert_eq!(
        w.admit(w.alice, &ids(&["t1"], &[]), t0).await,
        IdsAdmitted::Yes
    );
    // Alice may record it again.
    w.remember(w.alice, &ids(&["t1"], &["c1"]), t0)
        .await
        .unwrap();
}

#[tokio::test]
async fn a_new_context_is_claimed_by_whoever_names_it_first() {
    let (w, _guard) = owners().await;
    let t0 = now();
    assert_eq!(
        w.admit(w.alice, &ids(&[], &["fresh"]), t0).await,
        IdsAdmitted::Yes
    );
    assert_eq!(
        w.admit(w.bob, &ids(&[], &["fresh"]), t0).await,
        IdsAdmitted::ForeignContext
    );
    assert_eq!(
        w.admit(w.alice, &ids(&[], &["fresh"]), t0).await,
        IdsAdmitted::Yes
    );
}

#[tokio::test]
async fn nothing_is_kept_when_one_of_several_ids_is_refused() {
    let (w, _guard) = owners().await;
    let t0 = now();
    w.remember(w.alice, &ids(&["t1"], &["c1"]), t0)
        .await
        .unwrap();
    let rows = w.rows().await;
    // A new context beside a foreign one: bob claims neither.
    assert_eq!(
        w.admit(w.bob, &ids(&[], &["mine", "c1"]), t0).await,
        IdsAdmitted::ForeignContext
    );
    assert_eq!(w.rows().await, rows);
    assert!(matches!(
        w.remember(w.bob, &ids(&["t2"], &["c1"]), t0).await,
        Err(StoreError::Conflict(_))
    ));
    assert_eq!(w.rows().await, rows);
}

#[tokio::test]
async fn ids_live_thirty_days_from_last_use() {
    let (w, _guard) = owners().await;
    let t0 = now();
    w.remember(w.alice, &ids(&["t1"], &["c1"]), t0)
        .await
        .unwrap();

    let day = |n: i64| t0 + Duration::days(n);
    // Use renews: day 20 pushes the end to day 50.
    assert_eq!(
        w.admit(w.alice, &ids(&["t1"], &["c1"]), day(20)).await,
        IdsAdmitted::Yes
    );
    assert_eq!(
        w.admit(w.alice, &ids(&["t1"], &[]), day(49)).await,
        IdsAdmitted::Yes
    );
    // Unused for 30 days, the task is gone, and so is alice's hold on the context.
    assert_eq!(
        w.admit(w.alice, &ids(&["t1"], &[]), day(80)).await,
        IdsAdmitted::UnknownTask
    );
    assert_eq!(
        w.admit(w.bob, &ids(&[], &["c1"]), day(80)).await,
        IdsAdmitted::Yes
    );
    // And now it is bob's.
    assert_eq!(
        w.admit(w.alice, &ids(&[], &["c1"]), day(81)).await,
        IdsAdmitted::ForeignContext
    );
}

#[tokio::test]
async fn pruning_deletes_expired_ids_only() {
    let (w, _guard) = owners().await;
    let t0 = now();
    w.remember(w.alice, &ids(&["old"], &["oldc"]), t0)
        .await
        .unwrap();
    w.remember(w.alice, &ids(&["new"], &[]), t0 + Duration::days(20))
        .await
        .unwrap();
    assert_eq!(w.rows().await, 3);
    assert_eq!(
        w.store
            .prune_a2a_ids(t0 + Duration::days(31))
            .await
            .unwrap(),
        2
    );
    assert_eq!(w.rows().await, 1);
    assert_eq!(
        w.store
            .prune_a2a_ids(t0 + Duration::days(31))
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn only_a_hash_of_an_id_is_kept() {
    let (w, _guard) = owners().await;
    w.remember(w.alice, &ids(&["task-secret-id"], &[]), now())
        .await
        .unwrap();
    let stored: Vec<u8> = sqlx::query_scalar("select id_sha256 from a2a_ids")
        .fetch_one(w.store.pool())
        .await
        .unwrap();
    assert_eq!(stored.len(), 32);
    assert_ne!(stored, b"task-secret-id");
}

#[tokio::test]
async fn two_people_racing_for_one_context_leave_one_owner() {
    let (w, _guard) = owners().await;
    for round in 0..20 {
        let id = format!("race-{round}");
        let want = ids(&[], &[id.as_str()]);
        let (a, b) = tokio::join!(
            w.store.admit_a2a_ids(w.entry, "dev", w.alice, &want, now()),
            w.store.admit_a2a_ids(w.entry, "dev", w.bob, &want, now()),
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_ne!(a == IdsAdmitted::Yes, b == IdsAdmitted::Yes, "{a:?} {b:?}");
        let owner: Uuid = sqlx::query_scalar(
            "select user_id from a2a_ids where kind = 'context'
             and id_sha256 = sha256($1::bytea)",
        )
        .bind(id.as_bytes())
        .fetch_one(w.store.pool())
        .await
        .unwrap();
        assert_eq!(
            owner,
            if a == IdsAdmitted::Yes {
                w.alice
            } else {
                w.bob
            }
        );
    }
}

#[tokio::test]
async fn deleting_an_agent_or_a_person_removes_their_ids() {
    let (w, _guard) = owners().await;
    w.remember(w.alice, &ids(&["t"], &["c"]), now())
        .await
        .unwrap();
    sqlx::query("delete from users where id = $1")
        .bind(w.alice)
        .execute(w.store.pool())
        .await
        .unwrap();
    assert_eq!(w.rows().await, 0);
}
