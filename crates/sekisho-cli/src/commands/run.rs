//! `sekisho run <tool> [-- <args>…]` (D191, D194), as the binary runs it:
//! the run's credential, the model environment's delivery document, the
//! proxy and the tool. See [`crate::run`].

use std::sync::Arc;

use sekisho_catalog::delivery::Delivery;

use super::act_as::{ActAs, session_of};
use super::home_dir;
use crate::act_as;
use crate::adapters::{self, Tool};
use crate::config::{Config, Dirs, Vars};
use crate::credentials::{MemoryStore, Store, open_store};
use crate::install::{Scope, ToolHomes};
use crate::login::{self, Method, TerminalUi, WAIT};
use crate::output::{CliError, Exit, note};
use crate::run::{self, TokenFn};
use crate::server::Server;
use crate::token::{self, Sources};

/// Runs `tool` with `args`: the tool's exit code.
pub async fn run_tool(tool: Tool, args: &[String], act: Option<&ActAs>) -> Result<i32, CliError> {
    let vars = Vars::from_process();
    let dirs = Dirs::from_vars(&vars)?;
    let folder = std::env::current_dir()
        .map_err(|e| CliError::error(format!("can't read the current folder: {e}")))?;
    let home = home_dir()?;
    let homes = ToolHomes::from_env(&|k| vars.get(k).map(str::to_owned), &home);
    let scope = Scope::project(&folder, &dirs.config, homes);
    let adapter = adapters::all()
        .into_iter()
        .find(|a| a.tool() == tool)
        .ok_or_else(|| CliError::usage(format!("sekisho can't start {tool} yet")))?;
    let plan = run::plan(tool, &scope)?;

    let server = Server::new(Config::server(&vars, &dirs)?)?;
    let sources = Sources::from_vars(&vars);

    // Acting as an agent (D342): whose rules, and in which environment. The
    // run serves that environment alone: the token is for it only.
    let acting = match act {
        Some(a) => {
            if sources.key.is_some() {
                return Err(CliError::usage(
                    "an environment key can't act as an agent: unset SEKISHO_KEY and sign in with `sekisho login`",
                ));
            }
            let (agent, env) = act_as::names(&a.agent, a.env.as_deref().unwrap_or(&plan.env))?;
            if !plan.envs.contains(&env) {
                return Err(CliError::usage(format!(
                    "\"{env}\" isn't installed for {tool} here (it has: {})",
                    plan.envs.join(", ")
                ))
                .with_hint(format!("run `sekisho use {env} --target {tool}` first")));
            }
            Some((agent, env))
        }
        None => None,
    };
    let env = acting
        .as_ref()
        .map_or(plan.env.clone(), |(_, env)| env.clone());
    let opened = open_store();
    // With no keyring, the run signs in for its own lifetime and keeps the
    // tokens in memory (D195); the device flow, since a machine without a
    // keyring rarely has a browser either.
    let store: Arc<dyn Store> =
        if opened.no_keyring && sources.key.is_none() && sources.run.is_none() {
            let memory = Arc::new(MemoryStore::default());
            note("No keyring here: signing in for this run only.");
            let ui = TerminalUi {
                open_browser: false,
            };
            login::login(&server, Method::Device, &ui, memory.as_ref(), &dirs, WAIT).await?;
            memory
        } else {
            Arc::from(opened.store)
        };
    let lock = dirs.refresh_lock();
    let tokens: TokenFn = {
        let (server, store, sources, lock) = (server.clone(), store, sources, lock);
        Arc::new(move || {
            let (server, store, sources, lock) = (
                server.clone(),
                Arc::clone(&store),
                sources.clone(),
                lock.clone(),
            );
            Box::pin(async move {
                let credential = token::current(&server, store.as_ref(), &sources, &lock).await?;
                Ok(credential.secret().to_owned())
            })
        })
    };

    // What runs and where tokens go come from the server, never the lock.
    // (An environment key's secret is sent the same way as a token.)
    let session = tokens().await?;
    let credential = crate::credentials::Credential::Session(session.clone());
    let d: Delivery = server
        .get_json(
            &format!("/api/v1/me/environments/{env}/delivery"),
            Some(&credential),
        )
        .await?;
    if d.compute_revision() != d.revision || d.environment.as_str() != env {
        return Err(CliError::new(
            Exit::Refused,
            "the server's delivery document doesn't match its revision",
        ));
    }
    let spec = adapter.run_spec(&d).ok_or_else(|| {
        CliError::error(format!(
            "{} takes its models from \"{}\", which has none it can use",
            tool.title(),
            env
        ))
        .with_hint(format!(
            "ask an admin to add one, or run `sekisho use <env> --models --target {tool}` with another environment"
        ))
    })?;
    let (served, tokens) = match acting {
        Some((agent, env)) => {
            // The person's own session token is what the exchange takes; a
            // token that is already for an agent, or a key, is not.
            session_of(crate::credentials::Credential::Session(session))?;
            let delegated = act_as::token_fn(server.clone(), tokens, agent, env.clone());
            // Asked now, so a refusal ends the run before the tool starts.
            delegated().await?;
            (vec![env], delegated)
        }
        None => (plan.envs.clone(), tokens),
    };
    let gateways = run::gateways(&d, &served)?;
    let proxy = run::start(gateways, tokens, spec.tool_header.then_some(tool)).await?;
    let code = run::run_child(&spec, args, &proxy).await;
    proxy.stop().await;
    code
}
