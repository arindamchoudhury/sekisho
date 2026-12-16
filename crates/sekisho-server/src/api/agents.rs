//! Agents (D334-D336): service accounts that people Run, Call and Manage.
//!
//! Admins make agents, disable and enable them, and give Call (D300). A
//! Manager edits an agent's description and A2A link, gives and takes Run and
//! Manage, and sets its budgets. A Run holder makes and rotates its keys
//! (`agent_keys`). Every route but the admin's own works out from the
//! caller's levels what they may do ([`levels`]): a person with no level on
//! an agent gets the answer for one that isn't there, so the answer names no
//! agent, and admins hold every level.
//!
//! What an agent reaches is not set here: only admins put an agent in a
//! group (the groups routes) and so give it environments, and nothing here
//! takes an environment or a group as a field.
//!
//! Each grant, take, disable, enable, link and budget change is a `tracing`
//! event of target `audit` (D345) naming the actor and the agent; plan 6 turns
//! them into records. They never carry a secret.

use std::collections::{BTreeSet, HashMap};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_catalog::names::{EntryKind, EntryName, SourceName};
use sekisho_core::agents::{AccessGrant, AgentLevel, Subject, held};
use sekisho_core::names::{AgentName, EnvName};
use sekisho_core::window::BudgetWindow;
use sekisho_store::{Agent, BudgetScope, EntryKey, FieldError, NewBudget};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use super::budgets::{BudgetBody, calendar_by_default, limit_and_window};
use super::keys::emails;
use super::me::not_usable;
use super::{ApiError, ApiJson, Fields, present};
use crate::app::AppState;
use crate::auth::Caller;

/// What the caller may do with one agent: the agent, its grants and the
/// levels they hold on it.
pub(crate) struct Standing {
    pub agent: Agent,
    pub grants: Vec<AccessGrant>,
    pub levels: BTreeSet<AgentLevel>,
}

impl Standing {
    /// `Denied` unless the caller holds `level`; admins hold all of them.
    pub fn require(&self, level: AgentLevel, to: &str) -> Result<(), ApiError> {
        if self.levels.contains(&level) {
            Ok(())
        } else {
            Err(ApiError::Denied(format!(
                "you need {} on this agent to {to}",
                level.as_str()
            )))
        }
    }

    /// Whether the caller can see the agent's grants, groups and budgets:
    /// they hold Manage, which admins do.
    fn manages(&self) -> bool {
        self.levels.contains(&AgentLevel::Manage)
    }
}

/// The caller's standing on the agent named in a path. A name that isn't an
/// agent's, an agent that isn't there and an agent the caller holds no level
/// on are all `NotFound`, so that nothing tells them apart. An admin holds
/// every level.
pub(crate) async fn levels(
    state: &AppState,
    caller: &Caller,
    name: &str,
) -> Result<Standing, ApiError> {
    let name = AgentName::parse(name).map_err(|_| ApiError::NotFound)?;
    let store = state.store();
    let agent = store.agent(&name).await?;
    let grants = store.agent_grants(&name).await?;
    let levels = held(&grants, caller.user.id, &caller.user.access(), caller.admin);
    if levels.is_empty() {
        return Err(ApiError::NotFound);
    }
    Ok(Standing {
        agent,
        grants,
        levels,
    })
}

fn level_names(levels: &BTreeSet<AgentLevel>) -> Vec<&'static str> {
    levels.iter().map(|l| l.as_str()).collect()
}

/// An agent's address as the API spells it: `a2a-agents/<source>/<name>`.
fn entry_text(entry: &EntryKey) -> String {
    format!(
        "{}/{}/{}",
        entry.kind.path_segment(),
        entry.source,
        entry.name
    )
}

/// `{"level": "run", "user": <id>, "email": ...}` or `{"level": ..., "group": ...}`.
#[derive(Serialize)]
pub struct GrantBody {
    level: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    user: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<String>,
}

fn grant_body(grant: &AccessGrant, emails: &HashMap<Uuid, String>) -> GrantBody {
    let (user, group) = match &grant.subject {
        Subject::User(id) => (Some(*id), None),
        Subject::Group(name) => (None, Some(name.clone())),
    };
    GrantBody {
        level: grant.level.as_str(),
        email: user.and_then(|id| emails.get(&id).cloned()),
        user,
        group,
    }
}

