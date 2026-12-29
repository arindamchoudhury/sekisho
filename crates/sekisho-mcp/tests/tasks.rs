//! Long agent calls as MCP tasks (D107, D268, D319): a client that declares
//! `io.modelcontextprotocol/tasks` on a request gets a task when the agent
//! has named its task but not answered within `task_after`; `tasks/get`,
//! `tasks/cancel` and `tasks/update` then work on the conversation's ID. The
//! tests call the tools as plain functions, as `tools.rs` does.

mod common;
#[path = "common/world.rs"]
mod world;

use std::time::Duration;

use rmcp::model::{CallToolResult, ErrorCode};
use sekisho_a2a::client::Settings;
use sekisho_core::audit::AuditContext;
use sekisho_core::subject_token::{Subject, SubjectCredential};
use sekisho_hooks::authz::HooksState;
use sekisho_mcp::tools::{Call, Called, Tools, unknown_client};
use sekisho_store::EntryKey;
use serde_json::{Value, json};
use time::OffsetDateTime;
use tokio::sync::watch;
use uuid::Uuid;
use world::{Agent, World, env, world};

use sekisho_catalog::names::{EntryKind, EntryName, SourceName};

struct Rig {
    w: World,
    hooks: HooksState,
    tools: Tools,
    _stop: watch::Sender<bool>,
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

fn tools_for(w: &World, hooks: &HooksState) -> (Tools, watch::Sender<bool>) {
    let (stop, shutdown) = watch::channel(false);
    let mut tools = Tools::new(w.state.clone(), hooks.clone(), quick(), shutdown);
    tools.watch_every = Duration::from_millis(100);
    tools.task_after = Duration::from_millis(300);
    (tools, stop)
}

async fn rig(agents: &[Agent<'_>]) -> Rig {
    let w = world(vec![], true).await;
    w.set_agents(agents).await;
    let ben = sekisho_testkit::people::person(&w.store, "ben@example.com", &["eng"]).await;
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
    let (tools, stop) = tools_for(&w, &hooks);
    Rig {
        w,
        hooks,
        tools,
        _stop: stop,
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

    /// Another replica: its own state, the same database.
    fn replica(&self) -> (Tools, watch::Sender<bool>) {
        let state = self.w.state.clone();
        let (stop, shutdown) = watch::channel(false);
        let mut tools = Tools::new(state, self.hooks.clone(), quick(), shutdown);
        tools.watch_every = Duration::from_millis(100);
        tools.task_after = Duration::from_millis(300);
        (tools, stop)
    }

    /// A call by a client that declared tasks.
    async fn ask(&self, who: &Subject, agent: &str, message: &str) -> Called {
        let mut call = Call::new(who.clone());
        call.tasks = true;
        self.tools
            .call_or_task(
                call,
                &format!("ask_{agent}"),
                json!({ "message": message }).as_object().cloned().unwrap(),
            )
            .await
    }

    /// A call by a client that didn't.
    async fn ask_plain(&self, who: &Subject, agent: &str, message: &str) -> Called {
        self.tools
            .call_or_task(
                Call::new(who.clone()),
                &format!("ask_{agent}"),
                json!({ "message": message }).as_object().cloned().unwrap(),
            )
            .await
    }

    /// The task a call became.
    async fn task_of(&self, who: &Subject, agent: &str, message: &str) -> Value {
        match self.ask(who, agent, message).await {
            Called::Task(task) => serde_json::to_value(task).unwrap(),
            Called::Result(result) => panic!("expected a task, got {}", text(&result)),
        }
    }

    async fn get(&self, who: &Subject, id: &str) -> Result<Value, rmcp::ErrorData> {
        self.tools
            .task_get(who, &unknown_client(), id)
            .await
            .map(|got| serde_json::to_value(got).unwrap())
    }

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

    async fn methods(&self, agent: &str) -> Vec<String> {
        self.log(agent)
            .await
            .iter()
            .filter_map(|entry| {
                let body: Value = serde_json::from_str(entry["body"].as_str()?).ok()?;
                Some(body["method"].as_str()?.to_owned())
            })
            .collect()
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

fn text(r: &CallToolResult) -> String {
    r.content
        .iter()
        .map(|b| serde_json::to_value(b).unwrap())
        .filter(|b| b["type"] == "text")
        .map(|b| b["text"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text of a task's result, as the model would read it.
fn result_text(task: &Value) -> String {
    task["result"]["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn id_of(task: &Value) -> String {
    task["taskId"].as_str().unwrap().to_owned()
}

async fn wait_ms(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

#[tokio::test]
async fn a_client_that_declares_tasks_gets_one_once_the_agent_has_named_its_task() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let started = std::time::Instant::now();
    let task = r.task_of(&ana, "weather", "later:2000:done:sunny").await;
    assert!(
        started.elapsed() < Duration::from_millis(1500),
        "the call didn't wait for the answer: {:?}",
        started.elapsed()
    );
    assert_eq!(task["resultType"], "task");
    assert_eq!(task["status"], "working");
    assert_eq!(task["pollIntervalMs"], 5000);
    // The ID is Sekisho's own conversation ID, not the agent's task ID.
    let id = id_of(&task);
    assert!(Uuid::parse_str(&id).is_ok(), "{id}");
    assert!(!id.contains("task-weather"), "{id}");
    // It lives as long as the conversation: 30 days from its last use.
    let ttl = task["ttlMs"].as_u64().unwrap();
    let days = 24 * 3600 * 1000u64;
    assert!(ttl > 29 * days && ttl <= 30 * days, "{ttl}");

    let working = r.get(&ana, &id).await.unwrap();
    assert_eq!(working["status"], "working");
    assert_eq!(working["resultType"], "complete");

    wait_ms(2200).await;
    let done = r.get(&ana, &id).await.unwrap();
    assert_eq!(done["status"], "completed", "{done}");
    assert_ne!(done["result"]["isError"], json!(true), "{done}");
    let said = result_text(&done);
    assert!(said.contains("sunny"), "{said}");
    // A plain call's answer names the conversation, and so does this.
    assert!(said.contains(&format!("conversation_id: {id}")), "{said}");
}

#[tokio::test]
async fn a_client_that_doesnt_declare_tasks_on_that_request_gets_a_plain_answer() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let Called::Result(answer) = r.ask_plain(&ana, "weather", "later:900:done:sunny").await else {
        panic!("a client that didn't declare tasks was given one");
    };
    assert!(text(&answer).contains("sunny"), "{}", text(&answer));
    // The declaration is read on each request: the same person, declaring it
    // now, is given a task.
    assert!(matches!(
        r.ask(&ana, "weather", "later:900:done:sunny").await,
        Called::Task(_)
    ));
}

#[tokio::test]
async fn an_answer_before_the_time_is_a_plain_answer_even_for_a_client_with_tasks() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let Called::Result(answer) = r.ask(&ana, "weather", "later:100:done:sunny").await else {
        panic!("an answer that came at once became a task");
    };
    assert!(text(&answer).contains("sunny"), "{}", text(&answer));
}

#[tokio::test]
async fn an_agent_that_names_no_task_is_waited_for_as_in_a_plain_call() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    // The answer is a message, which names no task, and comes after the time
    // a task would have been made.
    let Called::Result(answer) = r.ask(&ana, "weather", "wait:900:say:late hello").await else {
        panic!("a call with no task to name became a task");
    };
    assert!(text(&answer).contains("late hello"), "{}", text(&answer));
}

#[tokio::test]
async fn every_state_of_an_agents_task_is_an_mcp_status() {
    // (what the agent does, MCP status, whether the result is an error, a
    // word the result has)
    let cases: [(&str, &str, Option<bool>, &str); 9] = [
        ("later:60000:done:x", "working", None, ""),
        ("later:500:state:submitted:queued", "working", None, ""),
        ("later:500:state:working:busy", "working", None, ""),
        (
            "later:500:done:the answer",
            "completed",
            Some(false),
            "the answer",
        ),
        (
            "later:500:needs:which city?",
            "completed",
            Some(false),
            "which city?",
        ),
        (
            "later:500:state:auth-required:sign in",
            "completed",
            Some(true),
            "sign-in",
        ),
        (
            "later:500:fail:it broke",
            "completed",
            Some(true),
            "it broke",
        ),
        (
            "later:500:state:rejected:not mine",
            "completed",
            Some(true),
            "rejected",
        ),
        ("later:500:state:canceled:stopped", "cancelled", None, ""),
    ];
    let check = async |version: Agent<'static>| {
        let name = version.name;
        let r = rig(&[version]).await;
        let ana = r.session(r.w.user);
        let mut ids = Vec::new();
        for (message, ..) in cases {
            ids.push(id_of(&r.task_of(&ana, name, message).await));
        }
        // One wait for all of them.
        wait_ms(700).await;
        for ((message, status, error, word), id) in cases.into_iter().zip(ids) {
            let got = r.get(&ana, &id).await.unwrap();
            let label = format!("{name}: {message}: {got}");
            assert_eq!(got["status"], status, "{label}");
            if let Some(error) = error {
                let said = result_text(&got);
                assert!(said.contains(word), "{label}: {said}");
                assert_eq!(
                    got["result"]["isError"].as_bool().unwrap_or(false),
                    error,
                    "{label}"
                );
            }
        }
    };
    tokio::join!(
        check(Agent::new("weather")),
        check(Agent::new("legacy").v03())
    );
}

#[tokio::test]
async fn an_agent_that_needs_input_ends_the_task_with_a_result_that_asks_for_it() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let task = r
        .task_of(&ana, "weather", "later:500:needs:which city?")
        .await;
    wait_ms(700).await;
    let got = r.get(&ana, &id_of(&task)).await.unwrap();
    assert_eq!(got["status"], "completed", "{got}");
    let said = result_text(&got);
    assert!(said.contains("which city?"), "{said}");
    assert!(said.contains("ask_weather"), "{said}");
    // And the conversation goes on with the person's reply, as after a plain
    // call: the answer is sent as the task's next message.
    let mut call = Call::new(ana.clone());
    call.tasks = true;
    let reply = r
        .tools
        .call_or_task(
            call,
            "ask_weather",
            json!({"message": "done:Paris is sunny", "conversation_id": id_of(&task)})
                .as_object()
                .cloned()
                .unwrap(),
        )
        .await;
    let Called::Result(reply) = reply else {
        panic!("an answer at once became a task");
    };
    assert!(text(&reply).contains("Paris is sunny"), "{}", text(&reply));
}

#[tokio::test]
async fn tasks_cancel_sends_cancel_task_to_the_agent_and_the_task_ends_canceled() {
    for agent in [Agent::new("weather"), Agent::new("legacy").v03()] {
        let name = agent.name;
        let method = if agent.v10 {
            "CancelTask"
        } else {
            "tasks/cancel"
        };
        let r = rig(&[agent]).await;
        let ana = r.session(r.w.user);
        let task = r.task_of(&ana, name, "later:60000:done:x").await;
        let id = id_of(&task);
        assert!(!r.methods(name).await.iter().any(|m| m == method));

        r.tools
            .task_cancel(&ana, &unknown_client(), &id)
            .await
            .unwrap();
        let methods = r.methods(name).await;
        assert!(methods.iter().any(|m| m == method), "{name}: {methods:?}");
        // The agent was told its own task's ID, not Sekisho's.
        let sent = r
            .log(name)
            .await
            .into_iter()
            .find(|e| e["body"].as_str().is_some_and(|b| b.contains(method)))
            .unwrap();
        assert!(
            !sent["body"].as_str().unwrap().contains(&id),
            "{name}: {sent}"
        );
        let got = r.get(&ana, &id).await.unwrap();
        assert_eq!(got["status"], "cancelled", "{name}: {got}");
    }
}

#[tokio::test]
async fn a_cancel_the_agent_refuses_is_an_error_and_the_task_goes_on() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let task = r
        .task_of(&ana, "weather", "later:60000:nocancel:done:x")
        .await;
    let id = id_of(&task);
    let error = r
        .tools
        .task_cancel(&ana, &unknown_client(), &id)
        .await
        .unwrap_err();
    assert!(
        error.message.contains("cannot be canceled"),
        "the person is told why: {}",
        error.message
    );
    assert!(
        r.methods("weather").await.iter().any(|m| m == "CancelTask"),
        "it was tried"
    );
    assert_eq!(r.get(&ana, &id).await.unwrap()["status"], "working");
}

#[tokio::test]
async fn tasks_update_is_refused_because_there_is_no_input_to_answer() {
    let error = Tools::task_update_refused();
    assert_eq!(error.code, ErrorCode::INVALID_PARAMS);
    assert!(error.message.contains("no input"), "{}", error.message);
}

#[tokio::test]
async fn another_persons_task_is_the_same_error_as_one_that_never_was() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let ben = r.session(r.ben);
    let task = r.task_of(&ana, "weather", "later:60000:done:x").await;
    let id = id_of(&task);
    let before = r.methods("weather").await.len();

    let never = Uuid::new_v4().to_string();
    for other in [id.as_str(), never.as_str(), "not-an-id"] {
        let get = r.get(&ben, other).await.unwrap_err();
        let cancel = r
            .tools
            .task_cancel(&ben, &unknown_client(), other)
            .await
            .unwrap_err();
        for error in [&get, &cancel] {
            assert_eq!(error.code, ErrorCode::INVALID_PARAMS, "{other}");
            assert_eq!(error.message, "There is no such task.", "{other}");
        }
    }
    // Nothing of Ben's reached the agent, and Ana still has her task.
    assert_eq!(r.methods("weather").await.len(), before);
    assert_eq!(r.get(&ana, &id).await.unwrap()["status"], "working");
}

#[tokio::test]
async fn an_agent_quarantined_between_polls_ends_the_task() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let task = r.task_of(&ana, "weather", "later:60000:done:x").await;
    // The agent is taken out of the environment.
    r.quarantine("weather").await;
    let got = r.get(&ana, &id_of(&task)).await.unwrap();
    assert_eq!(got["status"], "failed", "{got}");
    assert!(
        got["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no longer available"),
        "{got}"
    );
}

#[tokio::test]
async fn a_person_who_lost_access_between_polls_reaches_nothing() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let task = r.task_of(&ana, "weather", "later:60000:done:x").await;
    let id = id_of(&task);
    let before = r.methods("weather").await.len();

