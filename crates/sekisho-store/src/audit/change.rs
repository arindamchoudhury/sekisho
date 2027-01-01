//! What an admin's change leaves in the audit store: who made it, whom or
//! what it is about, and the state before and after (D345, D377, D378).
//!
//! The states are types of their own, made for the record. Each names its
//! fields one by one and never takes a whole row, so a column added later
//! isn't recorded by accident. None has a password, a hash, a ciphertext, a
//! key's or a link's token, a client secret, a provider's key, a source's or
//! GitHub's token, a header's value or a connector's config, and none says
//! when something was last used or what it spent. Where a secret can be
//! missing, a state says `has_token`; where one was given,
//! `details.secret_replaced` says so, whether or not it was the same.
//!
//! A change is recorded in its own transaction (D358), except a connector's,
//! which lives at Dex: [`change_event`] makes that one for the writer. A call
//! that changes nothing records nothing. `before` is read under the lock the
//! change is made under.

use std::collections::{HashMap, HashSet};

use sekisho_catalog::names::EntryKind;
use sekisho_core::audit::{
    AuditContext, AuditEvent, ID_MAX, Outcome, Target, URL_MAX, cut, listed, listed_within,
};
use sekisho_core::formats::HostApiPath;
use sekisho_core::names::ModelName;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::Result;
use crate::agents::Agent;
use crate::audit::record;
use crate::budgets::{Budget, BudgetScope};
use crate::catalog::{EntryKey, Source};
use crate::environments::{EnvEntry, Environment};
use crate::install::{LegalHold, LogLevel, Retention};
use crate::key_limits::LimitsView;
use crate::keys::EnvKey;
use crate::models::Model;
use crate::oauth_clients::McpSettings;
use crate::providers::{Provider, ProviderOptions};
use crate::tool_grants::{Grant, GrantState};
use crate::users::User;
use crate::webhooks::Webhook;

/// The record of a change to `target`. `before` is `None` for what was made,
/// `after` for what is gone.
pub fn change_event<T: Serialize>(
    ctx: &AuditContext,
    event: &'static str,
    target: Target,
    before: Option<&T>,
    after: Option<&T>,
    now: OffsetDateTime,
) -> AuditEvent {
    let mut change = ctx.event(event, Outcome::Success, now).with_target(target);
    change.before = before.map(state);
    change.after = after.map(state);
    change
}

/// [`change_event`], written on `conn`, in the change's own transaction.
pub async fn record_change<T: Serialize>(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    event: &'static str,
    target: Target,
    before: Option<&T>,
    after: Option<&T>,
    now: OffsetDateTime,
) -> Result<()> {
    let change = change_event(ctx, event, target, before, after, now);
    record(conn, &change).await?;
    Ok(())
}

/// The records below are structs of text, numbers and lists, which JSON
/// holds; anything else would be an empty state, never a lost change.
fn state<T: Serialize>(record: &T) -> Value {
    serde_json::to_value(record).unwrap_or(Value::Null)
}

/// A time as a record's JSON shows it.
pub(crate) fn at(time: OffsetDateTime) -> String {
    time.format(&Rfc3339).unwrap_or_else(|_| time.to_string())
}

/// An entry as people name it, such as `mcp-servers/tools/github`.
pub(crate) fn entry_path(entry: &EntryKey) -> String {
    format!(
        "{}/{}/{}",
        entry.kind.path_segment(),
        entry.source,
        entry.name
    )
}

/// How many bytes of JSON a person's identity provider groups take at most,
/// and the groups an environment admits. They decide who is an admin and who
/// gets in, so as many are kept as a state has room for ([`super`]'s limit,
/// 16 KiB) beside the longest name and email.
const GROUPS_MAX_BYTES: usize = 14_000;

/// How many bytes of JSON the groups that came, and those that went, take at
/// most in a record's `details`: both always fit.
pub(crate) const GROUPS_CHANGED_MAX_BYTES: usize = 1_536;

