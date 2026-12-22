//! Reading the audit records a test made, straight from the database.

use sqlx::{PgPool, Row};
use uuid::Uuid;

/// One row of `audit_events`, as much of it as tests look at.
#[derive(Debug, Clone)]
pub struct AuditRow {
    pub event: String,
    pub reason: Option<String>,
    pub outcome: String,
    pub actor_kind: String,
    pub actor_id: Option<Uuid>,
    pub actor_name: Option<String>,
    pub on_behalf_of_id: Option<Uuid>,
    pub credential_kind: Option<String>,
    pub credential_id: Option<String>,
    pub environment_name: Option<String>,
    pub client_address: Option<String>,
    pub request_id: Option<String>,
    pub route: Option<String>,
    /// The `details` object, as JSON text.
    pub details: String,
    pub count: i32,
    /// The whole row as JSON text, for asserting that a secret is nowhere in it.
    pub text: String,
}

/// Every audit record, oldest first. Flush the writer before asking.
pub async fn rows(pool: &PgPool) -> Vec<AuditRow> {
    let rows = sqlx::query(
        "select event, reason, outcome, actor_kind, actor_id, actor_name, on_behalf_of_id, \
         credential_kind, credential_id, environment_name, host(client_address) as client_address, \
         request_id, route, details::text as details, count, row_to_json(a)::text as text \
         from audit_events a order by occurred_at, id",
    )
    .fetch_all(pool)
    .await
    .expect("read the audit records");
    rows.iter()
        .map(|row| AuditRow {
            event: row.get("event"),
            reason: row.get("reason"),
            outcome: row.get("outcome"),
            actor_kind: row.get("actor_kind"),
            actor_id: row.get("actor_id"),
            actor_name: row.get("actor_name"),
            on_behalf_of_id: row.get("on_behalf_of_id"),
            credential_kind: row.get("credential_kind"),
            credential_id: row.get("credential_id"),
            environment_name: row.get("environment_name"),
            client_address: row.get("client_address"),
            request_id: row.get("request_id"),
            route: row.get("route"),
            details: row.get("details"),
            count: row.get("count"),
            text: row.get("text"),
        })
        .collect()
}
