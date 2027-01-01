//! What an audit record holds (plan 6; D357, D358, D359): who did what,
//! to what, from where, with which outcome. Typed fields only: a token, a
//! secret, a prompt, an answer or a tool's arguments has no field, so none
//! can be recorded by mistake.
//!
//! Names are kept apart from the words that describe them: an event's name
//! comes from [`EVENTS`] and a reason from [`REASONS`], both closed lists, so
//! what a SIEM filters on never drifts. `AuditEvent::new` and
//! [`AuditEvent::with_reason`] refuse a name that isn't listed in debug and
//! test builds.

use std::net::IpAddr;

use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::coding_tool::ToolInfo;

/// How it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Success,
    Failure,
    /// Not known when the record was written (a call still running).
    Unknown,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Success => "success",
            Outcome::Failure => "failure",
            Outcome::Unknown => "unknown",
        }
    }
}

/// Who acts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActorKind {
    Person,
    Agent,
    /// An audit key (D383): a program's, and nobody's.
    AuditKey,
    /// Nobody who authenticated: a request without a credential, or one
    /// whose credential didn't verify.
    Anonymous,
    /// Sekisho itself: a start, a retention run, a sync.
    System,
}

impl ActorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorKind::Person => "person",
            ActorKind::Agent => "agent",
            ActorKind::AuditKey => "audit_key",
            ActorKind::Anonymous => "anonymous",
            ActorKind::System => "system",
        }
    }
}

/// Who acted, with names as they were: a record outlives the person or the
/// agent it names (D357).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    pub kind: ActorKind,
    pub id: Option<Uuid>,
    pub name: Option<String>,
    /// The person behind an agent: the one in a delegated token's `act.sub`,
    /// or the creator of an agent key.
    pub on_behalf_of: Option<(Uuid, String)>,
}

impl Actor {
    pub fn person(id: Uuid, name: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::Person,
            id: Some(id),
            name: Some(cut_owned(name.into(), NAME_MAX)),
            on_behalf_of: None,
        }
    }

    pub fn agent(id: Uuid, name: impl Into<String>, on_behalf_of: Option<(Uuid, String)>) -> Self {
        Self {
            kind: ActorKind::Agent,
            id: Some(id),
            name: Some(cut_owned(name.into(), NAME_MAX)),
            on_behalf_of: on_behalf_of.map(|(id, name)| (id, cut_owned(name, NAME_MAX))),
        }
    }

    /// An audit key, by its name. It has no ID, since no person acts; which
    /// key it was is the credential's to say.
    pub fn audit_key(name: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::AuditKey,
            id: None,
            name: Some(cut_owned(name.into(), NAME_MAX)),
            on_behalf_of: None,
        }
    }

    pub fn anonymous() -> Self {
        Self {
            kind: ActorKind::Anonymous,
            id: None,
            name: None,
            on_behalf_of: None,
        }
    }

    pub fn system() -> Self {
        Self {
            kind: ActorKind::System,
            id: None,
            name: None,
            on_behalf_of: None,
        }
    }
}

/// What kind of credential a request presented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CredentialKind {
    /// An environment key (`sek_<id>_<secret>`).
    Key,
    /// A session token.
    Session,
    /// A delegated token (a person acting as an agent, D342).
    Delegated,
    /// The caller token Sekisho gives an agent (D341).
    Caller,
    /// A token for one MCP endpoint (D252).
    McpToken,
    /// An audit key (`sekaudit_<id>_<secret>`, D383).
    AuditKey,
}

impl CredentialKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CredentialKind::Key => "key",
            CredentialKind::Session => "session",
            CredentialKind::Delegated => "delegated",
            CredentialKind::Caller => "caller",
            CredentialKind::McpToken => "mcp_token",
            CredentialKind::AuditKey => "audit_key",
        }
    }
}

/// Which credential, by a public identifier: a key's `<id>`, a session's ID
/// or a token's `jti`. Never a secret, and never a token (D357).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credential {
    pub kind: CredentialKind,
    pub id: String,
}

/// An environment, by its ID and its name when it happened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvRef {
    pub id: Uuid,
    pub name: String,
}

/// What an event is about: a key, a group, an entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub kind: &'static str,
    pub id: Option<String>,
    pub name: Option<String>,
}

/// The longest User-Agent kept, in characters (D229).
pub const USER_AGENT_MAX: usize = 256;

/// The longest identifier a client can make us hold (a credential's public
/// id, a request ID, a trace ID, a tool's version or session), in characters.
pub const ID_MAX: usize = 128;

/// The longest name or free label kept, in characters.
pub const NAME_MAX: usize = 256;

/// `text` cut to at most `max` characters, on a character boundary. The
/// table's checks count characters, so a longer value would be refused by
/// the database and, in a change's transaction, abort it.
pub fn cut(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((end, _)) => &text[..end],
        None => text,
    }
}

