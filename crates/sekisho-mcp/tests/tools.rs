//! Sekisho's own MCP server's tools (D316): an `ask_<agent>` for each
//! agent, `agent_result` to fetch a task's answer later, and `connect` to
//! sign in to a server. The tests call them as plain functions; the HTTP
//! server around them is the gateway's and rmcp's.

mod common;
#[path = "common/world.rs"]
mod world;

use std::time::{Duration, Instant};

use sekisho_a2a::client::Settings;
use sekisho_catalog::model::McpServerSpec;
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::agents::{AgentLevel, Subject as Grantee};
use sekisho_core::audit::AuditContext;
use sekisho_core::names::AgentName;
use sekisho_core::secret::Secret;
use sekisho_core::subject_token::{Subject, SubjectCredential};
use sekisho_hooks::a2a::MAX_BODY;
use sekisho_hooks::authz::HooksState;
use sekisho_mcp::tools::{Call, Tools};
use sekisho_store::EntryKey;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::{mpsc, watch};
use uuid::Uuid;
use world::{Agent, World, env, world};

use rmcp::model::CallToolResult;

fn plain(_: &mut McpServerSpec) {}

struct Rig {
    w: World,
    hooks: HooksState,
    tools: Tools,
    /// Held so the server isn't told to shut down.
    stop: watch::Sender<bool>,
    ben: Uuid,
}

fn quick() -> Settings {
    Settings {
        total: Duration::from_secs(20),
        progress_every: Duration::from_millis(150),
        poll_first: Duration::from_millis(100),
        poll_max: Duration::from_millis(200),
    }
}

