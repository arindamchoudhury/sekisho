mod common;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::time::Duration as StdDuration;

use sekisho_core::audit::{AuditContext, Outcome};
use sekisho_core::keys::hash_secret;
use sekisho_core::names::{EnvName, ModelName};
use sekisho_core::secret_box::SecretBox;
use sekisho_core::session_token::{SigningAlgorithm, SigningKey};
use sekisho_store::{
    AuthFlow, ChangeKind, ConsentAbout, DevicePoll, DexTokenSeen, EnvironmentSpec, NewAuthRequest,
    NewCode, NewConsent, RefreshCheck, Store, StoreOptions,
};
use sekisho_testkit::keys::in_a_month;
use time::{Duration, OffsetDateTime};
use tokio_stream::StreamExt;
use uuid::Uuid;

const CLI: &str = "sekisho-cli";
const CONSONANTS: &str = "BCDFGHJKLMNPQRSTVWXZ";

fn t0() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

/// Database timestamps keep microseconds.
fn close(a: OffsetDateTime, b: OffsetDateTime) -> bool {
    (a - b).abs() < Duration::milliseconds(1)
}

async fn person(store: &Store, email: &str) -> Uuid {
    common::person(store, email, &["eng"]).await
}

async fn ended(store: &Store, session: Uuid) -> Option<String> {
    sqlx::query_scalar("select end_reason from sessions where id = $1")
        .bind(session)
        .fetch_one(store.pool())
        .await
        .unwrap()
}

async fn next_change(
    rx: &mut (impl tokio_stream::Stream<Item = ChangeKind> + Unpin),
) -> ChangeKind {
    tokio::time::timeout(StdDuration::from_secs(2), rx.next())
        .await
        .expect("a change notification")
        .expect("the stream is open")
}

/// Rotates `token` at `at` and returns the new one.
async fn rotated(store: &Store, token: &str, at: OffsetDateTime) -> String {
    match store
        .begin_refresh(token, CLI, at, &AuditContext::system())
        .await
        .unwrap()
    {
        RefreshCheck::Live(mut lock) => {
            let new = lock.rotate(at).await.unwrap();
            lock.commit().await.unwrap();
            new
        }
        other => panic!("expected Live, got {other:?}"),
    }
}

fn is_live(check: &RefreshCheck) -> bool {
    matches!(check, RefreshCheck::Live(_))
}

#[tokio::test]
async fn refresh_tokens_rotate_and_are_stored_hashed() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let t = t0();
    let (session, token) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!((session.user_id, session.client_id.as_str()), (ada, CLI));
    // Seven days, unless an admin set another limit, in whole seconds.
    let end = (t + Duration::days(7)).replace_nanosecond(0).unwrap();
    assert_eq!(session.absolute_expires_at, end);
    assert_eq!(token.len(), 43);
    let stored: Vec<u8> = sqlx::query_scalar("select refresh_sha256 from sessions where id = $1")
        .bind(session.id)
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(stored, hash_secret(&token));

    let later = t + Duration::hours(1);
    let check = store
        .begin_refresh(&token, CLI, later, &AuditContext::system())
        .await
        .unwrap();
    let RefreshCheck::Live(mut lock) = check else {
        panic!("expected Live, got {check:?}");
    };
    assert_eq!(lock.session().id, session.id);
    let new = lock.rotate(later).await.unwrap();
    lock.commit().await.unwrap();
    assert_ne!(new, token);
    let stored: (Vec<u8>, Vec<u8>, OffsetDateTime) = sqlx::query_as(
        "select refresh_sha256, previous_refresh_sha256, absolute_expires_at from sessions \
         where id = $1",
    )
    .bind(session.id)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(
        (stored.0, stored.1),
        (hash_secret(&new).to_vec(), hash_secret(&token).to_vec())
    );
    assert_eq!(stored.2, end, "a refresh moves nothing");

    assert!(is_live(
        &store
            .begin_refresh(&new, CLI, later, &AuditContext::system())
            .await
            .unwrap()
    ));
    assert!(matches!(
        store
            .begin_refresh(&new, "another-client", later, &AuditContext::system())
            .await
            .unwrap(),
        RefreshCheck::OtherClient
    ));
    assert!(matches!(
        store
            .begin_refresh("not-a-token", CLI, later, &AuditContext::system())
            .await
            .unwrap(),
        RefreshCheck::Unknown
    ));

    // RFC 7009: revoking the token ends its session, once, for its own client.
    assert!(
        !store
            .end_session_by_refresh(&new, "another-client", later, &AuditContext::system())
            .await
            .unwrap()
    );
    assert!(
        store
            .end_session_by_refresh(&new, CLI, later, &AuditContext::system())
            .await
            .unwrap()
    );
    assert!(
        !store
            .end_session_by_refresh(&new, CLI, later, &AuditContext::system())
            .await
            .unwrap()
    );
    assert_eq!(ended(&store, session.id).await.as_deref(), Some("revoked"));
    assert!(matches!(
        store
            .begin_refresh(&new, CLI, later, &AuditContext::system())
            .await
            .unwrap(),
        RefreshCheck::Ended
    ));
}

#[tokio::test]
async fn a_reused_refresh_token_within_the_grace_keeps_the_session() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let t = t0();
    let (session, old) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    let t1 = t + Duration::minutes(1);
    let new = rotated(&store, &old, t1).await;
    assert!(matches!(
        store
            .begin_refresh(
                &old,
                CLI,
                t1 + Duration::seconds(5),
                &AuditContext::system()
            )
            .await
            .unwrap(),
        RefreshCheck::ReusedInGrace
    ));
    assert_eq!(ended(&store, session.id).await, None);
    assert!(is_live(
        &store
            .begin_refresh(
                &new,
                CLI,
                t1 + Duration::seconds(6),
                &AuditContext::system()
            )
            .await
            .unwrap()
    ));
}

#[tokio::test]
async fn a_reused_refresh_token_after_the_grace_ends_the_session() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let t = t0();
    let (session, old) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    let t1 = t + Duration::minutes(1);
    let new = rotated(&store, &old, t1).await;
    let mut rx = store.listen().await.unwrap();
    assert!(matches!(
        store
            .begin_refresh(
                &old,
                CLI,
                t1 + Duration::seconds(11),
                &AuditContext::system()
            )
            .await
            .unwrap(),
        RefreshCheck::Reused
    ));
    assert_eq!(next_change(&mut rx).await, ChangeKind::Sessions);
    assert_eq!(ended(&store, session.id).await.as_deref(), Some("reused"));
    assert!(matches!(
        store
            .begin_refresh(
                &new,
                CLI,
                t1 + Duration::seconds(12),
                &AuditContext::system()
            )
            .await
            .unwrap(),
        RefreshCheck::Ended
    ));
}

