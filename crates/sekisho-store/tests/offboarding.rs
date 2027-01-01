//! Offboarding and agents (D336): the keys a person made for agents are
//! revoked, and who else holds Run and Manage on each of their agents is
//! said. The person's records stay as they are (D351).

mod common;

use sekisho_core::agents::{AgentLevel, Subject};
use sekisho_core::audit::AuditContext;
use sekisho_core::keys::KeyState;
use sekisho_core::names::{AgentName, EnvName, GroupName};
use sekisho_store::{AgentCover, EnvKey, EnvironmentSpec, Store};
use sekisho_testkit::audit::of;
use sekisho_testkit::keys::in_a_month;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn agent_name(s: &str) -> AgentName {
    AgentName::parse(s).unwrap()
}

async fn team(store: &Store, by: Uuid) -> EnvName {
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into(), "bots".into()],
                ..EnvironmentSpec::new(EnvName::parse("team").unwrap())
            },
            by,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .spec
        .name
}

/// The agents `names` made by `by`, in the group `bots`.
async fn agents(store: &Store, names: &[&str], by: Uuid) -> Vec<sekisho_store::Agent> {
    let bots = GroupName::parse("bots").unwrap();
    store
        .create_group(&bots, &AuditContext::system())
        .await
        .unwrap();
    let mut made = Vec::new();
    for name in names {
        let agent = store
            .create_agent(&agent_name(name), "", by, &AuditContext::system())
            .await
            .unwrap();
        store
            .add_member(&bots, &agent.id, &AuditContext::system())
            .await
            .unwrap();
        made.push(agent);
    }
    made
}