async fn rig(servers: Vec<world::Server<'_>>, agents: &[Agent<'_>], settings: Settings) -> Rig {
    let w = world(servers, true).await;
    if !agents.is_empty() {
        w.set_agents(agents).await;
    }
    let ben = sekisho_testkit::people::person(&w.store, "ben@example.com", &["eng"]).await;
    // Agents that are told who calls are sent a token signed with this.
    w.store
        .rotate_signing_key(
            &w.sb,
            OffsetDateTime::now_utc(),
            false,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let hooks = w.hooks().await;
    let (stop, shutdown) = watch::channel(false);
    let mut tools = Tools::new(w.state.clone(), hooks.clone(), settings, shutdown);
    tools.watch_every = Duration::from_millis(100);
    Rig {
        w,
        hooks,
        tools,
        stop,
        ben,
    }
}

impl Rig {
    fn session(&self, user: Uuid) -> Subject {
        Subject {
            user,
            credential: SubjectCredential::Session(Uuid::new_v4()),
            env: env(),
        }
    }

    async fn key(&self, user: Uuid, personal: bool) -> Subject {
        let expires = OffsetDateTime::now_utc() + time::Duration::days(1);
        let (key, _) = self
            .w
            .store
            .create_key_with(
                &env(),
                user,
                &format!("k-{}", Uuid::new_v4().simple()),
                Some(expires),
                personal,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.hooks.cache.reload(&self.w.store).await.unwrap();
        Subject {
            user,
            credential: SubjectCredential::Key {
                id: key.id,
                personal_connections: personal,
            },
            env: env(),
        }
    }

    async fn call(&self, who: &Subject, name: &str, args: Value) -> CallToolResult {
        self.tools
            .call(
                Call::new(who.clone()),
                name,
                args.as_object().cloned().unwrap_or_default(),
            )
            .await
    }

    async fn names(&self, who: &Subject) -> Vec<String> {
        self.tools
            .list(who)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.name.to_string())
            .collect()
    }

    /// What reached the agent, as the mock logged it.
    async fn log(&self, agent: &str) -> Vec<Value> {
        self.w
            .http
            .get(format!("{}/a2a-requests/{agent}", self.w.mock))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    async fn quarantine(&self, agent: &str) {
        let admin =
            sekisho_testkit::people::person(&self.w.store, "admin@example.com", &["eng"]).await;
        let key = EntryKey {
            kind: EntryKind::A2aAgent,
            source: SourceName::parse("agents").unwrap(),
            name: EntryName::parse(agent).unwrap(),
        };
        self.w
            .store
            .quarantine(
                &key,
                "reported",
                admin,
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.hooks.cache.reload(&self.w.store).await.unwrap();
    }
}

fn blocks(r: &CallToolResult) -> Vec<Value> {
    r.content
        .iter()
        .map(|b| serde_json::to_value(b).unwrap())
        .collect()
}

/// Every text block, one per line.
fn text(r: &CallToolResult) -> String {
    blocks(r)
        .iter()
        .filter(|b| b["type"] == "text")
        .map(|b| b["text"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn conversation_id(r: &CallToolResult) -> String {
    let text = text(r);
    let at = text
        .find("conversation_id: ")
        .unwrap_or_else(|| panic!("no conversation_id in {text:?}"))
        + "conversation_id: ".len();
    text[at..at + 36].to_owned()
}

fn is_error(r: &CallToolResult) -> bool {
    r.is_error == Some(true)
}

/// The methods asked for. The mock also logs a stream that closed, which has
/// no body and can come at any time.
fn rpc_methods(log: &[Value]) -> Vec<String> {
    log.iter()
        .filter(|entry| entry.get("stream_closed").is_none())
        .map(|entry| {
            let body: Value = serde_json::from_str(entry["body"].as_str().unwrap()).unwrap();
            body["method"].as_str().unwrap_or_default().to_owned()
        })
        .collect()
}

fn notes() -> world::Server<'static> {
    ("notes", "/mcp/notes/auth-oauth".to_owned(), &plain)
}

#[tokio::test]
async fn each_kind_of_caller_is_listed_what_it_can_use() {
    let r = rig(
        vec![notes()],
        &[Agent::new("weather"), Agent::new("legacy").v03()],
        quick(),
    )
    .await;
    let ana = r.session(r.w.user);
    assert_eq!(
        r.names(&ana).await,
        ["ask_legacy", "ask_weather", "agent_result", "connect"]
    );
    // A key gets the agents, never `connect`, with or without the person's
    // own accounts.
    for personal in [false, true] {
        let key = r.key(r.w.user, personal).await;
        assert_eq!(
            r.names(&key).await,
            ["ask_legacy", "ask_weather", "agent_result"],
            "personal_connections: {personal}"
        );
    }
    let ask = r.tools.list(&ana).await.unwrap();
    let weather = ask.iter().find(|t| t.name == "ask_weather").unwrap();
    let description = weather.description.as_deref().unwrap();
    assert!(description.starts_with("Agent: "), "{description}");
    assert!(description.contains("The weather agent."), "{description}");
    assert!(description.contains("Forecast"), "{description}");
}

#[tokio::test]
async fn an_environment_with_nothing_lists_no_tools() {
    let r = rig(vec![], &[], quick()).await;
    assert!(r.names(&r.session(r.w.user)).await.is_empty());
}

#[tokio::test]
async fn connect_is_listed_only_while_a_server_needs_a_sign_in() {
    let r = rig(vec![notes()], &[], quick()).await;
    let ana = r.session(r.w.user);
    assert_eq!(r.names(&ana).await, ["connect"]);
    r.w.connect("notes").await;
    assert!(r.names(&ana).await.is_empty());
}

#[tokio::test]
async fn a_long_description_is_cut_at_2000_characters() {
    let long = "a".repeat(5000);
    let r = rig(vec![], &[Agent::new("weather").described(&long)], quick()).await;
    let tools = r.tools.list(&r.session(r.w.user)).await.unwrap();
    let description = tools[0].description.as_deref().unwrap();
    assert_eq!(description.chars().count(), 2000);
    assert!(description.starts_with("Agent: "));
}

#[tokio::test]
async fn an_agent_answers_in_either_protocol() {
    let r = rig(
        vec![],
        &[Agent::new("weather"), Agent::new("legacy").v03()],
        quick(),
    )
    .await;
    let ana = r.session(r.w.user);
    for agent in ["weather", "legacy"] {
        let said = r
            .call(
                &ana,
                &format!("ask_{agent}"),
                json!({"message": "say:hi there"}),
            )
            .await;
        assert!(!is_error(&said), "{agent}: {}", text(&said));
        assert!(text(&said).contains("hi there"), "{agent}: {}", text(&said));

        let done = r
            .call(
                &ana,
                &format!("ask_{agent}"),
                json!({"message": "done:sunny"}),
            )
            .await;
        assert!(!is_error(&done), "{agent}: {}", text(&done));
        assert!(text(&done).contains("sunny"), "{agent}: {}", text(&done));
        // A task has a conversation to continue.
        assert_eq!(conversation_id(&done).len(), 36);
    }
}

#[tokio::test]
async fn data_is_text_and_structured_content() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let answer = r
        .call(
            &r.session(r.w.user),
            "ask_weather",
            json!({"message": "data"}),
        )
        .await;
    assert!(!is_error(&answer), "{}", text(&answer));
    assert!(text(&answer).contains("{\"k\":1}"), "{}", text(&answer));
    assert_eq!(answer.structured_content, Some(json!({"k": 1})));
}

#[tokio::test]
async fn files_are_embedded_or_linked_by_rule() {
    for agent in [Agent::new("weather"), Agent::new("weather").v03()] {
        let r = rig(vec![], &[agent], quick()).await;
        let answer = r
            .call(
                &r.session(r.w.user),
                "ask_weather",
                json!({"message": "files"}),
            )
            .await;
        assert!(!is_error(&answer), "{}", text(&answer));
        let all = blocks(&answer);
        let json = serde_json::to_string(&all).unwrap();
        // An `https` address is a link; the others are never one, nor shown
        // as one.
        let links: Vec<&Value> = all
            .iter()
            .filter(|b| b["type"] == "resource_link")
            .collect();
        assert_eq!(links.len(), 1, "{json}");
        assert_eq!(links[0]["uri"], "https://files.example.com/report.txt");
        for refused in [
            "http://files",
            "file:///etc/passwd",
            "javascript:",
            "data:text",
        ] {
            assert!(!json.contains(refused), "{refused} in {json}");
        }
        // The small file is in the answer, the 300 KiB one is not.
        let embedded: Vec<&Value> = all.iter().filter(|b| b["type"] == "resource").collect();
        assert_eq!(embedded.len(), 1, "{json}");
        assert!(text(&answer).contains("large.txt"), "{}", text(&answer));
    }
}

#[tokio::test]
async fn an_answer_over_a_megabyte_says_it_was_cut() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let answer = r
        .call(
            &r.session(r.w.user),
            "ask_weather",
            json!({"message": format!("big:{}", 2 * 1024 * 1024)}),
        )
        .await;
    assert!(!is_error(&answer));
    let text = text(&answer);
    assert!(text.len() < 1100 * 1024, "{}", text.len());
    assert!(text.contains("cut"), "the answer says it is cut off");
}

#[tokio::test]
async fn a_streamed_question_is_answered_in_the_same_conversation_too() {
    // On each version: the shapes of the events differ.
    for agent in [Agent::new("weather"), Agent::new("weather").v03()] {
        streamed_conversation(agent.streaming()).await;
    }
}

async fn streamed_conversation(agent: Agent<'_>) {
    let r = rig(vec![], &[agent], quick()).await;
    let ana = r.session(r.w.user);
    let asked = r
        .call(&ana, "ask_weather", json!({"message": "needs:Which city?"}))
        .await;
    assert!(!is_error(&asked), "{}", text(&asked));
    assert!(text(&asked).contains("Which city?"), "{}", text(&asked));
    let conversation = conversation_id(&asked);
    let done = r
        .call(
            &ana,
            "ask_weather",
            json!({"message": "done:Paris is sunny", "conversation_id": conversation}),
        )
        .await;
    assert!(!is_error(&done), "{}", text(&done));
    assert!(text(&done).contains("Paris is sunny"), "{}", text(&done));
}

#[tokio::test]
async fn the_person_answers_the_agents_question_in_the_same_conversation() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let ana = r.session(r.w.user);
    let asked = r
        .call(&ana, "ask_weather", json!({"message": "needs:Which city?"}))
        .await;
    assert!(!is_error(&asked), "{}", text(&asked));
    assert!(text(&asked).contains("Which city?"));
    let conversation = conversation_id(&asked);
    // What the agent calls the conversation is not shown.
    let log = r.log("weather").await;
    let first: Value = serde_json::from_str(log[0]["body"].as_str().unwrap()).unwrap();
    assert!(first["params"]["message"]["contextId"].is_null());

    let done = r
        .call(
            &ana,
            "ask_weather",
            json!({"message": "done:Paris is sunny", "conversation_id": conversation}),
        )
        .await;
    assert!(!is_error(&done), "{}", text(&done));
    assert!(text(&done).contains("Paris is sunny"));
    assert_eq!(conversation_id(&done), conversation);

    // The second message carried the agent's own IDs, which the model never
    // saw.
    let log = r.log("weather").await;
    let second: Value = serde_json::from_str(log[1]["body"].as_str().unwrap()).unwrap();
    let message = &second["params"]["message"];
    let (context, task) = (
        message["contextId"].as_str().expect("the agent's context"),
        message["taskId"].as_str().expect("the agent's task"),
    );
    for shown in [text(&asked), text(&done)] {
        assert!(!shown.contains(context) && !shown.contains(task), "{shown}");
    }
}

#[tokio::test]
async fn a_failed_task_is_an_error_with_the_agents_words() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let answer = r
        .call(
            &r.session(r.w.user),
            "ask_weather",
            json!({"message": "fail:the radar is down"}),
        )
        .await;
    assert!(is_error(&answer));
    assert!(
        text(&answer).contains("the radar is down"),
        "{}",
        text(&answer)
    );
}

#[tokio::test]
async fn nobody_else_can_use_a_conversation() {
    let r = rig(
        vec![],
        &[Agent::new("weather"), Agent::new("legacy").v03()],
        quick(),
    )
    .await;
    let ana = r.session(r.w.user);
    let ben = r.session(r.ben);
    let made = r
        .call(&ana, "ask_weather", json!({"message": "done:mine"}))
        .await;
    let conversation = conversation_id(&made);
    let unknown = r
        .call(
            &ben,
            "ask_weather",
            json!({"message": "hello", "conversation_id": Uuid::new_v4().to_string()}),
        )
        .await;
    assert!(is_error(&unknown));
    // Ana's, used by Ben; used with another agent; fetched by Ben: each
    // looks like an ID nobody has.
    for (who, tool, args) in [
        (
            &ben,
            "ask_weather",
            json!({"message": "hi", "conversation_id": conversation}),
        ),
        (
            &ana,
            "ask_legacy",
            json!({"message": "hi", "conversation_id": conversation}),
        ),
        (
            &ben,
            "agent_result",
            json!({"conversation_id": conversation}),
        ),
    ] {
        let answer = r.call(who, tool, args).await;
        assert!(is_error(&answer), "{tool}");
        assert_eq!(text(&answer), text(&unknown), "{tool}");
    }
    // Only the first of those reached the agent: Ana's own message.
    assert_eq!(rpc_methods(&r.log("weather").await).len(), 1);
    assert!(r.log("legacy").await.is_empty());
}

#[tokio::test]
async fn a_request_sekisho_refuses_is_not_sent() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let answer = r
        .call(
            &r.session(r.w.user),
            "ask_weather",
            json!({"message": "x".repeat(MAX_BODY + 1)}),
        )
        .await;
    assert!(is_error(&answer));
    assert!(
        r.log("weather").await.is_empty(),
        "nothing reached the agent"
    );
}

