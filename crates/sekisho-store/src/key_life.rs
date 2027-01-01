//! How long a person's key may last (D405, D406). An agent's keys have a
//! limit of their own (`AGENT_KEY_MAX_LIFE`).

use sekisho_core::audit::AuditContext;
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

use crate::audit::change::{KeyLifeRecord, change_event};
use crate::audit::record;
use crate::error::{FieldError, bad_column};
use crate::install::{lock_settings, setting_in, setting_target, write_setting};
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store, StoreError};

const KEY_MAX_LIFE_DAYS: &str = "key_max_life_days";
/// The stored value for no limit. A setting never made has no row, and means
/// [`DEFAULT_DAYS`].
const NO_LIMIT: &str = "none";
const DEFAULT_DAYS: i64 = 365;
const MOST_DAYS: i64 = 365;

/// How far past the limit an end may be and become the limit: the caller
/// worked it out on a clock that may be ahead.
const CLOCK_AHEAD: Duration = Duration::minutes(5);

/// Advisory lock that a change of the limit takes alone and each new key
/// shares, so that no key is made under the old limit once the keys there
/// are have been shortened to the new one.
const KEY_LIFE_LOCK: i64 = 0x5e4b_a0d3;

/// Reads the setting on the caller's connection. A value that can't be read,
/// or is out of bounds, is an error, so that no key is made with it.
async fn limit_in(conn: &mut PgConnection) -> Result<Option<i64>> {
    let Some(value) = setting_in(conn, KEY_MAX_LIFE_DAYS).await? else {
        return Ok(Some(DEFAULT_DAYS));
    };
    if value == NO_LIMIT.as_bytes() {
        return Ok(None);
    }
    std::str::from_utf8(&value)
        .ok()
        .and_then(|text| text.parse().ok())
        .filter(|days| (1..=MOST_DAYS).contains(days))
        .map(Some)
        .ok_or_else(|| {
            bad_column(
                KEY_MAX_LIFE_DAYS,
                "neither `none` nor a whole number of days in bounds",
            )
        })
}

/// The end a person's new key gets when `asked` for, or why it can't have it.
/// The limit then holds until the transaction ends.
pub(crate) async fn end_of_new_key(
    conn: &mut PgConnection,
    asked: Option<OffsetDateTime>,
) -> Result<std::result::Result<Option<OffsetDateTime>, FieldError>> {
    sqlx::query("select pg_advisory_xact_lock_shared($1)")
        .bind(KEY_LIFE_LOCK)
        .execute(&mut *conn)
        .await?;
    let Some(days) = limit_in(conn).await? else {
        return Ok(Ok(asked));
    };
    let latest = OffsetDateTime::now_utc() + Duration::days(days);
    let s = if days == 1 { "" } else { "s" };
    let most = format!("a person's key lasts at most {days} day{s} here");
    Ok(match asked {
        None => Err(FieldError::new("expires_at", format!("is needed: {most}"))),
        Some(end) if end > latest + CLOCK_AHEAD => Err(FieldError::new("expires_at", most)),
        Some(end) => Ok(Some(end.min(latest))),
    })
}

impl Store {
    /// The most days a person's new key may last; `None` for no limit.
    pub async fn max_key_life_days(&self) -> Result<Option<i64>> {
        let mut conn = self.pool.acquire().await?;
        limit_in(&mut conn).await
    }

    /// Sets it, or lifts it for `None`. People's keys that end later than the
    /// limit allows from `now`, or never, end then instead; how many is
    /// returned. No key gets an end back when the limit is raised or lifted.
    ///
    /// The same again still shortens the keys past it: during an upgrade a
    /// replica of the version before may have made one.
    pub async fn set_max_key_life_days(
        &self,
        days: Option<i64>,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<u64> {
        if days.is_some_and(|days| !(1..=MOST_DAYS).contains(&days)) {
            return Err(StoreError::Validation(vec![FieldError::new(
                "max_life_days",
                format!("must be from 1 to {MOST_DAYS}, or null for no limit"),
            )]));
        }
        let mut tx = self.pool.begin().await?;
        lock_settings(&mut tx).await?;
        sqlx::query("select pg_advisory_xact_lock($1)")
            .bind(KEY_LIFE_LOCK)
            .execute(&mut *tx)
            .await?;
        let before = limit_in(&mut tx).await?;
        let shortened = match days {
            Some(days) => shorten(&mut tx, now + Duration::days(days)).await?,
            None => 0,
        };
        if before == days && shortened == 0 {
            return Ok(0);
        }
        let value = days.map_or_else(|| NO_LIMIT.to_owned(), |days| days.to_string());
        write_setting(&mut tx, KEY_MAX_LIFE_DAYS, Some(value.as_bytes()), now).await?;
        let state = |max_life_days| KeyLifeRecord { max_life_days };
        let event = change_event(
            ctx,
            "setting.changed",
            setting_target(KEY_MAX_LIFE_DAYS),
            Some(&state(before)),
            Some(&state(days)),
            now,
        )
        .with_details(json!({ "keys_shortened": shortened }));
        record(&mut tx, &event).await?;
        if shortened > 0 {
            notify(&mut tx, ChangeKind::Keys).await?;
        }
        tx.commit().await?;
        Ok(shortened)
    }
}

/// Ends people's keys at `latest` that would end after it, or never. Locked in
/// the order of their ids, as deleting an environment does, so that neither
/// waits for a key the other holds.
async fn shorten(conn: &mut PgConnection, latest: OffsetDateTime) -> Result<u64> {
    Ok(sqlx::query(
        "update env_keys k set expires_at = $1 from ( \
           select k.id from env_keys k join users u on u.id = k.owner_id \
           where u.kind <> 'agent' and k.revoked_at is null \
           and (k.expires_at is null or k.expires_at > $1) \
           order by k.id for no key update of k \
         ) due where k.id = due.id",
    )
    .bind(latest)
    .execute(conn)
    .await?
    .rows_affected())
}
