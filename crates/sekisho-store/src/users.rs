//! People: users signed in through Dex, and local accounts.
//!
//! A user is found by Dex's subject, or, for a local account, by the Dex user
//! ID Sekisho gave it; never by email. Their groups are the identity
//! provider's, from the latest sign-in, plus the Sekisho groups they're in.

use std::collections::{BTreeSet, HashMap};

use sekisho_core::access::{Access, idp_group};
use sekisho_core::audit::{AuditContext, Outcome, listed_within};
use sekisho_core::names::GroupName;
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::change::{
    AgentRecord, GROUPS_CHANGED_MAX_BYTES, PersonRecord, Who, at, change_event, not_in,
};
use crate::audit::record;
use crate::error::{FieldError, bad_column, check, is_unique_violation};
use crate::notify::{ChangeKind, notify};
use crate::sessions::end_user_sessions;
use crate::setup_links;
use crate::{Result, Store, StoreError};

/// Dex's connector for local accounts.
pub const LOCAL_CONNECTOR: &str = "local";

const EMAIL_MAX_CHARS: usize = 254;
const NAME_MAX_CHARS: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub local: bool,
    /// An agent (D334), not a person: it has no identity at Dex, is never an
    /// admin and is left out of [`Store::list_users`].
    pub agent: bool,
    /// A local account's user ID in Dex's password database.
    pub local_dex_user_id: Option<String>,
    /// Marked as an admin. Admin groups are applied by the server.
    pub admin: bool,
    /// Marked as an auditor (D382). Auditor groups are applied by the server.
    pub auditor: bool,
    /// The identity provider's groups at the latest sign-in, each named
    /// `<connector>/<group>` ([`idp_group`]).
    pub idp_groups: Vec<String>,
    /// The Sekisho groups the user is in, sorted.
    pub groups: Vec<GroupName>,
    pub dex_subject: Option<String>,
    /// The connector of the latest sign-in.
    pub dex_connector: Option<String>,
    pub disabled_at: Option<OffsetDateTime>,
    pub idp_refused_at: Option<OffsetDateTime>,
    pub last_sign_in_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
}

impl User {
    /// What decides the user's access, for `sekisho_core::access`.
    pub fn access(&self) -> Access {
        access(
            self.disabled_at.is_some(),
            self.idp_refused_at.is_some(),
            &self.idp_groups,
            self.groups.iter().map(GroupName::as_str),
        )
    }
}

fn access<'a>(
    disabled: bool,
    idp_refused: bool,
    idp_groups: &[String],
    groups: impl IntoIterator<Item = &'a str>,
) -> Access {
    let mut all: BTreeSet<String> = idp_groups.iter().cloned().collect();
    all.extend(groups.into_iter().map(str::to_owned));
    Access {
        disabled,
        idp_refused,
        groups: all,
    }
}

/// How a person came to be marked as an admin, for the record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminVia {
    /// An admin did it through the API.
    Api,
    /// The first admin, on `/setup`.
    Setup,
    /// A setup link that `sekisho admin-link` made.
    SetupLink,
}

impl AdminVia {
    fn as_str(self) -> &'static str {
        match self {
            AdminVia::Api => "api",
            AdminVia::Setup => "setup",
            AdminVia::SetupLink => "setup_link",
        }
    }
}

/// What [`Store::update_user`] sets; `None` leaves one as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UserChange {
    pub admin: Option<bool>,
    pub auditor: Option<bool>,
    pub disabled: Option<bool>,
}

/// Who Dex says signed in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignIn {
    /// Dex's `sub`.
    pub subject: String,
    pub email: String,
    pub name: String,
    /// The identity provider's groups, as it names them.
    pub groups: Vec<String>,
    pub connector_id: String,
    /// The user's ID at the connector; for `local`, the Dex user ID Sekisho
    /// gave the account.
    pub connector_user_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInOutcome {
    /// Boxed: far larger than the other outcomes.
    User(Box<User>),
    /// The user is disabled: who, for the record of the refusal.
    Disabled { user: Uuid, email: String },
    /// Dex signed in a local account Sekisho doesn't know.
    UnknownLocalAccount,
}

/// What [`Store::confirm_identity`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Confirmation {
    /// The identity is stored.
    Confirmed,
    /// The user is disabled, or gone.
    Disabled,
    /// A refusal at the identity provider was recorded meanwhile: it stands.
    Refused,
    /// Dex answered for another subject; nothing was stored.
    OtherSubject,
}