/// An agent. `levels` are the caller's; `grants`, `groups` and `budgets`
/// only for those who manage it.
#[derive(Serialize)]
pub struct AgentBody {
    id: Uuid,
    name: String,
    description: String,
    /// The A2A entry that is its address: `a2a-agents/<source>/<name>`.
    entry: Option<String>,
    disabled: bool,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    levels: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    grants: Option<Vec<GrantBody>>,
    /// The Sekisho groups it is in, which give it environments.
    #[serde(skip_serializing_if = "Option::is_none")]
    groups: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    budgets: Option<Vec<BudgetBody>>,
}

impl AgentBody {
    fn plain(agent: &Agent, levels: &BTreeSet<AgentLevel>) -> Self {
        Self {
            id: agent.id,
            name: agent.name.to_string(),
            description: agent.description.clone(),
            entry: agent.entry.as_ref().map(entry_text),
            disabled: agent.disabled,
            created_at: agent.created_at,
            levels: level_names(levels),
            grants: None,
            groups: None,
            budgets: None,
        }
    }
}

/// The agent's groups, as the caller who manages it sees them.
async fn groups_of(state: &AppState, agent: &Agent) -> Result<Vec<String>, ApiError> {
    Ok(state
        .store()
        .user(&agent.id)
        .await?
        .groups
        .iter()
        .map(ToString::to_string)
        .collect())
}

/// The agent's budgets: those whose person it is.
async fn budgets_of(state: &AppState, agent: &Agent) -> Result<Vec<BudgetBody>, ApiError> {
    Ok(state
        .store()
        .list_budgets()
        .await?
        .into_iter()
        .filter(|b| matches!(&b.scope, BudgetScope::Person { person, .. } if *person == agent.id))
        .map(Into::into)
        .collect())
}

/// The agent as the caller may see it.
async fn detail(state: &AppState, standing: &Standing) -> Result<AgentBody, ApiError> {
    let mut body = AgentBody::plain(&standing.agent, &standing.levels);
    if standing.manages() {
        let emails = emails(state).await?;
        body.grants = Some(
            standing
                .grants
                .iter()
                .map(|g| grant_body(g, &emails))
                .collect(),
        );
        body.groups = Some(groups_of(state, &standing.agent).await?);
        body.budgets = Some(budgets_of(state, &standing.agent).await?);
    }
    Ok(body)
}

