//! What sign-in, sessions and connected accounts leave in the audit store:
//! each written in the transaction of the change it records (D358, D376).

mod common;

use std::collections::{BTreeMap, HashSet};

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{CheckedEntry, EntrySpec, McpRuntime, McpServerSpec, SignIn};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::{Actor, AuditContext, Credential, CredentialKind, EnvRef, REASONS};
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sekisho_store::{
    ChangeKind, ConnectionKey, ConsentAbout, EntryKey, EnvironmentSpec, FoundEntry, IssuedBy,
    NewCode, NewConnection, NewConsent, NewSource, RefreshCheck, SignedInVia, Store, StoreError,
    SyncFound, SyncOutcome, SyncRecord,
};
use sekisho_testkit::audit::{AuditRow, rows};
use sekisho_testkit::keys::in_a_month;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use tokio_stream::StreamExt;
use url::Url;
use uuid::Uuid;

const CLI: &str = "sekisho-cli";
const ISSUER: &str = "https://auth.example.com";
const URL: &str = "https://mcp.example.com/issues";

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// `who` signed in with the session `s1`, from one address and browser.
fn by(id: Uuid, email: &str) -> AuditContext {
    AuditContext {
        actor: Actor::person(id, email),
        credential: Some(Credential {
            kind: CredentialKind::Session,
            id: "s1".into(),
        }),
        client_address: Some("192.0.2.7".parse().unwrap()),
        user_agent: Some("a browser".into()),
        request_id: None,
    }
}

/// The same address and browser, with nobody known.
fn nobody() -> AuditContext {
    by(Uuid::nil(), "").acting(Actor::anonymous(), None)
}

async fn events(store: &Store, name: &str) -> Vec<AuditRow> {
    let mut rows = rows(store.pool()).await;
    rows.retain(|r| r.event == name);
    rows
}

fn details(row: &AuditRow) -> Value {
    serde_json::from_str(&row.details).unwrap()
}

/// The one record of `name` whose reason is `reason`.
async fn one(store: &Store, name: &str, reason: &str) -> AuditRow {
    let mut rows = events(store, name).await;
    rows.retain(|r| r.reason.as_deref() == Some(reason));
    assert_eq!(rows.len(), 1, "{name} for {reason}: {rows:#?}");
    rows.remove(0)
}

// Sessions.

async fn session(store: &Store, user: Uuid, at: OffsetDateTime) -> (Uuid, String) {
    let (session, token) = store
        .create_session(user, CLI, at, &nobody())
        .await
        .unwrap();
    (session.id, token)
}

