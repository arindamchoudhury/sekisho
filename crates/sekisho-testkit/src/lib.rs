//! Test support for Sekisho's crates.
//!
//! [`store`] gives a migrated `Store` on a throwaway PostgreSQL 18 container,
//! and [`store_with_timescaledb`] one on the TimescaleDB image.
//! They need Docker. [`people`] signs people in to it, and [`FakeDex`] stands
//! in for Dex. [`git_http`], [`registry`] and [`agents`] stand in for the Git
//! hosts, container registries and A2A agents catalogs reach. [`mcp_server`],
//! [`upstream_oauth`] and [`stand_in_hooks`] stand in for MCP servers, their
//! authorization server and Sekisho's gateway hooks, and [`webhooks`] for the
//! receivers alerts go to. [`proxy`] stands between a store and its PostgreSQL.

pub mod a2a_agent;
pub mod agents;
pub mod audit;
pub mod caller;
pub mod eventstream;
pub mod fake_dex;
pub mod git_http;
pub mod github;
pub mod keys;
pub mod leftovers;
pub mod mcp_server;
pub mod otlp;
pub mod packages;
pub mod people;
pub mod proxy;
pub mod registry;
pub mod route_fields;
pub mod shared;
pub mod stand_in_hooks;
pub mod tls_hello;
pub mod upstream_oauth;
pub mod webhooks;

pub use fake_dex::FakeDex;
use shared::TestDatabase;

use std::ops::Deref;
use std::time::Duration;

use sekisho_core::secret_box::SecretBox;
use sekisho_store::{Store, StoreOptions};
use testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, GenericImage, ImageExt};

/// base64 of 32 bytes of 7.
pub const TEST_ENCRYPTION_KEY: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

/// A `Store` that owns its database, or the container it runs in, which is
/// removed when the test ends. Derefs to `Store`, so `store.clone()` gives a plain `Store`.
pub struct TestStore {
    store: Store,
    _database: Database,
    url: String,
}

/// What goes away with a [`TestStore`].
enum Database {
    Server {
        _postgres: Box<ContainerAsync<GenericImage>>,
    },
    OnSharedServer {
        _database: TestDatabase,
    },
}

impl TestStore {
    /// For a test that must reach behind the store.
    pub fn database_url(&self) -> &str {
        &self.url
    }
}

