//! Plan 5, task 17: each coding tool reaches an environment's MCP endpoint
//! through its own sign-in and its own MCP client, in the stack's tools
//! containers. A model that calls tools ([`sekisho_testkit::caller`]) makes a
//! real tool list the endpoint's tools for it and call one, and a script
//! stands in for the browser ([`walk`]).
//!
//! `tools-desk` has a credential store, as a person's computer does; `tools`
//! has none, as over SSH or in CI. Ignored by default; run with the stack up:
//!   cargo test -p sekisho-e2e --test tool_mcp -- --ignored --test-threads=1

use std::collections::HashMap;
use std::time::Duration;

use reqwest::StatusCode;
use sekisho_e2e::*;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const GEMINI_KEY: &str = "mock-gemini-key-e2e";
/// The caller models, one for each format a tool's default model speaks.
const CALLER_CLAUDE: &str = "caller-claude";
const CALLER_GPT: &str = "caller-gpt";
const CALLER_GEMINI: &str = "caller-gemini";
const SMALL: &str = "quick-claude-small";
/// The mock servers as agentgateway and Sekisho reach them.
const UPSTREAM: &str = "mock-model:8000";
/// The mock server as a tool in the tools containers reaches it: on the
/// machine's own address, as Sekisho is, since some tools refuse to sign in
/// over plain HTTP anywhere else (Gemini CLI's "OAuth endpoints must use
/// HTTPS unless connecting to localhost").
const ON_THIS_MACHINE: &str = "127.0.0.1:18000";

/// The mock's Anthropic, OpenAI and Gemini providers, with the caller models
/// and the small one under them.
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
        (CALLER_CLAUDE, "tools-anthropic"),
        (SMALL, "tools-anthropic"),
        (CALLER_GPT, "tools-openai"),
        (CALLER_GEMINI, "tools-google"),
    ] {
        ensure(
            "/api/v1/models",
            json!({ "name": model, "provider": provider, "input_price": "3", "output_price": "15" }),
        )
        .await;
    }
}

/// A server entry in Sekisho's format, at the mock's `path`.
fn item(name: &str, path: &str, rest: &str) -> String {
    format!(
        "- apiVersion: sekisho/v1alpha1\n  kind: MCPServer\n  name: {name}\n  \
         remote:\n    url: http://{UPSTREAM}/mcp/{path}\n{rest}"
    )
}

/// A catalog source holding `items`: its name.
async fn source(items: &[String]) -> String {
    let name = unique("tmcp");
    git_commit(&name, &[("servers.yaml", &items.concat())]).await;
    let report = add_source(&name, "catalog", &name).await;
    assert_eq!(report["refused"], json!([]), "{report}");
    name
}

/// A person at a computer, and an environment with the caller models and one
/// server that needs no account of its own.
struct Desk {
    env: String,
    email: String,
    password: String,
    /// The mock server's path: what `/mcp-requests/<path>` lists.
    server: String,
    /// The environment's key, for an install that has no person's session.
    key: String,
}

async fn desk(prefix: &str) -> Desk {
    desk_with(prefix, false).await
}

