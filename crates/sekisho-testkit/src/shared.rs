//! One PostgreSQL server for a whole test run, with a database of its own for
//! each test.
//!
//! Starting a server and migrating it takes seconds; copying a migrated
//! database takes well under a tenth of one. So the first test makes a
//! template database, and each test gets a copy, which is dropped when the
//! test ends.
//!
//! What a server's databases share, tests share: roles, `max_connections`,
//! and the views `pg_stat_activity` and `pg_locks`. A query of those views
//! needs `current_database()`, by name or by OID: a table's OID is no help,
//! since every copy of the template has the same ones. A test that needs a
//! server to itself calls [`crate::store_on_own_server`].

use std::time::Duration;

use sekisho_store::{Store, StoreOptions};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, Connection, PgConnection};
use tokio::sync::OnceCell;
use url::Url;
use uuid::Uuid;

/// The URL of a PostgreSQL superuser's database on the server to share, such
/// as `postgres://postgres:sekisho@127.0.0.1:5432/postgres`. The server is
/// thrown away after the run: `make test` starts one and removes it.
pub const SERVER_VARIABLE: &str = "SEKISHO_TEST_POSTGRES_URL";

/// The advisory lock held while the template is made: test binaries may run
/// at the same time.
const TEMPLATE_LOCK: i64 = 0x5e41_5480;

/// How long a test waits for its database to be dropped; it takes well under
/// a tenth of this.
const DROP_WAIT: Duration = Duration::from_secs(1);

/// The shared server's URL, when the run has one.
pub fn server() -> Option<String> {
    std::env::var(SERVER_VARIABLE)
        .ok()
        .filter(|url| !url.is_empty())
}

/// A test's own database, dropped with this handle.
pub struct TestDatabase {
    server: String,
    name: String,
}

impl TestDatabase {
    /// A migrated database on `server`, copied from the template.
    pub async fn create(server: &str) -> Self {
        let template = template(server).await;
        let name = format!("test_{}", Uuid::new_v4().simple());
        let mut conn = connect(server).await;
        execute(
            &mut conn,
            format!("create database {name} template {template}"),
        )
        .await;
        close(conn).await;
        Self {
            server: server.to_owned(),
            name,
        }
    }

    pub fn url(&self) -> String {
        on(&self.server, &self.name)
    }
}

impl Drop for TestDatabase {
    /// Drops the database, with every connection to it, and waits for that no
    /// longer than [`DROP_WAIT`]. PostgreSQL drops one only once every session
    /// on the server has taken note, also one that is still signing in; if
    /// that one is this test's, it can't go on while its runtime waits here.
    /// PostgreSQL finishes the statement even when the process has ended.
    fn drop(&mut self) {
        let server = self.server.clone();
        let name = self.name.clone();
        let (done, dropped) = std::sync::mpsc::channel();
        // On a thread of its own, since a runtime can't be started in another.
        std::thread::spawn(move || {
            if let Err(e) = drop_database(&server, &name) {
                eprintln!("test database {name} was not dropped: {e}");
            }
            let _ = done.send(());
        });
        let _ = dropped.recv_timeout(DROP_WAIT);
    }
}

fn drop_database(server: &str, name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let sql = format!("drop database if exists {name} with (force)");
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let mut conn = PgConnection::connect(server).await?;
            sqlx::raw_sql(AssertSqlSafe(sql)).execute(&mut conn).await?;
            Ok(conn.close().await?)
        })
}

/// The template's name, after making it if the server has none.
async fn template(server: &str) -> &'static str {
    static NAME: OnceCell<String> = OnceCell::const_new();
    NAME.get_or_init(|| async {
        let mut conn = connect(server).await;
        let name = template_name(&mut conn).await;
        sqlx::query("select pg_advisory_lock($1)")
            .bind(TEMPLATE_LOCK)
            .execute(&mut conn)
            .await
            .expect("lock the template");
        // It is marked as a template once it is whole.
        let whole: bool = sqlx::query_scalar(
            "select exists (select from pg_database where datname = $1 and datistemplate)",
        )
        .bind(&name)
        .fetch_one(&mut conn)
        .await
        .expect("look for the template");
        if !whole {
            execute(
                &mut conn,
                format!("drop database if exists {name} with (force)"),
            )
            .await;
            execute(&mut conn, format!("create database {name}")).await;
            let options = StoreOptions { max_connections: 2 };
            let store = Store::connect(&on(server, &name), options)
                .await
                .expect("connect to the template");
            store.migrate().await.expect("migrate the template");
            store.pool().close().await;
            // A copy fails while anyone is connected to the template.
            execute(
                &mut conn,
                format!("alter database {name} with is_template true allow_connections false"),
            )
            .await;
        }
        // Closing the connection gives the lock back.
        close(conn).await;
        name
    })
    .await
}

