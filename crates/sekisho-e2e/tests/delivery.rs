//! Plan 4's acceptance tests: each release 1 coding tool, installed by
//! `sekisho use` in the stack's `tools` container, calls its environment's
//! default model through the gateway, with Sekisho's catalog entries,
//! instructions and budgets reaching it. Ignored by default; run with the
//! stack up:
//!   cargo test -p sekisho-e2e -- --ignored --test-threads=1
//!
//! The tools are the pins in `e2e/tools.Dockerfile`. Each run is
//! non-interactive, so a folder a tool trusts only after asking is trusted
//! as a person would: Gemini CLI's `trustedFolders.json`, Pi's
//! `--approve`.

use std::io::{BufRead, BufReader};
use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use uuid::Uuid;

/// The mock answers `quick-` models at once (2 chunks, 5 ms apart).
const CLAUDE: &str = "quick-claude";
const CLAUDE_SMALL: &str = "quick-claude-small";
const GPT: &str = "quick-gpt";
const GEMINI: &str = "quick-gemini";

const GEMINI_KEY: &str = "mock-gemini-key-e2e";

/// The six tools `sekisho run` starts, and a one-shot prompt for each.
const RUN_TOOLS: [(&str, &str); 6] = [
    ("gemini-cli", "-p 'Say hi'"),
    ("opencode", "run 'Say hi'"),
    ("kilo-cli", "run 'Say hi'"),
    ("pi", "--approve -p 'Say hi'"),
    ("qwen-code", "-p 'Say hi'"),
    ("copilot-cli", "-p 'Say hi'"),
];

const ALL_TOOLS: &str = "claude-code,codex,gemini-cli,opencode,kilo-cli,pi,qwen-code,copilot-cli";

/// The mock's Anthropic, OpenAI and Gemini providers and the quick models,
/// under names of their own: other suites check the keys of theirs.
async fn providers() {
    seed().await;
    for provider in [
        json!({ "name": "tools-anthropic", "kind": "anthropic", "api_key": ANTHROPIC_KEY }),
        json!({ "name": "tools-openai", "kind": "openai", "api_key": OPENAI_KEY }),
        json!({ "name": "tools-google", "kind": "gemini", "api_key": GEMINI_KEY }),
    ] {
        let mut provider = provider;
        provider["base_url"] = json!("http://mock-model:8000");
        provider["allow_private_network"] = json!(true);
        ensure("/api/v1/providers", provider).await;
    }
    for (model, provider) in [
        (CLAUDE, "tools-anthropic"),
        (CLAUDE_SMALL, "tools-anthropic"),
        (GPT, "tools-openai"),
        (GEMINI, "tools-google"),
    ] {
        ensure(
            "/api/v1/models",
            json!({ "name": model, "provider": provider, "input_price": "3", "output_price": "15" }),
        )
        .await;
    }
}

/// The admin's user ID.
async fn admin_id() -> String {
    let (_, me) = admin("GET", "/api/v1/me", None).await;
    me["id"].as_str().unwrap().to_owned()
}

/// An environment for the tools: its name, a key of the admin's, and a $1
/// budget of the admin's own in it, so a charge to the key's owner (or to
/// the signed-in person) shows there.
struct ToolEnv {
    env: String,
    key: String,
    budget: String,
}