/// From the second a session ends on, however often it was refreshed.
#[tokio::test]
async fn a_session_isnt_live_from_its_end_on() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let system = AuditContext::system();
    let t = t0();
    store
        .ensure_partitions(t + Duration::days(7))
        .await
        .unwrap();
    let (session, token) = store.create_session(ada, CLI, t, &system).await.unwrap();
    let token = rotated(&store, &token, t + Duration::days(6)).await;
    let end = session.absolute_expires_at;
    let live = async |at| store.session_live(&session.id, &ada, at).await.unwrap();
    let refresh = async |at| store.begin_refresh(&token, CLI, at, &system).await.unwrap();

    let before = end - Duration::seconds(1);
    assert!(live(before).await);
    assert!(is_live(&refresh(before).await));

    assert!(!live(end).await);
    // Another client learns nothing and ends nothing.
    let other = store.begin_refresh(&token, "another-client", end, &system);
    assert!(matches!(other.await.unwrap(), RefreshCheck::OtherClient));
    assert_eq!(ended(&store, session.id).await, None);

    assert!(matches!(refresh(end).await, RefreshCheck::Expired));
    assert_eq!(
        ended(&store, session.id).await.as_deref(),
        Some("absolute_limit")
    );
    assert!(matches!(refresh(end).await, RefreshCheck::Ended));
}

/// A rotated-away token past the end is still a sign of theft, and the end
/// written first stays.
#[tokio::test]
async fn a_reused_token_past_the_end_ends_the_session_as_reused() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let system = AuditContext::system();
    let t = t0();
    store
        .ensure_partitions(t + Duration::days(7))
        .await
        .unwrap();
    let (session, old) = store.create_session(ada, CLI, t, &system).await.unwrap();
    let end = session.absolute_expires_at;
    let new = rotated(&store, &old, end - Duration::seconds(2)).await;

    let in_grace = store.begin_refresh(&old, CLI, end, &system).await.unwrap();
    assert!(matches!(in_grace, RefreshCheck::ReusedInGrace));
    assert_eq!(ended(&store, session.id).await, None);
    let late = end + Duration::seconds(10);
    let reused = store.begin_refresh(&old, CLI, late, &system).await.unwrap();
    assert!(matches!(reused, RefreshCheck::Reused));
    let after = store.begin_refresh(&new, CLI, late, &system).await.unwrap();
    assert!(matches!(after, RefreshCheck::Ended));
    assert_eq!(store.end_expired_sessions(late, &system).await.unwrap(), 0);
    assert_eq!(ended(&store, session.id).await.as_deref(), Some("reused"));
}

/// The limit is read at sign-in: a change moves no session that is open, not
/// at its next refresh either.
#[tokio::test]
async fn a_new_limit_applies_to_new_sessions_only() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let system = AuditContext::system();
    let t = t0();
    assert_eq!(store.session_lifetime_hours().await.unwrap(), 168);
    let (old, token) = store.create_session(ada, CLI, t, &system).await.unwrap();
    store
        .set_session_lifetime_hours(1, t, &system)
        .await
        .unwrap();
    assert_eq!(store.session_lifetime_hours().await.unwrap(), 1);

    let (new, _) = store.create_session(ada, CLI, t, &system).await.unwrap();
    let whole = |at: OffsetDateTime| at.replace_nanosecond(0).unwrap();
    assert_eq!(new.absolute_expires_at, whole(t + Duration::hours(1)));

    let later = t + Duration::hours(2);
    let RefreshCheck::Live(mut lock) = store
        .begin_refresh(&token, CLI, later, &system)
        .await
        .unwrap()
    else {
        panic!("the old session is live");
    };
    let token = lock.rotate(later).await.unwrap();
    lock.commit().await.unwrap();
    let refreshed = store.refresh_session(&token).await.unwrap().unwrap();
    assert_eq!(refreshed.absolute_expires_at, old.absolute_expires_at);
    assert_eq!(store.end_expired_sessions(later, &system).await.unwrap(), 1);
    assert_eq!(ended(&store, old.id).await, None);
    assert!(ended(&store, new.id).await.is_some());
    assert_eq!(old.absolute_expires_at, whole(t + Duration::days(7)));
}

/// A limit Sekisho can't read, or one no admin could set, opens no session.
#[tokio::test]
async fn an_unreadable_limit_opens_no_session() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let system = AuditContext::system();
    for value in [&b"0"[..], b"721", b"-1", b"seven", b"", b"\xff"] {
        sqlx::query(
            "insert into install_settings (name, value) values ('session_lifetime_hours', $1) \
             on conflict (name) do update set value = excluded.value",
        )
        .bind(value)
        .execute(store.pool())
        .await
        .unwrap();
        assert!(store.session_lifetime_hours().await.is_err(), "{value:?}");
        let opened = store.create_session(ada, CLI, t0(), &system).await;
        assert!(opened.is_err(), "{value:?}");
    }
    let sessions: i64 = sqlx::query_scalar("select count(*) from sessions")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(sessions, 0);
}