fn cut_owned(text: String, max: usize) -> String {
    if text.chars().nth(max).is_none() {
        return text;
    }
    cut(&text, max).to_owned()
}

/// The longest URL or client ID put in `details`, in characters: they have no
/// limit of their own, and a `details` past its limit is dropped whole.
pub const URL_MAX: usize = 1024;

/// How many bytes of JSON [`listed`] takes at most: half of what a record's
/// `details` may hold.
const LISTED_MAX_BYTES: usize = 2048;

/// A list someone else chose the length of (the scopes a server granted), for
/// a record's `details`: the first of it, then how many more there were. A
/// `details` past its limit would be dropped whole. So would one with a NUL,
/// which `jsonb` refuses: control characters are left out.
pub fn listed(list: &[String]) -> Value {
    listed_within(list, LISTED_MAX_BYTES)
}

/// [`listed`], taking at most `max_bytes` of JSON, escapes included, and then
/// the note of how many more there were.
pub fn listed_within(list: &[String], max_bytes: usize) -> Value {
    let mut room = max_bytes;
    let mut out: Vec<Value> = Vec::new();
    for item in list {
        let item: String = item.chars().filter(|c| !c.is_control()).collect();
        let item = Value::from(item);
        let size = item.to_string().len() + 1;
        if size > room {
            out.push(format!("… and {} more", list.len() - out.len()).into());
            break;
        }
        room -= size;
        out.push(item);
    }
    Value::Array(out)
}

/// One audit record.
#[derive(Clone, Debug, PartialEq)]
pub struct AuditEvent {
    /// From [`EVENTS`].
    pub name: &'static str,
    pub outcome: Outcome,
    /// From [`REASONS`].
    pub reason: Option<&'static str>,
    /// When it happened, which decides the monthly partition it lands in.
    pub occurred_at: OffsetDateTime,
    pub actor: Actor,
    pub credential: Option<Credential>,
    pub environment: Option<EnvRef>,
    pub client_address: Option<IpAddr>,
    pub user_agent: Option<String>,
    pub tool: Option<ToolInfo>,
    pub request_id: Option<String>,
    pub trace_id: Option<String>,
    pub route: Option<&'static str>,
    pub target: Option<Target>,
    /// The target's public view before and after an admin change.
    pub before: Option<Value>,
    pub after: Option<Value>,
    /// Small extras (at most 8 KiB): counts, versions, a filter. Never a
    /// secret.
    pub details: Value,
}

impl AuditEvent {
    pub fn new(name: &'static str, outcome: Outcome, actor: Actor, now: OffsetDateTime) -> Self {
        debug_assert!(EVENTS.contains(&name), "{name} is not a listed audit event");
        Self {
            name,
            outcome,
            reason: None,
            occurred_at: now,
            actor,
            credential: None,
            environment: None,
            client_address: None,
            user_agent: None,
            tool: None,
            request_id: None,
            trace_id: None,
            route: None,
            target: None,
            before: None,
            after: None,
            details: Value::Object(Default::default()),
        }
    }

    pub fn with_reason(mut self, reason: &'static str) -> Self {
        debug_assert!(
            REASONS.contains(&reason),
            "{reason} is not a listed audit reason"
        );
        self.reason = Some(reason);
        self
    }

    /// The credential, its public id cut to [`ID_MAX`] characters.
    pub fn with_credential(mut self, credential: Credential) -> Self {
        self.credential = Some(Credential {
            kind: credential.kind,
            id: cut_owned(credential.id, ID_MAX),
        });
        self
    }

    pub fn with_environment(mut self, environment: EnvRef) -> Self {
        self.environment = Some(EnvRef {
            id: environment.id,
            name: cut_owned(environment.name, NAME_MAX),
        });
        self
    }

    pub fn with_client_address(mut self, address: IpAddr) -> Self {
        self.client_address = Some(address);
        self
    }

    /// The client's own User-Agent, cut to [`USER_AGENT_MAX`] characters.
    pub fn with_user_agent(mut self, user_agent: &str) -> Self {
        self.user_agent = Some(cut(user_agent, USER_AGENT_MAX).to_owned());
        self
    }

    pub fn with_tool(mut self, tool: ToolInfo) -> Self {
        self.tool = Some(ToolInfo {
            name: tool.name,
            version: tool.version.map(|v| cut_owned(v, ID_MAX)),
            session: tool.session.map(|s| cut_owned(s, ID_MAX)),
        });
        self
    }

