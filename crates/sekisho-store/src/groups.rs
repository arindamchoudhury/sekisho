//! Sekisho's own groups, which can hold any user.

use sekisho_core::audit::{AuditContext, AuditEvent, Outcome, Target};
use sekisho_core::names::GroupName;
use serde_json::json;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::audit::change::{GroupRecord, Who, change_event, record_change, who};
use crate::audit::{record, record_many};
use crate::error::{FieldError, bad_column, is_foreign_key_violation, is_unique_violation};
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store, StoreError};

async fn group_id(conn: &mut PgConnection, name: &GroupName) -> Result<Uuid> {
    sqlx::query_scalar("select id from groups where name = $1 for key share")
        .bind(name.as_str())
        .fetch_optional(conn)
        .await?
        .ok_or(StoreError::NotFound)
}

/// `group` in a record of the group itself.
fn target(id: Uuid, group: &GroupName) -> Target {
    Target {
        kind: "group",
        id: Some(id.to_string()),
        name: Some(group.to_string()),
    }
}

/// The record of someone who `joined` or `left` the group: about them, with
/// neither the group's other members nor how many there are.
fn moved(
    ctx: &AuditContext,
    member: &Who,
    group: &GroupName,
    change: &'static str,
    now: OffsetDateTime,
) -> AuditEvent {
    ctx.event("group.members_changed", Outcome::Success, now)
        .with_target(member.target())
        .with_details(json!({ "group": group.as_str(), "change": change }))
}

async fn record_moved(
    conn: &mut PgConnection,
    ctx: &AuditContext,
    user: &Uuid,
    group: &GroupName,
    change: &'static str,
) -> Result<()> {
    if let Some(member) = who(conn, &[*user]).await?.get(user) {
        let now = OffsetDateTime::now_utc();
        record(conn, &moved(ctx, member, group, change, now)).await?;
    }
    Ok(())
}

impl Store {
    pub async fn create_group(&self, name: &GroupName, ctx: &AuditContext) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let id: Uuid = sqlx::query_scalar("insert into groups (name) values ($1) returning id")
            .bind(name.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| {
                if is_unique_violation(&e) {
                    StoreError::Conflict(format!("a group named {name} already exists"))
                } else {
                    e.into()
                }
            })?;
        let made = GroupRecord {
            name: name.to_string(),
            members: 0,
        };
        let now = OffsetDateTime::now_utc();
        record_change(
            &mut tx,
            ctx,
            "group.created",
            target(id, name),
            None,
            Some(&made),
            now,
        )
        .await?;
        notify(&mut tx, ChangeKind::Users).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the group and its memberships.
    pub async fn delete_group(&self, name: &GroupName, ctx: &AuditContext) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        // Nobody joins or leaves from here on.
        let id: Uuid = sqlx::query_scalar("select id from groups where name = $1 for update")
            .bind(name.as_str())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        let members: Vec<Uuid> = sqlx::query_scalar(
            "select user_id from group_members where group_id = $1 order by user_id",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        sqlx::query("delete from groups where id = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        let was = GroupRecord {
            name: name.to_string(),
            members: members.len(),
        };
        let now = OffsetDateTime::now_utc();
        let mut events = vec![change_event(
            ctx,
            "group.deleted",
            target(id, name),
            Some(&was),
            None,
            now,
        )];
        let known = who(&mut tx, &members).await?;
        let left = members.iter().filter_map(|id| known.get(id));
        events.extend(left.map(|member| moved(ctx, member, name, "left", now)));
        record_many(&mut tx, &events).await?;
        notify(&mut tx, ChangeKind::Users).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Every group with its members, by name.
    pub async fn list_groups(&self) -> Result<Vec<(GroupName, Vec<Uuid>)>> {
        let rows: Vec<(String, Vec<Uuid>)> = sqlx::query_as(
            "select g.name, coalesce(array_agg(gm.user_id order by gm.user_id) \
             filter (where gm.user_id is not null), '{}') \
             from groups g left join group_members gm on gm.group_id = g.id \
             group by g.id order by g.name",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(name, members)| {
                let name = GroupName::parse(&name).map_err(|_| bad_column("group name", &name))?;
                Ok((name, members))
            })
            .collect()
    }

    /// Adds the user to the group; already being a member is fine.
    pub async fn add_member(
        &self,
        group: &GroupName,
        user: &Uuid,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let group_id = group_id(&mut tx, group).await?;
        let added = sqlx::query(
            "insert into group_members (group_id, user_id) values ($1, $2) \
             on conflict do nothing",
        )
        .bind(group_id)
        .bind(user)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            if is_foreign_key_violation(&e) {
                StoreError::Validation(vec![FieldError::new("user", format!("no user {user}"))])
            } else {
                e.into()
            }
        })?
        .rows_affected();
        if added > 0 {
            record_moved(&mut tx, ctx, user, group, "joined").await?;
            notify(&mut tx, ChangeKind::Users).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Takes the user out of the group; not being a member is fine.
    pub async fn remove_member(
        &self,
        group: &GroupName,
        user: &Uuid,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let group_id = group_id(&mut tx, group).await?;
        let removed = sqlx::query("delete from group_members where group_id = $1 and user_id = $2")
            .bind(group_id)
            .bind(user)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if removed > 0 {
            record_moved(&mut tx, ctx, user, group, "left").await?;
            notify(&mut tx, ChangeKind::Users).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}