/// One user's access and admin mark, for the auth cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAccess {
    pub id: Uuid,
    pub access: Access,
    /// The admin's mark only; admin groups are applied by the server.
    pub admin_mark: bool,
    /// As a record names them: a person's email, an agent's name.
    pub name: String,
    /// The agent's name, when the user is an agent (D334) and not a person:
    /// an agent holds no access to agents and is never an admin, whatever
    /// groups it is in.
    pub agent: Option<String>,
}

/// Expands to the user query up to its filter; finish it with
/// `group by u.id`.
macro_rules! select_users {
    () => {
        "select u.id, u.email, u.name, u.local, u.kind = 'agent' as agent, \
         u.local_dex_user_id, u.admin, u.auditor, u.idp_groups, u.dex_subject, u.dex_connector, \
         u.disabled_at, u.idp_refused_at, u.last_sign_in_at, u.created_at, \
         coalesce(array_agg(g.name order by g.name) \
         filter (where g.id is not null), '{}') as groups \
         from users u \
         left join group_members gm on gm.user_id = u.id \
         left join groups g on g.id = gm.group_id"
    };
}

fn from_row(row: &PgRow) -> Result<User> {
    let groups: Vec<String> = row.try_get("groups")?;
    let groups = groups
        .iter()
        .map(|g| GroupName::parse(g).map_err(|_| bad_column("group name", g)))
        .collect::<Result<_>>()?;
    Ok(User {
        id: row.try_get("id")?,
        email: row.try_get("email")?,
        name: row.try_get("name")?,
        local: row.try_get("local")?,
        agent: row.try_get("agent")?,
        local_dex_user_id: row.try_get("local_dex_user_id")?,
        admin: row.try_get("admin")?,
        auditor: row.try_get("auditor")?,
        idp_groups: row.try_get("idp_groups")?,
        groups,
        dex_subject: row.try_get("dex_subject")?,
        dex_connector: row.try_get("dex_connector")?,
        disabled_at: row.try_get("disabled_at")?,
        idp_refused_at: row.try_get("idp_refused_at")?,
        last_sign_in_at: row.try_get("last_sign_in_at")?,
        created_at: row.try_get("created_at")?,
    })
}

pub(crate) async fn read_user(conn: &mut PgConnection, id: &Uuid) -> Result<User> {
    let row = sqlx::query(concat!(select_users!(), " where u.id = $1 group by u.id"))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(StoreError::NotFound)?;
    from_row(&row)
}

/// The access and admin mark of the listed users, or of every user, by ID.
pub(crate) async fn user_accesses(
    conn: &mut PgConnection,
    ids: Option<&[Uuid]>,
) -> Result<Vec<UserAccess>> {
    let rows = sqlx::query(
        "select u.id, u.disabled_at is not null as disabled, \
         u.idp_refused_at is not null as refused, u.admin, u.idp_groups, \
         case when u.kind = 'agent' then u.name end as agent_name, \
         case when u.kind = 'agent' then u.name else u.email end as actor_name, \
         coalesce(array_agg(g.name) filter (where g.id is not null), '{}') as groups \
         from users u \
         left join group_members gm on gm.user_id = u.id \
         left join groups g on g.id = gm.group_id \
         where $1::uuid[] is null or u.id = any($1) \
         group by u.id order by u.id",
    )
    .bind(ids)
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|row| {
            let idp_groups: Vec<String> = row.try_get("idp_groups")?;
            let groups: Vec<String> = row.try_get("groups")?;
            Ok(UserAccess {
                id: row.try_get("id")?,
                access: access(
                    row.try_get("disabled")?,
                    row.try_get("refused")?,
                    &idp_groups,
                    groups.iter().map(String::as_str),
                ),
                admin_mark: row.try_get("admin")?,
                agent: row.try_get("agent_name")?,
                name: row.try_get("actor_name")?,
            })
        })
        .collect()
}