/// An upgrade gives every session the end it would have had: 7 days from its
/// sign-in, whenever it was last refreshed and whomever it is for.
#[tokio::test]
async fn sessions_get_an_end_at_the_upgrade() {
    let (server, _) = common::store_on_own_server().await;
    sqlx::query("create database pre29")
        .execute(server.pool())
        .await
        .unwrap();
    let url = format!(
        "postgres://postgres:sekisho@127.0.0.1:{}/pre29",
        server.pool().connect_options().get_port()
    );
    let pool = sqlx::PgPool::connect(&url).await.unwrap();
    let mut before = sqlx::migrate!("./migrations");
    before.migrations = Cow::Owned(
        before
            .migrations
            .iter()
            .filter(|m| m.version <= 28)
            .cloned()
            .collect(),
    );
    before.run(&pool).await.unwrap();
    let ada: Uuid =
        sqlx::query_scalar("insert into users (email) values ('ada@example.com') returning id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let t = t0();
    let ago = |days| t - Duration::days(days);
    let hour_ago = Some(t - Duration::hours(1));
    let endpoint = Some("https://gw.example.com/env/dev/mcp");
    let mut ids = Vec::new();
    for (n, (created, refreshed, resource, ended_at)) in [
        (ago(8), hour_ago, None, None),
        (ago(1), None, None, None),
        (ago(8), hour_ago, endpoint, None),
        (ago(9), None, None, Some(ago(8))),
    ]
    .into_iter()
    .enumerate()
    {
        let id: Uuid = sqlx::query_scalar(
            "insert into sessions (user_id, client_id, refresh_sha256, created_at, \
             last_refreshed_at, idle_expires_at, resource, ended_at, end_reason) \
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9) returning id",
        )
        .bind(ada)
        .bind(CLI)
        .bind(&hash_secret(&format!("token-{n}"))[..])
        .bind(created)
        .bind(refreshed)
        .bind(refreshed.unwrap_or(created) + Duration::days(30))
        .bind(resource)
        .bind(ended_at)
        .bind(ended_at.map(|_| "revoked"))
        .fetch_one(&pool)
        .await
        .unwrap();
        ids.push(id);
    }
    let [old, young, old_tool, over] = ids[..] else {
        unreachable!()
    };

    let store = Store::connect(&url, StoreOptions::default()).await.unwrap();
    store.migrate().await.unwrap();
    let ends: Vec<(Uuid, OffsetDateTime)> =
        sqlx::query_as("select id, absolute_expires_at from sessions")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(ends.len(), 4);
    for (id, end) in ends {
        let created = [(young, ago(1)), (over, ago(9))];
        let created = created
            .iter()
            .find(|(s, _)| *s == id)
            .map_or(ago(8), |c| c.1);
        assert_eq!(end.nanosecond(), 0);
        let exact = created + Duration::days(7);
        assert!(end <= exact && exact - end < Duration::seconds(1), "{end}");
    }

    let system = AuditContext::system();
    store.ensure_partitions(t).await.unwrap();
    assert_eq!(store.end_expired_sessions(t, &system).await.unwrap(), 2);
    for (session, reason) in [
        (old, Some("absolute_limit")),
        (young, None),
        (old_tool, Some("absolute_limit")),
        (over, Some("revoked")),
    ] {
        assert_eq!(ended(&store, session).await.as_deref(), reason);
    }
    assert_eq!(store.end_expired_sessions(t, &system).await.unwrap(), 0);
}

#[tokio::test]
async fn requests_and_codes_work_once_and_expire() {
    let (store, sb) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let t = t0();
    let request = || NewAuthRequest {
        client_id: CLI.into(),
        flow: AuthFlow::Code {
            redirect_uri: "http://127.0.0.1:8123/callback".into(),
            client_state: Some("client-state".into()),
            code_challenge: "client-challenge".into(),
            resource: Some("https://gw.test/env/dev/mcp".into()),
        },
        dex_verifier: "dex-pkce-verifier-value".into(),
        nonce: "dex-nonce".into(),
    };
    let state = store.save_auth_request(&sb, request(), t).await.unwrap();
    let (state_sha, verifier): (Vec<u8>, Vec<u8>) =
        sqlx::query_as("select state_sha256, verifier_ciphertext from auth_requests")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(state_sha, hash_secret(&state));
    assert!(!String::from_utf8_lossy(&verifier).contains("dex-pkce-verifier-value"));

    let taken = store
        .take_auth_request(&sb, &state, t + Duration::minutes(9))
        .await
        .unwrap()
        .expect("the request");
    let want = request();
    assert_eq!(
        (
            &taken.client_id,
            &taken.flow,
            &taken.dex_verifier,
            &taken.nonce
        ),
        (&want.client_id, &want.flow, &want.dex_verifier, &want.nonce)
    );
    assert_eq!(store.take_auth_request(&sb, &state, t).await.unwrap(), None);
    let late = store.save_auth_request(&sb, request(), t).await.unwrap();
    assert_eq!(
        store
            .take_auth_request(&sb, &late, t + Duration::minutes(10))
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        store.take_auth_request(&sb, "unknown", t).await.unwrap(),
        None
    );

    let new_code = || NewCode {
        client_id: CLI.into(),
        redirect_uri: "http://127.0.0.1:8123/callback".into(),
        code_challenge: "client-challenge".into(),
        user: ada,
        resource: Some("https://gw.test/env/dev/mcp".into()),
    };
    let code = store.save_code(new_code(), t).await.unwrap();
    let code_sha: Vec<u8> = sqlx::query_scalar("select code_sha256 from auth_codes")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(code_sha, hash_secret(&code));
    let grant = store
        .take_code(&code, t + Duration::seconds(59), &AuditContext::system())
        .await
        .unwrap()
        .expect("the grant");
    let want = new_code();
    assert_eq!(
        (
            &grant.client_id,
            &grant.redirect_uri,
            &grant.code_challenge,
            grant.user,
            &grant.resource
        ),
        (
            &want.client_id,
            &want.redirect_uri,
            &want.code_challenge,
            want.user,
            &want.resource
        )
    );
    assert_eq!(
        store
            .take_code(&code, t, &AuditContext::system())
            .await
            .unwrap(),
        None
    );
    // The code came back before its session was recorded: recording it ends
    // the session.
    let (session, _) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    assert!(
        !store
            .record_code_session(&code, session.id, t, &AuditContext::system())
            .await
            .unwrap()
    );
    let reason: Option<String> =
        sqlx::query_scalar("select end_reason from sessions where id = $1")
            .bind(session.id)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(reason.as_deref(), Some("code_reused"));
    let late = store.save_code(new_code(), t).await.unwrap();
    assert_eq!(
        store
            .take_code(&late, t + Duration::seconds(60), &AuditContext::system())
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
async fn device_codes_poll_slow_down_and_issue_once() {
    let (store, sb) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let t = t0();
    let start = store.create_device(CLI, t).await.unwrap();
    assert_eq!((start.expires_in, start.interval), (600, 5));
    let code = start.device_code.clone();
    let poll = |at: OffsetDateTime, client: &'static str| {
        let (store, code) = (&store, code.clone());
        async move { store.poll_device(&code, client, at).await.unwrap() }
    };
    assert_eq!(poll(t, CLI).await, DevicePoll::Pending);
    // Sooner than the interval: slow down, and the interval grows by 5 s.
    assert_eq!(
        poll(t + Duration::seconds(2), CLI).await,
        DevicePoll::SlowDown
    );
    assert_eq!(
        poll(t + Duration::seconds(9), CLI).await,
        DevicePoll::SlowDown
    );
    let t1 = t + Duration::seconds(24); // 15 s after the last poll
    assert_eq!(poll(t1, CLI).await, DevicePoll::Pending);
    assert_eq!(
        poll(t1 + Duration::seconds(15), "another-client").await,
        DevicePoll::Unknown
    );
    assert_eq!(
        store.poll_device("unknown", CLI, t1).await.unwrap(),
        DevicePoll::Unknown
    );

    let device = store
        .device_by_user_code(&start.user_code.to_lowercase(), t1)
        .await
        .unwrap()
        .expect("the device");
    assert_eq!(device.client_id, CLI);
    assert_eq!(device.user_code, start.user_code);
    store
        .approve_device(&device, ada, t1, &AuditContext::system())
        .await
        .unwrap();
    // Approved: no longer waiting for anyone to enter the code.
    assert_eq!(
        store
            .device_by_user_code(&start.user_code, t1)
            .await
            .unwrap(),
        None
    );
    let t2 = t1 + Duration::seconds(30);
    assert_eq!(poll(t2, CLI).await, DevicePoll::Approved(ada));
    assert_eq!(
        poll(t2 + Duration::seconds(30), CLI).await,
        DevicePoll::Unknown
    );

    // A device's Dex sign-in names it.
    let other = store.create_device(CLI, t).await.unwrap();
    let pending = store
        .device_by_user_code(&other.user_code, t)
        .await
        .unwrap()
        .unwrap();
    let state = store
        .save_auth_request(
            &sb,
            NewAuthRequest {
                client_id: CLI.into(),
                flow: AuthFlow::Device(pending.clone()),
                dex_verifier: "v".into(),
                nonce: "n".into(),
            },
            t,
        )
        .await
        .unwrap();
    let taken = store
        .take_auth_request(&sb, &state, t)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(taken.flow, AuthFlow::Device(pending.clone()));
    store.deny_device(&pending).await.unwrap();
    assert_eq!(
        store.poll_device(&other.device_code, CLI, t).await.unwrap(),
        DevicePoll::Denied
    );

    let late = store.create_device(CLI, t).await.unwrap();
    let expired = t + Duration::minutes(10);
    assert_eq!(
        store
            .device_by_user_code(&late.user_code, expired)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        store
            .poll_device(&late.device_code, CLI, expired)
            .await
            .unwrap(),
        DevicePoll::Expired
    );
    let device_sha: Vec<Vec<u8>> = sqlx::query_scalar("select device_sha256 from device_codes")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert!(device_sha.contains(&hash_secret(&late.device_code).to_vec()));
}

#[tokio::test]
async fn user_codes_use_twenty_consonants() {
    let (store, _) = common::store().await;
    let t = t0();
    let mut codes = HashSet::new();
    let mut letters = BTreeSet::new();
    for _ in 0..1000 {
        let code = store.create_device(CLI, t).await.unwrap().user_code;
        let (a, b) = code.split_once('-').expect("XXXX-XXXX");
        assert_eq!((a.len(), b.len()), (4, 4), "{code}");
        for c in a.chars().chain(b.chars()) {
            assert!(CONSONANTS.contains(c), "{code}");
            letters.insert(c);
        }
        codes.insert(code);
    }
    assert_eq!(codes.len(), 1000);
    assert_eq!(letters.len(), 20);

    let code = codes.iter().next().unwrap();
    let typed = code.to_lowercase().replace('-', " ");
    let found = store
        .device_by_user_code(&typed, t)
        .await
        .unwrap()
        .expect("found");
    assert_eq!(&found.user_code, code);
    let squashed = code.replace('-', "");
    assert!(
        store
            .device_by_user_code(&squashed, t)
            .await
            .unwrap()
            .is_some()
    );
    for bad in ["", "AAAA-AAAA", "BCDF-GHJ", "BCDF-GHJKL"] {
        assert_eq!(
            store.device_by_user_code(bad, t).await.unwrap(),
            None,
            "{bad}"
        );
    }
}

#[tokio::test]
async fn setup_links_work_once_expire_and_replace_older_ones() {
    let (store, _) = common::store().await;
    let ada = store
        .create_local_user("ada@example.com", "Ada", &AuditContext::system())
        .await
        .unwrap();
    let t = t0();
    let (first, expires_at) = store
        .create_setup_link(ada.id, true, t, &AuditContext::system())
        .await
        .unwrap();
    assert!(close(expires_at, t + Duration::days(7)));
    let found = store
        .setup_link(&first, t + Duration::days(1))
        .await
        .unwrap();
    assert_eq!(found.map(|(u, admin)| (u.id, admin)), Some((ada.id, true)));

    let (second, _) = store
        .create_setup_link(ada.id, false, t, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(store.setup_link(&first, t).await.unwrap(), None);
    let stored: Vec<u8> = sqlx::query_scalar("select token_sha256 from setup_links")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(stored, hash_secret(&second));
    let found = store.setup_link(&second, t).await.unwrap();
    assert_eq!(found.map(|(u, admin)| (u.id, admin)), Some((ada.id, false)));
    let claim = store
        .claim_setup_link(&second, t + Duration::days(2))
        .await
        .unwrap()
        .expect("an unused link");
    assert_eq!((claim.user.id, claim.make_admin), (ada.id, false));
    let set = claim.password_set(
        Outcome::Success,
        t + Duration::days(2),
        &AuditContext::system(),
    );
    claim.use_up(Uuid::now_v7(), &set).await.unwrap();
    assert!(
        store
            .claim_setup_link(&second, t + Duration::days(2))
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(store.setup_link(&second, t).await.unwrap(), None);

    let (third, _) = store
        .create_setup_link(ada.id, false, t, &AuditContext::system())
        .await
        .unwrap();
    let late = t + Duration::days(7) + Duration::seconds(1);
    assert_eq!(store.setup_link(&third, late).await.unwrap(), None);
    assert!(
        store
            .claim_setup_link(&third, late)
            .await
            .unwrap()
            .is_none()
    );
    // A dropped claim leaves the link as it was.
    drop(
        store
            .claim_setup_link(&third, t)
            .await
            .unwrap()
            .expect("unused"),
    );
    assert!(store.setup_link(&third, t).await.unwrap().is_some());
    assert_eq!(store.setup_link("unknown", t).await.unwrap(), None);
}

/// Sessions that ended, and setup links used or expired, are kept for a week,
/// then purged; so are expired authorisation requests, codes and device codes.
#[tokio::test]
async fn old_sign_in_records_are_purged() {
    let (store, _) = common::store().await;
    let user = |email: &'static str| {
        let store = store.clone();
        async move {
            store
                .create_local_user(email, "", &AuditContext::system())
                .await
                .unwrap()
                .id
        }
    };
    let ada = user("ada@example.com").await;
    let t = t0();
    // Sessions' records go to the month they are from.
    for days in [38, 8] {
        let then = t - Duration::days(days);
        store.ensure_partitions(then).await.unwrap();
    }
    let (live, _) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    let (ended_recently, _) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    store
        .end_session(
            &ended_recently.id,
            "revoked",
            t - Duration::days(6),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (ended_long_ago, _) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    store
        .end_session(
            &ended_long_ago.id,
            "revoked",
            t - Duration::days(8),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // Its time is long up: it ends now, and goes a week on.
    let (expired, _) = store
        .create_session(ada, CLI, t - Duration::days(38), &AuditContext::system())
        .await
        .unwrap();

    let (fresh_link, _) = store
        .create_setup_link(
            user("bob@example.com").await,
            false,
            t,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (expired_link, _) = store
        .create_setup_link(
            user("cy@example.com").await,
            false,
            t - Duration::days(15),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (used_link, _) = store
        .create_setup_link(
            user("di@example.com").await,
            false,
            t - Duration::days(9),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let claim = store
        .claim_setup_link(&used_link, t - Duration::days(8))
        .await
        .unwrap()
        .expect("unused");
    let set = claim.password_set(
        Outcome::Success,
        t - Duration::days(8),
        &AuditContext::system(),
    );
    claim.use_up(Uuid::now_v7(), &set).await.unwrap();

    // The purge ends no session itself.
    store.purge_sign_in_records(t).await.unwrap();
    assert_eq!(ended(&store, expired.id).await, None);
    store
        .end_expired_sessions(t, &AuditContext::system())
        .await
        .unwrap();
    store.purge_sign_in_records(t).await.unwrap();

    let sessions = async || -> BTreeSet<Uuid> {
        sqlx::query_scalar("select id from sessions")
            .fetch_all(store.pool())
            .await
            .unwrap()
            .into_iter()
            .collect()
    };
    let kept = sessions().await;
    assert_eq!(kept, [live.id, ended_recently.id, expired.id].into());
    assert!(!kept.contains(&ended_long_ago.id));
    let links: Vec<Vec<u8>> = sqlx::query_scalar("select token_sha256 from setup_links")
        .fetch_all(store.pool())
        .await
        .unwrap();
    assert_eq!(links, [hash_secret(&fresh_link).to_vec()]);
    let _ = expired_link;

    store
        .purge_sign_in_records(t + Duration::days(8))
        .await
        .unwrap();
    assert_eq!(sessions().await, [live.id].into());
}

#[tokio::test]
async fn install_settings_are_made_once() {
    let (store, sb) = common::store().await;
    let t = t0();
    assert!(!store.setup_completed().await.unwrap());
    store.complete_setup(t).await.unwrap();
    assert!(store.setup_completed().await.unwrap());
    assert!(store.complete_setup(t).await.is_err());

    let secret = store.dex_client_secret(&sb).await.unwrap();
    assert_eq!(secret.len(), 43);
    assert_eq!(store.dex_client_secret(&sb).await.unwrap(), secret);
    let sealed: Vec<u8> =
        sqlx::query_scalar("select value from install_settings where name = 'dex_client_secret'")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains(&secret));
}

#[tokio::test]
async fn signing_keys_rotate_and_publish_ahead() {
    let (store, sb) = common::store().await;
    let t = t0();
    assert!(store.active_signing_key(&sb, t).await.unwrap().is_none());
    let mut rx = store.listen().await.unwrap();
    assert!(
        store
            .rotate_signing_key(&sb, t, false, &AuditContext::system())
            .await
            .unwrap()
    );
    assert_eq!(next_change(&mut rx).await, ChangeKind::SigningKeys);
    // The first key signs at once.
    let first = store
        .active_signing_key(&sb, t)
        .await
        .unwrap()
        .expect("a key");
    assert_eq!(store.published_keys(t).await.unwrap(), [first.public()]);
    let (alg, sealed): (String, Vec<u8>) =
        sqlx::query_as("select alg, seed_ciphertext from signing_keys")
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!(alg, "ES384");
    assert_eq!(first.alg(), SigningAlgorithm::Es384);
    // The private scalar is stored sealed, never as it is.
    assert!(sealed.windows(48).all(|w| w != &first.private_bytes()[..]));
    assert!(
        !store
            .rotate_signing_key(&sb, t + Duration::days(1), false, &AuditContext::system())
            .await
            .unwrap()
    );

    // A forced rotation is published a minute before it signs.
    let t1 = t + Duration::days(2);
    assert!(
        store
            .rotate_signing_key(&sb, t1, true, &AuditContext::system())
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .active_signing_key(&sb, t1)
            .await
            .unwrap()
            .unwrap()
            .kid(),
        first.kid()
    );
    let published = store.published_keys(t1).await.unwrap();
    assert_eq!(published.len(), 2);
    let second = store
        .active_signing_key(&sb, t1 + Duration::seconds(60))
        .await
        .unwrap()
        .unwrap();
    assert_ne!(second.kid(), first.kid());
    assert!(published.contains(&second.public()) && published.contains(&first.public()));
    let snapshot = store.auth_snapshot(t1).await.unwrap();
    assert_eq!(snapshot.public_keys, published);

    // The retired key stays published 65 minutes after it stopped signing.
    let switched = t1 + Duration::seconds(60);
    let kids = |keys: Vec<sekisho_core::session_token::PublicKey>| {
        keys.into_iter().map(|k| k.kid).collect::<Vec<_>>()
    };
    let soon = store
        .published_keys(switched + Duration::minutes(64))
        .await
        .unwrap();
    assert!(kids(soon).contains(&first.kid().to_owned()));
    let gone = switched + Duration::minutes(66);
    assert_eq!(
        kids(store.published_keys(gone).await.unwrap()),
        [second.kid().to_owned()]
    );
    store
        .rotate_signing_key(&sb, gone, false, &AuditContext::system())
        .await
        .unwrap();
    let rows: i64 = sqlx::query_scalar("select count(*) from signing_keys")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 1);
    // Thirty days after the second key began to sign, the next is due.
    assert!(
        !store
            .rotate_signing_key(
                &sb,
                switched + Duration::days(29),
                false,
                &AuditContext::system()
            )
            .await
            .unwrap()
    );
    assert!(
        store
            .rotate_signing_key(
                &sb,
                switched + Duration::days(30),
                false,
                &AuditContext::system()
            )
            .await
            .unwrap()
    );
}

/// A key made before the switch to ES384, as an upgraded install has it:
/// stored `alg = 'EdDSA'`, signing since `not_before`.
async fn stored_eddsa_key(store: &Store, sb: &SecretBox, not_before: OffsetDateTime) -> SigningKey {
    let key = SigningKey::generate_with(SigningAlgorithm::EdDsa);
    sqlx::query(
        "insert into signing_keys (kid, alg, seed_ciphertext, public_x, not_before) \
         values ($1, 'EdDSA', $2, $3, $4)",
    )
    .bind(key.kid())
    .bind(sb.seal(&key.private_bytes()))
    .bind(key.public().key)
    .bind(not_before)
    .execute(store.pool())
    .await
    .unwrap();
    key
}

async fn kids(store: &Store, at: OffsetDateTime) -> Vec<String> {
    store
        .published_keys(at)
        .await
        .unwrap()
        .into_iter()
        .map(|k| k.kid)
        .collect()
}

#[tokio::test]
async fn an_eddsa_key_is_replaced_by_an_es384_key() {
    let (store, sb) = common::store().await;
    let t = t0();
    let old = stored_eddsa_key(&store, &sb, t - Duration::days(3)).await;
    // The key an upgraded install had is read back as it was made.
    let loaded = store.active_signing_key(&sb, t).await.unwrap().unwrap();
    assert_eq!(loaded.alg(), SigningAlgorithm::EdDsa);
    assert_eq!(loaded.public(), old.public());
    assert_eq!(store.published_keys(t).await.unwrap(), [old.public()]);

    // Startup after the upgrade (not forced, three days into the old key's
    // thirty) publishes an ES384 key at once, to sign a minute later.
    let mut rx = store.listen().await.unwrap();
    assert!(
        store
            .rotate_signing_key(&sb, t, false, &AuditContext::system())
            .await
            .unwrap()
    );
    assert_eq!(next_change(&mut rx).await, ChangeKind::SigningKeys);
    let published = store.published_keys(t).await.unwrap();
    assert_eq!(published.len(), 2);
    let new = published
        .iter()
        .find(|k| k.kid != old.kid())
        .expect("the new key")
        .clone();
    assert_eq!(new.alg, SigningAlgorithm::Es384);
    assert_eq!(new.key.len(), 97);
    assert!(published.contains(&old.public()));

    // The EdDSA key signs until then, the ES384 key from then on.
    let still = store
        .active_signing_key(&sb, t + Duration::seconds(59))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still.kid(), old.kid());
    assert_eq!(still.alg(), SigningAlgorithm::EdDsa);
    let switched = t + Duration::seconds(60);
    let signing = store
        .active_signing_key(&sb, switched)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(signing.kid(), new.kid);
    assert_eq!(signing.alg(), SigningAlgorithm::Es384);
    assert_eq!(signing.public(), new);

    // The new key is stored sealed, in the table's own algorithm column.
    let (alg, key_len): (String, i32) =
        sqlx::query_as("select alg, length(public_x) from signing_keys where kid = $1")
            .bind(&new.kid)
            .fetch_one(store.pool())
            .await
            .unwrap();
    assert_eq!((alg.as_str(), key_len), ("ES384", 97));

    // The EdDSA key stays published 65 minutes after it stopped signing, so
    // the access tokens it signed work for their hour.
    assert!(
        kids(&store, switched + Duration::minutes(64))
            .await
            .contains(&old.kid().to_owned())
    );
    let gone = switched + Duration::minutes(66);
    assert_eq!(kids(&store, gone).await, std::slice::from_ref(&new.kid));
    // The next rotation deletes it, and makes no key: the ES384 one is
    // current.
    assert!(
        !store
            .rotate_signing_key(&sb, gone, false, &AuditContext::system())
            .await
            .unwrap()
    );
    let rows: Vec<(String, String)> =
        sqlx::query_as("select kid, alg from signing_keys order by not_before")
            .fetch_all(store.pool())
            .await
            .unwrap();
    assert_eq!(rows, [(new.kid.clone(), "ES384".to_owned())]);
    // And a second startup straight after changes nothing.
    assert!(
        !store
            .rotate_signing_key(&sb, gone, false, &AuditContext::system())
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_current_es384_key_is_not_replaced_again() {
    let (store, sb) = common::store().await;
    let t = t0();
    assert!(
        store
            .rotate_signing_key(&sb, t, false, &AuditContext::system())
            .await
            .unwrap()
    );
    for hours in [1, 24, 24 * 29] {
        assert!(
            !store
                .rotate_signing_key(
                    &sb,
                    t + Duration::hours(hours),
                    false,
                    &AuditContext::system()
                )
                .await
                .unwrap()
        );
    }
    assert_eq!(store.published_keys(t).await.unwrap().len(), 1);
}

#[tokio::test]
async fn replicas_rotating_at_once_make_one_key() {
    let (store, sb) = common::store().await;
    let t = t0();
    let old = stored_eddsa_key(&store, &sb, t - Duration::days(1)).await;
    let ctx = AuditContext::system();
    let rotate = || store.rotate_signing_key(&sb, t, false, &ctx);
    let (a, b, c) = tokio::join!(rotate(), rotate(), rotate());
    assert_eq!(
        [a.unwrap(), b.unwrap(), c.unwrap()]
            .iter()
            .filter(|made| **made)
            .count(),
        1
    );
    let published = store.published_keys(t).await.unwrap();
    assert_eq!(published.len(), 2, "the old key and one ES384 key");
    let es384 = published
        .iter()
        .filter(|k| k.alg == SigningAlgorithm::Es384)
        .count();
    assert_eq!(es384, 1);
    assert!(published.contains(&old.public()));
}

#[tokio::test]
async fn a_stored_key_of_the_wrong_length_is_an_error_not_a_panic() {
    let (store, sb) = common::store().await;
    let t = t0();
    // The table refuses a public key of the wrong length for its algorithm.
    for (alg, public) in [
        ("EdDSA", vec![1u8; 31]),
        ("EdDSA", vec![1u8; 97]),
        ("ES384", vec![4u8; 96]),
        ("ES384", vec![4u8; 98]),
        ("ES384", [vec![2u8], vec![1u8; 96]].concat()),
        ("ES384", vec![1u8; 32]),
        ("RS256", vec![1u8; 32]),
    ] {
        let refused = sqlx::query(
            "insert into signing_keys (kid, alg, seed_ciphertext, public_x, not_before) \
             values ('0123456789abcdef', $1, $2, $3, now())",
        )
        .bind(alg)
        .bind(sb.seal(&[1; 48]))
        .bind(&public)
        .execute(store.pool())
        .await;
        assert!(refused.is_err(), "{alg} with {} bytes", public.len());
    }

    // A private part of the wrong length, sealed under the right key, is an
    // error when the key is loaded, never a panic.
    let key = SigningKey::generate();
    for (alg, sealed_len) in [("ES384", 32), ("ES384", 47), ("ES384", 49), ("EdDSA", 48)] {
        sqlx::query("delete from signing_keys")
            .execute(store.pool())
            .await
            .unwrap();
        let public = match alg {
            "ES384" => key.public().key,
            _ => {
                SigningKey::generate_with(SigningAlgorithm::EdDsa)
                    .public()
                    .key
            }
        };
        sqlx::query(
            "insert into signing_keys (kid, alg, seed_ciphertext, public_x, not_before) \
             values ('0123456789abcdef', $1, $2, $3, $4)",
        )
        .bind(alg)
        .bind(sb.seal(&vec![9u8; sealed_len]))
        .bind(public)
        .bind(t - Duration::hours(1))
        .execute(store.pool())
        .await
        .unwrap();
        let err = store.active_signing_key(&sb, t).await.unwrap_err();
        // Nothing of the key in the message.
        assert!(!err.to_string().contains("0909"), "{err}");
    }

    // A public key row whose point is not on the curve is an error too, in
    // the published keys and in the snapshot the hooks load.
    sqlx::query("delete from signing_keys")
        .execute(store.pool())
        .await
        .unwrap();
    let mut off_curve = vec![4u8];
    off_curve.extend([1u8; 96]);
    sqlx::query(
        "insert into signing_keys (kid, alg, seed_ciphertext, public_x, not_before) \
         values ('0123456789abcdef', 'ES384', $1, $2, $3)",
    )
    .bind(sb.seal(&[9; 48]))
    .bind(off_curve)
    .bind(t - Duration::hours(1))
    .execute(store.pool())
    .await
    .unwrap();
    assert!(store.published_keys(t).await.is_err());
    assert!(store.auth_snapshot(t).await.is_err());
}

#[tokio::test]
async fn concurrent_rotations_make_one_key() {
    let (store, sb) = common::store().await;
    let t = t0();
    let ctx = AuditContext::system();
    let (a, b) = tokio::join!(
        store.rotate_signing_key(&sb, t, false, &ctx),
        store.rotate_signing_key(&sb, t, false, &ctx)
    );
    assert_eq!(
        [a.unwrap(), b.unwrap()]
            .iter()
            .filter(|made| **made)
            .count(),
        1
    );
    assert_eq!(store.published_keys(t).await.unwrap().len(), 1);
}

#[tokio::test]
async fn dex_tokens_are_sealed_and_locked() {
    let (store, sb) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    store
        .save_dex_token(
            &sb,
            ada,
            "dex-refresh-one",
            None,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let sealed: Vec<u8> = sqlx::query_scalar("select refresh_ciphertext from dex_tokens")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("dex-refresh-one"));

    let mut first = store.lock_dex_token(&sb, ada).await.unwrap();
    assert_eq!(first.token(), Some("dex-refresh-one"));
    let second = {
        let (store, sb) = ((*store).clone(), sb.clone());
        tokio::spawn(async move {
            let lock = store.lock_dex_token(&sb, ada).await.unwrap();
            lock.token().map(str::to_owned)
        })
    };
    tokio::time::sleep(StdDuration::from_millis(300)).await;
    assert!(!second.is_finished(), "the second lock waits for the first");
    first.replace("dex-refresh-two").await.unwrap();
    first.commit().await.unwrap();
    assert_eq!(second.await.unwrap().as_deref(), Some("dex-refresh-two"));

    let mut lock = store.lock_dex_token(&sb, ada).await.unwrap();
    lock.delete().await.unwrap();
    lock.commit().await.unwrap();
    assert_eq!(store.lock_dex_token(&sb, ada).await.unwrap().token(), None);

    store
        .save_dex_token(
            &sb,
            ada,
            "dex-refresh-three",
            None,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .save_dex_token(
            &sb,
            ada,
            "dex-refresh-four",
            None,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(
        store.lock_dex_token(&sb, ada).await.unwrap().token(),
        Some("dex-refresh-four")
    );
    store.delete_dex_token(&ada).await.unwrap();
    assert_eq!(store.lock_dex_token(&sb, ada).await.unwrap().token(), None);

    // Offboarding deletes it in its own transaction.
    store
        .save_dex_token(
            &sb,
            ada,
            "dex-refresh-five",
            None,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    store
        .offboard(&ada, None, t0(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(store.lock_dex_token(&sb, ada).await.unwrap().token(), None);
}

/// A refusal of a token that has been replaced since, or of a person who has
/// signed in since, changes nothing.
#[tokio::test]
async fn a_refusal_out_of_date_changes_nothing() {
    let (store, sb) = common::store().await;
    let system = AuditContext::system();
    let ada = person(&store, "ada@example.com").await;
    let save = async |token: &'static str| {
        store
            .save_dex_token(&sb, ada, token, None, t0(), &system)
            .await
            .unwrap();
    };
    let seen = async || {
        let lock = store.lock_dex_token(&sb, ada).await.unwrap();
        lock.seen().clone()
    };
    save("one").await;
    let (session, _) = store.create_session(ada, CLI, t0(), &system).await.unwrap();

    let changes_nothing = async |old: DexTokenSeen| {
        assert!(
            !store
                .mark_idp_refused(ada, &old, t0(), &system)
                .await
                .unwrap(),
            "{old:?}"
        );
        assert!(store.user(&ada).await.unwrap().idp_refused_at.is_none());
        assert_eq!(ended(&store, session.id).await, None);
        assert_eq!(
            store.lock_dex_token(&sb, ada).await.unwrap().token(),
            Some("two")
        );
    };
    let replaced = seen().await;
    save("two").await;
    changes_nothing(replaced).await;

    let signed_in_since = seen().await;
    sqlx::query("update users set last_sign_in_at = now() + interval '1 minute' where id = $1")
        .bind(ada)
        .execute(store.pool())
        .await
        .unwrap();
    changes_nothing(signed_in_since).await;

    let current = seen().await;
    assert!(
        store
            .mark_idp_refused(ada, &current, t0(), &system)
            .await
            .unwrap()
    );
    assert_eq!(
        ended(&store, session.id).await.as_deref(),
        Some("idp_refused")
    );
    // Another check met the same refusal, and finds the token gone.
    assert!(
        store
            .mark_idp_refused(ada, &current, t0(), &system)
            .await
            .unwrap()
    );
}

/// A sign-in waiting for Dex is pending until it ends, or for as long as one
/// can take.
#[tokio::test]
async fn sign_ins_waiting_for_dex_are_pending_until_they_end_or_run_out() {
    let (store, _) = common::store().await;
    let first = store.begin_dex_exchange().await.unwrap();
    let left = store.begin_dex_exchange().await.unwrap();
    let pending = store.pending_dex_exchanges().await.unwrap();
    assert_eq!(pending.len(), 2);
    assert!(store.any_dex_exchange_pending(&[first]).await.unwrap());
    store.end_dex_exchange(&first).await.unwrap();
    assert!(!store.any_dex_exchange_pending(&[first]).await.unwrap());
    assert!(store.any_dex_exchange_pending(&pending).await.unwrap());

    // Its replica stopped.
    sqlx::query("update dex_exchanges set started_at = now() - interval '16 seconds'")
        .execute(store.pool())
        .await
        .unwrap();
    assert!(!store.any_dex_exchange_pending(&[left]).await.unwrap());
    assert!(store.pending_dex_exchanges().await.unwrap().is_empty());
    let later = OffsetDateTime::now_utc() + Duration::hours(2);
    store.purge_sign_in_records(later).await.unwrap();
    let rows: i64 = sqlx::query_scalar("select count(*) from dex_exchanges")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn idp_checks_are_claimed_once_a_day() {
    let (store, sb) = common::store().await;
    let admin = common::admin(&store).await;
    let spec = EnvironmentSpec {
        description: String::new(),
        notice: String::new(),
        access_groups: vec!["github/eng".into()],
        models: Vec::<ModelName>::new(),
        owner: None,
        ..EnvironmentSpec::new(EnvName::parse("data-team").unwrap())
    };
    let data = store
        .upsert_environment(spec, admin, &AuditContext::system())
        .await
        .unwrap()
        .spec
        .name;
    let t = t0();
    // Who is due: an enabled user with an active key and a Dex token.
    let owner = |email: String, key: bool, token: bool| {
        let (store, sb, data) = (&store, &sb, data.clone());
        async move {
            let id = person(store, &email).await;
            if key {
                store
                    .create_key(&data, id, &email, in_a_month(), &AuditContext::system())
                    .await
                    .unwrap();
            }
            if token {
                store
                    .save_dex_token(
                        sb,
                        id,
                        "dex-token",
                        None,
                        OffsetDateTime::now_utc(),
                        &AuditContext::system(),
                    )
                    .await
                    .unwrap();
            }
            id
        }
    };
    let ada = owner("ada@example.com".into(), true, true).await;
    owner("bob@example.com".into(), true, false).await; // no Dex token
    owner("carol@example.com".into(), false, true).await; // no key
    let dave = owner("dave@example.com".into(), true, true).await;
    let dave_key = store.list_user_keys(&dave).await.unwrap().remove(0);
    store
        .set_suspended(&dave_key.id, true, &AuditContext::system())
        .await
        .unwrap(); // no active key
    let erin = owner("erin@example.com".into(), true, true).await;
    store
        .set_disabled(&erin, true, t, &AuditContext::system())
        .await
        .unwrap();

    assert_eq!(store.claim_idp_checks(t, 10).await.unwrap(), [ada]);
    assert!(
        store
            .claim_idp_checks(t + Duration::hours(1), 10)
            .await
            .unwrap()
            .is_empty()
    );
    let next_day = t + Duration::hours(24) + Duration::seconds(1);
    assert_eq!(store.claim_idp_checks(next_day, 10).await.unwrap(), [ada]);
    store.release_idp_check(&ada).await.unwrap();
    assert_eq!(store.claim_idp_checks(next_day, 10).await.unwrap(), [ada]);

    // Refused at the identity provider: sessions end, the Dex token goes.
    let (session, _) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    let mut rx = store.listen().await.unwrap();
    common::idp_refuses(&store, &sb, ada, t, &AuditContext::system()).await;
    let mut seen = BTreeSet::new();
    for _ in 0..2 {
        seen.insert(format!("{:?}", next_change(&mut rx).await));
    }
    assert_eq!(seen, ["Sessions", "Users"].map(String::from).into());
    assert!(store.user(&ada).await.unwrap().idp_refused_at.is_some());
    assert_eq!(
        ended(&store, session.id).await.as_deref(),
        Some("idp_refused")
    );
    assert_eq!(store.lock_dex_token(&sb, ada).await.unwrap().token(), None);

    // Two sweeps at once share no user.
    let mut due = Vec::new();
    for i in 0..20 {
        due.push(owner(format!("owner{i}@example.com"), true, true).await);
    }
    let later = next_day + Duration::days(2);
    let (a, b) = tokio::join!(
        store.claim_idp_checks(later, 20),
        store.claim_idp_checks(later, 20)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    let a_set: HashSet<Uuid> = a.iter().copied().collect();
    assert!(b.iter().all(|id| !a_set.contains(id)), "{a:?} {b:?}");
    let all: HashSet<Uuid> = a.into_iter().chain(b).collect();
    assert_eq!(all, due.into_iter().collect::<HashSet<Uuid>>());
}

#[tokio::test]
async fn a_session_keeps_the_resource_it_is_for() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let t = t0();
    let resource = "https://gw.test/env/dev/mcp";
    let (session, token) = store
        .create_session_for(
            ada,
            "sekisho-pi",
            Some(resource),
            t,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    assert_eq!(session.resource.as_deref(), Some(resource));
    match store
        .begin_refresh(&token, "sekisho-pi", t, &AuditContext::system())
        .await
        .unwrap()
    {
        RefreshCheck::Live(lock) => {
            assert_eq!(lock.session().resource.as_deref(), Some(resource));
        }
        other => panic!("expected Live, got {other:?}"),
    }
    let (cli, _) = store
        .create_session(ada, CLI, t, &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(cli.resource, None);
}

#[tokio::test]
async fn a_consent_is_approved_once_and_taken_once() {
    let (store, _) = common::store().await;
    let ada = person(&store, "ada@example.com").await;
    let t = t0();
    let new = || NewConsent {
        user: ada,
        client_id: "sekisho-pi".into(),
        client_name: "Pi".into(),
        redirect_uri: "http://127.0.0.1:9/callback".into(),
        client_state: Some("client-state".into()),
        code_challenge: "client-challenge".into(),
        resource: "https://gw.test/env/dev/mcp".into(),
        browser_sha256: [7; 32],
    };
    let about = ConsentAbout {
        registered: "tool",
        environment: None,
    };
    let id = store.save_consent(new(), t).await.unwrap();
    let stored: Vec<u8> = sqlx::query_scalar("select id_sha256 from consents")
        .fetch_one(store.pool())
        .await
        .unwrap();
    assert_eq!(stored, hash_secret(&id));
    let read = store.consent(&id, t).await.unwrap().expect("the consent");
    assert_eq!(read.request, new());
    assert!(!read.approved);
    // Not yet approved: there is nothing to continue.
    assert_eq!(store.take_approved_consent(&id, t).await.unwrap(), None);
    assert!(
        store
            .approve_consent(&id, t, &about, &AuditContext::system())
            .await
            .unwrap()
    );
    assert!(
        !store
            .approve_consent(&id, t, &about, &AuditContext::system())
            .await
            .unwrap()
    );
    assert!(store.consent(&id, t).await.unwrap().unwrap().approved);
    assert_eq!(
        store.take_approved_consent(&id, t).await.unwrap(),
        Some(new())
    );
    assert_eq!(store.take_approved_consent(&id, t).await.unwrap(), None);
    assert!(
        !store
            .delete_consent(&id, t, &about, &AuditContext::system())
            .await
            .unwrap()
    );

    let denied = store.save_consent(new(), t).await.unwrap();
    assert!(
        store
            .delete_consent(&denied, t, &about, &AuditContext::system())
            .await
            .unwrap()
    );
    assert_eq!(store.consent(&denied, t).await.unwrap(), None);

    // Ten minutes, whatever was done in them.
    let late = store.save_consent(new(), t).await.unwrap();
    let approved = store.save_consent(new(), t).await.unwrap();
    store
        .approve_consent(&approved, t, &about, &AuditContext::system())
        .await
        .unwrap();
    let after = t + Duration::minutes(10);
    assert_eq!(store.consent(&late, after).await.unwrap(), None);
    assert!(
        !store
            .approve_consent(&late, after, &about, &AuditContext::system())
            .await
            .unwrap()
    );
    assert_eq!(
        store.take_approved_consent(&approved, after).await.unwrap(),
        None
    );
}