/// The longest email and name in a [`PersonRecord`], in characters: those of
/// a local account. An identity provider's have no limit of their own.
const PERSON_EMAIL_MAX: usize = 254;
const PERSON_NAME_MAX: usize = 100;

/// A person: their account and what decides their access. Their groups are
/// the identity provider's; the Sekisho groups they join or leave are
/// changes of their own.
#[derive(Clone, Debug, Serialize)]
pub struct PersonRecord {
    pub(crate) email: String,
    pub(crate) name: String,
    pub(crate) local: bool,
    pub(crate) admin: bool,
    pub(crate) auditor: bool,
    pub(crate) disabled: bool,
    pub(crate) idp_groups: Value,
}

impl From<&User> for PersonRecord {
    fn from(user: &User) -> Self {
        Self {
            email: cut(&user.email, PERSON_EMAIL_MAX).to_owned(),
            name: cut(&user.name, PERSON_NAME_MAX).to_owned(),
            local: user.local,
            admin: user.admin,
            auditor: user.auditor,
            disabled: user.disabled_at.is_some(),
            idp_groups: listed_within(&user.idp_groups, GROUPS_MAX_BYTES),
        }
    }
}

/// A Sekisho group: how many are in it, never who.
#[derive(Clone, Debug, Serialize)]
pub struct GroupRecord {
    pub(crate) name: String,
    pub(crate) members: usize,
}

/// An environment key, a person's or an agent's: what it may do, never its
/// secret or the secret's hash.
#[derive(Clone, Debug, Serialize)]
pub struct KeyRecord {
    pub(crate) name: String,
    pub(crate) environment: String,
    pub(crate) expires_at: Option<String>,
    pub(crate) suspended: bool,
    pub(crate) suspended_by_admin: bool,
    pub(crate) revoked: bool,
    pub(crate) personal_connections: bool,
    /// What it is limited to; null is no limit, an empty list nothing.
    pub(crate) models: Option<Value>,
    pub(crate) entries: Option<Value>,
    /// `<entry>: <tool>` for each tool.
    pub(crate) tools: Option<Value>,
}

impl KeyRecord {
    pub(crate) fn new(key: &EnvKey, limits: &LimitsView) -> Self {
        let entries = limits.entries.as_ref().map(|entries| {
            let paths: Vec<String> = entries.iter().map(|e| e.entry.clone()).collect();
            listed(&paths)
        });
        let tools = limits.tools.as_ref().map(|servers| {
            let mut tools: Vec<String> = Vec::new();
            for server in servers {
                if server.tools.is_empty() {
                    tools.push(format!("{}: no tool", server.entry));
                }
                for tool in &server.tools {
                    tools.push(format!("{}: {tool}", server.entry));
                }
            }
            listed(&tools)
        });
        Self {
            name: key.name.clone(),
            environment: key.environment.to_string(),
            expires_at: key.expires_at.map(at),
            suspended: key.suspended,
            suspended_by_admin: key.suspended_by_admin,
            revoked: key.revoked_at.is_some(),
            personal_connections: key.personal_connections,
            models: limits.models.as_ref().map(|models| listed(models)),
            entries,
            tools,
        }
    }
}

/// An agent.
#[derive(Clone, Debug, Serialize)]
pub struct AgentRecord {
    pub(crate) name: String,
    pub(crate) description: String,
    /// The A2A entry that is its address, by its path.
    pub(crate) entry: Option<String>,
    pub(crate) disabled: bool,
    pub(crate) created_by: Uuid,
}

impl From<&Agent> for AgentRecord {
    fn from(agent: &Agent) -> Self {
        Self {
            name: agent.name.to_string(),
            description: agent.description.clone(),
            entry: agent.entry.as_ref().map(entry_path),
            disabled: agent.disabled,
            created_by: agent.created_by,
        }
    }
}