/// An environment with a quick model for each format and a small model,
/// with `extra` fields replacing those, live at the gateway.
async fn tool_env(prefix: &str, extra: Value) -> ToolEnv {
    providers().await;
    let env = unique(&format!("tool-{prefix}"));
    let mut body = json!({
        "models": [CLAUDE, CLAUDE_SMALL, GPT, GEMINI],
        "default_models": { "anthropic": CLAUDE, "openai": GPT, "gemini": GEMINI },
        "small_model": CLAUDE_SMALL,
        "access_groups": [GROUP],
    });
    for (k, v) in extra.as_object().into_iter().flatten() {
        body[k] = v.clone();
    }
    let (s, answer) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(body.clone()),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{answer}");
    let (s, b) = admin(
        "POST",
        "/api/v1/budgets",
        Some(json!({
            "name": unique("person"), "scope": "person", "person": admin_id().await,
            "environment": env, "limit": "1", "window": "month"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let budget = b["id"].as_str().unwrap().to_owned();
    let (_, key) = new_key(&env).await;
    for format in ["anthropic", "openai", "gemini"] {
        if !body["default_models"][format].is_null() {
            wait_route_at(&env, &key, format).await;
        }
    }
    ToolEnv { env, key, budget }
}

impl ToolEnv {
    fn vars(&self) -> Vec<(&str, &str)> {
        vec![("SEKISHO_KEY", self.key.as_str())]
    }

    /// Runs `script` in `dir` with the environment's key.
    fn run(&self, dir: &str, script: &str) -> Ran {
        tools(&self.vars(), &format!("cd {dir} && {script}"))
    }

    /// `sekisho use` of this environment into `dir` for `targets`.
    fn use_in(&self, dir: &str, targets: &str) -> Ran {
        self.run(dir, &format!("sekisho use {} --target {targets}", self.env))
            .ok()
    }
}

/// The requests in `seen` on `path` for `model` (in the body, or the path).
fn reached<'a>(seen: &'a [Value], path: &str, model: &str) -> Vec<&'a Value> {
    seen.iter()
        .filter(|r| {
            let p = r["path"].as_str().unwrap_or_default();
            p.starts_with(path) && (r["model"] == model || p.contains(model))
        })
        .collect()
}

/// Every marker the requests in `seen` carried.
fn markers(seen: &[Value]) -> Vec<String> {
    let mut all: Vec<String> = seen
        .iter()
        .flat_map(|r| r["markers"].as_array().cloned().unwrap_or_default())
        .filter_map(|m| m.as_str().map(str::to_owned))
        .collect();
    all.sort();
    all.dedup();
    all
}

/// A marker unique to this run, which the mock reports seeing.
fn marker() -> String {
    format!("e2emark{}", Uuid::new_v4().simple())
}

/// Trusts `dir` for Gemini CLI, as accepting its prompt does.
fn trust_gemini(dir: &str) {
    tools(
        &[],
        &format!(
            r#"node -e 'const fs = require("fs"); const d = process.env.HOME + "/.gemini";
fs.mkdirSync(d, {{ recursive: true }}); const f = d + "/trustedFolders.json";
let t = {{}}; try {{ t = JSON.parse(fs.readFileSync(f)); }} catch {{}}
t["{dir}"] = "TRUST_FOLDER"; fs.writeFileSync(f, JSON.stringify(t));'"#
        ),
    )
    .ok();
}

/// A source of `kind` reading `files` from a new mock repository: its name.
async fn source(kind: &str, files: &[(&str, &str)]) -> String {
    let (repo, name) = (unique("tools"), unique("tools"));
    git_commit(&repo, files).await;
    let report = add_source(&name, kind, &repo).await;
    assert_eq!(report["outcome"], "ok", "{report}");
    assert!(
        report["refused"].as_array().is_none_or(|r| r.is_empty()),
        "{report}"
    );
    name
}

fn skill_md(name: &str, text: &str) -> String {
    format!("---\nname: {name}\ndescription: {text}\n---\n{text}\n")
}

/// The eight tools' one-shot runs in a folder where `use` installed `env`
/// for all of them: (tool, script).
fn every_run(env: &str) -> Vec<(&'static str, String)> {
    let mut runs = vec![
        ("claude-code", "claude -p 'Say hi'".to_owned()),
        (
            "codex",
            format!("codex exec --trust --profile sekisho-{env} 'Say hi'"),
        ),
    ];
    for (tool, args) in RUN_TOOLS {
        runs.push((tool, format!("sekisho run {tool} -- {args}")));
    }
    runs
}

#[tokio::test]
#[ignore]
async fn claude_code_calls_its_default_model() {
    let e = tool_env("claude", json!({})).await;
    let dir = project(&e.env);
    e.use_in(&dir, "claude-code");
    let before = mock_requests().await.len();
    let ran = e.run(&dir, "claude -p 'Say hi'").ok();
    let seen = requests_since(before).await;
    assert!(
        !reached(&seen, "/v1/messages", CLAUDE).is_empty(),
        "{}\n{seen:#?}",
        ran.output()
    );
    // `-p` makes no background calls; `haiku` is the alias Claude Code
    // gives them, which `use` points at the small model.
    let before = mock_requests().await.len();
    let ran = e.run(&dir, "claude -p --model haiku 'Say hi'").ok();
    let seen = requests_since(before).await;
    assert!(
        !reached(&seen, "/v1/messages", CLAUDE_SMALL).is_empty(),
        "the small model: {}\n{seen:#?}",
        ran.output()
    );
    assert!(charged(&e.budget).await > 0);
}

/// Plan 1's Responses route, untested by a real client until now.
#[tokio::test]
#[ignore]
async fn codex_calls_through_the_responses_route() {
    let e = tool_env("codex", json!({})).await;
    let dir = project(&e.env);
    e.use_in(&dir, "codex");
    let before = mock_requests().await.len();
    let ran = e
        .run(
            &dir,
            &format!("codex exec --profile sekisho-{} 'Say hi'", e.env),
        )
        .ok();
    let seen = requests_since(before).await;
    assert!(
        !reached(&seen, "/v1/responses", GPT).is_empty(),
        "{}\n{seen:#?}",
        ran.output()
    );
    assert!(charged(&e.budget).await > 0);
}

/// D210: Gemini CLI 0.68.0 streams with `alt=sse`.
#[tokio::test]
#[ignore]
async fn gemini_cli_calls_through_the_gemini_route() {
    let e = tool_env("gemini", json!({})).await;
    let dir = project(&e.env);
    e.use_in(&dir, "gemini-cli");
    trust_gemini(&dir);
    let before = mock_requests().await.len();
    let ran = e.run(&dir, "sekisho run gemini-cli -- -p 'Say hi'").ok();
    let seen = requests_since(before).await;
    let calls = reached(&seen, &format!("/v1beta/models/{GEMINI}:"), GEMINI);
    assert!(!calls.is_empty(), "{}\n{seen:#?}", ran.output());
    assert!(
        calls.iter().all(|r| r["path"]
            .as_str()
            .unwrap()
            .contains(":streamGenerateContent?alt=sse")),
        "{calls:#?}"
    );
    assert!(charged(&e.budget).await > 0);
}

#[tokio::test]
#[ignore]
async fn opencode_kilo_pi_qwen_and_copilot_call_their_defaults() {
    for (tool, args) in &RUN_TOOLS[1..] {
        let e = tool_env(tool, json!({})).await;
        let dir = project(&e.env);
        e.use_in(&dir, tool);
        let before = mock_requests().await.len();
        let ran = e.run(&dir, &format!("sekisho run {tool} -- {args}")).ok();
        let seen = requests_since(before).await;
        assert!(
            !reached(&seen, "/v1/messages", CLAUDE).is_empty(),
            "{tool}: {}\n{seen:#?}",
            ran.output()
        );
        assert!(charged(&e.budget).await > 0, "{tool}");
    }

    // Copilot CLI's OpenAI base URL, for an environment with no Claude.
    let e = tool_env(
        "copilot-gpt",
        json!({
            "models": [GPT], "default_models": { "openai": GPT }, "small_model": null
        }),
    )
    .await;
    let dir = project(&e.env);
    e.use_in(&dir, "copilot-cli");
    let before = mock_requests().await.len();
    let ran = e.run(&dir, "sekisho run copilot-cli -- -p 'Say hi'").ok();
    let seen = requests_since(before).await;
    assert!(
        !reached(&seen, "/v1/", GPT).is_empty(),
        "{}\n{seen:#?}",
        ran.output()
    );
    assert!(charged(&e.budget).await > 0);
}

/// Stands in for Qwen Code in `sekisho run qwen-code`: two requests through
/// the run's proxy, 30 s apart, printing each status.
const TWO_REQUESTS: &str = r#"#!/bin/bash
for i in 1 2; do
  curl -sS -o /dev/null -w '%{http_code}\n' \
    "$SEKISHO_RUN_URL/env/$E2E_ENV/anthropic/v1/messages" \
    -H "x-api-key: $SEKISHO_RUN_KEY" -H 'anthropic-version: 2023-06-01' \
    -H 'content-type: application/json' \
    -d '{"model": "quick-claude", "max_tokens": 10, "messages": [{"role": "user", "content": "hi"}]}'
  [ "$i" = 1 ] && sleep 30
done
exit 0
"#;

/// With no keyring (Docker's seccomp blocks keyutils), `sekisho run` signs
/// in with the device flow and keeps the session in memory; against
/// `sekisho-short`, whose access tokens last 20 s, the second request
/// needs a refreshed one.
#[tokio::test]
#[ignore]
async fn a_session_outlives_its_access_token() {
    let e = tool_env("session", json!({})).await;
    let dir = project(&e.env);
    e.use_in(&dir, "qwen-code");
    tools_write(&format!("{dir}/fake/qwen"), TWO_REQUESTS);
    tools(&[], &format!("chmod +x {dir}/fake/qwen")).ok();

    let mut child = tools_spawn(
        &[
            ("SEKISHO_URL", "http://127.0.0.1:18081"),
            ("E2E_ENV", &e.env),
        ],
        &format!("cd {dir} && PATH={dir}/fake:$PATH sekisho run qwen-code"),
    );
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut all = String::new();
        for line in BufReader::new(stderr).lines() {
            let line = line.unwrap();
            if let Some((_, code)) = line.split_once("enter the code ") {
                let _ = tx.send(code.trim().to_owned());
            }
            all.push_str(&line);
            all.push('\n');
        }
        all
    });
    let code = rx
        .recv_timeout(Duration::from_secs(60))
        .expect("sekisho run showed a device code");
    approve_device(&code, ADMIN_EMAIL, ADMIN_PASSWORD).await;
    let out = child.wait_with_output().unwrap();
    let stderr = reader.join().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    assert_eq!(
        stdout.lines().collect::<Vec<_>>(),
        ["200", "200"],
        "{stdout}\n{stderr}"
    );
    assert!(stderr.contains("No keyring here"), "{stderr}");
    assert!(charged(&e.budget).await > 0);
}