    r.w.store
        .set_disabled(
            &r.w.user,
            true,
            OffsetDateTime::now_utc(),
            &AuditContext::system(),
        )
        .await
        .unwrap();
    r.hooks.cache.reload(&r.w.store).await.unwrap();

    let got = r.get(&ana, &id).await.unwrap();
    assert_eq!(got["status"], "failed", "{got}");
    assert!(
        got["error"]["message"]
            .as_str()
            .unwrap()
            .contains("no longer have access"),
        "{got}"
    );
    assert!(
        r.tools
            .task_cancel(&ana, &unknown_client(), &id)
            .await
            .is_err()
    );
    assert_eq!(
        r.methods("weather").await.len(),
        before,
        "nothing was asked of the agent"
    );
}

#[tokio::test]
async fn a_poll_may_reach_another_replica() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let task = r.task_of(&ana, "weather", "later:700:done:sunny").await;
    let id = id_of(&task);
    let (replica, _stop) = r.replica();

    let working = serde_json::to_value(
        replica
            .task_get(&ana, &unknown_client(), &id)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(working["status"], "working");
    wait_ms(900).await;
    let done = serde_json::to_value(
        replica
            .task_get(&ana, &unknown_client(), &id)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(done["status"], "completed", "{done}");
    assert!(result_text(&done).contains("sunny"));
    // The message was sent once, and the answer was asked for with GetTask.
    let methods = r.methods("weather").await;
    assert_eq!(methods.iter().filter(|m| *m == "SendMessage").count(), 1);
    assert!(methods.iter().any(|m| m == "GetTask"), "{methods:?}");
}

#[tokio::test]
async fn agent_result_becomes_a_task_too_with_the_same_id() {
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    // A plain call that stops waiting leaves a working task behind.
    let settings = Settings {
        total: Duration::from_millis(500),
        ..quick()
    };
    let (stop, shutdown) = watch::channel(false);
    let short = Tools::new(r.w.state.clone(), r.hooks.clone(), settings, shutdown);
    let Called::Result(waiting) = short
        .call_or_task(
            Call::new(ana.clone()),
            "ask_weather",
            json!({"message": "later:2500:done:sunny"})
                .as_object()
                .cloned()
                .unwrap(),
        )
        .await
    else {
        panic!("not a task");
    };
    drop(stop);
    let said = text(&waiting);
    let at = said.find("conversation_id: ").unwrap() + "conversation_id: ".len();
    let conversation = said[at..at + 36].to_owned();

    let mut call = Call::new(ana.clone());
    call.tasks = true;
    let Called::Task(task) = r
        .tools
        .call_or_task(
            call,
            "agent_result",
            json!({ "conversation_id": conversation })
                .as_object()
                .cloned()
                .unwrap(),
        )
        .await
    else {
        panic!("agent_result with tasks declared didn't become a task");
    };
    assert_eq!(serde_json::to_value(task).unwrap()["taskId"], conversation);
}

#[tokio::test]
async fn an_agent_call_for_a_task_poll_or_cancel_has_no_parent() {
    const PARENT: &str = "0123456789abcdef0123456789abcdef";
    let r = rig(&[Agent::new("weather")]).await;
    let ana = r.session(r.w.user);
    let mut call = Call::new(ana.clone());
    call.tasks = true;
    call.parent = Some(PARENT.to_owned());
    let args = json!({ "message": "later:60000:done:x" });
    let Called::Task(task) = r
        .tools
        .call_or_task(call, "ask_weather", args.as_object().cloned().unwrap())
        .await
    else {
        panic!("a task");
    };
    let id = id_of(&serde_json::to_value(task).unwrap());
    let of_the_call = sekisho_testkit::audit::calls(r.w.store.pool());
    r.hooks.audit.flush().await;
    let of_the_call = of_the_call.await;
    assert!(!of_the_call.is_empty());
    for call in &of_the_call {
        assert_eq!(call.parent_request_id.as_deref(), Some(PARENT), "{call:?}");
    }

    r.get(&ana, &id).await.unwrap();
    r.tools
        .task_cancel(&ana, &unknown_client(), &id)
        .await
        .unwrap();
    r.hooks.audit.flush().await;
    let all = sekisho_testkit::audit::calls(r.w.store.pool()).await;
    let after = &all[of_the_call.len()..];
    let methods: Vec<_> = after.iter().map(|c| c.a2a_method.as_deref()).collect();
    assert!(methods.contains(&Some("GetTask")), "{methods:?}");
    assert!(methods.contains(&Some("CancelTask")), "{methods:?}");
    for call in after {
        assert_eq!(call.parent_request_id, None, "{call:?}");
    }
    // Every one of them has its end.
    let ends = sekisho_testkit::audit::rows_but_changes(r.w.store.pool()).await;
    let mut ended: Vec<_> = ends.iter().map(|e| e.request_id.clone()).collect();
    let mut called: Vec<_> = all.iter().map(|c| c.request_id.clone()).collect();
    ended.sort();
    called.sort();
    assert_eq!(ended, called);
}