/// A tool granted to an agent, or asked for.
#[derive(Clone, Debug, Serialize)]
pub struct GrantRecord {
    pub(crate) state: &'static str,
    /// Approved for a definition the tool no longer has.
    pub(crate) stale: bool,
    pub(crate) requested_by: Uuid,
    pub(crate) approved_by: Option<Uuid>,
    /// The definition the tool has at that moment: its SHA-256.
    definition_sha256: String,
}

impl From<&Grant> for GrantRecord {
    fn from(grant: &Grant) -> Self {
        Self {
            state: grant.state.as_str(),
            stale: grant.state == GrantState::Approved && grant.stale,
            requested_by: grant.requested_by,
            approved_by: grant.approved_by,
            definition_sha256: grant.digest.clone(),
        }
    }
}

/// A budget: its limit, never what was spent.
#[derive(Clone, Debug, Serialize)]
pub struct BudgetRecord {
    pub(crate) name: String,
    pub(crate) scope: &'static str,
    pub(crate) environment: Option<String>,
    pub(crate) key: Option<String>,
    pub(crate) person: Option<Uuid>,
    pub(crate) limit_micro_usd: i64,
    pub(crate) window: &'static str,
    pub(crate) calendar: bool,
}

impl From<&Budget> for BudgetRecord {
    fn from(budget: &Budget) -> Self {
        let (scope, environment, key, person) = match &budget.scope {
            BudgetScope::Environment(name) => ("environment", Some(name.to_string()), None, None),
            BudgetScope::Key(id) => ("key", None, Some(id.to_string()), None),
            BudgetScope::Person {
                person,
                environment,
            } => (
                "person",
                environment.as_ref().map(ToString::to_string),
                None,
                Some(*person),
            ),
        };
        Self {
            name: budget.name.clone(),
            scope,
            environment,
            key,
            person,
            limit_micro_usd: budget.limit.0,
            window: budget.window.kind.as_str(),
            calendar: budget.window.calendar,
        }
    }
}

/// A webhook, by the host of its URL: the rest of it can be a secret, as a
/// chat tool's is.
#[derive(Clone, Debug, Serialize)]
pub struct WebhookRecord {
    pub(crate) name: String,
    pub(crate) url_host: String,
    pub(crate) format: &'static str,
    /// The types it gets; empty is every type.
    pub(crate) events: Vec<&'static str>,
    /// Null is the whole install.
    pub(crate) environment: Option<String>,
    pub(crate) include_person_names: bool,
    pub(crate) allow_private_network: bool,
    pub(crate) disabled: bool,
}

impl From<&Webhook> for WebhookRecord {
    fn from(webhook: &Webhook) -> Self {
        Self {
            name: webhook.name.clone(),
            url_host: webhook.url_host.clone(),
            format: webhook.format.as_str(),
            events: webhook.events.iter().map(|e| e.as_str()).collect(),
            environment: webhook.environment.as_ref().map(|e| e.name.clone()),
            include_person_names: webhook.include_person_names,
            allow_private_network: webhook.allow_private_network,
            disabled: webhook.disabled_at.is_some(),
        }
    }
}

/// An identity provider's connector at Dex, without its config, which holds
/// its secrets.
#[derive(Clone, Debug, Serialize)]
pub struct ConnectorRecord {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
}

/// A key that signs session tokens: neither half of it.
#[derive(Clone, Debug, Serialize)]
pub struct SigningKeyRecord {
    pub(crate) kid: String,
    pub(crate) alg: String,
    pub(crate) signs_from: String,
}

/// What offboarding handed to the new owner.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct HandedOverRecord {
    pub environments: Value,
    pub entries: Value,
    pub sources: Value,
    pub git_mode: bool,
}

/// A person who owns something, for a state: by ID, and by the email they
/// have at that moment.
#[derive(Clone, Debug, Serialize)]
pub struct OwnerRecord {
    pub(crate) owner: Option<Uuid>,
    pub(crate) owner_email: Option<String>,
}