impl Deref for TestStore {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

/// How many fresh containers [`retry_unreachable`] starts before it gives up.
pub const CONTAINER_TRIES: usize = 3;

/// How long a new container's published port has to answer. A healthy one
/// answers within a second of its server being ready.
pub const REACHABLE_WITHIN: Duration = Duration::from_secs(10);

/// Calls `attempt` until it succeeds, at most `tries` times, and panics with
/// every reason if none does. Each attempt starts its own containers and
/// checks that they answer on their published ports; returning `Err` drops
/// them, which removes them.
///
/// A container can be up while its published port isn't: Docker Desktop on
/// WSL 2 now and then publishes a port that refuses every connection (about
/// one container in 200), and Docker can report no port at all. A fresh
/// container gets a fresh port.
pub async fn retry_unreachable<T, F, Fut>(what: &str, tries: usize, mut attempt: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let mut reasons = Vec::new();
    for n in 1..=tries {
        match attempt().await {
            Ok(value) => return value,
            Err(reason) => {
                eprintln!("{what}, try {n} of {tries}: {reason}; starting another");
                reasons.push(reason);
            }
        }
    }
    panic!(
        "{what} unreachable in {tries} tries: {}",
        reasons.join("; ")
    );
}

/// The TimescaleDB image [`store_with_timescaledb`] starts: the Apache-2.0
/// build (`-oss`) on PostgreSQL 18, pinned by digest. Chosen on 2026-12-21 as
/// the newest 2.32 patch release published at least 14 days earlier (2.32.2,
/// pushed 2026-12-01; 2.32.3 is from 2026-12-10).
pub const TIMESCALEDB_IMAGE: &str = "timescale/timescaledb:2.32.2-pg18-oss@sha256:4e2d8b924908e1c8f7a35278c1d80a95b2368c7d98202bffcf4d50f15b4806b5";

/// A migrated store in a database of its own, with a test `SecretBox` keyed
/// by [`TEST_ENCRYPTION_KEY`]. The database is on the run's shared server
/// ([`shared`]) when there is one, and else on a server started for it
/// ([`store_on_own_server`]).
pub async fn store() -> (TestStore, SecretBox) {
    let Some(server) = shared::server() else {
        return store_on_own_server().await;
    };
    let database = TestDatabase::create(&server).await;
    let url = database.url();
    let store = Store::connect(&url, StoreOptions::default())
        .await
        .expect("connect to the test's database");
    (
        TestStore {
            store,
            _database: Database::OnSharedServer {
                _database: database,
            },
            url,
        },
        SecretBox::from_base64_key(TEST_ENCRYPTION_KEY).unwrap(),
    )
}

/// Like [`store`], on a `postgres:18` started for this test alone, for one
/// that makes roles or databases of its own. A container whose port doesn't
/// answer is replaced ([`retry_unreachable`]). The server has no extensions.
pub async fn store_on_own_server() -> (TestStore, SecretBox) {
    start_store(
        "postgres:18",
        "postgres",
        "18",
        &["postgres", "-c", "fsync=off"],
        false,
    )
    .await
}

/// Like [`store_on_own_server`], on [`TIMESCALEDB_IMAGE`], with the extension preloaded,
/// its telemetry off, and `CREATE EXTENSION timescaledb` run as the
/// container's superuser before the migrations: the step an operator does
/// once (D356). Only the trace tests need it.
pub async fn store_with_timescaledb() -> (TestStore, SecretBox) {
    let (name, tag) = TIMESCALEDB_IMAGE
        .split_once(':')
        .expect("an image with a tag");
    start_store(
        TIMESCALEDB_IMAGE,
        name,
        tag,
        &[
            "postgres",
            "-c",
            "shared_preload_libraries=timescaledb",
            "-c",
            "timescaledb.telemetry_level=off",
            "-c",
            "fsync=off",
        ],
        true,
    )
    .await
}

async fn start_store(
    what: &str,
    image: &str,
    tag: &str,
    command: &[&str],
    with_timescaledb: bool,
) -> (TestStore, SecretBox) {
    leftovers::remove_leftovers_once().await;
    let (store, postgres, url) = retry_unreachable(what, CONTAINER_TRIES, || async {
        let (label, started) = leftovers::started_label();
        // The entrypoint's temporary initdb server logs its ready line to
        // stdout; only the real server logs it to stderr.
        let postgres = GenericImage::new(image, tag)
            .with_exposed_port(5432.tcp())
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_label(label, started)
            .with_env_var("POSTGRES_PASSWORD", "sekisho")
            .with_cmd(command.iter().copied())
            .with_startup_timeout(Duration::from_secs(120))
            .start()
            .await
            .unwrap_or_else(|e| panic!("start {what} (is Docker running?): {e}"));
        let port = postgres
            .get_host_port_ipv4(5432)
            .await
            .map_err(|e| format!("no published port: {e}"))?;
        // 127.0.0.1, not localhost: on Windows, localhost tries ::1 first.
        let url = format!("postgres://postgres:sekisho@127.0.0.1:{port}/postgres");
        match tokio::time::timeout(
            REACHABLE_WITHIN,
            Store::connect(&url, StoreOptions::default()),
        )
        .await
        {
            Ok(Ok(store)) => Ok((store, postgres, url)),
            Ok(Err(e)) => Err(format!("127.0.0.1:{port}: {e}")),
            Err(_) => Err(format!(
                "127.0.0.1:{port} didn't answer within {REACHABLE_WITHIN:?}"
            )),
        }
    })
    .await;
    if with_timescaledb {
        sqlx::query("create extension if not exists timescaledb")
            .execute(store.pool())
            .await
            .expect("create extension timescaledb");
    }
    store.migrate().await.expect("migrate");
    let secret_box = SecretBox::from_base64_key(TEST_ENCRYPTION_KEY).unwrap();
    (
        TestStore {
            store,
            _database: Database::Server {
                _postgres: Box::new(postgres),
            },
            url,
        },
        secret_box,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[tokio::test]
    async fn a_reachable_first_try_starts_once() {
        let calls = AtomicUsize::new(0);
        let got = retry_unreachable("thing", 3, || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<_, String>(7)
        })
        .await;
        assert_eq!(got, 7);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_unreachable_try_is_started_again() {
        let calls = AtomicUsize::new(0);
        let got = retry_unreachable("thing", 3, || async {
            match calls.fetch_add(1, Ordering::SeqCst) {
                0 | 1 => Err("port refused".to_owned()),
                n => Ok(n),
            }
        })
        .await;
        assert_eq!(got, 2, "the third try's value");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    #[should_panic(expected = "thing unreachable in 3 tries: one; two; three")]
    async fn it_gives_up_after_its_tries_with_every_reason() {
        let calls = AtomicUsize::new(0);
        retry_unreachable("thing", 3, || async {
            Err::<(), _>(["one", "two", "three"][calls.fetch_add(1, Ordering::SeqCst)].to_owned())
        })
        .await;
    }
}
