//! Plan 6's audit records, against the stack in `e2e/docker-compose.yml`.
//! Most of these read the database, which shows everything a row holds;
//! `the_audit_is_read_and_exported`, the audit key's and the auditor's read as
//! people and programs do, through the API and the CLI.

use std::collections::HashSet;
use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::time::{Instant, sleep};

fn secret_of(token: &str) -> &str {
    token.splitn(3, '_').nth(2).expect("a sek_ token")
}

/// A refusal reaches the database once its minute of collapsing is over,
/// with what was refused and why, and nothing the caller presented.
#[tokio::test]
#[ignore]
async fn refusals_are_recorded() {
    let (env, key, token) = fresh_env("audit").await;
    let (other, _, other_token) = fresh_env("audit-other").await;
    let (status, body) = admin("POST", &format!("/api/v1/keys/{key}/revoke"), None).await;
    assert!(status.is_success(), "{status} {body}");
    let started = Instant::now();
    loop {
        if chat(&env, &token, 1).await.0 == StatusCode::FORBIDDEN {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(5), "not revoked");
        sleep(Duration::from_millis(100)).await;
    }
    for _ in 0..20 {
        assert_eq!(chat(&env, &token, 1).await.0, StatusCode::FORBIDDEN);
    }
    // Another environment's key.
    assert_eq!(chat(&env, &other_token, 1).await.0, StatusCode::FORBIDDEN);

    let started = Instant::now();
    let (revoked, wrong) = loop {
        let revoked: Vec<Value> = audit_rows("credential_id", &key)
            .into_iter()
            .filter(|r| r["reason"] == "revoked")
            .collect();
        let wrong: Vec<Value> = audit_rows("environment_name", &env)
            .into_iter()
            .filter(|r| r["reason"] == "wrong_environment")
            .collect();
        let total: i64 = revoked.iter().filter_map(|r| r["count"].as_i64()).sum();
        if total >= 21 && !wrong.is_empty() {
            break (revoked, wrong);
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "no rows: {revoked:?} {wrong:?}"
        );
        sleep(Duration::from_secs(5)).await;
    };
    println!("{revoked:#?}\n{wrong:#?}");
    for row in &revoked {
        assert_eq!(row["event"], "auth.refused");
        assert_eq!(row["outcome"], "failure");
        assert_eq!(row["actor_kind"], "person");
        assert_eq!(row["credential_kind"], "key");
        assert_eq!(row["route"], "model");
        assert_eq!(row["environment_name"], json!(env));
    }
    // A request let in just before the revocation reached the hooks is
    // refused by the stream check, which is told no address.
    assert!(
        revoked.iter().any(|r| r["client_address"].is_string()),
        "{revoked:?}"
    );
    assert_eq!(wrong[0]["event"], "access.refused");
    assert_ne!(wrong[0]["environment_name"], json!(other));
    for row in revoked.iter().chain(&wrong) {
        for secret in [secret_of(&token), secret_of(&other_token)] {
            assert!(!row.to_string().contains(secret), "{row}");
        }
    }
}

