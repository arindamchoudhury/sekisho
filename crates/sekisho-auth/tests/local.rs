//! Local accounts: the first admin on `/setup`, setup links, resets and
//! `sekisho admin-link`'s recovery link. Passwords go to Dex as bcrypt
//! hashes, and nowhere else.

mod common;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration as StdDuration, Instant};

use axum::http::{StatusCode, header};
use common::app::*;
use sekisho_auth::dex::{DexError, DexIdentity};
use sekisho_auth::local::{
    self, PasswordError, SetupLink, check_password, context_words, hash_password,
};
use sekisho_core::audit::AuditContext;
use sekisho_store::{LOCAL_CONNECTOR, RefreshCheck, Store};
use time::Duration;
use url::Url;
use uuid::Uuid;

const PASSWORD: &str = "correct horse battery staple";

/// Everything every test in this binary logs, at every level.
fn logs() -> Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = Arc::clone(&buffer);
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .with_writer(move || Capture(Arc::clone(&writer)))
            .init();
        buffer
    })
    .clone()
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Every row of every table, as PostgreSQL prints it.
async fn database_text(store: &Store) -> String {
    let tables: Vec<String> = sqlx::query_scalar(
        "select table_name::text from information_schema.tables \
         where table_schema = 'public' and table_type = 'BASE TABLE'",
    )
    .fetch_all(store.pool())
    .await
    .unwrap();
    assert!(tables.len() > 10, "{tables:?}");
    let mut text = String::new();
    for table in tables {
        // Table names from the catalog, quoted.
        let all = sqlx::AssertSqlSafe(format!("select t::text from \"{table}\" t"));
        let rows: Vec<String> = sqlx::query_scalar(all)
            .fetch_all(store.pool())
            .await
            .unwrap();
        for row in rows {
            text.push_str(&row);
            text.push('\n');
        }
    }
    text
}

