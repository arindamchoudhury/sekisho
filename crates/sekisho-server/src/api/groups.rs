//! Sekisho groups, for admins: they hold any user, and add to the groups
//! their identity provider gives them.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use sekisho_core::access::is_admin;
use sekisho_core::names::GroupName;
use sekisho_store::FieldError;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{ApiError, ApiJson, Fields};
use crate::app::AppState;
use crate::auth::Caller;

#[derive(Serialize)]
pub struct GroupBody {
    name: String,
    members: Vec<Uuid>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewGroupBody {
    name: String,
}

fn group(name: &str) -> Result<GroupName, ApiError> {
    GroupName::parse(name).map_err(|_| ApiError::NotFound)
}

/// Whether leaving `group` would end the caller's admin: they're in it as a
/// Sekisho member, it is one of `SEKISHO_ADMIN_GROUPS`, and nothing else
/// (their mark, another admin group, their identity provider's groups) makes
/// them an admin. An identity provider's group is named by its connector, so
/// it is never the Sekisho group itself.
fn ends_own_admin(caller: &Caller, group: &GroupName, admin_groups: &[String]) -> bool {
    let user = &caller.user;
    if !caller.admin || !user.groups.contains(group) {
        return false;
    }
    let mut access = user.access();
    access.groups.remove(group.as_str());
    !is_admin(user.admin, &access, admin_groups)
}

fn keeps_own_admin(state: &AppState, caller: &Caller, group: &GroupName) -> Result<(), ApiError> {
    if ends_own_admin(caller, group, state.admin_groups()) {
        return Err(ApiError::Conflict(format!(
            "{group} is what makes you an admin; another admin can change it"
        )));
    }
    Ok(())
}

pub async fn list(State(state): State<AppState>) -> Result<Json<Vec<GroupBody>>, ApiError> {
    let groups = state.store().list_groups().await?;
    Ok(Json(
        groups
            .into_iter()
            .map(|(name, members)| GroupBody {
                name: name.to_string(),
                members,
            })
            .collect(),
    ))
}

pub async fn create(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<NewGroupBody>,
) -> Result<(StatusCode, Json<GroupBody>), ApiError> {
    let mut fields = Fields::default();
    let Some(name) = fields.check("name", GroupName::parse(&body.name)) else {
        return Err(fields.fail());
    };
    state.store().create_group(&name).await?;
    Ok((
        StatusCode::CREATED,
        Json(GroupBody {
            name: name.to_string(),
            members: Vec::new(),
        }),
    ))
}

pub async fn delete(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<StatusCode, ApiError> {
    let name = group(&name)?;
    keeps_own_admin(&state, &caller, &name)?;
    state.store().delete_group(&name).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The user a membership change is about: `None` when there is no such user,
/// which is the store's to refuse as before. Any other error ends the call.
async fn target(state: &AppState, user: &Uuid) -> Result<Option<sekisho_store::User>, ApiError> {
    match state.store().user(user).await {
        Ok(user) => Ok(Some(user)),
        Err(sekisho_store::StoreError::NotFound) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Putting an agent in a group, or taking it out, is what widens or narrows
/// what it reaches: it is an `audit` event (D345). Not people's membership.
fn audit_membership(
    action: &'static str,
    caller: &Caller,
    group: &GroupName,
    agent: &sekisho_store::User,
) {
    tracing::info!(
        target: "audit",
        action,
        actor = %caller.user.id,
        group = %group,
        agent = %agent.id,
        agent_name = %agent.name,
        "an agent's groups changed"
    );
}

pub async fn add_member(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path((name, user)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let name = group(&name)?;
    let user: Uuid = user.parse().map_err(|_| ApiError::NotFound)?;
    let member = target(&state, &user).await?;
    // An agent in an admin group would be an admin, and no agent is (D336).
    let agent = member.as_ref().filter(|u| u.agent);
    if agent.is_some() && state.admin_groups().iter().any(|g| g == name.as_str()) {
        return Err(ApiError::Validation(vec![FieldError::new(
            "user",
            "an agent can't be in an admin group",
        )]));
    }
    state.store().add_member(&name, &user).await?;
    if let Some(agent) = agent
        && !agent.groups.contains(&name)
    {
        audit_membership("agent_group.joined", &caller, &name, agent);
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_member(
    State(state): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path((name, user)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let name = group(&name)?;
    let user: Uuid = user.parse().map_err(|_| ApiError::NotFound)?;
    if user == caller.user.id {
        keeps_own_admin(&state, &caller, &name)?;
    }
    let member = target(&state, &user).await?;
    state.store().remove_member(&name, &user).await?;
    if let Some(agent) = member
        .as_ref()
        .filter(|u| u.agent && u.groups.contains(&name))
    {
        audit_membership("agent_group.left", &caller, &name, agent);
    }
    Ok(StatusCode::NO_CONTENT)
}
