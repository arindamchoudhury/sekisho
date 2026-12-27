//! `sekisho audit export` against Sekisho's real server on a loopback port:
//! the file is what the server sent, or there is none.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{Harness, server};
use sekisho_cli::commands::{AuditExportArgs, Context, audit_export, audit_export_within};
use sekisho_cli::config::{Dirs, ServerUrl, Vars};
use sekisho_cli::credentials::{MemoryStore, Store, Tokens};
use sekisho_cli::output::{CliError, Exit};
use sekisho_core::audit::{AuditContext, Outcome};
use sekisho_testkit::audit::AuditRow;
use sekisho_testkit::people::{person, session_token};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// How many records are there to export, about 200 KB of them.
const RECORDS: usize = 500;

/// An admin's machine: the CLI's folders, and its store, which holds
/// `access` for the server at `url`.
struct Machine {
    store: MemoryStore,
    config: tempfile::TempDir,
    folder: tempfile::TempDir,
    vars: Vars,
}

impl Machine {
    fn new(url: &str, access: Option<&str>) -> Self {
        let store = MemoryStore::default();
        if let Some(access) = access {
            let tokens = Tokens {
                access: access.into(),
                access_expires_at: OffsetDateTime::now_utc() + time::Duration::hours(1),
                refresh: "never-used".into(),
            };
            store
                .save(ServerUrl::parse(url).unwrap().key(), &tokens)
                .unwrap();
        }
        let config = tempfile::tempdir().unwrap();
        let vars = Vars::from_pairs(&[
            ("SEKISHO_URL", url),
            ("SEKISHO_CONFIG_DIR", config.path().to_str().unwrap()),
        ]);
        Self {
            store,
            config,
            folder: tempfile::tempdir().unwrap(),
            vars,
        }
    }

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

    /// The names in the folder it runs in.
    fn files(&self) -> Vec<String> {
        let entries = std::fs::read_dir(self.folder.path()).unwrap();
        let mut names: Vec<_> = entries
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    fn read(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.folder.path().join(name)).unwrap()
    }
}