#[tokio::test]
async fn the_agent_is_told_who_calls_only_when_its_entry_says_so() {
    let r = rig(
        vec![],
        &[
            Agent::new("weather"),
            Agent::new("who").knowing_the_caller(),
        ],
        quick(),
    )
    .await;
    let key = EntryKey {
        kind: EntryKind::A2aAgent,
        source: SourceName::parse("agents").unwrap(),
        name: EntryName::parse("weather").unwrap(),
    };
    r.w.store
        .set_agent_credential(
            &r.w.sb,
            &key,
            "x-agent-key",
            &Secret::new("agent-secret"),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    r.hooks.cache.reload(&r.w.store).await.unwrap();
    let ana = r.session(r.w.user);
    for agent in ["weather", "who"] {
        let answer = r
            .call(&ana, &format!("ask_{agent}"), json!({"message": "say:ok"}))
            .await;
        assert!(!is_error(&answer), "{agent}: {}", text(&answer));
    }
    let weather = &r.log("weather").await[0]["headers"];
    assert!(weather["x-sekisho-caller"].is_null());
    assert_eq!(weather["x-agent-key"], "agent-secret");
    let who = &r.log("who").await[0]["headers"];
    assert!(
        who["x-sekisho-caller"]
            .as_str()
            .is_some_and(|t| t.len() > 20)
    );
    assert!(who["x-agent-key"].is_null());
}

#[tokio::test]
async fn progress_reaches_the_person_while_the_agent_works() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut call = Call::new(r.session(r.w.user));
    call.progress = Some(tx);
    let answer = r
        .tools
        .call(
            call,
            "ask_weather",
            json!({"message": "stream:8"}).as_object().cloned().unwrap(),
        )
        .await;
    assert!(!is_error(&answer), "{}", text(&answer));
    let mut notes = 0;
    while rx.try_recv().is_ok() {
        notes += 1;
    }
    assert!(notes >= 2, "{notes} progress notes");
}

#[tokio::test]
async fn a_task_still_working_is_fetched_with_agent_result_even_on_another_replica() {
    let settings = Settings {
        total: Duration::from_millis(900),
        ..quick()
    };
    let r = rig(vec![], &[Agent::new("weather").streaming()], settings).await;
    let ana = r.session(r.w.user);
    let started = Instant::now();
    let waiting = r
        .call(&ana, "ask_weather", json!({"message": "forever"}))
        .await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(!is_error(&waiting), "{}", text(&waiting));
    assert!(
        text(&waiting).contains("agent_result"),
        "{}",
        text(&waiting)
    );
    let conversation = conversation_id(&waiting);

    // Another replica: its own state, the same database.
    let (_stop, shutdown) = watch::channel(false);
    let mut replica = Tools::new(r.w.state.clone(), r.hooks.clone(), quick(), shutdown);
    replica.watch_every = Duration::from_millis(100);
    let fetched = replica
        .call(
            Call::new(ana.clone()),
            "agent_result",
            json!({"conversation_id": conversation})
                .as_object()
                .cloned()
                .unwrap(),
        )
        .await;
    assert!(!is_error(&fetched), "{}", text(&fetched));
    assert!(
        rpc_methods(&r.log("weather").await)
            .iter()
            .any(|m| m == "GetTask"),
        "the answer was asked for with GetTask"
    );
    // The message was sent once.
    let sends = rpc_methods(&r.log("weather").await)
        .into_iter()
        .filter(|m| m == "SendStreamingMessage")
        .count();
    assert_eq!(sends, 1);
}

#[tokio::test]
async fn a_call_the_client_cancels_leaves_the_task_alone() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let mut call = Call::new(r.session(r.w.user));
    call.cancelled = Box::pin(tokio::time::sleep(Duration::from_millis(400)));
    let started = Instant::now();
    let answer = r
        .tools
        .call(
            call,
            "ask_weather",
            json!({"message": "forever"}).as_object().cloned().unwrap(),
        )
        .await;
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "stopped waiting"
    );
    drop(answer);
    let methods = rpc_methods(&r.log("weather").await);
    assert!(!methods.iter().any(|m| m == "CancelTask"), "{methods:?}");
}

#[tokio::test]
async fn a_quarantined_agent_ends_the_call_within_two_seconds() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let ana = r.session(r.w.user);
    let started = Instant::now();
    let (answer, ()) = tokio::join!(
        r.call(&ana, "ask_weather", json!({"message": "forever"})),
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            r.quarantine("weather").await;
        }
    );
    assert!(
        started.elapsed() < Duration::from_millis(500 + 2000),
        "{:?}",
        started.elapsed()
    );
    assert!(is_error(&answer), "{}", text(&answer));
    assert!(
        text(&answer).contains("no longer"),
        "the call says the agent went away: {}",
        text(&answer)
    );
    let rows = r.records().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].reason.as_deref(), Some("server_quarantined"));
}

/// A call to an agent that never finishes, with `lose` done to the caller's
/// access half a second in: how long it lasted, and what it said.
async fn call_ended_by(
    r: &Rig,
    who: &Subject,
    lose: impl std::future::Future<Output = ()>,
) -> (Duration, CallToolResult) {
    let started = Instant::now();
    let (answer, ()) = tokio::join!(
        r.call(who, "ask_weather", json!({"message": "forever"})),
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            lose.await;
            r.hooks.cache.reload(&r.w.store).await.unwrap();
        }
    );
    (started.elapsed(), answer)
}

#[tokio::test]
async fn a_person_who_is_disabled_has_the_call_ended_within_two_seconds() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let ana = r.session(r.w.user);
    let (took, answer) = call_ended_by(&r, &ana, async {
        r.w.store
            .set_disabled(
                &r.w.user,
                true,
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    })
    .await;
    assert!(took < Duration::from_millis(500 + 2000), "{took:?}");
    assert!(is_error(&answer), "{}", text(&answer));
    assert!(
        text(&answer).contains("no longer have access"),
        "{}",
        text(&answer)
    );
    // Not a quarantine, and not recorded as one.
    let rows = r.records().await;
    assert!(rows.is_empty(), "{rows:?}");
}

