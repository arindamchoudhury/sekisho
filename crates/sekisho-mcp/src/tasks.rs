//! Long agent calls as MCP tasks (D107, D268, D319).
//!
//! A client that declares `io.modelcontextprotocol/tasks` **on a request** is
//! given a task instead of an answer when the agent has named its task but
//! not answered within [`TASK_AFTER`]. The MCP task's ID is the call's
//! `conversation_id`, so nothing new is stored and any replica can answer the
//! polls. `tasks/get` asks the agent with one `GetTask` and maps what it says
//! as a plain call would (`present`); `tasks/cancel` sends `CancelTask`,
//! because the person asked for it.
//!
//! Every request goes through the same checks as a call on the A2A route
//! (`admit`, on the exact bytes sent), and a person or agent that is gone
//! ends the task, as it ends a call.
//!
//! How an agent's states are shown (D320):
//!
//! | The agent's task | The MCP task |
//! |---|---|
//! | submitted, working | `working` |
//! | completed, input-required, auth-required, failed, rejected | `completed`, with the result a plain call gives (an error result for the last three, since the spec counts an `isError` result as completed) |
//! | canceled | `cancelled` |
//! | the agent unreachable | `working`, with a note: a poll that failed is tried again |
//! | an answer that is no good, or no longer reachable | `failed` |

use std::time::Duration;

use rmcp::ErrorData as McpError;
use rmcp::model::{
    CallToolResult, CreateTaskResult, DetailedTask, GetTaskResult, JsonObject, Task, TaskPayload,
    TaskStatus,
};
use sekisho_a2a::client::{Client, ClientError, Outcome, State, permanent};
use sekisho_core::subject_token::Subject;
use sekisho_hooks::context::RequestContext;
use sekisho_store::{Conversation, EnvAgent};
use serde_json::json;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::watch;
use tracing::warn;
use uuid::Uuid;

use super::{Call, LOST_AGENT, NO_AGENT, Saw, Tools, UNAVAILABLE, Via, Who, describe_error, fail};

/// How long a call waits for an answer before a client that supports tasks
/// is given a task instead.
pub const TASK_AFTER: Duration = Duration::from_secs(10);

/// How often a client is asked to poll.
pub const POLL_INTERVAL_MS: u64 = 5000;

/// The same for a task that isn't the caller's, never was, or has expired.
const UNKNOWN_TASK: &str = "There is no such task.";

/// What a tool call came to.
pub enum Called {
    /// The answer, as a plain call gives it.
    Result(CallToolResult),
    /// The call became a task (only for a client that declared tasks).
    Task(CreateTaskResult),
}

fn unknown() -> McpError {
    McpError::invalid_params(UNKNOWN_TASK, None)
}

fn unavailable() -> McpError {
    McpError::internal_error(UNAVAILABLE, None)
}

fn iso(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).unwrap_or_default()
}

/// The task as the client sees it: its ID is the conversation's, and it
/// lives as long as the conversation does.
fn task_of(id: Uuid, status: TaskStatus, conversation: &Conversation, now: OffsetDateTime) -> Task {
    let ttl = (conversation.expires_at - now).whole_milliseconds().max(0);
    Task::new(
        id.to_string(),
        status,
        iso(conversation.created_at),
        iso(now),
    )
    .with_ttl_ms(u64::try_from(ttl).unwrap_or(0))
    .with_poll_interval_ms(POLL_INTERVAL_MS)
}

fn failed(task: Task, reason: &str) -> GetTaskResult {
    let error = json!({ "code": -32603, "message": reason });
    GetTaskResult::new(DetailedTask::new(
        task.with_status_message(reason),
        TaskPayload::Failed {
            error: error.as_object().cloned().unwrap_or_default(),
        },
    ))
}

/// A task the caller owns, found by its ID.
struct Found {
    id: Uuid,
    who: Who,
    agent: Option<EnvAgent>,
    conversation: Conversation,
    /// The agent's own ID of the task.
    task: String,
}

impl Tools {
    /// Like [`Tools::call`], but a call by a client that declared tasks
    /// (`call.tasks`) may become one.
    pub async fn call_or_task(&self, call: Call, name: &str, args: JsonObject) -> Called {
        self.dispatch(call, name, args).await
    }

    /// Ready once the call should become a task: after [`Tools::task_after`],
    /// as soon as the agent has named its task.
    pub(super) async fn becomes_task(&self, enabled: bool, mut named: watch::Receiver<bool>) {
        if !enabled {
            return std::future::pending().await;
        }
        tokio::time::sleep(self.task_after).await;
        let gone = named.wait_for(|named| *named).await.is_err();
        if gone {
            std::future::pending::<()>().await;
        }
    }

    /// The task a call that stopped waiting became.
    pub(super) async fn task_for(&self, who: &Who, agent: &EnvAgent, saw: &Saw<'_>) -> Called {
        let Some(id) = saw.conversation else {
            return fail(UNAVAILABLE);
        };
        let now = self.now();
        match self
            .mcp
            .store
            .conversation(id, who.caller.user, agent.entry_id, who.env_id, now)
            .await
        {
            Ok(Some(conversation)) => Called::Task(CreateTaskResult::new(task_of(
                id,
                TaskStatus::Working,
                &conversation,
                now,
            ))),
            Ok(None) => fail(super::UNKNOWN_CONVERSATION),
            Err(error) => {
                warn!(%error, "making a task of a call failed");
                fail(UNAVAILABLE)
            }
        }
    }