fn audit_actor(action: &'static str, caller: &Caller, agent: &AgentName) {
    tracing::info!(
        target: "audit",
        action,
        actor = %caller.user.id,
        agent = %agent,
        "an agent was changed"
    );
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAgentBody {
    name: String,
    #[serde(default)]
    description: String,
}

/// `POST /agents`: an admin makes an agent.
pub async fn create(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    ApiJson(body): ApiJson<NewAgentBody>,
) -> Result<(StatusCode, Json<AgentBody>), ApiError> {
    let mut fields = Fields::default();
    let Some(name) = fields.check("name", AgentName::parse(&body.name)) else {
        return Err(fields.fail());
    };
    let agent = state
        .store()
        .create_agent(&name, &body.description, caller.user.id)
        .await?;
    audit_actor("agent.created", &caller, &name);
    let levels: BTreeSet<AgentLevel> = AgentLevel::ALL.into_iter().collect();
    let mut shown = AgentBody::plain(&agent, &levels);
    shown.grants = Some(Vec::new());
    shown.groups = Some(Vec::new());
    shown.budgets = Some(Vec::new());
    Ok((StatusCode::CREATED, Json(shown)))
}

/// `GET /agents`: every agent with its grants, groups and link, for admins.
pub async fn list(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Vec<AgentBody>>, ApiError> {
    let store = state.store();
    let agents = store.list_agents().await?;
    let emails = emails(&state).await?;
    let mut groups: HashMap<Uuid, Vec<String>> = HashMap::new();
    for (name, members) in store.list_groups().await? {
        for member in members {
            groups.entry(member).or_default().push(name.to_string());
        }
    }
    let mut body = Vec::with_capacity(agents.len());
    for agent in agents {
        let grants = store.agent_grants(&agent.name).await?;
        let levels = held(&grants, caller.user.id, &caller.user.access(), caller.admin);
        let mut shown = AgentBody::plain(&agent, &levels);
        shown.grants = Some(grants.iter().map(|g| grant_body(g, &emails)).collect());
        shown.groups = Some(groups.remove(&agent.id).unwrap_or_default());
        body.push(shown);
    }
    Ok(Json(body))
}

/// An agent the caller holds a level on, with their levels and nothing of
/// anyone else's.
#[derive(Serialize)]
pub struct MyAgentBody {
    name: String,
    description: String,
    entry: Option<String>,
    disabled: bool,
    levels: Vec<&'static str>,
}

/// `GET /me/agents`: the agents the caller holds a level on (an admin, every
/// agent), each with the caller's own levels.
pub async fn mine(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Vec<MyAgentBody>>, ApiError> {
    let store = state.store();
    let access = caller.user.access();
    let mut body = Vec::new();
    for agent in store.list_agents().await? {
        let grants = store.agent_grants(&agent.name).await?;
        let levels = held(&grants, caller.user.id, &access, caller.admin);
        if levels.is_empty() {
            continue;
        }
        body.push(MyAgentBody {
            name: agent.name.to_string(),
            description: agent.description,
            entry: agent.entry.as_ref().map(entry_text),
            disabled: agent.disabled,
            levels: level_names(&levels),
        });
    }
    Ok(Json(body))
}

/// `GET /agents/{name}`: for anyone who holds a level on it.
pub async fn get(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<Json<AgentBody>, ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    Ok(Json(detail(&state, &standing).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPatch {
    #[serde(default)]
    description: Option<String>,
    /// `"a2a-agents/<source>/<name>"`, or `null` to take the link away.
    #[serde(default, deserialize_with = "present")]
    entry: Option<Option<String>>,
}

/// An A2A entry's path as the API spells it.
fn parse_entry(text: &str) -> Result<EntryKey, ApiError> {
    let invalid = |why: &str| {
        ApiError::Validation(vec![FieldError::new(
            "entry",
            format!("{why}: use a2a-agents/<source>/<name>"),
        )])
    };
    let mut parts = text.split('/');
    let (Some(kind), Some(source), Some(name), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid("not an entry's path"));
    };
    if EntryKind::from_path_segment(kind) != Some(EntryKind::A2aAgent) {
        return Err(invalid("not an A2A agent"));
    }
    Ok(EntryKey {
        kind: EntryKind::A2aAgent,
        source: SourceName::parse(source).map_err(|e| invalid(&e.to_string()))?,
        name: EntryName::parse(name).map_err(|e| invalid(&e.to_string()))?,
    })
}

/// The store's refusal of a link. Another agent's name is told to admins
/// only: a Manager holds nothing on it.
fn link_refused(e: sekisho_store::StoreError, caller: &Caller) -> ApiError {
    match e {
        sekisho_store::StoreError::Conflict(_) if !caller.admin => {
            ApiError::Conflict("that entry is already an agent's address".to_owned())
        }
        e => e.into(),
    }
}

/// `PATCH /agents/{name}`: a Manager (or an admin) changes the description
/// and the A2A link.
pub async fn patch(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<AgentPatch>,
) -> Result<Json<AgentBody>, ApiError> {
    let mut standing = levels(&state, &caller, &name).await?;
    standing.require(AgentLevel::Manage, "edit it")?;
    let store = state.store();
    let agent_name = standing.agent.name.clone();
    // What can be refused without the store is refused before anything is
    // written, so that a PATCH that fails changes nothing. (The link can still
    // be refused by the store, after which the description is not written:
    // the link goes first.)
    let key = match &body.entry {
        Some(Some(text)) => Some(parse_entry(text)?),
        _ => None,
    };
    if let Some(description) = &body.description {
        sekisho_store::validate_description(description)?;
    }
    match &body.entry {
        Some(Some(text)) if standing.agent.entry != key => {
            let key = key.as_ref().expect("parsed above");
            standing.agent = store
                .set_agent_link(&agent_name, Some(key))
                .await
                .map_err(|e| link_refused(e, &caller))?;
            tracing::info!(
                target: "audit",
                action = "agent.linked",
                actor = %caller.user.id,
                agent = %agent_name,
                entry = %text,
                "an agent was linked to its A2A entry"
            );
        }
        Some(None) if standing.agent.entry.is_some() => {
            standing.agent = store.set_agent_link(&agent_name, None).await?;
            audit_actor("agent.unlinked", &caller, &agent_name);
        }
        _ => {}
    }
    if let Some(description) = &body.description
        && *description != standing.agent.description
    {
        standing.agent = store.update_agent(&agent_name, Some(description)).await?;
        audit_actor("agent.described", &caller, &agent_name);
    }
    Ok(Json(detail(&state, &standing).await?))
}

/// `POST /agents/{name}/disable` and `/enable`, for admins.
async fn set_disabled(
    state: AppState,
    caller: Caller,
    name: String,
    disabled: bool,
) -> Result<Json<AgentBody>, ApiError> {
    let mut standing = levels(&state, &caller, &name).await?;
    if standing.agent.disabled != disabled {
        standing.agent = state
            .store()
            .set_agent_disabled(&standing.agent.name, disabled)
            .await?;
        audit_actor(
            if disabled {
                "agent.disabled"
            } else {
                "agent.enabled"
            },
            &caller,
            &standing.agent.name,
        );
    }
    Ok(Json(detail(&state, &standing).await?))
}

pub async fn disable(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<Json<AgentBody>, ApiError> {
    set_disabled(state, caller, name, true).await
}

pub async fn enable(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<Json<AgentBody>, ApiError> {
    set_disabled(state, caller, name, false).await
}

/// Who a level is given to or taken from: one person or one group.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubjectBody {
    #[serde(default)]
    user: Option<String>,
    #[serde(default)]
    group: Option<String>,
}

fn subject(body: SubjectBody) -> Result<Subject, ApiError> {
    match (body.user, body.group) {
        (Some(user), None) => user
            .parse::<Uuid>()
            .map(Subject::User)
            .map_err(|_| ApiError::Validation(vec![FieldError::new("user", "not a user ID")])),
        (None, Some(group)) => Ok(Subject::Group(group)),
        _ => Err(ApiError::Validation(vec![FieldError::new(
            "user",
            "give exactly one of user and group",
        )])),
    }
}

/// The level in a path, and what the caller needs to give or take it: Call
/// only admins (D300); Run and Manage a Manager.
fn changeable(standing: &Standing, caller: &Caller, level: &str) -> Result<AgentLevel, ApiError> {
    let level = AgentLevel::parse(level).ok_or(ApiError::NotFound)?;
    match level {
        AgentLevel::Call if !caller.admin => Err(ApiError::Denied(
            "only admins give or take Call on an agent".to_owned(),
        )),
        AgentLevel::Call => Ok(level),
        AgentLevel::Run | AgentLevel::Manage => {
            standing.require(AgentLevel::Manage, "give or take Run and Manage")?;
            Ok(level)
        }
    }
}

fn audit_access(
    action: &'static str,
    caller: &Caller,
    agent: &AgentName,
    level: AgentLevel,
    subject: &Subject,
) {
    let (kind, who) = match subject {
        Subject::User(id) => ("user", id.to_string()),
        Subject::Group(name) => ("group", name.clone()),
    };
    tracing::info!(
        target: "audit",
        action,
        actor = %caller.user.id,
        agent = %agent,
        level = level.as_str(),
        subject_kind = kind,
        subject = %who,
        "an agent's access changed"
    );
}

/// `PUT /agents/{name}/access/{level}`: gives Run or Manage (a Manager) or
/// Call (an admin) to a person or a group. A person who is an agent is
/// refused by the store.
pub async fn give(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path((name, level)): Path<(String, String)>,
    ApiJson(body): ApiJson<SubjectBody>,
) -> Result<StatusCode, ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    let level = changeable(&standing, &caller, &level)?;
    let subject = subject(body)?;
    state
        .store()
        .grant_access(&standing.agent.name, level, &subject, caller.user.id)
        .await?;
    let already = standing.grants.contains(&AccessGrant {
        level,
        subject: subject.clone(),
    });
    if !already {
        audit_access(
            "agent_access.granted",
            &caller,
            &standing.agent.name,
            level,
            &subject,
        );
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /agents/{name}/access/{level}`: takes it away; not holding it is
/// fine.
pub async fn take(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path((name, level)): Path<(String, String)>,
    ApiJson(body): ApiJson<SubjectBody>,
) -> Result<StatusCode, ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    let level = changeable(&standing, &caller, &level)?;
    let subject = subject(body)?;
    state
        .store()
        .revoke_access(&standing.agent.name, level, &subject)
        .await?;
    let held = standing.grants.contains(&AccessGrant {
        level,
        subject: subject.clone(),
    });
    if held {
        audit_access(
            "agent_access.taken",
            &caller,
            &standing.agent.name,
            level,
            &subject,
        );
    }
    Ok(StatusCode::NO_CONTENT)
}

/// A budget on an agent: the body of `/budgets` without a scope or a
/// person, since both are the agent's.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewAgentBudget {
    name: String,
    /// Only within this environment; otherwise across all of them.
    #[serde(default)]
    environment: Option<String>,
    limit: String,
    window: String,
    #[serde(default = "calendar_by_default")]
    calendar: bool,
}

/// `POST /agents/{name}/budgets`: a Manager caps what the agent spends.
pub async fn create_budget(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    ApiJson(body): ApiJson<NewAgentBudget>,
) -> Result<(StatusCode, Json<BudgetBody>), ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    standing.require(AgentLevel::Manage, "budget it")?;
    let mut fields = Fields::default();
    let limit_and_window = limit_and_window(&mut fields, &body.limit, &body.window);
    let environment = match &body.environment {
        Some(text) => fields.check("environment", EnvName::parse(text)).map(Some),
        None => Some(None),
    };
    let (Some((limit, kind)), Some(environment)) = (limit_and_window, environment) else {
        return Err(fields.fail());
    };
    fields.finish()?;
    // A Manager who isn't an admin budgets only an environment the agent can
    // use. Every other one, one that doesn't exist included, gets the one
    // answer, so the route names no environment (as for a key's).
    if let (Some(environment), false) = (&environment, caller.admin) {
        let usable = match state.store().get_environment(environment).await {
            Ok(env) => {
                let groups = state.store().user(&standing.agent.id).await?.groups;
                env.spec
                    .access_groups
                    .iter()
                    .any(|g| groups.iter().any(|m| m.as_str() == g))
            }
            Err(sekisho_store::StoreError::NotFound) => false,
            Err(e) => return Err(e.into()),
        };
        if !usable {
            return Err(not_usable(environment.as_str()));
        }
    }
    let budget = state
        .store()
        .create_budget(NewBudget {
            name: body.name,
            scope: BudgetScope::Person {
                person: standing.agent.id,
                environment,
            },
            limit,
            window: BudgetWindow {
                kind,
                calendar: body.calendar,
            },
        })
        .await?;
    tracing::info!(
        target: "audit",
        action = "agent_budget.created",
        actor = %caller.user.id,
        agent = %standing.agent.name,
        budget = %budget.id,
        "an agent was given a budget"
    );
    Ok((StatusCode::CREATED, Json(budget.into())))
}

/// `DELETE /agents/{name}/budgets/{id}`: only a budget of this agent.
pub async fn delete_budget(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path((name, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let standing = levels(&state, &caller, &name).await?;
    standing.require(AgentLevel::Manage, "take its budgets away")?;
    let id: Uuid = id.parse().map_err(|_| ApiError::NotFound)?;
    let store = state.store();
    match store.get_budget(id).await?.scope {
        BudgetScope::Person { person, .. } if person == standing.agent.id => {}
        _ => return Err(ApiError::NotFound),
    }
    store.delete_budget(id).await?;
    tracing::info!(
        target: "audit",
        action = "agent_budget.deleted",
        actor = %caller.user.id,
        agent = %standing.agent.name,
        budget = %id,
        "an agent's budget was deleted"
    );
    Ok(StatusCode::NO_CONTENT)
}
