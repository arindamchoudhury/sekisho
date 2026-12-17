//! What machines read for an environment (D198): the delivery document
//! `sekisho use` installs from, and its files by SHA-256. For a person who
//! may use the environment, or that environment's key; every other caller,
//! an admin outside its access groups included, gets the same 404 as for an
//! environment that doesn't exist.

use axum::extract::{Path, State};
use axum::http::{HeaderValue, header};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use sekisho_catalog::delivery::{
    Defaults, DeliveredEntry, DeliveredFile, DeliveredModel, Delivery, EntryAddress, McpEndpoint,
    Registries,
};
use sekisho_catalog::model::{EntrySpec, McpRuntime};
use sekisho_catalog::names::EntryKind;
use sekisho_core::access::can_use;
use sekisho_core::formats::{ClientApi, reaches};
use sekisho_core::names::EnvName;
use sekisho_store::{Delivered, Environment, LimitsView, StoreError};
use uuid::Uuid;

use super::ApiError;
use crate::app::AppState;
use crate::auth::Principal;

/// The environment, when the caller may read it; `NotFound` otherwise.
async fn readable(
    state: &AppState,
    principal: &Principal,
    name: &str,
) -> Result<Environment, ApiError> {
    let name = EnvName::parse(name).map_err(|_| ApiError::NotFound)?;
    if let Principal::Key { environment, .. } = principal
        && *environment != name
    {
        return Err(ApiError::NotFound);
    }
    let environment = state.store().get_environment(&name).await?;
    if let Principal::Person(caller) = principal
        && !can_use(&caller.user.access(), &environment.spec.access_groups)
    {
        return Err(ApiError::NotFound);
    }
    Ok(environment)
}

/// The entries the environment delivers to machines: applied, not
/// quarantined. An entry gone from its source keeps its last revision.
fn installable(catalog: &[Delivered]) -> impl Iterator<Item = (&Delivered, Uuid)> {
    catalog
        .iter()
        .filter(|d| !d.quarantined)
        .filter_map(|d| d.revision.map(|r| (d, r)))
}

/// What the key the caller used is limited to (D337); `None` for a person,
/// who is never limited here, and for a key without limits.
async fn key_limits(
    state: &AppState,
    principal: &Principal,
) -> Result<Option<LimitsView>, ApiError> {
    let Principal::Key { id, .. } = principal else {
        return Ok(None);
    };
    // A key that no longer exists reads nothing.
    let Some((key, _)) = state.store().find_key(id).await? else {
        return Err(ApiError::NotFound);
    };
    let mut views = state
        .store()
        .limits_views(std::slice::from_ref(&key))
        .await?;
    let view = views.remove(0);
    Ok((view.models.is_some() || view.entries.is_some() || view.tools.is_some()).then_some(view))
}

/// The address a key's limits name an entry by.
fn entry_path(d: &Delivered) -> String {
    format!(
        "{}/{}/{}",
        d.key.kind.path_segment(),
        d.key.source,
        d.key.name
    )
}

/// What a key that lists entries or tools reaches of one delivered entry:
/// the entry itself, and an MCP server's tools narrowed to the key's.
/// `None` leaves the entry out. A limit only narrows (D337): an entry the
/// key doesn't list is out, and a tool the environment doesn't allow stays
/// out; an empty overlap leaves none.
fn narrowed(
    view: &LimitsView,
    d: &Delivered,
    tools: Option<Vec<String>>,
) -> Option<Option<Vec<String>>> {
    let path = entry_path(d);
    let mcp_or_a2a = matches!(d.key.kind, EntryKind::McpServer | EntryKind::A2aAgent);
    if !mcp_or_a2a {
        return Some(tools);
    }
    if let Some(entries) = &view.entries
        && !entries.iter().any(|e| !e.removed && e.entry == path)
    {
        return None;
    }
    let Some(limited) = view
        .tools
        .iter()
        .flatten()
        .find(|t| !t.removed && t.entry == path)
    else {
        return Some(tools);
    };
    let kept: Vec<String> = match tools {
        Some(env) => env
            .into_iter()
            .filter(|t| limited.tools.contains(t))
            .collect(),
        None => limited.tools.clone(),
    };
    // No tool in common: the gateway doesn't reach the server at all, so it
    // isn't delivered either.
    (!kept.is_empty()).then_some(Some(kept))
}

/// The environment's MCP endpoint, when it has a remote server or an
/// agent to serve, with each tool's pre-registered client by adapter name
/// (`sekisho-claude-code` for `claude-code`).
fn endpoint(gateway_url: &str, entries: &[DeliveredEntry]) -> Option<McpEndpoint> {
    let serves = entries.iter().any(|e| match &e.spec {
        EntrySpec::McpServer(s) => matches!(s.runtime, McpRuntime::Remote { .. }),
        EntrySpec::A2aAgent(_) => true,
        _ => false,
    });
    serves.then(|| McpEndpoint {
        url: format!("{gateway_url}/mcp"),
        client_ids: sekisho_auth::clients::TOOL_CLIENTS
            .iter()
            .filter_map(|c| Some((c.id.strip_prefix("sekisho-")?.to_owned(), c.id.to_owned())))
            .collect(),
        client_id: None,
    })
}

