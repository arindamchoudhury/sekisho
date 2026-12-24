//! Model calls (plan 6; D364): one row for each request to a model, written
//! in the transaction that charges the budgets.
//!
//! The request's ID is taken first, in `model_call_ids`. A report that comes
//! again, because agentgateway repeated it or because a commit's answer was
//! lost and the charge was tried again, finds the ID taken and changes
//! nothing, whatever figures it carries.
//!
//! The row, the day's total and every budget commit together. Every charge
//! takes its locks in one order, the day's total and then the budgets by ID,
//! so charges never deadlock with each other.

use sekisho_core::audit::{Actor, EnvRef, ID_MAX, NAME_MAX, USER_AGENT_MAX, cut};
use sekisho_core::coding_tool::ToolInfo;
use sekisho_core::money::MicroUsd;
pub use sekisho_core::pricing::PartSpend;
use sekisho_core::semconv::SCHEMA_VERSION;
use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::budgets::{Spent, charge};
use crate::{Result, Store, StoreError};

/// The shares of a budget's limit, in percent, whose crossing a charge
/// reports.
pub const THRESHOLDS: [u8; 3] = [50, 80, 100];

/// One request to a model, as it is recorded and charged.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelCall {
    /// What makes the request count once: Sekisho's own ID for it.
    pub request_id: String,
    /// When the request started, as Sekisho first heard of it.
    pub occurred_at: OffsetDateTime,
    /// Whom the call is charged to, and the person they act for: an agent
    /// key's creator, or the person in a delegated token.
    pub actor: Actor,
    /// The environment key's public ID; `None` for a session.
    pub key_id: Option<String>,
    pub environment: EnvRef,
    /// The environment's labels at the time of the call.
    pub labels: Value,
    pub provider: String,
    pub model: String,
    pub tokens: Tokens,
    pub spend: PartSpend,
    /// What the budgets are charged. Not kept for an unpriced call.
    pub total: MicroUsd,
    pub priced_by: PricedBy,
    /// Sekisho counted the tokens itself: the provider's counts never came.
    pub estimated: bool,
    /// The answer's HTTP status; `None` when no provider answered.
    pub status: Option<u16>,
    pub tool: ToolInfo,
    pub user_agent: Option<String>,
    pub trace_id: Option<String>,
}

/// A request's token counts, each apart from the others: `input` is the
/// prompt without its cache reads and writes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    /// `None` when the provider gives no such count, which is not 0.
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}

/// Where a call's price came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PricedBy {
    /// The admin's prices for the model.
    Admin,
    /// agentgateway's catalog, or Sekisho's copy of it for an estimate.
    Catalog,
    /// No price, or an error answer, which isn't billed: nothing is charged.
    Unpriced,
}

impl PricedBy {
    pub fn as_str(self) -> &'static str {
        match self {
            PricedBy::Admin => "admin",
            PricedBy::Catalog => "catalog",
            PricedBy::Unpriced => "unpriced",
        }
    }
}

/// What [`Store::record_model_call`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Charged {
    /// `false` when the request was recorded before: nothing was changed.
    pub new: bool,
    /// The thresholds this charge crossed, by budget, lowest first.
    pub crossings: Vec<Crossing>,
}

/// A charge that took a budget's spend to one of [`THRESHOLDS`] or past it.
/// In each window exactly one charge crosses each threshold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crossing {
    pub budget: Uuid,
    pub window_start: OffsetDateTime,
    pub threshold_percent: u8,
    pub before: MicroUsd,
    pub after: MicroUsd,
    pub limit: MicroUsd,
}

