//! `sekisho agents`: the agents the signed-in person holds a level on, and
//! the keys of those they can Run (D334-D336). Everything acts as the signed-in
//! person over the `agents` routes, so what they may do is what the server
//! says: an agent they hold nothing on is not there for them.
//!
//! `keys create` and `keys rotate` print the new token once on stdout and
//! keep it nowhere. The other key commands take a key's ID, or a name that
//! one of the agent's keys that isn't revoked has (`--env` when two
//! environments' keys share it).

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::Duration;
use time::format_description::well_known::Rfc3339;

use super::Context;
use super::keys::{KeyAction, LimitFlags, parse_expiry};
use crate::output::{CliError, json as json_text, table, warn};

/// The longest an agent's key lives: 90 days (D336). The server enforces
/// it; checking here says so before the request.
const MAX_LIFE: Duration = Duration::days(90);

/// An agent as `sekisho agents list --json` prints it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRow {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The A2A entry that is its address, if linked.
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    /// What the signed-in person holds on it: `run`, `call`, `manage`.
    pub levels: Vec<String>,
}

/// An agent's key as `sekisho agents keys list --json` prints it. Never its
/// token.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentKeyRow {
    pub id: String,
    pub environment: String,
    pub name: String,
    /// `active`, `invalid`, `suspended`, `expired` or `revoked`. `invalid`:
    /// the person who made it no longer may run the agent there.
    pub state: String,
    #[serde(default)]
    pub suspended_by_admin: bool,
    #[serde(default)]
    pub creator_email: Option<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
    /// The last UTC day it was used; `null` when none was recorded.
    #[serde(default)]
    pub last_used_on: Option<String>,
    /// What the key is limited to beyond its environment, as the server
    /// shows it; absent from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<serde_json::Value>,
    pub created_at: String,
}

#[derive(Deserialize)]
struct Created {
    #[serde(flatten)]
    key: AgentKeyRow,
    token: String,
}

/// `sekisho agents list [--json]`: the agents they hold a level on.
pub async fn agents_list(ctx: &Context<'_>, as_json: bool) -> Result<String, CliError> {
    let (server, credential) = ctx.person().await?;
    let agents: Vec<AgentRow> = server
        .get_json("/api/v1/me/agents", Some(&credential))
        .await?;
    if as_json {
        return Ok(json_text(&agents));
    }
    if agents.is_empty() {
        return Ok(
            "You hold no level on any agent. An admin or one of its managers can give you one.\n"
                .to_owned(),
        );
    }
    let rows: Vec<Vec<String>> = agents
        .iter()
        .map(|a| {
            vec![
                a.name.clone(),
                a.levels.join(", "),
                if a.disabled { "disabled" } else { "enabled" }.to_owned(),
                a.entry.clone().unwrap_or_else(|| "-".to_owned()),
                a.description.clone(),
            ]
        })
        .collect();
    Ok(table(
        &["NAME", "YOUR LEVELS", "STATE", "A2A ENTRY", "DESCRIPTION"],
        &rows,
    ))
}

/// The agent's name as a path segment: only what an agent's name may be (a
/// slug of lowercase letters, digits and hyphens), so that nothing in it,
/// dots included, can change the path the URL resolves to.
fn segment(agent: &str) -> Result<&str, CliError> {
    if sekisho_core::names::AgentName::parse(agent).is_err() {
        return Err(CliError::usage(format!("{agent:?} isn't an agent's name")));
    }
    Ok(agent)
}

async fn keys_of(ctx: &Context<'_>, agent: &str) -> Result<Vec<AgentKeyRow>, CliError> {
    let (server, credential) = ctx.person().await?;
    Ok(server
        .get_json(
            &format!("/api/v1/agents/{}/keys", segment(agent)?),
            Some(&credential),
        )
        .await?)
}

/// `--expires` for an agent's key: as for a person's, and within 90 days.
fn expires_at(ctx: &Context<'_>, expires: Option<&str>) -> Result<Option<String>, CliError> {
    let Some(text) = expires else {
        return Ok(None);
    };
    let at = parse_expiry(text, ctx.now)?;
    if at > ctx.now + MAX_LIFE {
        return Err(CliError::usage(
            "an agent's key lives 90 days at most: --expires takes up to 90d",
        ));
    }
    // The longest life is the server's to count: from its clock, not ours,
    // which may be ahead of it. So it is left out.
    if at == ctx.now + MAX_LIFE {
        return Ok(None);
    }
    Ok(Some(at.format(&Rfc3339).expect("times format")))
}

fn shown_once(created: &Created, agent: &str) -> String {
    warn(&format!(
        "key {} ({}) for {agent} in {}: this is the only time its token is shown, and Sekisho keeps only a hash of it; store it somewhere safe",
        created.key.name, created.key.id, created.key.environment
    ));
    format!("{}\n", created.token)
}

/// `sekisho agents keys create <agent> <env> --name <name> [--expires <when>]`:
/// the token and a newline, the only time it is shown. Left out, the key
/// lives 90 days.
pub async fn agent_keys_create(
    ctx: &Context<'_>,
    agent: &str,
    env: &str,
    name: &str,
    expires: Option<&str>,
) -> Result<String, CliError> {
    agent_keys_create_with(ctx, agent, env, name, expires, &LimitFlags::default()).await
}