/// The listed users' access by ID; users that don't exist are left out.
pub(crate) async fn accesses(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<HashMap<Uuid, Access>> {
    Ok(user_accesses(conn, Some(ids))
        .await?
        .into_iter()
        .map(|u| (u.id, u.access))
        .collect())
}

/// The sign-in's groups, each named `<connector>/<group>`, sorted and once
/// each: an identity provider that lists them in another order changes
/// nothing.
fn connector_groups(s: &SignIn) -> Vec<String> {
    let groups: BTreeSet<String> = s
        .groups
        .iter()
        .map(|g| idp_group(&s.connector_id, g))
        .collect();
    groups.into_iter().collect()
}

/// A local account's email, trimmed and lowercased, or why it isn't one.
fn local_email(email: &str) -> std::result::Result<String, FieldError> {
    let email = email.trim().to_lowercase();
    let bad = |why: &str| Err(FieldError::new("email", why));
    if email.is_empty() {
        return bad("must not be empty");
    }
    if email.chars().count() > EMAIL_MAX_CHARS {
        return bad("use at most 254 characters");
    }
    if email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return bad("must not contain spaces or control characters");
    }
    match email.split_once('@') {
        Some((local, domain))
            if !local.is_empty() && !domain.is_empty() && !domain.contains('@') =>
        {
            Ok(email)
        }
        _ => bad("must be an email address"),
    }
}

/// The refusal for an agent asked to be what only a person can be (D334):
/// `field` names the input that held the agent's ID.
pub(crate) fn agent_cannot(field: &str, what: &str) -> FieldError {
    FieldError::new(field, format!("an agent can't {what}"))
}

fn check_name(errors: &mut Vec<FieldError>, name: &str) {
    if name.chars().count() > NAME_MAX_CHARS {
        errors.push(FieldError::new("name", "use at most 100 characters"));
    } else if name.chars().any(char::is_control) {
        errors.push(FieldError::new(
            "name",
            "must not contain control characters",
        ));
    }
}

/// Records that the identity provider changed what is stored of a person.
/// `before` is `None` for someone it brought. Their groups can make them an
/// admin (`SEKISHO_ADMIN_GROUPS`), so which came and went is told apart from
/// the states, whose lists are cut.
async fn record_identity(
    conn: &mut PgConnection,
    before: Option<&User>,
    after: &User,
    now: OffsetDateTime,
) -> Result<()> {
    let none = Vec::new();
    let was = before.map_or(&none, |user| &user.idp_groups);
    let some = |groups: Vec<String>| listed_within(&groups, GROUPS_CHANGED_MAX_BYTES);
    let event = change_event(
        &AuditContext::system(),
        "user.updated",
        Who::from(after).target(),
        before.map(PersonRecord::from).as_ref(),
        Some(&PersonRecord::from(after)),
        now,
    )
    .with_details(json!({
        "groups_added": some(not_in(&after.idp_groups, was)),
        "groups_removed": some(not_in(was, &after.idp_groups)),
    }));
    record(conn, &event).await?;
    Ok(())
}

/// Makes `change` to the user on `conn` and records what of it is one, each
/// mark and the disabling apart. `via` is how the admin mark came; the
/// auditor's comes only through the API.
///
/// Locks the user's row first, then what disabling ends: their sessions,
/// their unused setup links and their connected accounts.
async fn change_user(
    conn: &mut PgConnection,
    id: &Uuid,
    change: UserChange,
    via: AdminVia,
    now: OffsetDateTime,
    ctx: &AuditContext,
) -> Result<()> {
    sqlx::query("select 1 from users where id = $1 for no key update")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(StoreError::NotFound)?;
    let user = read_user(conn, id).await?;
    let target = Who::from(&user).target();
    let mut state = PersonRecord::from(&user);
    if let Some(admin) = change.admin {
        if admin && user.agent {
            return Err(StoreError::Validation(vec![agent_cannot(
                "admin",
                "be an admin",
            )]));
        }
        if admin != user.admin {
            sqlx::query("update users set admin = $2 where id = $1")
                .bind(id)
                .bind(admin)
                .execute(&mut *conn)
                .await?;
            let before = state.clone();
            state.admin = admin;
            let name = if admin {
                "user.admin_granted"
            } else {
                "user.admin_revoked"
            };
            let event = change_event(ctx, name, target.clone(), Some(&before), Some(&state), now)
                .with_details(json!({ "via": via.as_str() }));
            record(conn, &event).await?;
        }
    }
    if let Some(auditor) = change.auditor {
        if auditor && user.agent {
            return Err(StoreError::Validation(vec![agent_cannot(
                "auditor",
                "be an auditor",
            )]));
        }
        if auditor != user.auditor {
            sqlx::query("update users set auditor = $2 where id = $1")
                .bind(id)
                .bind(auditor)
                .execute(&mut *conn)
                .await?;
            let before = state.clone();
            state.auditor = auditor;
            let name = if auditor {
                "user.auditor_granted"
            } else {
                "user.auditor_revoked"
            };
            let event = change_event(ctx, name, target.clone(), Some(&before), Some(&state), now);
            record(conn, &event).await?;
        }
    }
    if let Some(disabled) = change.disabled {
        if disabled != user.disabled_at.is_some() {
            sqlx::query("update users set disabled_at = $2 where id = $1")
                .bind(id)
                .bind(disabled.then_some(now))
                .execute(&mut *conn)
                .await?;
            let event = if user.agent {
                let agent = crate::agents::agent_by_id(conn, id).await?;
                let after = AgentRecord::from(&agent);
                let before = AgentRecord {
                    disabled: !disabled,
                    ..after.clone()
                };
                let name = disabling(disabled, "agent.disabled", "agent.enabled");
                change_event(ctx, name, target, Some(&before), Some(&after), now)
            } else {
                let before = state.clone();
                state.disabled = disabled;
                let name = disabling(disabled, "user.disabled", "user.enabled");
                change_event(ctx, name, target, Some(&before), Some(&state), now)
            };
            record(conn, &event).await?;
        }
        if disabled {
            end_user_sessions(conn, id, "disabled", now, ctx).await?;
            setup_links::delete_unused_in(conn, id).await?;
            crate::mcp::forget_users(conn, &[*id], "disabled", ctx, now).await?;
        }
    }
    notify(conn, ChangeKind::Users).await
}

