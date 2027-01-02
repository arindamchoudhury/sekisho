//! What each route that changes something records, and who writes the events
//! no route does.
//!
//! `tests/audit_coverage.rs` holds these tables against the router and the
//! list of events: a new route that changes something fails it until it is
//! added here, with its events or the reason it has none, and so does an
//! event nothing writes. The tables say what the code means to do; that a
//! record is written is each change's own test.

/// What a route records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audit {
    /// These events, those of every `{action}` together. Refusals and failed
    /// sign-in checks come before any handler and aren't listed.
    Events(&'static [&'static str]),
    /// Nothing, and why.
    None(&'static str),
}

/// Who writes an event outside the routes of [`AUDITED`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writer {
    /// This code.
    By(&'static str),
    /// Nobody yet: this task of the plan does it.
    Pending(u8),
}

use Audit::{Events, None as Nothing};

/// Every route of the API that changes something, by method and path, as
/// `api/mod.rs` spells it.
pub const AUDITED: &[(&str, &str, Audit)] = &[
    // The signed-in person's own.
    ("POST", "/api/v1/me/keys", Events(&["key.created"])),
    (
        "POST",
        "/api/v1/me/keys/{id}/{action}",
        Events(&["key.suspended", "key.resumed", "key.revoked"]),
    ),
    (
        "POST",
        "/api/v1/me/connections",
        Nothing("makes a one-time link; using it is recorded, as `account.*`"),
    ),
    (
        "DELETE",
        "/api/v1/me/connections/{id}",
        Events(&["account.disconnected"]),
    ),
    (
        "POST",
        "/api/v1/check/references",
        Nothing("reads only: it checks the names in a file"),
    ),
    // Agents.
    ("POST", "/api/v1/agents", Events(&["agent.created"])),
    (
        "PATCH",
        "/api/v1/agents/{name}",
        Events(&["agent.updated", "agent.linked", "agent.unlinked"]),
    ),
    (
        "POST",
        "/api/v1/agents/{name}/disable",
        Events(&["agent.disabled"]),
    ),
    (
        "POST",
        "/api/v1/agents/{name}/enable",
        Events(&["agent.enabled"]),
    ),
    (
        "PUT",
        "/api/v1/agents/{name}/access/{level}",
        Events(&["agent_access.granted"]),
    ),
    (
        "DELETE",
        "/api/v1/agents/{name}/access/{level}",
        Events(&["agent_access.taken"]),
    ),
    (
        "POST",
        "/api/v1/agents/{name}/keys",
        Events(&["agent_key.created"]),
    ),
    (
        "POST",
        "/api/v1/agents/{name}/keys/{id}/{action}",
        Events(&[
            "agent_key.rotated",
            "agent_key.suspended",
            "agent_key.resumed",
            "agent_key.revoked",
        ]),
    ),
    (
        "POST",
        "/api/v1/agents/{name}/grants",
        Events(&["tool_grant.requested"]),
    ),
    (
        "DELETE",
        "/api/v1/agents/{name}/grants/{kind}/{source}/{entry}/{tool}",
        Events(&["tool_grant.revoked"]),
    ),
    (
        "POST",
        "/api/v1/grants/{agent}/{kind}/{source}/{entry}/{tool}/{action}",
        Events(&["tool_grant.approved", "tool_grant.refused"]),
    ),
    (
        "POST",
        "/api/v1/agents/{name}/budgets",
        Events(&["agent_budget.created"]),
    ),
    (
        "DELETE",
        "/api/v1/agents/{name}/budgets/{id}",
        Events(&["agent_budget.deleted"]),
    ),
    // Keys and budgets.
    (
        "POST",
        "/api/v1/keys/{id}/{action}",
        Events(&[
            "key.suspended",
            "key.resumed",
            "key.revoked",
            "agent_key.suspended",
            "agent_key.resumed",
            "agent_key.revoked",
        ]),
    ),
    (
        "POST",
        "/api/v1/budgets",
        Events(&["budget.created", "agent_budget.created"]),
    ),
    (
        "DELETE",
        "/api/v1/budgets/{id}",
        Events(&["budget.deleted", "agent_budget.deleted"]),
    ),
    // People, groups and local accounts.
    (
        "PATCH",
        "/api/v1/users/{id}",
        Events(&[
            "user.admin_granted",
            "user.admin_revoked",
            "user.auditor_granted",
            "user.auditor_revoked",
            "user.disabled",
            "user.enabled",
            "session.ended",
            "account.disconnected",
        ]),
    ),
    (
        "POST",
        "/api/v1/users/{id}/offboard",
        Events(&[
            "user.offboarded",
            "key.revoked",
            "agent_key.revoked",
            "session.ended",
            "account.disconnected",
        ]),
    ),
    ("POST", "/api/v1/groups", Events(&["group.created"])),
    (
        "DELETE",
        "/api/v1/groups/{name}",
        Events(&["group.deleted", "group.members_changed"]),
    ),
    (
        "PUT",
        "/api/v1/groups/{name}/members/{user}",
        Events(&["group.members_changed"]),
    ),
    (
        "DELETE",
        "/api/v1/groups/{name}/members/{user}",
        Events(&["group.members_changed"]),
    ),
    (
        "POST",
        "/api/v1/local-accounts",
        Events(&["local_account.created"]),
    ),
    (
        "DELETE",
        "/api/v1/local-accounts/{id}",
        Events(&[
            "local_account.deleted",
            "user.disabled",
            "session.ended",
            "account.disconnected",
        ]),
    ),
    (
        "POST",
        "/api/v1/local-accounts/{id}/reset",
        Events(&["local_account.password_reset", "session.ended"]),
    ),
    // Sign-in setup.
    (
        "PUT",
        "/api/v1/connectors/{id}",
        Events(&["connector.created", "connector.updated"]),
    ),
    (
        "DELETE",
        "/api/v1/connectors/{id}",
        Events(&["connector.deleted", "session.ended", "account.disconnected"]),
    ),
    (
        "POST",
        "/api/v1/signing-keys/rotate",
        Events(&["signing_key.rotated"]),
    ),
    ("POST", "/api/v1/audit-keys", Events(&["audit_key.created"])),
    (
        "POST",
        "/api/v1/audit-keys/{id}/revoke",
        Events(&["audit_key.revoked"]),
    ),
    // Providers, models, environments, catalogs and settings.
    ("POST", "/api/v1/providers", Events(&["provider.created"])),
    (
        "PATCH",
        "/api/v1/providers/{name}",
        Events(&["provider.updated", "provider.key_replaced"]),
    ),
    (
        "DELETE",
        "/api/v1/providers/{name}",
        Events(&["provider.deleted"]),
    ),
    ("POST", "/api/v1/models", Events(&["model.created"])),
    (
        "DELETE",
        "/api/v1/models/{name}",
        Events(&["model.deleted"]),
    ),
    // With what the sync it starts in the background records.
    (
        "PUT",
        "/api/v1/git-mode",
        Events(&[
            "git_mode.enabled",
            "git_mode.updated",
            "git_mode.applied",
            "environment.created",
            "environment.updated",
            "environment.access_changed",
            "account.disconnected",
        ]),
    ),
    ("DELETE", "/api/v1/git-mode", Events(&["git_mode.disabled"])),
    (
        "POST",
        "/api/v1/environments/{name}/proposals",
        Nothing(
            "opens a pull request at GitHub and changes nothing here; the merged commit's apply is recorded, as `git_mode.applied`",
        ),
    ),
    (
        "PUT",
        "/api/v1/environments/{name}",
        Events(&[
            "environment.created",
            "environment.updated",
            "environment.access_changed",
            "account.disconnected",
        ]),
    ),
    (
        "PATCH",
        "/api/v1/environments/{name}",
        Events(&["environment.updated"]),
    ),
    (
        "DELETE",
        "/api/v1/environments/{name}",
        Events(&[
            "environment.deleted",
            "key.revoked",
            "agent_key.revoked",
            "account.disconnected",
            "webhook.deleted",
        ]),
    ),
    ("PUT", "/api/v1/key-settings", Events(&["setting.changed"])),
    (
        "PUT",
        "/api/v1/sign-in-settings",
        Events(&["setting.changed"]),
    ),
    (
        "PUT",
        "/api/v1/log-level",
        Events(&["audit.log_level_changed"]),
    ),
    (
        "PUT",
        "/api/v1/audit-retention",
        Events(&["audit.retention_changed"]),
    ),
    (
        "PUT",
        "/api/v1/legal-hold",
        Events(&["audit.legal_hold_changed"]),
    ),
    (
        "PUT",
        "/api/v1/mcp-settings",
        Events(&["mcp_settings.updated"]),
    ),
    (
        "PUT",
        "/api/v1/package-registries",
        Events(&[
            "package_registry.created",
            "package_registry.updated",
            "package_registry.deleted",
        ]),
    ),
    // With what the first sync, in the background, records.
    (
        "POST",
        "/api/v1/catalog-sources",
        Events(&[
            "catalog_source.created",
            "catalog_source.synced",
            "catalog_source.applied",
        ]),
    ),
    (
        "POST",
        "/api/v1/catalog-sources/import-obot",
        Events(&[
            "catalog_source.created",
            "catalog_source.synced",
            "catalog_source.applied",
        ]),
    ),
    (
        "PATCH",
        "/api/v1/catalog-sources/{name}",
        Events(&["catalog_source.updated"]),
    ),
    (
        "DELETE",
        "/api/v1/catalog-sources/{name}",
        Events(&["catalog_source.deleted", "account.disconnected"]),
    ),
    (
        "POST",
        "/api/v1/catalog-sources/{name}/sync",
        Events(&[
            "catalog_source.synced",
            "catalog_source.applied",
            "tool_grant.stale",
            "account.disconnected",
        ]),
    ),
    (
        "POST",
        "/api/v1/catalog-sources/{name}/apply",
        Events(&[
            "catalog_source.applied",
            "tool_grant.stale",
            "account.disconnected",
        ]),
    ),
    (
        "POST",
        "/api/v1/catalog-sources/{name}/vmcps/{key}/environment",
        Events(&["environment.created", "environment.access_changed"]),
    ),
    (
        "PUT",
        "/api/v1/catalog/mcp-servers/{source}/{name}/oauth-client",
        Events(&["mcp_client.set"]),
    ),
    (
        "DELETE",
        "/api/v1/catalog/mcp-servers/{source}/{name}/oauth-client",
        Events(&["mcp_client.deleted", "account.disconnected"]),
    ),
    (
        "PUT",
        "/api/v1/catalog/a2a-agents/{source}/{name}/credential",
        Events(&["agent_credential.set"]),
    ),
    (
        "DELETE",
        "/api/v1/catalog/a2a-agents/{source}/{name}/credential",
        Events(&["agent_credential.deleted"]),
    ),
    (
        "PATCH",
        "/api/v1/catalog/{kind}/{source}/{name}",
        Events(&["catalog.entry_owner_changed"]),
    ),
    (
        "POST",
        "/api/v1/catalog/{kind}/{source}/{name}/quarantine",
        Events(&["catalog.entry_quarantined"]),
    ),
    (
        "DELETE",
        "/api/v1/catalog/{kind}/{source}/{name}/quarantine",
        Events(&["catalog.entry_quarantine_lifted"]),
    ),
    (
        "PUT",
        "/api/v1/registry-credentials/{host}",
        Events(&["registry_credential.created", "registry_credential.updated"]),
    ),
    (
        "DELETE",
        "/api/v1/registry-credentials/{host}",
        Events(&["registry_credential.deleted"]),
    ),
    ("POST", "/api/v1/webhooks", Events(&["webhook.created"])),
    (
        "PATCH",
        "/api/v1/webhooks/{id}",
        Events(&["webhook.updated"]),
    ),
    (
        "DELETE",
        "/api/v1/webhooks/{id}",
        Events(&["webhook.deleted"]),
    ),
    (
        "POST",
        "/api/v1/webhooks/{id}/rotate-secret",
        Events(&["webhook.secret_rotated"]),
    ),
    (
        "POST",
        "/api/v1/webhooks/{id}/test",
        Nothing("sends a message; the endpoint's delivery log has it"),
    ),
    (
        "POST",
        "/api/v1/webhooks/{id}/deliveries/{delivery}/redeliver",
        Nothing("sends a message; the endpoint's delivery log has it"),
    ),
];