    /// The request ID, cut to [`ID_MAX`] characters.
    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(cut_owned(request_id.into(), ID_MAX));
        self
    }

    /// The trace ID, cut to [`ID_MAX`] characters.
    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        self.trace_id = Some(cut_owned(trace_id.into(), ID_MAX));
        self
    }

    pub fn with_route(mut self, route: &'static str) -> Self {
        self.route = Some(route);
        self
    }

    pub fn with_target(mut self, target: Target) -> Self {
        self.target = Some(Target {
            kind: target.kind,
            id: target.id.map(|id| cut_owned(id, NAME_MAX)),
            name: target.name.map(|name| cut_owned(name, NAME_MAX)),
        });
        self
    }

    pub fn with_before(mut self, before: Value) -> Self {
        self.before = Some(before);
        self
    }

    pub fn with_after(mut self, after: Value) -> Self {
        self.after = Some(after);
        self
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = details;
        self
    }

    /// The credential, the client's address, the User-Agent and the request ID,
    /// from the context of whoever acts.
    pub fn with_context(mut self, context: &AuditContext) -> Self {
        self.credential = context.credential.as_ref().map(|c| Credential {
            kind: c.kind,
            id: cut(&c.id, ID_MAX).to_owned(),
        });
        self.client_address = context.client_address;
        self.user_agent = context
            .user_agent
            .as_deref()
            .map(|ua| cut(ua, USER_AGENT_MAX).to_owned());
        self.request_id = context
            .request_id
            .as_deref()
            .map(|id| cut(id, ID_MAX).to_owned());
        self
    }

    /// Whether the writer may fold this event into an identical one that came
    /// moments before (D359): a refusal, and of what succeeds only a recorded
    /// read of the audit, whose pages are one read.
    pub fn collapses(&self) -> bool {
        match self.outcome {
            Outcome::Success => self.name == "audit.viewed",
            Outcome::Failure | Outcome::Unknown => COLLAPSING.contains(&self.name),
        }
    }
}

/// Who is acting, for what the store records in the change's own transaction
/// (D358). The actor is a verified person, agent or audit key, `anonymous`, or
/// `system`; the address and the User-Agent are the connection's (D277), never a
/// field the client wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditContext {
    pub actor: Actor,
    /// What the actor signed in with. None for `system` and `anonymous`.
    pub credential: Option<Credential>,
    pub client_address: Option<IpAddr>,
    pub user_agent: Option<String>,
    pub request_id: Option<String>,
}

impl AuditContext {
    /// Sekisho's own work, with no request behind it: a purge, a sweep, a
    /// scheduled sync, a migration.
    pub fn system() -> Self {
        Self {
            actor: Actor::system(),
            credential: None,
            client_address: None,
            user_agent: None,
            request_id: None,
        }
    }

    /// The same request, by `actor` instead, known only once it was looked up.
    pub fn acting(&self, actor: Actor, credential: Option<Credential>) -> Self {
        Self {
            actor,
            credential,
            ..self.clone()
        }
    }

    /// An event by this actor, from this address.
    pub fn event(&self, name: &'static str, outcome: Outcome, now: OffsetDateTime) -> AuditEvent {
        AuditEvent::new(name, outcome, self.actor.clone(), now).with_context(self)
    }
}

/// The events whose repeats within one minute are one row with a count
/// (D359): refusals. A burst of them (a leaked key in a loop, a scanner)
/// stays visible without filling the table.
pub const COLLAPSING: &[&str] = &[
    "auth.refused",
    "access.refused",
    "token.refresh_refused",
    "token.exchange_refused",
    "mcp.scope_beyond_cap",
    "auth.failed",
    "account.client_denied",
    "account.connect_refused",
];