async fn desk_with(prefix: &str, with_pat: bool) -> Desk {
    providers().await;
    let server = unique("open");
    let mut items = vec![item("open", &server, "  sign_in: none\n")];
    let mut servers = vec!["open"];
    // A second server, `pat`, that needs an account of the person's own: a
    // header they give. In the environment only if asked for.
    if with_pat {
        let path = unique("pat");
        items.push(item(
            "pat",
            &path,
            "  config:\n    - name: Token\n      key: X-Token\n      usage: header\n      \
             sensitive: true\n      required: true\n",
        ));
        servers.push("pat");
    }
    let source = source(&items).await;
    let env = unique(&format!("tm-{prefix}"));
    let (s, body) = admin(
        "PUT",
        &format!("/api/v1/environments/{env}"),
        Some(json!({
            "models": [CALLER_CLAUDE, SMALL, CALLER_GPT, CALLER_GEMINI],
            "default_models": {
                "anthropic": CALLER_CLAUDE, "openai": CALLER_GPT, "gemini": CALLER_GEMINI
            },
            "small_model": SMALL,
            "access_groups": [GROUP],
            "mcp_servers": servers.iter().map(|s| format!("{s}@{source}")).collect::<Vec<_>>(),
        })),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let email = format!("{}@example.com", unique("tm-person"));
    let (_, password) = invite(&admin_token().await, &email, &[GROUP]).await;
    let key = new_key(&env).await.1;
    for format in ["anthropic", "openai", "gemini"] {
        wait_route_at(&env, &key, format).await;
    }
    Desk {
        env,
        email,
        password,
        server,
        key,
    }
}

/// What a person's "yes" to a tool's question about a new folder writes, one
/// tool at a time: run as `e2e-trust <tool> <folder> <environment>` at the
/// desk. A tool that trusts a folder before it uses the folder's MCP servers
/// asks first, and these commands don't.
const TRUST: &str = r#"#!/usr/bin/env node
const fs = require("fs"), path = require("path"), home = require("os").homedir();
const [tool, dir, env] = process.argv.slice(2);
function edit(file, change) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  let t = {};
  try { t = JSON.parse(fs.readFileSync(file, "utf8")); } catch {}
  change(t);
  fs.writeFileSync(file, JSON.stringify(t));
}
if (tool === "claude-code") {
  edit(home + "/.claude.json", (t) => {
    t.projects = t.projects || {};
    t.projects[dir] = { ...(t.projects[dir] || {}), hasTrustDialogAccepted: true,
      enabledMcpjsonServers: ["sekisho-" + env] };
  });
} else if (tool === "pi") {
  edit(home + "/.pi/agent/trust.json", (t) => { t[dir] = true; });
} else if (tool === "gemini-cli") {
  edit(home + "/.gemini/trustedFolders.json", (t) => { t[dir] = "TRUST_FOLDER"; });
} else if (tool === "copilot-cli") {
  edit(home + "/.copilot/config.json", (t) => {
    t.trustedFolders = [...(t.trustedFolders || []), dir];
  });
} else if (tool === "qwen-code") {
  // It keeps an MCP server's tools off the model's list, to be found with its
  // tool_search and called with tool_call, unless the server says
  // alwaysLoadTools.
  edit(dir + "/.qwen/settings.json", (t) => {
    const server = (t.mcpServers || {})["sekisho-" + env];
    if (!server) throw new Error("no server sekisho-" + env + " in " + JSON.stringify(t));
    server.alwaysLoadTools = true;
  });
} else if (tool === "codex") {
  fs.mkdirSync(home + "/.codex", { recursive: true });
  fs.appendFileSync(home + "/.codex/config.toml",
    "\n[projects.\"" + dir + "\"]\ntrust_level = \"trusted\"\n");
}
"#;

impl Desk {
    /// The address this person's tool is sent to.
    fn endpoint(&self) -> String {
        format!("{GATEWAY}/env/{}/mcp", self.env)
    }

    /// `sekisho login --no-browser` at the desk: the link it prints is opened
    /// by the script, as a person would on another machine.
    async fn login(&self) -> Walk {
        let walked = walk(
            DESK,
            &[("SEKISHO_URL", ADMIN)],
            "sekisho login --no-browser",
            &[],
            &self.email,
            &self.password,
            Duration::from_secs(60),
        )
        .await;
        assert_eq!(walked.ran.code, 0, "{}", walked.output());
        walked
    }

    /// `sekisho use` of the environment for `target` in a new project, with
    /// the tool's own sign-in: the project's folder.
    fn use_tool(&self, target: &str) -> String {
        let dir = project_in(DESK, &unique(&format!("tm-{target}")));
        tools_in(
            DESK,
            &[],
            &format!(
                "cd {dir} && sekisho use {} --target {target} --mcp-sign-in tool",
                self.env
            ),
        )
        .ok();
        self.trust(DESK, target, &dir);
        dir
    }

    /// `sekisho use` as a person does it in an SSH session at the desk: the
    /// tool gets the bridge, `sekisho mcp`, since the choice is automatic.
    fn use_over_ssh(&self, target: &str) -> (String, Ran) {
        let dir = project_in(DESK, &unique(&format!("tm-ssh-{target}")));
        let ran = tools_in(
            DESK,
            &[("SSH_CONNECTION", "203.0.113.9 50022 203.0.113.1 22")],
            &format!("cd {dir} && sekisho use {} --target {target}", self.env),
        )
        .ok();
        self.trust(DESK, target, &dir);
        (dir, ran)
    }

    /// `sekisho use` where there is no keyring (`tools`), with the
    /// environment's key, as CI does it. The person signs in later, through
    /// `sekisho run`'s device flow.
    fn use_with_key(&self, target: &str) -> (String, Ran) {
        let dir = project_in("tools", &unique(&format!("tm-key-{target}")));
        let ran = tools_in(
            "tools",
            &[("SEKISHO_KEY", &self.key)],
            &format!("cd {dir} && sekisho use {} --target {target}", self.env),
        )
        .ok();
        self.trust("tools", target, &dir);
        (dir, ran)
    }

    /// What a person's "yes" to the tool's question about the new folder
    /// writes ([`TRUST`]).
    fn trust(&self, service: &str, target: &str, dir: &str) {
        tools_write_in(service, "/home/node/bin/e2e-trust", TRUST);
        tools_in(
            service,
            &[],
            &format!(
                "chmod +x /home/node/bin/e2e-trust && /home/node/bin/e2e-trust {target} {dir} {}",
                self.env
            ),
        )
        .ok();
    }

