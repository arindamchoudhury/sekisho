//! Plan 5, task 17: each coding tool reaches an environment's MCP endpoint
//! through its own sign-in and its own MCP client, in the stack's tools
//! containers. A model that calls tools ([`sekisho_testkit::caller`]) makes a
//! real tool list the endpoint's tools for it and call one, and a script
//! stands in for the browser ([`walk`]).
//!
//! `tools-desk` has a credential store, as a person's computer does; `tools`
//! has none, as over SSH or in CI. Ignored by default; run with the stack up:
//!   cargo test -p sekisho-e2e --test tool_mcp -- --ignored --test-threads=1

use std::collections::{BTreeSet, HashMap};
use std::time::{Duration, Instant};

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
    /// The mock path of `pat`, and the mock agent's name, where there are.
    pat: String,
    agent: String,
    /// The environment's key, for an install that has no person's session.
    key: String,
}

/// What an environment has besides the caller models and `open`.
#[derive(Default)]
struct Extra {
    /// Its name, if the test needs a particular one.
    env: Option<String>,
    /// No `open` server.
    no_open: bool,
    /// A server, `pat`, that needs an account of the person's own: a header
    /// they give.
    pat: bool,
    /// More servers: each one's name and catalog entry.
    servers: Vec<(String, String)>,
    /// A mock A2A agent, listed under this name.
    agent: Option<String>,
}

async fn desk(prefix: &str) -> Desk {
    desk_of(prefix, Extra::default()).await
}

async fn desk_of(prefix: &str, extra: Extra) -> Desk {
    providers().await;
    let server = unique("open");
    let pat = unique("pat");
    let agent = unique("helper");
    let mut servers = Vec::new();
    if !extra.no_open {
        servers.push((
            "open".to_owned(),
            item("open", &server, "  sign_in: none\n"),
        ));
    }
    if extra.pat {
        let entry = item(
            "pat",
            &pat,
            "  config:\n    - name: Token\n      key: X-Token\n      usage: header\n      \
             sensitive: true\n      required: true\n",
        );
        servers.push(("pat".to_owned(), entry));
    }
    servers.extend(extra.servers);
    let (names, items): (Vec<String>, Vec<String>) = servers.into_iter().unzip();
    let source = source(&items).await;
    let env = extra.env.unwrap_or_else(|| unique(&format!("tm-{prefix}")));
    let mut agents = Vec::new();
    if let Some(name) = &extra.agent {
        let url = format!("{MOCK_INTERNAL}/a2a/{agent}");
        let mut card = agent_card(&url);
        card["description"] = json!("The agent askme");
        set_card(&agent, card).await;
        let of_agents = unique("tmcpa");
        let entry = format!(
            "apiVersion: sekisho/v1alpha1\nkind: A2AAgent\nname: {name}\n\
             description: The helper agent.\nurl: {url}\ncaller_identity: false\n"
        );
        git_commit(&of_agents, &[("agent.yaml", &entry)]).await;
        let report = add_source(&of_agents, "catalog", &of_agents).await;
        assert_eq!(report["refused"], json!([]), "{report}");
        agents.push(format!("{name}@{of_agents}"));
    }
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
            "mcp_servers": names.iter().map(|s| format!("{s}@{source}")).collect::<Vec<_>>(),
            "a2a_agents": agents,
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
        pat,
        agent,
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

/// Qwen Code's sign-in, which only its `/mcp` dialog has: a session in which
/// each key is typed a moment after the screen shows what it answers, so a
/// slow machine only takes longer, up to the script's time limit. A text is
/// looked for in what was drawn since the last key. If one never comes,
/// `timeout` ends the session, and what was awaited is told with the end of
/// the screen, without its addresses: the walk would take a cut one for a
/// sign-in.
const QWEN_SIGN_IN: &str = r#"#!/usr/bin/env node
const { spawn } = require("child_process");
const steps = [
  [/Type your message/, "/mcp\r"],
  // The server, the only one listed.
  [/needs authenti/, "\r"],
  // Its actions: Reconnect, Disable, Authenticate.
  [/› Reconnect/, "\x1b[B"],
  [/› Disable/, "\x1b[B"],
  [/› Authenticate/, "\r"],
  // Then out: the second of two quick Ctrl+C ends it, and a busy screen can
  // miss one, so they go on until it has ended. A sign-in that fails shows
  // its error instead, which is told when the time is up.
  [/Authentication successful/, "\x03"],
];
const child = spawn("script",
  ["-qec", "stty cols 10000 rows 50; sekisho run qwen-code --", "/dev/null"],
  { stdio: ["pipe", "pipe", "ignore"] });
let drawn = "", typing = false;
const plain = () => drawn
  .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?<>=]*[ -\/]*[@-~]|\x1b./g, "");