/// What an admin does to a person's key is about the person: they are the
/// target, the admin the actor, and the row has the key before and after.
#[tokio::test]
#[ignore]
async fn an_admin_revoking_a_persons_key_is_recorded() {
    seed().await;
    let env = unique("audit-key");
    put_env(&env).await;
    let address = format!("{}@example.com", unique("audited"));
    let (person, password) = invite(&admin_token().await, &address, &[GROUP]).await;
    let theirs = sign_in(&address, &password).await;
    let body = json!({"environment": env, "name": "laptop", "expires_at": in_a_month()});
    let (status, made) = by(&theirs.access, "POST", "/api/v1/me/keys", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let (key, token) = (
        made["id"].as_str().unwrap(),
        made["token"].as_str().unwrap(),
    );
    let (_, me) = admin("GET", "/api/v1/me", None).await;
    // Revoking it again changes nothing, so it is one record.
    for _ in 0..2 {
        let (status, body) = admin("POST", &format!("/api/v1/keys/{key}/revoke"), None).await;
        assert!(status.is_success(), "{status} {body}");
    }

    // A change is recorded with the change: there is nothing to wait for.
    let rows = audit_rows("target_id", &person.to_string());
    let of = |event: &str| -> Vec<&Value> { rows.iter().filter(|r| r["event"] == event).collect() };
    let (created, revoked) = (of("key.created"), of("key.revoked"));
    assert_eq!((created.len(), revoked.len()), (1, 1), "{rows:#?}");
    assert_eq!(created[0]["actor_id"], json!(person));
    let row = revoked[0];
    assert_eq!(row["target_kind"], "person");
    assert_eq!(row["target_name"], json!(address));
    assert_eq!(row["actor_kind"], "person");
    assert_eq!(row["actor_id"], me["id"]);
    assert_eq!(row["actor_name"], me["email"]);
    assert_eq!(row["credential_kind"], "session");
    assert_eq!(row["environment_name"], json!(env));
    assert_eq!(row["details"]["key_id"], json!(key));
    assert_eq!(row["details"]["key_name"], "laptop");
    assert_eq!(row["before"]["revoked"], false);
    assert_eq!(row["after"]["revoked"], true);
    for row in &rows {
        for secret in [secret_of(token), password.as_str()] {
            assert!(!row.to_string().contains(secret), "{}", row["event"]);
        }
    }
}

/// A quarantine and its lifting say who did it, to which entry and to which
/// revision of it. `sekisho serve` copied the quarantines from before the
/// audit recorded them when it started, once.
#[tokio::test]
#[ignore]
async fn a_quarantine_is_recorded() {
    let (repo, source, pdf) = (unique("aq"), unique("aq"), unique("pdf"));
    let file = format!("---\nname: {pdf}\ndescription: Reads PDFs.\n---\nReads PDFs.\n");
    let commit = git_commit(&repo, &[(&format!("{pdf}/SKILL.md"), &file)]).await;
    let report = add_source(&source, "skills", &repo).await;
    assert_eq!(report["outcome"], "ok", "{report}");
    let entry = format!("/api/v1/catalog/skills/{source}/{pdf}");
    let (_, body) = admin("GET", &entry, None).await;
    let digest = body["applied"]["digest"].clone();
    assert!(digest.is_string(), "{body}");
    let path = format!("{entry}/quarantine");
    let reason = json!({"reason": "Leaks data."});
    for (method, body) in [("POST", Some(reason)), ("DELETE", None)] {
        let (status, body) = admin(method, &path, body).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let (_, me) = admin("GET", "/api/v1/me", None).await;
    let name = format!("skills/{source}/{pdf}");
    let rows = audit_rows("target_name", &name);
    let events: Vec<&Value> = rows.iter().map(|r| &r["event"]).collect();
    assert_eq!(
        events,
        [
            "catalog.entry_quarantined",
            "catalog.entry_quarantine_lifted"
        ],
        "{rows:#?}"
    );
    for row in &rows {
        assert_eq!(row["actor_kind"], "person");
        assert_eq!(row["actor_id"], me["id"]);
        assert_eq!(row["actor_name"], me["email"]);
        assert_eq!(row["credential_kind"], "session");
        assert_eq!(row["target_kind"], "skill");
        assert_eq!(
            row["details"],
            json!({"reason": "Leaks data.", "commit": commit, "digest": digest})
        );
    }

    let copied = compose_output(&[
        "exec",
        "-T",
        "postgres",
        "psql",
        "-U",
        "postgres",
        "-tAc",
        "select count(*) from install_settings where name = 'audit_quarantine_backfilled'",
    ]);
    assert_eq!(copied.trim(), "1");
}

/// What an admin's own machine and session are in a record: left out for the
/// person it is about.
const OF_THE_ADMIN: [&str; 9] = [
    "client.address",
    "user_agent.original",
    "sekisho.credential_kind",
    "sekisho.credential_id",
    "user_agent.name",
    "user_agent.version",
    "gen_ai.conversation.id",
    "sekisho.request_id",
    "trace_id",
];

/// The records of one page of the audit, read with `token`, which are added
/// to `read`, and the cursor of the next.
async fn page(token: &str, query: &str, read: &mut String) -> (Vec<Value>, Option<String>) {
    let (status, body) = by(token, "GET", &format!("/api/v1/audit/{query}"), None).await;
    assert_eq!(status, StatusCode::OK, "{query}: {body}");
    read.push_str(&body.to_string());
    let records = body["records"].as_array().unwrap().clone();
    (records, body["next_cursor"].as_str().map(str::to_owned))
}

/// Pulls from `cursor` to the end: what came, and where the next pull starts.
async fn pull(token: &str, mut cursor: String, read: &mut String) -> (Vec<Value>, String) {
    let mut all = Vec::new();
    loop {
        let query = format!("events?order=recorded&limit=1000&cursor={cursor}");
        let (records, next) = page(token, &query, read).await;
        cursor = next.expect("a pull always says where to go on");
        if records.is_empty() {
            return (all, cursor);
        }
        all.extend(records);
    }
}

/// One MCP call of `tool`, on the protocol without sessions, once the gateway
/// has the environment.
async fn mcp_call(env: &str, token: &str, tool: &str) {
    let version = "2026-07-28";
    let message = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {
            "name": tool, "arguments": { "text": "hello" },
            "_meta": {
                "io.modelcontextprotocol/protocolVersion": version,
                "io.modelcontextprotocol/clientInfo": { "name": "e2e", "version": "1" },
                "io.modelcontextprotocol/clientCapabilities": {}
            }
        }
    });
    let started = Instant::now();
    loop {
        let response = http()
            .post(format!("{GATEWAY}/env/{env}/mcp"))
            .bearer_auth(token)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", version)
            .header("mcp-method", "tools/call")
            .header("mcp-name", tool)
            .json(&message)
            .send()
            .await
            .unwrap();
        let answer = mcp_answer(response, 1).await;
        if answer["result"]["content"][0]["text"] == "hello" {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "no answer of {tool}: {answer}"
        );
        sleep(Duration::from_millis(500)).await;
    }
}