/// The events no route of [`AUDITED`] writes, and who does.
pub const ELSEWHERE: &[(&str, Writer)] = &[
    ("audit.started", Writer::By("`sekisho serve`, as it starts")),
    (
        "audit.records_lost",
        Writer::By("the audit writer, once it can write again"),
    ),
    (
        "audit.retention_applied",
        Writer::By("retention, every hour"),
    ),
    (
        "audit.viewed",
        Writer::By("a read of everyone's records, by an admin, an auditor or an audit key"),
    ),
    ("audit.exported", Writer::By("an export of the audit")),
    (
        "auth.refused",
        Writer::By("the checks in front of the API, the hooks and `/oauth/*`"),
    ),
    (
        "access.refused",
        Writer::By("the checks in front of the API, the hooks and Sekisho's MCP server"),
    ),
    (
        "token.refresh_refused",
        Writer::By("`/oauth/token`, for a refresh"),
    ),
    (
        "token.exchange_refused",
        Writer::By("`/oauth/token`, for an exchange"),
    ),
    (
        "token.delegated_issued",
        Writer::By("`/oauth/token`, for a person acting as an agent"),
    ),
    (
        "mcp.scope_beyond_cap",
        Writer::By("the token exchange for an MCP server"),
    ),
    ("auth.succeeded", Writer::By("a sign-in through Dex")),
    ("auth.failed", Writer::By("a sign-in through Dex")),
    ("session.opened", Writer::By("`/oauth/token`, for a code")),
    (
        "account.client_registered",
        Writer::By("`/oauth/register`, for an MCP client"),
    ),
    ("account.client_approved", Writer::By("the consent page")),
    (
        "account.client_denied",
        Writer::By("the consent page, and a sign-in for a client that is gone"),
    ),
    (
        "account.connected",
        Writer::By("the return from an MCP server's sign-in"),
    ),
    (
        "account.connect_refused",
        Writer::By("the return from an MCP server's sign-in"),
    ),
    (
        "agent.call_ended",
        Writer::By("the hooks, when what admitted a call is gone"),
    ),
    ("tool_probe.failed", Writer::By("a probe of an MCP server")),
    (
        "user.updated",
        Writer::By("a sign-in, and a check of a session at Dex"),
    ),
    (
        "local_account.password_set",
        Writer::By("a setup link's page"),
    ),
    (
        "local_account.admin_link_created",
        Writer::By("`sekisho admin-link`"),
    ),
    (
        "tool_grant.stale",
        Writer::By("a probe of an MCP server, and a catalog sync being applied"),
    ),
    (
        "tool_grant.carried_over",
        Writer::By("a probe of an MCP server"),
    ),
    (
        "tool.first_seen_read_only",
        Writer::By("a probe of an MCP server"),
    ),
    (
        "webhook.disabled",
        Writer::By("a webhook delivery that its receiver answers with 410"),
    ),
];