pub async fn delivery(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path(name): Path<String>,
) -> Result<Json<Delivery>, ApiError> {
    let environment = readable(&state, &principal, &name).await?;
    let store = state.store();
    let limits = key_limits(&state, &principal).await?;
    let catalog = store.environment_catalog(environment.id).await?;
    let ids: Vec<Uuid> = installable(&catalog).map(|(_, r)| r).collect();
    let mut revisions = store.revisions(&ids).await?;
    let mut entries = Vec::with_capacity(ids.len());
    for (d, id) in installable(&catalog) {
        // A key limited to some servers, agents or tools gets only those.
        let tools = match &limits {
            Some(view) => match narrowed(view, d, d.tools.clone()) {
                Some(tools) => tools,
                None => continue,
            },
            None => d.tools.clone(),
        };
        let revision = revisions.remove(&id).ok_or_else(|| {
            tracing::error!(revision = %id, "an applied revision is missing");
            ApiError::Internal
        })?;
        let Some(applied_at) = revision.applied_at else {
            tracing::error!(revision = %id, "an applied revision has no applied time");
            return Err(ApiError::Internal);
        };
        entries.push(DeliveredEntry {
            kind: d.key.kind,
            source: d.key.source.clone(),
            name: d.key.name.clone(),
            commit: revision.commit,
            digest: revision.digest,
            applied_at,
            tools,
            spec: revision.spec,
            files: revision
                .files
                .into_iter()
                .map(|f| DeliveredFile {
                    path: f.path,
                    sha256: f.sha256,
                    size: f.size,
                    executable: f.executable,
                })
                .collect(),
        });
    }
    let quarantined = catalog
        .iter()
        .filter(|d| d.quarantined)
        .map(|d| EntryAddress {
            kind: d.key.kind,
            source: d.key.source.clone(),
            name: d.key.name.clone(),
        })
        .collect();
    let models = store
        .environment_models(environment.id)
        .await?
        .into_iter()
        .filter(|m| {
            limits
                .as_ref()
                .and_then(|l| l.models.as_ref())
                .is_none_or(|allowed| allowed.iter().any(|a| a == m.name.as_str()))
        })
        .map(|m| DeliveredModel {
            apis: ClientApi::ALL
                .into_iter()
                .filter(|api| reaches(*api, m.kind, m.name.as_str()))
                .collect(),
            name: m.name,
        })
        .collect();
    let registries = store.package_registries().await?;
    // A default the key may not use is no default.
    let allowed = |m: Option<sekisho_core::names::ModelName>| {
        m.filter(|m| {
            limits
                .as_ref()
                .and_then(|l| l.models.as_ref())
                .is_none_or(|allowed| allowed.iter().any(|a| a == m.as_str()))
        })
    };
    let defaults = environment.effective_defaults;
    let name = environment.spec.name;
    let gateway_url = format!(
        "{}/env/{name}",
        state.gateway_url().as_str().trim_end_matches('/')
    );
    Ok(Json(
        Delivery {
            mcp: endpoint(&gateway_url, &entries),
            gateway_url,
            environment: name,
            notice: environment.spec.notice,
            revision: String::new(),
            models,
            defaults: Defaults {
                anthropic: allowed(defaults.anthropic),
                openai: allowed(defaults.openai),
                gemini: allowed(defaults.gemini),
                small: allowed(defaults.small),
            },
            entries,
            quarantined,
            registries: Registries {
                npm: registries.npm,
                python: registries.python,
            },
        }
        .seal(),
    ))
}

/// A file of an entry the environment delivers, by its SHA-256 in
/// lowercase hex. The same 404 for a file it doesn't deliver and one
/// Sekisho doesn't have.
pub async fn blob(
    State(state): State<AppState>,
    Extension(principal): Extension<Principal>,
    Path((name, sha256)): Path<(String, String)>,
) -> Result<Response, ApiError> {
    let environment = readable(&state, &principal, &name).await?;
    let store = state.store();
    let catalog = store.environment_catalog(environment.id).await?;
    let revisions: Vec<Uuid> = installable(&catalog).map(|(_, r)| r).collect();
    let bytes = match store.blob_in(&revisions, &sha256).await {
        Ok(bytes) => bytes,
        Err(StoreError::NotFound) => return Err(ApiError::NotFound),
        Err(e) => return Err(e.into()),
    };
    let mut response = bytes.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    // The content of a hash never changes; only this caller may see it.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=31536000, immutable"),
    );
    Ok(response)
}
