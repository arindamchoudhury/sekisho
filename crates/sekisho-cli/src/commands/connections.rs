//! `sekisho connections` (D272): the person's accounts at an environment's
//! remote MCP servers. `list` shows each server that signs people in and
//! whether they are connected; `connect` gets a one-time link to open in a
//! browser (D259); `disconnect` removes a connection and asks the server to
//! revoke it. Sekisho keeps what a connection gets: no token reaches this
//! machine.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::Context;
use crate::credentials::Credential;
use crate::output::{CliError, Exit, json, note, table};
use crate::server::{CallError, Server};

/// What `sekisho connections` does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionsAction {
    /// Every environment the person may use, or one.
    List {
        env: Option<String>,
        json: bool,
    },
    Connect {
        env: String,
        server: String,
        no_browser: bool,
    },
    Disconnect {
        env: String,
        server: String,
    },
}

/// A connection, as the server answers it.
#[derive(Clone, Debug, Deserialize)]
struct Connection {
    id: String,
    #[serde(default)]
    scopes: Vec<String>,
    needs_sign_in: bool,
}

/// A server that signs people in, as
/// `GET /api/v1/me/environments/{name}/connections` answers it.
#[derive(Clone, Debug, Deserialize)]
struct SignIn {
    server: String,
    source: String,
    url: String,
    connection: Option<Connection>,
}

/// One row of `list`; `--json` prints these.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ConnectionRow {
    pub environment: String,
    /// Its name on the environment's endpoint.
    pub server: String,
    pub source: String,
    pub url: String,
    /// `connected`, `not_connected`, or `sign_in_again` when the server
    /// stopped taking what Sekisho holds.
    pub state: String,
    /// What the server granted.
    pub scopes: Vec<String>,
}

impl ConnectionRow {
    fn needs_connecting(&self) -> bool {
        self.state != "connected"
    }
}

/// The command that connects `server` in `env`.
pub fn connect_command(env: &str, server: &str) -> String {
    format!("sekisho connections connect {env} {server}")
}

async fn sign_ins(
    server: &Server,
    credential: &Credential,
    env: &str,
) -> Result<Vec<SignIn>, CallError> {
    server
        .get_json(
            &format!("/api/v1/me/environments/{env}/connections"),
            Some(credential),
        )
        .await
}

fn rows(env: &str, found: Vec<SignIn>) -> Vec<ConnectionRow> {
    found
        .into_iter()
        .map(|s| ConnectionRow {
            environment: env.to_owned(),
            state: match &s.connection {
                None => "not_connected",
                Some(c) if c.needs_sign_in => "sign_in_again",
                Some(_) => "connected",
            }
            .to_owned(),
            scopes: s.connection.map(|c| c.scopes).unwrap_or_default(),
            server: s.server,
            source: s.source,
            url: s.url,
        })
        .collect()
}

