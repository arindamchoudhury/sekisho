//! `sekisho agents` against Sekisho's real server on a loopback port, signed
//! in through a session in a memory store: the agents a person holds a level
//! on, and the keys of those they Run (D334-D336).

mod common;

use common::{Harness, server};
use sekisho_cli::commands::{
    Context, KeyAction, agent_keys_act, agent_keys_create, agent_keys_list, agent_keys_rotate,
    agents_list,
};
use sekisho_cli::config::{Dirs, ServerUrl, Vars};
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_cli::output::Exit;
use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_store::EnvironmentSpec;
use sekisho_testkit::people::{person, session_token};
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

/// A person signed in to the harness: the folders the CLI uses and its
/// store, holding their session.
struct Signed {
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
}

async fn sign_in(h: &Harness, email: &str, groups: &[&str]) -> (Uuid, Signed) {
    let user = person(&h.store, email, groups).await;
    let (access, _) = session_token(&h.store, &h.sb, &h.base, user).await;
    let store = MemoryStore::default();
    store
        .save(
            ServerUrl::parse(&h.base).unwrap().key(),
            &Tokens {
                access,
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
    (
        user,
        Signed {
            store,
            config,
            folder: tempfile::tempdir().unwrap(),
            vars,
        },
    )
}

/// Agents `bot` and `other` (in the group `bots`), and the environments
/// `pay` and `ops` that `eng` and `bots` may use.
async fn world(h: &Harness, actor: Uuid) {
    for name in ["bot", "other"] {
        let agent = h
            .store
            .create_agent(
                &AgentName::parse(name).unwrap(),
                "Writes reports",
                actor,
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
    }
    for name in ["pay", "ops"] {
        let mut spec = EnvironmentSpec::new(EnvName::parse(name).unwrap());
        spec.access_groups = vec!["github/eng".into(), "bots".into()];
        spec.owner = Some(actor);
        h.store
            .upsert_environment(spec, actor, &AuditContext::system())
            .await
            .unwrap();
    }
}

async fn give(h: &Harness, agent: &str, level: AgentLevel, who: Uuid, by: Uuid) {
    h.store
        .grant_access(
            &AgentName::parse(agent).unwrap(),
            level,
            &Subject::User(who),
            by,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

async fn keys(signed: &Signed, agent: &str) -> Value {
    serde_json::from_str(
        &agent_keys_list(&signed.context(), agent, true)
            .await
            .unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn agents_list_shows_only_what_i_hold() {
    let h = server().await;
    let (ada, signed) = sign_in(&h, "ada@example.com", &["eng"]).await;
    let (bob, _) = sign_in(&h, "bob@example.com", &["eng"]).await;
    world(&h, ada).await;
    give(&h, "bot", AgentLevel::Run, ada, ada).await;
    give(&h, "bot", AgentLevel::Manage, ada, ada).await;
    give(&h, "other", AgentLevel::Run, bob, ada).await;

    let text = agents_list(&signed.context(), false).await.unwrap();
    assert!(
        text.contains("bot") && text.contains("run, manage"),
        "{text}"
    );
    assert!(!text.contains("other"), "bob's agent is not shown: {text}");

    let json: Value =
        serde_json::from_str(&agents_list(&signed.context(), true).await.unwrap()).unwrap();
    assert_eq!(json.as_array().unwrap().len(), 1, "{json}");
    assert_eq!(json[0]["name"], "bot");
    assert_eq!(json[0]["levels"], serde_json::json!(["run", "manage"]));
    assert!(json[0].get("grants").is_none(), "no one's grants: {json}");
}

#[tokio::test]
async fn an_agents_key_is_shown_once_and_listed_without_its_token() {
    let h = server().await;
    let (ada, signed) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada).await;
    give(&h, "bot", AgentLevel::Run, ada, ada).await;

    let printed = agent_keys_create(&signed.context(), "bot", "pay", "ci", Some("30d"))
        .await
        .unwrap();
    let token = printed.trim_end_matches('\n');
    assert!(token.starts_with("sek_"), "{printed:?}");
    assert_eq!(printed.lines().count(), 1, "only the token on stdout");

    // The key is the agent's, made by Ada.
    let bot = h
        .store
        .agent(&AgentName::parse("bot").unwrap())
        .await
        .unwrap();
    let stored = h.store.list_user_keys(&bot.id).await.unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].creator, Some(ada));

    for json in [false, true] {
        let listed = agent_keys_list(&signed.context(), "bot", json)
            .await
            .unwrap();
        assert!(listed.contains("ci"), "{listed}");
        assert!(!listed.contains(token), "{listed}");
        assert!(
            !listed.contains(token.splitn(3, '_').nth(2).unwrap()),
            "{listed}"
        );
    }
    let listed = keys(&signed, "bot").await;
    assert_eq!(listed[0]["state"], "active");
    assert_eq!(listed[0]["environment"], "pay");
    assert_eq!(listed[0]["creator_email"], "ada@example.com");
    assert_eq!(listed[0]["last_used_on"], Value::Null);

    // The day it was last used, once there is one.
    let day = time::Date::from_calendar_date(2027, time::Month::January, 5).unwrap();
    let used = (stored[0].id.clone(), day);
    h.store.record_key_uses(&[used]).await.unwrap();
    for (json, shown) in [
        (false, "2027-01-05"),
        (true, r#""last_used_on": "2027-01-05""#),
    ] {
        let listed = agent_keys_list(&signed.context(), "bot", json)
            .await
            .unwrap();
        assert!(listed.contains(shown), "{listed}");
    }
    let table = agent_keys_list(&signed.context(), "bot", false)
        .await
        .unwrap();
    assert!(
        table.lines().next().unwrap().contains("LAST USED"),
        "{table}"
    );

    // A person's own key list never holds it.
    let mine = sekisho_cli::commands::keys_list(&signed.context(), None, true)
        .await
        .unwrap();
    assert_eq!(mine.trim(), "[]");
}

#[tokio::test]
async fn an_agents_key_lives_90_days_at_most() {
    let h = server().await;
    let (ada, signed) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada).await;
    give(&h, "bot", AgentLevel::Run, ada, ada).await;
    let before = h
        .store
        .list_user_keys(
            &h.store
                .agent(&AgentName::parse("bot").unwrap())
                .await
                .unwrap()
                .id,
        )
        .await
        .unwrap()
        .len();
    for too_long in ["91d", "365d", "2099-01-01"] {
        let e = agent_keys_create(&signed.context(), "bot", "pay", "ci", Some(too_long))
            .await
            .unwrap_err();
        assert_eq!(e.exit, Exit::Usage, "{too_long}: {e:?}");
        assert!(e.message.contains("90"), "{}", e.message);
    }
    assert_eq!(keys(&signed, "bot").await.as_array().unwrap().len(), before);
    // Left out, the server's default is 90 days: it works.
    agent_keys_create(&signed.context(), "bot", "pay", "default", None)
        .await
        .unwrap();
    agent_keys_create(&signed.context(), "bot", "pay", "ninety", Some("90d"))
        .await
        .unwrap();
    // A clock that runs ahead of the server's must not turn `90d` into more
    // than the server allows: it is the server that counts the 90 days.
    let mut ahead = signed.context();
    ahead.now = OffsetDateTime::now_utc() + time::Duration::minutes(30);
    agent_keys_create(&ahead, "bot", "pay", "ahead", Some("90d"))
        .await
        .unwrap();
    agent_keys_rotate(&ahead, "bot", "ahead", "ahead-2", None, Some("90d"))
        .await
        .unwrap();
    // Still refused past 90 days by that same clock.
    let e = agent_keys_create(&ahead, "bot", "pay", "too", Some("91d"))
        .await
        .unwrap_err();
    assert_eq!(e.exit, Exit::Usage, "{e:?}");
}

#[tokio::test]
async fn keys_are_suspended_rotated_and_revoked_by_name_or_id() {
    let h = server().await;
    let (ada, signed) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada).await;
    give(&h, "bot", AgentLevel::Run, ada, ada).await;
    agent_keys_create(&signed.context(), "bot", "pay", "ci", None)
        .await
        .unwrap();

    agent_keys_act(&signed.context(), KeyAction::Suspend, "bot", "ci", None)
        .await
        .unwrap();
    assert_eq!(keys(&signed, "bot").await[0]["state"], "suspended");
    agent_keys_act(&signed.context(), KeyAction::Resume, "bot", "ci", None)
        .await
        .unwrap();
    assert_eq!(keys(&signed, "bot").await[0]["state"], "active");

    let rotated = agent_keys_rotate(&signed.context(), "bot", "ci", "ci-2", None, None)
        .await
        .unwrap();
    let token = rotated.trim_end_matches('\n');
    assert!(token.starts_with("sek_"), "{rotated:?}");
    assert_eq!(rotated.lines().count(), 1, "only the token on stdout");
    let listed = keys(&signed, "bot").await;
    assert_eq!(listed.as_array().unwrap().len(), 2, "{listed}");
    let new = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["name"] == "ci-2")
        .unwrap();
    assert_eq!(new["environment"], "pay");
    assert_eq!(new["state"], "active");
    let old = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["name"] == "ci")
        .unwrap();
    let id = old["id"].as_str().unwrap().to_owned();

    agent_keys_act(&signed.context(), KeyAction::Revoke, "bot", &id, None)
        .await
        .unwrap();
    let listed = keys(&signed, "bot").await;
    assert_eq!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["id"] == id.as_str())
            .unwrap()["state"],
        "revoked"
    );
    // A revoked key's name no longer names a key to act on.
    let e = agent_keys_act(&signed.context(), KeyAction::Suspend, "bot", "ci", None)
        .await
        .unwrap_err();
    assert_eq!(e.exit, Exit::Error, "{e:?}");
}