/// The server with records to export, and an admin's session token.
async fn world() -> (Harness, String) {
    let h = server().await;
    let admin = person(&h.store, "root@example.com", &["eng"]).await;
    h.store
        .set_admin(
            &admin,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let (access, _) = session_token(&h.store, &h.sb, &h.base, admin).await;
    let events: Vec<_> = (0..RECORDS)
        .map(|_| {
            AuditContext::system().event("key.created", Outcome::Success, OffsetDateTime::now_utc())
        })
        .collect();
    let mut conn = h.store.pool().acquire().await.unwrap();
    sekisho_store::audit::record_many(&mut conn, &events)
        .await
        .unwrap();
    (h, access)
}

fn rfc(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap()
}

/// An export of the last hour's events to `audit.out`.
async fn events(h: &Harness, format: &str) -> AuditExportArgs {
    let now = h.store.database_time().await.unwrap();
    AuditExportArgs {
        records: "events".to_owned(),
        from: rfc(now - time::Duration::hours(1)),
        to: rfc(now),
        format: format.to_owned(),
        out: "audit.out".into(),
    }
}

/// The one record of an export, which is written when its task ends.
async fn exported(h: &Harness) -> AuditRow {
    let start = Instant::now();
    loop {
        let mut rows = sekisho_testkit::audit::rows(h.store.pool()).await;
        rows.retain(|row| row.event == "audit.exported");
        if let Some(row) = rows.pop() {
            assert!(rows.is_empty(), "one export, one record");
            return row;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no record");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn sha256(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the command printed, by the first word of each line.
fn printed<'a>(text: &'a str, name: &str) -> &'a str {
    let line = text
        .lines()
        .find(|l| l.split_whitespace().next() == Some(name));
    let line = line.unwrap_or_else(|| panic!("no {name} in {text}"));
    line[name.len()..].trim()
}

/// What stands between the CLI and the server does with an answer.
#[derive(Clone, Copy)]
enum Answer {
    /// Passes it on a little at a time.
    Slowly,
    /// Closes the connection after so many bytes.
    CutAfter(usize),
    /// Says nothing more after so many bytes, and keeps the connection.
    SilentAfter(usize),
}

/// A listener that passes requests on to `base`; its own URL.
async fn between(base: &str, answer: Answer) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = base.strip_prefix("http://").unwrap().to_owned();
    tokio::spawn(async move {
        loop {
            let (client, _) = listener.accept().await.unwrap();
            let server = TcpStream::connect(&server).await.unwrap();
            tokio::spawn(pass(client, server, answer));
        }
    });
    url
}

async fn pass(client: TcpStream, server: TcpStream, answer: Answer) {
    let (mut from_client, mut to_client) = client.into_split();
    let (mut from_server, mut to_server) = server.into_split();
    tokio::spawn(async move { tokio::io::copy(&mut from_client, &mut to_server).await });
    let mut sent = 0;
    let mut buffer = [0; 8 * 1024];
    loop {
        let n = from_server.read(&mut buffer).await.unwrap_or(0);
        if n == 0 {
            return;
        }
        let n = match answer {
            Answer::Slowly => n,
            Answer::CutAfter(max) | Answer::SilentAfter(max) => n.min(max - sent),
        };
        if to_client.write_all(&buffer[..n]).await.is_err() {
            return;
        }
        sent += n;
        match answer {
            Answer::Slowly => tokio::time::sleep(Duration::from_millis(100)).await,
            Answer::CutAfter(max) if sent == max => return,
            Answer::SilentAfter(max) if sent == max => std::future::pending().await,
            _ => {}
        }
    }
}

#[tokio::test]
async fn an_export_is_the_file_the_server_sent() {
    for format in ["ndjson", "csv"] {
        let (h, access) = world().await;
        let machine = Machine::new(&h.base, Some(&access));
        let mut args = events(&h, format).await;
        // An offset's `+` reaches the server as one.
        let from = OffsetDateTime::parse(&args.from, &Rfc3339).unwrap();
        args.from = rfc(from.to_offset(time::UtcOffset::from_hms(5, 30, 0).unwrap()));
        assert!(args.from.contains('+'));
        std::fs::write(machine.folder.path().join("audit.out"), "older").unwrap();

        let text = audit_export(&machine.context(), &args).await.unwrap();
        assert_eq!(machine.files(), ["audit.out"], "only the file asked for");
        let file = machine.read("audit.out");
        let record = exported(&h).await.detail();
        assert_eq!(record["complete"], true, "{record}");
        assert_eq!(record["format"], format);
        assert_eq!(record["sha256"], sha256(&file).as_str());
        assert_eq!(record["bytes"], file.len());
        let lines = String::from_utf8(file).unwrap().lines().count();
        let header = usize::from(format == "csv");
        assert_eq!(record["rows"], lines - header);
        assert!(lines > RECORDS);

        assert_eq!(printed(&text, "file"), "audit.out", "{text}");
        assert_eq!(printed(&text, "bytes"), record["bytes"].to_string());
        assert_eq!(printed(&text, "sha256"), record["sha256"].as_str().unwrap());
        assert!(!text.contains(&access));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn only_its_owner_reads_the_file() {
    use std::os::unix::fs::PermissionsExt;
    let (h, access) = world().await;
    let machine = Machine::new(&h.base, Some(&access));
    let args = events(&h, "ndjson").await;
    audit_export(&machine.context(), &args).await.unwrap();
    let file = std::fs::metadata(machine.folder.path().join("audit.out")).unwrap();
    assert_eq!(file.permissions().mode() & 0o777, 0o600);
}

/// The limit is on a silence, not on the whole download.
#[tokio::test]
async fn a_slow_download_is_whole() {
    let idle = Duration::from_secs(1);
    let (h, access) = world().await;
    let url = between(&h.base, Answer::Slowly).await;
    let machine = Machine::new(&url, Some(&access));
    let args = events(&h, "ndjson").await;
    let start = Instant::now();
    audit_export_within(&machine.context(), &args, idle)
        .await
        .unwrap();
    assert!(start.elapsed() > idle, "it took {:?}", start.elapsed());
    let record = exported(&h).await.detail();
    assert_eq!(
        record["sha256"],
        sha256(&machine.read("audit.out")).as_str()
    );
}

#[tokio::test]
async fn a_cut_download_leaves_no_file() {
    let (h, access) = world().await;
    for answer in [
        // Before the first record, and among them.
        Answer::CutAfter(60),
        Answer::CutAfter(100_000),
        Answer::SilentAfter(100_000),
    ] {
        let url = between(&h.base, answer).await;
        let machine = Machine::new(&url, Some(&access));
        let args = events(&h, "ndjson").await;
        let idle = Duration::from_secs(1);
        let cut = async || -> CliError {
            audit_export_within(&machine.context(), &args, idle)
                .await
                .unwrap_err()
        };
        let error = cut().await;
        assert_eq!(error.exit, Exit::Error, "{error}");
        assert_eq!(machine.files(), [""; 0], "{error}");
        // One that was there stays as it was.
        std::fs::write(machine.folder.path().join("audit.out"), "older").unwrap();
        cut().await;
        assert_eq!(machine.files(), ["audit.out"]);
        assert_eq!(machine.read("audit.out"), b"older");
    }
}

#[tokio::test]
async fn a_refused_export_says_why_and_leaves_no_file() {
    let (h, access) = world().await;
    let machine = Machine::new(&h.base, Some(&access));
    let mut args = events(&h, "ndjson").await;
    args.to = rfc(OffsetDateTime::now_utc() + time::Duration::hours(1));
    let error = audit_export(&machine.context(), &args).await.unwrap_err();
    assert_eq!(error.exit, Exit::Error);
    assert!(
        error.message.contains("422") && error.message.contains("to: "),
        "{error}"
    );
    assert_eq!(machine.files(), [""; 0]);

    // Nor does a folder that isn't there leave an export behind.
    let mut args = events(&h, "ndjson").await;
    args.out = Path::new("missing").join("audit.out");
    let error = audit_export(&machine.context(), &args).await.unwrap_err();
    assert_eq!(error.exit, Exit::Error);
    assert!(error.message.contains("missing"), "{error}");
    let rows = sekisho_testkit::audit::rows(h.store.pool()).await;
    assert!(rows.iter().all(|row| row.event != "audit.exported"));
}

#[tokio::test]
async fn signed_out_exits_4() {
    let (h, _) = world().await;
    let args = events(&h, "ndjson").await;
    // No session here, and one the server doesn't take.
    for access in [None, Some("not-a-session")] {
        let machine = Machine::new(&h.base, access);
        let error = audit_export(&machine.context(), &args).await.unwrap_err();
        assert_eq!(error.exit, Exit::NotSignedIn, "{error}");
        assert_eq!(error.exit.code(), 4);
        assert_eq!(machine.files(), [""; 0]);
    }
}

/// Calls are exported by the same command.
#[tokio::test]
async fn calls_without_a_record_are_an_empty_file() {
    let (h, access) = world().await;
    let machine = Machine::new(&h.base, Some(&access));
    let mut args = events(&h, "csv").await;
    args.records = "calls".to_owned();
    audit_export(&machine.context(), &args).await.unwrap();
    let file = String::from_utf8(machine.read("audit.out")).unwrap();
    assert!(file.contains("gen_ai.usage.input_tokens"), "{file}");
    assert_eq!(file.lines().count(), 1);
    let record: Value = exported(&h).await.detail();
    assert_eq!(record["route"], "/api/v1/audit/calls");
    assert_eq!(record["rows"], 0);
}