impl OwnerRecord {
    /// `owner` as `people` (from [`who`]) names them.
    pub(crate) fn new(owner: Option<Uuid>, people: &HashMap<Uuid, Who>) -> Self {
        Self {
            owner,
            owner_email: owner
                .and_then(|id| people.get(&id))
                .map(|who| cut(&who.name, PERSON_EMAIL_MAX).to_owned()),
        }
    }
}

/// The longest URL a state holds, in characters.
const URL_STATE_MAX: usize = 2048;

/// The longest name or user name someone chose for a state, in characters.
const NAME_STATE_MAX: usize = 256;

/// A URL as a state may hold it: without user info, a query or a fragment,
/// which can hold a secret. Sekisho refuses them today, but a row saved
/// before it did can still have them, and it is someone's `before`.
fn public_url(raw: &str) -> String {
    let url = match url::Url::parse(raw) {
        Ok(mut url) => {
            let extras = !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some();
            if extras {
                // Refused only for a URL without a host, which has no user
                // info either.
                let _ = url.set_username("");
                let _ = url.set_password(None);
                url.set_query(None);
                url.set_fragment(None);
                String::from(url)
            } else {
                raw.to_owned()
            }
        }
        Err(_) => "(not a URL)".to_owned(),
    };
    cut(&url, URL_STATE_MAX).to_owned()
}

/// A provider: where it is and what kind of credential it uses, never the
/// credential.
#[derive(Clone, Debug, Serialize)]
pub struct ProviderRecord {
    pub(crate) kind: &'static str,
    pub(crate) base_url: Option<String>,
    /// Bedrock's.
    pub(crate) region: Option<String>,
    /// Azure's.
    pub(crate) endpoint: Option<String>,
    pub(crate) credential: &'static str,
    pub(crate) allow_private_network: bool,
    /// An OpenAI-compatible host's APIs, each with its path when it isn't the
    /// standard one.
    pub(crate) apis: Option<Vec<String>>,
    pub(crate) catalog_key: Option<String>,
}

impl From<&Provider> for ProviderRecord {
    fn from(provider: &Provider) -> Self {
        let (region, endpoint) = match &provider.options {
            ProviderOptions::None => (None, None),
            ProviderOptions::Bedrock { region } => (Some(region.clone()), None),
            ProviderOptions::Azure { endpoint } => (None, Some(public_url(&endpoint.url()))),
        };
        let apis = provider.apis.as_ref().map(|apis| {
            let api = |a: &HostApiPath| match &a.path {
                Some(path) => format!("{} at {path}", a.api.as_str()),
                None => a.api.as_str().to_owned(),
            };
            apis.iter().map(api).collect()
        });
        Self {
            kind: provider.kind.as_str(),
            base_url: provider.base_url.as_deref().map(public_url),
            region,
            endpoint,
            credential: provider.credential.as_str(),
            allow_private_network: provider.allow_private_network,
            apis,
            catalog_key: provider.catalog_key.clone(),
        }
    }
}

/// What kind of credential a provider uses, when only that was replaced.
#[derive(Clone, Debug, Serialize)]
pub struct ProviderCredentialRecord {
    pub(crate) credential: &'static str,
}

/// A model: its provider and its prices, in micro-USD per million tokens. A
/// price that isn't set is the model catalog's.
#[derive(Clone, Debug, Serialize)]
pub struct ModelRecord {
    pub(crate) provider: String,
    pub(crate) input_price_micro_usd: Option<i64>,
    pub(crate) output_price_micro_usd: Option<i64>,
    pub(crate) cache_read_price_micro_usd: Option<i64>,
    pub(crate) cache_write_price_micro_usd: Option<i64>,
}

impl From<&Model> for ModelRecord {
    fn from(model: &Model) -> Self {
        Self {
            provider: model.provider.to_string(),
            input_price_micro_usd: model.input_price.map(|p| p.0),
            output_price_micro_usd: model.output_price.map(|p| p.0),
            cache_read_price_micro_usd: model.cache_read_price.map(|p| p.0),
            cache_write_price_micro_usd: model.cache_write_price.map(|p| p.0),
        }
    }
}