#[tokio::test]
async fn a_person_who_leaves_the_environments_group_has_the_call_ended_within_two_seconds() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let ana = r.session(r.w.user);
    let (took, answer) = call_ended_by(&r, &ana, async {
        // The identity provider no longer lists any group at their next sign-in.
        let again = sekisho_testkit::people::person(&r.w.store, "ada@example.com", &[]).await;
        assert_eq!(again, r.w.user, "the same person");
    })
    .await;
    assert!(took < Duration::from_millis(500 + 2000), "{took:?}");
    assert!(is_error(&answer), "{}", text(&answer));
    assert!(
        text(&answer).contains("no longer have access"),
        "{}",
        text(&answer)
    );
}

#[tokio::test]
async fn a_key_revoked_during_a_call_ends_it_within_two_seconds() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let key = r.key(r.w.user, false).await;
    let SubjectCredential::Key { id, .. } = &key.credential else {
        panic!("a key");
    };
    let (took, answer) = call_ended_by(&r, &key, async {
        r.w.store
            .revoke_key(id, &AuditContext::system())
            .await
            .unwrap();
    })
    .await;
    assert!(took < Duration::from_millis(500 + 2000), "{took:?}");
    assert!(is_error(&answer), "{}", text(&answer));
    assert!(
        text(&answer).contains("key can no longer"),
        "{}",
        text(&answer)
    );
}

/// An agent `bot` the environment admits (through the group `bots`), whom
/// the group `runners` may Run, and a key for it that `maker` made: the
/// key as a caller, and the group.
async fn agent_key_made_by(r: &Rig, maker: Uuid) -> (Subject, sekisho_core::names::GroupName) {
    use sekisho_core::agents::{AgentLevel, Subject as Who};
    use sekisho_core::names::{AgentName, GroupName};

    let name = AgentName::parse("bot").unwrap();
    let agent =
        r.w.store
            .create_agent(&name, "", maker, &AuditContext::system())
            .await
            .unwrap();
    let bots = GroupName::parse("bots").unwrap();
    let runners = GroupName::parse("runners").unwrap();
    for group in [&bots, &runners] {
        r.w.store
            .create_group(group, &AuditContext::system())
            .await
            .unwrap();
    }
    r.w.store
        .add_member(&bots, &agent.id, &AuditContext::system())
        .await
        .unwrap();
    r.w.store
        .add_member(&runners, &maker, &AuditContext::system())
        .await
        .unwrap();
    r.w.store
        .grant_access(
            &name,
            AgentLevel::Run,
            &Who::Group(runners.as_str().to_owned()),
            maker,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    let mut spec = r.w.store.get_environment(&env()).await.unwrap().spec;
    spec.access_groups.push("bots".into());
    r.w.store
        .upsert_environment(spec, maker, &AuditContext::system())
        .await
        .unwrap();
    let (key, _) =
        r.w.store
            .create_agent_key(
                &name,
                &env(),
                maker,
                "nightly",
                OffsetDateTime::now_utc() + time::Duration::days(30),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    r.hooks.cache.reload(&r.w.store).await.unwrap();
    let caller = Subject {
        user: agent.id,
        credential: SubjectCredential::Key {
            id: key.id,
            personal_connections: false,
        },
        env: env(),
    };
    (caller, runners)
}

/// An admin approves `*` on the A2A entry `entry` for the agent `agent`: an
/// agent's key calls nothing until one does (D339).
async fn allow_a2a(r: &Rig, agent: &str, entry: &str) {
    let name = sekisho_core::names::AgentName::parse(agent).unwrap();
    let key = EntryKey {
        kind: EntryKind::A2aAgent,
        source: SourceName::parse("agents").unwrap(),
        name: EntryName::parse(entry).unwrap(),
    };
    let now = OffsetDateTime::now_utc();
    r.w.store
        .request_grants(
            &name,
            &key,
            &["*".to_owned()],
            r.w.user,
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    r.w.store
        .approve_grant(
            &name,
            &key,
            "*",
            r.w.user,
            true,
            now,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    r.hooks.cache.reload(&r.w.store).await.unwrap();
}

#[tokio::test]
async fn an_agents_key_call_ends_when_its_creator_loses_run() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let (key, runners) = agent_key_made_by(&r, r.w.user).await;
    // It starts read-only: no agent to ask until one is approved.
    assert!(!r.names(&key).await.contains(&"ask_weather".to_owned()));
    allow_a2a(&r, "bot", "weather").await;
    // It works while the creator may run the agent.
    assert!(r.names(&key).await.contains(&"ask_weather".to_owned()));
    let (took, answer) = call_ended_by(&r, &key, async {
        r.w.store
            .remove_member(&runners, &r.w.user, &AuditContext::system())
            .await
            .unwrap();
    })
    .await;
    assert!(took < Duration::from_millis(500 + 2000), "{took:?}");
    assert!(is_error(&answer), "{}", text(&answer));
    assert!(
        text(&answer).contains("key can no longer"),
        "{}",
        text(&answer)
    );
}

#[tokio::test]
async fn an_agents_key_call_ends_when_its_creator_is_disabled() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    // Someone else made the key, so the person the call belongs to stays.
    let maker = sekisho_testkit::people::person(&r.w.store, "maker@example.com", &["eng"]).await;
    let (key, _) = agent_key_made_by(&r, maker).await;
    allow_a2a(&r, "bot", "weather").await;
    let (took, answer) = call_ended_by(&r, &key, async {
        r.w.store
            .set_disabled(
                &maker,
                true,
                OffsetDateTime::now_utc(),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    })
    .await;
    assert!(took < Duration::from_millis(500 + 2000), "{took:?}");
    assert!(is_error(&answer), "{}", text(&answer));
    assert!(
        text(&answer).contains("key can no longer"),
        "{}",
        text(&answer)
    );
}

#[tokio::test]
async fn a_shutdown_ends_a_call_as_the_time_limit_does() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let ana = r.session(r.w.user);
    let (answer, ()) = tokio::join!(
        r.call(&ana, "ask_weather", json!({"message": "forever"})),
        async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            r.stop.send(true).unwrap();
        }
    );
    assert!(!is_error(&answer), "{}", text(&answer));
    assert!(text(&answer).contains("agent_result"), "{}", text(&answer));
}

#[tokio::test]
async fn connect_lists_servers_and_gives_a_link() {
    let r = rig(vec![notes()], &[], quick()).await;
    let ana = r.session(r.w.user);
    let listed = r.call(&ana, "connect", json!({})).await;
    assert!(!is_error(&listed), "{}", text(&listed));
    assert!(text(&listed).contains("notes"), "{}", text(&listed));
    assert!(text(&listed).contains("needs sign-in"), "{}", text(&listed));

    let link = r.call(&ana, "connect", json!({"server": "notes"})).await;
    assert!(!is_error(&link), "{}", text(&link));
    assert!(
        text(&link).contains("http://sekisho.test/connect/"),
        "{}",
        text(&link)
    );

    let unknown = r.call(&ana, "connect", json!({"server": "nope"})).await;
    assert!(is_error(&unknown));

    r.w.connect("notes").await;
    let after = r.call(&ana, "connect", json!({})).await;
    assert!(text(&after).contains("connected"), "{}", text(&after));
}

#[tokio::test]
async fn a_key_cannot_connect_even_when_it_calls_the_tool_anyway() {
    let r = rig(vec![notes()], &[], quick()).await;
    for personal in [false, true] {
        let key = r.key(r.w.user, personal).await;
        let answer = r.call(&key, "connect", json!({"server": "notes"})).await;
        assert!(is_error(&answer), "personal_connections: {personal}");
        assert!(!text(&answer).contains("/connect/"), "{}", text(&answer));
    }
}

#[tokio::test]
async fn an_unknown_tool_is_an_error() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let ana = r.session(r.w.user);
    assert!(is_error(
        &r.call(&ana, "ask_nobody", json!({"message": "x"})).await
    ));
    assert!(is_error(&r.call(&ana, "frobnicate", json!({})).await));
    assert!(
        is_error(&r.call(&ana, "ask_weather", json!({})).await),
        "a message is required"
    );
}

