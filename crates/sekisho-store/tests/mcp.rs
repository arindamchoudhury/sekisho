//! People's connections to remote MCP servers, and the servers an
//! environment's endpoint has.

mod common;

use sekisho_catalog::environment::McpServerUse;
use sekisho_catalog::model::{
    CheckedEntry, ConfigField, ConfigTarget, EntrySpec, McpRuntime, McpServerSpec, SignIn,
    ToolkitServer, ToolkitSpec,
};
use sekisho_catalog::names::{EntryKind, EntryName, EntryRef, SourceKind, SourceName};
use sekisho_catalog::pins::NpmPackage;
use sekisho_catalog::source::{Folder, SourceUrl};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::EnvName;
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sekisho_store::address::AddressError;
use sekisho_store::{
    ConnectFlow, ConnectionKey, EntryKey, EnvServer, EnvironmentSpec, FoundEntry, IssuedBy,
    NewConnection, NewSource, ServerSignIn, ServerState, Store, StoreError, SyncFound, SyncOutcome,
    SyncRecord, effective_cap, targets,
};
use time::{Duration, OffsetDateTime};
use url::Url;
use uuid::Uuid;

const ISSUER: &str = "https://auth.example.com";

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

fn url_of(name: &str) -> String {
    format!("https://mcp.example.com/{name}")
}