/// The coding tool `sekisho run` starts runs `sekisho mcp`, after saving
/// the run's token for the test to log out with.
const BRIDGE: &str = r#"#!/bin/bash
# Where the run's proxy is, for the test to get a token that is still
# current when it logs out (tokens last 20 s here).
printf '%s\n%s\n' "$SEKISHO_RUN_URL" "$SEKISHO_RUN_KEY" > "$RUN_FILE"
exec sekisho mcp "$E2E_ENV" --tool qwen-code
"#;

/// Task 15b, D279-D281: over SSH or in CI, with no keyring and no browser,
/// a coding tool reaches the environment's MCP endpoint through
/// `sekisho mcp`: signed in with the device flow, on `sekisho-short`, whose
/// tokens last 20 s, for longer than a token lasts. A logout ends the GET
/// stream within about 2 s, and later calls say to sign in.
#[tokio::test]
#[ignore]
async fn sekisho_mcp_signs_in_with_the_device_flow_and_outlives_its_tokens() {
    // A server that needs no account.
    let repo = unique("bridge");
    let path = unique("open");
    let item = format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: open\n  \
         remote:\n    url: http://mock-model:8000/mcp/{path}\n  sign_in: none\n"
    );
    git_commit(&repo, &[("servers.yaml", &item)]).await;
    let report = add_source(&repo, "catalog", &repo).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    let e = tool_env("bridge", json!({ "mcp_servers": [format!("open@{repo}")] })).await;
    let dir = project(&e.env);
    e.use_in(&dir, "qwen-code");
    tools_write(&format!("{dir}/fake/qwen"), BRIDGE);
    tools(&[], &format!("chmod +x {dir}/fake/qwen")).ok();
    let run_file = format!("{dir}/run");

    let mut started = bridge::spawn(
        &[
            ("SEKISHO_URL", "http://127.0.0.1:18081"),
            ("SEKISHO_MCP_LOG", "debug"),
            ("E2E_ENV", &e.env),
            ("RUN_FILE", &run_file),
        ],
        &format!("cd {dir} && PATH={dir}/fake:$PATH exec sekisho run qwen-code"),
    );
    let code = started.device_code().await;
    approve_device(&code, ADMIN_EMAIL, ADMIN_PASSWORD).await;
    let bridge = started.connect(bridge::old()).await;

    let start = std::time::Instant::now();
    loop {
        let names = bridge.tools().await;
        if names.iter().any(|n| n == "open_echo") {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "{names:?}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let said = bridge
        .call("open_echo", json!({ "text": "e2e-first-text" }))
        .await;
    assert_eq!(said.as_deref(), Ok("e2e-first-text"), "{}", bridge.stderr());

    // Longer than a token lasts.
    tokio::time::sleep(Duration::from_secs(25)).await;
    let said = bridge
        .call("open_echo", json!({ "text": "e2e-later-text" }))
        .await;
    assert_eq!(said.as_deref(), Ok("e2e-later-text"), "{}", bridge.stderr());

    // A logout: the run's session ends. The run's current token, since an
    // expired one is revoked with 200 and nothing ends (RFC 7009);
    // `sekisho-short` is reached at 18081 only inside the tools container.
    let token = tools(
        &[("SEKISHO_URL", "http://127.0.0.1:18081")],
        &format!(
            "{{ read -r SEKISHO_RUN_URL; read -r SEKISHO_RUN_KEY; }} < {run_file} && \
             export SEKISHO_RUN_URL SEKISHO_RUN_KEY && sekisho token"
        ),
    )
    .ok()
    .stdout
    .trim()
    .to_owned();
    assert!(!token.is_empty(), "no current token from the run");
    let cut = std::time::Instant::now();
    let revoked = token.clone();
    let ended = tokio::task::spawn_blocking(move || {
        tools(
            &[("TOKEN", revoked.as_str())],
            &format!(
                "curl -s -o /dev/null -w '%{{http_code}}' -d client_id={CLI} \
                 --data-urlencode \"token=$TOKEN\" http://127.0.0.1:18081/oauth/revoke"
            ),
        )
    })
    .await
    .unwrap();
    assert_eq!(ended.stdout, "200", "{}", ended.stderr);
    let closed = loop {
        if let Some(at) = bridge.logged_after(cut, "the GET stream closed") {
            break at - cut;
        }
        assert!(
            cut.elapsed() < Duration::from_secs(8),
            "{}",
            bridge.stderr()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    println!("a logout ended the bridge's GET stream after {closed:?}");
    assert!(closed <= Duration::from_millis(2500), "{closed:?}");
    let said = bridge
        .call("open_echo", json!({ "text": "e2e-after-text" }))
        .await;
    let refused = said.expect_err("a call after the logout");
    assert!(refused.starts_with("-32060:"), "{refused}");
    assert!(refused.contains("sekisho login"), "{refused}");

    let (took, stderr) = bridge.close().await;
    println!("the bridge exited {took:?} after stdin closed");
    for secret in [
        token.as_str(),
        "e2e-first-text",
        "e2e-later-text",
        "e2e-after-text",
        "open_echo",
        "Bearer",
    ] {
        assert!(
            !stderr.contains(secret),
            "stderr holds {secret:?}:\n{stderr}"
        );
    }
}

/// Risk 5, D234: each tool, refused with 402 `budget_exhausted` and
/// `x-should-retry: false`, stops within 30 s and shows Sekisho's message
/// (on 429 most retried for minutes, and Codex hid it); what each printed
/// is in the output (`--nocapture`). Nothing reaches the provider.
#[tokio::test]
#[ignore]
async fn a_budget_refusal_reaches_each_tool() {
    let e = tool_env("broke", json!({})).await;
    // Letters only: OpenCode 1.19.5 retries an error whose body holds 429,
    // 500, 502, 503, 504 or 524 anywhere, a random name's digits included.
    let budget_name: String = unique("broke")
        .chars()
        .map(|c| match c.to_digit(10) {
            Some(d) => char::from(b'a' + d as u8),
            None => c,
        })
        .collect();
    let (s, b) = admin(
        "POST",
        "/api/v1/budgets",
        Some(json!({
            "name": budget_name, "scope": "environment", "environment": e.env,
            "limit": "0", "window": "month"
        })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED, "{b}");
    let dir = project(&e.env);
    e.use_in(&dir, ALL_TOOLS);
    trust_gemini(&dir);
    let before = mock_requests().await.len();
    let (mut shown, mut slow) = (Vec::new(), Vec::new());
    for (tool, script) in every_run(&e.env) {
        let started = std::time::Instant::now();
        let ran = e.run(&dir, &format!("timeout 60 {script} < /dev/null"));
        let took = started.elapsed().as_secs();
        let says = format!("{}{}", ran.stdout, ran.stderr);
        let names_it = says.contains("is used up until");
        println!(
            "=== {tool}: exit {} after {took} s; shows Sekisho's message: {names_it}\n{}",
            ran.code,
            says.trim()
        );
        shown.push((tool, names_it));
        if took >= 30 {
            slow.push((tool, took));
        }
    }
    let seen = requests_since(before).await;
    assert!(
        reached(&seen, "/v1", CLAUDE).is_empty()
            && reached(&seen, "/v1", GPT).is_empty()
            && reached(&seen, "/v1beta", GEMINI).is_empty(),
        "{seen:#?}"
    );
    println!("shows the budget message: {shown:?}");
    assert!(slow.is_empty(), "still retrying after 30 s: {slow:?}");
    // D234: 402 with `x-should-retry: false` reaches every tool's person.
    assert!(shown.iter().all(|(_, shows)| *shows), "{shown:?}");
}

/// D200: the command `use` writes holds `npx` and `uvx` to the entry's
/// applied time, so a dependency published since doesn't reach machines.
#[tokio::test]
#[ignore]
async fn local_servers_hold_to_the_applied_time() {
    providers().await;
    let (s, body) = admin(
        "PUT",
        "/api/v1/package-registries",
        Some(
            json!({ "npm": "http://mock-model:8000/npm/", "python": "http://mock-model:8000/simple/" }),
        ),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let n = unique("pkg").replace('-', "");
    let (srv, dep) = (format!("@e2e/srv{n}"), format!("e2e-dep{n}"));
    let (srvpy, deppy) = (format!("e2e-srvpy{n}"), format!("e2e-deppy{n}"));
    let old = "2026-01-01T00:00:00.000Z";
    put_npm(
        &dep,
        "1.0.0",
        old,
        json!({ "main": "index.js" }),
        json!({ "index.js": "module.exports = 1;" }),
    )
    .await;
    put_npm(
        &srv,
        "1.0.0",
        old,
        json!({ "bin": { "srv": "cli.js" }, "dependencies": { dep.clone(): "^1.0.0" } }),
        json!({ "cli.js": format!(
            "#!/usr/bin/env node\nconsole.log('dep ' + require('{dep}/package.json').version);\n"
        ) }),
    )
    .await;
    let module = deppy.replace('-', "_");
    put_pypi(
        &deppy,
        "1.0.0",
        old,
        &[],
        json!({}),
        json!({ format!("{module}/__init__.py"): "VERSION = '1.0.0'\n" }),
    )
    .await;
    let srv_module = srvpy.replace('-', "_");
    put_pypi(
        &srvpy,
        "1.0.0",
        old,
        &[&format!("{deppy}>=1")],
        json!({ srvpy.clone(): format!("{srv_module}:main") }),
        json!({ format!("{srv_module}/__init__.py"): format!(
            "def main():\n    import {module}\n    print('dep', {module}.VERSION)\n"
        ) }),
    )
    .await;
    let (npx_key, uvx_key) = (unique("npxsrv"), unique("uvxsrv"));
    let catalog = format!(
        "- entryKey: {npx_key}
  name: Npx server
  runtime: npx
  npxConfig:
    package: \"{srv}@1.0.0\"
- entryKey: {uvx_key}
  name: Uvx server
  runtime: uvx
  uvxConfig:
    package: {srvpy}==1.0.0
    command: {srvpy}
"
    );
    let src = source("catalog", &[("catalog.yaml", &catalog)]).await;
    let e = tool_env(
        "pins",
        json!({ "mcp_servers": [format!("{npx_key}@{src}"), format!("{uvx_key}@{src}")] }),
    )
    .await;
    let dir = project(&e.env);
    e.use_in(&dir, "claude-code");

    // Newer dependencies, published after the entries were applied.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    put_npm(
        &dep,
        "1.1.0",
        &now,
        json!({ "main": "index.js" }),
        json!({ "index.js": "module.exports = 2;" }),
    )
    .await;
    put_pypi(
        &deppy,
        "1.1.0",
        &now,
        &[],
        json!({}),
        json!({ format!("{module}/__init__.py"): "VERSION = '1.1.0'\n" }),
    )
    .await;

    let mcp: Value =
        serde_json::from_str(&tools_read(&format!("{dir}/.mcp.json")).expect(".mcp.json")).unwrap();
    let quote = |s: &str| format!("'{}'", s.replace('\'', r"'\''"));
    for key in [&npx_key, &uvx_key] {
        let server = &mcp["mcpServers"][key.as_str()];
        assert!(server.is_object(), "{key}: {mcp:#}");
        let env: Vec<String> = server["env"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{k}={}", quote(v.as_str().unwrap())))
            .collect();
        let args: Vec<String> = server["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| quote(a.as_str().unwrap()))
            .collect();
        let script = format!(
            "cd {dir} && env {} {} {}",
            env.join(" "),
            server["command"].as_str().unwrap(),
            args.join(" ")
        );
        let ran = tools(&[], &script).ok();
        assert!(
            ran.stdout.contains("dep 1.0.0"),
            "{key}: {script}\n{}",
            ran.output()
        );
    }
    // Without the cutoff the newer one is chosen, so the test can tell.
    let ran = tools(
        &[],
        &format!(
            "npm_config_cache=$(mktemp -d) NPM_CONFIG_REGISTRY=http://mock-model:8000/npm/ npx --yes '{srv}@1.0.0'"
        ),
    )
    .ok();
    assert!(ran.stdout.contains("dep 1.1.0"), "{}", ran.output());

    let (s, _) = admin(
        "PUT",
        "/api/v1/package-registries",
        Some(json!({ "npm": null, "python": null })),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
}

/// A plugin packed by `apm pack` (D146, D169): Claude Code loads its
/// command, whose text reaches the model.
#[tokio::test]
#[ignore]
async fn an_apm_plugin_reaches_claude_code() {
    use sha2::{Digest, Sha256};
    let plugin = unique("apm");
    let mark = marker();
    let files: Vec<(String, String)> = vec![
        (
            "plugin.json".into(),
            json!({ "name": plugin, "description": "Packed by APM.", "version": "0.3.0" })
                .to_string(),
        ),
        (
            "agents/reviewer.md".into(),
            "---\nname: reviewer\ndescription: Reviews.\n---\nReview.\n".into(),
        ),
        ("commands/ship.md".into(), format!("Ship it. {mark}\n")),
    ];
    let mut lock =
        String::from("lockfile_version: '1'\npack:\n  format: plugin\n  bundle_files:\n");
    for (path, text) in &files {
        let hash: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        lock.push_str(&format!("    {path:?}: {hash}\n"));
    }
    let mut committed: Vec<(String, String)> = files
        .iter()
        .map(|(p, t)| (format!("{plugin}/{p}"), t.clone()))
        .collect();
    committed.push((format!("{plugin}/apm.lock.yaml"), lock));
    let refs: Vec<(&str, &str)> = committed
        .iter()
        .map(|(p, t)| (p.as_str(), t.as_str()))
        .collect();
    let src = source("plugins", &refs).await;
    let e = tool_env("apm", json!({ "plugins": [format!("{plugin}@{src}")] })).await;
    let dir = project(&e.env);
    // D235: Claude Code 2.1.325 loads a folder marketplace declared in a
    // project's settings only once `claude plugin` adds and installs it,
    // which `use` runs.
    let used = e.use_in(&dir, "claude-code");
    assert!(
        used.stdout.contains("Ran `claude plugin install"),
        "{}",
        used.output()
    );
    let before = mock_requests().await.len();
    let ran = e.run(&dir, &format!("claude -p '/{plugin}:ship'")).ok();
    let seen = requests_since(before).await;
    assert!(
        markers(&seen).contains(&mark),
        "{}\n{seen:#?}",
        ran.output()
    );
    // `uninstall` takes it away again.
    e.run(&dir, &format!("sekisho uninstall {}", e.env)).ok();
    let listed = e.run(&dir, "claude plugin list").ok();
    assert!(!listed.stdout.contains(&plugin), "{}", listed.output());
}

#[tokio::test]
#[ignore]
async fn a_quarantine_reaches_the_machine() {
    let skill = unique("qskill");
    let src = source(
        "skills",
        &[(
            &format!("{skill}/SKILL.md"),
            &skill_md(&skill, "Quarantined soon."),
        )],
    )
    .await;
    let e = tool_env(
        "quarantine",
        json!({ "skills": [format!("{skill}@{src}")] }),
    )
    .await;
    let dir = project(&e.env);
    e.use_in(&dir, "claude-code");
    let path = format!("{dir}/.claude/skills/{skill}/SKILL.md");
    assert!(tools_read(&path).is_some(), "{path}");

    let (s, body) = admin(
        "POST",
        &format!("/api/v1/catalog/skills/{src}/{skill}/quarantine"),
        Some(json!({ "reason": "Leaks data." })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let status = e.run(&dir, "sekisho status").ok();
    assert!(
        status.stdout.contains(&skill) && status.stdout.to_lowercase().contains("quarantine"),
        "{}",
        status.output()
    );
    e.use_in(&dir, "claude-code");
    assert!(tools_read(&path).is_none(), "{path} is still there");
}

#[tokio::test]
#[ignore]
async fn status_reports_unmanaged_mcp_servers() {
    let e = tool_env("unmanaged", json!({})).await;
    let dir = project(&e.env);
    e.use_in(&dir, "claude-code");
    tools_write(
        &format!("{dir}/.mcp.json"),
        &json!({ "mcpServers": { "hand-made": { "command": "hand-made-server" } } }).to_string(),
    );
    let ran = e.run(&dir, "sekisho status --json").ok();
    let report: Value =
        serde_json::from_str(&ran.stdout).unwrap_or_else(|_| panic!("{}", ran.output()));
    assert!(
        report["unmanaged"].to_string().contains("hand-made"),
        "{report:#}"
    );
}

/// D220, D222: an instruction reaches every tool's model requests,
/// beside the repository's own `AGENTS.md`, which `use` never changes.
#[tokio::test]
#[ignore]
async fn instructions_reach_every_tool() {
    let (ours, theirs) = (marker(), marker());
    let name = unique("style");
    let src = source(
        "instructions",
        &[(&format!("{name}.md"), &format!("Answer briefly. {ours}\n"))],
    )
    .await;
    let e = tool_env(
        "instr",
        json!({ "instructions": [format!("{name}@{src}")] }),
    )
    .await;
    let dir = project(&e.env);
    let agents_md = format!("The repository's own rules. {theirs}\n");
    tools_write(&format!("{dir}/AGENTS.md"), &agents_md);
    e.use_in(&dir, ALL_TOOLS);
    trust_gemini(&dir);
    assert_eq!(
        tools_read(&format!("{dir}/AGENTS.md")).as_deref(),
        Some(agents_md.as_str())
    );
    for root in ["CLAUDE.md", "QWEN.md"] {
        let text = tools_read(&format!("{dir}/{root}")).unwrap_or_default();
        assert!(
            !text.contains(&ours),
            "{root} holds the instruction: {text}"
        );
    }

    let mut missing = Vec::new();
    for (tool, script) in every_run(&e.env) {
        let before = mock_requests().await.len();
        let ran = e.run(&dir, &script).ok();
        let seen = requests_since(before).await;
        // The run's requests: OpenCode's first only names the session.
        let found = markers(&seen);
        println!("=== {tool}: markers {found:?} (ours {ours}, AGENTS.md {theirs})");
        if !found.contains(&ours) {
            missing.push(format!("{tool}: {}", ran.output()));
        }
        if ["claude-code", "codex", "opencode"].contains(&tool) && !found.contains(&theirs) {
            missing.push(format!("{tool} lost AGENTS.md: {found:?}"));
        }
    }
    assert!(missing.is_empty(), "{}", missing.join("\n\n"));
}

/// D215, D216: two environments in one folder add up; the first gives the
/// models until `use --models`; a name two deliver with other content
/// refuses the install and writes nothing.
#[tokio::test]
#[ignore]
async fn two_environments_in_one_folder() {
    providers().await;
    let claude_b = "quick-claude-b";
    ensure(
        "/api/v1/models",
        json!({ "name": claude_b, "provider": "tools-anthropic", "input_price": "3", "output_price": "15" }),
    )
    .await;
    let (skill_a, skill_b, server) = (unique("askill"), unique("bskill"), unique("bsrv"));
    let src = source(
        "skills",
        &[
            (
                &format!("{skill_a}/SKILL.md"),
                &skill_md(&skill_a, "A's skill."),
            ),
            (
                &format!("{skill_b}/SKILL.md"),
                &skill_md(&skill_b, "B's skill."),
            ),
        ],
    )
    .await;
    let catalog = format!(
        "- entryKey: {server}
  name: B's server
  runtime: npx
  npxConfig:
    package: \"@e2e/b-server@1.0.0\"
"
    );
    let servers = source("catalog", &[("catalog.yaml", &catalog)]).await;
    let prompt = unique("review");
    let first = source("prompts", &[(&format!("{prompt}.md"), "Review it.\n")]).await;
    let second = source(
        "prompts",
        &[(&format!("{prompt}.md"), "Review it differently.\n")],
    )
    .await;
    let a = tool_env(
        "a",
        json!({
            "skills": [format!("{skill_a}@{src}")],
            "prompts": [format!("{prompt}@{first}")],
        }),
    )
    .await;
    let b = tool_env(
        "b",
        json!({
            "models": [claude_b], "default_models": { "anthropic": claude_b },
            "small_model": null,
            "skills": [format!("{skill_b}@{src}")],
            "mcp_servers": [format!("{server}@{servers}")],
        }),
    )
    .await;
    let dir = project(&a.env);
    a.use_in(&dir, "claude-code");
    b.use_in(&dir, "claude-code");

    let before = mock_requests().await.len();
    let ran = a.run(&dir, "claude -p 'Say hi'").ok();
    let seen = requests_since(before).await;
    assert!(
        !reached(&seen, "/v1/messages", CLAUDE).is_empty(),
        "{}\n{seen:#?}",
        ran.output()
    );
    assert!(charged(&a.budget).await > 0);
    for skill in [&skill_a, &skill_b] {
        let path = format!("{dir}/.claude/skills/{skill}/SKILL.md");
        assert!(tools_read(&path).is_some(), "{path}");
    }
    let listed = a.run(&dir, "claude mcp list").ok();
    assert!(listed.stdout.contains(&server), "{}", listed.output());

    b.run(
        &dir,
        &format!("sekisho use {} --target claude-code --models", b.env),
    )
    .ok();
    let before = mock_requests().await.len();
    let ran = b.run(&dir, "claude -p 'Say hi'").ok();
    let seen = requests_since(before).await;
    assert!(
        !reached(&seen, "/v1/messages", claude_b).is_empty(),
        "{}\n{seen:#?}",
        ran.output()
    );

    // A prompt of one name from two sources (prompts' names aren't unique
    // across the install, D217): a delivers one, a third environment the
    // other, with other content.
    let command = format!("{dir}/.claude/commands/{prompt}.md");
    assert_eq!(tools_read(&command).as_deref(), Some("Review it.\n"));
    let c = tool_env("c", json!({ "prompts": [format!("{prompt}@{second}")] })).await;
    let settings = format!("{dir}/.claude/settings.local.json");
    let settings_before = tools_read(&settings);
    let ran = c.run(&dir, &format!("sekisho use {} --target claude-code", c.env));
    assert_eq!(ran.code, 3, "{}", ran.output());
    assert_eq!(tools_read(&command).as_deref(), Some("Review it.\n"));
    assert_eq!(tools_read(&settings), settings_before);
}