// ---- Call (D341) ----

impl Rig {
    /// A Sekisho agent `name` whose address is the A2A entry `entry`.
    async fn link(&self, name: &str, entry: &str) {
        let name = AgentName::parse(name).unwrap();
        self.w
            .store
            .create_agent(&name, "", self.w.user, &AuditContext::system())
            .await
            .unwrap();
        let key = EntryKey {
            kind: EntryKind::A2aAgent,
            source: SourceName::parse("agents").unwrap(),
            name: EntryName::parse(entry).unwrap(),
        };
        self.w
            .store
            .set_agent_link(&name, Some(&key), &AuditContext::system())
            .await
            .unwrap();
        self.hooks.cache.reload(&self.w.store).await.unwrap();
    }

    /// Give `subject` Call on the agent, or take it away.
    async fn call_access(&self, agent: &str, give: bool, subject: Grantee) {
        let name = AgentName::parse(agent).unwrap();
        if give {
            self.w
                .store
                .grant_access(
                    &name,
                    AgentLevel::Call,
                    &subject,
                    self.w.user,
                    &AuditContext::system(),
                )
                .await
                .unwrap();
        } else {
            self.w
                .store
                .revoke_access(&name, AgentLevel::Call, &subject, &AuditContext::system())
                .await
                .unwrap();
        }
        self.hooks.cache.reload(&self.w.store).await.unwrap();
    }
}

#[tokio::test]
async fn a_caller_without_call_gets_no_ask_tool_and_the_answer_for_an_unknown_agent() {
    let r = rig(
        vec![],
        &[Agent::new("weather"), Agent::new("legacy").v03()],
        quick(),
    )
    .await;
    r.link("forecaster", "weather").await;
    let ana = r.session(r.w.user);
    let ben = r.session(r.ben);
    let ana_key = r.key(r.w.user, false).await;

    // Nobody holds Call: the linked agent isn't offered to anyone, and the
    // unlinked one is offered to everyone.
    for who in [&ana, &ben, &ana_key] {
        assert_eq!(r.names(who).await, ["ask_legacy", "agent_result"]);
        let hidden = r
            .call(who, "ask_weather", json!({"message": "say:hi"}))
            .await;
        let unknown = r
            .call(who, "ask_nobody", json!({"message": "say:hi"}))
            .await;
        assert!(is_error(&hidden), "{}", text(&hidden));
        assert_eq!(text(&hidden), text(&unknown));
        assert_eq!(blocks(&hidden), blocks(&unknown));
        assert_eq!(hidden.structured_content, unknown.structured_content);
        assert!(text(&hidden).contains("no such agent"), "{}", text(&hidden));
    }
    assert!(
        r.log("weather").await.is_empty(),
        "nothing reached the agent"
    );

    // Call to Ana alone: her session and her keys.
    r.call_access("forecaster", true, Grantee::User(r.w.user))
        .await;
    for who in [&ana, &ana_key] {
        assert_eq!(
            r.names(who).await,
            ["ask_legacy", "ask_weather", "agent_result"]
        );
        let said = r
            .call(who, "ask_weather", json!({"message": "say:hi"}))
            .await;
        assert!(!is_error(&said), "{}", text(&said));
    }
    assert_eq!(r.names(&ben).await, ["ask_legacy", "agent_result"]);
    let hidden = r
        .call(&ben, "ask_weather", json!({"message": "say:hi"}))
        .await;
    let unknown = r
        .call(&ben, "ask_nobody", json!({"message": "say:hi"}))
        .await;
    assert_eq!(blocks(&hidden), blocks(&unknown));
}

#[tokio::test]
async fn an_agent_key_is_offered_and_can_call_no_linked_agent() {
    let r = rig(
        vec![],
        &[Agent::new("weather"), Agent::new("legacy").v03()],
        quick(),
    )
    .await;
    r.link("forecaster", "weather").await;
    let (bot, _) = agent_key_made_by(&r, r.w.user).await;
    // The group the calling agent is in holds Call: an agent still cannot.
    r.call_access("forecaster", true, Grantee::Group("bots".into()))
        .await;
    // An agent's key starts with no agent to ask; an approved `*` on one that
    // is nobody's address offers it, and a linked one never.
    assert!(r.names(&bot).await.is_empty());
    // `legacy` is nobody's address but has no approved `*` yet: asking for it
    // gets the answer for an agent that isn't there.
    let ungranted = r
        .call(&bot, "ask_legacy", json!({"message": "say:hi"}))
        .await;
    let nobody = r
        .call(&bot, "ask_nobody", json!({"message": "say:hi"}))
        .await;
    assert!(is_error(&ungranted), "{}", text(&ungranted));
    assert_eq!(blocks(&ungranted), blocks(&nobody));
    allow_a2a(&r, "bot", "legacy").await;
    assert_eq!(r.names(&bot).await, ["ask_legacy", "agent_result"]);
    let hidden = r
        .call(&bot, "ask_weather", json!({"message": "say:hi"}))
        .await;
    let unknown = r
        .call(&bot, "ask_nobody", json!({"message": "say:hi"}))
        .await;
    assert!(is_error(&hidden), "{}", text(&hidden));
    assert_eq!(blocks(&hidden), blocks(&unknown));
    // It calls an agent that is nobody's address, as before.
    let said = r
        .call(&bot, "ask_legacy", json!({"message": "say:hi"}))
        .await;
    assert!(!is_error(&said), "{}", text(&said));
}

#[tokio::test]
async fn an_admin_is_offered_a_linked_agent_without_a_grant() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    r.link("forecaster", "weather").await;
    let ana = r.session(r.w.user);
    assert!(r.names(&ana).await.is_empty());
    r.w.store
        .set_admin(
            &r.w.user,
            true,
            sekisho_store::AdminVia::Api,
            &AuditContext::system(),
        )
        .await
        .unwrap();
    r.hooks.cache.reload(&r.w.store).await.unwrap();
    assert_eq!(r.names(&ana).await, ["ask_weather", "agent_result"]);
}

#[tokio::test]
async fn losing_call_ends_a_running_call_within_two_seconds() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    r.link("forecaster", "weather").await;
    r.call_access("forecaster", true, Grantee::User(r.w.user))
        .await;
    let ana = r.session(r.w.user);
    let (took, answer) = call_ended_by(&r, &ana, async {
        r.w.store
            .revoke_access(
                &AgentName::parse("forecaster").unwrap(),
                AgentLevel::Call,
                &Grantee::User(r.w.user),
                &AuditContext::system(),
            )
            .await
            .unwrap();
    })
    .await;
    assert!(took < Duration::from_millis(500 + 2000), "{took:?}");
    assert!(is_error(&answer), "{}", text(&answer));
    assert!(text(&answer).contains("no longer"), "{}", text(&answer));
}