/// How many bytes of JSON an environment's lists take at most in its state,
/// and how many characters its texts: together they always fit one.
const ENV_MODELS_MAX_BYTES: usize = 2_048;
const ENV_TOOLS_MAX_BYTES: usize = 2_048;
const ENV_ENTRIES_MAX_BYTES: usize = 3_072;
const ENV_GROUPS_MAX_BYTES: usize = 3_072;
const ENV_LABELS_MAX_BYTES: usize = 1_024;
const ENV_SCOPES_MAX_BYTES: usize = 1_024;
const ENV_TEXT_MAX: usize = 200;

/// How many bytes of JSON each list of what came or went takes at most in
/// `environment.updated`'s `details`: the six and the names of the fields
/// always fit.
const ENV_CHANGED_MAX_BYTES: usize = 512;

/// An environment: every setting of it, and its owner.
#[derive(Clone, Debug, Serialize)]
pub struct EnvironmentRecord {
    name: String,
    description: String,
    notice: String,
    access_groups: Value,
    models: Value,
    default_anthropic: Option<String>,
    default_openai: Option<String>,
    default_gemini: Option<String>,
    small_model: Option<String>,
    /// `<key>=<value>`.
    labels: Value,
    /// What it lists from the catalog, of every kind, by path.
    entries: Value,
    /// `<server>: <tool>`, or `<server>: every tool`.
    tools: Value,
    /// `<server>: <scope>`, for a server whose scopes it narrows.
    scopes: Value,
    #[serde(flatten)]
    owner: OwnerRecord,
}

impl EnvironmentRecord {
    pub(crate) fn new(env: &Environment, people: &HashMap<Uuid, Who>) -> Self {
        let spec = &env.spec;
        let name = |model: &Option<ModelName>| model.as_ref().map(ToString::to_string);
        let labels: Vec<String> = spec
            .labels
            .as_map()
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect();
        Self {
            name: spec.name.to_string(),
            description: env_text(&spec.description),
            notice: env_text(&spec.notice),
            access_groups: listed_within(&spec.access_groups, ENV_GROUPS_MAX_BYTES),
            models: listed_within(&model_names(env), ENV_MODELS_MAX_BYTES),
            default_anthropic: name(&spec.default_models.anthropic),
            default_openai: name(&spec.default_models.openai),
            default_gemini: name(&spec.default_models.gemini),
            small_model: name(&spec.small_model),
            labels: listed_within(&labels, ENV_LABELS_MAX_BYTES),
            entries: listed_within(&entry_paths(env), ENV_ENTRIES_MAX_BYTES),
            tools: listed_within(&allowed_tools(env), ENV_TOOLS_MAX_BYTES),
            scopes: listed_within(&narrowed_scopes(env), ENV_SCOPES_MAX_BYTES),
            owner: OwnerRecord::new(env.owner, people),
        }
    }
}

/// The start of a text, each control character as a space: escaped, some
/// would take six bytes, and the text stays on one line.
fn env_text(text: &str) -> String {
    let shown = |c: char| if c.is_control() { ' ' } else { c };
    text.chars().take(ENV_TEXT_MAX).map(shown).collect()
}

fn model_names(env: &Environment) -> Vec<String> {
    env.spec.models.iter().map(ToString::to_string).collect()
}

fn entry_paths(env: &Environment) -> Vec<String> {
    env.entries.iter().map(|e| entry_path(&e.key)).collect()
}

/// A server that allows them all is told apart from one that lists none, so
/// that dropping its list doesn't look like allowing less.
fn allowed_tools(env: &Environment) -> Vec<String> {
    let mut out = Vec::new();
    for entry in &env.entries {
        if entry.kind != EntryKind::McpServer {
            continue;
        }
        let server = entry_path(&entry.key);
        match entry.tools.as_deref() {
            None => out.push(format!("{server}: every tool")),
            Some([]) => out.push(format!("{server}: no tool")),
            Some(tools) => out.extend(tools.iter().map(|tool| format!("{server}: {tool}"))),
        }
    }
    out
}

