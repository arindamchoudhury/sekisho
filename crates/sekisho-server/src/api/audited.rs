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
    /// Not yet: this task of the plan does it.
    Pending(u8),
}

/// Who writes an event outside the routes of [`AUDITED`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writer {
    /// This code.
    By(&'static str),
    /// Nobody yet: this task of the plan does it.
    Pending(u8),
}

use Audit::{Events, None as Nothing, Pending};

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
    // Providers, models, environments, catalogs and settings.
    ("POST", "/api/v1/providers", Pending(10)),
    ("PATCH", "/api/v1/providers/{name}", Pending(10)),
    ("DELETE", "/api/v1/providers/{name}", Pending(10)),
    ("POST", "/api/v1/models", Pending(10)),
    ("DELETE", "/api/v1/models/{name}", Pending(10)),
    ("PUT", "/api/v1/git-mode", Pending(10)),
    ("DELETE", "/api/v1/git-mode", Pending(10)),
    ("POST", "/api/v1/environments/{name}/proposals", Pending(10)),
    ("PUT", "/api/v1/environments/{name}", Pending(10)),
    ("PATCH", "/api/v1/environments/{name}", Pending(10)),
    ("DELETE", "/api/v1/environments/{name}", Pending(10)),
    ("PUT", "/api/v1/mcp-settings", Pending(10)),
    ("PUT", "/api/v1/package-registries", Pending(10)),
    ("POST", "/api/v1/catalog-sources", Pending(10)),
    ("POST", "/api/v1/catalog-sources/import-obot", Pending(10)),
    ("PATCH", "/api/v1/catalog-sources/{name}", Pending(10)),
    ("DELETE", "/api/v1/catalog-sources/{name}", Pending(10)),
    ("POST", "/api/v1/catalog-sources/{name}/sync", Pending(10)),
    ("POST", "/api/v1/catalog-sources/{name}/apply", Pending(10)),
    (
        "POST",
        "/api/v1/catalog-sources/{name}/vmcps/{key}/environment",
        Pending(10),
    ),
    (
        "PUT",
        "/api/v1/catalog/mcp-servers/{source}/{name}/oauth-client",
        Pending(10),
    ),
    (
        "DELETE",
        "/api/v1/catalog/mcp-servers/{source}/{name}/oauth-client",
        Pending(10),
    ),
    (
        "PUT",
        "/api/v1/catalog/a2a-agents/{source}/{name}/credential",
        Pending(10),
    ),
    (
        "DELETE",
        "/api/v1/catalog/a2a-agents/{source}/{name}/credential",
        Pending(10),
    ),
    (
        "PATCH",
        "/api/v1/catalog/{kind}/{source}/{name}",
        Pending(10),
    ),
    (
        "POST",
        "/api/v1/catalog/{kind}/{source}/{name}/quarantine",
        Pending(10),
    ),
    (
        "DELETE",
        "/api/v1/catalog/{kind}/{source}/{name}/quarantine",
        Pending(10),
    ),
    ("PUT", "/api/v1/registry-credentials/{host}", Pending(10)),
    ("DELETE", "/api/v1/registry-credentials/{host}", Pending(10)),
];

/// The events no route of [`AUDITED`] writes, and who does.
pub const ELSEWHERE: &[(&str, Writer)] = &[
    ("audit.started", Writer::By("`sekisho serve`, as it starts")),
    (
        "audit.records_lost",
        Writer::By("the audit writer, once it can write again"),
    ),
    ("audit.log_level_changed", Writer::Pending(12)),
    ("audit.retention_changed", Writer::Pending(12)),
    ("audit.retention_applied", Writer::Pending(12)),
    ("audit.legal_hold_changed", Writer::Pending(12)),
    ("audit.viewed", Writer::Pending(13)),
    ("audit.exported", Writer::Pending(13)),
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
    ("account.client_denied", Writer::By("the consent page")),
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
        "tool.first_seen_read_only",
        Writer::By("a probe of an MCP server"),
    ),
    ("provider.created", Writer::Pending(10)),
    ("provider.updated", Writer::Pending(10)),
    ("provider.deleted", Writer::Pending(10)),
    ("provider.key_replaced", Writer::Pending(10)),
    ("model.created", Writer::Pending(10)),
    ("model.updated", Writer::Pending(10)),
    ("model.deleted", Writer::Pending(10)),
    ("model.prices_changed", Writer::Pending(10)),
    ("environment.created", Writer::Pending(10)),
    ("environment.updated", Writer::Pending(10)),
    ("environment.deleted", Writer::Pending(10)),
    ("environment.access_changed", Writer::Pending(10)),
    ("catalog_source.created", Writer::Pending(10)),
    ("catalog_source.updated", Writer::Pending(10)),
    ("catalog_source.deleted", Writer::Pending(10)),
    ("catalog_source.synced", Writer::Pending(10)),
    ("catalog.entry_quarantined", Writer::Pending(10)),
    ("catalog.entry_quarantine_lifted", Writer::Pending(10)),
    ("registry_credential.created", Writer::Pending(10)),
    ("registry_credential.updated", Writer::Pending(10)),
    ("registry_credential.deleted", Writer::Pending(10)),
    ("package_registry.created", Writer::Pending(10)),
    ("package_registry.updated", Writer::Pending(10)),
    ("package_registry.deleted", Writer::Pending(10)),
    ("mcp_settings.updated", Writer::Pending(10)),
    ("git_mode.applied", Writer::Pending(10)),
    ("setting.changed", Writer::Pending(10)),
    ("webhook.disabled", Writer::Pending(14)),
];