#[tokio::test]
async fn a_linked_agent_is_sent_a_caller_token_naming_the_callers_kind() {
    // The entry doesn't ask for the token: the link alone makes it one.
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    r.link("forecaster", "weather").await;
    r.call_access("forecaster", true, Grantee::User(r.w.user))
        .await;
    let ana = r.session(r.w.user);
    let said = r
        .call(&ana, "ask_weather", json!({"message": "say:hi"}))
        .await;
    assert!(!is_error(&said), "{}", text(&said));
    let log = r.log("weather").await;
    let token = log[0]["headers"]["x-sekisho-caller"]
        .as_str()
        .expect("the linked agent was sent a caller token");
    let claims = sekisho_core::caller_token::unverified_claims(token).unwrap();
    assert_eq!(claims["kind"], "person");
    assert_eq!(claims["sub"], r.w.user.to_string());
}

impl Rig {
    /// A key of the person's with these limits.
    async fn limited_key(&self, user: Uuid, limits: &sekisho_store::LimitsSpec) -> Subject {
        let expires = OffsetDateTime::now_utc() + time::Duration::days(1);
        let (key, _) = self
            .w
            .store
            .create_key_limited(
                &env(),
                user,
                &format!("k-{}", Uuid::new_v4().simple()),
                Some(expires),
                false,
                limits,
                &AuditContext::system(),
            )
            .await
            .unwrap();
        self.hooks.cache.reload(&self.w.store).await.unwrap();
        Subject {
            user,
            credential: SubjectCredential::Key {
                id: key.id,
                personal_connections: false,
            },
            env: env(),
        }
    }
}

fn agent_entry(name: &str) -> EntryKey {
    EntryKey {
        kind: EntryKind::A2aAgent,
        source: SourceName::parse("agents").unwrap(),
        name: EntryName::parse(name).unwrap(),
    }
}