child.stdin.on("error", () => {});
child.stdout.setEncoding("utf8");
child.stdout.on("data", (text) => {
  drawn += text;
  if (typing || !steps.length || !steps[0][0].test(plain())) return;
  typing = true;
  // A moment for the dialog that was just drawn to listen for keys.
  setTimeout(() => {
    drawn = "";
    typing = false;
    child.stdin.write(steps.shift()[1]);
    if (!steps.length) setInterval(() => child.stdin.write("\x03"), 500);
  }, 300);
});
const tell = () => {
  if (steps.length) {
    // Without the long borders and blanks of so wide a screen.
    console.log("QWEN never showed " + steps[0][0] + "; the screen ended with:\n"
      + plain().replace(/https?:\S*/g, "<address>").replace(/([─ ])\1+/g, "$1").slice(-2000));
  }
};
process.on("SIGTERM", () => { tell(); child.kill(); process.exit(124); });
child.on("exit", (code) => { tell(); process.exit(steps.length ? 1 : code ?? 1); });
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
    /// writes ([`TRUST`]). Also puts [`QWEN_SIGN_IN`] at the desk, for Qwen
    /// Code's script.
    fn trust(&self, service: &str, target: &str, dir: &str) {
        tools_write_in(service, "/home/node/bin/e2e-trust", TRUST);
        tools_write_in(service, "/home/node/bin/e2e-qwen-sign-in", QWEN_SIGN_IN);
        tools_in(
            service,
            &[],
            &format!(
                "chmod +x /home/node/bin/e2e-* && /home/node/bin/e2e-trust {target} {dir} {}",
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

    /// Their connection to `pat`, as Sekisho tells it to them.
    async fn connection_to_pat(&self) -> Value {
        let api = sign_in(&self.email, &self.password).await.access;
        let (s, list) = by(&api, "GET", "/api/v1/me/connections", None).await;
        assert_eq!(s, StatusCode::OK, "{list}");
        list.as_array()
            .unwrap()
            .iter()
            .find(|c| c["server"] == "pat")
            .unwrap_or_else(|| panic!("no connection to pat: {list}"))
            .clone()
    }

    /// Their own account at `server`'s authorization server, from Sekisho's
    /// link, as a person does in a browser.
    async fn connect_account(&self, server: &str) {
        let api = sign_in(&self.email, &self.password).await.access;
        let body = json!({ "environment": self.env, "server": server });
        let (s, body) = by(&api, "POST", "/api/v1/me/connections", Some(body)).await;
        assert_eq!(s, StatusCode::OK, "{body}");
        let link = Url::parse(body["url"].as_str().unwrap()).unwrap();
        let (status, page) = connect_upstream(&self.email, &self.password, link, UPSTREAM).await;
        assert_eq!(status, StatusCode::OK, "{page}");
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
    // uses what it kept. That run connects without it first, and refuses a
    // call made before it has connected again, so the model waits, as a real
    // one does.
    script: r"(sleep 25; printf '\003'; sleep 1; printf '\003'; sleep 3) | timeout 60 script -qec 'stty cols 10000 rows 50; sekisho run copilot-cli --' /dev/null >/dev/null 2>&1; echo SESSION-EXIT=$?; sekisho run copilot-cli -- -p '{call} E2EWAIT:3000' --allow-all; echo EXEC-EXIT=$?",
    bridge: "sekisho run copilot-cli -- -p '{call}' --allow-all; echo EXEC-EXIT=$?",
    offers: "echo",
    patience: 150,
};

const QWEN_CODE: Case = Case {
    tool: "qwen-code",
    registers: Registers::Pre("sekisho-qwen-code"),
    redirect: ("localhost", Some(7777), "/oauth/callback"),
    says: &[],
    // A run with a prompt can't sign in: a session does, in its /mcp dialog
    // ([`QWEN_SIGN_IN`]).
    script: "qwen mcp approve sekisho-{env}; timeout 120 e2e-qwen-sign-in; echo SESSION-EXIT=$?; \
             sekisho run qwen-code -- -p '{call}' --yolo; echo EXEC-EXIT=$?",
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
    println!(
        "RECORD {}: called in MCP {:?}",
        case.tool,
        versions(&d.server).await
    );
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
    let d = desk_of(&format!("{}-m", case.tool), with_pat()).await;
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
    let connection = d.connection_to_pat().await;
    assert_eq!(connection["needs_sign_in"], false, "{connection}");
    // Copilot CLI can offer its model a list without `pat` in the first
    // request of a run, so the model waits, calls a tool of `open`, and only
    // its next request has to offer `pat`'s.
    let text = marker();
    let again = format!(
        "{} {} E2EWAIT:3000 {text}",
        call_prompt("echo", &json!({ "text": text })),
        then_prompt("pat_whoami", &json!({}))
    );
    let script = case
        .bridge
        .replace("{env}", &d.env)
        .replace("{call}", &again);
    let walked = d
        .walk(&dir, &script, case.says, Duration::from_secs(case.patience))
        .await;
    let out = walked.output();
    let said = out.split("The tool said:").nth(1).unwrap_or_default();
    if !said.contains(&secret) {
        // Which it was: a list the tool kept, or a connection that is gone.
        let offered: Vec<_> = model_requests(&text)
            .await
            .into_iter()
            .map(|r| offered_names(&[r]))
            .collect();
        panic!(
            "a new run has no tools of `pat` either\n{out}\n--- the connection\n{}\n\
             --- offered in each request\n{offered:#?}",
            d.connection_to_pat().await
        );
    }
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

// --- What each tool does with the environment (Task 17's per-tool rows) ---

fn with_pat() -> Extra {
    Extra {
        pat: true,
        ..Extra::default()
    }
}

fn with_agent(name: &str) -> Extra {
    Extra {
        agent: Some(name.to_owned()),
        ..Extra::default()
    }
}

/// The MCP versions the tool calls at the mock server `path` came in: the
/// gateway speaks to a server in the version the tool speaks to it.
async fn versions(path: &str) -> BTreeSet<String> {
    upstream_requests(path)
        .await
        .iter()
        .filter(|r| r["body"].as_str().is_some_and(|b| b.contains("tools/call")))
        .filter_map(|r| r["headers"]["mcp-protocol-version"].as_str())
        .map(str::to_owned)
        .collect()
}

/// What the model was told the last tool it called said. A model whose tool
/// isn't offered says so instead, so this is then empty.
fn said(out: &str) -> &str {
    let after = out.split("The tool said:").nth(1).unwrap_or_default();
    after
        .split("\nEXEC-EXIT=")
        .next()
        .unwrap_or_default()
        .trim()
}

/// The model's requests that held `text`.
async fn model_requests(text: &str) -> Vec<Value> {
    let of_this = |r: &Value| {
        r["markers"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x == &json!(text)))
    };
    mock_requests().await.into_iter().filter(of_this).collect()
}

/// The names of the tools those requests offered the model.
fn offered_names(requests: &[Value]) -> BTreeSet<String> {
    requests
        .iter()
        .flat_map(|r| r["tools"].as_array().cloned().unwrap_or_default())
        .filter_map(|n| n.as_str().map(str::to_owned))
        .collect()
}

/// A key of the person's for `env`: its ID and token.
async fn person_key(api: &str, env: &str, personal_connections: bool) -> (String, String) {
    let body = json!({
        "environment": env, "name": unique("key"),
        "personal_connections": personal_connections,
        "expires_at": in_a_month()
    });
    let (s, body) = by(api, "POST", "/api/v1/me/keys", Some(body)).await;
    assert_eq!(s, StatusCode::CREATED, "{body}");
    (
        body["id"].as_str().unwrap().to_owned(),
        body["token"].as_str().unwrap().to_owned(),
    )
}

impl Desk {
    /// One run of the tool in `dir` with `prompt`, its MCP servers reached
    /// through the bridge.
    async fn ask_tool(&self, case: &Case, dir: &str, prompt: &str) -> Walk {
        let script = case
            .bridge
            .replace("{env}", &self.env)
            .replace("{call}", prompt);
        self.walk(dir, &script, case.says, Duration::from_secs(case.patience))
            .await
    }

    /// The same where there is no keyring, with `key` as `SEKISHO_KEY`.
    async fn ask_with_key(&self, case: &Case, dir: &str, key: &str, prompt: &str) -> Walk {
        let script = case
            .bridge
            .replace("{env}", &self.env)
            .replace("{call}", prompt);
        self.walk_in(
            "tools",
            &[("SEKISHO_URL", ADMIN), ("SEKISHO_KEY", key)],
            dir,
            &script,
            case.says,
            Duration::from_secs(case.patience),
        )
        .await
    }

    /// `sekisho use` over SSH, after signing in.
    async fn at_the_desk(&self, case: &Case) -> String {
        self.login().await;
        let (dir, used) = self.use_over_ssh(case.tool);
        assert!(used.output().contains("sekisho mcp"), "{}", used.output());
        dir
    }
}

/// D249, D276: in a tool set up with `SEKISHO_KEY`, a key without
/// `personal_connections` reaches only what needs no account; with it, the
/// key acts as its owner, until the account is disconnected or the key
/// revoked.
async fn proves_keys(case: &Case) {
    let d = desk_of(&format!("{}-p", case.tool), with_pat()).await;
    let secret = marker();
    d.connect_header(&secret).await;
    let api = sign_in(&d.email, &d.password).await.access;
    let (_, plain) = person_key(&api, &d.env, false).await;
    let (own_id, own) = person_key(&api, &d.env, true).await;
    let (dir, used) = d.use_with_key(case.tool);
    assert!(used.output().contains("sekisho mcp"), "{}", used.output());
    let prompt = |text: &str| {
        format!(
            "{} {} {text}",
            call_prompt("echo", &json!({ "text": text })),
            then_prompt("pat_whoami", &json!({}))
        )
    };
    let echoed = async |text: &str| {
        upstream_requests(&d.server)
            .await
            .iter()
            .filter_map(|r| r["body"].as_str())
            .any(|b| b.contains("tools/call") && b.contains(text))
    };
    let at_pat = async || upstream_requests(&d.pat).await.len();
    // What `pat` was sent after its first `seen` requests that was the
    // person's: their header, or a tool call. Sekisho also asks it on its
    // own, with no credential, whether it signs people in (D261).
    let used = async |seen: usize| -> Vec<Value> {
        upstream_requests(&d.pat)
            .await
            .into_iter()
            .skip(seen)
            .filter(|r| {
                r["headers"].get("x-token").is_some()
                    || r["body"].as_str().is_some_and(|b| b.contains("tools/call"))
            })
            .collect()
    };

    // Without the option: the server that needs nothing, and not `pat`.
    let (before, text) = (at_pat().await, marker());
    let out = d
        .ask_with_key(case, &dir, &plain, &prompt(&text))
        .await
        .output();
    assert!(echoed(&text).await, "{out}");
    assert!(!out.contains(&secret), "{out}");
    let sent = used(before).await;
    assert!(
        sent.is_empty(),
        "a key with no accounts used pat: {sent:?}\n{out}"
    );

    // With it: as the person.
    let (before, text) = (at_pat().await, marker());
    let out = d
        .ask_with_key(case, &dir, &own, &prompt(&text))
        .await
        .output();
    assert!(said(&out).contains(&secret), "{out}");
    assert!(!used(before).await.is_empty(), "{out}");

    // The account disconnected: the same key no longer reaches it.
    let id = d.connection_to_pat().await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (s, body) = by(
        &api,
        "DELETE",
        &format!("/api/v1/me/connections/{id}"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{body}");
    let (before, text) = (at_pat().await, marker());
    let out = d
        .ask_with_key(case, &dir, &own, &prompt(&text))
        .await
        .output();
    assert!(echoed(&text).await, "{out}");
    assert!(!out.contains(&secret), "{out}");
    let sent = used(before).await;
    assert!(
        sent.is_empty(),
        "a disconnected account was used: {sent:?}\n{out}"
    );

    // The key revoked: nothing of the environment's is reached with it.
    let (s, body) = by(
        &api,
        "POST",
        &format!("/api/v1/me/keys/{own_id}/revoke"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{body}");
    let (before, text) = (at_pat().await, marker());
    let out = d
        .ask_with_key(case, &dir, &own, &prompt(&text))
        .await
        .output();
    assert!(!echoed(&text).await, "{out}");
    assert!(!out.contains(&secret), "{out}");
    let sent = used(before).await;
    assert!(sent.is_empty(), "a revoked key used pat: {sent:?}\n{out}");
    println!("RECORD {}: keys as D249 says", case.tool);
}

/// Section 9.8: the tool lists the environment's agent as a tool, asks it,
/// and its model gets the answer.
async fn proves_an_agent(case: &Case) {
    let d = desk_of(&format!("{}-a", case.tool), with_agent("helper")).await;
    let dir = d.at_the_desk(case).await;
    let text = marker();
    let message = json!({ "message": format!("done:{text}") });
    let prompt = format!("{} {text}", call_prompt("ask_helper", &message));
    let out = d.ask_tool(case, &dir, &prompt).await.output();
    let received = agent_received(&d.agent, &text).await;
    assert_eq!(received, 1, "the agent was asked {received} times\n{out}");
    assert!(said(&out).contains(&text), "{out}");
    let names = offered_names(&model_requests(&text).await);
    println!(
        "RECORD {}: asked the agent; offered {:?}",
        case.tool,
        names
            .iter()
            .filter(|n| n.contains("sekisho"))
            .collect::<Vec<_>>()
    );
}

/// How many messages holding `text` reached the mock agent.
async fn agent_received(agent: &str, text: &str) -> usize {
    let requests: Vec<Value> = http()
        .get(format!("{MOCK}/a2a-requests/{agent}"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    requests
        .iter()
        .filter(|r| {
            let body = r["body"].to_string();
            body.contains(text) && body.contains("Send")
        })
        .count()
}

/// D289: a server ends the person's token and tells nobody. The tool's next
/// session leads to `connect`, which names the server and gives a link.
async fn proves_a_revoked_token(case: &Case) {
    let path = unique("gh");
    let entry = item(
        "github",
        &format!("{path}/auth-oauth"),
        "  sign_in: oauth\n",
    );
    let extra = Extra {
        servers: vec![("github".to_owned(), entry)],
        ..Extra::default()
    };
    let d = desk_of(&format!("{}-r", case.tool), extra).await;
    let dir = d.at_the_desk(case).await;
    d.connect_account("github").await;
    http()
        .post(format!("{MOCK}/upstream-oauth/control"))
        .json(&json!({ "revokeAll": true }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    // A 401 within 30 s of connecting says nothing about the token (D312).
    tokio::time::sleep(Duration::from_secs(32)).await;

    let since = Instant::now();
    let mut runs = Vec::new();
    for _ in 0..3 {
        let text = marker();
        let prompt = format!(
            "{} {text}",
            call_prompt("sekisho_connect", &json!({ "server": "github" }))
        );
        let out = d.ask_tool(case, &dir, &prompt).await.output();
        let answer = said(&out).to_owned();
        if answer.contains("github") && answer.contains("http") {
            assert!(
                !answer.contains("Bearer") && !answer.contains("401"),
                "{answer}"
            );
            println!(
                "RECORD {}: a revoked server token shows as connect on run {} of the tool, \
                 {:?} after the first began",
                case.tool,
                runs.len() + 1,
                since.elapsed()
            );
            return;
        }
        runs.push(out);
    }
    panic!(
        "{}: no link to connect github after 3 runs\n{}",
        case.tool,
        runs.join("\n====\n")
    );
}

/// D291: a server's page to open never shows in the tool, however the server
/// asks; a question in a form reaches the tools that answer one.
async fn proves_elicitation(case: &Case) {
    let d = desk(&format!("{}-e", case.tool)).await;
    let dir = d.at_the_desk(case).await;
    for mode in ["url", "url-error", "form"] {
        let text = marker();
        let prompt = format!(
            "{} {text}",
            call_prompt("open_ask", &json!({ "mode": mode }))
        );
        let out = d.ask_tool(case, &dir, &prompt).await.output();
        let asked = upstream_requests(&d.server).await.iter().any(|r| {
            r["body"].as_str().is_some_and(|b| {
                b.contains("tools/call") && b.contains(&format!("\"mode\":\"{mode}\""))
            })
        });
        assert!(asked, "{mode}: the server was never asked\n{out}");
        if mode != "form" {
            assert!(!out.contains("example.com/connect"), "{mode}: {out}");
            assert!(!out.contains("-32042"), "{mode}: {out}");
        }
        println!(
            "RECORD {}: elicitation {mode}: the tool said {:?}",
            case.tool,
            said(&out)
        );
    }
}

/// D296, D297: a kept server's instructions reach the model in the tools that
/// load them, and a dropped server's never do. The kept server speaks only
/// 2025-11-25, so the tool also meets an old server here.
async fn proves_instructions(case: &Case) {
    let (keep, dropped) = (marker(), marker());
    let extra = Extra {
        servers: vec![
            (
                "keep".to_owned(),
                item(
                    "keep",
                    &format!("{keep}/era-old"),
                    "  sign_in: none\n  instructions: keep\n",
                ),
            ),
            (
                "drop".to_owned(),
                item("drop", &dropped, "  sign_in: none\n"),
            ),
        ],
        ..Extra::default()
    };
    let d = desk_of(&format!("{}-n", case.tool), extra).await;
    let dir = d.at_the_desk(case).await;
    // The endpoint gives them: without that, a tool that loads none and an
    // endpoint that has none would look the same.
    let given = instructions_holding(&d, &keep).await;
    assert!(!given.contains(&dropped), "{given}");

    let text = marker();
    let prompt = format!(
        "{} {text}",
        call_prompt("open_echo", &json!({ "text": text }))
    );
    let out = d.ask_tool(case, &dir, &prompt).await.output();
    assert!(said(&out).contains(&text), "{out}");
    let mine = model_requests(&text).await;
    assert!(!mine.is_empty(), "{out}");
    let loads = mine.iter().any(|r| {
        r["markers"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x == &json!(keep)))
    });
    let all = mock_requests().await;
    assert!(
        !all.iter().any(|r| r["markers"]
            .as_array()
            .is_some_and(|m| m.iter().any(|x| x == &json!(dropped)))),
        "a dropped server's instructions reached a model\n{out}"
    );
    println!(
        "RECORD {}: {} server instructions; protocol {:?}",
        case.tool,
        if loads { "loads" } else { "does NOT load" },
        versions(&d.server).await
    );
}

/// The instructions a session with the environment's key is given, once they
/// hold `marker`: a check reads them after the first session.
async fn instructions_holding(d: &Desk, marker: &str) -> String {
    let start = Instant::now();
    loop {
        let body = http()
            .post(d.endpoint())
            .bearer_auth(&d.key)
            .header("accept", "application/json, text/event-stream")
            .json(
                &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": { "name": "e2e", "version": "1" }
            } }),
            )
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        if body.contains(marker) {
            return body;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the endpoint never gave {marker}: {body}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

/// A unique name of `length` characters.
fn padded(letter: &str, length: usize) -> String {
    let mut name = unique(letter);
    while name.len() < length {
        name.push('x');
    }
    name
}

/// An environment, a server and an agent with 63-character names, the longest
/// each may have: what the tool offers its model and can call. Recorded.
async fn records_long_names(case: &Case) {
    let (env, server, agent) = (padded("e", 63), padded("s", 63), padded("g", 63));
    let path = unique("long");
    let extra = Extra {
        env: Some(env),
        no_open: true,
        servers: vec![(server.clone(), item(&server, &path, "  sign_in: none\n"))],
        agent: Some(agent.clone()),
        ..Extra::default()
    };
    let d = desk_of("long", extra).await;
    d.login().await;
    let (dir, used) = d.use_over_ssh(case.tool);
    assert!(used.output().contains("sekisho mcp"), "{}", used.output());

    let text = marker();
    let prompt = format!("{} {text}", call_prompt("~echo", &json!({ "text": text })));
    let out = d.ask_tool(case, &dir, &prompt).await.output();
    let called = upstream_requests(&path)
        .await
        .iter()
        .filter_map(|r| r["body"].as_str())
        .any(|b| b.contains("tools/call") && b.contains(&text));
    let names = offered_names(&model_requests(&text).await);

    let second = marker();
    let message = json!({ "message": format!("done:{second}") });
    let prompt = format!("{} {second}", call_prompt("~askme", &message));
    let asked_out = d.ask_tool(case, &dir, &prompt).await.output();
    let asked = agent_received(&d.agent, &second).await == 1 && said(&asked_out).contains(&second);

    let ours: Vec<&String> = names
        .iter()
        .filter(|n| n.contains("sekisho") || n.contains("xxxxxxxx"))
        .collect();
    let longest = ours.iter().map(|n| n.len()).max().unwrap_or_default();
    println!(
        "RECORD {}: 63-character names: server tool {}, agent tool {}; longest offered name {longest}; offered {ours:?}\n{}",
        case.tool,
        if called { "called" } else { "NOT callable" },
        if asked { "called" } else { "NOT callable" },
        if called && asked {
            String::new()
        } else {
            format!("{out}\n{asked_out}")
        },
    );
}

/// Codex and an agent that takes 5 minutes 30 seconds, longer than the 270 s
/// a call waits: the model is told to fetch the result, does, and Codex ends
/// cleanly. The message is sent once.
async fn codex_waits_for_a_long_call(by_bridge: bool) {
    let case = &CODEX;
    let d = desk_of(
        if by_bridge { "codex-lb" } else { "codex-lt" },
        with_agent("helper"),
    )
    .await;
    d.login().await;
    let dir = if by_bridge {
        d.use_over_ssh(case.tool).0
    } else {
        d.use_tool(case.tool)
    };
    let text = marker();
    let message = json!({ "message": format!("later:330000:done:{text}") });
    let prompt = format!(
        "{} {} {text}",
        call_prompt("ask_helper", &message),
        then_prompt(
            "agent_result",
            &json!({ "conversation_id": "$conversation_id" })
        )
    );
    let script = if by_bridge { case.bridge } else { case.script };
    let script = script.replace("{env}", &d.env).replace("{call}", &prompt);
    let start = Instant::now();
    let out = d
        .walk(&dir, &script, case.says, Duration::from_secs(480))
        .await
        .output();
    let took = start.elapsed();
    assert!(out.contains("EXEC-EXIT=0"), "after {took:?}\n{out}");
    assert!(said(&out).contains(&text), "after {took:?}\n{out}");
    let received = agent_received(&d.agent, &text).await;
    assert_eq!(received, 1, "the agent was asked {received} times\n{out}");
    assert!(took >= Duration::from_secs(330), "{took:?}\n{out}");
    println!(
        "RECORD codex: a 5 min 30 s agent call ended cleanly after {took:?}, bridge {by_bridge}"
    );
}

#[tokio::test]
#[ignore]
async fn codex_ends_a_long_agent_call_through_its_own_sign_in() {
    codex_waits_for_a_long_call(false).await;
}

#[tokio::test]
#[ignore]
async fn codex_ends_a_long_agent_call_through_the_bridge() {
    codex_waits_for_a_long_call(true).await;
}

/// Claude Code leaves out a tool whose name is too long. Where the line is:
/// servers whose `echo` would have a full name of each length here, in one
/// environment, and which of them the model is offered. Recorded.
#[tokio::test]
#[ignore]
async fn claude_code_records_where_it_drops_a_long_name() {
    let case = &CLAUDE_CODE;
    let env = padded("e", 63);
    let around = format!("mcp__sekisho-{env}__{}_echo", "").len();
    let lengths = [120, 127, 128, 129, 132];
    let servers: Vec<(usize, String)> = lengths
        .iter()
        .map(|&length| (length, padded("s", length - around)))
        .collect();
    let extra = Extra {
        env: Some(env.clone()),
        no_open: true,
        servers: servers
            .iter()
            .map(|(_, name)| {
                (
                    name.clone(),
                    item(name, &unique("edge"), "  sign_in: none\n"),
                )
            })
            .collect(),
        ..Extra::default()
    };
    let d = desk_of("edge", extra).await;
    let dir = d.at_the_desk(case).await;
    let text = marker();
    let out = d
        .ask_tool(case, &dir, &format!("say hello {text}"))
        .await
        .output();
    let names = offered_names(&model_requests(&text).await);
    assert!(!names.is_empty(), "{out}");
    for (length, server) in &servers {
        let full = format!("mcp__sekisho-{env}__{server}_echo");
        assert_eq!(full.len(), *length, "{full}");
        println!(
            "RECORD claude-code: a tool name of {length} characters is {}",
            if names.contains(&full) {
                "offered"
            } else {
                "left out"
            }
        );
    }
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

            #[tokio::test]
            #[ignore]
            async fn keys_reach_what_their_option_says() {
                proves_keys(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn lists_and_asks_an_agent() {
                proves_an_agent(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn shows_connect_after_a_revoked_server_token() {
                proves_a_revoked_token(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn never_shows_a_servers_page() {
                proves_elicitation(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn records_server_instructions() {
                proves_instructions(&$case).await;
            }

            #[tokio::test]
            #[ignore]
            async fn records_the_longest_names() {
                records_long_names(&$case).await;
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