#[tokio::test]
async fn an_agent_one_holds_nothing_on_is_not_there() {
    let h = server().await;
    let (ada, signed) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada).await;
    // Ada holds Run on `other` only.
    give(&h, "other", AgentLevel::Run, ada, ada).await;
    let strange = agent_keys_create(&signed.context(), "bot", "pay", "ci", None)
        .await
        .unwrap_err();
    let missing = agent_keys_create(&signed.context(), "nope", "pay", "ci", None)
        .await
        .unwrap_err();
    assert_eq!(strange.exit, missing.exit, "{strange:?} {missing:?}");
    assert_eq!(
        strange.message.replace("bot", "X"),
        missing.message.replace("nope", "X")
    );
    let strange = agent_keys_list(&signed.context(), "bot", false)
        .await
        .unwrap_err();
    let missing = agent_keys_list(&signed.context(), "nope", false)
        .await
        .unwrap_err();
    assert_eq!(
        strange.message.replace("bot", "X"),
        missing.message.replace("nope", "X")
    );
    // A name that could change the path never leaves the machine.
    for bad in ["../me", "..", ".", "%2e%2e"] {
        let e = agent_keys_list(&signed.context(), bad, false)
            .await
            .unwrap_err();
        assert_eq!(e.exit, Exit::Usage, "{bad}: {e:?}");
    }
}

#[tokio::test]
async fn a_key_for_an_environment_i_cannot_use_gets_the_answer_for_a_missing_one() {
    let h = server().await;
    let (ada, signed) = sign_in(&h, "ada@example.com", &["eng"]).await;
    world(&h, ada).await;
    give(&h, "bot", AgentLevel::Run, ada, ada).await;
    let mut spec = EnvironmentSpec::new(EnvName::parse("hr").unwrap());
    spec.access_groups = vec!["github/sales".into()];
    spec.owner = Some(ada);
    h.store
        .upsert_environment(spec, ada, &AuditContext::system())
        .await
        .unwrap();
    let hr = agent_keys_create(&signed.context(), "bot", "hr", "ci", None)
        .await
        .unwrap_err();
    let nope = agent_keys_create(&signed.context(), "bot", "nope", "ci", None)
        .await
        .unwrap_err();
    assert_eq!(
        hr.message.replace("hr", "X"),
        nope.message.replace("nope", "X")
    );
}