#[tokio::test]
async fn ask_tools_and_agent_result_follow_the_keys_scope() {
    let r = rig(
        vec![],
        &[Agent::new("weather"), Agent::new("legacy").v03()],
        quick(),
    )
    .await;
    let ana = r.session(r.w.user);
    let made = r
        .call(&ana, "ask_weather", json!({"message": "done:mine"}))
        .await;
    assert!(!is_error(&made), "{}", text(&made));
    let conversation = conversation_id(&made);

    // A key limited to `legacy` is offered that agent and the result tool,
    // and nothing else: not the agent the environment also has.
    let only_legacy = r
        .limited_key(
            r.w.user,
            &sekisho_store::LimitsSpec {
                entries: Some(vec![agent_entry("legacy")]),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(r.names(&only_legacy).await, ["ask_legacy", "agent_result"]);

    // A call to the hidden agent is the answer for an agent nobody has, and
    // never reaches it.
    let before = r.log("weather").await.len();
    let hidden = r
        .call(&only_legacy, "ask_weather", json!({"message": "say:hi"}))
        .await;
    let unknown = r
        .call(&only_legacy, "ask_nobody", json!({"message": "say:hi"}))
        .await;
    assert!(is_error(&hidden), "{}", text(&hidden));
    assert_eq!(text(&hidden), text(&unknown));
    assert_eq!(r.log("weather").await.len(), before);

    // A conversation with the hidden agent, even the same person's, is a
    // conversation nobody has: for a new message and for its result.
    let nobody = r
        .call(
            &only_legacy,
            "ask_legacy",
            json!({"message": "hi", "conversation_id": Uuid::new_v4().to_string()}),
        )
        .await;
    for (tool, args) in [
        (
            "ask_weather",
            json!({"message": "hi", "conversation_id": conversation}),
        ),
        ("agent_result", json!({"conversation_id": conversation})),
    ] {
        let answer = r.call(&only_legacy, tool, args).await;
        assert!(is_error(&answer), "{tool}: {}", text(&answer));
        // The answer for an agent that isn't there, as for any caller who may
        // not call it.
        assert_eq!(
            text(&answer),
            "There is no such agent in this environment.",
            "{tool}"
        );
    }
    assert!(is_error(&nobody));
    // Only the first message, made by the unlimited session, reached it.
    assert_eq!(rpc_methods(&r.log("weather").await).len(), before);

    // An empty list is no agent at all, never every agent.
    let none = r
        .limited_key(
            r.w.user,
            &sekisho_store::LimitsSpec {
                entries: Some(Vec::new()),
                ..Default::default()
            },
        )
        .await;
    // With no agent to call there is no tool of Sekisho's to list.
    assert_eq!(r.names(&none).await, Vec::<String>::new());
    let refused = r
        .call(&none, "ask_legacy", json!({"message": "say:hi"}))
        .await;
    assert!(is_error(&refused), "{}", text(&refused));
    assert!(r.log("legacy").await.is_empty());

    // Limits on models alone leave the agents as they were.
    let models_only = r
        .limited_key(
            r.w.user,
            &sekisho_store::LimitsSpec {
                models: Some(Vec::new()),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(
        r.names(&models_only).await,
        ["ask_legacy", "ask_weather", "agent_result"]
    );
    // And a key that lists the weather agent can fetch that conversation's
    // result as its owner.
    let weather = r
        .limited_key(
            r.w.user,
            &sekisho_store::LimitsSpec {
                entries: Some(vec![agent_entry("weather")]),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(r.names(&weather).await, ["ask_weather", "agent_result"]);
}

#[tokio::test]
async fn sekishos_own_tools_say_what_they_do() {
    let r = rig(vec![notes()], &[Agent::new("weather")], quick()).await;
    let tools = r.tools.list(&r.session(r.w.user)).await.unwrap();
    let hints = |name: &str| {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        let a = tool
            .annotations
            .as_ref()
            .unwrap_or_else(|| panic!("{name}"));
        (a.read_only_hint, a.open_world_hint)
    };
    assert_eq!(hints("connect"), (Some(true), None));
    assert_eq!(hints("agent_result"), (Some(true), None));
    assert_eq!(hints("ask_weather"), (Some(false), Some(true)));
}

// ---- The record of a quarantine (D359) ----

impl Rig {
    async fn records(&self) -> Vec<sekisho_testkit::audit::AuditRow> {
        let mut rows = self.events().await;
        rows.retain(|row| row.event != "agent.call_ended");
        rows
    }

    /// The end rows of the calls to agents.
    async fn ends(&self) -> Vec<sekisho_testkit::audit::AuditRow> {
        let mut rows = self.events().await;
        rows.retain(|row| row.event == "agent.call_ended");
        rows
    }

    async fn events(&self) -> Vec<sekisho_testkit::audit::AuditRow> {
        self.hooks.audit.flush().await;
        sekisho_testkit::audit::rows_but_changes(self.w.store.pool()).await
    }
}

#[tokio::test]
async fn a_call_to_a_quarantined_agents_tool_is_recorded() {
    let agents = [Agent::new("weather"), Agent::new("billing")];
    let r = rig(vec![], &agents, quick()).await;
    r.quarantine("weather").await;
    let ana = r.session(r.w.user);
    let SubjectCredential::Session(session) = &ana.credential else {
        panic!("a session");
    };
    // Answered as a tool that never was ...
    let message = json!({"message": "zq4711"});
    let quarantined = r.call(&ana, "ask_weather", message.clone()).await;
    let unknown = r.call(&ana, "ask_nosuch", message).await;
    assert_eq!(
        serde_json::to_value(&quarantined).unwrap(),
        serde_json::to_value(&unknown).unwrap()
    );
    // ... and neither that one, another unknown tool nor an answered call is
    // recorded.
    r.call(&ana, "frobnicate", json!({})).await;
    let answered = r
        .call(&ana, "ask_billing", json!({"message": "hello"}))
        .await;
    assert!(!is_error(&answered), "{}", text(&answered));

    let rows = r.records().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.event, "access.refused");
    assert_eq!(row.reason.as_deref(), Some("server_quarantined"));
    assert_eq!(row.outcome, "failure");
    assert_eq!(row.route.as_deref(), Some("mcp"));
    assert_eq!(row.actor_kind, "person");
    assert_eq!(row.actor_id, Some(r.w.user));
    assert_eq!(row.credential_kind.as_deref(), Some("session"));
    assert_eq!(row.credential_id, Some(session.to_string()));
    assert_eq!(row.environment_name.as_deref(), Some("dev"));
    assert!(!row.text.contains("zq4711"), "{}", row.text);
}

#[tokio::test]
async fn the_record_of_a_quarantine_names_an_agent_and_who_is_behind_it() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let (bot, _) = agent_key_made_by(&r, r.w.user).await;
    r.quarantine("weather").await;
    let SubjectCredential::Key { id, .. } = &bot.credential else {
        panic!("a key");
    };
    r.call(&bot, "ask_weather", json!({"message": "x"})).await;
    // Someone acting as the agent.
    let session = Uuid::new_v4();
    let acting = Subject {
        credential: SubjectCredential::Delegated {
            session,
            person: r.ben,
        },
        ..bot.clone()
    };
    r.call(&acting, "ask_weather", json!({"message": "x"}))
        .await;

    let rows = r.records().await;
    let seen: Vec<_> = rows
        .iter()
        .map(|row| {
            (
                row.actor_kind.as_str(),
                row.actor_id,
                row.on_behalf_of_id,
                row.credential_kind.as_deref().unwrap(),
                row.credential_id.clone().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                "agent",
                Some(bot.user),
                Some(r.w.user),
                "key",
                id.to_string()
            ),
            (
                "agent",
                Some(bot.user),
                Some(r.ben),
                "session",
                session.to_string()
            ),
        ]
    );
}

#[tokio::test]
async fn a_poll_refused_for_a_quarantine_is_recorded() {
    let mut r = rig(vec![], &[Agent::new("weather")], quick()).await;
    // The watch doesn't get there first: the next poll's own check does.
    r.tools.watch_every = Duration::from_secs(60);
    let ana = r.session(r.w.user);
    let (answer, ()) = tokio::join!(
        r.call(
            &ana,
            "ask_weather",
            json!({"message": "later:5000:done:late"})
        ),
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            r.quarantine("weather").await;
        }
    );
    assert!(is_error(&answer), "{}", text(&answer));
    let rows = r.records().await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].reason.as_deref(), Some("server_quarantined"));
}

// ---- The records of the agent requests a tool call makes (D372, D373) ----

/// The request ID a tool call has, as the public route's guard makes them.
const PARENT: &str = "0123456789abcdef0123456789abcdef";
const LATER_PARENT: &str = "fedcba9876543210fedcba9876543210";

impl Rig {
    /// A call the gateway said the request ID of.
    async fn call_as_part_of(
        &self,
        parent: &str,
        who: &Subject,
        name: &str,
        args: Value,
    ) -> CallToolResult {
        let mut call = Call::new(who.clone());
        call.parent = Some(parent.to_owned());
        let args = args.as_object().cloned().unwrap_or_default();
        self.tools.call(call, name, args).await
    }

    async fn calls(&self) -> Vec<sekisho_testkit::audit::CallRow> {
        self.hooks.audit.flush().await;
        sekisho_testkit::audit::calls(self.w.store.pool()).await
    }
}

#[tokio::test]
async fn every_agent_request_of_a_tool_call_names_it_as_parent() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let ana = r.session(r.w.user);
    // The stream breaks, so Sekisho asks the agent again for the same call.
    let answer = r
        .call_as_part_of(PARENT, &ana, "ask_weather", json!({"message": "drop"}))
        .await;
    assert!(!is_error(&answer), "{}", text(&answer));
    let first = r.calls().await;
    let methods: Vec<_> = first.iter().map(|c| c.a2a_method.as_deref()).collect();
    assert_eq!(
        methods[..2],
        [Some("SendStreamingMessage"), Some("SubscribeToTask")],
        "{methods:?}"
    );
    for call in &first {
        assert_eq!(call.kind, "agent");
        assert_eq!(call.parent_request_id.as_deref(), Some(PARENT), "{call:?}");
        assert_eq!(call.actor_id, Some(r.w.user));
        assert_eq!(call.credential_kind.as_deref(), Some("session"));
        assert_eq!(call.target_name.as_deref(), Some("weather"));
    }
    // Each has an ID of its own.
    let ids: std::collections::HashSet<_> = first.iter().map(|c| &c.request_id).collect();
    assert_eq!(ids.len(), first.len());

    // The answer fetched later is another tool call.
    let fetched = r
        .call_as_part_of(
            LATER_PARENT,
            &ana,
            "agent_result",
            json!({"conversation_id": conversation_id(&answer)}),
        )
        .await;
    assert!(!is_error(&fetched), "{}", text(&fetched));
    let all = r.calls().await;
    assert!(all.len() > first.len(), "{all:?}");
    for call in &all[first.len()..] {
        assert_eq!(call.a2a_method.as_deref(), Some("GetTask"));
        assert_eq!(call.parent_request_id.as_deref(), Some(LATER_PARENT));
    }
}

#[tokio::test]
async fn a_tool_call_whose_id_isnt_known_gives_its_agent_requests_no_parent() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let ana = r.session(r.w.user);
    r.call(&ana, "ask_weather", json!({"message": "say:hi"}))
        .await;
    let calls = r.calls().await;
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].parent_request_id, None);
}

#[tokio::test]
async fn an_agent_calls_end_row_has_its_request_id() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let ana = r.session(r.w.user);
    let said = json!({"message": "say:zq4711 answered"});
    let answer = r.call_as_part_of(PARENT, &ana, "ask_weather", said).await;
    assert!(!is_error(&answer), "{}", text(&answer));
    let calls = r.calls().await;
    assert_eq!(calls.len(), 1, "{calls:?}");
    let ends = r.ends().await;
    assert_eq!(ends.len(), 1, "{ends:?}");
    let end = &ends[0];
    assert_eq!(end.event, "agent.call_ended");
    assert_eq!(end.request_id, calls[0].request_id);
    assert_ne!(end.request_id.as_deref(), Some(PARENT));
    assert_eq!(end.outcome, "success");
    assert_eq!(end.actor_id, Some(r.w.user));
    let details: Value = serde_json::from_str(&end.details).unwrap();
    assert_eq!(details["status"], 200);
    assert!(details["duration_ms"].is_u64(), "{details}");
    // Neither row holds what was asked or answered.
    for text in [&end.text, &calls[0].text] {
        assert!(!text.contains("zq4711"), "{text}");
    }
}