fn narrowed_scopes(env: &Environment) -> Vec<String> {
    let mut out = Vec::new();
    for entry in &env.entries {
        let server = entry_path(&entry.key);
        match entry.scopes.as_deref() {
            None => {}
            Some([]) => out.push(format!("{server}: no scope")),
            Some(scopes) => out.extend(scopes.iter().map(|scope| format!("{server}: {scope}"))),
        }
    }
    out
}

/// What a save changed of an environment, decided on the whole of it and
/// never on the cut record.
pub(crate) struct EnvironmentChange {
    /// The names of the record's fields that differ, in the record's order.
    pub fields: Vec<&'static str>,
}

impl EnvironmentChange {
    pub fn of(before: &Environment, after: &Environment) -> Self {
        let (was, is) = (&before.spec, &after.spec);
        let listed = |env: &Environment| -> Vec<(EntryKind, String, EntryKey)> {
            let entry = |e: &EnvEntry| (e.kind, e.written.clone(), e.key.clone());
            env.entries.iter().map(entry).collect()
        };
        let fields = [
            ("description", was.description != is.description),
            ("notice", was.notice != is.notice),
            ("access_groups", was.access_groups != is.access_groups),
            ("models", was.models != is.models),
            (
                "default_anthropic",
                was.default_models.anthropic != is.default_models.anthropic,
            ),
            (
                "default_openai",
                was.default_models.openai != is.default_models.openai,
            ),
            (
                "default_gemini",
                was.default_models.gemini != is.default_models.gemini,
            ),
            ("small_model", was.small_model != is.small_model),
            ("labels", was.labels != is.labels),
            ("entries", listed(before) != listed(after)),
            ("tools", allowed_tools(before) != allowed_tools(after)),
            ("scopes", narrowed_scopes(before) != narrowed_scopes(after)),
            ("owner", before.owner != after.owner),
        ];
        Self {
            fields: fields.iter().filter(|f| f.1).map(|f| f.0).collect(),
        }
    }

    pub fn groups(&self) -> bool {
        self.fields.contains(&"access_groups")
    }

    /// Whether anything but the access groups differs.
    pub fn beside_groups(&self) -> bool {
        self.fields.iter().any(|f| *f != "access_groups")
    }

    /// `environment.updated`'s `details`: so that a change past a list's cut
    /// still says what it was.
    pub fn details(&self, before: &Environment, after: &Environment) -> Value {
        let some = |list: Vec<String>| listed_within(&list, ENV_CHANGED_MAX_BYTES);
        let mut out = serde_json::Map::new();
        out.insert("changed".into(), json!(self.fields));
        for (added, removed, of) in [
            (
                "models_added",
                "models_removed",
                model_names as fn(&Environment) -> Vec<String>,
            ),
            ("entries_added", "entries_removed", entry_paths),
            ("tools_added", "tools_removed", allowed_tools),
        ] {
            let (was, is) = (of(before), of(after));
            out.insert(added.into(), some(not_in(&is, &was)));
            out.insert(removed.into(), some(not_in(&was, &is)));
        }
        Value::Object(out)
    }
}

/// What of `list` isn't in `other`.
pub(crate) fn not_in(list: &[String], other: &[String]) -> Vec<String> {
    let other: HashSet<&String> = other.iter().collect();
    let new = list.iter().filter(|item| !other.contains(item));
    new.cloned().collect()
}

/// The groups an environment admits, in a record of their own: they decide
/// who gets in, so as many are kept as a state has room for.
#[derive(Clone, Debug, Serialize)]
pub struct AccessGroupsRecord {
    access_groups: Value,
}

impl From<&Environment> for AccessGroupsRecord {
    fn from(env: &Environment) -> Self {
        Self {
            access_groups: listed_within(&env.spec.access_groups, GROUPS_MAX_BYTES),
        }
    }
}

