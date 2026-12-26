//! Agents: service accounts that people may Run, Call and Manage (D334,
//! D335), and everything an agent must never be.

mod common;

use std::time::Duration as StdDuration;

use sekisho_catalog::model::{A2aAgentSpec, CheckedEntry, EntrySpec, SkillSpec};
use sekisho_catalog::names::{EntryKind, EntryName, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, GitRef, SourceUrl};
use sekisho_catalog::tree::TreeFile;
use sekisho_core::agents::{AccessGrant, AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_core::secret_box::SecretBox;
use sekisho_store::{
    Agent, ChangeKind, Confirmation, EntryKey, EnvironmentSpec, FieldError, FoundEntry, NewSource,
    SignIn, SignInOutcome, Store, StoreError, SyncFound, SyncOutcome, SyncRecord,
};
use time::{Duration, OffsetDateTime};
use tokio_stream::StreamExt;
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn name(s: &str) -> AgentName {
    AgentName::parse(s).unwrap()
}

fn env(s: &str) -> EnvName {
    EnvName::parse(s).unwrap()
}

fn fields(err: StoreError) -> Vec<String> {
    match err {
        StoreError::Validation(f) => f
            .into_iter()
            .map(|FieldError { field, .. }| field)
            .collect(),
        other => panic!("expected Validation, got {other:?}"),
    }
}

fn message(err: StoreError) -> String {
    match err {
        StoreError::Validation(f) => f.into_iter().map(|e| e.message).collect(),
        other => panic!("expected Validation, got {other:?}"),
    }
}

fn github(subject: &str, groups: &[&str]) -> SignIn {
    SignIn {
        subject: subject.into(),
        email: format!("{subject}@example.com"),
        name: "A person".into(),
        groups: groups.iter().map(|g| (*g).to_owned()).collect(),
        connector_id: "github".into(),
        connector_user_id: subject.into(),
    }
}

fn a2a(name: &str) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::A2aAgent,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::A2aAgent(A2aAgentSpec {
            description: format!("The {name} agent."),
            url: "https://agent.example.com/a2a".into(),
            card_url: None,
            card: None,
            caller_identity: false,
        }),
        files: Vec::new(),
    }
}

fn skill(name: &str) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::Skill,
        name: EntryName::parse(name).unwrap(),
        path: name.into(),
        spec: EntrySpec::Skill(SkillSpec {
            description: format!("The {name} skill."),
            license: None,
            compatibility: None,
        }),
        files: vec![TreeFile {
            path: "SKILL.md".into(),
            bytes: format!("---\nname: {name}\ndescription: The {name} skill.\n---\nDo it.\n")
                .into_bytes(),
            executable: false,
        }],
    }
}

fn new_source(source: &str, kind: SourceKind) -> NewSource {
    NewSource {
        name: SourceName::parse(source).unwrap(),
        kind,
        url: SourceUrl::parse(&format!("https://git.example.com/{source}.git"), false).unwrap(),
        git_ref: Some(GitRef::parse("main").unwrap()),
        folder: Folder::default(),
        username: None,
        token: None,
        allow_private_network: false,
    }
}