/// Every event name, closed. A new one is added here with the code that
/// writes it, and `docs/audit.md` lists it.
pub const EVENTS: &[&str] = &[
    // The log of the log (D360), and the log's own failures (D358).
    "audit.started",
    "audit.records_lost",
    "audit.viewed",
    "audit.exported",
    "audit.log_level_changed",
    "audit.retention_changed",
    "audit.retention_applied",
    "audit.legal_hold_changed",
    // Refusals (D354, D359).
    "auth.refused",
    "access.refused",
    "token.refresh_refused",
    "token.exchange_refused",
    "mcp.scope_beyond_cap",
    // Sign-in, sessions and tokens (D274, D275).
    "auth.succeeded",
    "auth.failed",
    "session.opened",
    "session.ended",
    "token.delegated_issued",
    // MCP clients and connected accounts (D274, D275).
    "account.client_registered",
    "account.client_approved",
    "account.client_denied",
    "account.connected",
    "account.connect_refused",
    "account.disconnected",
    // Calls and probes (D106, D365).
    "agent.call_ended",
    "tool_probe.failed",
    // People, groups and local accounts.
    "user.updated",
    "user.disabled",
    "user.enabled",
    "user.admin_granted",
    "user.admin_revoked",
    "user.auditor_granted",
    "user.auditor_revoked",
    "user.offboarded",
    "group.created",
    "group.deleted",
    "group.members_changed",
    "local_account.created",
    "local_account.password_reset",
    "local_account.password_set",
    "local_account.admin_link_created",
    "local_account.deleted",
    // Audit keys (D383).
    "audit_key.created",
    "audit_key.revoked",
    // Keys, agents, grants and budgets.
    "key.created",
    "key.suspended",
    "key.resumed",
    "key.revoked",
    "agent.created",
    "agent.updated",
    "agent.disabled",
    "agent.enabled",
    "agent.linked",
    "agent.unlinked",
    "agent_access.granted",
    "agent_access.taken",
    "agent_key.created",
    "agent_key.suspended",
    "agent_key.resumed",
    "agent_key.revoked",
    "agent_key.rotated",
    "agent_budget.created",
    "agent_budget.deleted",
    "tool_grant.requested",
    "tool_grant.approved",
    "tool_grant.refused",
    "tool_grant.revoked",
    "tool_grant.stale",
    "tool_grant.carried_over",
    "tool.first_seen_read_only",
    "budget.created",
    "budget.deleted",
    // Sign-in setup and signing keys.
    "connector.created",
    "connector.updated",
    "connector.deleted",
    "signing_key.rotated",
    // Providers, models, environments and catalogs (D177).
    "provider.created",
    "provider.updated",
    "provider.deleted",
    "provider.key_replaced",
    "model.created",
    "model.deleted",
    "environment.created",
    "environment.updated",
    "environment.deleted",
    "environment.access_changed",
    "catalog_source.created",
    "catalog_source.updated",
    "catalog_source.deleted",
    "catalog_source.synced",
    "catalog_source.applied",
    "catalog.entry_owner_changed",
    "catalog.entry_quarantined",
    "catalog.entry_quarantine_lifted",
    "registry_credential.created",
    "registry_credential.updated",
    "registry_credential.deleted",
    "package_registry.created",
    "package_registry.updated",
    "package_registry.deleted",
    "mcp_settings.updated",
    "mcp_client.set",
    "mcp_client.deleted",
    "agent_credential.set",
    "agent_credential.deleted",
    "git_mode.enabled",
    "git_mode.updated",
    "git_mode.disabled",
    "git_mode.applied",
    "setting.changed",
    // Webhooks (D362).
    "webhook.created",
    "webhook.updated",
    "webhook.deleted",
    "webhook.secret_rotated",
    "webhook.disabled",
];

/// Every reason code, closed: the `reason` the API and the hooks answer with
/// where they answer with one, and the reasons a session or an account ends
/// (D359). A new one is added here with the code that writes it.
pub const REASONS: &[&str] = &[
    // A credential that didn't authenticate.
    "no_credential",
    "malformed_credential",
    "unknown_key",
    "revoked",
    "expired",
    "suspended",
    "invalid",
    "invalid_token",
    "token_expired",
    "session_ended",
    "unavailable",
    // An authenticated caller refused.
    "wrong_environment",
    "no_access",
    "not_admin",
    "model_not_allowed",
    "model_not_found",
    "api_not_served",
    "unreadable_fields",
    "second_model_hidden",
    "second_model_not_allowed",
    "key_limits",
    "limits_too_large",
    "agent_tools_too_many",
    "budget_exhausted",
    "server_quarantined",
    "tool_not_granted",
    "delegation_refused",
    "bad_origin",
    "scope_beyond_cap",
    "wrong_person",
    // What was asked for isn't there for this caller.
    "not_found",
    // A level the caller doesn't hold (the admin API).
    "forbidden",
    // A request Sekisho wouldn't pass on to an agent (A2A).
    "not_json",
    "batch",
    "duplicate_key",
    "respelled_key",
    "method_not_allowed",
    "push_notifications",
    "list_tasks",
    "too_large",
    // A refused refresh or exchange (OAuth 2.1, RFC 8693).
    "session_expired",
    "refresh_reused",
    "idp_refused",
    "invalid_request",
    "invalid_grant",
    "invalid_target",
    "invalid_client",
    "unauthorized_client",
    // A refused sign-in, or a person's no to one or to a client.
    "invalid_credentials",
    "user_disabled",
    "unknown_account",
    "other_browser",
    "denied",
    "cancelled",
    // Why a server couldn't be connected (`ConnectError`).
    "not_needed",
    "no_oauth_client",
    "server_failed",
    "wrong_issuer",
    "server_refused",
    "superseded",
    // Why a session ended, with `revoked` and `idp_refused` above. The first
    // three end a person's connected accounts too.
    "disabled",
    "offboarded",
    "connector_deleted",
    "password_reset",
    // Only in records from before sessions had an absolute limit.
    "idle",
    "reused",
    "code_reused",
    "absolute_limit",
    // Why Sekisho or a person ended a connected account.
    "by_person",
    "source_removed",
    "no_environment",
    "client_removed",
    "cap_changed",
    "server_moved",
];
