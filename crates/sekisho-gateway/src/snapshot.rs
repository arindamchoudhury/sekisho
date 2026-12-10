//! What the gateway config is rendered from: a read of the store.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;

use sekisho_a2a::served_card;
use sekisho_core::formats::{HostApis, ProviderKind};
use sekisho_core::names::{EnvName, ModelName, ProviderName};
use sekisho_core::pricing::{CacheDefaults, ModelPrices};
use sekisho_core::secret::Secret;
use sekisho_core::secret_box::SecretBox;
use sekisho_store::{EnvServer, ProviderCredential, ProviderOptions, Store, StoreError};

/// Where agentgateway reaches Sekisho's hooks, each as `host:port`, and the
/// secret its rate-limit calls carry.
#[derive(Clone, PartialEq, Eq)]
pub struct HookTargets {
    /// The HTTP `extAuthz` service.
    pub authz_http: String,
    /// The gRPC rate-limit and `ext_proc` services.
    pub grpc: String,
    /// The services listener: the token exchange and Sekisho's MCP server.
    pub services: String,
    /// Sent in every rate-limit descriptor, so the charging hook only
    /// records spend that this install's agentgateway reports.
    pub charge_secret: String,
    /// The secret agentgateway authenticates to the token exchange with.
    pub exchange_secret: String,
}

/// Leaves out the secrets.
impl fmt::Debug for HookTargets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HookTargets")
            .field("authz_http", &self.authz_http)
            .field("grpc", &self.grpc)
            .field("services", &self.services)
            .finish_non_exhaustive()
    }
}

/// A provider some environment uses, written once in the config with its
/// credential (`llm.providers`).
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderEntry {
    pub name: ProviderName,
    pub kind: ProviderKind,
    pub base_url: Option<String>,
    /// The kind's settings: Bedrock's region, Azure's endpoint.
    pub options: ProviderOptions,
    /// The decrypted credential, written into the gateway config.
    pub credential: ProviderCredential,
    /// The APIs an OpenAI-compatible host serves; Chat Completions for the
    /// other kinds, which don't render it.
    pub apis: HostApis,
    /// The key an OpenAI-compatible host's prices are filed under in
    /// agentgateway's catalog; its name when `None`.
    pub catalog_key: Option<String>,
}

/// Shows only the credential's shape, so snapshots can be logged.
impl fmt::Debug for ProviderEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderEntry")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("base_url", &self.base_url)
            .field("options", &self.options)
            .field("credential", &self.credential.kind())
            .field("apis", &self.apis)
            .field("catalog_key", &self.catalog_key)
            .finish()
    }
}

/// One model an environment lists, and the provider that serves it
/// (`llm.models`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelEntry {
    pub env: EnvName,
    pub model: ModelName,
    pub provider: ProviderName,
}

/// A model with admin-set prices, in micro-USD per 1,000,000 tokens, the key
/// the inline catalog files it under, and where its missing cache prices
/// come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PricedModel {
    pub provider: ProviderName,
    pub kind: ProviderKind,
    /// The kind's own catalog key, or for an OpenAI-compatible provider its
    /// catalog key or else its name (its `providerOverride` either way).
    pub catalog_key: String,
    pub model: ModelName,
    pub prices: ModelPrices,
    pub cache: CacheDefaults,
}

/// An environment's MCP endpoint and its remote servers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct McpRoute {
    pub env: EnvName,
    pub servers: Vec<EnvServer>,
}

/// The header an admin has Sekisho add to every call to an agent (D267).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A2aCredential {
    pub header: String,
    pub value: Secret,
}

/// One agent an environment calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A2aAgentRoute {
    /// Its name on the route: `/env/<env>/a2a/<target>`.
    pub target: String,
    /// Where it is called: its one interface's URL (D265).
    pub url: String,
    /// Sekisho tells the agent who is calling (D266).
    pub caller_identity: bool,
    /// The card Sekisho serves for it. An agent without one has neither
    /// route nor card: they go together.
    pub card: Option<serde_json::Value>,
    pub credential: Option<A2aCredential>,
}

/// An environment's A2A agents that can be called. Environments with none
/// have no entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A2aRoute {
    pub env: EnvName,
    pub agents: Vec<A2aAgentRoute>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewaySnapshot {
    /// Only the providers some environment uses, sorted by name.
    pub providers: Vec<ProviderEntry>,
    /// By environment name, then the environment's own order.
    pub models: Vec<ModelEntry>,
    /// Sorted by provider, then model.
    pub priced_models: Vec<PricedModel>,
    /// One per environment, by name, with or without servers.
    pub mcp: Vec<McpRoute>,
    /// By environment name, only environments with an agent to call.
    pub a2a: Vec<A2aRoute>,
    /// `SEKISHO_PUBLIC_URL` without a trailing slash: the issuer.
    pub public_url: String,
    /// `SEKISHO_GATEWAY_URL` without a trailing slash.
    pub gateway_url: String,
    pub hooks: HookTargets,
}