/// Disabling, or enabling, alone.
fn set_disabled(disabled: bool) -> UserChange {
    UserChange {
        disabled: Some(disabled),
        ..UserChange::default()
    }
}

/// `yes` for disabling, `no` for enabling.
pub(crate) fn disabling(disabled: bool, yes: &'static str, no: &'static str) -> &'static str {
    if disabled { yes } else { no }
}

/// Makes a local account on `conn` and records it: see
/// [`Store::create_local_user`].
async fn create_local(
    conn: &mut PgConnection,
    email: &str,
    name: &str,
    ctx: &AuditContext,
) -> Result<User> {
    let id: Uuid = sqlx::query_scalar(
        "insert into users (email, name, local, local_dex_user_id) \
         values ($1, $2, true, gen_random_uuid()::text) returning id",
    )
    .bind(email)
    .bind(name)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| {
        if is_unique_violation(&e) {
            StoreError::Conflict(format!("a local account for {email} already exists"))
        } else {
            e.into()
        }
    })?;
    notify(conn, ChangeKind::Users).await?;
    let user = read_user(conn, &id).await?;
    let event = change_event(
        ctx,
        "local_account.created",
        Who::from(&user).target(),
        None,
        Some(&PersonRecord::from(&user)),
        OffsetDateTime::now_utc(),
    );
    record(conn, &event).await?;
    Ok(user)
}

/// A new local account's email, trimmed and lowercased, or every field that
/// is wrong.
fn check_local(email: &str, name: &str) -> Result<String> {
    let mut errors = Vec::new();
    let email = local_email(email).map_err(|e| errors.push(e)).ok();
    check_name(&mut errors, name);
    check(errors)?;
    Ok(email.expect("checked above"))
}