    /// Their own account at `pat`: the header they give on the page that
    /// Sekisho's link leads to, as a person does in a browser.
    async fn connect_header(&self, value: &str) {
        let api = sign_in(&self.email, &self.password).await.access;
        let body = json!({ "environment": self.env, "server": "pat" });
        let (s, body) = by(&api, "POST", "/api/v1/me/connections", Some(body)).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        let link = Url::parse(body["url"].as_str().unwrap()).unwrap();
        let mut browser = Browser::new();
        let first = browser.get_when_ready(&link).await;
        let arrival = browser
            .through_dex(first, link, &self.email, &self.password, |_| false)
            .await
            .unwrap();
        let Arrival::Page(status, page) = arrival else {
            panic!("pat: no form to give the header on");
        };
        assert_eq!(status, StatusCode::OK, "{page}");
        let action = form_action(&page).expect("the form's action");
        let csrf = hidden(&page, "csrf").expect("the form's token");
        let saved = browser
            .post(&action, &[("csrf", &csrf), ("value", value)])
            .await;
        assert!(saved.status().is_success(), "{}", saved.status());
    }

    /// A person's browser walk of `script` in `dir` at the desk, answering
    /// the tool's questions as `says` has them.
    async fn walk(
        &self,
        dir: &str,
        script: &str,
        says: &[(&str, &str)],
        patience: Duration,
    ) -> Walk {
        self.walk_in(DESK, &[], dir, script, says, patience).await
    }

    /// The same in `service`, with `env` set.
    async fn walk_in(
        &self,
        service: &str,
        env: &[(&str, &str)],
        dir: &str,
        script: &str,
        says: &[(&str, &str)],
        patience: Duration,
    ) -> Walk {
        walk(
            service,
            env,
            &format!("cd {dir} && {script}"),
            says,
            &self.email,
            &self.password,
            patience,
        )
        .await
    }
}