/// Reads providers, models and environments, decrypting the credential of
/// each provider an environment uses, once.
///
/// The three reads are separate, so a change committed between them can
/// leave a model that the environment list names but the model list lacks.
/// Such a model is skipped with a warning; the change's own notification
/// triggers the next build.
pub async fn build_snapshot(
    store: &Store,
    secret_box: &SecretBox,
    hooks: &HookTargets,
    public_url: &str,
    gateway_url: &str,
) -> Result<GatewaySnapshot, StoreError> {
    let providers = store.list_providers().await?;
    let models = store.list_models().await?;
    let mut environments = store.list_environments().await?;
    environments.sort_by(|a, b| a.spec.name.as_str().cmp(b.spec.name.as_str()));
    let provider_by_name: HashMap<&str, _> =
        providers.iter().map(|p| (p.name.as_str(), p)).collect();
    let model_by_name: HashMap<&str, _> = models.iter().map(|m| (m.name.as_str(), m)).collect();
    // Each provider an environment uses, as saved together with its
    // credential (see below).
    let mut used: HashMap<_, ProviderEntry> = HashMap::new();

    let ids: Vec<_> = environments.iter().map(|e| e.id).collect();
    let mut servers = store.env_servers(&ids).await?;
    let mcp = environments
        .iter()
        .map(|env| McpRoute {
            env: env.spec.name.clone(),
            servers: match servers.remove(&env.id) {
                Some(Ok(servers)) => servers,
                Some(Err(reason)) => {
                    tracing::warn!(env = %env.spec.name, reason, "no MCP servers");
                    Vec::new()
                }
                None => Vec::new(),
            },
        })
        .collect();

    let mut agents = store.env_agents(&ids, true).await?;
    let entry_ids: Vec<_> = agents
        .values()
        .filter_map(|found| found.as_ref().ok())
        .flatten()
        .filter(|agent| agent.callable().is_some())
        .map(|agent| agent.entry_id)
        .collect();
    let credentials = store.agent_credentials(secret_box, &entry_ids).await?;
    let gateway_base = gateway_url.trim_end_matches('/');
    let issuer = public_url.trim_end_matches('/');
    let mut a2a = Vec::new();
    for env in &environments {
        let found = match agents.remove(&env.id) {
            Some(Ok(found)) => found,
            Some(Err(reason)) => {
                tracing::warn!(env = %env.spec.name, reason, "no A2A agents");
                continue;
            }
            None => continue,
        };
        let mut routes: Vec<A2aAgentRoute> = found
            .into_iter()
            .filter_map(|agent| {
                let interface = agent.callable()?.clone();
                let route_url =
                    format!("{gateway_base}/env/{}/a2a/{}", env.spec.name, agent.target);
                let card = agent
                    .card
                    .as_deref()
                    .and_then(|pinned| served_card(pinned, &agent.url, &route_url, issuer).ok());
                Some(A2aAgentRoute {
                    credential: credentials.get(&agent.entry_id).map(|c| A2aCredential {
                        header: c.header.clone(),
                        value: c.value.clone(),
                    }),
                    target: agent.target,
                    url: interface.url,
                    caller_identity: agent.caller_identity,
                    card,
                })
            })
            .collect();
        routes.sort_by(|a, b| a.target.cmp(&b.target));
        if !routes.is_empty() {
            a2a.push(A2aRoute {
                env: env.spec.name.clone(),
                agents: routes,
            });
        }
    }

    let mut entries = Vec::new();
    for env in &environments {
        for name in &env.spec.models {
            let Some(provider) = model_by_name
                .get(name.as_str())
                .and_then(|m| provider_by_name.get(m.provider.as_str()))
            else {
                tracing::warn!(env = %env.spec.name, model = %name, "model changed while rendering; skipped");
                continue;
            };
            if let Entry::Vacant(slot) = used.entry(provider.id) {
                // The credential, base URL and settings come from one read
                // of the provider, not the list above: a change between the
                // two could otherwise send the new credential to the old
                // host. The name and kind never change.
                let (current, credential) = store
                    .provider_with_credential(secret_box, provider.id)
                    .await?;
                slot.insert(ProviderEntry {
                    name: provider.name.clone(),
                    kind: provider.kind,
                    base_url: current.base_url,
                    options: current.options,
                    credential,
                    apis: current.apis.unwrap_or_else(HostApis::chat_only),
                    catalog_key: current.catalog_key,
                });
            }
            entries.push(ModelEntry {
                env: env.spec.name.clone(),
                model: name.clone(),
                provider: provider.name.clone(),
            });
        }
    }
    let mut provider_entries: Vec<ProviderEntry> = used.into_values().collect();
    provider_entries.sort_by(|a, b| a.name.as_str().cmp(b.name.as_str()));
    // A host's catalog key, as its provider entry has it when an
    // environment uses it (the inline catalog must match its
    // providerOverride), else as listed.
    let mut host_keys: HashMap<&str, Option<&str>> = providers
        .iter()
        .map(|p| (p.name.as_str(), p.catalog_key.as_deref()))
        .collect();
    for entry in &provider_entries {
        host_keys.insert(entry.name.as_str(), entry.catalog_key.as_deref());
    }

    let mut priced_models: Vec<PricedModel> = models
        .iter()
        .filter_map(|m| {
            // A provider deleted since the list was read leaves its model out.
            let host_key = *host_keys.get(m.provider.as_str())?;
            Some(PricedModel {
                provider: m.provider.clone(),
                kind: m.provider_kind,
                catalog_key: m
                    .provider_kind
                    .catalog_key()
                    .or(host_key)
                    .unwrap_or(m.provider.as_str())
                    .to_owned(),
                model: m.name.clone(),
                prices: m.prices()?,
                cache: CacheDefaults::for_model(m.provider_kind, m.name.as_str()),
            })
        })
        .collect();
    priced_models.sort_by(|a, b| {
        (a.provider.as_str(), a.model.as_str()).cmp(&(b.provider.as_str(), b.model.as_str()))
    });
    Ok(GatewaySnapshot {
        providers: provider_entries,
        models: entries,
        priced_models,
        mcp,
        a2a,
        public_url: public_url.trim_end_matches('/').to_owned(),
        gateway_url: gateway_url.trim_end_matches('/').to_owned(),
        hooks: hooks.clone(),
    })
}