#[tokio::test]
async fn each_way_a_session_ends_is_recorded_once() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    let admins = by(admin, "admin@example.com");
    let system = nobody().acting(Actor::system(), None);
    let t = now();
    store
        .ensure_partitions(t - Duration::days(40))
        .await
        .unwrap();

    // Each reason: whose session ends, and who ended it.
    let mut expected: BTreeMap<&str, (Uuid, Uuid, &str)> = BTreeMap::new();
    let ways = [
        ("revoked", "person"),
        ("disabled", "admin"),
        ("offboarded", "admin"),
        ("password_reset", "admin"),
        ("connector_deleted", "admin"),
        ("idp_refused", "system"),
        ("absolute_limit", "system"),
        ("reused", "system"),
        ("code_reused", "system"),
    ];
    for (reason, actor) in ways {
        let email = format!("{reason}@example.com");
        let user = common::person(&store, &email, &["eng"]).await;
        let started = if reason == "absolute_limit" {
            t - Duration::days(8)
        } else {
            t - Duration::hours(1)
        };
        let (id, token) = session(&store, user, started).await;
        expected.insert(reason, (user, id, actor));
        match reason {
            "revoked" => assert!(
                store
                    .end_session_by_refresh(&token, CLI, t, &nobody())
                    .await
                    .unwrap()
            ),
            "disabled" => store.set_disabled(&user, true, t, &admins).await.unwrap(),
            "offboarded" => {
                store.offboard(&user, None, t, &admins).await.unwrap();
            }
            "password_reset" => {
                store
                    .end_user_sessions(&user, reason, t, &admins)
                    .await
                    .unwrap();
            }
            "connector_deleted" => {
                sqlx::query("update users set dex_connector = 'gone' where id = $1")
                    .bind(user)
                    .execute(store.pool())
                    .await
                    .unwrap();
                assert_eq!(
                    store.connector_deleted("gone", t, &admins).await.unwrap(),
                    1
                );
            }
            "idp_refused" => common::idp_refuses(&store, &sb, user, t, &system).await,
            "absolute_limit" => assert!(matches!(
                store.begin_refresh(&token, CLI, t, &system).await.unwrap(),
                RefreshCheck::Expired
            )),
            "reused" => {
                let check = store
                    .begin_refresh(&token, CLI, t - Duration::minutes(1), &system)
                    .await
                    .unwrap();
                let RefreshCheck::Live(mut lock) = check else {
                    panic!("{check:?}")
                };
                lock.rotate(t - Duration::minutes(1)).await.unwrap();
                lock.commit().await.unwrap();
                assert!(matches!(
                    store.begin_refresh(&token, CLI, t, &system).await.unwrap(),
                    RefreshCheck::Reused
                ));
            }
            "code_reused" => {
                let code = store
                    .save_code(
                        NewCode {
                            client_id: CLI.into(),
                            redirect_uri: "http://127.0.0.1:1/callback".into(),
                            code_challenge: "challenge".into(),
                            user,
                            resource: None,
                        },
                        t,
                    )
                    .await
                    .unwrap();
                assert!(store.take_code(&code, t, &system).await.unwrap().is_some());
                assert!(
                    store
                        .record_code_session(&code, id, t, &system)
                        .await
                        .unwrap()
                );
                assert!(store.take_code(&code, t, &system).await.unwrap().is_none());
            }
            other => unreachable!("{other}"),
        }
        // Again changes nothing, so it records nothing.
        assert!(!store.end_session(&id, "revoked", t, &admins).await.unwrap());
    }

    let ended = events(&store, "session.ended").await;
    assert_eq!(ended.len(), ways.len(), "one record each: {ended:#?}");
    for (reason, (user, id, actor)) in &expected {
        let row = one(&store, "session.ended", reason).await;
        let stored: String = sqlx::query_scalar("select end_reason from sessions where id = $1")
            .bind(id)
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert_eq!(&stored, reason);
        assert!(REASONS.contains(reason));
        assert_eq!(row.outcome, "success");
        // Whose session it was.
        assert_eq!(row.target_kind.as_deref(), Some("person"));
        assert_eq!(row.target_id, Some(user.to_string()));
        assert_eq!(row.target_name, Some(format!("{reason}@example.com")));
        assert_eq!(details(&row)["session"], json!(id));
        assert_eq!(details(&row)["client_id"], CLI);
        // Who ended it, and from where.
        let credential = row.credential_id.as_deref();
        match *actor {
            "person" => {
                assert_eq!(row.actor_id, Some(*user));
                assert_eq!(credential, Some(id.to_string().as_str()));
            }
            "admin" => {
                assert_eq!(row.actor_id, Some(admin));
                assert_eq!(row.actor_name.as_deref(), Some("admin@example.com"));
                assert_eq!(credential, Some("s1"));
            }
            _ => {
                assert_eq!(row.actor_kind, "system");
                assert_eq!((row.actor_id, credential), (None, None));
            }
        }
        assert_eq!(row.client_address.as_deref(), Some("192.0.2.7"));
    }
}

#[tokio::test]
async fn an_opened_session_is_recorded_with_who_opened_it() {
    let (store, _) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ctx = nobody().acting(Actor::person(ada, "ada@example.com"), None);
    let resource = "https://gw.example.com/env/dev/mcp";
    let (session, token) = store
        .create_session_for(ada, "editor", Some(resource), now(), &ctx)
        .await
        .unwrap();
    let opened = events(&store, "session.opened").await;
    assert_eq!(opened.len(), 1, "{opened:#?}");
    let row = &opened[0];
    assert_eq!(row.outcome, "success");
    assert_eq!(row.actor_id, Some(ada));
    assert_eq!(row.credential_kind.as_deref(), Some("session"));
    assert_eq!(row.credential_id, Some(session.id.to_string()));
    assert_eq!(
        details(row),
        json!({"client_id": "editor", "resource": resource})
    );
    assert!(!row.text.contains(&token));
}