/// A catalog source.
#[derive(Clone, Debug, Serialize)]
pub struct SourceRecord {
    pub(crate) kind: &'static str,
    pub(crate) url: String,
    #[serde(rename = "ref")]
    pub(crate) git_ref: Option<String>,
    pub(crate) folder: String,
    pub(crate) username: Option<String>,
    pub(crate) has_token: bool,
    pub(crate) allow_private_network: bool,
}

impl From<&Source> for SourceRecord {
    fn from(source: &Source) -> Self {
        Self {
            kind: source.kind.as_str(),
            url: public_url(source.url.as_str()),
            git_ref: source.git_ref.as_ref().map(ToString::to_string),
            folder: source.folder.as_str().to_owned(),
            username: (source.username.as_deref()).map(|u| cut(u, NAME_STATE_MAX).to_owned()),
            has_token: source.has_token,
            allow_private_network: source.allow_private_network,
        }
    }
}

/// Which commit of a source is in use.
#[derive(Clone, Debug, Serialize)]
pub struct CommitRecord {
    pub(crate) commit: Option<String>,
}

impl CommitRecord {
    pub(crate) fn new(commit: Option<&str>) -> Self {
        Self {
            commit: commit.map(|c| cut(c, ID_MAX).to_owned()),
        }
    }
}

/// A container registry's credential, without its password.
#[derive(Clone, Debug, Serialize)]
pub struct RegistryCredentialRecord {
    host: String,
    username: String,
}

impl RegistryCredentialRecord {
    pub(crate) fn new(host: &str, username: &str) -> Self {
        Self {
            host: host.to_owned(),
            username: cut(username, NAME_STATE_MAX).to_owned(),
        }
    }
}

/// Where machines fetch one kind of package from.
#[derive(Clone, Debug, Serialize)]
pub struct PackageRegistryRecord {
    url: String,
}

impl PackageRegistryRecord {
    pub(crate) fn new(url: &str) -> Self {
        Self {
            url: public_url(url),
        }
    }
}

/// How many bytes of JSON each of the MCP settings' two lists takes at most:
/// both fit a state.
const HOSTS_MAX_BYTES: usize = 7_000;

/// What admins decide about MCP clients.
#[derive(Clone, Debug, Serialize)]
pub struct McpSettingsRecord {
    allowed_redirect_hosts: Value,
    /// Null for any host.
    metadata_document_hosts: Option<Value>,
    dynamic_registration: bool,
}

impl From<&McpSettings> for McpSettingsRecord {
    fn from(settings: &McpSettings) -> Self {
        let hosts = |list: &Vec<String>| listed_within(list, HOSTS_MAX_BYTES);
        Self {
            allowed_redirect_hosts: hosts(&settings.allowed_redirect_hosts),
            metadata_document_hosts: settings.metadata_document_hosts.as_ref().map(hosts),
            dynamic_registration: settings.dynamic_registration,
        }
    }
}

/// How long sessions last.
#[derive(Clone, Debug, Serialize)]
pub struct SignInSettingsRecord {
    pub session_lifetime_hours: i64,
}

/// The most days a person's key may last; null for no limit.
#[derive(Clone, Debug, Serialize)]
pub struct KeyLifeRecord {
    pub max_life_days: Option<i64>,
}

/// The log level an admin set; null when none is stored.
#[derive(Clone, Debug, Serialize)]
pub struct LogLevelRecord {
    log_level: Option<&'static str>,
}

impl LogLevelRecord {
    pub(crate) fn new(level: Option<LogLevel>) -> Self {
        Self {
            log_level: level.map(LogLevel::as_str),
        }
    }
}

/// How many days each class of records is kept.
#[derive(Clone, Debug, Serialize)]
pub struct RetentionRecord {
    security_days: i64,
    usage_days: i64,
    spend_days: i64,
}

impl From<&Retention> for RetentionRecord {
    fn from(days: &Retention) -> Self {
        Self {
            security_days: days.security_days,
            usage_days: days.usage_days,
            spend_days: days.spend_days,
        }
    }
}