async fn make_key(store: &Store, agent: &AgentName, env: &EnvName, by: Uuid, name: &str) -> EnvKey {
    store
        .create_agent_key(
            agent,
            env,
            by,
            name,
            now() + Duration::days(30),
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .0
}

#[tokio::test]
async fn offboarding_revokes_the_agent_keys_the_person_made() {
    let (store, _sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let bob = common::person(&store, "bob@example.com", &["eng"]).await;
    // Someone else owns the environment, so offboarding Ada needs no new owner.
    let team = team(&store, common::admin(&store).await).await;
    let made = agents(&store, &["alpha", "beta"], ada).await;
    let (alpha, beta) = (&made[0].name, &made[1].name);

    let theirs_1 = make_key(&store, alpha, &team, ada, "a-1").await;
    let theirs_2 = make_key(&store, beta, &team, ada, "b-1").await;
    let bobs = make_key(&store, alpha, &team, bob, "a-bob").await;
    let (own, _) = store
        .create_key(&team, ada, "mine", in_a_month(), &AuditContext::system())
        .await
        .unwrap();

    let out = store
        .offboard(&ada, None, now(), &AuditContext::system())
        .await
        .unwrap();

    // Her own key, and the agents' keys she made, each said apart.
    assert_eq!(out.revoked_keys, std::slice::from_ref(&own.id));
    let mut keys = out.agent_keys.clone();
    keys.sort_by(|a, b| a.1.as_str().cmp(b.1.as_str()));
    assert_eq!(
        keys,
        [
            (theirs_1.id.clone(), alpha.clone()),
            (theirs_2.id.clone(), beta.clone())
        ]
    );
    for id in [&own.id, &theirs_1.id, &theirs_2.id] {
        let (key, _) = store.find_key(id).await.unwrap().unwrap();
        assert!(key.revoked_at.is_some(), "{id} is revoked");
    }
    // Bob's key for the same agent is untouched.
    let (kept, _) = store.find_key(&bobs.id).await.unwrap().unwrap();
    assert_eq!(kept.revoked_at, None);
    assert_eq!(kept.creator, Some(bob));

    // Each revocation of an agent's key is recorded, with its creator.
    let revoked = of(store.pool(), "agent_key.revoked").await;
    assert_eq!(revoked.len(), 2, "{revoked:?}");
    for event in &revoked {
        assert_eq!(event.detail()["created_by"], ada.to_string());
        assert_eq!(event.reason.as_deref(), Some("offboarded"));
    }
    let mut named: Vec<(String, String)> = revoked
        .iter()
        .map(|row| {
            let key = row.detail()["key_id"].as_str().unwrap().to_owned();
            (row.target_name.clone().unwrap(), key)
        })
        .collect();
    named.sort();
    assert_eq!(
        named,
        [
            ("alpha".to_owned(), theirs_1.id.to_string()),
            ("beta".to_owned(), theirs_2.id.to_string())
        ]
    );

    // Coming back doesn't bring the keys back: they were revoked, not only
    // invalid.
    store
        .set_disabled(&ada, false, now(), &AuditContext::system())
        .await
        .unwrap();
    for id in [&theirs_1.id, &theirs_2.id] {
        let (key, _) = store.find_key(id).await.unwrap().unwrap();
        assert!(key.revoked_at.is_some());
    }
}

#[tokio::test]
async fn offboarding_without_agent_keys_says_so() {
    let (store, _sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let out = store
        .offboard(&ada, None, now(), &AuditContext::system())
        .await
        .unwrap();
    assert!(out.agent_keys.is_empty());
    assert!(out.agents.is_empty());
}

#[tokio::test]
async fn offboarding_names_who_else_runs_and_manages_each_agent() {
    let (store, _sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let bob = common::person(&store, "bob@example.com", &["eng"]).await;
    let carol = common::person(&store, "carol@example.com", &["ops"]).await;
    let made = agents(&store, &["alpha", "beta", "gamma", "delta"], bob).await;
    let ops = GroupName::parse("ops").unwrap();
    store
        .create_group(&ops, &AuditContext::system())
        .await
        .unwrap();
    store
        .add_member(&ops, &carol, &AuditContext::system())
        .await
        .unwrap();

    let give = |agent: usize, level: AgentLevel, subject: Subject| {
        let store = store.clone();
        let name = made[agent].name.clone();
        async move {
            store
                .grant_access(&name, level, &subject, bob, &AuditContext::system())
                .await
                .unwrap();
        }
    };
    // alpha: ada has Run and Manage directly; bob Runs it; the group ops
    // Manages it; and github/eng, which ada is in, Runs it.
    give(0, AgentLevel::Run, Subject::User(ada)).await;
    give(0, AgentLevel::Manage, Subject::User(ada)).await;
    give(0, AgentLevel::Run, Subject::User(bob)).await;
    give(0, AgentLevel::Manage, Subject::Group("ops".into())).await;
    give(0, AgentLevel::Run, Subject::Group("github/eng".into())).await;
    // beta: ada only Calls it, and bob Runs it.
    give(1, AgentLevel::Call, Subject::User(ada)).await;
    give(1, AgentLevel::Run, Subject::User(bob)).await;
    // gamma: ada reaches Manage only through a group she is in.
    give(2, AgentLevel::Manage, Subject::Group("github/eng".into())).await;
    // delta: ada has nothing; bob does.
    give(3, AgentLevel::Manage, Subject::User(bob)).await;

    let out = store
        .offboard(&ada, None, now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(
        out.agents,
        vec![
            AgentCover {
                agent: agent_name("alpha"),
                run: vec![Subject::User(bob), Subject::Group("github/eng".into())],
                manage: vec![Subject::Group("ops".into())],
                admins_only: false,
            },
            AgentCover {
                agent: agent_name("beta"),
                run: vec![Subject::User(bob)],
                manage: vec![],
                // Bob still Runs it: only its Manager is gone.
                admins_only: false,
            },
            AgentCover {
                agent: agent_name("gamma"),
                run: vec![],
                manage: vec![Subject::Group("github/eng".into())],
                admins_only: false,
            },
        ]
    );
    // Offboarding takes nothing from anyone else.
    let grants = store.agent_grants(&made[0].name).await.unwrap();
    assert!(
        grants
            .iter()
            .any(|g| g.level == AgentLevel::Run && g.subject == Subject::User(bob))
    );
}

#[tokio::test]
async fn an_agent_with_no_one_else_is_left_with_admins() {
    let (store, _sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let made = agents(&store, &["alpha", "beta"], ada).await;
    // alpha: ada alone Runs and Manages it. beta: ada only Calls it.
    for level in [AgentLevel::Run, AgentLevel::Manage] {
        store
            .grant_access(
                &made[0].name,
                level,
                &Subject::User(ada),
                ada,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    store
        .grant_access(
            &made[1].name,
            AgentLevel::Call,
            &Subject::User(ada),
            ada,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let out = store
        .offboard(&ada, None, now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(
        out.agents,
        vec![
            AgentCover {
                agent: agent_name("alpha"),
                run: vec![],
                manage: vec![],
                admins_only: true,
            },
            AgentCover {
                agent: agent_name("beta"),
                run: vec![],
                manage: vec![],
                admins_only: true,
            },
        ]
    );
}

/// Nothing about the person goes or changes in the audit, the calls or the
/// daily totals: the copied name stays.
#[tokio::test]
async fn offboarding_keeps_the_persons_records() {
    let (store, _sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let at = now();
    for sql in [
        "insert into audit_events (occurred_at, schema_version, event, outcome, actor_kind, \
         actor_id, actor_name, first_seen, last_seen) \
         values ($1, 1, 'key.created', 'success', 'person', $2, 'ada@example.com', $1, $1)",
        "insert into tool_calls (occurred_at, schema_version, kind, actor_kind, actor_id, \
         actor_name, environment_id, environment_name, outcome) \
         values ($1, 1, 'mcp', 'person', $2, 'ada@example.com', gen_random_uuid(), 'team', \
         'success')",
        "insert into model_calls (occurred_at, schema_version, request_id, actor_kind, actor_id, \
         actor_name, environment_id, environment_name, labels, provider, model, input_tokens, \
         output_tokens, priced_by, estimated, tool_name) \
         values ($1, 1, 'r1', 'person', $2, 'ada@example.com', gen_random_uuid(), 'team', '{}', \
         'p', 'm', 1, 1, 'unpriced', false, 'claude-code')",
        "insert into spend_daily (day, payer_id, payer_name, environment_id, key_id, model, \
         tool_name, labels_sha256, labels, environment_name, calls, input_tokens, output_tokens) \
         values (($1 at time zone 'UTC')::date, $2, 'ada@example.com', gen_random_uuid(), '', \
         'm', 'claude-code', sha256(''), '{}', 'team', 1, 1, 1)",
    ] {
        sqlx::query(sql)
            .bind(at)
            .bind(ada)
            .execute(store.pool())
            .await
            .unwrap();
    }
    let hers = async || {
        let mut found = Vec::new();
        for (table, who) in [
            ("audit_events", "actor_id"),
            ("tool_calls", "actor_id"),
            ("model_calls", "actor_id"),
            ("spend_daily", "payer_id"),
        ] {
            let rows: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "select to_jsonb(t)::text from {table} t where {who} = $1 order by 1"
            )))
            .bind(ada)
            .fetch_all(store.pool())
            .await
            .unwrap();
            assert!(rows.iter().any(|row| row.contains("ada@example.com")));
            found.push((table, rows));
        }
        found
    };
    let before = hers().await;
    store
        .offboard(&ada, None, at, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(hers().await, before);
}

/// An audit key outlives its maker (D383): offboarding says which ones they
/// made, for an admin to replace, and leaves them alone.
#[tokio::test]
async fn offboarding_lists_the_audit_keys_made() {
    let (store, _sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &[]).await;
    let bob = common::person(&store, "bob@example.com", &[]).await;
    let ctx = AuditContext::system();
    let mut made = Vec::new();
    for (name, by) in [
        ("siem", ada),
        ("export", ada),
        ("siem", ada),
        ("old", ada),
        ("over", ada),
        ("bobs", bob),
    ] {
        let (key, _) = store.create_audit_key(name, &by, None, &ctx).await.unwrap();
        made.push(key);
    }
    store.revoke_audit_key(&made[3].id, &ctx).await.unwrap();
    sqlx::query(
        "update audit_keys set expires_at = now() - interval '1 minute' where name = 'over'",
    )
    .execute(store.pool())
    .await
    .unwrap();

    let out = store.offboard(&ada, None, now(), &ctx).await.unwrap();
    // By name, then ID.
    let mut siem = [made[0].clone(), made[2].clone()];
    siem.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    let [first, second] = siem;
    assert_eq!(out.audit_keys_made, [made[1].clone(), first, second]);
    for key in &out.audit_keys_made {
        let (kept, _) = store.find_audit_key(&key.id).await.unwrap().unwrap();
        assert_eq!(&kept, key);
        assert_eq!(kept.state(now()), KeyState::Active);
    }
    let left = of(store.pool(), "user.offboarded").await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].detail()["audit_keys_made"], 3);
    assert_eq!(of(store.pool(), "audit_key.revoked").await.len(), 1);
}