/// Gives `user` this many sessions whose time was up at `end`.
async fn past_their_end(store: &Store, user: Uuid, count: i32, end: OffsetDateTime) {
    let sql = "insert into sessions (user_id, client_id, refresh_sha256, absolute_expires_at, \
               created_at) select $1, 'sekisho-cli', sha256(i::text::bytea), $2, $3 \
               from generate_series(1, $4) i";
    sqlx::query(sql)
        .bind(user)
        .bind(end)
        .bind(end - Duration::days(7))
        .bind(count)
        .execute(store.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn sessions_past_their_end_are_each_recorded_once() {
    let (store, _) = common::store().await;
    let t = now();
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    // More than one transaction ends.
    let end = (t - Duration::hours(1)).replace_nanosecond(0).unwrap();
    past_their_end(&store, ada, 600, end).await;
    let (open, _) = session(&store, ada, t).await;

    // Two replicas at once share them out.
    let system = AuditContext::system();
    let (a, b) = tokio::join!(
        store.end_expired_sessions(t, &system),
        store.end_expired_sessions(t, &system)
    );
    assert_eq!(a.unwrap() + b.unwrap(), 600);

    let ended = events(&store, "session.ended").await;
    let sessions: HashSet<String> = ended
        .iter()
        .map(|r| details(r)["session"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!((ended.len(), sessions.len()), (600, 600));
    assert!(!sessions.contains(&open.to_string()));
    let row = &ended[0];
    assert_eq!(row.reason.as_deref(), Some("absolute_limit"));
    assert_eq!(row.actor_kind, "system");
    assert_eq!((row.actor_id, &row.credential_id), (None, &None));
    assert_eq!(row.target_id, Some(ada.to_string()));
    // When its time was up, not when Sekisho noticed.
    assert_eq!(
        details(row),
        json!({
            "session": details(row)["session"], "client_id": CLI,
            "expired_at": end.format(&Rfc3339).unwrap(),
        })
    );

    // Ended now, so kept another seven days, then deleted without a word.
    let left = || async {
        sqlx::query_scalar::<_, i64>(
            "select count(*) from sessions where end_reason = 'absolute_limit'",
        )
        .fetch_one(store.pool())
        .await
        .unwrap()
    };
    assert_eq!(left().await, 600);
    for (days, kept) in [(6, 600), (8, 0)] {
        store
            .purge_sign_in_records(t + Duration::days(days))
            .await
            .unwrap();
        assert_eq!(left().await, kept, "after {days} days");
    }
    assert_eq!(events(&store, "session.ended").await.len(), 600);
}

/// One look ends them all, however many transactions that takes.
#[tokio::test]
async fn one_replica_ends_every_session_past_its_end() {
    let (store, _) = common::store().await;
    let t = now();
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    past_their_end(&store, ada, 501, t).await;
    let system = AuditContext::system();
    assert_eq!(store.end_expired_sessions(t, &system).await.unwrap(), 501);
    assert_eq!(events(&store, "session.ended").await.len(), 501);
}

/// The hooks hear of it: they cut what runs on a session that ended.
#[tokio::test]
async fn sessions_past_their_end_are_announced() {
    let (store, _) = common::store().await;
    let t = now();
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let system = AuditContext::system();
    session(&store, ada, t).await;
    let mut changes = store.listen().await.unwrap();
    // None is due: nothing to say.
    assert_eq!(store.end_expired_sessions(t, &system).await.unwrap(), 0);
    let late = t + Duration::days(7);
    store.ensure_partitions(late).await.unwrap();
    assert_eq!(store.end_expired_sessions(late, &system).await.unwrap(), 1);
    let change = tokio::time::timeout(std::time::Duration::from_secs(2), changes.next());
    assert_eq!(change.await.unwrap(), Some(ChangeKind::Sessions));
}

#[tokio::test]
async fn ending_3000_sessions_at_once_records_each() {
    let (store, _) = common::store().await;
    let t = now();
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let bob = common::person(&store, "bob@example.com", &["eng"]).await;
    for user in [ada, bob] {
        sqlx::query(
            "insert into sessions (user_id, client_id, refresh_sha256, absolute_expires_at, \
             created_at) select $1, 'sekisho-cli', sha256(($1::text || i)::bytea), $2, $3 \
             from generate_series(1, 1500) i",
        )
        .bind(user)
        .bind(t + Duration::days(1))
        .bind(t)
        .execute(store.pool())
        .await
        .unwrap();
    }
    let admin = common::admin(&store).await;
    let ended = store
        .connector_deleted("github", t, &by(admin, "admin@example.com"))
        .await
        .unwrap();
    assert_eq!(ended, 3000);
    let ended = events(&store, "session.ended").await;
    let sessions: HashSet<String> = ended
        .iter()
        .map(|r| details(r)["session"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!((ended.len(), sessions.len()), (3000, 3000));
    let ada = ada.to_string();
    let hers = ended
        .iter()
        .filter(|r| r.target_id.as_ref() == Some(&ada))
        .count();
    assert_eq!(hers, 1500);
}

// Signing in, and MCP clients.

#[tokio::test]
async fn a_sign_in_is_recorded_with_its_last_write() {
    let (store, sb) = common::store().await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ctx = nobody().acting(Actor::person(ada, "ada@example.com"), None);
    let via = SignedInVia {
        flow: "code",
        client_id: "editor",
    };
    store
        .save_dex_token(&sb, ada, "dex-refresh", Some(via), now(), &ctx)
        .await
        .unwrap();
    let rows = events(&store, "auth.succeeded").await;
    assert_eq!(rows.len(), 1, "{rows:#?}");
    assert_eq!(rows[0].actor_id, Some(ada));
    assert_eq!(
        details(&rows[0]),
        json!({"connector": "github", "flow": "code", "client_id": "editor"})
    );
    assert!(!rows[0].text.contains("dex-refresh"));

    // Nobody to sign in: neither the token nor a success.
    let gone = Uuid::new_v4();
    let refused = store
        .save_dex_token(&sb, gone, "dex-refresh", Some(via), now(), &ctx)
        .await;
    assert!(matches!(refused, Err(StoreError::NotFound)), "{refused:?}");
    assert_eq!(events(&store, "auth.succeeded").await.len(), 1);
}

#[tokio::test]
async fn a_device_is_recorded_once_when_approved() {
    let (store, _) = common::store().await;
    let t = now();
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ctx = nobody().acting(Actor::person(ada, "ada@example.com"), None);
    let device = |code: String| {
        let store = &store;
        async move { store.device_by_user_code(&code, t).await.unwrap().unwrap() }
    };
    let approved = device(store.create_device(CLI, t).await.unwrap().user_code).await;
    assert!(store.approve_device(&approved, ada, t, &ctx).await.unwrap());
    // No longer pending: no second sign-in.
    assert!(!store.approve_device(&approved, ada, t, &ctx).await.unwrap());
    assert!(!store.deny_device(&approved).await.unwrap());
    let succeeded = events(&store, "auth.succeeded").await;
    assert_eq!(succeeded.len(), 1, "{succeeded:#?}");
    assert_eq!(details(&succeeded[0])["flow"], "device");

    // Whoever turns a device down records it, so that it collapses.
    let denied = device(store.create_device(CLI, t).await.unwrap().user_code).await;
    for wrote in [true, false] {
        assert_eq!(store.deny_device(&denied).await.unwrap(), wrote);
    }
    assert!(events(&store, "auth.failed").await.is_empty());
}

#[tokio::test]
async fn a_client_and_the_answers_to_it_are_recorded() {
    let (store, _) = common::store().await;
    let t = now();
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ctx = by(ada, "ada@example.com");
    let redirect = "http://127.0.0.1:1/callback";
    let client = store
        .register_oauth_client("Editor", &strings(&[redirect]), t, &nobody())
        .await
        .unwrap();
    let registered = events(&store, "account.client_registered").await;
    assert_eq!(registered.len(), 1, "{registered:#?}");
    assert_eq!(registered[0].actor_kind, "anonymous");
    assert_eq!(registered[0].target_id.as_deref(), Some(client.as_str()));
    assert_eq!(registered[0].target_name.as_deref(), Some("Editor"));
    assert_eq!(
        details(&registered[0]),
        json!({"redirect_uris": [redirect]})
    );

    let consent = || {
        store.save_consent(
            NewConsent {
                user: ada,
                client_id: client.clone(),
                client_name: "Editor".into(),
                redirect_uri: redirect.into(),
                client_state: Some("client-state".into()),
                code_challenge: "client-challenge".into(),
                resource: "https://gw.example.com/env/dev/mcp".into(),
                browser_sha256: [7; 32],
            },
            t,
        )
    };
    let env = Uuid::new_v4();
    let about = ConsentAbout {
        registered: "registered",
        environment: Some(EnvRef {
            id: env,
            name: "dev".into(),
        }),
    };
    let id = consent().await.unwrap();
    for wrote in [true, false] {
        let answer = store.approve_consent(&id, t, &about, &ctx).await.unwrap();
        assert_eq!(answer, wrote);
    }
    // Cancelled after it was approved, then one denied outright; each once.
    let denied = consent().await.unwrap();
    for id in [&id, &denied] {
        for wrote in [true, false] {
            let answer = store.delete_consent(id, t, &about, &ctx).await.unwrap();
            assert_eq!(answer, wrote);
        }
    }

    let approved = events(&store, "account.client_approved").await;
    assert_eq!(approved.len(), 1, "{approved:#?}");
    let refused = events(&store, "account.client_denied").await;
    assert_eq!(refused.len(), 2, "{refused:#?}");
    for row in [
        approved[0].clone(),
        one(&store, "account.client_denied", "cancelled").await,
        one(&store, "account.client_denied", "denied").await,
    ] {
        assert_eq!(row.actor_id, Some(ada));
        assert_eq!(row.credential_id.as_deref(), Some("s1"));
        assert_eq!(row.target_kind.as_deref(), Some("client"));
        assert_eq!(row.target_id.as_deref(), Some(client.as_str()));
        assert_eq!(row.target_name.as_deref(), Some("Editor"));
        assert_eq!(row.environment_name.as_deref(), Some("dev"));
        assert_eq!(
            details(&row),
            json!({"registered": "registered", "redirect_uri": redirect})
        );
        for secret in ["client-state", "client-challenge", &id, &denied] {
            assert!(!row.text.contains(secret), "{secret} in {}", row.text);
        }
    }
}

// Connections.

fn server_at(url: &str) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::McpServer,
        name: EntryName::parse("issues").unwrap(),
        path: "issues.yaml".into(),
        spec: EntrySpec::McpServer(McpServerSpec {
            description: "The issues server.".into(),
            runtime: McpRuntime::Remote { url: url.into() },
            config: Vec::new(),
            tool_preview: Vec::new(),
            unsupported_tools: Vec::new(),
            static_oauth: false,
            oauth_scopes: None,
            sign_in: SignIn::Oauth,
            instructions: Default::default(),
        }),
        files: Vec::new(),
    }
}

/// The source `tools`, with one server, `issues`.
async fn catalog(store: &Store, sb: &SecretBox) {
    let admin = common::admin(store).await;
    store
        .add_source(
            sb,
            NewSource {
                name: SourceName::parse("tools").unwrap(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse("https://git.example.com/tools.git", false).unwrap(),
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
    sync(store, sb, "c1", URL).await;
}

/// A source's first sync applies itself; later ones wait for `apply_source`.
async fn sync(store: &Store, sb: &SecretBox, commit: &str, url: &str) {
    let record = SyncRecord {
        settings_at: None,
        commit: Some(commit.into()),
        started_at: now(),
        finished_at: now(),
        outcome: SyncOutcome::Ok(SyncFound {
            entries: vec![FoundEntry::from_checked(server_at(url))],
            refused: Vec::new(),
            warnings: Vec::new(),
            vmcps: Vec::new(),
            environments: Value::Null,
        }),
    };
    let report = store
        .record_sync(
            sb,
            &SourceName::parse("tools").unwrap(),
            record,
            now() + Duration::hours(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
}

/// Saves an environment with the server `issues` under `cap`.
async fn environment(store: &Store, name: &str, cap: Option<&[&str]>, ctx: &AuditContext) -> Uuid {
    let admin = common::admin(store).await;
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                mcp_servers: vec![McpServerUse {
                    server: EntryRef::parse("issues").unwrap(),
                    tools: None,
                    scopes: cap.map(strings),
                }],
                ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
            },
            admin,
            ctx,
        )
        .await
        .unwrap()
        .id
}

async fn key_for(store: &Store, env: Uuid, user: Uuid) -> ConnectionKey {
    let server = store
        .env_servers(&[env])
        .await
        .unwrap()
        .remove(&env)
        .unwrap()
        .unwrap()
        .remove(0);
    ConnectionKey {
        user,
        entry: server.entry_id,
        url: server.url,
        cap: server.cap,
    }
}

fn tokens(scopes: &[&str]) -> NewConnection {
    NewConnection {
        access: Secret::new("access-token"),
        refresh: Some(Secret::new("refresh-token")),
        expires_at: Some(now() + Duration::hours(1)),
        scopes: strings(scopes),
        issued_by: None,
    }
}

fn issues() -> EntryKey {
    EntryKey {
        kind: EntryKind::McpServer,
        source: SourceName::parse("tools").unwrap(),
        name: EntryName::parse("issues").unwrap(),
    }
}

/// Connects `user` to the environment's server, and returns the connection.
async fn connect(store: &Store, sb: &SecretBox, env: Uuid, user: Uuid) -> Uuid {
    let key = key_for(store, env, user).await;
    store
        .save_connection(sb, &key, tokens(&["read"]), 0, &nobody())
        .await
        .unwrap();
    store
        .connections(user)
        .await
        .unwrap()
        .iter()
        .find(|c| c.cap == key.cap)
        .unwrap()
        .id
}

#[tokio::test]
async fn each_way_a_connection_ends_is_recorded_with_its_reason() {
    let ways = [
        ("by_person", "by_person"),
        ("offboarded", "offboarded"),
        ("disabled", "disabled"),
        ("idp_refused", "idp_refused"),
        ("connector_deleted", "connector_deleted"),
        ("source_removed", "source_removed"),
        ("client_removed", "client_removed"),
        ("environment deleted", "no_environment"),
        ("a wider cap", "cap_changed"),
        ("a narrower cap", "cap_changed"),
        ("another URL", "server_moved"),
    ];
    for (way, reason) in ways {
        let (store, sb) = common::store().await;
        let admin = common::admin(&store).await;
        let admins = by(admin, "admin@example.com");
        catalog(&store, &sb).await;
        let env = environment(&store, "dev", Some(&["read", "write"]), &admins).await;
        let ada = common::person(&store, "ada@example.com", &["eng"]).await;
        let id = if way == "client_removed" {
            // Only a connection made through the admin's client goes with it.
            let client = store
                .set_admin_oauth_client(
                    &sb,
                    &issues(),
                    ISSUER,
                    "sekisho",
                    &Secret::new("s1"),
                    &AuditContext::system(),
                )
                .await
                .unwrap();
            let key = key_for(&store, env, ada).await;
            let connection = NewConnection {
                issued_by: Some(IssuedBy {
                    client,
                    issuer: ISSUER.into(),
                    token_endpoint: Url::parse("https://auth.example.com/token").unwrap(),
                    revocation_endpoint: None,
                    resource: URL.into(),
                    secret_in_body: false,
                }),
                ..tokens(&["read"])
            };
            store
                .save_connection(&sb, &key, connection, 0, &nobody())
                .await
                .unwrap();
            store.connections(ada).await.unwrap()[0].id
        } else {
            connect(&store, &sb, env, ada).await
        };
        let t = now();
        let tools = SourceName::parse("tools").unwrap();
        match way {
            "by_person" => {
                let ended = store
                    .disconnect(&sb, ada, id, &by(ada, "ada@example.com"))
                    .await
                    .unwrap();
                assert!(ended.is_some());
            }
            "offboarded" => {
                store.offboard(&ada, None, t, &admins).await.unwrap();
            }
            "disabled" => store.set_disabled(&ada, true, t, &admins).await.unwrap(),
            "idp_refused" => common::idp_refuses(&store, &sb, ada, t, &admins).await,
            "connector_deleted" => {
                store.connector_deleted("github", t, &admins).await.unwrap();
            }
            "source_removed" => {
                // A source an environment uses can't be deleted, and one that
                // stops using it ends its connections: this is what a sign-in
                // that finished just after that left behind.
                sqlx::query("delete from environments where id = $1")
                    .bind(env)
                    .execute(store.pool())
                    .await
                    .unwrap();
                store.delete_source(&tools, &admins).await.unwrap();
            }
            "client_removed" => {
                store
                    .delete_admin_oauth_client(&issues(), &admins)
                    .await
                    .unwrap();
            }
            "environment deleted" => {
                store
                    .delete_environment(&EnvName::parse("dev").unwrap(), &admins)
                    .await
                    .unwrap();
            }
            "a wider cap" => {
                environment(&store, "dev", Some(&["read", "write", "admin"]), &admins).await;
            }
            "a narrower cap" => {
                environment(&store, "dev", Some(&["read"]), &admins).await;
            }
            "another URL" => {
                sync(&store, &sb, "c2", "https://mcp.example.com/moved").await;
                store.apply_source(&tools, t, &admins).await.unwrap();
            }
            other => unreachable!("{other}"),
        }
        assert!(store.connections(ada).await.unwrap().is_empty(), "{way}");

        let ended = events(&store, "account.disconnected").await;
        assert_eq!(ended.len(), 1, "{way}: {ended:#?}");
        let row = &ended[0];
        assert_eq!(row.reason.as_deref(), Some(reason), "{way}");
        assert!(REASONS.contains(&reason));
        assert_eq!(row.outcome, "success");
        let actor = if way == "by_person" { ada } else { admin };
        assert_eq!(row.actor_id, Some(actor), "{way}");
        assert_eq!(row.target_kind.as_deref(), Some("person"));
        assert_eq!(row.target_id, Some(ada.to_string()));
        assert_eq!(row.target_name.as_deref(), Some("ada@example.com"));
        assert_eq!(
            details(row),
            json!({"connection": id, "server": "issues@tools", "url": URL, "scopes": ["read"]}),
            "{way}"
        );
        for secret in ["access-token", "refresh-token"] {
            assert!(!row.text.contains(secret));
        }
    }
}

/// A session that runs out says nothing about its person: they sign in again,
/// and their keys and connected accounts work meanwhile.
#[tokio::test]
async fn a_sessions_limit_leaves_keys_and_connected_accounts() {
    let (store, sb) = common::store().await;
    let system = AuditContext::system();
    catalog(&store, &sb).await;
    let env = environment(&store, "dev", None, &system).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let account = connect(&store, &sb, env, ada).await;
    let dev = EnvName::parse("dev").unwrap();
    store
        .create_key(&dev, ada, "ci", in_a_month(), &system)
        .await
        .unwrap();
    let t = now();
    let long_ago = t - Duration::days(8);
    store.ensure_partitions(long_ago).await.unwrap();
    let (_, token) = session(&store, ada, long_ago).await;
    session(&store, ada, long_ago).await;

    for way in ["a refresh", "the minute's look"] {
        if way == "a refresh" {
            let check = store.begin_refresh(&token, CLI, t, &system).await.unwrap();
            assert!(matches!(check, RefreshCheck::Expired), "{check:?}");
        } else {
            assert_eq!(store.end_expired_sessions(t, &system).await.unwrap(), 1);
        }
        let accounts = store.connections(ada).await.unwrap();
        let accounts: Vec<Uuid> = accounts.iter().map(|c| c.id).collect();
        assert_eq!(accounts, [account], "{way}");
        let keys = store.list_user_keys(&ada).await.unwrap();
        assert_eq!(keys.len(), 1, "{way}");
        assert_eq!((keys[0].revoked_at, keys[0].suspended), (None, false));
        let person = store.user(&ada).await.unwrap();
        assert!(person.idp_refused_at.is_none(), "{way}");
        for event in ["account.disconnected", "key.revoked"] {
            assert!(events(&store, event).await.is_empty(), "{event}: {way}");
        }
    }
    assert_eq!(events(&store, "session.ended").await.len(), 2);
}

#[tokio::test]
async fn a_new_connection_is_recorded_and_says_what_it_replaced() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb).await;
    let env = environment(&store, "dev", None, &nobody()).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ctx = nobody().acting(Actor::person(ada, "ada@example.com"), None);
    let key = key_for(&store, env, ada).await;
    for scopes in [&["read"][..], &["read", "write"]] {
        let generation = store.connection_generation(&key).await.unwrap();
        store
            .save_connection(&sb, &key, tokens(scopes), generation, &ctx)
            .await
            .unwrap();
    }
    let id = store.connections(ada).await.unwrap()[0].id;
    let rows = events(&store, "account.connected").await;
    assert_eq!(rows.len(), 2, "{rows:#?}");
    for (row, scopes, replaced) in [
        (&rows[0], json!(["read"]), false),
        (&rows[1], json!(["read", "write"]), true),
    ] {
        assert_eq!(row.outcome, "success");
        assert_eq!(row.actor_id, Some(ada));
        assert_eq!(row.target_id, Some(ada.to_string()));
        assert_eq!(row.target_name.as_deref(), Some("ada@example.com"));
        let mut want =
            json!({"connection": id, "server": "issues@tools", "url": URL, "scopes": scopes});
        if replaced {
            want["replaced"] = json!(true);
        }
        assert_eq!(details(row), want);
        assert!(!row.text.contains("access-token"));
    }
}

#[tokio::test]
async fn a_rolled_back_connection_leaves_no_record() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb).await;
    let env = environment(&store, "dev", None, &nobody()).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada).await;
    store
        .save_connection(&sb, &key, tokens(&["read", "write"]), 0, &nobody())
        .await
        .unwrap();
    // It started before the one above, and would lose a scope.
    let lost = store
        .save_connection(&sb, &key, tokens(&["read"]), 0, &nobody())
        .await;
    assert!(matches!(lost, Err(StoreError::Conflict(_))), "{lost:?}");
    // A person who may no longer act.
    store
        .set_disabled(&ada, true, now(), &nobody())
        .await
        .unwrap();
    let refused = store
        .save_connection(&sb, &key, tokens(&["read"]), 0, &nobody())
        .await;
    assert!(matches!(refused, Err(StoreError::NotFound)), "{refused:?}");
    assert_eq!(events(&store, "account.connected").await.len(), 1);
}

#[tokio::test]
async fn refreshing_a_connection_records_nothing() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb).await;
    let env = environment(&store, "dev", None, &nobody()).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    connect(&store, &sb, env, ada).await;
    let key = key_for(&store, env, ada).await;
    let before = rows(store.pool()).await.len();
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    lock.replace(&sb, tokens(&["read"])).await.unwrap();
    let mut lock = store.lock_connection(&key).await.unwrap().unwrap();
    lock.try_replace(&sb, &tokens(&["read"])).await.unwrap();
    lock.commit().await.unwrap();
    assert_eq!(rows(store.pool()).await.len(), before);
}

#[tokio::test]
async fn migrate_prunes_in_a_month_without_a_partition() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb).await;
    let env = environment(&store, "dev", None, &nobody()).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    connect(&store, &sb, env, ada).await;
    // An older release left a connection no environment uses, and the server
    // was off when the month began.
    sqlx::query("delete from environments where id = $1")
        .bind(env)
        .execute(store.pool())
        .await
        .unwrap();
    let t = now();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "drop table audit_events_y{}m{:02}",
        t.year(),
        u8::from(t.month())
    )))
    .execute(store.pool())
    .await
    .unwrap();

    store.migrate().await.unwrap();
    assert!(store.connections(ada).await.unwrap().is_empty());
    let row = one(&store, "account.disconnected", "no_environment").await;
    assert_eq!(row.actor_kind, "system");
}