/// What people did is read by an admin, by the person it is about as far as
/// it is theirs, and by a program that goes on from where it was; and it is
/// saved as a file that can be checked.
#[tokio::test]
#[ignore]
async fn the_audit_is_read_and_exported() {
    let start = OffsetDateTime::now_utc();
    let rfc = |at: OffsetDateTime| at.format(&Rfc3339).unwrap();
    // Everything that was read, to look for secrets in.
    let mut read = String::new();
    seed().await;
    let source = unique("audit-read");
    let path = unique("audited");
    let server = format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: audited\n  \
         remote:\n    url: http://mock-model:8000/mcp/{path}\n  sign_in: none\n"
    );
    git_commit(&source, &[("servers.yaml", &server)]).await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("audit-read");
    let spec = json!({
        "access_groups": [GROUP], "models": [MODEL], "mcp_servers": [format!("audited@{source}")]
    });
    let (status, body) = admin("PUT", &format!("/api/v1/environments/{env}"), Some(spec)).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Ada makes a key, and one call of each kind with it.
    let address = format!("{}@example.com", unique("ada"));
    let (ada, password) = invite(&admin_token().await, &address, &[GROUP]).await;
    let session = sign_in(&address, &password).await;
    let new_key = async |name: &str| {
        let body = json!({ "environment": env, "name": name, "expires_at": in_a_month() });
        let (status, made) = by(&session.access, "POST", "/api/v1/me/keys", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        let text = |name: &str| made[name].as_str().unwrap().to_owned();
        (text("id"), text("token"))
    };
    let (key, token) = new_key("laptop").await;
    wait_route(&env, &token).await;
    let (status, answer) = chat(&env, &token, 1).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    mcp_call(&env, &token, "audited_echo").await;
    wait_model_calls(&env, 1).await;
    wait_tool_calls(&env, 1).await;

    // An admin revokes it, and the next call is refused.
    let (status, body) = admin("POST", &format!("/api/v1/keys/{key}/revoke"), None).await;
    assert!(status.is_success(), "{status} {body}");
    let started = Instant::now();
    while chat(&env, &token, 1).await.0 != StatusCode::FORBIDDEN {
        assert!(started.elapsed() < Duration::from_secs(5), "not revoked");
        sleep(Duration::from_millis(100)).await;
    }

    // The admin reads all of it.
    let root = admin_token().await;
    let (_, me) = admin("GET", "/api/v1/me", None).await;
    let of_key = format!("events?key={key}");
    let (history, _) = page(&root, &of_key, &mut read).await;
    let names: Vec<_> = history.iter().map(|r| &r["sekisho.event"]).collect();
    assert_eq!(names, ["key.revoked", "key.created"], "{history:#?}");
    assert_eq!(history[0]["sekisho.actor_id"], me["id"]);
    assert_eq!(history[0]["sekisho.credential_kind"], "session");
    let of_ada = format!("calls?actor={ada}");
    let (calls, _) = page(&root, &of_ada, &mut read).await;
    let of_kind = |kind: &str| calls.iter().find(|r| r["sekisho.kind"] == kind);
    let model = of_kind("model").expect("her model call");
    assert_eq!(model["gen_ai.request.model"], MODEL, "{model}");
    let tool = of_kind("mcp").expect("her MCP call");
    assert_eq!(tool["gen_ai.tool.name"], "echo", "{tool}");
    for call in [model, tool] {
        let id = call["sekisho.request_id"].as_str().expect("a request ID");
        let path = format!("/api/v1/audit/calls/{id}");
        for reader in [&root, &session.access] {
            let (status, body) = by(reader, "GET", &path, None).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["calls"], json!([call]), "{body}");
            read.push_str(&body.to_string());
        }
    }

    // Ada reads the same, but not where the admin did it from.
    let (hers, _) = page(&session.access, &of_ada, &mut read).await;
    assert_eq!(hers, calls);
    let (hers, _) = page(&session.access, &of_key, &mut read).await;
    let mut expected = history.clone();
    let revoked = expected[0].as_object_mut().unwrap();
    revoked.retain(|name, _| !OF_THE_ADMIN.contains(&name.as_str()));
    assert_eq!(hers, expected);
    let others = format!("/api/v1/audit/events?actor={}", me["id"].as_str().unwrap());
    let (status, body) = by(&session.access, "GET", &others, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // A program pulls to the end, and later only what is new.
    let from = format!("events?order=recorded&limit=1000&from={}", rfc(start));
    let (mut pulled, cursor) = page(&root, &from, &mut read).await;
    let (more, mut cursor) = pull(&root, cursor.expect("a cursor"), &mut read).await;
    pulled.extend(more);
    let id = |record: &Value| record["sekisho.id"].as_str().unwrap().to_owned();
    let mut seen = HashSet::new();
    assert!(pulled.iter().all(|r| seen.insert(id(r))), "one came twice");
    let (second, second_token) = new_key("desk").await;
    let started = Instant::now();
    let mut found = 0;
    while found == 0 {
        assert!(started.elapsed() < Duration::from_secs(15), "never pulled");
        sleep(Duration::from_secs(1)).await;
        let (records, next) = pull(&root, cursor, &mut read).await;
        cursor = next;
        for record in &records {
            assert!(seen.insert(id(record)), "came twice: {record}");
        }
        let made = records.iter().filter(|r| {
            r["sekisho.event"] == "key.created" && r["sekisho.details"]["key_id"] == json!(second)
        });
        found += made.count();
    }
    assert_eq!(found, 1);

    // The refusal is there once its minute is over.
    let refused = format!("events?event=auth.refused&reason=revoked&credential={key}");
    let started = Instant::now();
    while page(&root, &refused, &mut read).await.0.is_empty() {
        assert!(started.elapsed() < Duration::from_secs(90), "no refusal");
        sleep(Duration::from_secs(5)).await;
    }

    // The CLI saves both formats, and each file is the one on the record.
    let to = OffsetDateTime::now_utc();
    sleep(Duration::from_secs(6)).await;
    let cli = [("SEKISHO_URL", ADMIN)];
    let login = "sekisho login --no-browser";
    let patience = Duration::from_secs(60);
    let signed = walk(
        DESK,
        &cli,
        login,
        &[],
        ADMIN_EMAIL,
        ADMIN_PASSWORD,
        patience,
    )
    .await;
    assert_eq!(signed.ran.code, 0, "{}", signed.output());
    let mut files = Vec::new();
    for format in ["ndjson", "csv"] {
        let file = format!("/tmp/{}.{format}", unique("audit"));
        let (from, to) = (rfc(start), rfc(to));
        let export = format!(
            "sekisho audit export events --from {from} --to {to} --format {format} -o {file} \
             && sha256sum {file}"
        );
        let ran = tools_in(DESK, &cli, &export).ok();
        let hash = |line: &str| -> String {
            let words: Vec<&str> = line.split_whitespace().collect();
            let hash = words.iter().find(|word| word.len() == 64);
            (*hash.unwrap_or_else(|| panic!("no hash in {}", ran.output()))).to_owned()
        };
        let lines: Vec<&str> = ran.stdout.lines().collect();
        let printed = lines.iter().find(|l| l.starts_with("sha256")).unwrap();
        let sha256 = hash(printed);
        assert_eq!(hash(lines.last().unwrap()), sha256, "{}", ran.output());

        let started = Instant::now();
        let record = loop {
            let (records, _) = page(&root, "events?event=audit.exported", &mut read).await;
            let ours = |r: &&Value| r["sekisho.details"]["sha256"] == json!(sha256);
            if let Some(record) = records.iter().find(ours) {
                break record.clone();
            }
            assert!(started.elapsed() < Duration::from_secs(10), "no record");
            sleep(Duration::from_millis(500)).await;
        };
        assert_eq!(record["sekisho.details"]["complete"], true, "{record}");
        assert_eq!(record["sekisho.details"]["format"], format, "{record}");
        assert_eq!(record["sekisho.actor_id"], me["id"], "{record}");
        let text = tools_read_in(DESK, &file).expect("the file");
        for made in [&key, &second] {
            assert!(text.contains(made.as_str()), "{format}: no {made}");
        }
        read.push_str(&text);
        files.push(file);
    }
    tools_in(
        DESK,
        &cli,
        &format!("rm {} && sekisho logout", files.join(" ")),
    )
    .ok();

    for secret in [
        secret_of(&token),
        secret_of(&second_token),
        password.as_str(),
        ADMIN_PASSWORD,
        &session.access,
        &session.refresh,
        &root,
        MOCK_PROVIDER_KEY,
    ] {
        assert!(!read.contains(secret), "a secret was read");
    }
}