/// Named after what it holds, the migrations and the partitions made for this
/// month, so a server that outlives either gets another template.
async fn template_name(conn: &mut PgConnection) -> String {
    let month: String = sqlx::query_scalar("select to_char(now() at time zone 'utc', 'YYYYMM')")
        .fetch_one(conn)
        .await
        .expect("read the month");
    let mut hash = Sha256::new();
    for migration in sekisho_store::MIGRATIONS.iter() {
        hash.update(migration.version.to_be_bytes());
        hash.update(&migration.checksum);
    }
    let digest = hash.finalize();
    let short: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("template_{short}_{month}")
}

/// `server`'s URL with another database.
fn on(server: &str, database: &str) -> String {
    let mut url = Url::parse(server).expect("a PostgreSQL URL");
    url.set_path(database);
    url.into()
}

async fn connect(server: &str) -> PgConnection {
    PgConnection::connect(server)
        .await
        .unwrap_or_else(|e| panic!("connect to {SERVER_VARIABLE}'s server: {e}"))
}

async fn close(conn: PgConnection) {
    conn.close().await.expect("close the connection");
}

/// Runs `sql`, whose only variable part is a name made in this file.
async fn execute(conn: &mut PgConnection, sql: String) {
    let what = sql.clone();
    sqlx::raw_sql(AssertSqlSafe(sql))
        .execute(conn)
        .await
        .unwrap_or_else(|e| panic!("{what}: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn databases(server: &str) -> Vec<String> {
        let mut conn = connect(server).await;
        let names = sqlx::query_scalar(
            "select datname::text from pg_database where datname like 'test\\_%' order by 1",
        )
        .fetch_all(&mut conn)
        .await
        .unwrap();
        close(conn).await;
        names
    }

    /// Waits until only `names` are left.
    async fn left(server: &str, names: &[&str]) {
        for _ in 0..100 {
            if databases(server).await == names {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("left: {:?}, not {names:?}", databases(server).await);
    }

    /// On a server of its own, so that it can count the databases.
    #[tokio::test]
    async fn each_test_gets_a_database_that_goes_away() {
        let (own, _) = crate::store_on_own_server().await;
        let server = own.database_url();
        let (one, two) = tokio::join!(TestDatabase::create(server), TestDatabase::create(server));
        assert_eq!(databases(server).await.len(), 2);

        let options = StoreOptions::default;
        let first = Store::connect(&one.url(), options()).await.unwrap();
        let second = Store::connect(&two.url(), options()).await.unwrap();
        for store in [&first, &second] {
            // Whole: nothing is left for the migrations to do.
            let tables: i64 =
                sqlx::query_scalar("select count(*) from pg_tables where schemaname = 'public'")
                    .fetch_one(store.pool())
                    .await
                    .unwrap();
            store.migrate().await.unwrap();
            assert!(tables > 10, "{tables}");
        }
        sqlx::query("create table only_here ()")
            .execute(first.pool())
            .await
            .unwrap();
        let elsewhere: bool =
            sqlx::query_scalar("select to_regclass('public.only_here') is not null")
                .fetch_one(second.pool())
                .await
                .unwrap();
        assert!(!elsewhere);

        // Dropped although `first` is still connected.
        let name = two.name.clone();
        drop(one);
        left(server, &[&name]).await;
        drop(two);
        left(server, &[]).await;

        // A connection that is still signing in holds up the drop, which must
        // not hold up the test: it may be the test's own.
        let three = TestDatabase::create(server).await;
        let url = Url::parse(server).unwrap();
        let address = (url.host_str().unwrap(), url.port().unwrap());
        let silent = tokio::net::TcpStream::connect(address).await.unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let since = std::time::Instant::now();
        drop(three);
        assert!(since.elapsed() < Duration::from_secs(5));
        drop(silent);
        left(server, &[]).await;
    }

    #[test]
    fn a_database_replaces_the_servers_own() {
        assert_eq!(
            on("postgres://postgres:x@127.0.0.1:5432/postgres", "test_1"),
            "postgres://postgres:x@127.0.0.1:5432/test_1"
        );
    }
}