/// The legal hold, and why and since when it is on.
#[derive(Clone, Debug, Serialize)]
pub struct LegalHoldRecord {
    on: bool,
    reason: Option<String>,
    since: Option<String>,
}

impl From<Option<&LegalHold>> for LegalHoldRecord {
    fn from(hold: Option<&LegalHold>) -> Self {
        Self {
            on: hold.is_some(),
            reason: hold.map(|hold| hold.reason.clone()),
            since: hold.map(|hold| at(hold.since)),
        }
    }
}

/// The OAuth client an admin gave for an MCP server, without its secret.
#[derive(Clone, Debug, Serialize)]
pub struct McpClientRecord {
    server: String,
    issuer: String,
    client_id: String,
}

impl McpClientRecord {
    pub(crate) fn new(server: &EntryKey, issuer: &str, client_id: &str) -> Self {
        Self {
            server: entry_path(server),
            issuer: public_url(issuer),
            client_id: cut(client_id, URL_MAX).to_owned(),
        }
    }
}

/// The header Sekisho sends an A2A agent: its name, never its value.
#[derive(Clone, Debug, Serialize)]
pub struct AgentCredentialRecord {
    entry: String,
    header: String,
}

impl AgentCredentialRecord {
    pub(crate) fn new(entry: &EntryKey, header: &str) -> Self {
        Self {
            entry: entry_path(entry),
            header: cut(header, NAME_STATE_MAX).to_owned(),
        }
    }
}

/// Git mode: its repository, GitHub's address, and who owns the environments
/// it creates. Neither token.
#[derive(Clone, Debug, Serialize)]
pub struct GitModeRecord {
    url: String,
    #[serde(rename = "ref")]
    git_ref: Option<String>,
    folder: String,
    username: Option<String>,
    has_token: bool,
    allow_private_network: bool,
    /// Null for a source left without Git mode's own settings.
    github_api_url: Option<String>,
    #[serde(flatten)]
    owner: OwnerRecord,
}

impl GitModeRecord {
    pub(crate) fn new(source: &Source, github_api_url: Option<&str>, owner: OwnerRecord) -> Self {
        let source = SourceRecord::from(source);
        Self {
            url: source.url,
            git_ref: source.git_ref,
            folder: source.folder,
            username: source.username,
            has_token: source.has_token,
            allow_private_network: source.allow_private_network,
            github_api_url: github_api_url.map(public_url),
            owner,
        }
    }
}

/// A catalog entry as a record's target: its kind, ID and path.
pub(crate) fn entry_target(id: Uuid, entry: &EntryKey) -> Target {
    Target {
        kind: entry.kind.as_str(),
        id: Some(id.to_string()),
        name: Some(entry_path(entry)),
    }
}

/// A person or an agent, named as records name them: by email or by name.
#[derive(Clone, Debug)]
pub(crate) struct Who {
    pub id: Uuid,
    pub name: String,
    pub agent: bool,
}

impl Who {
    pub fn target(&self) -> Target {
        Target {
            kind: if self.agent { "agent" } else { "person" },
            id: Some(self.id.to_string()),
            name: Some(self.name.clone()),
        }
    }
}

impl From<&User> for Who {
    fn from(user: &User) -> Self {
        let name = if user.agent { &user.name } else { &user.email };
        Self {
            id: user.id,
            name: name.clone(),
            agent: user.agent,
        }
    }
}

/// The people and agents with these IDs; one that isn't there is left out.
pub(crate) async fn who(conn: &mut PgConnection, ids: &[Uuid]) -> Result<HashMap<Uuid, Who>> {
    let rows: Vec<(Uuid, String, String, bool)> =
        sqlx::query_as("select id, email, name, kind = 'agent' from users where id = any($1)")
            .bind(ids)
            .fetch_all(conn)
            .await?;
    Ok(rows
        .into_iter()
        .map(|(id, email, name, agent)| {
            let name = if agent { name } else { email };
            (id, Who { id, name, agent })
        })
        .collect())
}
