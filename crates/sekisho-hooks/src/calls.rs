//! What the hooks and Sekisho's MCP server share to record calls to MCP
//! tools and agents (D106, D365, D372, D373).

use std::sync::Arc;
use std::time::Instant;

use sekisho_core::audit::{Actor, AuditEvent, Credential, EnvRef, Outcome, Target};
use sekisho_core::coding_tool::ToolInfo;
use sekisho_store::EnvAgent;
use sekisho_store::audit::AuditWriter;
use serde_json::json;
use time::OffsetDateTime;

use crate::context::RequestContext;

/// What gives the time a record says.
pub type Clock = Arc<dyn Fn() -> OffsetDateTime + Send + Sync>;

/// Who makes a call and with what, for its records.
#[derive(Clone, Debug)]
pub struct CallOrigin {
    pub actor: Actor,
    pub credential: Option<Credential>,
    pub tool: ToolInfo,
    pub user_agent: Option<String>,
    pub trace_id: Option<String>,
    /// For an agent call made for an MCP tool call: that call's request ID.
    pub parent: Option<String>,
}

impl CallOrigin {
    /// A request that is no part of a tool call.
    pub fn new(actor: Actor, credential: Option<Credential>, context: &RequestContext) -> Self {
        Self {
            actor,
            credential,
            tool: context.tool.clone(),
            user_agent: context.user_agent.clone(),
            trace_id: context.trace_id.clone(),
            parent: None,
        }
    }
}

/// Whether `id` is one Sekisho gives a request: 32 lowercase hex digits. What
/// carries an ID between Sekisho's parts is checked with this, so a value
/// that isn't one is never recorded as one.
pub fn is_request_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The entry of `agent`, as a record names it.
pub fn agent_target(agent: &EnvAgent) -> Target {
    Target {
        kind: "a2a_agent",
        id: Some(agent.entry_id.to_string()),
        name: Some(agent.target.clone()),
    }
}

/// How long since `started`, as records keep it.
pub(crate) fn elapsed_ms(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// A call to an agent that was let through and goes on. Dropping it records
/// how it ended (`agent.call_ended`), under the ID its record has. So it is
/// recorded once however it ends: whole, cut off, or with the task that ran
/// it cancelled.
pub struct AgentCallEnd {
    audit: AuditWriter,
    clock: Clock,
    origin: CallOrigin,
    environment: Option<EnvRef>,
    agent: Target,
    request_id: String,
    started: Instant,
    status: Option<u16>,
    whole: bool,
}

impl AgentCallEnd {
    pub fn new(
        (audit, clock): (AuditWriter, Clock),
        origin: CallOrigin,
        environment: Option<EnvRef>,
        agent: Target,
        request_id: String,
    ) -> Self {
        Self {
            audit,
            clock,
            origin,
            environment,
            agent,
            request_id,
            started: Instant::now(),
            status: None,
            whole: false,
        }
    }

    /// The agent answered with `status`.
    pub fn answered(&mut self, status: u16) {
        self.status = Some(status);
    }

    /// Its answer came whole, and Sekisho passed it on.
    pub fn whole(&mut self) {
        self.whole = true;
    }

    /// A refusal by status needs no body. Short of one, only a whole answer
    /// says how the call went. An error the agent words in a 200 isn't told
    /// apart: the answer came.
    fn outcome(&self) -> Outcome {
        match self.status {
            Some(status) if status >= 400 => Outcome::Failure,
            Some(_) if self.whole => Outcome::Success,
            _ => Outcome::Unknown,
        }
    }
}

impl Drop for AgentCallEnd {
    fn drop(&mut self) {
        let mut details = json!({ "duration_ms": elapsed_ms(self.started) });
        if let Some(status) = self.status {
            details["status"] = status.into();
        }
        let origin = &self.origin;
        let mut end = AuditEvent::new(
            "agent.call_ended",
            self.outcome(),
            origin.actor.clone(),
            (self.clock)(),
        )
        .with_target(self.agent.clone())
        .with_request_id(self.request_id.clone())
        .with_tool(origin.tool.clone())
        .with_details(details);
        if let Some(credential) = &origin.credential {
            end = end.with_credential(credential.clone());
        }
        if let Some(environment) = &self.environment {
            end = end.with_environment(environment.clone());
        }
        if let Some(user_agent) = &origin.user_agent {
            end = end.with_user_agent(user_agent);
        }
        if let Some(trace_id) = &origin.trace_id {
            end = end.with_trace_id(trace_id.clone());
        }
        self.audit.submit(end);
    }
}