    async fn find(&self, subject: &Subject, task_id: &str) -> Result<Found, McpError> {
        let who = self.who(subject).await.map_err(|error| {
            warn!(%error, "a task request couldn't read the environment");
            unavailable()
        })?;
        // Not an ID Sekisho made, another person's and an expired one all
        // look the same.
        let id = Uuid::parse_str(task_id).map_err(|_| unknown())?;
        let now = self.now();
        let store = &self.mcp.store;
        let read = |error| {
            warn!(%error, "a task request couldn't read the conversation");
            unavailable()
        };
        let entry = store
            .conversation_entry(id, who.caller.user, who.env_id, now)
            .await
            .map_err(read)?
            .ok_or_else(unknown)?;
        let conversation = store
            .conversation(id, who.caller.user, entry, who.env_id, now)
            .await
            .map_err(read)?
            .ok_or_else(unknown)?;
        let task = conversation.task_id.clone().ok_or_else(unknown)?;
        let agent = self
            .agents(&who)
            .await
            .map_err(|error| {
                warn!(%error, "a task request couldn't read the agents");
                unavailable()
            })?
            .into_iter()
            .find(|agent| agent.entry_id == entry);
        Ok(Found {
            id,
            who,
            agent,
            conversation,
            task,
        })
    }

    /// Why the task can go no further: its agent or its caller is gone.
    fn gone(&self, found: &Found) -> Option<String> {
        match &found.agent {
            None => Some(LOST_AGENT.to_owned()),
            Some(agent) => self.lost(&found.who, &agent.target),
        }
    }

    /// `tasks/get`: how the task is now, from one `GetTask`.
    pub async fn task_get(
        &self,
        subject: &Subject,
        context: &RequestContext,
        task_id: &str,
    ) -> Result<GetTaskResult, McpError> {
        let found = self.find(subject, task_id).await?;
        let now = self.now();
        let task = |status| task_of(found.id, status, &found.conversation, now);
        if let Some(reason) = self.gone(&found) {
            return Ok(failed(task(TaskStatus::Failed), &reason));
        }
        let Some(agent) = &found.agent else {
            return Ok(failed(task(TaskStatus::Failed), LOST_AGENT));
        };
        let Some(interface) = agent.callable().cloned() else {
            return Ok(failed(task(TaskStatus::Failed), NO_AGENT));
        };
        let transport = Via {
            tools: self,
            who: &found.who,
            target: &agent.target,
            // A poll or a cancel belongs to no tool call (D373).
            origin: found.who.origin(&self.hooks.cache, context),
        };
        let client = Client {
            version: interface.version,
            transport: &transport,
            settings: self.settings,
        };
        let mut saw = self.saw_for(&found, agent);
        let peeked = client
            .peek(
                &found.task,
                found.conversation.context_id.as_deref(),
                &mut saw,
            )
            .await;
        let detailed = match peeked {
            Ok(Outcome::Done(answer)) if answer.state == State::Canceled => DetailedTask::new(
                task(TaskStatus::Cancelled).with_status_message("The agent's task was canceled."),
                TaskPayload::Cancelled,
            ),
            Ok(Outcome::Done(answer)) => {
                let result = self.answered(&found.who, agent, &saw, answer).await;
                let result = serde_json::to_value(&result).unwrap_or_default();
                DetailedTask::new(
                    task(TaskStatus::Completed),
                    TaskPayload::Completed {
                        result: result.as_object().cloned().unwrap_or_default(),
                    },
                )
            }
            Ok(Outcome::StillWorking { .. }) => {
                DetailedTask::new(task(TaskStatus::Working), TaskPayload::Working)
            }
            // A poll that failed is tried again, as the agent's client does.
            Err(error @ ClientError::Unreachable(_)) if !permanent(&error) => DetailedTask::new(
                task(TaskStatus::Working).with_status_message(
                    "Sekisho couldn't reach the agent just now. It will ask again.",
                ),
                TaskPayload::Working,
            ),
            Err(error) => return Ok(failed(task(TaskStatus::Failed), &describe_error(&error))),
        };
        Ok(GetTaskResult::new(detailed))
    }

    /// `tasks/cancel`: sends `CancelTask`, because the person asked for it.
    pub async fn task_cancel(
        &self,
        subject: &Subject,
        context: &RequestContext,
        task_id: &str,
    ) -> Result<(), McpError> {
        let found = self.find(subject, task_id).await?;
        if let Some(reason) = self.gone(&found) {
            return Err(McpError::invalid_request(reason, None));
        }
        let Some(agent) = &found.agent else {
            return Err(McpError::invalid_request(LOST_AGENT, None));
        };
        let Some(interface) = agent.callable().cloned() else {
            return Err(McpError::invalid_request(NO_AGENT, None));
        };
        let transport = Via {
            tools: self,
            who: &found.who,
            target: &agent.target,
            // A poll or a cancel belongs to no tool call (D373).
            origin: found.who.origin(&self.hooks.cache, context),
        };
        let client = Client {
            version: interface.version,
            transport: &transport,
            settings: self.settings,
        };
        let mut saw = self.saw_for(&found, agent);
        client.cancel(&found.task, &mut saw).await.map_err(|error| {
            McpError::internal_error(
                format!(
                    "The agent didn't cancel the task: {}",
                    describe_error(&error)
                ),
                None,
            )
        })
    }

    /// `tasks/update` answers an input request of a task, and a task here
    /// never makes one: an agent that needs input ends it with a result that
    /// asks for it.
    pub fn task_update_refused() -> McpError {
        McpError::invalid_params(
            "This task asks for no input, so there is nothing to update. If the agent needs \
             your reply, the task's result says so; answer it with the ask tool.",
            None,
        )
    }

    /// What the agent's answers are recorded as, for a task request.
    fn saw_for<'a>(&'a self, found: &'a Found, agent: &'a EnvAgent) -> Saw<'a> {
        Saw {
            tools: self,
            who: &found.who,
            agent,
            conversation: Some(found.id),
            progress: None,
            task: None,
            named: watch::channel(true).0,
        }
    }
}