impl Store {
    /// Records `call` and charges its total to each of `budgets`, in the
    /// window containing `now`, in one transaction. A request ID that is
    /// already recorded changes nothing. A budget deleted meanwhile is
    /// skipped. Waits for room when too many charges are running.
    pub async fn record_model_call(
        &self,
        call: &ModelCall,
        budgets: &[Uuid],
        now: OffsetDateTime,
    ) -> Result<Charged> {
        // Held for this attempt alone, not while a caller pauses before
        // another. An error means the semaphore is closed, which it never is.
        let _room = self.charges.acquire().await.ok();
        match self.record_once(call, budgets, now).await {
            // The server makes the current month's partition and the next
            // ones, but a call that started just before a month ended can be
            // the first of a month the server never ran in.
            Err(StoreError::Db(error)) if no_partition(&error) => {
                self.ensure_partition_for(call.occurred_at).await?;
                self.record_once(call, budgets, now).await
            }
            result => result,
        }
    }

    async fn record_once(
        &self,
        call: &ModelCall,
        budgets: &[Uuid],
        now: OffsetDateTime,
    ) -> Result<Charged> {
        let mut tx = self.pool.begin().await?;
        // Two reports of one request at once: the second waits here until the
        // first commits, then finds the ID taken.
        let new = sqlx::query(
            "insert into model_call_ids (request_id, occurred_at) values ($1, $2) \
             on conflict (request_id) do nothing",
        )
        .bind(text(&call.request_id, ID_MAX))
        .bind(call.occurred_at)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            == 1;
        if !new {
            return Ok(Charged {
                new,
                crossings: Vec::new(),
            });
        }
        insert(&mut tx, call).await?;
        let spent = match call.priced_by {
            PricedBy::Unpriced => Vec::new(),
            PricedBy::Admin | PricedBy::Catalog => {
                charge(&mut tx, budgets, call.total, now).await?
            }
        };
        tx.commit().await?;
        Ok(Charged {
            new,
            crossings: spent.iter().flat_map(crossings).collect(),
        })
    }
}