#[tokio::test]
async fn an_agent_that_never_answers_leaves_an_end_row_without_a_status() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let mut call = Call::new(r.session(r.w.user));
    // The person gives up before the agent says anything.
    call.cancelled = Box::pin(tokio::time::sleep(Duration::from_millis(400)));
    let args = json!({"message": "wait:20000:say:late"});
    r.tools
        .call(call, "ask_weather", args.as_object().cloned().unwrap())
        .await;
    let calls = r.calls().await;
    assert_eq!(calls.len(), 1, "{calls:?}");
    let ends = r.ends().await;
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!(ends[0].event, "agent.call_ended");
    assert_eq!(ends[0].request_id, calls[0].request_id);
    assert_eq!(ends[0].outcome, "unknown");
    let details: Value = serde_json::from_str(&ends[0].details).unwrap();
    assert!(details.get("status").is_none(), "{details}");
}

#[tokio::test]
async fn an_agents_answer_cut_off_ends_unknown_with_its_status() {
    let r = rig(vec![], &[Agent::new("weather").streaming()], quick()).await;
    let ana = r.session(r.w.user);
    r.call(&ana, "ask_weather", json!({"message": "drop"}))
        .await;
    let calls = r.calls().await;
    let ends = r.ends().await;
    // One end for each request, whatever became of it.
    assert_eq!(ends.len(), calls.len(), "{ends:?}");
    let of = |method: &str| {
        let call = calls
            .iter()
            .find(|c| c.a2a_method.as_deref() == Some(method))
            .unwrap();
        let end = ends
            .iter()
            .find(|e| e.request_id == call.request_id)
            .unwrap();
        let details: Value = serde_json::from_str(&end.details).unwrap();
        (end.outcome.clone(), details["status"].clone())
    };
    assert_eq!(
        of("SendStreamingMessage"),
        ("unknown".to_owned(), json!(200))
    );
    assert_eq!(of("SubscribeToTask"), ("success".to_owned(), json!(200)));
}

#[tokio::test]
async fn the_record_of_an_agent_acting_for_someone_names_both() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let (bot, _) = agent_key_made_by(&r, r.w.user).await;
    allow_a2a(&r, "bot", "weather").await;
    let SubjectCredential::Key { id, .. } = &bot.credential else {
        panic!("a key");
    };
    let answer = r
        .call(&bot, "ask_weather", json!({"message": "say:hi"}))
        .await;
    assert!(!is_error(&answer), "{}", text(&answer));
    let calls = r.calls().await;
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].actor_kind, "agent");
    assert_eq!(calls[0].actor_id, Some(bot.user));
    assert_eq!(calls[0].on_behalf_of_id, Some(r.w.user));
    assert_eq!(calls[0].credential_kind.as_deref(), Some("key"));
    assert_eq!(calls[0].credential_id, Some(id.to_string()));
    // And the grant that let it call the agent.
    assert!(calls[0].grant_id.is_some(), "{:?}", calls[0]);
}

/// Calls `ask_weather` through the services listener, with `ids` as the
/// request ID headers.
async fn ask_over_http(router: &axum::Router, subject: &str, ids: &[&str]) {
    use tower::ServiceExt;
    let mut request = http::Request::builder()
        .method("POST")
        .uri("/mcp/dev")
        .header("host", "sekisho:9082")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-11-25")
        .header("x-sekisho-subject", subject)
        .header("user-agent", "claude-cli/2.1.300 (external, cli)")
        .header(
            "traceparent",
            "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        );
    for id in ids {
        request = request.header("x-sekisho-request", *id);
    }
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": "ask_weather", "arguments": { "message": "say:hi" } },
    });
    let request = request
        .body(axum::body::Body::from(body.to_string()))
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), 200);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("\"text\":\"hi\""), "{text}");
}

#[tokio::test]
async fn a_tool_calls_id_is_taken_only_when_it_is_one_sekisho_made() {
    let r = rig(vec![], &[Agent::new("weather")], quick()).await;
    let secrets = r.w.store.gateway_secrets(&r.w.sb).await.unwrap();
    let subject = sekisho_core::subject_token::issue(
        &secrets.subject_key,
        &r.session(r.w.user),
        OffsetDateTime::now_utc(),
    );
    let router = sekisho_mcp::services::router(
        r.w.state.clone(),
        std::sync::Arc::new(secrets),
        r.tools.clone(),
    );
    ask_over_http(&router, &subject, &[PARENT]).await;
    for ids in [
        &[][..],
        &[PARENT, LATER_PARENT],
        &[PARENT, PARENT],
        &["0123456789ABCDEF0123456789ABCDEF"],
        &["0123456789abcdef"],
        &["my-own-id"],
        &[""],
    ] {
        ask_over_http(&router, &subject, ids).await;
    }
    let calls = r.calls().await;
    let parents: Vec<_> = calls.iter().map(|c| c.parent_request_id.clone()).collect();
    let mut expected = vec![None; 8];
    expected[0] = Some(PARENT.to_owned());
    assert_eq!(parents, expected);
    // What the request says about its client is recorded too.
    assert_eq!(
        calls[0].user_agent.as_deref(),
        Some("claude-cli/2.1.300 (external, cli)")
    );
    assert_eq!(
        calls[0].trace_id.as_deref(),
        Some("4bf92f3577b34da6a3ce929d0e0e4736")
    );
}

/// The gateway tells its clients that it has prompts and resources, and asks
/// every server for them. An error from this one would be the client's answer
/// where no other server has any.
#[tokio::test]
async fn prompts_and_resources_are_empty_lists_not_errors() {
    use tower::ServiceExt;
    let r = rig(vec![], &[], quick()).await;
    let secrets = r.w.store.gateway_secrets(&r.w.sb).await.unwrap();
    let subject = sekisho_core::subject_token::issue(
        &secrets.subject_key,
        &r.session(r.w.user),
        OffsetDateTime::now_utc(),
    );
    let router = sekisho_mcp::services::router(
        r.w.state.clone(),
        std::sync::Arc::new(secrets),
        r.tools.clone(),
    );
    let lists = [
        ("prompts/list", "prompts"),
        ("resources/list", "resources"),
        ("resources/templates/list", "resourceTemplates"),
    ];
    let old = ("2025-11-25", json!({}));
    let new = (
        "2026-07-28",
        json!({ "_meta": {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
        } }),
    );
    for ((version, params), (method, list)) in [old, new]
        .iter()
        .flat_map(|v| lists.iter().map(move |l| (v, *l)))
    {
        let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let request = http::Request::builder()
            .method("POST")
            .uri("/mcp/dev")
            .header("host", "sekisho:9082")
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", *version)
            .header("mcp-method", method)
            .header("x-sekisho-subject", &subject)
            .body(axum::body::Body::from(body.to_string()))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), 200, "{version} {method}");
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains(&format!("\"{list}\":[]")),
            "{version} {method}: {text}"
        );
        assert!(!text.contains("\"error\""), "{version} {method}: {text}");
    }
}