/// The servers of `env` the person still has to connect, as `use` and
/// `status` name them: nothing with an environment key (CI), and nothing
/// when the server can't say, since this never stops an install.
pub(crate) async fn unconnected(ctx: &Context<'_>, env: &str) -> Vec<ConnectionRow> {
    if ctx.vars.get("SEKISHO_KEY").is_some() {
        return Vec::new();
    }
    let Ok((server, credential)) = ctx.person().await else {
        return Vec::new();
    };
    match sign_ins(&server, &credential, env).await {
        Ok(found) => rows(env, found)
            .into_iter()
            .filter(ConnectionRow::needs_connecting)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Lines naming each server still to connect, with its command.
pub(crate) fn unconnected_lines(rows: &[ConnectionRow]) -> Vec<String> {
    rows.iter()
        .map(|r| {
            let what = if r.state == "sign_in_again" {
                "needs connecting again"
            } else {
                "isn't connected"
            };
            format!(
                "MCP server \"{}\" in {} {what}: run `{}`.",
                r.server,
                r.environment,
                connect_command(&r.environment, &r.server)
            )
        })
        .collect()
}

#[derive(Deserialize)]
struct Usable {
    name: String,
}

#[derive(Serialize)]
struct ConnectRequest<'a> {
    environment: &'a str,
    server: &'a str,
}

#[derive(Deserialize)]
struct Link {
    url: String,
    expires_at: String,
}

#[derive(Deserialize)]
struct Removed {
    revoked: bool,
}

fn no_such_server(env: &str, server: &str) -> CliError {
    CliError::new(
        Exit::Refused,
        format!("{env} has no MCP server \"{server}\" that signs you in, or you can't use {env}"),
    )
    .with_hint(format!(
        "`sekisho connections list {env}` names its servers"
    ))
}

/// Opens `url` in the person's browser; whether it did.
pub fn open_in_browser(url: &str) -> bool {
    open::that(url).is_ok()
}

/// `sekisho connections`. `open` opens a link in the browser and says
/// whether it did.
pub async fn connections(
    ctx: &Context<'_>,
    action: &ConnectionsAction,
    open: &dyn Fn(&str) -> bool,
) -> Result<String, CliError> {
    let (server, credential) = ctx.person().await?;
    match action {
        ConnectionsAction::List { env, json: as_json } => {
            let envs: Vec<String> = match env {
                Some(env) => vec![env.clone()],
                None => server
                    .get_json::<Vec<Usable>>("/api/v1/me/environments", Some(&credential))
                    .await?
                    .into_iter()
                    .map(|u| u.name)
                    .collect(),
            };
            let mut all = Vec::new();
            for env in &envs {
                match sign_ins(&server, &credential, env).await {
                    Ok(found) => all.extend(rows(env, found)),
                    Err(e) if e.status() == Some(404) => {
                        return Err(CliError::new(
                            Exit::Refused,
                            format!("there is no environment {env} that you can use"),
                        ));
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            if *as_json {
                return Ok(json(&all));
            }
            if all.is_empty() {
                return Ok(
                    "No MCP server here signs you in: there is nothing to connect.\n".into(),
                );
            }
            let table_rows: Vec<Vec<String>> = all
                .iter()
                .map(|r| {
                    vec![
                        r.environment.clone(),
                        r.server.clone(),
                        r.state.replace('_', " "),
                        r.scopes.join(" "),
                    ]
                })
                .collect();
            let mut out = table(&["ENVIRONMENT", "SERVER", "STATE", "SCOPES"], &table_rows);
            for r in all.iter().filter(|r| r.needs_connecting()) {
                let _ = writeln!(
                    out,
                    "Connect {} in {}: `{}`",
                    r.server,
                    r.environment,
                    connect_command(&r.environment, &r.server)
                );
            }
            Ok(out)
        }
        ConnectionsAction::Connect {
            env,
            server: name,
            no_browser,
        } => {
            let link: Result<Link, CallError> = server
                .post_json(
                    "/api/v1/me/connections",
                    &ConnectRequest {
                        environment: env,
                        server: name,
                    },
                    Some(&credential),
                )
                .await;
            let link = match link {
                Ok(link) => link,
                Err(e) if e.status() == Some(404) => return Err(no_such_server(env, name)),
                Err(CallError::Api(e)) if e.status == 409 => {
                    return Err(CliError::new(Exit::Refused, e.message));
                }
                Err(e) => return Err(e.into()),
            };
            note(&format!(
                "Open this link to connect \"{name}\" in {env}. It works once, until {}, and only for you:",
                link.expires_at
            ));
            if !*no_browser && !open(&link.url) {
                note("(the browser didn't open; open the link yourself)");
            }
            Ok(format!("{}\n", link.url))
        }
        ConnectionsAction::Disconnect { env, server: name } => {
            let found = match sign_ins(&server, &credential, env).await {
                Ok(found) => found,
                Err(e) if e.status() == Some(404) => return Err(no_such_server(env, name)),
                Err(e) => return Err(e.into()),
            };
            let Some(sign_in) = found.into_iter().find(|s| s.server == *name) else {
                return Err(no_such_server(env, name));
            };
            let Some(connection) = sign_in.connection else {
                return Err(CliError::new(
                    Exit::Refused,
                    format!("\"{name}\" in {env} isn't connected"),
                ));
            };
            let removed: Removed = server
                .delete_json(
                    &format!("/api/v1/me/connections/{}", connection.id),
                    Some(&credential),
                )
                .await?;
            let mut out = format!("Disconnected \"{name}\" in {env}.\n");
            if !removed.revoked {
                let _ = writeln!(
                    out,
                    "The server didn't confirm that it revoked access: remove it at {} if that matters.",
                    sign_in.url
                );
            }
            Ok(out)
        }
    }
}