/// `agent_keys_create` with the limits `--models`, `--servers` and
/// `--tools` ask for.
pub async fn agent_keys_create_with(
    ctx: &Context<'_>,
    agent: &str,
    env: &str,
    name: &str,
    expires: Option<&str>,
    limits: &LimitFlags,
) -> Result<String, CliError> {
    let expires_at = expires_at(ctx, expires)?;
    let (server, credential) = ctx.person().await?;
    let mut body = json!({ "environment": env, "name": name });
    if let Some(at) = expires_at {
        body["expires_at"] = Value::String(at);
    }
    limits.add_to(&mut body)?;
    let created: Created = server
        .post_json(
            &format!("/api/v1/agents/{}/keys", segment(agent)?),
            &body,
            Some(&credential),
        )
        .await?;
    Ok(shown_once(&created, agent))
}

/// `sekisho agents keys list <agent> [--json]`.
pub async fn agent_keys_list(
    ctx: &Context<'_>,
    agent: &str,
    as_json: bool,
) -> Result<String, CliError> {
    let keys = keys_of(ctx, agent).await?;
    if as_json {
        return Ok(json_text(&keys));
    }
    if keys.is_empty() {
        return Ok(format!(
            "{agent} has no keys. Make one with `sekisho agents keys create {agent} <env> --name <name>`.\n"
        ));
    }
    let rows: Vec<Vec<String>> = keys
        .iter()
        .map(|k| {
            vec![
                k.id.clone(),
                k.name.clone(),
                k.environment.clone(),
                if k.suspended_by_admin && k.state == "suspended" {
                    "suspended by an admin".to_owned()
                } else {
                    k.state.clone()
                },
                k.expires_at.clone().unwrap_or_else(|| "never".to_owned()),
                k.last_used_on.clone().unwrap_or_else(|| "-".to_owned()),
                k.creator_email.clone().unwrap_or_else(|| "-".to_owned()),
            ]
        })
        .collect();
    Ok(table(
        &[
            "ID",
            "NAME",
            "ENVIRONMENT",
            "STATE",
            "EXPIRES",
            "LAST USED",
            "MADE BY",
        ],
        &rows,
    ))
}

/// The agent's key by ID, or by the name one that isn't revoked has.
async fn find_key(
    ctx: &Context<'_>,
    agent: &str,
    which: &str,
    env: Option<&str>,
) -> Result<AgentKeyRow, CliError> {
    let keys = keys_of(ctx, agent).await?;
    let in_env = |k: &&AgentKeyRow| env.is_none_or(|e| k.environment == e);
    if let Some(key) = keys.iter().filter(in_env).find(|k| k.id == which) {
        return Ok(key.clone());
    }
    let named: Vec<&AgentKeyRow> = keys
        .iter()
        .filter(in_env)
        .filter(|k| k.name == which && k.state != "revoked")
        .collect();
    match named.as_slice() {
        [key] => Ok((*key).clone()),
        [] => {
            let place = env.map(|e| format!(" in {e}")).unwrap_or_default();
            Err(CliError::error(format!(
                "{agent} has no key named {which:?}{place} that isn't revoked"
            ))
            .with_hint(format!(
                "see its keys with `sekisho agents keys list {agent}`"
            )))
        }
        several => {
            let envs: Vec<&str> = several.iter().map(|k| k.environment.as_str()).collect();
            Err(CliError::usage(format!(
                "{agent}'s keys in {} are all named {which:?}",
                envs.join(", ")
            ))
            .with_hint("choose one with --env <env>, or give the key's ID"))
        }
    }
}

/// `sekisho agents keys suspend|resume|revoke <agent> <name or ID> [--env <env>]`.
pub async fn agent_keys_act(
    ctx: &Context<'_>,
    action: KeyAction,
    agent: &str,
    which: &str,
    env: Option<&str>,
) -> Result<String, CliError> {
    let key = find_key(ctx, agent, which, env).await?;
    let (server, credential) = ctx.person().await?;
    let _: Value = server
        .post_json(
            &format!(
                "/api/v1/agents/{}/keys/{}/{}",
                segment(agent)?,
                key.id,
                action.as_str()
            ),
            &json!({}),
            Some(&credential),
        )
        .await?;
    super::note(&format!(
        "{} key {} ({}) of {agent} for {}.",
        action.done(),
        key.name,
        key.id,
        key.environment
    ));
    Ok(String::new())
}

/// `sekisho agents keys rotate <agent> <name or ID> --name <new name>
/// [--env <env>] [--expires <when>]`: a new key for the same environment,
/// its token printed once; the old one keeps working for up to 24 hours.
pub async fn agent_keys_rotate(
    ctx: &Context<'_>,
    agent: &str,
    which: &str,
    new_name: &str,
    env: Option<&str>,
    expires: Option<&str>,
) -> Result<String, CliError> {
    let expires_at = expires_at(ctx, expires)?;
    let key = find_key(ctx, agent, which, env).await?;
    let (server, credential) = ctx.person().await?;
    let mut body = json!({ "name": new_name });
    if let Some(at) = expires_at {
        body["expires_at"] = Value::String(at);
    }
    let created: Created = server
        .post_json(
            &format!("/api/v1/agents/{}/keys/{}/rotate", segment(agent)?, key.id),
            &body,
            Some(&credential),
        )
        .await?;
    super::note(&format!(
        "Rotated key {} ({}): it works for up to 24 more hours.",
        key.name, key.id
    ));
    Ok(shown_once(&created, agent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_could_change_a_path_are_refused() {
        assert!(segment("bot").is_ok());
        assert!(segment("support-bot2").is_ok());
        for bad in [
            "", ".", "..", "...", "../x", "%2e%2e", "a/b", "a b", "a?b", "a#b", "A", "a_b",
        ] {
            assert!(segment(bad).is_err(), "{bad:?}");
        }
    }
}