impl Store {
    /// Finds or creates the user Dex signed in, and records the sign-in.
    ///
    /// A local account is found by its Dex user ID; anyone else by Dex's
    /// subject, or created. Never by email. The identity provider's email (not
    /// a local account's), name and groups (named by the connector) replace
    /// the stored ones, and an earlier refusal at the identity provider is
    /// cleared.
    pub async fn sign_in(&self, s: &SignIn, now: OffsetDateTime) -> Result<SignInOutcome> {
        let local = s.connector_id == LOCAL_CONNECTOR;
        let groups = connector_groups(s);
        let mut tx = self.pool.begin().await?;
        let mut attempts = 0;
        // Whether the caches must know, and whether it is a change to record,
        // with the user as they were (`None` for a new one).
        let (id, changed, was) = loop {
            attempts += 1;
            let found: Option<(Uuid, bool, Vec<String>, bool, String)> = sqlx::query_as(if local {
                "select id, disabled_at is not null, idp_groups, idp_refused_at is not null, \
                 email from users where local_dex_user_id = $1 for update"
            } else {
                "select id, disabled_at is not null, idp_groups, idp_refused_at is not null, \
                 email from users where dex_subject = $1 for update"
            })
            .bind(if local {
                &s.connector_user_id
            } else {
                &s.subject
            })
            .fetch_optional(&mut *tx)
            .await?;
            match found {
                Some((user, true, _, _, email)) => {
                    return Ok(SignInOutcome::Disabled { user, email });
                }
                Some((id, false, idp_groups, refused, email)) => {
                    let updated = idp_groups != groups || (!local && email != s.email);
                    let was = match updated {
                        true => Some(Some(read_user(&mut tx, &id).await?)),
                        false => None,
                    };
                    sqlx::query(
                        "update users set email = case when local then email else $2 end, \
                         name = $3, idp_groups = $4, dex_subject = $5, dex_connector = $6, \
                         last_sign_in_at = $7, idp_refused_at = null where id = $1",
                    )
                    .bind(id)
                    .bind(&s.email)
                    .bind(&s.name)
                    .bind(&groups)
                    .bind(&s.subject)
                    .bind(&s.connector_id)
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                    break (id, idp_groups != groups || refused, was);
                }
                None if local => return Ok(SignInOutcome::UnknownLocalAccount),
                None => {
                    let inserted: Option<Uuid> = sqlx::query_scalar(
                        "insert into users (email, name, idp_groups, dex_subject, dex_connector, \
                         last_sign_in_at) values ($1, $2, $3, $4, $5, $6) \
                         on conflict (dex_subject) do nothing returning id",
                    )
                    .bind(&s.email)
                    .bind(&s.name)
                    .bind(&groups)
                    .bind(&s.subject)
                    .bind(&s.connector_id)
                    .bind(now)
                    .fetch_optional(&mut *tx)
                    .await?;
                    if let Some(id) = inserted {
                        break (id, true, (!groups.is_empty()).then_some(None));
                    }
                    // The same person's first sign-in on another request
                    // committed meanwhile: find it on the next pass.
                    if attempts >= 3 {
                        return Err(StoreError::Conflict(
                            "the user changed while signing in; try again".into(),
                        ));
                    }
                }
            }
        };
        if changed {
            notify(&mut tx, ChangeKind::Users).await?;
        }
        let user = read_user(&mut tx, &id).await?;
        if let Some(was) = was {
            record_identity(&mut tx, was.as_ref(), &user, now).await?;
        }
        tx.commit().await?;
        Ok(SignInOutcome::User(Box::new(user)))
    }

    /// Records what a re-check at Dex answered for `user`: the identity
    /// provider's email (not a local account's), name and groups.
    ///
    /// Unlike [`Store::sign_in`] it never clears a refusal at the identity
    /// provider: one recorded meanwhile came from a later check at Dex than
    /// this answer, or from the connector's deletion. It locks the user's row,
    /// so a caller must not hold one of their sessions' rows: disabling,
    /// offboarding and refusals lock the user's row before their sessions.
    pub async fn confirm_identity(
        &self,
        user: &Uuid,
        s: &SignIn,
        now: OffsetDateTime,
    ) -> Result<Confirmation> {
        let mut tx = self.pool.begin().await?;
        let there = sqlx::query("select 1 from users where id = $1 for update")
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?;
        if there.is_none() {
            return Ok(Confirmation::Disabled);
        }
        let stored = read_user(&mut tx, user).await?;
        if stored.disabled_at.is_some() {
            return Ok(Confirmation::Disabled);
        }
        if stored.idp_refused_at.is_some() {
            return Ok(Confirmation::Refused);
        }
        if stored.dex_subject.as_deref() != Some(s.subject.as_str()) {
            return Ok(Confirmation::OtherSubject);
        }
        let groups = connector_groups(s);
        sqlx::query(
            "update users set email = case when local then email else $2 end, \
             name = $3, idp_groups = $4, last_sign_in_at = $5 where id = $1",
        )
        .bind(user)
        .bind(&s.email)
        .bind(&s.name)
        .bind(&groups)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        if stored.idp_groups != groups {
            notify(&mut tx, ChangeKind::Users).await?;
        }
        if stored.idp_groups != groups || (!stored.local && stored.email != s.email) {
            let now_stored = read_user(&mut tx, user).await?;
            record_identity(&mut tx, Some(&stored), &now_stored, now).await?;
        }
        tx.commit().await?;
        Ok(Confirmation::Confirmed)
    }

    pub async fn user(&self, id: &Uuid) -> Result<User> {
        let mut conn = self.pool.acquire().await?;
        read_user(&mut conn, id).await
    }

    /// Every person, by email. Agents are not people: see
    /// [`Store::list_agents`].
    pub async fn list_users(&self) -> Result<Vec<User>> {
        sqlx::query(concat!(
            select_users!(),
            " where u.kind = 'person' group by u.id order by u.email, u.created_at"
        ))
        .fetch_all(&self.pool)
        .await?
        .iter()
        .map(from_row)
        .collect()
    }