/// Someone new makes a key for `env` and one model call with it: their ID and
/// the key's token, once the call is on the record.
async fn someone_calls(env: &str) -> (String, String) {
    let address = format!("{}@example.com", unique("bob"));
    let (person, password) = invite(&admin_token().await, &address, &[GROUP]).await;
    let session = sign_in(&address, &password).await;
    let body = json!({ "environment": env, "name": "laptop", "expires_at": in_a_month() });
    let (status, made) = by(&session.access, "POST", "/api/v1/me/keys", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let token = made["token"].as_str().unwrap().to_owned();
    wait_route(env, &token).await;
    let (status, answer) = chat(env, &token, 1).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    wait_model_calls(env, 1).await;
    (person.to_string(), token)
}

/// A program reads the audit with a key of its own, which opens nothing at
/// the gateway and stops at once when an admin revokes it.
#[tokio::test]
#[ignore]
async fn an_audit_key_reads_the_audit_and_the_gateway_refuses_it() {
    let start = OffsetDateTime::now_utc().format(&Rfc3339).unwrap();
    let mut read = String::new();
    seed().await;
    // An environment with a model, an MCP server and an agent, each with a
    // route at the gateway.
    let source = unique("audit-pull");
    let mock = unique("audited");
    let agent = format!("{MOCK_INTERNAL}/a2a/{mock}");
    set_card(&mock, agent_card(&agent)).await;
    let catalog = format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: audited\n  \
         remote:\n    url: {MOCK_INTERNAL}/mcp/{mock}\n  sign_in: none\n\
         - apiVersion: sekisho/v1alpha1\n  kind: A2AAgent\n  name: helper\n  \
         description: Helps.\n  url: {agent}\n  caller_identity: false\n"
    );
    git_commit(&source, &[("catalog.yaml", &catalog)]).await;
    let report = add_source(&source, "catalog", &source).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let env = unique("audit-pull");
    let spec = json!({
        "access_groups": [GROUP], "models": [MODEL],
        "mcp_servers": [format!("audited@{source}")],
        "a2a_agents": [format!("helper@{source}")]
    });
    let (status, body) = admin("PUT", &format!("/api/v1/environments/{env}"), Some(spec)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (person, theirs) = someone_calls(&env).await;

    let body = json!({ "name": unique("siem") });
    let (status, made) = admin("POST", "/api/v1/audit-keys", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{}", made["error"]);
    let id = made["id"].as_str().unwrap();
    let key = made["token"].as_str().unwrap();

    // It pulls what someone else did, once the pull has got that far.
    let from = format!("calls?order=recorded&limit=1000&from={start}");
    let started = Instant::now();
    let call = loop {
        let (records, _) = page(key, &from, &mut read).await;
        let theirs = |r: &&Value| r["sekisho.actor_id"] == json!(person);
        if let Some(call) = records.iter().find(theirs) {
            break call.clone();
        }
        assert!(started.elapsed() < Duration::from_secs(15), "never pulled");
        sleep(Duration::from_secs(1)).await;
    };
    assert_eq!(call["sekisho.kind"], "model", "{call}");
    assert_eq!(call["gen_ai.request.model"], MODEL, "{call}");

    // The gateway's three routes answer the person's key, and not this one.
    mcp_call(&env, &theirs, "audited_echo").await;
    let a2a = format!("{GATEWAY}/env/{env}/a2a/helper");
    let started = Instant::now();
    loop {
        let card = http()
            .get(format!("{a2a}/.well-known/agent-card.json"))
            .bearer_auth(&theirs)
            .send()
            .await
            .unwrap();
        if card.status() == StatusCode::OK {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(30), "no card");
        sleep(Duration::from_millis(300)).await;
    }
    let (status, answer) = chat(&env, key, 1).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{answer}");
    let send = json!({
        "jsonrpc": "2.0", "id": 1, "method": "SendMessage",
        "params": { "message": {
            "messageId": "m1", "role": "ROLE_USER", "parts": [{ "text": "hi" }]
        } }
    });
    let ping = json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" });
    for (url, message) in [(format!("{GATEWAY}/env/{env}/mcp"), ping), (a2a, send)] {
        let refused = http()
            .post(&url)
            .bearer_auth(key)
            .header("accept", "application/json, text/event-stream")
            .json(&message)
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED, "{url}");
    }
    for route in ["model", "mcp", "a2a"] {
        let row = wait_audit_row(&env, "malformed_credential", route).await;
        assert_eq!(row["event"], "auth.refused", "{row}");
        assert_eq!(row["actor_kind"], "anonymous", "{row}");
        read.push_str(&row.to_string());
    }

    // Revoked, it reads nothing more.
    let revoke = format!("/api/v1/audit-keys/{id}/revoke");
    let (status, body) = admin("POST", &revoke, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = by(key, "GET", &format!("/api/v1/audit/{from}"), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");

    for row in audit_rows("credential_id", id) {
        read.push_str(&row.to_string());
    }
    assert!(!read.contains(secret_of(key)), "a secret was read");
}

/// An auditor isn't an admin, and saves everyone's records all the same.
#[tokio::test]
#[ignore]
async fn an_auditor_exports_the_audit() {
    let start = OffsetDateTime::now_utc().format(&Rfc3339).unwrap();
    let (env, ..) = fresh_env("auditor").await;
    let (person, _) = someone_calls(&env).await;
    let address = format!("{}@example.com", unique("auditor"));
    let (auditor, password) = invite(&admin_token().await, &address, &[]).await;
    let user = format!("/api/v1/users/{auditor}");
    let (status, body) = admin("PATCH", &user, Some(json!({ "auditor": true }))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["admin"], false, "{body}");

    let cli = [("SEKISHO_URL", ADMIN)];
    let login = "sekisho login --no-browser";
    let patience = Duration::from_secs(60);
    let signed = walk(DESK, &cli, login, &[], &address, &password, patience).await;
    assert_eq!(signed.ran.code, 0, "{}", signed.output());
    let file = format!("/tmp/{}.ndjson", unique("auditor"));
    let to = OffsetDateTime::now_utc().format(&Rfc3339).unwrap();
    sleep(Duration::from_secs(6)).await;
    let export = format!("sekisho audit export calls --from {start} --to {to} -o {file}");
    tools_in(DESK, &cli, &export).ok();
    let text = tools_read_in(DESK, &file).expect("the file");
    let theirs = text
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .any(|record| record["sekisho.actor_id"] == json!(person));
    assert!(theirs, "nothing of {person} in the export");
    tools_in(DESK, &cli, &format!("rm {file} && sekisho logout")).ok();
}

/// agentgateway's access log writes each request's path; a `?key=` must not
/// be in any line of its log, on an answered request or a refused one.
#[tokio::test]
#[ignore]
async fn a_key_in_the_query_is_not_logged() {
    let (env, _, token) = fresh_env("audit-log").await;
    let query = format!("?key={token}");
    let body = chat_body(MODEL);
    let client = http();
    let model = format!("{GATEWAY}/env/{env}/openai/v1/chat/completions{query}");
    // The gateway passes no query but its own two, so a `?key=` on a model
    // route is refused: by the gateway with a credential, by Sekisho without.
    let refused = client
        .post(&model)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let refused = client.post(&model).json(&body).send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    for path in ["mcp", "a2a/nosuch"] {
        for bearer in [Some(&token), None] {
            let mut request = client
                .post(format!("{GATEWAY}/env/{env}/{path}{query}"))
                .header("accept", "application/json, text/event-stream")
                .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
            if let Some(bearer) = bearer {
                request = request.bearer_auth(bearer);
            }
            request.send().await.unwrap().bytes().await.unwrap();
        }
    }
    sleep(Duration::from_secs(2)).await;

    let log = compose_output(&["logs", "--no-color", "agentgateway"]);
    let ours: Vec<&str> = log.lines().filter(|l| l.contains(&env)).collect();
    // The requests are there to be read: the check below is not vacuous.
    for path in ["openai/v1/chat/completions", "/mcp", "/a2a/nosuch"] {
        assert!(
            ours.iter()
                .any(|l| l.contains("http.path=") && l.contains(path)),
            "no access log line for {path}: {ours:#?}"
        );
    }
    let secret = secret_of(&token);
    let leaked: Vec<&str> = log.lines().filter(|l| l.contains(secret)).collect();
    assert!(leaked.is_empty(), "{leaked:#?}");
}

/// A refused request costs about what an allowed one without hooks does: the
/// record is queued, never written while the caller waits. Run alone.
#[tokio::test]
#[ignore]
async fn refusals_keep_the_hook_fast() {
    seed().await;
    let (id, token) = new_key("data-team").await;
    wait_route("data-team", &token).await;
    let (status, body) = admin("POST", &format!("/api/v1/keys/{id}/revoke"), None).await;
    assert!(status.is_success(), "{status} {body}");
    let client = http();
    let time = async |path: &str, token: Option<&str>, expect: StatusCode| {
        let started = Instant::now();
        let resp = chat_request(&client, path, token, MODEL, 1, 0, false)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), expect, "{path}");
        resp.bytes().await.unwrap();
        started.elapsed()
    };
    sleep(Duration::from_secs(2)).await;
    let refused = StatusCode::FORBIDDEN;
    for _ in 0..5 {
        time("/bare/openai", None, StatusCode::OK).await; // warm up
        time("/env/data-team/openai", Some(&token), refused).await;
    }
    let (mut bare, mut hooked) = (Vec::new(), Vec::new());
    for _ in 0..40 {
        bare.push(time("/bare/openai", None, StatusCode::OK).await);
        hooked.push(time("/env/data-team/openai", Some(&token), refused).await);
    }
    let (bare, hooked) = (median(bare), median(hooked));
    println!("median without hooks {bare:?}, refused {hooked:?}");
    assert!(
        hooked.saturating_sub(bare) < Duration::from_millis(5),
        "a refusal adds {:?}",
        hooked.saturating_sub(bare)
    );
}