/// Adds a source and syncs `entries` into it, applied at once (a source's
/// first sync is).
async fn catalog(
    store: &Store,
    sb: &SecretBox,
    source: &str,
    kind: SourceKind,
    entries: Vec<CheckedEntry>,
) {
    let admin = common::admin(store).await;
    store
        .add_source(sb, new_source(source, kind), admin, &AuditContext::system())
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
            environments: serde_json::Value::Null,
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

fn a2a_key(source: &str, entry: &str) -> EntryKey {
    EntryKey {
        kind: EntryKind::A2aAgent,
        source: SourceName::parse(source).unwrap(),
        name: EntryName::parse(entry).unwrap(),
    }
}

fn skill_key(source: &str, entry: &str) -> EntryKey {
    EntryKey {
        kind: EntryKind::Skill,
        source: SourceName::parse(source).unwrap(),
        name: EntryName::parse(entry).unwrap(),
    }
}

/// A catalog of two A2A agents, `weather` and `planner`, and one skill,
/// `pdf`.
async fn with_entries(store: &Store, sb: &SecretBox) {
    catalog(
        store,
        sb,
        "agents",
        SourceKind::Catalog,
        vec![a2a("weather"), a2a("planner")],
    )
    .await;
    catalog(store, sb, "skills", SourceKind::Skills, vec![skill("pdf")]).await;
}

async fn make(store: &Store, agent: &str, by: Uuid) -> Agent {
    store
        .create_agent(&name(agent), "", by, &AuditContext::system())
        .await
        .unwrap()
}

/// Reads notifications until `kind` arrives, then lets any others queued
/// behind it arrive too, so the next wait starts clean.
async fn saw(rx: &mut (impl tokio_stream::Stream<Item = ChangeKind> + Unpin), kind: ChangeKind) {
    loop {
        let got = tokio::time::timeout(StdDuration::from_secs(10), rx.next())
            .await
            .unwrap_or_else(|_| panic!("a {kind:?} notification"))
            .expect("the stream is open");
        if got == kind {
            break;
        }
    }
    while tokio::time::timeout(StdDuration::from_millis(300), rx.next())
        .await
        .is_ok()
    {}
}

#[tokio::test]
async fn an_agent_is_made_with_a_user_row_of_its_own_kind() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let created = store
        .create_agent(
            &name("report-writer"),
            "Writes the weekly report.",
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(created.name, name("report-writer"));
    assert_eq!(created.description, "Writes the weekly report.");
    assert_eq!(created.entry, None);
    assert_eq!(created.created_by, admin);
    assert!(!created.disabled);

    // The agent's ID is its user row's, of kind "agent".
    let kind: String = sqlx::query_scalar("select kind from users where id = $1")
        .bind(created.id)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(kind, "agent");
    let user = store.user(&created.id).await.unwrap();
    assert!(user.agent);
    assert_eq!(user.email, "");
    assert_eq!(user.name, "report-writer");
    assert!(!user.admin && !user.local);
    assert_eq!(user.dex_subject, None);
    assert_eq!(user.dex_connector, None);
    assert_eq!(user.local_dex_user_id, None);
    assert!(user.idp_groups.is_empty() && user.groups.is_empty());
    assert_eq!(user.disabled_at, None);
    // The person who made it is a person.
    assert!(!store.user(&admin).await.unwrap().agent);

    assert_eq!(store.agent(&name("report-writer")).await.unwrap(), created);
    assert_eq!(store.list_agents().await.unwrap(), vec![created.clone()]);
    assert!(matches!(
        store.agent(&name("nobody")).await,
        Err(StoreError::NotFound)
    ));
}

#[tokio::test]
async fn an_agent_is_made_by_a_person_and_described_within_limits() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let first = make(&store, "first", admin).await;

    // An agent can't make agents; nor can a user that doesn't exist.
    let err = store
        .create_agent(&name("second"), "", first.id, &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["created_by"]);
    let err = store
        .create_agent(&name("second"), "", Uuid::nil(), &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["created_by"]);

    for bad in ["x".repeat(501), "line\u{7}bell".to_owned()] {
        let err = store
            .create_agent(&name("second"), &bad, admin, &AuditContext::system())
            .await
            .unwrap_err();
        assert_eq!(fields(err), ["description"]);
    }
    // A few lines are fine.
    store
        .create_agent(
            &name("second"),
            "Does this.\nAnd that.",
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // Nothing was left behind by the refusals.
    let agents: Vec<String> = store
        .list_agents()
        .await
        .unwrap()
        .iter()
        .map(|a| a.name.to_string())
        .collect();
    assert_eq!(agents, ["first", "second"]);
    let rows: i64 = sqlx::query_scalar("select count(*) from users where kind = 'agent'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 2);

    // Updating the description keeps what isn't named.
    let updated = store
        .update_agent(
            &name("second"),
            Some("Does something else."),
            None,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(updated.description, "Does something else.");
    let kept = store
        .update_agent(&name("second"), None, None, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(kept.description, "Does something else.");
    let err = store
        .update_agent(
            &name("second"),
            Some(&"x".repeat(501)),
            None,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["description"]);
    assert!(matches!(
        store
            .update_agent(&name("nobody"), Some("x"), None, &AuditContext::system())
            .await,
        Err(StoreError::NotFound)
    ));
}

#[tokio::test]
async fn an_agent_is_not_listed_among_people() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let agent = make(&store, "bot", admin).await;
    let ids: Vec<Uuid> = store
        .list_users()
        .await
        .unwrap()
        .iter()
        .map(|u| u.id)
        .collect();
    assert_eq!(ids, [admin], "only the person is listed");
    assert!(!ids.contains(&agent.id));
    // It can still be read by ID: its keys and spend are its own.
    assert!(store.user(&agent.id).await.unwrap().agent);
}

#[tokio::test]
async fn an_agent_cannot_be_made_an_admin() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let agent = make(&store, "bot", admin).await;
    let err = store
        .set_admin(
            &agent.id,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["admin"]);
    assert!(!store.user(&agent.id).await.unwrap().admin);
    // The database refuses it too, whatever writes it.
    let raw = sqlx::query("update users set admin = true where id = $1")
        .bind(agent.id)
        .execute(store.pool())
        .await;
    assert!(raw.is_err(), "the CHECK refuses an admin agent");
    assert!(!store.user(&agent.id).await.unwrap().admin);
    // People are unaffected.
    store
        .set_admin(
            &admin,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn an_agent_cannot_sign_in() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let agent = make(&store, "bot", admin).await;

    // Dex never matches it: by subject a stranger is a new person, and a
    // local account's Dex ID is never an agent's.
    let SignInOutcome::User(stranger) = store
        .sign_in(&github("someone-else", &["eng"]), now())
        .await
        .unwrap()
    else {
        panic!("a new person");
    };
    assert_ne!(stranger.id, agent.id);
    assert!(!stranger.agent);
    let local = SignIn {
        connector_id: "local".into(),
        connector_user_id: agent.id.to_string(),
        ..github("someone-else", &[])
    };
    assert_eq!(
        store.sign_in(&local, now()).await.unwrap(),
        SignInOutcome::UnknownLocalAccount
    );
    assert_eq!(
        store
            .confirm_identity(&agent.id, &github("someone-else", &["eng"]), now())
            .await
            .unwrap(),
        Confirmation::OtherSubject
    );
    // A setup link would make a local account of it.
    let err = store
        .create_setup_link(agent.id, false, now(), &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["user"]);

    // Nothing may give it an identity: the database refuses each.
    for sql in [
        "update users set dex_subject = 'github|bot' where id = $1",
        "update users set dex_connector = 'github' where id = $1",
        "update users set local = true, local_dex_user_id = 'x' where id = $1",
        "update users set local_dex_user_id = 'x' where id = $1",
        "update users set email = 'bot@example.com' where id = $1",
        "update users set idp_groups = '{github/eng}' where id = $1",
    ] {
        let result = sqlx::query(sql).bind(agent.id).execute(store.pool()).await;
        assert!(result.is_err(), "{sql}");
    }
    let user = store.user(&agent.id).await.unwrap();
    assert!(user.agent);
    assert_eq!(user.dex_subject, None);
    assert_eq!(user.email, "");
    // And no person is an agent without being made one: a sign-in is a
    // person.
    assert!(store.user(&stranger.id).await.is_ok_and(|u| !u.agent));
}

#[tokio::test]
async fn an_agent_cannot_own_an_environment_entry_or_source() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    with_entries(&store, &sb).await;
    let agent = make(&store, "bot", admin).await;
    let mentions_agent = |err: StoreError| message(err).contains("agent");

    // Environments: named as the owner, or the actor who becomes it.
    let spec = |n: &str, owner: Option<Uuid>| EnvironmentSpec {
        access_groups: vec!["github/eng".into()],
        owner,
        ..EnvironmentSpec::new(env(n))
    };
    let err = store
        .upsert_environment(
            spec("by-owner", Some(agent.id)),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["owner"]);
    let err = store
        .create_environment(spec("by-actor", None), agent.id, &AuditContext::system())
        .await
        .unwrap_err();
    assert!(mentions_agent(err));
    let err = store
        .check_environment(spec("by-check", Some(agent.id)), admin)
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["owner"]);
    let err = store
        .apply_git_environment(
            spec("by-git", None),
            "by-git.yaml",
            agent.id,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["owner"]);
    assert!(store.list_environments().await.unwrap().is_empty());
    store
        .upsert_environment(spec("mine", None), admin, &AuditContext::system())
        .await
        .unwrap();
    let err = store
        .set_environment_owner(&env("mine"), agent.id, &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["owner"]);
    assert_eq!(
        store.get_environment(&env("mine")).await.unwrap().owner,
        Some(admin)
    );
    // Saving it again with the agent as owner is refused the same.
    let err = store
        .upsert_environment(spec("mine", Some(agent.id)), admin, &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["owner"]);

    // Catalog entries.
    let err = store
        .set_entry_owner(
            &a2a_key("agents", "weather"),
            agent.id,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["owner"]);
    let entry = store
        .get_entry(&a2a_key("agents", "weather"))
        .await
        .unwrap();
    assert_eq!(entry.owner, admin);

    // Sources, and so the entries a later sync finds.
    let err = store
        .add_source(
            &sb,
            new_source("agent-added", SourceKind::Skills),
            agent.id,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["added_by"]);
    assert!(
        store
            .list_sources()
            .await
            .unwrap()
            .iter()
            .all(|s| s.name.as_str() != "agent-added")
    );

    // Offboarding hands a person's things to a person.
    let leaver = common::person(&store, "leaver@example.com", &["eng"]).await;
    store
        .upsert_environment(spec("theirs", Some(leaver)), admin, &AuditContext::system())
        .await
        .unwrap();
    let err = store
        .offboard(&leaver, Some(agent.id), now(), &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["new_owner"]);
    let still = store.user(&leaver).await.unwrap();
    assert_eq!(still.disabled_at, None, "nothing was offboarded");
    assert_eq!(
        store.get_environment(&env("theirs")).await.unwrap().owner,
        Some(leaver)
    );
    // Even with nothing to hand over, an agent is no one's new owner.
    let idle = common::person(&store, "idle@example.com", &[]).await;
    let err = store
        .offboard(&idle, Some(agent.id), now(), &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["new_owner"]);
}

#[tokio::test]
async fn an_agent_cannot_be_given_access_to_an_agent() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let target = make(&store, "target", admin).await;
    let other = make(&store, "other", admin).await;
    let err = store
        .grant_access(
            &name("target"),
            AgentLevel::Run,
            &Subject::User(other.id),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["user"]);
    // An agent may not grant either.
    let err = store
        .grant_access(
            &name("target"),
            AgentLevel::Run,
            &Subject::User(admin),
            other.id,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["granted_by"]);
    // Nor itself.
    let err = store
        .grant_access(
            &name("target"),
            AgentLevel::Manage,
            &Subject::User(target.id),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["user"]);
    assert!(
        store
            .agent_grants(&name("target"))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn access_is_granted_to_people_and_groups_and_revoked() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let ada = common::person(&store, "ada@example.com", &[]).await;
    make(&store, "bot", admin).await;
    let bot = name("bot");

    store
        .grant_access(
            &bot,
            AgentLevel::Run,
            &Subject::User(ada),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .grant_access(
            &bot,
            AgentLevel::Run,
            &Subject::Group("github/acme:eng".into()),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .grant_access(
            &bot,
            AgentLevel::Manage,
            &Subject::Group("eng".into()),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .grant_access(
            &bot,
            AgentLevel::Call,
            &Subject::Group("eng".into()),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // Granting again changes nothing.
    store
        .grant_access(
            &bot,
            AgentLevel::Run,
            &Subject::User(ada),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let mut got = store.agent_grants(&bot).await.unwrap();
    got.sort();
    let mut want = vec![
        AccessGrant {
            level: AgentLevel::Run,
            subject: Subject::User(ada),
        },
        AccessGrant {
            level: AgentLevel::Run,
            subject: Subject::Group("github/acme:eng".into()),
        },
        AccessGrant {
            level: AgentLevel::Manage,
            subject: Subject::Group("eng".into()),
        },
        AccessGrant {
            level: AgentLevel::Call,
            subject: Subject::Group("eng".into()),
        },
    ];
    want.sort();
    assert_eq!(got, want);

    // What a grant may name.
    for bad in ["", "Eng", "github/", "/eng", "local/eng", "a:b", "eng\n"] {
        let err = store
            .grant_access(
                &bot,
                AgentLevel::Run,
                &Subject::Group(bad.into()),
                admin,
                &AuditContext::system(),
            )
            .await
            .unwrap_err();
        assert_eq!(fields(err), ["group"], "{bad:?}");
    }
    let err = store
        .grant_access(
            &bot,
            AgentLevel::Run,
            &Subject::User(Uuid::nil()),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["user"]);
    let err = store
        .grant_access(
            &bot,
            AgentLevel::Run,
            &Subject::User(ada),
            Uuid::nil(),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["granted_by"]);
    assert!(matches!(
        store
            .grant_access(
                &name("nobody"),
                AgentLevel::Run,
                &Subject::User(ada),
                admin,
                &AuditContext::system()
            )
            .await,
        Err(StoreError::NotFound)
    ));
    assert_eq!(store.agent_grants(&bot).await.unwrap().len(), 4);

    // Revoking takes one row, and what isn't there is fine.
    store
        .revoke_access(
            &bot,
            AgentLevel::Run,
            &Subject::User(ada),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .revoke_access(
            &bot,
            AgentLevel::Run,
            &Subject::User(ada),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .revoke_access(
            &bot,
            AgentLevel::Call,
            &Subject::Group("eng".into()),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let mut left = store.agent_grants(&bot).await.unwrap();
    left.sort();
    assert_eq!(left.len(), 2);
    assert!(left.iter().all(|g| g.level != AgentLevel::Call));
    assert!(matches!(
        store
            .revoke_access(
                &name("nobody"),
                AgentLevel::Run,
                &Subject::User(ada),
                &AuditContext::system()
            )
            .await,
        Err(StoreError::NotFound)
    ));
}

#[tokio::test]
async fn two_agents_cannot_share_a_name_or_an_entry() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    with_entries(&store, &sb).await;
    make(&store, "first", admin).await;
    make(&store, "second", admin).await;

    // A name is taken once, and the refused one leaves no user row behind.
    let err = store
        .create_agent(&name("first"), "again", admin, &AuditContext::system())
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    let rows: i64 = sqlx::query_scalar("select count(*) from users where kind = 'agent'")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 2);

    // An entry is one agent's address.
    let weather = a2a_key("agents", "weather");
    let linked = store
        .set_agent_link(&name("first"), Some(&weather), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(linked.entry, Some(weather.clone()));
    let err = store
        .set_agent_link(&name("second"), Some(&weather), &AuditContext::system())
        .await
        .unwrap_err();
    assert!(matches!(err, StoreError::Conflict(_)), "{err:?}");
    assert_eq!(store.agent(&name("second")).await.unwrap().entry, None);
    // Linking the same entry again to the same agent is fine.
    store
        .set_agent_link(&name("first"), Some(&weather), &AuditContext::system())
        .await
        .unwrap();
    // Unlinking frees it.
    let unlinked = store
        .set_agent_link(&name("first"), None, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(unlinked.entry, None);
    let moved = store
        .set_agent_link(&name("second"), Some(&weather), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(moved.entry, Some(weather));
    let listed = store.list_agents().await.unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed[0].entry.is_none() && listed[1].entry.is_some());
}

#[tokio::test]
async fn the_link_must_be_an_a2a_entry() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    with_entries(&store, &sb).await;
    make(&store, "bot", admin).await;
    let bot = name("bot");

    // A skill that exists is no address.
    let err = store
        .set_agent_link(
            &bot,
            Some(&skill_key("skills", "pdf")),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["entry"]);
    // An A2A entry that doesn't exist, or sits in another source, isn't one.
    for key in [
        a2a_key("agents", "nowhere"),
        a2a_key("skills", "weather"),
        a2a_key("skills", "pdf"),
        a2a_key("nosuch", "weather"),
    ] {
        let err = store
            .set_agent_link(&bot, Some(&key), &AuditContext::system())
            .await
            .unwrap_err();
        assert_eq!(fields(err), ["entry"], "{key:?}");
    }
    assert_eq!(store.agent(&bot).await.unwrap().entry, None);
    assert!(matches!(
        store
            .set_agent_link(
                &name("nobody"),
                Some(&a2a_key("agents", "weather")),
                &AuditContext::system()
            )
            .await,
        Err(StoreError::NotFound)
    ));
    // A real one links.
    let linked = store
        .set_agent_link(
            &bot,
            Some(&a2a_key("agents", "planner")),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(linked.entry, Some(a2a_key("agents", "planner")));
    // And a refused change leaves the link as it was.
    let err = store
        .set_agent_link(
            &bot,
            Some(&skill_key("skills", "pdf")),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["entry"]);
    assert_eq!(
        store.agent(&bot).await.unwrap().entry,
        Some(a2a_key("agents", "planner"))
    );
}

#[tokio::test]
async fn disabling_an_agent_is_not_offboarding_it() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let agent = make(&store, "bot", admin).await;

    // Offboarding is for people: it names new owners and ends sessions.
    let err = store
        .offboard(&agent.id, None, now(), &AuditContext::system())
        .await
        .unwrap_err();
    assert_eq!(fields(err), ["user"]);
    let still = store.agent(&name("bot")).await.unwrap();
    assert!(!still.disabled);
    assert_eq!(store.user(&agent.id).await.unwrap().disabled_at, None);

    // Disabling the agent is how it is stopped, and it can be undone.
    let off = store
        .set_agent_disabled(&name("bot"), true, &AuditContext::system())
        .await
        .unwrap();
    assert!(off.disabled);
    assert!(store.user(&agent.id).await.unwrap().disabled_at.is_some());
    assert!(store.agent(&name("bot")).await.unwrap().disabled);
    let on = store
        .set_agent_disabled(&name("bot"), false, &AuditContext::system())
        .await
        .unwrap();
    assert!(!on.disabled);
    assert_eq!(store.user(&agent.id).await.unwrap().disabled_at, None);
    assert!(matches!(
        store
            .set_agent_disabled(&name("nobody"), true, &AuditContext::system())
            .await,
        Err(StoreError::NotFound)
    ));
}

#[tokio::test]
async fn an_agent_may_join_a_group() {
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let agent = make(&store, "bot", admin).await;
    let eng = GroupName::parse("eng").unwrap();
    store
        .create_group(&eng, &AuditContext::system())
        .await
        .unwrap();
    // The store allows it; only the API restricts who adds one (Task 5).
    store
        .add_member(&eng, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    let members = store.list_groups().await.unwrap();
    assert_eq!(members, vec![(eng.clone(), vec![agent.id])]);
    assert_eq!(
        store.user(&agent.id).await.unwrap().groups,
        vec![eng.clone()]
    );
    store
        .remove_member(&eng, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    assert!(store.user(&agent.id).await.unwrap().groups.is_empty());
}

#[tokio::test]
async fn every_write_announces_a_change_to_agents() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    with_entries(&store, &sb).await;
    let mut rx = store.listen().await.unwrap();
    // Drain what setting up announced.
    while tokio::time::timeout(StdDuration::from_millis(500), rx.next())
        .await
        .is_ok()
    {}
    assert_eq!(ChangeKind::parse("agents"), Some(ChangeKind::Agents));
    assert!(ChangeKind::ALL.contains(&ChangeKind::Agents));

    let bot = name("bot");
    store
        .create_agent(&bot, "", admin, &AuditContext::system())
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
    store
        .update_agent(&bot, Some("changed"), None, &AuditContext::system())
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
    store
        .set_agent_link(
            &bot,
            Some(&a2a_key("agents", "weather")),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
    store
        .set_agent_link(&bot, None, &AuditContext::system())
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
    store
        .grant_access(
            &bot,
            AgentLevel::Run,
            &Subject::Group("eng".into()),
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
    store
        .revoke_access(
            &bot,
            AgentLevel::Run,
            &Subject::Group("eng".into()),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
    // Disabling changes who the hooks admit as well.
    store
        .set_agent_disabled(&bot, true, &AuditContext::system())
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
    store
        .set_agent_disabled(&bot, false, &AuditContext::system())
        .await
        .unwrap();
    saw(&mut rx, ChangeKind::Agents).await;
}

#[tokio::test]
async fn the_users_and_agents_migration_checks_an_agent_row() {
    // The kind column only holds the two kinds.
    let (store, _sb) = common::store().await;
    let admin = common::admin(&store).await;
    let err = sqlx::query("update users set kind = 'robot' where id = $1")
        .bind(admin)
        .execute(store.pool())
        .await;
    assert!(err.is_err());
    // A person can't be turned into an agent while it has an identity.
    let err = sqlx::query("update users set kind = 'agent' where id = $1")
        .bind(admin)
        .execute(store.pool())
        .await;
    assert!(err.is_err());
    assert!(!store.user(&admin).await.unwrap().agent);
}

#[tokio::test]
async fn a_source_holding_an_agents_address_cannot_be_deleted() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    with_entries(&store, &sb).await;
    make(&store, "bot", admin).await;
    store
        .set_agent_link(
            &name("bot"),
            Some(&a2a_key("agents", "weather")),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // Deleting the source would open the entry to anyone its environments
    // admit, should the source come back unlinked.
    let err = store
        .delete_source(
            &SourceName::parse("agents").unwrap(),
            &AuditContext::system(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&err, StoreError::InUse(what) if what.contains("agent bot")),
        "{err:?}"
    );
    store
        .set_agent_link(&name("bot"), None, &AuditContext::system())
        .await
        .unwrap();
    store
        .delete_source(
            &SourceName::parse("agents").unwrap(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
}