/// What `GET /mcp-requests/<server>` lists: every request that reached the
/// mock server.
async fn upstream_requests(server: &str) -> Vec<Value> {
    http()
        .get(format!("{MOCK}/mcp-requests/{server}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// A marker unique to a run, which the mock reports seeing.
fn marker() -> String {
    format!("e2emark{}", Uuid::new_v4().simple())
}

/// How a tool comes to have a client ID at Sekisho.
#[derive(Debug)]
enum Registers {
    /// One of Sekisho's own, named in the tool's configuration.
    Pre(&'static str),
    /// The address of a client ID metadata document its maker publishes.
    Cimd(&'static str),
    /// Dynamic registration: an ID Sekisho makes for it.
    Dynamic,
}

/// One coding tool, as a person at a desk uses it with an environment's MCP
/// endpoint: the tool's own sign-in, then a run in which its model lists the
/// endpoint's tools and calls one.
struct Case {
    /// The target of `sekisho use`.
    tool: &'static str,
    registers: Registers,
    /// Where the tool's own listener is: its host, its port if fixed, and
    /// what its path starts with.
    redirect: (&'static str, Option<u16>, &'static str),
    /// What the tool asks on a terminal, and what the person types.
    says: &'static [(&'static str, &'static str)],
    /// What is run in the project: `{env}` is the environment, `{call}` the
    /// prompt that makes the caller model call `echo`.
    script: &'static str,
    /// The same with the bridge: no sign-in of the tool's own, and through
    /// `sekisho run` where the tool needs it (with no keyring it is what
    /// signs the person in).
    bridge: &'static str,
    /// What the name of an MCP tool as the model is offered it ends with:
    /// a tool that hides the endpoint's tools behind another one offers that.
    offers: &'static str,
    /// Seconds.
    patience: u64,
}

impl Case {
    /// Whether, with no keyring, the tool's bridge has the person's sign-in
    /// that `sekisho run` makes with a device code. Claude Code isn't started
    /// by `sekisho run`, and Copilot CLI doesn't hand the run's variables to
    /// its servers (docs/cli.md): they have the environment's key instead.
    fn by_device(&self) -> bool {
        !matches!(self.tool, "claude-code" | "copilot-cli")
    }
}

/// A terminal for a tool that wants one for its sign-in, wide enough that it
/// doesn't break the address.
macro_rules! tty {
    ($($command:tt)*) => {
        concat!("script -qec 'stty cols 10000 rows 50; ", $($command)*, "' /dev/null")
    };
}

const CODEX: Case = Case {
    tool: "codex",
    registers: Registers::Cimd("https://chatgpt.com/oauth/codex/client.json"),
    redirect: ("127.0.0.1", None, "/callback"),
    says: &[],
    script: "codex mcp login sekisho-{env}; echo SIGN-IN-EXIT=$?; codex exec --skip-git-repo-check \
             --dangerously-bypass-approvals-and-sandbox --profile sekisho-{env} '{call}'; \
             echo EXEC-EXIT=$?",
    bridge: "sekisho run codex -- exec --skip-git-repo-check \
             --dangerously-bypass-approvals-and-sandbox '{call}'; echo EXEC-EXIT=$?",
    offers: "echo",
    patience: 120,
};

const CLAUDE_CODE: Case = Case {
    tool: "claude-code",
    registers: Registers::Cimd("https://claude.ai/oauth/claude-code-client-metadata"),
    redirect: ("localhost", None, "/callback"),
    says: &[],
    // It reads a terminal on its input to sign in, and defers an MCP server's
    // tools behind a search tool unless told not to.
    script: concat!(
        tty!("claude mcp login sekisho-{env}"),
        "; echo SIGN-IN-EXIT=$?; ENABLE_TOOL_SEARCH=false claude -p '{call}' \
         --allowedTools mcp__sekisho-{env}; echo EXEC-EXIT=$?"
    ),
    // No `sekisho run`: it gets its models' key from `sekisho token` itself.
    bridge: "ENABLE_TOOL_SEARCH=false claude -p '{call}' --allowedTools mcp__sekisho-{env}; \
             echo EXEC-EXIT=$?",
    offers: "echo",
    patience: 120,
};

const GEMINI_CLI: Case = Case {
    tool: "gemini-cli",
    // It ignores the client ID it is configured with.
    registers: Registers::Dynamic,
    redirect: ("localhost", None, "/oauth/callback"),
    // In a run with a prompt it asks first, then signs in.
    says: &[("[Y/n]", "y")],
    script: concat!(
        tty!("sekisho run gemini-cli -- -p \"{call}\" --approval-mode yolo"),
        "; echo EXEC-EXIT=$?"
    ),
    bridge: concat!(
        tty!("sekisho run gemini-cli -- -p \"{call}\" --approval-mode yolo"),
        "; echo EXEC-EXIT=$?"
    ),
    offers: "echo",
    patience: 150,
};

const OPENCODE: Case = Case {
    tool: "opencode",
    registers: Registers::Pre("sekisho-opencode"),
    redirect: ("127.0.0.1", Some(19876), "/mcp/oauth/callback"),
    says: &[],
    script: concat!(
        tty!("opencode mcp auth sekisho-{env}"),
        "; echo SIGN-IN-EXIT=$?; sekisho run opencode -- run '{call}'; echo EXEC-EXIT=$?"
    ),
    bridge: "sekisho run opencode -- run '{call}'; echo EXEC-EXIT=$?",
    offers: "echo",
    patience: 120,
};

const KILO_CLI: Case = Case {
    tool: "kilo-cli",
    registers: Registers::Pre("sekisho-kilo-cli"),
    redirect: ("127.0.0.1", Some(19876), "/mcp/oauth/callback"),
    says: &[],
    script: concat!(
        tty!("kilo mcp auth sekisho-{env}"),
        "; echo SIGN-IN-EXIT=$?; sekisho run kilo-cli -- run '{call}'; echo EXEC-EXIT=$?"
    ),
    bridge: "sekisho run kilo-cli -- run '{call}'; echo EXEC-EXIT=$?",
    offers: "echo",
    patience: 120,
};

const PI: Case = Case {
    tool: "pi",
    registers: Registers::Pre("sekisho-pi"),
    redirect: ("127.0.0.1", None, "/callback"),
    says: &[],
    // Pi offers its model one tool that runs a script, which searches the
    // MCP servers' tools and calls them.
    script: concat!(
        tty!("pi mcp login sekisho-{env}"),
        "; echo SIGN-IN-EXIT=$?; sekisho run pi -- -p '{call}'; echo EXEC-EXIT=$?"
    ),
    bridge: "sekisho run pi -- -p '{call}'; echo EXEC-EXIT=$?",
    offers: "codemode",
    patience: 150,
};

const COPILOT_CLI: Case = Case {
    tool: "copilot-cli",
    registers: Registers::Cimd("https://github.com/copilot/cli/client-metadata.json"),
    redirect: ("127.0.0.1", None, "/"),
    says: &[],
    // It has no sign-in command and none in a run with a prompt: an
    // interactive session starts one by itself, and a later run with a prompt
    // uses what it kept.
    script: r"(sleep 25; printf '\003'; sleep 1; printf '\003'; sleep 3) | timeout 60 script -qec 'stty cols 10000 rows 50; sekisho run copilot-cli --' /dev/null >/dev/null 2>&1; echo SESSION-EXIT=$?; sekisho run copilot-cli -- -p '{call}' --allow-all; echo EXEC-EXIT=$?",
    bridge: "sekisho run copilot-cli -- -p '{call}' --allow-all; echo EXEC-EXIT=$?",
    offers: "echo",
    patience: 150,
};

const QWEN_CODE: Case = Case {
    tool: "qwen-code",
    registers: Registers::Pre("sekisho-qwen-code"),
    redirect: ("localhost", Some(7777), "/oauth/callback"),
    says: &[],
    // A run with a prompt can't sign in. A session asks to trust the
    // project's server first; its /mcp dialog signs in: the server, down to
    // Authenticate (after Reconnect and Disable), Enter.
    script: r"qwen mcp approve sekisho-{env}; (sleep 14; printf '/mcp\r'; sleep 7; printf '\r'; sleep 5; printf '\033[B'; sleep 1; printf '\033[B'; sleep 1; printf '\r'; sleep 25; printf '\003'; sleep 1; printf '\003'; sleep 3) | timeout 90 script -qec 'stty cols 10000 rows 50; sekisho run qwen-code --' /dev/null >/dev/null 2>&1; echo SESSION-EXIT=$?; sekisho run qwen-code -- -p '{call}' --yolo; echo EXEC-EXIT=$?",
    bridge: "qwen mcp approve sekisho-{env}; sekisho run qwen-code -- -p '{call}' --yolo; \
             echo EXEC-EXIT=$?",
    offers: "echo",
    patience: 200,
};

/// What the run shows once the tool has its tools: the model was offered the
/// endpoint's tools as the tool shows them, the server behind the endpoint
/// listed its tools and was called with the model's arguments, and the model
/// was given what it answered.
async fn listed_and_called(d: &Desk, case: &Case, text: &str, out: &str) {
    // The model was offered the endpoint's tools, as the tool shows them...
    let sent = mock_requests().await;
    let mine = sent.iter().filter(|r| {
        r["markers"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x == &json!(text)))
    });
    assert!(
        mine.clone().any(|r| r["tools"].as_array().is_some_and(|t| t
            .iter()
            .any(|n| n.as_str().is_some_and(|n| n.ends_with(case.offers))))),
        "the model's requests offered {:?}\n{out}",
        mine.map(|r| r["tools"].clone()).collect::<Vec<_>>()
    );
    // ...it called the one the prompt named, the server behind the endpoint
    // listed its tools and was called with the model's arguments...
    let upstream = upstream_requests(&d.server).await;
    let bodies: Vec<&str> = upstream.iter().filter_map(|r| r["body"].as_str()).collect();
    assert!(
        bodies.iter().any(|b| b.contains("tools/list")),
        "{bodies:?}\n{out}"
    );
    assert!(
        bodies
            .iter()
            .any(|b| b.contains("tools/call") && b.contains(text)),
        "{bodies:?}\n{out}"
    );
    // ...and the model was given what it answered.
    let said = out.split("The tool said:").nth(1).unwrap_or_default();
    assert!(said.contains(text), "{out}");
}

/// What a mix-up attack gives a tool in place of Sekisho's name (RFC 9207):
/// the authorization server the tool believes it is talking to isn't the one
/// that answered.
const OTHER_ISSUER: &str = "https://other-server.example";

/// The tool's sign-in, with each callback naming another issuer than the one
/// the tool sent the person to. A tool that checks `iss` refuses it and goes
/// no further; one that doesn't signs in. Recorded, not asserted: it is the
/// tool's behavior, and Sekisho puts its name in every callback either way.
async fn issuer_check(case: &Case) {
    let d = desk(&format!("{}-i", case.tool)).await;
    d.login().await;
    let dir = d.use_tool(case.tool);
    let text = marker();
    let prompt = format!("{} {text}", call_prompt("echo", &json!({ "text": text })));
    let script = case
        .script
        .replace("{env}", &d.env)
        .replace("{call}", &prompt);
    let walked = walk_as(
        Some(OTHER_ISSUER),
        DESK,
        &[],
        &format!("cd {dir} && {script}"),
        case.says,
        &d.email,
        &d.password,
        Duration::from_secs(case.patience),
    )
    .await;
    let out = walked.output();
    assert!(
        !walked.callbacks.is_empty(),
        "the tool never sent the person to sign in\n{out}"
    );
    let upstream = upstream_requests(&d.server).await;
    let signed_in = upstream
        .iter()
        .filter_map(|r| r["body"].as_str())
        .any(|b| b.contains("tools/call") && b.contains(&text));
    let answered: Vec<&str> = walked.callbacks.iter().map(|(_, a)| a.trim()).collect();
    println!(
        "RECORD {}: iss: a callback naming another issuer was {} (its listener answered {answered:?})",
        case.tool,
        if signed_in {
            "ACCEPTED, the tool signed in: it does not check iss"
        } else {
            "refused: the tool checks iss"
        }
    );
}

/// The tool signs in through its own flow (the script a person's browser),
/// lists the endpoint's tools for its model and calls one that the model
/// chose, and the server behind the endpoint is called with what the model
/// sent.
async fn proves(case: &Case) {
    let d = desk(case.tool).await;
    d.login().await;
    let dir = d.use_tool(case.tool);
    let text = marker();
    let prompt = format!("{} {text}", call_prompt("echo", &json!({ "text": text })));
    let script = case
        .script
        .replace("{env}", &d.env)
        .replace("{call}", &prompt);
    let walked = d
        .walk(&dir, &script, case.says, Duration::from_secs(case.patience))
        .await;
    let out = walked.output();

    // The tool sent the person to Sekisho, for this endpoint and no other.
    let first = walked
        .sent_to
        .first()
        .unwrap_or_else(|| panic!("no sign-in\n{out}"));
    let asked: HashMap<String, String> = first.query_pairs().into_owned().collect();
    let client = asked["client_id"].as_str();
    match &case.registers {
        Registers::Pre(id) => assert_eq!(client, *id, "{out}"),
        Registers::Cimd(url) => assert_eq!(client, *url, "{out}"),
        Registers::Dynamic => assert!(!client.starts_with("sekisho-"), "{client}\n{out}"),
    }
    assert_eq!(asked["resource"], d.endpoint(), "{out}");
    assert_eq!(asked["response_type"], "code", "{out}");
    assert_eq!(asked["code_challenge_method"], "S256", "{out}");
    let back = Url::parse(&asked["redirect_uri"]).unwrap();
    let (host, port, path) = case.redirect;
    assert_eq!(back.scheme(), "http", "{back}");
    assert_eq!(back.host_str(), Some(host), "{back}\n{out}");
    assert!(port.is_none_or(|p| back.port() == Some(p)), "{back}\n{out}");
    assert!(back.path().starts_with(path), "{back}\n{out}");
    // The tool's own listener took the callback, with the code and Sekisho's
    // name as the issuer (RFC 9207).
    assert!(!walked.callbacks.is_empty(), "{out}");
    for (callback, answered) in &walked.callbacks {
        assert_eq!(answered.trim(), "200", "{callback}\n{out}");
        let query: HashMap<String, String> = callback.query_pairs().into_owned().collect();
        assert!(
            query.contains_key("code") && query.contains_key("iss"),
            "{callback}"
        );
    }

    listed_and_called(&d, case, &text, &out).await;
    println!(
        "RECORD {}: {:?}, client_id {client}, redirect {back}, callback carried iss",
        case.tool, case.registers
    );
}

/// Over SSH, a tool starts the bridge, `sekisho mcp`, as a local MCP server:
/// no browser on this machine, no sign-in of the tool's own and no port
/// forwarded back. `keyring`: at a desk, signed in with `sekisho login
/// --no-browser`, with `use` run in an SSH session; otherwise where nothing
/// keeps a session (the `tools` container), `use` run with the environment's
/// key and the person signed in by `sekisho run`'s device code.
async fn proves_over_ssh(case: &Case, keyring: bool) {
    let d = desk(&format!(
        "{}-{}",
        case.tool,
        if keyring { "s" } else { "k" }
    ))
    .await;
    let (dir, used) = if keyring {
        d.login().await;
        d.use_over_ssh(case.tool)
    } else {
        d.use_with_key(case.tool)
    };
    assert!(used.output().contains("sekisho mcp"), "{}", used.output());
    let text = marker();
    let prompt = format!("{} {text}", call_prompt("echo", &json!({ "text": text })));
    let script = case
        .bridge
        .replace("{env}", &d.env)
        .replace("{call}", &prompt);
    // Without a keyring the person's sign-in is `sekisho run`'s device code,
    // and for a tool that can't have it, the environment's key.
    let device = !keyring && case.by_device();
    let (service, env) = match (keyring, device) {
        (true, _) => (DESK, vec![]),
        (false, true) => ("tools", vec![("SEKISHO_URL", ADMIN)]),
        (false, false) => (
            "tools",
            vec![("SEKISHO_URL", ADMIN), ("SEKISHO_KEY", d.key.as_str())],
        ),
    };
    let walked = d
        .walk_in(
            service,
            &env,
            &dir,
            &script,
            case.says,
            Duration::from_secs(case.patience),
        )
        .await;
    let out = walked.output();
    assert!(
        walked.sent_to.is_empty(),
        "the tool sent the person nowhere\n{out}"
    );
    assert_eq!(
        walked.codes.len(),
        usize::from(device),
        "device codes\n{out}"
    );
    listed_and_called(&d, case, &text, &out).await;
    println!("RECORD {}: bridge, keyring {keyring}", case.tool);
}

/// A server the person connects while the tool is in a session: the model
/// calls a slow tool, the person connects their account at `pat` while it
/// runs, and the model's next call is to a tool `pat` has. The bridge starts
/// the gateway's session again and tells the tool its list changed; whether
/// the tool lists again then, or needs a restart, is what is recorded.
async fn proves_mid_session(case: &Case) {
    let d = desk_with(&format!("{}-m", case.tool), true).await;
    d.login().await;
    let (dir, used) = d.use_over_ssh(case.tool);
    assert!(used.output().contains("sekisho mcp"), "{}", used.output());
    let secret = marker();
    let prompt = format!(
        "{} {} {secret}",
        call_prompt("slow", &json!({ "steps": 4 })),
        then_prompt("pat_whoami", &json!({}))
    );
    let script = case
        .bridge
        .replace("{env}", &d.env)
        .replace("{call}", &prompt);
    let walking = d.walk(&dir, &script, case.says, Duration::from_secs(case.patience));
    // The person connects once the slow call is running.
    let connecting = async {
        let start = std::time::Instant::now();
        loop {
            let seen = upstream_requests(&d.server).await;
            let slow = seen
                .iter()
                .filter_map(|r| r["body"].as_str())
                .any(|b| b.contains("tools/call") && b.contains("\"slow\""));
            if slow {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(case.patience),
                "the slow tool was never called"
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        d.connect_header(&secret).await;
    };
    let (walked, ()) = tokio::join!(walking, connecting);
    let out = walked.output();
    let said = out.split("The tool said:").nth(1).unwrap_or_default();
    if said.contains(&secret) {
        println!(
            "RECORD {}: a server connected mid-session shows its tools with no restart",
            case.tool
        );
        return;
    }
    // Not shown in this session: a new run of the tool has them, so the
    // connection stands and the tool's list was the limit.
    println!(
        "RECORD {}: a server connected mid-session needs a restart of the tool\n{out}",
        case.tool
    );
    let again = format!("{} {secret}", call_prompt("pat_whoami", &json!({})));
    let script = case
        .bridge
        .replace("{env}", &d.env)
        .replace("{call}", &again);
    let walked = d
        .walk(&dir, &script, case.says, Duration::from_secs(case.patience))
        .await;
    let out = walked.output();
    let said = out.split("The tool said:").nth(1).unwrap_or_default();
    assert!(
        said.contains(&secret),
        "a new run has no tools of `pat` either\n{out}"
    );
}

/// What the mock's authorization server was asked for, in order: each
/// authorization's client, redirect address, scope and resource.
async fn authorizations() -> Vec<Value> {
    http()
        .get(format!("{MOCK}/upstream-oauth/log"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// Lets the mock's authorization server take a client it has not registered
/// (a tool's own ID, or its maker's, which the mock can't read) at the
/// machine's own address.
async fn loose_clients(on: bool) {
    http()
        .post(format!("{MOCK}/upstream-oauth/control"))
        .json(&json!({ "looseClients": on }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
}

/// How a tool answers a server's 403 `insufficient_scope`: with no help of
/// Sekisho's, since D262 keeps a server's refusal from the tool. The tool is
/// pointed straight at a mock server that wants scopes `a` and `b`, and
/// whose 401 names none, so a tool's first sign-in can't have them. The
/// server's refusal then names them. A tool that handles it asks the
/// authorization server again, for `a` and `b`, and its call works.
/// Recorded, not asserted: it is the tool's behavior (the evidence for
/// revisiting D262). What is asserted is that the tool reached the mock's
/// sign-in at all, or there is nothing to record.
async fn step_up(case: &Case) {
    let d = desk(&format!("{}-u", case.tool)).await;
    d.login().await;
    let dir = d.use_tool(case.tool);
    let upstream = unique("scope");
    let server = format!("http://{ON_THIS_MACHINE}/mcp/{upstream}/auth-oauth/scope-a.b");
    let patched = tools_in(
        DESK,
        &[],
        &format!(
            "cd {dir} && grep -rl --exclude-dir=.git '/env/{env}/mcp' . | \
             xargs sed -i 's#http://[^\"[:space:]]*/env/{env}/mcp#{server}#g'; \
             grep -rl --exclude-dir=.git '{upstream}' .",
            env = d.env
        ),
    );
    assert!(
        patched.stdout.contains('/'),
        "no file of the tool's holds the endpoint's address\n{}",
        patched.output()
    );
    loose_clients(true).await;
    let before = authorizations().await.len();
    let text = marker();
    let prompt = format!("{} {text}", call_prompt("echo", &json!({ "text": text })));
    let script = case
        .script
        .replace("{env}", &d.env)
        .replace("{call}", &prompt);
    let walked = walk_upstream(
        DESK,
        &[],
        &format!("cd {dir} && {script}"),
        case.says,
        Duration::from_secs(case.patience),
    )
    .await;
    let asked = authorizations().await.split_off(before);
    loose_clients(false).await;
    let out = walked.output();
    assert!(
        !asked.is_empty(),
        "the tool never reached the sign-in\n{out}"
    );

    let scopes: Vec<&str> = asked
        .iter()
        .map(|a| a["scope"].as_str().unwrap_or_default())
        .collect();
    let wants = |scope: &str| {
        scope.split_whitespace().any(|s| s == "a") && scope.split_whitespace().any(|s| s == "b")
    };
    let stepped_up = scopes.iter().any(|s| wants(s));
    let worked = out
        .split("The tool said:")
        .nth(1)
        .is_some_and(|said| said.contains(&text));
    let requests = upstream_requests(&upstream).await;
    let with_token = requests
        .iter()
        .filter(|r| r["headers"].get("authorization").is_some())
        .count();
    // The server's own log of what it turned away: the tool was told.
    let told = requests.iter().filter(|r| r["refused"] == 403).count();
    println!("{out}");
    println!(
        "RECORD {}: asked for access {} time(s), scopes {scopes:?}; {}; its call {}; \
         {with_token} requests came with a token, {told} refused with 403 insufficient_scope",
        case.tool,
        asked.len(),
        if stepped_up {
            "STEPPED UP to a and b"
        } else {
            "did NOT ask for a and b"
        },
        if worked { "worked" } else { "did not work" },
    );
}

/// The runs of one tool.
macro_rules! tool_tests {
    ($module:ident, $case:expr) => {
        mod $module {
            use super::*;

            #[tokio::test]
            #[ignore]
            async fn signs_in_lists_and_calls() {
                proves(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn starts_the_bridge_over_ssh() {
                proves_over_ssh(&$case, true).await;
            }

            #[tokio::test]
            #[ignore]
            async fn starts_the_bridge_with_no_keyring() {
                proves_over_ssh(&$case, false).await;
            }

            #[tokio::test]
            #[ignore]
            async fn records_the_issuer_check() {
                issuer_check(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn connects_a_server_mid_session() {
                proves_mid_session(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn records_the_scope_step_up() {
                step_up(&$case).await;
            }
        }
    };
}

tool_tests!(codex, CODEX);
tool_tests!(claude_code, CLAUDE_CODE);
tool_tests!(gemini_cli, GEMINI_CLI);
tool_tests!(opencode, OPENCODE);
tool_tests!(kilo_cli, KILO_CLI);
tool_tests!(pi, PI);
tool_tests!(copilot_cli, COPILOT_CLI);
tool_tests!(qwen_code, QWEN_CODE);

/// Not a test: a way to look at one tool's walk by hand. `SPIKE_TOOL` is the
/// `use` target, `SPIKE_SCRIPT` what to run in the project.
#[tokio::test]
#[ignore]
async fn spike() {
    // `$HOME/spike.json`: {"tool": "codex", "script": "codex mcp login x"}.
    let Ok(text) =
        std::fs::read_to_string(format!("{}/spike.json", std::env::var("HOME").unwrap()))
    else {
        return;
    };
    let spike: Value = serde_json::from_str(&text).unwrap();
    let target = spike["tool"].as_str().unwrap().to_owned();
    let script = spike["script"].as_str().unwrap_or("true").to_owned();
    let d = desk("spike").await;
    let script = script
        .replace("{env}", &d.env)
        .replace("{endpoint}", &d.endpoint())
        .replace(
            "{call}",
            &call_prompt("echo", &json!({ "text": "e2e-first-text" })),
        );
    let login = d.login().await;
    println!("login: {}", login.output());
    let dir = d.use_tool(&target);
    println!("dir {dir}  env {}  server {}", d.env, d.server);
    println!(
        "{}",
        tools_in(DESK, &[], &format!("cd {dir} && find . -maxdepth 3 -type f -not -path './.git/*' | head -20; for f in .mcp.json .codex/config.toml .gemini/settings.json .qwen/settings.json .opencode/opencode.json .kilo/kilo.json .pi/mcp.json; do [ -f $f ] && echo \"== $f\" && cat $f; done")).output()
    );
    let says: Vec<(String, String)> = spike["says"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|p| {
            (
                p[0].as_str().unwrap().to_owned(),
                p[1].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let says: Vec<(&str, &str)> = says.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let walked = d.walk(&dir, &script, &says, Duration::from_secs(120)).await;
    println!("{}", walked.output());
    let seen = mock_requests().await;
    for r in seen.iter().rev().take(8) {
        println!(
            "mock saw {} {} tools={}",
            r["method"], r["path"], r["tools"]
        );
    }
    for r in upstream_requests(&d.server).await {
        println!(
            "upstream {} {} {} {} auth={} ua={}",
            r["method"],
            r["path"],
            r["headers"]["mcp-method"],
            r["headers"]["mcp-name"],
            r["headers"].get("authorization").is_some(),
            r["headers"]["user-agent"]
        );
    }
    let _ = marker();
}