/// Writes the call's row and adds it to its day's total.
async fn insert(conn: &mut PgConnection, call: &ModelCall) -> Result<()> {
    let ModelCall {
        actor,
        environment,
        tokens,
        spend,
        tool,
        ..
    } = call;
    let on_behalf_of = actor.on_behalf_of.as_ref();
    let total = (call.priced_by != PricedBy::Unpriced).then_some(call.total.0);
    let count = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    let cost = |part: Option<MicroUsd>| part.map(|m| m.0);
    // One statement, so the day's total is one round trip less.
    sqlx::query(
        "with call as ( \
             insert into model_calls (id, occurred_at, schema_version, request_id, actor_kind, \
                 actor_id, actor_name, on_behalf_of_id, on_behalf_of_name, key_id, \
                 environment_id, environment_name, labels, provider, model, input_tokens, \
                 output_tokens, cache_read_tokens, cache_write_tokens, cost_input, cost_output, \
                 cost_cache_read, cost_cache_write, cost_total, priced_by, estimated, status, \
                 tool_name, tool_version, tool_session, user_agent, trace_id) \
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, \
                 $16, $17, $18, $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, $29, $30, $31, \
                 $32) \
             returning * \
         ) \
         insert into spend_daily as d (day, payer_id, environment_id, key_id, model, tool_name, \
             labels_sha256, labels, payer_name, environment_name, calls, input_tokens, \
             output_tokens, cache_read_tokens, cache_write_tokens, cost_input, cost_output, \
             cost_cache_read, cost_cache_write, cost_total) \
         select (occurred_at at time zone 'UTC')::date, \
             coalesce(actor_id, '00000000-0000-0000-0000-000000000000'), environment_id, \
             coalesce(key_id, ''), model, tool_name, sha256(convert_to(labels::text, 'UTF8')), \
             labels, actor_name, environment_name, 1, input_tokens, output_tokens, \
             cache_read_tokens, cache_write_tokens, cost_input, cost_output, cost_cache_read, \
             cost_cache_write, cost_total \
         from call \
         on conflict (day, payer_id, environment_id, key_id, model, tool_name, labels_sha256) \
         do update set \
             payer_name = coalesce(excluded.payer_name, d.payer_name), \
             environment_name = excluded.environment_name, \
             calls = d.calls + 1, \
             input_tokens = sekisho_add(d.input_tokens, excluded.input_tokens), \
             output_tokens = sekisho_add(d.output_tokens, excluded.output_tokens), \
             cache_read_tokens = sekisho_add(d.cache_read_tokens, excluded.cache_read_tokens), \
             cache_write_tokens = sekisho_add(d.cache_write_tokens, excluded.cache_write_tokens), \
             cost_input = sekisho_add(d.cost_input, excluded.cost_input), \
             cost_output = sekisho_add(d.cost_output, excluded.cost_output), \
             cost_cache_read = sekisho_add(d.cost_cache_read, excluded.cost_cache_read), \
             cost_cache_write = sekisho_add(d.cost_cache_write, excluded.cost_cache_write), \
             cost_total = sekisho_add(d.cost_total, excluded.cost_total)",
    )
    .bind(Uuid::now_v7())
    .bind(call.occurred_at)
    .bind(i16::try_from(SCHEMA_VERSION).unwrap_or(i16::MAX))
    .bind(text(&call.request_id, ID_MAX))
    .bind(actor.kind.as_str())
    .bind(actor.id)
    .bind(actor.name.as_deref().map(|name| text(name, NAME_MAX)))
    .bind(on_behalf_of.map(|(id, _)| *id))
    .bind(on_behalf_of.map(|(_, name)| text(name, NAME_MAX)))
    .bind(call.key_id.as_deref())
    .bind(environment.id)
    .bind(text(&environment.name, NAME_MAX))
    .bind(&call.labels)
    .bind(text(&call.provider, NAME_MAX))
    .bind(text(&call.model, NAME_MAX))
    .bind(count(tokens.input))
    .bind(count(tokens.output))
    .bind(tokens.cache_read.map(count))
    .bind(tokens.cache_write.map(count))
    .bind(cost(spend.input))
    .bind(cost(spend.output))
    .bind(cost(spend.cache_read))
    .bind(cost(spend.cache_write))
    .bind(total)
    .bind(call.priced_by.as_str())
    .bind(call.estimated)
    .bind(call.status.and_then(|status| i16::try_from(status).ok()))
    .bind(tool.name.as_str())
    .bind(tool.version.as_deref().map(|v| text(v, ID_MAX)))
    .bind(tool.session.as_deref().map(|s| text(s, ID_MAX)))
    .bind(call.user_agent.as_deref().map(|u| text(u, USER_AGENT_MAX)))
    .bind(call.trace_id.as_deref().map(|t| text(t, ID_MAX)))
    .execute(conn)
    .await?;
    Ok(())
}

/// `value` as a text column takes it: a client chose the model's name, and a
/// character PostgreSQL refuses, or a length an index does, must not lose the
/// charge.
fn text(value: &str, max: usize) -> String {
    let printable: String = value.chars().filter(|c| !c.is_control()).collect();
    cut(&printable, max).to_owned()
}

/// The thresholds between the budget's spend before a charge and after it.
fn crossings(spent: &Spent) -> impl Iterator<Item = Crossing> + '_ {
    let limit = i128::from(spent.limit.0);
    THRESHOLDS
        .into_iter()
        .filter(move |&percent| {
            // Whole numbers, so 80 % of an odd limit isn't rounded.
            let threshold = limit * i128::from(percent);
            i128::from(spent.before.0) * 100 < threshold
                && threshold <= i128::from(spent.after.0) * 100
        })
        .map(|threshold_percent| Crossing {
            budget: spent.budget,
            window_start: spent.window_start,
            threshold_percent,
            before: spent.before,
            after: spent.after,
            limit: spent.limit,
        })
}

/// Whether `error` says that no partition takes the row. It has a failed
/// CHECK's code, but names no constraint.
fn no_partition(error: &sqlx::Error) -> bool {
    matches!(error, sqlx::Error::Database(d)
        if d.code().as_deref() == Some("23514") && d.constraint().is_none())
}