fn server_at(name: &str, url: &str, change: impl FnOnce(&mut McpServerSpec)) -> CheckedEntry {
    let mut spec = McpServerSpec {
        description: format!("The {name} server."),
        runtime: McpRuntime::Remote { url: url.into() },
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

fn server(name: &str) -> CheckedEntry {
    server_at(name, &url_of(name), |_| {})
}

fn header(key: &str, value: Option<&str>, prefix: Option<&str>) -> ConfigField {
    ConfigField {
        key: key.into(),
        name: key.into(),
        description: String::new(),
        required: true,
        sensitive: value.is_none(),
        value: value.map(str::to_owned),
        target: ConfigTarget::Header,
        prefix: prefix.map(str::to_owned),
    }
}

async fn catalog(store: &Store, sb: &SecretBox, name: &str, entries: Vec<CheckedEntry>) {
    let admin = common::admin(store).await;
    store
        .add_source(
            sb,
            NewSource {
                name: SourceName::parse(name).unwrap(),
                kind: SourceKind::Catalog,
                url: SourceUrl::parse(&format!("https://git.example.com/{name}.git"), false)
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
    sync(store, sb, name, "c1", entries).await;
}

/// A source's first sync applies itself; later ones wait for `apply`.
async fn sync(store: &Store, sb: &SecretBox, name: &str, commit: &str, entries: Vec<CheckedEntry>) {
    let record = SyncRecord {
        settings_at: None,
        commit: Some(commit.into()),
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
            &SourceName::parse(name).unwrap(),
            record,
            now() + Duration::hours(1),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
}

async fn update(store: &Store, sb: &SecretBox, entries: Vec<CheckedEntry>) {
    sync(store, sb, "tools", "c2", entries).await;
    store
        .apply_source(
            &SourceName::parse("tools").unwrap(),
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
}

fn uses(server: &str, scopes: Option<&[&str]>) -> McpServerUse {
    McpServerUse {
        server: EntryRef::parse(server).unwrap(),
        tools: None,
        scopes: scopes.map(strings),
    }
}

/// Saves the environment and returns its ID.
async fn environment(store: &Store, name: &str, servers: Vec<McpServerUse>) -> Uuid {
    let admin = common::admin(store).await;
    store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                mcp_servers: servers,
                ..EnvironmentSpec::new(EnvName::parse(name).unwrap())
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .id
}

async fn servers(store: &Store, env: Uuid) -> Vec<EnvServer> {
    store
        .env_servers(&[env])
        .await
        .unwrap()
        .remove(&env)
        .unwrap()
        .unwrap()
}

async fn key_for(store: &Store, env: Uuid, user: Uuid, target: &str) -> ConnectionKey {
    let s = servers(store, env)
        .await
        .into_iter()
        .find(|s| s.target == target)
        .unwrap();
    ConnectionKey {
        user,
        entry: s.entry_id,
        url: s.url,
        cap: s.cap,
    }
}

fn tokens(access: &str, scopes: &[&str], issued_by: Option<IssuedBy>) -> NewConnection {
    NewConnection {
        access: Secret::new(access),
        refresh: Some(Secret::new(format!("{access}-refresh"))),
        expires_at: Some(now() + Duration::hours(1)),
        scopes: strings(scopes),
        issued_by,
    }
}

fn issued_by(client: Uuid) -> IssuedBy {
    IssuedBy {
        client,
        issuer: ISSUER.into(),
        token_endpoint: Url::parse("https://auth.example.com/token").unwrap(),
        revocation_endpoint: Some(Url::parse("https://auth.example.com/revoke").unwrap()),
        resource: "https://mcp.example.com/issues".into(),
        secret_in_body: false,
    }
}

async fn count(store: &Store, table: &str) -> i64 {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!("select count(*) from {table}")))
        .fetch_one(store.pool())
        .await
        .unwrap()
}

fn entry(source: &str, name: &str) -> EntryKey {
    EntryKey {
        kind: EntryKind::McpServer,
        source: SourceName::parse(source).unwrap(),
        name: EntryName::parse(name).unwrap(),
    }
}

#[test]
fn a_target_is_the_entrys_name_unless_that_clashes() {
    let both = |list: &[(&str, &str)]| {
        let forward = targets(list);
        let mut reversed: Vec<_> = list.to_vec();
        reversed.reverse();
        let backward = targets(&reversed).map(|mut t| {
            t.reverse();
            t
        });
        assert_eq!(forward, backward);
        forward
    };
    assert_eq!(
        both(&[("a", "issues"), ("b", "docs")]).unwrap(),
        ["issues", "docs"]
    );
    assert_eq!(
        both(&[("a", "issues"), ("b", "issues")]).unwrap(),
        ["issues-a", "issues-b"]
    );
    assert_eq!(both(&[("a", "sekisho")]).unwrap(), ["sekisho-a"]);
    let clash = both(&[("a", "issues"), ("b", "issues"), ("c", "issues-a")]).unwrap_err();
    assert!(clash.contains("issues-a"), "{clash}");
}

#[test]
fn the_cap_is_what_both_lists_allow() {
    let cap = |entry: Option<&[&str]>, env: Option<&[&str]>| {
        effective_cap(entry.map(strings).as_deref(), env.map(strings).as_deref()).0
    };
    assert_eq!(cap(None, None), None);
    assert_eq!(
        cap(Some(&["b", "a", "b"]), None),
        Some(strings(&["a", "b"]))
    );
    assert_eq!(cap(None, Some(&["a"])), Some(strings(&["a"])));
    assert_eq!(
        cap(Some(&["a", "b"]), Some(&["c", "b"])),
        Some(strings(&["b"]))
    );
    assert_eq!(cap(Some(&["a"]), Some(&["c"])), Some(Vec::new()));
}

#[tokio::test]
async fn an_environments_servers_come_with_their_sign_in() {
    let (store, sb) = common::store().await;
    let with = |name: &str, config: Vec<ConfigField>| {
        server_at(name, &url_of(name), |s| {
            s.sign_in = SignIn::Auto;
            s.config = config;
        })
    };
    catalog(
        &store,
        &sb,
        "tools",
        vec![
            with("unprobed", vec![header("X-Team", Some("a"), None)]),
            with(
                "token",
                vec![header("Authorization", None, Some("Bearer "))],
            ),
            with(
                "two",
                vec![
                    header("X-API-Key", None, None),
                    header("X-User", None, None),
                ],
            ),
            with("bad", vec![header("Mcp-Session-Id", Some("1"), None)]),
            server_at("open", &url_of("open"), |s| s.sign_in = SignIn::None),
            server_at("local", "", |s| {
                s.runtime = McpRuntime::Npx {
                    package: NpmPackage::parse_exact("pkg@1.0.0").unwrap(),
                    args: Vec::new(),
                };
                s.sign_in = SignIn::Auto;
            }),
        ],
    )
    .await;
    let names = ["unprobed", "token", "two", "bad", "open", "local"];
    let env = environment(&store, "dev", names.map(|n| uses(n, None)).to_vec()).await;

    let list = servers(&store, env).await;
    let of = |t: &str| list.iter().find(|s| s.target == t).unwrap();
    assert!(!list.iter().any(|s| s.target == "local"));
    assert_eq!(of("unprobed").sign_in, ServerSignIn::Unknown);
    assert_eq!(
        of("unprobed").fixed_headers,
        [("X-Team".to_owned(), "a".to_owned())]
    );
    assert_eq!(
        of("token").sign_in,
        ServerSignIn::PersonalHeader {
            name: "Authorization".into(),
            prefix: Some("Bearer ".into())
        }
    );
    assert!(matches!(of("two").sign_in, ServerSignIn::Unsupported(_)));
    assert!(matches!(of("bad").sign_in, ServerSignIn::Unsupported(_)));
    assert_eq!(of("open").sign_in, ServerSignIn::None);

    let unprobed = of("unprobed").entry_id;
    store
        .record_server_state(unprobed, &url_of("unprobed"), &ServerState::OAuth)
        .await
        .unwrap();
    assert_eq!(
        servers(&store, env)
            .await
            .iter()
            .find(|s| s.target == "unprobed")
            .unwrap()
            .sign_in,
        ServerSignIn::OAuth
    );

    // Quarantined servers are left out.
    let admin = common::admin(&store).await;
    store
        .quarantine(
            &entry("tools", "open"),
            "broken",
            admin,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(
        !servers(&store, env)
            .await
            .iter()
            .any(|s| s.target == "open")
    );
}

/// A toolkit `name` of these servers, each written `server@source`.
fn toolkit(name: &str, members: &[&str]) -> CheckedEntry {
    CheckedEntry {
        kind: EntryKind::Toolkit,
        name: EntryName::parse(name).unwrap(),
        path: format!("{name}.yaml"),
        spec: EntrySpec::Toolkit(ToolkitSpec {
            description: String::new(),
            mcp_servers: members
                .iter()
                .map(|s| ToolkitServer {
                    server: EntryRef::parse(s).unwrap(),
                    tools: None,
                })
                .collect(),
            a2a_agents: Vec::new(),
            skills: Vec::new(),
            plugins: Vec::new(),
            prompts: Vec::new(),
            instructions: Vec::new(),
        }),
        files: Vec::new(),
    }
}

/// The names `dev` holds in quarantine, sorted.
async fn quarantined(store: &Store) -> Vec<String> {
    let snapshot = store.auth_snapshot(now()).await.unwrap();
    let dev = EnvName::parse("dev").unwrap();
    let mut names: Vec<String> = snapshot
        .quarantined
        .get(&dev)
        .map(|held| held.mcp_servers.iter().cloned().collect())
        .unwrap_or_default();
    names.sort();
    // Nothing held in quarantine is also listed.
    for server in snapshot.mcp_servers.get(&dev).into_iter().flatten() {
        assert!(
            !names.contains(&server.target),
            "{} {names:?}",
            server.target
        );
    }
    names
}

/// The snapshot names what quarantine keeps out of an environment, for the
/// record of a refusal: by every name a caller could use, and never a name a
/// listed server has.
#[tokio::test]
async fn the_auth_snapshot_names_what_quarantine_keeps_out() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    catalog(
        &store,
        &sb,
        "a",
        vec![server("echo"), server("lone"), server("boxed")],
    )
    .await;
    catalog(&store, &sb, "b", vec![server("echo"), server("unused")]).await;
    catalog(
        &store,
        &sb,
        "kits",
        vec![toolkit("kit", &["boxed@a", "lone@a"])],
    )
    .await;
    let dev = store
        .upsert_environment(
            EnvironmentSpec {
                access_groups: vec!["github/eng".into()],
                mcp_servers: vec![
                    uses("echo@a", None),
                    uses("echo@b", None),
                    uses("lone@a", None),
                ],
                toolkits: vec![EntryRef::parse("kit@kits").unwrap()],
                ..EnvironmentSpec::new(EnvName::parse("dev").unwrap())
            },
            admin,
            &AuditContext::system(),
        )
        .await
        .unwrap()
        .id;
    let listed = async || -> Vec<String> {
        servers(&store, dev)
            .await
            .into_iter()
            .map(|s| s.target)
            .collect()
    };
    assert_eq!(listed().await, ["echo-a", "echo-b", "lone", "boxed"]);
    assert_eq!(quarantined(&store).await, Vec::<String>::new());

    // Not delivered to the environment: its name means nothing here.
    store
        .quarantine(
            &entry("b", "unused"),
            "bad",
            admin,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(quarantined(&store).await, Vec::<String>::new());

    // One of two with a name: the other takes the bare name, which is
    // therefore never the quarantined one's.
    store
        .quarantine(
            &entry("b", "echo"),
            "bad",
            admin,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(listed().await, ["echo", "lone", "boxed"]);
    assert_eq!(quarantined(&store).await, ["echo-b"]);

    // Both: either name, bare or with its source.
    store
        .quarantine(
            &entry("a", "echo"),
            "bad",
            admin,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(quarantined(&store).await, ["echo", "echo-a", "echo-b"]);
    store
        .lift_quarantine(&entry("a", "echo"), admin, now(), &AuditContext::system())
        .await
        .unwrap();
    store
        .lift_quarantine(&entry("b", "echo"), admin, now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(quarantined(&store).await, Vec::<String>::new());

    // A quarantined toolkit keeps its members out, but not one the
    // environment also lists itself.
    let kit = EntryKey {
        kind: EntryKind::Toolkit,
        ..entry("kits", "kit")
    };
    store
        .quarantine(&kit, "bad", admin, now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(listed().await, ["echo-a", "echo-b", "lone"]);
    assert_eq!(quarantined(&store).await, ["boxed", "boxed-a"]);
    store
        .lift_quarantine(&kit, admin, now(), &AuditContext::system())
        .await
        .unwrap();

    // A member quarantined itself, listed both ways.
    store
        .quarantine(
            &entry("a", "lone"),
            "bad",
            admin,
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(quarantined(&store).await, ["lone", "lone-a"]);
}

#[tokio::test]
async fn a_new_url_matches_no_connection() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    store
        .save_connection(
            &sb,
            &key,
            tokens("t1", &[], None),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.connected_keys().await.unwrap(),
        std::slice::from_ref(&key)
    );

    update(
        &store,
        &sb,
        vec![server_at("issues", &url_of("moved"), |_| {})],
    )
    .await;
    assert!(store.lock_connection(&key).await.unwrap().is_none());
    assert_eq!(count(&store, "mcp_connections").await, 0);

    sync(&store, &sb, "tools", "c3", vec![server("issues")]).await;
    store
        .apply_source(
            &SourceName::parse("tools").unwrap(),
            now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(store.lock_connection(&key).await.unwrap().is_none());
}

#[tokio::test]
async fn narrowing_a_cap_retires_only_the_wider_connection() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let wide = environment(&store, "dev", vec![uses("issues", Some(&["a", "b"]))]).await;
    let other = environment(&store, "ops", vec![uses("issues", Some(&["a", "c"]))]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let first = key_for(&store, wide, ada, "issues").await;
    let second = key_for(&store, other, ada, "issues").await;
    for key in [&first, &second] {
        store
            .save_connection(
                &sb,
                key,
                tokens("t", &["a"], None),
                0,
                &AuditContext::system(),
            )
            .await
            .unwrap();
    }
    environment(&store, "dev", vec![uses("issues", Some(&["a"]))]).await;
    assert_eq!(store.connected_keys().await.unwrap(), [second]);
}

#[tokio::test]
async fn a_replaced_admin_client_stays_while_a_connection_uses_it() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let bob = common::person(&store, "bob@example.com", &["eng"]).await;
    let issues = entry("tools", "issues");
    let old = store
        .set_admin_oauth_client(
            &sb,
            &issues,
            ISSUER,
            "old",
            &Secret::new("s1"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let ada_key = key_for(&store, env, ada, "issues").await;
    store
        .save_connection(
            &sb,
            &ada_key,
            tokens("t1", &[], Some(issued_by(old))),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let new = store
        .set_admin_oauth_client(
            &sb,
            &issues,
            ISSUER,
            "new",
            &Secret::new("s2"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_ne!(old, new);

    // New sign-ins get the new client; the old connection keeps its own.
    let current = store
        .server_oauth_client(&sb, ada_key.entry, ISSUER)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((current.id, current.client_id.as_str()), (new, "new"));
    let lock = store.lock_connection(&ada_key).await.unwrap().unwrap();
    let kept = lock.tokens(&sb).unwrap().issued_by.unwrap();
    assert_eq!(kept.client, old);
    lock.replace(&sb, tokens("t2", &[], Some(issued_by(old))))
        .await
        .unwrap();
    assert_eq!(count(&store, "mcp_oauth_clients").await, 2);

    let bob_key = ConnectionKey {
        user: bob,
        ..ada_key.clone()
    };
    store
        .save_connection(
            &sb,
            &bob_key,
            tokens("t3", &[], Some(issued_by(new))),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let id = store.connections(ada).await.unwrap()[0].id;
    let gone = store
        .disconnect(&sb, ada, id, &AuditContext::system())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(gone.client.unwrap().client_id, "old");
    let revoke: Vec<&str> = gone.tokens.iter().map(Secret::expose).collect();
    assert_eq!(revoke, ["t2-refresh", "t2"]);
    assert_eq!(count(&store, "mcp_oauth_clients").await, 1);

    // Deleting the admin's client ends its connections.
    store
        .delete_admin_oauth_client(&issues, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(count(&store, "mcp_connections").await, 0);
    assert_eq!(count(&store, "mcp_oauth_clients").await, 0);
    let queued = store.take_revocations(&sb, 10).await.unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].client.as_ref().unwrap().client_id, "new");
    assert!(store.take_revocations(&sb, 10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_sign_in_that_finishes_late_cant_remove_newer_access() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;

    // Two flows start with no connection; the wider one finishes first.
    let start = store.connection_generation(&key).await.unwrap();
    assert_eq!(start, 0);
    store
        .save_connection(
            &sb,
            &key,
            tokens("wide", &["a", "b"], None),
            start,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let late = store
        .save_connection(
            &sb,
            &key,
            tokens("narrow", &["a"], None),
            start,
            &AuditContext::system(),
        )
        .await;
    assert!(matches!(late, Err(StoreError::Conflict(_))), "{late:?}");
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    assert_eq!(lock.tokens(&sb).unwrap().access.expose(), "wide");
    drop(lock);

    // In order, both save: this flow saw the wider one.
    let start = store.connection_generation(&key).await.unwrap();
    store
        .save_connection(
            &sb,
            &key,
            tokens("narrow", &["a"], None),
            start,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(store.connections(ada).await.unwrap()[0].scopes, ["a"]);
}

#[tokio::test]
async fn a_connection_can_need_signing_in_again() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    store
        .save_connection(
            &sb,
            &key,
            tokens("t", &["a"], None),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    lock.needs_sign_in(Some(strings(&["b"]))).await.unwrap();
    let info = &store.connections(ada).await.unwrap()[0];
    assert!(info.needs_sign_in);
    assert_eq!(info.wanted_scopes, ["b"]);
    assert_eq!(info.entry, entry("tools", "issues"));
    assert!(store.connected_keys().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_connection_just_made_counts_as_changed_only_for_a_while() {
    use std::time::Duration;
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    store
        .save_connection(
            &sb,
            &key,
            tokens("t", &["a"], None),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    assert!(lock.changed_within(Duration::from_secs(3600)).unwrap());
    assert!(!lock.changed_within(Duration::ZERO).unwrap());
}

#[tokio::test]
async fn wanting_more_scope_changes_nothing_else_about_a_connection() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    // Nothing to save it on.
    assert!(!store.want_scopes(&key, &strings(&["b"])).await.unwrap());

    store
        .save_connection(
            &sb,
            &key,
            tokens("t", &["a"], None),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(store.want_scopes(&key, &strings(&["b"])).await.unwrap());
    let info = &store.connections(ada).await.unwrap()[0];
    assert!(!info.needs_sign_in);
    assert_eq!(info.wanted_scopes, ["b"]);
    assert_eq!(info.scopes, ["a"]);
    assert_eq!(
        store.connected_keys().await.unwrap(),
        std::slice::from_ref(&key)
    );
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    assert_eq!(lock.tokens(&sb).unwrap().access.expose(), "t");
    drop(lock);

    // The latest ask replaces the one before, and signing in again clears it.
    assert!(store.want_scopes(&key, &strings(&["c"])).await.unwrap());
    assert_eq!(
        store.connections(ada).await.unwrap()[0].wanted_scopes,
        ["c"]
    );
    let generation = store.connection_generation(&key).await.unwrap();
    store
        .save_connection(
            &sb,
            &key,
            tokens("u", &["a", "c"], None),
            generation,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(
        store.connections(ada).await.unwrap()[0]
            .wanted_scopes
            .is_empty()
    );

    // A connection that needs signing in keeps needing it.
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    lock.needs_sign_in(None).await.unwrap();
    assert!(store.want_scopes(&key, &strings(&["d"])).await.unwrap());
    let info = &store.connections(ada).await.unwrap()[0];
    assert!(info.needs_sign_in);
    assert_eq!(info.wanted_scopes, ["d"]);
}

#[tokio::test]
async fn people_who_leave_keep_no_connections() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let entry_id = servers(&store, env).await[0].entry_id;
    let mut people = Vec::new();
    for name in ["disabled", "offboarded", "refused", "unconnected", "stays"] {
        let user = common::person(&store, &format!("{name}@example.com"), &["eng"]).await;
        let key = key_for(&store, env, user, "issues").await;
        store
            .save_connection(
                &sb,
                &key,
                tokens(name, &[], None),
                0,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        store
            .create_connect_link(user, entry_id, env, &[], now())
            .await
            .unwrap();
        people.push((user, key));
    }
    store
        .set_disabled(&people[0].0, true, now(), &AuditContext::system())
        .await
        .unwrap();
    store
        .offboard(&people[1].0, None, now(), &AuditContext::system())
        .await
        .unwrap();
    store
        .mark_idp_refused(people[2].0, now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(count(&store, "mcp_connections").await, 2);
    assert_eq!(count(&store, "mcp_connect_links").await, 2);
    // A sign-in finishing afterwards stores nothing.
    let late = store
        .save_connection(
            &sb,
            &people[0].1,
            tokens("late", &[], None),
            0,
            &AuditContext::system(),
        )
        .await;
    assert!(late.is_err(), "{late:?}");
    assert_eq!(count(&store, "mcp_connections").await, 2);

    // A deleted Dex connector refuses everyone who signed in through it.
    store
        .connector_deleted("github", now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(count(&store, "mcp_connections").await, 0);
    assert_eq!(count(&store, "mcp_connect_links").await, 0);
}

#[tokio::test]
async fn deleting_an_environment_or_source_leaves_no_rows() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    store
        .set_admin_oauth_client(
            &sb,
            &entry("tools", "issues"),
            ISSUER,
            "c",
            &Secret::new("s"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .save_connection(
            &sb,
            &key,
            tokens("t", &[], None),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .delete_environment(&EnvName::parse("dev").unwrap(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(count(&store, "mcp_connections").await, 0);
    store
        .delete_source(
            &SourceName::parse("tools").unwrap(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(count(&store, "mcp_oauth_clients").await, 0);
}

#[tokio::test]
async fn tokens_are_sealed_and_never_shown() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    let client = store
        .set_admin_oauth_client(
            &sb,
            &entry("tools", "issues"),
            ISSUER,
            "c",
            &Secret::new("plain-secret"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let new = tokens("plain-token", &[], Some(issued_by(client)));
    assert!(!format!("{new:?}").contains("plain-token"));
    store
        .save_connection(&sb, &key, new, 0, &AuditContext::system())
        .await
        .unwrap();
    for (sql, plain) in [
        (
            "select access_ciphertext from mcp_connections",
            "plain-token",
        ),
        (
            "select refresh_ciphertext from mcp_connections",
            "plain-token",
        ),
        (
            "select secret_ciphertext from mcp_oauth_clients",
            "plain-secret",
        ),
    ] {
        let sealed: Vec<u8> = sqlx::query_scalar(sql)
            .fetch_one(store.pool())
            .await
            .unwrap();
        assert!(!sealed.windows(plain.len()).any(|w| w == plain.as_bytes()));
    }
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    assert!(!format!("{lock:?}").contains("plain-token"));
    drop(lock);
    let current = store
        .server_oauth_client(&sb, key.entry, ISSUER)
        .await
        .unwrap();
    assert!(!format!("{current:?}").contains("plain-secret"));
    let id = store.connections(ada).await.unwrap()[0].id;
    let gone = store
        .disconnect(&sb, ada, id, &AuditContext::system())
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{gone:?}").contains("plain-"));
}

#[tokio::test]
async fn a_connect_link_works_once_and_until_it_expires() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let entry_id = servers(&store, env).await[0].entry_id;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let made = now();
    let (token, expires) = store
        .create_connect_link(ada, entry_id, env, &strings(&["a"]), made)
        .await
        .unwrap();
    assert_eq!(expires, made + Duration::minutes(10));
    let late = made + Duration::minutes(11);
    assert!(
        store
            .use_connect_link(&token, late)
            .await
            .unwrap()
            .is_none()
    );
    let link = store.connect_link(&token, now()).await.unwrap().unwrap();
    assert_eq!(
        (link.user, link.entry, link.environment),
        (ada, entry_id, env)
    );
    let (a, b) = tokio::join!(
        store.use_connect_link(&token, now()),
        store.use_connect_link(&token, now())
    );
    assert_eq!(
        u8::from(a.unwrap().is_some()) + u8::from(b.unwrap().is_some()),
        1
    );
    assert!(store.connect_link(&token, now()).await.unwrap().is_none());
}

#[tokio::test]
async fn a_flow_is_taken_once_and_not_after_it_expires() {
    let (t, sb) = common::store().await;
    let user = common::admin(&t).await;
    catalog(&t, &sb, "acme", vec![server("a")]).await;
    let env = environment(&t, "dev", vec![uses("a", None)]).await;
    let entry = t.remote_servers().await.unwrap()[0].entry;
    let (token, _) = t
        .create_connect_link(user, entry, env, &[], now())
        .await
        .unwrap();
    let link = sekisho_core::keys::hash_secret(&token);
    let flow = ConnectFlow {
        link,
        browser_sha256: [7; 32],
        verifier: Secret::new("v"),
        issuer: ISSUER.into(),
        redirect_uri: "https://s/connect/callback".into(),
        generation: 3,
        metadata: serde_json::json!({ "a": 1 }),
    };
    t.save_connect_flow(&sb, "state-1", &flow, now())
        .await
        .unwrap();
    let late = now() + Duration::minutes(11);
    assert!(
        t.take_connect_flow(&sb, "state-1", late)
            .await
            .unwrap()
            .is_none()
    );
    t.save_connect_flow(&sb, "state-2", &flow, now())
        .await
        .unwrap();
    let got = t
        .take_connect_flow(&sb, "state-2", now())
        .await
        .unwrap()
        .unwrap();
    assert_eq!((got.generation, got.verifier.expose()), (3, "v"));
    assert!(
        t.take_connect_flow(&sb, "state-2", now())
            .await
            .unwrap()
            .is_none()
    );
    // The link, by its hash, still works once.
    assert!(
        t.use_connect_link_hash(&link, now())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        t.use_connect_link_hash(&link, now())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn checks_are_retried_and_a_real_challenge_stays() {
    let (t, sb) = common::store().await;
    let auto = server_at("a", &url_of("a"), |s| s.sign_in = SignIn::Auto);
    catalog(&t, &sb, "acme", vec![auto]).await;
    let found = t.remote_servers().await.unwrap().remove(0);
    assert!(!found.allow_private);
    assert_eq!(found.url, url_of("a"));
    let env = environment(&t, "dev", vec![uses("a", None)]).await;
    let sign_in = || async {
        t.env_servers(&[env]).await.unwrap()[&env].as_ref().unwrap()[0]
            .sign_in
            .clone()
    };
    let due = |after: Duration| {
        let t = &t;
        async move { !t.due_checks(now() + after).await.unwrap().is_empty() }
    };
    assert!(due(Duration::ZERO).await);
    // A host that doesn't resolve may be back soon, so it waits no longer than
    // an unclear answer. A known answer ends the count, so each starts anew.
    let unresolved = ServerState::Unsupported("its host doesn't resolve".into());
    for state in [ServerState::Unknown, unresolved] {
        for minutes in [1, 5, 30, 30] {
            t.record_check(found.entry, &found.url, &state, now())
                .await
                .unwrap();
            assert!(!due(Duration::minutes(minutes) - Duration::seconds(5)).await);
            assert!(due(Duration::minutes(minutes) + Duration::seconds(5)).await);
        }
        t.record_check(found.entry, &found.url, &ServerState::None, now())
            .await
            .unwrap();
        assert_eq!(sign_in().await, ServerSignIn::None);
        assert!(!due(Duration::hours(23)).await);
        assert!(due(Duration::hours(25)).await);
    }
    t.record_challenge(found.entry, &found.url).await.unwrap();
    t.record_check(found.entry, &found.url, &ServerState::None, now())
        .await
        .unwrap();
    assert_eq!(sign_in().await, ServerSignIn::OAuth);
}

#[tokio::test]
async fn a_settled_entrys_address_is_checked_daily_and_at_once_when_it_goes_back_to_auto() {
    let (t, sb) = common::store().await;
    let settled = server_at("a", &url_of("a"), |s| s.sign_in = SignIn::None);
    catalog(&t, &sb, "tools", vec![settled]).await;
    let found = t.remote_servers().await.unwrap().remove(0);
    let env = environment(&t, "dev", vec![uses("a", None)]).await;
    let sign_in = || async {
        t.env_servers(&[env]).await.unwrap()[&env].as_ref().unwrap()[0]
            .sign_in
            .clone()
    };
    let due = |after: Duration| {
        let t = &t;
        async move { !t.due_checks(now() + after).await.unwrap().is_empty() }
    };
    let record = |checked: Result<(), AddressError>| {
        let (t, found) = (&t, &found);
        async move {
            t.record_address_check(found.entry, &found.url, checked, now())
                .await
                .unwrap();
        }
    };
    assert!(due(Duration::ZERO).await);
    let refused = AddressError::Refused("it is Sekisho's own".into());
    let out = ServerSignIn::Unsupported("it is Sekisho's own".into());
    // A failed lookup leaves the server in if nothing had refused it, and is
    // tried again at the same times.
    for (checked, state) in [
        (AddressError::Unresolved, ServerSignIn::None),
        (refused.clone(), out.clone()),
    ] {
        for minutes in [1, 5, 30, 30] {
            record(Err(checked.clone())).await;
            assert_eq!(sign_in().await, state);
            assert!(!due(Duration::minutes(minutes) - Duration::seconds(5)).await);
            assert!(due(Duration::minutes(minutes) + Duration::seconds(5)).await);
        }
        record(Ok(())).await;
        assert_eq!(sign_in().await, ServerSignIn::None);
        assert!(!due(Duration::hours(23)).await);
        assert!(due(Duration::hours(25)).await);
    }
    // It doesn't bring back one that was refused.
    record(Err(refused)).await;
    record(Err(AddressError::Unresolved)).await;
    assert_eq!(sign_in().await, out);

    // Back at `auto` while its host doesn't resolve, it waits for the retry,
    // as any `auto` entry does.
    record(Ok(())).await;
    record(Err(AddressError::Unresolved)).await;
    let auto = server_at("a", &url_of("a"), |s| s.sign_in = SignIn::Auto);
    update(&t, &sb, vec![auto]).await;
    assert!(!due(Duration::ZERO).await);
    assert!(due(Duration::seconds(65)).await);
    // Once its address has passed, it is due at once: nobody has asked how it
    // signs people in.
    record(Ok(())).await;
    assert!(due(Duration::ZERO).await);
    t.record_check(found.entry, &found.url, &ServerState::Unknown, now())
        .await
        .unwrap();
    assert!(!due(Duration::ZERO).await);
}

#[tokio::test]
async fn entries_that_settle_their_sign_in_are_checked_first() {
    let (t, sb) = common::store().await;
    let pair = |settled: &str| {
        ["a", "b"].map(|name| {
            server_at(name, &url_of(name), |s| {
                s.sign_in = if name == settled {
                    SignIn::None
                } else {
                    SignIn::Auto
                };
            })
        })
    };
    catalog(&t, &sb, "tools", pair("a").into()).await;
    // Whichever entry has the lower ID.
    for settled in ["a", "b"] {
        update(&t, &sb, pair(settled).into()).await;
        let due = t.due_checks(now()).await.unwrap();
        let names: Vec<_> = due.iter().map(|s| s.key.name.as_str()).collect();
        assert_eq!((names.len(), names[0]), (2, settled));
    }
}

#[tokio::test]
async fn a_connect_sign_in_waits_for_dex() {
    let (t, sb) = common::store().await;
    let request = sekisho_store::NewAuthRequest {
        client_id: "connect".into(),
        flow: sekisho_store::AuthFlow::Connect {
            link: [9; 32],
            consent: Some("c1".into()),
        },
        dex_verifier: "v".into(),
        nonce: "n".into(),
    };
    let state = t
        .save_auth_request(&sb, request.clone(), now())
        .await
        .unwrap();
    let got = t.take_auth_request(&sb, &state, now()).await.unwrap();
    assert_eq!(got, Some(request));
}

#[tokio::test]
async fn replicas_share_the_gateways_secrets_and_the_table_holds_them_sealed() {
    let (store, sb) = sekisho_testkit::store().await;
    let (a, b) = tokio::join!(store.gateway_secrets(&sb), store.gateway_secrets(&sb));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.exchange_secret, b.exchange_secret);
    assert!(a.exchange_secret.len() >= 32);
    let subject = sekisho_core::subject_token::Subject {
        user: uuid::Uuid::from_u128(1),
        credential: sekisho_core::subject_token::SubjectCredential::Session(uuid::Uuid::from_u128(
            2,
        )),
        env: sekisho_core::names::EnvName::parse("dev").unwrap(),
    };
    let now = time::OffsetDateTime::now_utc();
    let token = sekisho_core::subject_token::issue(&a.subject_key, &subject, now);
    assert_eq!(
        sekisho_core::subject_token::verify(&b.subject_key, &token, now),
        Some(subject)
    );
    let pool = sqlx::PgPool::connect(store.database_url()).await.unwrap();
    let kept: Vec<Vec<u8>> =
        sqlx::query_scalar("select value from install_settings where name like 'gateway_%'")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(kept.len(), 2);
    for value in kept {
        assert!(
            !value
                .windows(a.exchange_secret.len())
                .any(|w| w == a.exchange_secret.as_bytes())
        );
        sb.open(&value).unwrap();
    }
}

fn kept(name: &str) -> CheckedEntry {
    server_at(name, &url_of(name), |s| {
        s.instructions = sekisho_catalog::model::ServerInstructions::Keep;
    })
}

#[tokio::test]
async fn a_connection_is_checked_once_in_ten_minutes_and_only_while_connected() {
    use std::time::Duration as Wait;
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    let every = Wait::from_secs(600);
    let t0 = now();

    assert!(
        !store.claim_connection_check(&key, t0, every).await.unwrap(),
        "no connection"
    );
    store
        .save_connection(
            &sb,
            &key,
            tokens("t", &["a"], None),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert!(store.claim_connection_check(&key, t0, every).await.unwrap());
    // Another replica a minute later finds it claimed.
    assert!(
        !store
            .claim_connection_check(&key, t0 + Duration::minutes(1), every)
            .await
            .unwrap()
    );
    assert!(
        !store
            .claim_connection_check(&key, t0 + Duration::minutes(9), every)
            .await
            .unwrap()
    );
    assert!(
        store
            .claim_connection_check(&key, t0 + Duration::minutes(10), every)
            .await
            .unwrap()
    );
    // A connection that needs signing in again isn't checked.
    let lock = store.lock_connection(&key).await.unwrap().unwrap();
    lock.needs_sign_in(None).await.unwrap();
    assert!(
        !store
            .claim_connection_check(&key, t0 + Duration::hours(2), every)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn two_replicas_claiming_at_once_get_one_check() {
    use std::time::Duration as Wait;
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let env = environment(&store, "dev", vec![uses("issues", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let key = key_for(&store, env, ada, "issues").await;
    store
        .save_connection(
            &sb,
            &key,
            tokens("t", &[], None),
            0,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let t0 = now();
    let every = Wait::from_secs(600);
    let (a, b, c, d) = tokio::join!(
        store.claim_connection_check(&key, t0, every),
        store.claim_connection_check(&key, t0, every),
        store.claim_connection_check(&key, t0, every),
        store.claim_connection_check(&key, t0, every),
    );
    let claimed = [a, b, c, d]
        .into_iter()
        .filter(|c| *c.as_ref().unwrap())
        .count();
    assert_eq!(claimed, 1);
}

#[tokio::test]
async fn kept_instructions_belong_to_one_person_and_one_url() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![kept("docs"), server("issues")]).await;
    let env = environment(
        &store,
        "dev",
        vec![uses("docs", None), uses("issues", None)],
    )
    .await;
    let list = servers(&store, env).await;
    let docs = list.iter().find(|s| s.target == "docs").unwrap();
    let issues = list.iter().find(|s| s.target == "issues").unwrap();
    assert!(docs.keep_instructions);
    assert!(!issues.keep_instructions);
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ben = common::person(&store, "ben@example.com", &["eng"]).await;
    let ask = [(docs.entry_id, docs.url.clone())];

    store
        .save_instructions(
            Some(ada),
            docs.entry_id,
            &docs.url,
            "Use the search tool first.",
            now(),
        )
        .await
        .unwrap();
    let got = store.kept_instructions(ada, &ask).await.unwrap();
    assert_eq!(
        got.get(&docs.entry_id).map(String::as_str),
        Some("Use the search tool first.")
    );
    assert!(
        store.kept_instructions(ben, &ask).await.unwrap().is_empty(),
        "another person's"
    );
    // A server at another URL is another server.
    let moved = [(docs.entry_id, url_of("moved"))];
    assert!(
        store
            .kept_instructions(ada, &moved)
            .await
            .unwrap()
            .is_empty()
    );

    // A later read replaces the text.
    store
        .save_instructions(Some(ada), docs.entry_id, &docs.url, "New text.", now())
        .await
        .unwrap();
    assert_eq!(
        store
            .kept_instructions(ada, &ask)
            .await
            .unwrap()
            .get(&docs.entry_id)
            .map(String::as_str),
        Some("New text.")
    );
    assert_eq!(count(&store, "mcp_instructions").await, 1);
}

#[tokio::test]
async fn a_server_without_sign_in_is_read_once_in_ten_minutes_for_everyone() {
    use std::time::Duration as Wait;
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![kept("docs")]).await;
    let env = environment(&store, "dev", vec![uses("docs", None)]).await;
    let docs = servers(&store, env).await.remove(0);
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ben = common::person(&store, "ben@example.com", &["eng"]).await;
    let every = Wait::from_secs(600);
    let t0 = now();
    let ask = [(docs.entry_id, docs.url.clone())];

    assert!(
        store
            .claim_instructions_read(docs.entry_id, &docs.url, t0, every)
            .await
            .unwrap()
    );
    assert!(
        !store
            .claim_instructions_read(docs.entry_id, &docs.url, t0 + Duration::minutes(5), every)
            .await
            .unwrap()
    );
    store
        .save_instructions(None, docs.entry_id, &docs.url, "For everyone.", t0)
        .await
        .unwrap();
    for person in [ada, ben] {
        assert_eq!(
            store
                .kept_instructions(person, &ask)
                .await
                .unwrap()
                .get(&docs.entry_id)
                .map(String::as_str),
            Some("For everyone.")
        );
    }
    // A person's own text wins over the shared one.
    store
        .save_instructions(Some(ada), docs.entry_id, &docs.url, "For Ada.", t0)
        .await
        .unwrap();
    assert_eq!(
        store
            .kept_instructions(ada, &ask)
            .await
            .unwrap()
            .get(&docs.entry_id)
            .map(String::as_str),
        Some("For Ada.")
    );
    assert_eq!(
        store
            .kept_instructions(ben, &ask)
            .await
            .unwrap()
            .get(&docs.entry_id)
            .map(String::as_str),
        Some("For everyone.")
    );
    assert!(
        store
            .claim_instructions_read(docs.entry_id, &docs.url, t0 + Duration::minutes(11), every)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn disconnecting_and_leaving_delete_a_persons_kept_instructions() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![kept("docs")]).await;
    let env = environment(&store, "dev", vec![uses("docs", None)]).await;
    let docs = servers(&store, env).await.remove(0);
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ben = common::person(&store, "ben@example.com", &["eng"]).await;
    for person in [ada, ben] {
        let key = key_for(&store, env, person, "docs").await;
        store
            .save_connection(
                &sb,
                &key,
                tokens("t", &[], None),
                0,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        store
            .save_instructions(Some(person), docs.entry_id, &docs.url, "text", now())
            .await
            .unwrap();
    }
    store
        .save_instructions(None, docs.entry_id, &docs.url, "shared", now())
        .await
        .unwrap();
    assert_eq!(count(&store, "mcp_instructions").await, 3);

    let id = store.connections(ada).await.unwrap()[0].id;
    store
        .disconnect(&sb, ada, id, &AuditContext::system())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        count(&store, "mcp_instructions").await,
        2,
        "Ada's went with her connection"
    );

    store
        .offboard(&ben, None, now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(
        count(&store, "mcp_instructions").await,
        1,
        "only the shared text is left"
    );
}

#[tokio::test]
async fn a_moved_url_or_a_dropped_keep_deletes_the_kept_instructions() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![kept("docs"), kept("wiki")]).await;
    let env = environment(&store, "dev", vec![uses("docs", None), uses("wiki", None)]).await;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    for server in servers(&store, env).await {
        store
            .save_instructions(Some(ada), server.entry_id, &server.url, "text", now())
            .await
            .unwrap();
        store
            .save_instructions(None, server.entry_id, &server.url, "shared", now())
            .await
            .unwrap();
    }
    assert_eq!(count(&store, "mcp_instructions").await, 4);

    // `docs` moves; `wiki` stops keeping its instructions.
    update(
        &store,
        &sb,
        vec![
            server_at("docs", &url_of("moved"), |s| {
                s.instructions = sekisho_catalog::model::ServerInstructions::Keep;
            }),
            server("wiki"),
        ],
    )
    .await;
    assert_eq!(count(&store, "mcp_instructions").await, 0);
}

#[tokio::test]
async fn a_conversation_answers_only_to_its_person_agent_and_environment() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues"), server("docs")]).await;
    let dev = environment(
        &store,
        "dev",
        vec![uses("issues", None), uses("docs", None)],
    )
    .await;
    let other = environment(&store, "stage", vec![uses("issues", None)]).await;
    let list = servers(&store, dev).await;
    let issues = list.iter().find(|s| s.target == "issues").unwrap().entry_id;
    let docs = list.iter().find(|s| s.target == "docs").unwrap().entry_id;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let ben = common::person(&store, "ben@example.com", &["eng"]).await;
    let t0 = now();

    let id = store
        .save_conversation(None, ada, issues, dev, Some("ctx-1"), None, t0)
        .await
        .unwrap()
        .unwrap();
    let got = store
        .conversation(id, ada, issues, dev, t0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (got.context_id.as_deref(), got.task_id.as_deref()),
        (Some("ctx-1"), None)
    );
    assert!(
        store
            .conversation(id, ben, issues, dev, t0)
            .await
            .unwrap()
            .is_none(),
        "Ben"
    );
    assert!(
        store
            .conversation(id, ada, docs, dev, t0)
            .await
            .unwrap()
            .is_none(),
        "other agent"
    );
    assert!(
        store
            .conversation(id, ada, issues, other, t0)
            .await
            .unwrap()
            .is_none(),
        "other env"
    );
    assert!(
        store
            .conversation(Uuid::new_v4(), ada, issues, dev, t0)
            .await
            .unwrap()
            .is_none()
    );

    // The task ID arrives later; the context stays.
    assert_eq!(
        store
            .save_conversation(Some(id), ada, issues, dev, None, Some(("task-1", true)), t0)
            .await
            .unwrap(),
        Some(id)
    );
    let got = store
        .conversation(id, ada, issues, dev, t0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (got.context_id.as_deref(), got.task_id.as_deref()),
        (Some("ctx-1"), Some("task-1"))
    );
    assert!(got.awaiting_input, "the task waits for the person");
    // Which agent a conversation is with, for the person only.
    assert_eq!(
        store.conversation_entry(id, ada, dev, t0).await.unwrap(),
        Some(issues)
    );
    assert_eq!(
        store.conversation_entry(id, ben, dev, t0).await.unwrap(),
        None,
        "Ben"
    );
    assert_eq!(
        store.conversation_entry(id, ada, other, t0).await.unwrap(),
        None,
        "other env"
    );
    assert_eq!(
        store
            .conversation_entry(Uuid::new_v4(), ada, dev, t0)
            .await
            .unwrap(),
        None
    );
    assert!(
        !store.entry_allows_private(issues).await.unwrap(),
        "the source is public"
    );
    // The next answer says the task is done.
    store
        .save_conversation(
            Some(id),
            ada,
            issues,
            dev,
            None,
            Some(("task-1", false)),
            t0,
        )
        .await
        .unwrap();
    let got = store
        .conversation(id, ada, issues, dev, t0)
        .await
        .unwrap()
        .unwrap();
    assert!(!got.awaiting_input);
    // Not Ben's to update.
    assert_eq!(
        store
            .save_conversation(
                Some(id),
                ben,
                issues,
                dev,
                Some("x"),
                Some(("y", false)),
                t0
            )
            .await
            .unwrap(),
        None
    );
    let got = store
        .conversation(id, ada, issues, dev, t0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.context_id.as_deref(), Some("ctx-1"));
}

#[tokio::test]
async fn a_conversation_lasts_30_days_from_its_last_use() {
    let (store, sb) = common::store().await;
    catalog(&store, &sb, "tools", vec![server("issues")]).await;
    let dev = environment(&store, "dev", vec![uses("issues", None)]).await;
    let issues = servers(&store, dev).await[0].entry_id;
    let ada = common::person(&store, "ada@example.com", &["eng"]).await;
    let t0 = now();
    let id = store
        .save_conversation(
            None,
            ada,
            issues,
            dev,
            Some("ctx"),
            Some(("task", false)),
            t0,
        )
        .await
        .unwrap()
        .unwrap();
    // Used on day 20, it lasts until day 50.
    assert!(
        store
            .conversation(id, ada, issues, dev, t0 + Duration::days(20))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .conversation(id, ada, issues, dev, t0 + Duration::days(49))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .conversation(id, ada, issues, dev, t0 + Duration::days(78))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        store
            .conversation(id, ada, issues, dev, t0 + Duration::days(110))
            .await
            .unwrap()
            .is_none()
    );
    store.prune_a2a_ids(t0 + Duration::days(200)).await.unwrap();
    assert_eq!(count(&store, "agent_conversations").await, 0);
}