fn hex(s: &str) -> String {
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

/// The path of a setup link.
fn path(link: &SetupLink) -> String {
    link.url.path().to_owned()
}

async fn set_password(t: &T, link: &SetupLink, password: &str, confirm: &str) -> Reply {
    t.post_form(&path(link), &[("password", password), ("confirm", confirm)])
        .await
}

async fn first_admin(t: &T, token: &str, email: &str, password: &str, confirm: &str) -> Reply {
    t.post_form(
        "/setup",
        &[
            ("bootstrap_token", token),
            ("email", email),
            ("name", "Root"),
            ("password", password),
            ("confirm", confirm),
        ],
    )
    .await
}

/// A local account invited by an admin, and its link.
async fn invited(t: &T, email: &str) -> (sekisho_store::User, SetupLink) {
    local::invite(&t.state, email, "Ada", &AuditContext::system())
        .await
        .unwrap()
}

#[test]
fn password_rules() {
    let none: Vec<String> = Vec::new();
    let ada = context_words("ada.lovelace@example.com", "Ada Lovelace");
    assert!(ada.contains(&"lovelace".to_owned()) && ada.contains(&"sekisho".to_owned()));
    let check = |p: &str| check_password(p, &ada);

    assert_eq!(check(PASSWORD), Ok(()));
    assert_eq!(check("my cat eats tulips on fridays"), Ok(()));
    // 14 characters.
    assert_eq!(check("violet anchor "), Err(PasswordError::TooShort));
    // Characters, not bytes: eight two-byte letters are eight characters.
    assert_eq!(check("éèêëàâäç"), Err(PasswordError::TooShort));
    // 72 bytes is the most; 25 three-byte characters are 75.
    let long = "plumber galaxy orbit fern, violet anchor quietly drums; my cat eats tulips";
    assert!(long.len() > 72);
    assert_eq!(check(&long[..72]), Ok(()));
    assert_eq!(check(&long[..73]), Err(PasswordError::TooLong));
    assert_eq!(check(&"€".repeat(25)), Err(PasswordError::TooLong));

    // Long enough, but easy to guess: common passwords, patterns, repeats,
    // sequences, and the account's own words.
    for guessable in [
        "passwordpassword",
        "Password1234567!",
        "aaaaaaaaaaaaaaa",
        "qwertyuiopasdfgh",
        "123456789012345",
        "abcdefghijklmno",
        "iloveyou12345678",
        "sekishosekisho1",
        "adalovelace2026!",
    ] {
        assert!(
            matches!(check(guessable), Err(PasswordError::Guessable(_))),
            "{guessable}"
        );
    }
    // The account's email is only known as such through the context.
    assert_eq!(check_password("ada.lovelace@example.com", &none), Ok(()));
    assert!(matches!(
        check("ada.lovelace@example.com"),
        Err(PasswordError::Guessable(_))
    ));
    // zxcvbn's hint goes into the message.
    let message = check("aaaaaaaaaaaaaaa").unwrap_err().to_string();
    assert!(
        message.contains("too easy to guess") && message.contains("Repeats"),
        "{message}"
    );

    let hash = hash_password(PASSWORD);
    assert!(hash.starts_with("$2b$12$"), "{hash}");
    assert!(bcrypt::verify(PASSWORD, &hash).unwrap());
}

#[tokio::test]
async fn setup_creates_the_first_admin_once() {
    let t = setup().await;
    let form = t.get("/setup").await;
    assert_eq!(form.status, StatusCode::OK);
    assert_page(&form, "setup form");
    assert!(
        form.text().contains("name=\"bootstrap_token\""),
        "{}",
        form.text()
    );

    let done = first_admin(&t, BOOTSTRAP, " Root@Example.com ", PASSWORD, PASSWORD).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    assert_page(&done, "set up");
    let root = t
        .store
        .local_user_by_email("root@example.com")
        .await
        .unwrap()
        .expect("the first admin");
    assert!(root.local && root.admin, "{root:?}");
    assert_eq!(root.email, "root@example.com");
    assert!(t.store.setup_completed().await.unwrap());
    let entry = t.dex.password("root@example.com").expect("Dex's entry");
    assert_eq!(Some(entry.user_id), root.local_dex_user_id);
    assert!(bcrypt::verify(PASSWORD, &entry.bcrypt_hash).unwrap());

    // Once only.
    for reply in [
        t.get("/setup").await,
        first_admin(&t, BOOTSTRAP, "second@example.com", PASSWORD, PASSWORD).await,
    ] {
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        assert!(
            reply.text().contains("Sekisho is set up; sign in."),
            "{}",
            reply.text()
        );
        assert_page(&reply, "already set up");
    }
    assert!(
        t.store
            .local_user_by_email("second@example.com")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn setup_needs_the_bootstrap_token() {
    let t = setup().await;
    for token in ["not-the-token", ""] {
        let started = Instant::now();
        let reply = first_admin(&t, token, "root@example.com", PASSWORD, PASSWORD).await;
        assert!(started.elapsed() >= StdDuration::from_secs(1), "{token:?}");
        assert_eq!(reply.status, StatusCode::UNAUTHORIZED, "{token:?}");
        assert!(
            reply.text().contains("name=\"bootstrap_token\""),
            "form again"
        );
        // What was typed stays, except the secrets.
        assert!(reply.text().contains("root@example.com"));
        assert!(!reply.text().contains(PASSWORD));
    }
    assert!(!t.store.setup_completed().await.unwrap());
    assert!(t.store.list_users().await.unwrap().is_empty());
    assert!(t.dex.password("root@example.com").is_none());
}

/// One bootstrap token is checked at a time, and a wrong one keeps the
/// check busy for a second. A try while one is being checked is answered
/// 429 at once, so parallel guesses gain nothing and wait on nothing.
#[tokio::test]
async fn bootstrap_guesses_are_refused_while_one_is_checked() {
    let t = setup().await;
    let started = Instant::now();
    let email = "root@example.com";
    let replies = tokio::join!(
        first_admin(&t, "guess one", email, PASSWORD, PASSWORD),
        first_admin(&t, "guess two", email, PASSWORD, PASSWORD),
        first_admin(&t, "guess three", email, PASSWORD, PASSWORD),
    );
    let replies = [replies.0, replies.1, replies.2];
    let mut statuses: Vec<u16> = replies.iter().map(|r| r.status.as_u16()).collect();
    statuses.sort();
    assert_eq!(statuses, [401, 429, 429]);
    for busy in replies
        .iter()
        .filter(|r| r.status == StatusCode::TOO_MANY_REQUESTS)
    {
        assert_eq!(busy.header(header::RETRY_AFTER), Some("1"));
        assert_page(busy, "busy setup page");
    }
    let took = started.elapsed();
    assert!(
        took < StdDuration::from_secs(2),
        "the guesses took {took:?}"
    );
    assert!(
        took >= StdDuration::from_secs(1),
        "a wrong token took {took:?}"
    );
}

#[tokio::test]
async fn a_setup_link_sets_the_password_in_dex_once() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    assert!(ada.local && !ada.admin);
    assert!(
        link.url.as_str().starts_with(&format!("{ISSUER}/setup/")),
        "{}",
        link.url
    );
    assert_eq!(link.expires_at, t.now() + Duration::days(7));
    // The link's token stays out of Debug output.
    assert!(!format!("{link:?}").contains(&path(&link)[7..]));

    let form = t.get(&path(&link)).await;
    assert_eq!(form.status, StatusCode::OK);
    assert_page(&form, "setup link form");
    assert!(form.text().contains("ada@example.com"), "{}", form.text());

    let done = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert_eq!(done.status, StatusCode::OK, "{}", done.text());
    assert_page(&done, "password set");
    let entry = t.dex.password("ada@example.com").expect("Dex's entry");
    assert!(entry.bcrypt_hash.starts_with("$2"), "{}", entry.bcrypt_hash);
    assert_eq!(entry.bcrypt_hash.split('$').nth(2), Some("12"), "cost 12");
    assert!(bcrypt::verify(PASSWORD, &entry.bcrypt_hash).unwrap());
    assert_eq!(Some(entry.user_id.clone()), ada.local_dex_user_id);
    assert!(!t.store.user(&ada.id).await.unwrap().admin);

    // Once.
    for reply in [
        t.get(&path(&link)).await,
        set_password(
            &t,
            &link,
            "another password entirely",
            "another password entirely",
        )
        .await,
    ] {
        assert_eq!(reply.status, StatusCode::NOT_FOUND);
        assert_page(&reply, "used link");
    }
    assert!(
        bcrypt::verify(
            PASSWORD,
            &t.dex.password("ada@example.com").unwrap().bcrypt_hash
        )
        .unwrap()
    );

    // An expired or unknown link.
    let (_, late) = invited(&t, "late@example.com").await;
    t.advance(Duration::days(7));
    assert_eq!(t.get(&path(&late)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        t.get("/setup/not-a-token").await.status,
        StatusCode::NOT_FOUND
    );
}

/// Two submissions of one link at once: only one uses it, the other finds it
/// used, and Dex keeps the password of the one told it worked.
#[tokio::test]
async fn one_link_submitted_twice_at_once_sets_one_password() {
    let t = setup().await;
    let (_, link) = invited(&t, "ada@example.com").await;
    t.dex.delay_passwords(StdDuration::from_millis(300));
    let other = "my cat eats tulips on fridays";
    let (first, second) = tokio::join!(set_password(&t, &link, PASSWORD, PASSWORD), async {
        tokio::time::sleep(StdDuration::from_millis(100)).await;
        set_password(&t, &link, other, other).await
    });
    let (worked, gone) = (StatusCode::OK, StatusCode::NOT_FOUND);
    let kept = match (first.status, second.status) {
        (a, b) if (a, b) == (worked, gone) => PASSWORD,
        (a, b) if (a, b) == (gone, worked) => other,
        answers => panic!("{answers:?}"),
    };
    let entry = t.dex.password("ada@example.com").expect("Dex's entry");
    assert!(
        bcrypt::verify(kept, &entry.bcrypt_hash).unwrap(),
        "Dex holds the password of the submission that was refused"
    );
    // The other asked too late to be recorded, or was overtaken.
    let (used, overtaken): (Vec<_>, Vec<_>) = passwords_set(&t)
        .await
        .into_iter()
        .partition(|outcomes| *outcomes == ["unknown", "success"]);
    assert_eq!(used.len(), 1);
    assert!(overtaken.len() <= 1, "{overtaken:?}");
    assert!(
        overtaken.iter().all(|set| *set == ["unknown", "failure"]),
        "{overtaken:?}"
    );
}

/// Disabling an account deletes its unused links: enabling it again brings
/// none back. Offboarding and deleting a local account disable it.
#[tokio::test]
async fn disabling_an_account_deletes_its_unused_links() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    t.store
        .set_disabled(&ada.id, true, t.now(), &AuditContext::system())
        .await
        .unwrap();
    t.store
        .set_disabled(&ada.id, false, t.now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(t.get(&path(&link)).await.status, StatusCode::NOT_FOUND);

    let (bob, link) = invited(&t, "bob@example.com").await;
    t.store
        .offboard(&bob.id, None, t.now(), &AuditContext::system())
        .await
        .unwrap();
    t.store
        .set_disabled(&bob.id, false, t.now(), &AuditContext::system())
        .await
        .unwrap();
    assert_eq!(t.get(&path(&link)).await.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn passwords_follow_the_rules() {
    let t = setup().await;
    let (_, link) = invited(&t, "ada@example.com").await;
    let too_long = "€".repeat(25);
    for (password, confirm, says) in [
        ("violet anchor ", "violet anchor ", "at least 15 characters"),
        (
            "passwordpassword1",
            "passwordpassword1",
            "too easy to guess",
        ),
        (
            "ada@example.com 2026",
            "ada@example.com 2026",
            "too easy to guess",
        ),
        (too_long.as_str(), too_long.as_str(), "at most 72 bytes"),
        (
            PASSWORD,
            "correct horse battery stapler",
            "passwords don&#39;t match",
        ),
        ("", "", "at least 15 characters"),
    ] {
        let reply = set_password(&t, &link, password, confirm).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST, "{says}");
        assert!(
            reply.text().contains("name=\"password\""),
            "form again: {says}"
        );
        assert!(reply.text().contains(says), "{says}: {}", reply.text());
        assert!(t.dex.password("ada@example.com").is_none(), "{says}");
    }
    // The link still works.
    assert_eq!(
        set_password(&t, &link, PASSWORD, PASSWORD).await.status,
        StatusCode::OK
    );

    // The same rules on /setup.
    let reply = first_admin(
        &t,
        BOOTSTRAP,
        "root@example.com",
        "violet anchor ",
        "violet anchor ",
    )
    .await;
    assert_eq!(reply.status, StatusCode::BAD_REQUEST);
    assert!(reply.text().contains("at least 15 characters"));
    assert!(!t.store.setup_completed().await.unwrap());
}

#[tokio::test]
async fn a_dex_failure_keeps_the_link() {
    let t = setup().await;
    let (_, link) = invited(&t, "ada@example.com").await;
    t.dex
        .fail_grpc(Some(DexError::Unreachable("gRPC call timed out".into())));
    let reply = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(reply.text().contains("name=\"password\""), "form again");
    t.dex.fail_grpc(None);
    assert_eq!(
        set_password(&t, &link, PASSWORD, PASSWORD).await.status,
        StatusCode::OK
    );

    // A first admin whose Dex password failed can try again.
    t.dex
        .fail_grpc(Some(DexError::Unavailable("gRPC Internal".into())));
    let reply = first_admin(&t, BOOTSTRAP, "root@example.com", PASSWORD, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(!t.store.setup_completed().await.unwrap());
    t.dex.fail_grpc(None);
    let reply = first_admin(&t, BOOTSTRAP, "root@example.com", PASSWORD, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert!(t.store.setup_completed().await.unwrap());
}

/// The password is at Dex when the person's browser goes away: the link is
/// used up all the same, and the records are there.
#[tokio::test]
async fn a_password_set_by_someone_who_hangs_up_is_recorded() {
    let t = setup().await;
    let public = Url::parse(ISSUER).unwrap();
    let link = local::admin_link(&t.store, &public, "root@example.com", t.now())
        .await
        .unwrap();
    t.dex.stall_after_changes(StdDuration::from_millis(500));
    let at_dex = async {
        while t.dex.password("root@example.com").is_none() {
            tokio::time::sleep(StdDuration::from_millis(10)).await;
        }
    };
    tokio::select! {
        reply = set_password(&t, &link, PASSWORD, PASSWORD) => panic!("{}", reply.text()),
        () = at_dex => {}
    }
    let deadline = Instant::now() + StdDuration::from_secs(5);
    while t.events("user.admin_granted").await.is_empty() {
        assert!(Instant::now() < deadline, "the change wasn't finished");
        tokio::time::sleep(StdDuration::from_millis(50)).await;
    }
    assert_eq!(passwords_set(&t).await, [["unknown", "success"]]);
    t.dex.stall_after_changes(StdDuration::ZERO);
    let again = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert_eq!(again.status, StatusCode::NOT_FOUND, "the link is used");
}

/// Dex may have taken a password it never answered for, and one it answered
/// with an error for: it gives the same error when its database saved the
/// password and only the answer was lost. So those stay unknown. Only one Dex
/// was never reached for is recorded as failed.
#[tokio::test]
async fn a_password_dex_never_answered_for_is_recorded_as_unknown() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    for (error, outcomes) in [
        (
            DexError::Unreachable("connection refused".into()),
            &["unknown", "failure"][..],
        ),
        (
            DexError::Unavailable("gRPC ResourceExhausted".into()),
            &["unknown"],
        ),
        (DexError::Invalid("gRPC Unknown".into()), &["unknown"]),
    ] {
        t.dex.fail_grpc(Some(error));
        let reply = set_password(&t, &link, PASSWORD, PASSWORD).await;
        assert!(reply.status.is_server_error(), "{}", reply.status);
        assert_eq!(passwords_set(&t).await.last().unwrap(), outcomes);
    }
    let set = t.events("local_account.password_set").await;
    let reasons: Vec<_> = set.iter().map(|row| row.reason.as_deref()).collect();
    assert_eq!(reasons, [None, Some("unavailable"), None, None]);

    t.dex
        .fail_grpc(Some(DexError::NoAnswer("gRPC call timed out".into())));
    let reply = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::SERVICE_UNAVAILABLE);
    t.dex.fail_grpc(None);
    // The link still works, and its use is two records of its own.
    let reply = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(
        passwords_set(&t).await[3..],
        [vec!["unknown"], vec!["unknown", "success"]]
    );
    for row in &t.events("local_account.password_set").await {
        assert_eq!(row.actor_kind, "anonymous");
        assert_eq!(row.target_kind.as_deref(), Some("person"));
        assert_eq!(row.target_id, Some(ada.id.to_string()));
        assert_eq!(row.target_name.as_deref(), Some("ada@example.com"));
        assert!(!row.text.contains(PASSWORD), "{}", row.text);
    }
    no_link_is_recorded(&t, &link).await;
}

/// No password goes to Dex before its first record is saved.
#[tokio::test]
async fn a_password_whose_record_cannot_be_saved_is_not_set() {
    let t = setup().await;
    let (_, link) = invited(&t, "ada@example.com").await;
    for statement in [
        "create function refuse() returns trigger language plpgsql as \
         $$ begin raise exception 'no'; end $$",
        "create trigger refuse before insert on audit_events for each row \
         when (new.outcome = 'unknown') execute function refuse()",
    ] {
        sqlx::query(statement)
            .execute(t.store.pool())
            .await
            .unwrap();
    }
    let reply = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert!(reply.status.is_server_error(), "{}", reply.status);
    assert!(t.dex.password("ada@example.com").is_none());
    // Its answer could have been lost with the record saved, so what is known
    // is recorded: the password wasn't set.
    assert_eq!(passwords_set(&t).await, [["failure"]]);
    let set = t.events("local_account.password_set").await;
    assert_eq!(set[0].reason.as_deref(), Some("unavailable"));

    sqlx::query("drop trigger refuse on audit_events")
        .execute(t.store.pool())
        .await
        .unwrap();
    let reply = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
}

/// Waits until Dex holds a password for `email`.
async fn until_dex_has(t: &T, email: &str) {
    let waited = async {
        while t.dex.password(email).is_none() {
            tokio::time::sleep(StdDuration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(StdDuration::from_secs(10), waited)
        .await
        .expect("Dex got the password");
}

/// The database can fail once Dex has the password. That it was being set is
/// recorded before Dex is asked, so it is known whatever the database does
/// next, and how it ended follows when the database answers again.
#[tokio::test]
async fn a_password_set_as_the_database_fails_is_recorded() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    t.dex.stall_after_changes(StdDuration::from_millis(1500));
    let (reply, asked) = tokio::join!(set_password(&t, &link, PASSWORD, PASSWORD), async {
        until_dex_has(&t, "ada@example.com").await;
        let asked = t.events("local_account.password_set").await;
        // The link's transaction is lost, as when PostgreSQL restarts.
        let lost: i64 = sqlx::query_scalar(
            "select count(*) filter (where pg_terminate_backend(pid)) from pg_stat_activity \
             where datname = current_database() and state = 'idle in transaction'",
        )
        .fetch_one(t.store.pool())
        .await
        .unwrap();
        assert_eq!(lost, 1, "the link's transaction");
        asked
    });
    assert!(reply.status.is_server_error(), "{}", reply.status);
    assert_eq!(asked.len(), 1, "before Dex answered: {asked:#?}");
    assert_eq!(asked[0].outcome, "unknown");

    let set = t.events("local_account.password_set").await;
    assert_eq!(set.len(), 2, "{set:#?}");
    assert_eq!((&*set[0].outcome, &*set[1].outcome), ("unknown", "success"));
    assert!(set[0].request_id.is_some(), "{set:#?}");
    assert_eq!(set[0].request_id, set[1].request_id, "one submission");
    for row in &set {
        assert_eq!(row.actor_kind, "anonymous");
        assert_eq!(row.target_id, Some(ada.id.to_string()));
        assert!(!row.text.contains(PASSWORD), "{}", row.text);
    }
    no_link_is_recorded(&t, &link).await;

    // The link wasn't used up, so the person can go on with it.
    t.dex.stall_after_changes(StdDuration::ZERO);
    let again = set_password(&t, &link, PASSWORD, PASSWORD).await;
    assert_eq!(again.status, StatusCode::OK, "{}", again.text());
}

/// The link is let go once the first record is saved. If it stops working
/// before it is claimed again, Dex isn't asked, and that is recorded too.
#[tokio::test]
async fn a_link_used_by_another_meanwhile_sets_no_password() {
    let t = setup().await;
    let (_, link) = invited(&t, "ada@example.com").await;
    // Holds the link, so that the submission waits for it, and then the
    // other use of it waits behind the submission.
    let mut holder = t.store.pool().begin().await.unwrap();
    sqlx::query("select 1 from setup_links for update")
        .execute(&mut *holder)
        .await
        .unwrap();
    let (reply, ()) = tokio::join!(set_password(&t, &link, PASSWORD, PASSWORD), async {
        until_locks_are_waited_on(&t, 1).await;
        let other = tokio::spawn({
            let pool = t.store.pool().clone();
            async move {
                sqlx::query("update setup_links set used_at = now()")
                    .execute(&pool)
                    .await
            }
        });
        until_locks_are_waited_on(&t, 2).await;
        holder.commit().await.unwrap();
        other.await.unwrap().unwrap();
    });
    assert_eq!(reply.status, StatusCode::NOT_FOUND, "{}", reply.text());
    assert!(t.dex.password("ada@example.com").is_none());
    assert_eq!(passwords_set(&t).await, [["unknown", "failure"]]);
    let set = t.events("local_account.password_set").await;
    assert_eq!(set[1].reason.as_deref(), Some("superseded"));
}

/// Waits until `n` statements in this test's database wait for a lock.
async fn until_locks_are_waited_on(t: &T, n: i64) {
    for _ in 0..1000 {
        let waiting: i64 = sqlx::query_scalar(
            "select count(*) from pg_stat_activity \
             where datname = current_database() and wait_event_type = 'Lock'",
        )
        .fetch_one(t.store.pool())
        .await
        .unwrap();
        if waiting >= n {
            return;
        }
        tokio::time::sleep(StdDuration::from_millis(10)).await;
    }
    panic!("{n} statements didn't wait for a lock within 10 s");
}

#[tokio::test]
async fn the_password_never_reaches_the_database_or_the_log() {
    let logs = logs();
    let t = setup().await;
    let secret = "a password nobody would ever log 7f3a";
    let (ada, link) = invited(&t, "ada@example.com").await;
    let setup_token = path(&link)["/setup/".len()..].to_owned();
    assert_eq!(
        set_password(&t, &link, secret, secret).await.status,
        StatusCode::OK
    );
    let root = "another secret for the first admin 9c1e";
    assert_eq!(
        first_admin(&t, BOOTSTRAP, "root@example.com", root, root)
            .await
            .status,
        StatusCode::OK
    );
    // The rejected attempts too.
    first_admin(
        &t,
        BOOTSTRAP,
        "late@example.com",
        "a third password 5d2b",
        "x",
    )
    .await;
    first_admin(
        &t,
        "wrong bootstrap token 8e4f",
        "late@example.com",
        root,
        root,
    )
    .await;
    let hashes = [
        t.dex.password("ada@example.com").unwrap().bcrypt_hash,
        t.dex.password("root@example.com").unwrap().bcrypt_hash,
    ];

    let database = database_text(&t.store).await;
    let logged = String::from_utf8_lossy(&logs.lock().unwrap()).into_owned();
    assert!(
        logged.contains(&ada.id.to_string()),
        "the log names users by ID: {logged}"
    );
    for (what, value) in [
        ("Ada's password", secret.to_owned()),
        ("Ada's password in hex", hex(secret)),
        ("the first admin's password", root.to_owned()),
        ("the first admin's password in hex", hex(root)),
        ("a rejected password", "a third password 5d2b".to_owned()),
        (
            "a wrong bootstrap token",
            "wrong bootstrap token 8e4f".to_owned(),
        ),
        ("the bootstrap token", BOOTSTRAP.to_owned()),
        ("the setup link's token", setup_token.clone()),
        ("Ada's bcrypt hash", hashes[0].clone()),
        ("the first admin's bcrypt hash", hashes[1].clone()),
    ] {
        assert!(!database.contains(&value), "{what} is in the database");
        assert!(!logged.contains(&value), "{what} is in the log");
    }
}

#[tokio::test]
async fn a_reset_removes_the_old_password_and_ends_sessions() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    assert_eq!(
        set_password(&t, &link, PASSWORD, PASSWORD).await.status,
        StatusCode::OK
    );
    let (_, refresh) = t
        .store
        .create_session(ada.id, CLI, t.now(), &AuditContext::system())
        .await
        .unwrap();
    t.store
        .save_dex_token(
            &t.sb,
            ada.id,
            "dex-refresh-token",
            None,
            t.now(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    // An unused link from before the reset.
    let earlier = local::reset(&t.state, &ada.id, &AuditContext::system())
        .await
        .unwrap();

    let link = local::reset(&t.state, &ada.id, &AuditContext::system())
        .await
        .unwrap();
    assert!(
        t.dex.password("ada@example.com").is_none(),
        "the old password is gone"
    );
    assert!(matches!(
        t.store
            .begin_refresh(&refresh, CLI, t.now(), &AuditContext::system())
            .await
            .unwrap(),
        RefreshCheck::Ended
    ));
    let reason: String = sqlx::query_scalar("select end_reason from sessions where user_id = $1")
        .bind(ada.id)
        .fetch_one(t.store.pool())
        .await
        .unwrap();
    assert_eq!(reason, "password_reset");
    assert_eq!(t.stored_dex_token(ada.id).await, None);
    // Only the newest link works.
    assert_eq!(t.get(&path(&earlier)).await.status, StatusCode::NOT_FOUND);
    assert_eq!(
        set_password(&t, &link, "a brand new password", "a brand new password")
            .await
            .status,
        StatusCode::OK
    );
    assert!(t.dex.password("ada@example.com").is_some());

    // Dex down: nothing changes in Sekisho.
    let (_, refresh) = t
        .store
        .create_session(ada.id, CLI, t.now(), &AuditContext::system())
        .await
        .unwrap();
    t.dex
        .fail_grpc(Some(DexError::Unreachable("gRPC call timed out".into())));
    assert!(
        local::reset(&t.state, &ada.id, &AuditContext::system())
            .await
            .is_err()
    );
    assert!(matches!(
        t.store
            .begin_refresh(&refresh, CLI, t.now(), &AuditContext::system())
            .await
            .unwrap(),
        RefreshCheck::Live(_)
    ));
}

#[tokio::test]
async fn deleting_a_local_account_removes_its_password_and_disables_it() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    assert_eq!(
        set_password(&t, &link, PASSWORD, PASSWORD).await.status,
        StatusCode::OK
    );
    let (_, refresh) = t
        .store
        .create_session(ada.id, CLI, t.now(), &AuditContext::system())
        .await
        .unwrap();
    local::delete(&t.state, &ada.id, &AuditContext::system())
        .await
        .unwrap();
    assert!(t.dex.password("ada@example.com").is_none());
    assert!(t.store.user(&ada.id).await.unwrap().disabled_at.is_some());
    assert!(matches!(
        t.store
            .begin_refresh(&refresh, CLI, t.now(), &AuditContext::system())
            .await
            .unwrap(),
        RefreshCheck::Ended
    ));
}

#[tokio::test]
async fn deleting_a_local_account_mid_refresh_ends_the_refresh() {
    let t = setup().await;
    let (ada, link) = invited(&t, "ada@example.com").await;
    assert_eq!(
        set_password(&t, &link, PASSWORD, PASSWORD).await.status,
        StatusCode::OK
    );
    let signed_in = DexIdentity {
        connector_id: LOCAL_CONNECTOR.to_owned(),
        connector_user_id: ada.local_dex_user_id.clone().unwrap(),
        ..person("local-ada", "ada@example.com", &[])
    };
    let s = t.session(signed_in).await;
    let reply = t
        .refresh_racing(&s.refresh, async {
            local::delete(&t.state, &ada.id, &AuditContext::system())
                .await
                .unwrap();
        })
        .await;
    assert_eq!(reply.oauth_error(), (400, "invalid_grant".to_owned()));
    assert_eq!(t.end_reason(&s.access).await.as_deref(), Some("disabled"));
}

#[tokio::test]
async fn only_local_accounts_are_reset_or_deleted() {
    let t = setup().await;
    let github = t.user_of(&t.session(ada()).await.access).await;
    assert!(matches!(
        local::reset(&t.state, &github, &AuditContext::system()).await,
        Err(local::LocalError::NotLocal)
    ));
    assert!(matches!(
        local::delete(&t.state, &github, &AuditContext::system()).await,
        Err(local::LocalError::NotLocal)
    ));
    assert!(matches!(
        local::reset(&t.state, &Uuid::from_u128(42), &AuditContext::system()).await,
        Err(local::LocalError::Store(
            sekisho_store::StoreError::NotFound
        ))
    ));
}

#[tokio::test]
async fn admin_link_recovers_a_local_admin() {
    let t = setup().await;
    let public = Url::parse(ISSUER).unwrap();

    // Nobody has the address yet: a local account is made.
    let link = local::admin_link(&t.store, &public, "Root@Example.com", t.now())
        .await
        .unwrap();
    assert!(link.url.as_str().starts_with(&format!("{ISSUER}/setup/")));
    let root = t
        .store
        .local_user_by_email("root@example.com")
        .await
        .unwrap()
        .unwrap();
    assert!(!root.admin, "an admin only once the link is used");
    assert!(t.dex.password("root@example.com").is_none(), "no Dex call");
    assert_eq!(
        set_password(&t, &link, PASSWORD, PASSWORD).await.status,
        StatusCode::OK
    );
    assert!(t.store.user(&root.id).await.unwrap().admin);
    assert!(t.dex.password("root@example.com").is_some());

    // A disabled local account is enabled again, and made an admin.
    let (ada, _) = invited(&t, "ada@example.com").await;
    t.store
        .set_disabled(&ada.id, true, t.now(), &AuditContext::system())
        .await
        .unwrap();
    let link = local::admin_link(&t.store, &public, "ada@example.com", t.now())
        .await
        .unwrap();
    assert!(t.store.user(&ada.id).await.unwrap().disabled_at.is_none());
    assert_eq!(
        set_password(&t, &link, PASSWORD, PASSWORD).await.status,
        StatusCode::OK
    );
    assert!(t.store.user(&ada.id).await.unwrap().admin);

    // Someone signed in through GitHub with the address gets a separate
    // local account: accounts are never linked by email.
    let github = t
        .user_of(
            &t.session(person("github-eve", "eve@example.com", &[]))
                .await
                .access,
        )
        .await;
    local::admin_link(&t.store, &public, "eve@example.com", t.now())
        .await
        .unwrap();
    let eve = t
        .store
        .local_user_by_email("eve@example.com")
        .await
        .unwrap()
        .unwrap();
    assert_ne!(eve.id, github);
    assert!(!t.store.user(&github).await.unwrap().admin);
}

/// How each submission of a setup link went, oldest first: the outcomes of
/// its records, which share a request ID.
async fn passwords_set(t: &T) -> Vec<Vec<String>> {
    let mut submissions: Vec<(String, Vec<String>)> = Vec::new();
    for row in t.events("local_account.password_set").await {
        let id = row.request_id.expect("a request ID");
        assert_eq!(id.len(), 32, "{id}");
        match submissions.iter_mut().find(|(other, _)| *other == id) {
            Some((_, outcomes)) => outcomes.push(row.outcome),
            None => submissions.push((id, vec![row.outcome])),
        }
    }
    submissions.into_iter().map(|(_, set)| set).collect()
}

/// The one successful record of `event`, which is about `user`.
async fn recorded(t: &T, event: &str, user: Uuid) -> sekisho_testkit::audit::AuditRow {
    let mut rows = t.events(event).await;
    if event == "local_account.password_set" {
        rows.retain(|row| row.outcome != "unknown");
    }
    assert_eq!(rows.len(), 1, "{event}: {rows:#?}");
    let row = rows.remove(0);
    assert_eq!(row.target_kind.as_deref(), Some("person"));
    assert_eq!(row.target_id, Some(user.to_string()));
    assert_eq!(row.outcome, "success");
    row
}

/// Nothing recorded has a setup link, whole or its token.
async fn no_link_is_recorded(t: &T, link: &SetupLink) {
    let token = path(link)["/setup/".len()..].to_owned();
    assert!(token.len() > 20);
    for row in t.audit_rows().await {
        assert!(!row.text.contains(&token), "{} has the link", row.event);
    }
}

#[tokio::test]
async fn the_first_admin_is_recorded() {
    let t = setup().await;
    first_admin(&t, BOOTSTRAP, "root@example.com", PASSWORD, PASSWORD).await;
    let root = t
        .store
        .local_user_by_email("root@example.com")
        .await
        .unwrap()
        .unwrap();
    // The bootstrap token proves nobody's name: whoever had it did this.
    let made = recorded(&t, "local_account.created", root.id).await;
    assert_eq!(made.actor_kind, "anonymous");
    assert_eq!(made.target_name.as_deref(), Some("root@example.com"));
    let marked = recorded(&t, "user.admin_granted", root.id).await;
    assert_eq!(marked.actor_kind, "anonymous");
    assert_eq!(marked.detail(), serde_json::json!({"via": "setup"}));
    assert_eq!(marked.before.unwrap()["admin"], false);
    assert_eq!(marked.after.unwrap()["admin"], true);
    for row in t.audit_rows().await {
        for secret in [PASSWORD, BOOTSTRAP] {
            assert!(!row.text.contains(secret), "{}", row.event);
        }
    }

    // A second try makes nothing and records nothing.
    let n = t.audit_rows().await.len();
    first_admin(&t, BOOTSTRAP, "second@example.com", PASSWORD, PASSWORD).await;
    assert_eq!(t.audit_rows().await.len(), n);
}

#[tokio::test]
async fn a_setup_link_that_makes_an_admin_is_recorded() {
    let t = setup().await;
    let public = Url::parse(ISSUER).unwrap();
    let link = local::admin_link(&t.store, &public, "root@example.com", t.now())
        .await
        .unwrap();
    let root = t
        .store
        .local_user_by_email("root@example.com")
        .await
        .unwrap()
        .unwrap();
    assert!(t.events("user.admin_granted").await.is_empty());
    set_password(&t, &link, PASSWORD, PASSWORD).await;
    let set = recorded(&t, "local_account.password_set", root.id).await;
    let marked = recorded(&t, "user.admin_granted", root.id).await;
    assert_eq!(marked.detail(), serde_json::json!({"via": "setup_link"}));
    // Holding the link proves nothing more.
    for row in [&set, &marked] {
        assert_eq!((row.actor_kind.as_str(), row.actor_id), ("anonymous", None));
    }
    assert_eq!(set.request_id, marked.request_id, "one submission");
    no_link_is_recorded(&t, &link).await;

    // An invitation's link sets a password and makes nobody an admin.
    let (ada, link) = invited(&t, "ada@example.com").await;
    set_password(&t, &link, PASSWORD, PASSWORD).await;
    let set = t.events("local_account.password_set").await;
    assert_eq!(set.len(), 4);
    for row in &set[2..] {
        assert_eq!(row.target_id, Some(ada.id.to_string()));
    }
    assert_eq!(t.events("user.admin_granted").await.len(), 1);
    no_link_is_recorded(&t, &link).await;
}

#[tokio::test]
async fn admin_link_is_recorded() {
    let t = setup().await;
    let public = Url::parse(ISSUER).unwrap();
    let link = local::admin_link(&t.store, &public, "root@example.com", t.now())
        .await
        .unwrap();
    let root = t
        .store
        .local_user_by_email("root@example.com")
        .await
        .unwrap()
        .unwrap();
    for event in ["local_account.created", "local_account.admin_link_created"] {
        let row = recorded(&t, event, root.id).await;
        assert_eq!(row.actor_kind, "system");
        assert_eq!(row.target_name.as_deref(), Some("root@example.com"));
    }
    no_link_is_recorded(&t, &link).await;

    // For an account that is there, and disabled: enabled again.
    t.store
        .set_disabled(&root.id, true, t.now(), &AuditContext::system())
        .await
        .unwrap();
    let link = local::admin_link(&t.store, &public, "root@example.com", t.now())
        .await
        .unwrap();
    assert_eq!(t.events("local_account.created").await.len(), 1);
    recorded(&t, "user.enabled", root.id).await;
    assert_eq!(t.events("local_account.admin_link_created").await.len(), 2);
    no_link_is_recorded(&t, &link).await;
}

#[tokio::test]
async fn setup_pages_carry_their_security_headers() {
    let t = setup().await;
    let (_, link) = invited(&t, "ada@example.com").await;
    for (what, reply) in [
        ("setup form", t.get("/setup").await),
        ("link form", t.get(&path(&link)).await),
        (
            "form again",
            set_password(&t, &link, "short", "short").await,
        ),
        ("unknown link", t.get("/setup/unknown").await),
    ] {
        assert_page(&reply, what);
        assert!(reply.header(header::LOCATION).is_none(), "{what}");
    }
}