    /// Changes the admin mark, the auditor mark and disabling in one
    /// transaction. Validation on `admin` or `auditor` for an agent, and then
    /// nothing is changed.
    pub async fn update_user(
        &self,
        id: &Uuid,
        change: UserChange,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        change_user(&mut tx, id, change, AdminVia::Api, now, ctx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Marks or unmarks the user as an admin. Validation on `admin` for an
    /// agent, which is never one (D334).
    pub async fn set_admin(
        &self,
        id: &Uuid,
        admin: bool,
        via: AdminVia,
        ctx: &AuditContext,
    ) -> Result<()> {
        let now = OffsetDateTime::now_utc();
        let mut tx = self.pool.begin().await?;
        let change = UserChange {
            admin: Some(admin),
            ..UserChange::default()
        };
        change_user(&mut tx, id, change, via, now, ctx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Disables the user, ending their sessions (`disabled`), or enables them
    /// again. Enabling brings no session back.
    pub async fn set_disabled(
        &self,
        id: &Uuid,
        disabled: bool,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        self.update_user(id, set_disabled(disabled), now, ctx).await
    }

    /// Makes a local account: its email trimmed and lowercased, and a new Dex
    /// user ID for its password entry. One local account per email.
    pub async fn create_local_user(
        &self,
        email: &str,
        name: &str,
        ctx: &AuditContext,
    ) -> Result<User> {
        let email = check_local(email, name)?;
        let mut tx = self.pool.begin().await?;
        let user = create_local(&mut tx, &email, name, ctx).await?;
        tx.commit().await?;
        Ok(user)
    }

    /// Makes a local account ([`Store::create_local_user`]) and the link its
    /// password is set with ([`Store::create_setup_link`]), together: the
    /// account, the link's token, shown once, and when the link expires.
    pub async fn create_invited_account(
        &self,
        email: &str,
        name: &str,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<(User, String, OffsetDateTime)> {
        let email = check_local(email, name)?;
        let mut tx = self.pool.begin().await?;
        let user = create_local(&mut tx, &email, name, ctx).await?;
        let (token, expires_at) = setup_links::make(&mut tx, user.id, false, now).await?;
        tx.commit().await?;
        Ok((user, token, expires_at))
    }

    /// What a reset of a local account's password changes here, together:
    /// the person's sessions end (`password_reset`), the refresh token Dex
    /// gave for them is forgotten, and there is a new setup link, replacing
    /// their unused ones. Returns its token, shown once, and when it expires.
    /// The password itself is Dex's.
    pub async fn reset_local_account(
        &self,
        user: &Uuid,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<(String, OffsetDateTime)> {
        let mut tx = self.pool.begin().await?;
        // Users, sessions, Dex tokens, links: the order everywhere.
        sqlx::query("select 1 from users where id = $1 for no key update")
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        end_user_sessions(&mut tx, user, "password_reset", now, ctx).await?;
        crate::dex_tokens::delete_in(&mut tx, user).await?;
        let (token, expires_at) = setup_links::make(&mut tx, *user, false, now).await?;
        let who = Who::from(&read_user(&mut tx, user).await?);
        let event = ctx
            .event("local_account.password_reset", Outcome::Success, now)
            .with_target(who.target())
            .with_details(json!({ "link_expires_at": at(expires_at) }));
        record(&mut tx, &event).await?;
        tx.commit().await?;
        Ok((token, expires_at))
    }

    /// Records that a local account's password is gone from Dex, and
    /// disables the person ([`Store::set_disabled`]), who stays for what
    /// names them.
    pub async fn delete_local_account(
        &self,
        user: &Uuid,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("select 1 from users where id = $1 for no key update")
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        let account = read_user(&mut tx, user).await?;
        let event = change_event(
            ctx,
            "local_account.deleted",
            Who::from(&account).target(),
            Some(&PersonRecord::from(&account)),
            None,
            now,
        );
        record(&mut tx, &event).await?;
        change_user(&mut tx, user, set_disabled(true), AdminVia::Api, now, ctx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// The local account with this email, in any case.
    pub async fn local_user_by_email(&self, email: &str) -> Result<Option<User>> {
        sqlx::query(concat!(
            select_users!(),
            " where u.local and lower(u.email) = lower(trim($1)) group by u.id"
        ))
        .bind(email)
        .fetch_optional(&self.pool)
        .await?
        .as_ref()
        .map(from_row)
        .transpose()
    }
}
