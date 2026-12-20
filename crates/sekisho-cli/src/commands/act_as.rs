//! `sekisho token --as <agent> [--env <env>]` (D342): a delegated token on
//! stdout, for working as the agent without a key. `sekisho run --as` is
//! in [`super::run`].

use sekisho_core::delegated_token;

use super::Context;
use crate::act_as;
use crate::credentials::Credential;
use crate::install::Scope;
use crate::output::CliError;

/// Who to act as, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActAs {
    pub agent: String,
    /// `None`: the current environment.
    pub env: Option<String>,
}

/// The environment `sekisho token --as` means with no `--env`: the only one
/// installed here (this folder's install, else the global one), or the one
/// every tool takes its models from.
pub fn current_env(scope: &Scope) -> Result<String, CliError> {
    for s in std::iter::once(scope.clone()).chain(scope.other()) {
        let lock = s.read_lock()?;
        let mut envs = lock.environments.keys();
        if let (Some(only), None) = (envs.next(), envs.next()) {
            return Ok(only.clone());
        }
        let mut models: Vec<&String> = lock.models.values().collect();
        models.sort();
        models.dedup();
        if let [only] = models[..] {
            return Ok(only.clone());
        }
        if !lock.environments.is_empty() {
            return Err(
                CliError::usage("more than one environment is installed here: which one?")
                    .with_hint("add `--env <environment>`"),
            );
        }
    }
    Err(CliError::usage("no environment is installed here")
        .with_hint("add `--env <environment>`, or run `sekisho use <environment>` first"))
}

/// The delegated token and a newline: what `token --as` prints.
pub async fn token_as(ctx: &Context<'_>, act: &ActAs) -> Result<String, CliError> {
    let (agent, env) = match &act.env {
        Some(env) => act_as::names(&act.agent, env)?,
        None => {
            let env = current_env(&ctx.scope(false, None))?;
            act_as::names(&act.agent, &env)?
        }
    };
    let (server, credential) = ctx.person().await?;
    let access = session_of(credential)?;
    let token = act_as::exchange(&server, &access, &agent, &env).await?;
    Ok(format!("{}\n", token.secret()))
}

/// The person's session token, for an exchange: an environment key can't
/// act as an agent, nor can a token that is already for one.
pub(crate) fn session_of(credential: Credential) -> Result<String, CliError> {
    match credential {
        Credential::Key(_) => Err(CliError::usage(
            "an environment key can't act as an agent: sign in with `sekisho login`",
        )),
        Credential::Session(access) if delegated_token::is_delegated(&access) => {
            Err(CliError::usage(
                "this is already a token for an agent: acting as one needs your own sign-in",
            ))
        }
        Credential::Session(access) => Ok(access),
    }
}
