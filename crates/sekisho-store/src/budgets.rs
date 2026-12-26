use std::collections::HashMap;

use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::keys::EnvKeyId;
use sekisho_core::money::MicroUsd;
use sekisho_core::names::EnvName;
use sekisho_core::window::{BudgetWindow, WindowKind};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::change::{BudgetRecord, change_event, who};
use crate::audit::record;
use crate::error::{FieldError, bad_column, check, check_label};
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store, StoreError};

/// Whose spend a budget limits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BudgetScope {
    /// One person (a user ID), within one environment or (`None`) across
    /// all of them.
    Person {
        person: Uuid,
        environment: Option<EnvName>,
    },
    /// Everyone using the environment, pooled.
    Environment(EnvName),
    Key(EnvKeyId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewBudget {
    pub name: String,
    pub scope: BudgetScope,
    pub limit: MicroUsd,
    pub window: BudgetWindow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    pub id: Uuid,
    pub name: String,
    pub scope: BudgetScope,
    pub limit: MicroUsd,
    pub window: BudgetWindow,
    /// Rolling windows count from here.
    pub created_at: OffsetDateTime,
}

/// One budget's total before and after a charge, in the current window.
/// For any threshold `t`, exactly one charge has `before < t <= after`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Charged {
    pub budget: Uuid,
    pub before: MicroUsd,
    pub after: MicroUsd,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BudgetStatus {
    pub budget: Budget,
    /// Spend in the current window.
    pub spent: MicroUsd,
    /// The end of the current window.
    pub resets_at: OffsetDateTime,
}

impl BudgetStatus {
    pub fn exhausted(&self) -> bool {
        self.spent >= self.budget.limit
    }
}

/// Expands to the budget query up to its filter.
macro_rules! select_budgets {
    () => {
        "select b.id, b.name, b.scope, e.name as environment, b.key_id, b.person_id, \
         b.limit_micro_usd, b.window_kind, b.calendar, b.created_at \
         from budgets b left join environments e on e.id = b.environment_id"
    };
}

fn validate(new: &NewBudget) -> Vec<FieldError> {
    let mut errors = Vec::new();
    check_label(&mut errors, "name", &new.name);
    if new.limit.0 < 0 {
        errors.push(FieldError::new("limit", "must not be negative"));
    }
    errors
}

fn window_from_row(row: &PgRow) -> Result<BudgetWindow> {
    let kind: String = row.try_get("window_kind")?;
    Ok(BudgetWindow {
        kind: WindowKind::parse(&kind).ok_or_else(|| bad_column("window kind", &kind))?,
        calendar: row.try_get("calendar")?,
    })
}

fn from_row(row: &PgRow) -> Result<Budget> {
    let scope: String = row.try_get("scope")?;
    let environment = || -> Result<Option<EnvName>> {
        row.try_get::<Option<String>, _>("environment")?
            .map(|e| EnvName::parse(&e).map_err(|_| bad_column("environment name", &e)))
            .transpose()
    };
    let scope = match scope.as_str() {
        "environment" => BudgetScope::Environment(
            environment()?.ok_or_else(|| bad_column("budget environment", "null"))?,
        ),
        "key" => {
            let key: Option<String> = row.try_get("key_id")?;
            let key = key.unwrap_or_default();
            BudgetScope::Key(EnvKeyId::parse(&key).ok_or_else(|| bad_column("budget key", &key))?)
        }
        "person" => BudgetScope::Person {
            person: row
                .try_get::<Option<Uuid>, _>("person_id")?
                .ok_or_else(|| bad_column("budget person", "null"))?,
            environment: environment()?,
        },
        other => return Err(bad_column("budget scope", other)),
    };
    Ok(Budget {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        scope,
        limit: MicroUsd(row.try_get("limit_micro_usd")?),
        window: window_from_row(row)?,
        created_at: row.try_get("created_at")?,
    })
}

/// The environment's id, locked against deletion until the transaction ends.
async fn environment_id(conn: &mut PgConnection, name: &EnvName) -> Result<Uuid> {
    sqlx::query_scalar("select id from environments where name = $1 for key share")
        .bind(name.as_str())
        .fetch_optional(conn)
        .await?
        .ok_or_else(|| {
            StoreError::Validation(vec![FieldError::new(
                "environment",
                format!("no environment named {name}"),
            )])
        })
}

/// The budgets that go with the environment (its own, those of a person in
/// it and those of its keys), each in a line, by name. They stay locked: one
/// being changed or deleted is waited for.
pub(crate) async fn budgets_of_environment(
    conn: &mut PgConnection,
    environment: Uuid,
) -> Result<Vec<String>> {
    let rows = sqlx::query(concat!(
        select_budgets!(),
        " where b.environment_id = $1 \
          or b.key_id in (select id from env_keys where environment_id = $1) \
          order by b.name, b.id for update of b"
    ))
    .bind(environment)
    .fetch_all(&mut *conn)
    .await?;
    let budgets = rows.iter().map(from_row).collect::<Result<Vec<_>>>()?;
    let people: Vec<Uuid> = budgets
        .iter()
        .filter_map(|b| match b.scope {
            BudgetScope::Person { person, .. } => Some(person),
            BudgetScope::Environment(_) | BudgetScope::Key(_) => None,
        })
        .collect();
    let people = who(conn, &people).await?;
    Ok(budgets
        .iter()
        .map(|b| {
            let of = match &b.scope {
                BudgetScope::Environment(_) => "environment".to_owned(),
                BudgetScope::Key(id) => format!("key {id}"),
                BudgetScope::Person { person, .. } => match people.get(person) {
                    Some(who) if who.agent => format!("agent {}", who.name),
                    Some(who) => format!("person {}", who.name),
                    None => format!("person {person}"),
                },
            };
            let kind = b.window.kind.as_str();
            let how = if b.window.calendar {
                "calendar"
            } else {
                "rolling"
            };
            format!("{}: {of}, {} micro-USD, {how} {kind}", b.name, b.limit.0)
        })
        .collect())
}

/// What happens to a budget in its record.
#[derive(Clone, Copy)]
enum BudgetChange {
    Created,
    Deleted,
}

/// Records that `budget` was made or deleted: as `agent_budget.*` when it
/// limits an agent, whichever way it was made.
async fn record_budget(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    budget: &Budget,
    change: BudgetChange,
) -> Result<()> {
    let of = match &budget.scope {
        BudgetScope::Person { person, .. } => who(conn, &[*person]).await?.remove(person),
        BudgetScope::Environment(_) | BudgetScope::Key(_) => None,
    };
    let state = BudgetRecord::from(budget);
    let agent = of.as_ref().is_some_and(|who| who.agent);
    let (event, before, after) = match change {
        BudgetChange::Created if agent => ("agent_budget.created", None, Some(&state)),
        BudgetChange::Created => ("budget.created", None, Some(&state)),
        BudgetChange::Deleted if agent => ("agent_budget.deleted", Some(&state), None),
        BudgetChange::Deleted => ("budget.deleted", Some(&state), None),
    };
    let target = Target {
        kind: "budget",
        id: Some(budget.id.to_string()),
        name: Some(budget.name.clone()),
    };
    let now = OffsetDateTime::now_utc();
    let mut event = change_event(ctx, event, target, before, after, now);
    if let Some(who) = of {
        event = event.with_details(json!({ "person_name": who.name }));
    }
    record(conn, &event).await?;
    Ok(())
}

impl Store {
    pub async fn create_budget(&self, new: NewBudget, ctx: &AuditContext) -> Result<Budget> {
        check(validate(&new))?;
        let mut tx = self.pool.begin().await?;
        let (scope, environment, key, person) = match &new.scope {
            BudgetScope::Environment(env) => (
                "environment",
                Some(environment_id(&mut tx, env).await?),
                None,
                None,
            ),
            BudgetScope::Key(id) => {
                let found: Option<String> =
                    sqlx::query_scalar("select id from env_keys where id = $1 for key share")
                        .bind(id.as_str())
                        .fetch_optional(&mut *tx)
                        .await?;
                if found.is_none() {
                    return Err(StoreError::Validation(vec![FieldError::new(
                        "key",
                        format!("no environment key {id}"),
                    )]));
                }
                ("key", None, Some(id.as_str()), None)
            }
            BudgetScope::Person {
                person,
                environment,
            } => {
                let known: bool =
                    sqlx::query_scalar("select exists (select 1 from users where id = $1)")
                        .bind(person)
                        .fetch_one(&mut *tx)
                        .await?;
                if !known {
                    return Err(StoreError::Validation(vec![FieldError::new(
                        "person",
                        format!("no user {person}"),
                    )]));
                }
                let environment = match environment {
                    Some(env) => Some(environment_id(&mut tx, env).await?),
                    None => None,
                };
                ("person", environment, None, Some(*person))
            }
        };
        let row = sqlx::query(
            "insert into budgets (name, scope, environment_id, key_id, person_id, limit_micro_usd, \
             window_kind, calendar) values ($1, $2, $3, $4, $5, $6, $7, $8) \
             returning id, created_at",
        )
        .bind(&new.name)
        .bind(scope)
        .bind(environment)
        .bind(key)
        .bind(person)
        .bind(new.limit.0)
        .bind(new.window.kind.as_str())
        .bind(new.window.calendar)
        .fetch_one(&mut *tx)
        .await?;
        let budget = Budget {
            id: row.try_get("id")?,
            name: new.name,
            scope: new.scope,
            limit: new.limit,
            window: new.window,
            created_at: row.try_get("created_at")?,
        };
        record_budget(&mut tx, ctx, &budget, BudgetChange::Created).await?;
        notify(&mut tx, ChangeKind::Budgets).await?;
        tx.commit().await?;
        Ok(budget)
    }

    /// All budgets, sorted by name.
    pub async fn list_budgets(&self) -> Result<Vec<Budget>> {
        sqlx::query(concat!(select_budgets!(), " order by b.name, b.created_at"))
            .fetch_all(&self.pool)
            .await?
            .iter()
            .map(from_row)
            .collect()
    }

    pub async fn get_budget(&self, id: Uuid) -> Result<Budget> {
        let row = sqlx::query(concat!(select_budgets!(), " where b.id = $1"))
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(StoreError::NotFound)?;
        from_row(&row)
    }

    /// Deletes a budget and its spend history.
    pub async fn delete_budget(&self, id: Uuid, ctx: &AuditContext) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(concat!(
            select_budgets!(),
            " where b.id = $1 for update of b"
        ))
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        let budget = from_row(&row)?;
        sqlx::query("delete from budgets where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        record_budget(&mut tx, ctx, &budget, BudgetChange::Deleted).await?;
        notify(&mut tx, ChangeKind::Budgets).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The budgets a request by `person` in `env` counts against: the
    /// environment's, the key's (for a request through a key rather than a
    /// session), and the person's in this environment or across all.
    pub async fn applicable_budgets(
        &self,
        env: &EnvName,
        key: Option<&EnvKeyId>,
        person: Uuid,
    ) -> Result<Vec<Budget>> {
        sqlx::query(concat!(
            select_budgets!(),
            " where (b.scope = 'environment' and e.name = $1) \
             or (b.scope = 'key' and b.key_id = $2) \
             or (b.scope = 'person' and b.person_id = $3 \
                 and (b.environment_id is null or e.name = $1)) \
             order by b.name, b.created_at"
        ))
        .bind(env.as_str())
        .bind(key.map(EnvKeyId::as_str))
        .bind(person)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(from_row)
        .collect()
    }

    /// The budgets that count a caller: `person`'s own (in any
    /// environment), those of `environments` and those of `keys`, by name.
    pub async fn budgets_counting(
        &self,
        person: Option<Uuid>,
        environments: &[EnvName],
        keys: &[EnvKeyId],
    ) -> Result<Vec<Budget>> {
        let environments: Vec<&str> = environments.iter().map(EnvName::as_str).collect();
        let keys: Vec<&str> = keys.iter().map(EnvKeyId::as_str).collect();
        sqlx::query(concat!(
            select_budgets!(),
            " where (b.scope = 'person' and b.person_id = $1) \
             or (b.scope = 'environment' and e.name = any($2)) \
             or (b.scope = 'key' and b.key_id = any($3)) \
             order by b.name, b.created_at"
        ))
        .bind(person)
        .bind(&environments)
        .bind(&keys)
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(from_row)
        .collect()
    }

    /// Adds `amount` to each budget's spend in the window containing `now`.
    ///
    /// For tests that need a budget with spend. A request is charged by
    /// [`Store::record_model_call`], which counts it once.
    #[doc(hidden)]
    pub async fn charge(
        &self,
        budgets: &[Uuid],
        amount: MicroUsd,
        now: OffsetDateTime,
    ) -> Result<Vec<Charged>> {
        let mut tx = self.pool.begin().await?;
        let spent = charge(&mut tx, budgets, amount, now).await?;
        tx.commit().await?;
        Ok(spent
            .into_iter()
            .map(|s| Charged {
                budget: s.budget,
                before: s.before,
                after: s.after,
            })
            .collect())
    }

    /// Each budget's spend in the window containing `now`, in input order.
    pub async fn status(
        &self,
        budgets: &[Budget],
        now: OffsetDateTime,
    ) -> Result<Vec<BudgetStatus>> {
        let windows: Vec<_> = budgets
            .iter()
            .map(|b| b.window.current(now, b.created_at))
            .collect();
        let ids: Vec<Uuid> = budgets.iter().map(|b| b.id).collect();
        let starts: Vec<OffsetDateTime> = windows.iter().map(|w| w.0).collect();
        let spent: HashMap<Uuid, i64> = sqlx::query_as(
            "select s.budget_id, s.spent_micro_usd from spend s \
             join unnest($1::uuid[], $2::timestamptz[]) as current (budget_id, window_start) \
             on s.budget_id = current.budget_id and s.window_start = current.window_start",
        )
        .bind(&ids)
        .bind(&starts)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .collect();
        Ok(budgets
            .iter()
            .zip(windows)
            .map(|(budget, (_, end))| BudgetStatus {
                spent: MicroUsd(spent.get(&budget.id).copied().unwrap_or(0)),
                budget: budget.clone(),
                resets_at: end,
            })
            .collect())
    }
}

/// One budget's spend before and after a charge, with what its thresholds
/// are measured by.
pub(crate) struct Spent {
    pub budget: Uuid,
    pub window_start: OffsetDateTime,
    pub before: MicroUsd,
    pub after: MicroUsd,
    pub limit: MicroUsd,
}

/// Adds `amount` to each budget's spend in the window containing `now`, on
/// `conn`, inside the caller's transaction.
///
/// The budgets are locked by ID, so charges that share several never
/// deadlock, and against deletion, so one that is deleted meanwhile is
/// skipped here instead of failing the whole transaction. A zero amount
/// writes nothing.
pub(crate) async fn charge(
    conn: &mut PgConnection,
    budgets: &[Uuid],
    amount: MicroUsd,
    now: OffsetDateTime,
) -> Result<Vec<Spent>> {
    if amount.0 < 0 {
        return Err(StoreError::Validation(vec![FieldError::new(
            "amount",
            "must not be negative",
        )]));
    }
    if amount.0 == 0 || budgets.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        "select id, window_kind, calendar, created_at, limit_micro_usd from budgets \
         where id = any($1) order by id for key share",
    )
    .bind(budgets)
    .fetch_all(&mut *conn)
    .await?;
    let mut ids: Vec<Uuid> = Vec::with_capacity(rows.len());
    let mut starts = Vec::with_capacity(rows.len());
    let mut limits = HashMap::with_capacity(rows.len());
    for row in &rows {
        let id = row.try_get("id")?;
        let (start, _) = window_from_row(row)?.current(now, row.try_get("created_at")?);
        ids.push(id);
        starts.push(start);
        limits.insert(id, MicroUsd(row.try_get("limit_micro_usd")?));
    }
    let spent: Vec<(Uuid, OffsetDateTime, i64, i64)> = sqlx::query_as(
        "insert into spend (budget_id, window_start, spent_micro_usd) \
         select id, start, $3 from unnest($1::uuid[], $2::timestamptz[]) as t (id, start) \
         order by id \
         on conflict (budget_id, window_start) do update set \
         spent_micro_usd = sekisho_add(spend.spent_micro_usd, excluded.spent_micro_usd) \
         returning new.budget_id, new.window_start, coalesce(old.spent_micro_usd, 0), \
         new.spent_micro_usd",
    )
    .bind(&ids)
    .bind(&starts)
    .bind(amount.0)
    .fetch_all(conn)
    .await?;
    Ok(spent
        .into_iter()
        .map(|(budget, window_start, before, after)| Spent {
            budget,
            window_start,
            before: MicroUsd(before),
            after: MicroUsd(after),
            limit: limits[&budget],
        })
        .collect())
}
