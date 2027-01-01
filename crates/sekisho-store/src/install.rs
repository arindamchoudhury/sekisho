//! Values made once per install.

use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::keys::{hash_secret, random_secret};
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::audit::change::{
    LegalHoldRecord, LogLevelRecord, PackageRegistryRecord, RetentionRecord, SignInSettingsRecord,
    at, record_change,
};
use crate::error::{FieldError, bad_column, check};
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store, StoreError};

const SETUP_COMPLETED: &str = "setup_completed";
const DEX_CLIENT_SECRET: &str = "dex_client_secret";

/// `pg_advisory_xact_lock` key that changes to install-wide settings take, one
/// at a time: the package registries, the MCP settings, how long sessions
/// last, how long people's keys last, the log level, how long records are
/// kept, the legal hold and the container registries' credentials. One never
/// set has no row to lock. Each deletion of old records takes it too, so that
/// no hold is turned on while it runs.
const SETTINGS_LOCK: i64 = 0x5e4b_a0d2;

/// Holds every other change to install-wide settings until the transaction
/// ends, so that a record's `before` is what the change replaces.
pub(crate) async fn lock_settings(conn: &mut PgConnection) -> Result<()> {
    sqlx::query("select pg_advisory_xact_lock($1)")
        .bind(SETTINGS_LOCK)
        .execute(conn)
        .await?;
    Ok(())
}

impl Store {
    /// Whether the first admin has been made on `/setup`.
    pub async fn setup_completed(&self) -> Result<bool> {
        Ok(
            sqlx::query_scalar("select exists (select 1 from install_settings where name = $1)")
                .bind(SETUP_COMPLETED)
                .fetch_one(&self.pool)
                .await?,
        )
    }

    /// Records that the first admin has been made. Refused (`Conflict`) when
    /// it already was, so `/setup` works once.
    pub async fn complete_setup(&self, now: OffsetDateTime) -> Result<()> {
        let inserted = sqlx::query(
            "insert into install_settings (name, value, updated_at) values ($1, '', $2) \
             on conflict (name) do nothing",
        )
        .bind(SETUP_COMPLETED)
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if inserted == 0 {
            return Err(StoreError::Conflict("setup is already complete".into()));
        }
        Ok(())
    }

    /// Sekisho's client secret at Dex, the same for every replica.
    pub async fn dex_client_secret(&self, secret_box: &SecretBox) -> Result<String> {
        self.install_secret(secret_box, DEX_CLIENT_SECRET).await
    }

    /// A random secret made on first use and kept sealed.
    async fn install_secret(&self, secret_box: &SecretBox, name: &str) -> Result<String> {
        let candidate = random_secret();
        sqlx::query(
            "insert into install_settings (name, value) values ($1, $2) \
             on conflict (name) do nothing",
        )
        .bind(name)
        .bind(secret_box.seal(candidate.as_bytes()))
        .execute(&self.pool)
        .await?;
        let sealed: Vec<u8> =
            sqlx::query_scalar("select value from install_settings where name = $1")
                .bind(name)
                .fetch_one(&self.pool)
                .await?;
        String::from_utf8(secret_box.open(&sealed)?).map_err(|_| bad_column(name, "not UTF-8"))
    }
}

/// The two secrets Sekisho shares between its replicas for the gateway: one
/// signs subject tokens, the other is the gateway's client secret at the
/// token exchange. No `Debug`.
#[derive(Clone)]
pub struct GatewaySecrets {
    pub subject_key: SubjectKey,
    pub exchange_secret: String,
}

impl Store {
    /// Made once, the same for every replica.
    pub async fn gateway_secrets(&self, b: &SecretBox) -> Result<GatewaySecrets> {
        let subject = self.install_secret(b, "gateway_subject_key").await?;
        Ok(GatewaySecrets {
            subject_key: SubjectKey::new(hash_secret(&subject)),
            exchange_secret: self.install_secret(b, "gateway_exchange_secret").await?,
        })
    }
}

const SESSION_LIFETIME_HOURS: &str = "session_lifetime_hours";
/// How long a session lasts when no admin has set it: 7 days.
const DEFAULT_SESSION_LIFETIME_HOURS: i64 = 168;
/// 30 days. A session has no idle end, because its absolute end also bounds
/// how long an unused one lasts. A maximum above 30 days needs an idle end
/// again (D353, D366).
const MAX_SESSION_LIFETIME_HOURS: i64 = 720;

/// Reads the setting on the caller's connection. A value that can't be read,
/// or is out of bounds, is an error, so that no session opens with it.
pub(crate) async fn session_lifetime_hours_in(conn: &mut PgConnection) -> Result<i64> {
    let value: Option<Vec<u8>> =
        sqlx::query_scalar("select value from install_settings where name = $1")
            .bind(SESSION_LIFETIME_HOURS)
            .fetch_optional(conn)
            .await?;
    let Some(value) = value else {
        return Ok(DEFAULT_SESSION_LIFETIME_HOURS);
    };
    std::str::from_utf8(&value)
        .ok()
        .and_then(|text| text.parse().ok())
        .filter(|hours| (1..=MAX_SESSION_LIFETIME_HOURS).contains(hours))
        .ok_or_else(|| {
            bad_column(
                SESSION_LIFETIME_HOURS,
                "not a whole number of hours in bounds",
            )
        })
}

impl Store {
    /// How long after its sign-in a session ends, however much it is used.
    pub async fn session_lifetime_hours(&self) -> Result<i64> {
        let mut conn = self.pool.acquire().await?;
        session_lifetime_hours_in(&mut conn).await
    }

    /// Sets it for the sessions opened from now on. The same value again
    /// isn't written or recorded.
    pub async fn set_session_lifetime_hours(
        &self,
        hours: i64,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        if !(1..=MAX_SESSION_LIFETIME_HOURS).contains(&hours) {
            return Err(StoreError::Validation(vec![FieldError::new(
                SESSION_LIFETIME_HOURS,
                format!("must be from 1 to {MAX_SESSION_LIFETIME_HOURS}"),
            )]));
        }
        let mut tx = self.pool.begin().await?;
        lock_settings(&mut tx).await?;
        let before = session_lifetime_hours_in(&mut tx).await?;
        if before == hours {
            return Ok(());
        }
        sqlx::query(
            "insert into install_settings (name, value, updated_at) values ($1, $2, $3) \
             on conflict (name) \
             do update set value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(SESSION_LIFETIME_HOURS)
        .bind(hours.to_string().as_bytes())
        .bind(now)
        .execute(&mut *tx)
        .await?;
        let state = |session_lifetime_hours| SignInSettingsRecord {
            session_lifetime_hours,
        };
        record_change(
            &mut tx,
            ctx,
            "setting.changed",
            Target {
                kind: "setting",
                id: None,
                name: Some(SESSION_LIFETIME_HOURS.to_owned()),
            },
            Some(&state(before)),
            Some(&state(hours)),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// One setting's value, on the caller's connection.
pub(crate) async fn setting_in(conn: &mut PgConnection, name: &str) -> Result<Option<Vec<u8>>> {
    Ok(
        sqlx::query_scalar("select value from install_settings where name = $1")
            .bind(name)
            .fetch_optional(conn)
            .await?,
    )
}

/// Writes one setting's value, or deletes its row for `None`.
pub(crate) async fn write_setting(
    conn: &mut PgConnection,
    name: &str,
    value: Option<&[u8]>,
    now: OffsetDateTime,
) -> Result<()> {
    let query = match value {
        Some(value) => sqlx::query(
            "insert into install_settings (name, value, updated_at) values ($1, $2, $3) \
             on conflict (name) \
             do update set value = excluded.value, updated_at = excluded.updated_at",
        )
        .bind(name)
        .bind(value)
        .bind(now),
        None => sqlx::query("delete from install_settings where name = $1").bind(name),
    };
    query.execute(conn).await?;
    Ok(())
}

/// The setting `name` as a record's target.
pub(crate) fn setting_target(name: &str) -> Target {
    Target {
        kind: "setting",
        id: None,
        name: Some(name.to_owned()),
    }
}

const LOG_LEVEL: &str = "log_level";

/// How much Sekisho logs, from least to most (D354).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Error,
    Warn,
    Info,
    Debug,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
        }
    }

    /// Exactly one of the four words: a mistyped one must not pass for a
    /// filter that hides everything.
    pub fn parse(word: &str) -> Option<Self> {
        [Self::Error, Self::Warn, Self::Info, Self::Debug]
            .into_iter()
            .find(|level| level.as_str() == word)
    }
}

async fn log_level_in(conn: &mut PgConnection) -> Result<Option<LogLevel>> {
    let Some(value) = setting_in(conn, LOG_LEVEL).await? else {
        return Ok(None);
    };
    std::str::from_utf8(&value)
        .ok()
        .and_then(LogLevel::parse)
        .map(Some)
        .ok_or_else(|| bad_column(LOG_LEVEL, "not a level"))
}

impl Store {
    /// The level an admin set, which wins over `SEKISHO_LOG` on every
    /// replica; `None` when none is stored.
    pub async fn log_level(&self) -> Result<Option<LogLevel>> {
        let mut conn = self.pool.acquire().await?;
        log_level_in(&mut conn).await
    }

    /// Sets it, or goes back to `SEKISHO_LOG` for `None`. The same again
    /// isn't written or recorded.
    pub async fn set_log_level(
        &self,
        level: Option<LogLevel>,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        lock_settings(&mut tx).await?;
        let before = log_level_in(&mut tx).await?;
        if before == level {
            return Ok(());
        }
        let value = level.map(|level| level.as_str().as_bytes());
        write_setting(&mut tx, LOG_LEVEL, value, now).await?;
        record_change(
            &mut tx,
            ctx,
            "audit.log_level_changed",
            setting_target(LOG_LEVEL),
            Some(&LogLevelRecord::new(before)),
            Some(&LogLevelRecord::new(level)),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

const AUDIT_RETENTION: &str = "audit_retention";

/// How many days each class of records is kept (D351): `security_days` for
/// `audit_events`, `usage_days` for `model_calls` and `tool_calls`,
/// `spend_days` for `spend_daily`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Retention {
    pub security_days: i64,
    pub usage_days: i64,
    pub spend_days: i64,
}

impl Default for Retention {
    fn default() -> Self {
        Self {
            security_days: 365,
            usage_days: 90,
            spend_days: 400,
        }
    }
}

impl Retention {
    /// The fields out of bounds, each with what is wrong.
    fn errors(&self) -> Vec<FieldError> {
        // The 30 must stay far above `FALLBACK_MAX` (24 h, in
        // `sekisho_hooks::ratelimit`): for that long after a model call, its
        // charge can come again, and only the call's ID, which goes with the
        // usage records, stops it from being charged twice.
        [
            ("security_days", self.security_days, 90, 3650),
            ("usage_days", self.usage_days, 30, 730),
            ("spend_days", self.spend_days, 90, 3650),
        ]
        .into_iter()
        .filter(|(_, days, least, most)| !(least..=most).contains(&days))
        .map(|(field, _, least, most)| {
            FieldError::new(field, format!("must be from {least} to {most}"))
        })
        .collect()
    }
}

/// Reads the setting on the caller's connection. A value that can't be read,
/// or is out of bounds, is an error, so that nothing is deleted by it.
pub(crate) async fn audit_retention_in(conn: &mut PgConnection) -> Result<Retention> {
    let Some(value) = setting_in(conn, AUDIT_RETENTION).await? else {
        return Ok(Retention::default());
    };
    serde_json::from_slice(&value)
        .ok()
        .filter(|days: &Retention| days.errors().is_empty())
        .ok_or_else(|| bad_column(AUDIT_RETENTION, "not three numbers of days in bounds"))
}

impl Store {
    pub async fn audit_retention(&self) -> Result<Retention> {
        let mut conn = self.pool.acquire().await?;
        audit_retention_in(&mut conn).await
    }

    /// Sets it from the next run of [`Store::apply_retention`] on. The same
    /// again isn't written or recorded.
    pub async fn set_audit_retention(
        &self,
        days: &Retention,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        check(days.errors())?;
        let mut tx = self.pool.begin().await?;
        lock_settings(&mut tx).await?;
        let before = audit_retention_in(&mut tx).await?;
        if before == *days {
            return Ok(());
        }
        let value = json(AUDIT_RETENTION, days)?;
        write_setting(&mut tx, AUDIT_RETENTION, Some(&value), now).await?;
        record_change(
            &mut tx,
            ctx,
            "audit.retention_changed",
            setting_target(AUDIT_RETENTION),
            Some(&RetentionRecord::from(&before)),
            Some(&RetentionRecord::from(days)),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// `value` as it is stored.
fn json<T: Serialize>(name: &str, value: &T) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| bad_column(name, "not JSON"))
}

const LEGAL_HOLD: &str = "legal_hold";

/// The longest reason for a hold, in characters.
const HOLD_REASON_MAX: usize = 500;

/// While there is one, no old record is deleted (D351).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LegalHold {
    pub reason: String,
    pub since: OffsetDateTime,
}

/// A [`LegalHold`] as its row holds it.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredHold {
    reason: String,
    /// RFC 3339.
    since: String,
}

/// Reads the hold on the caller's connection. It is on while its row is
/// there; one that can't be read is an error, never "off".
pub(crate) async fn legal_hold_in(conn: &mut PgConnection) -> Result<Option<LegalHold>> {
    let Some(value) = setting_in(conn, LEGAL_HOLD).await? else {
        return Ok(None);
    };
    let bad = || bad_column(LEGAL_HOLD, "not a reason and a time");
    let stored: StoredHold = serde_json::from_slice(&value).map_err(|_| bad())?;
    Ok(Some(LegalHold {
        since: OffsetDateTime::parse(&stored.since, &Rfc3339).map_err(|_| bad())?,
        reason: stored.reason,
    }))
}

/// A reason as it is kept: trimmed, on one line and not too long.
fn check_reason(reason: &str) -> Result<String> {
    let reason = reason.trim();
    let refuse = |why: String| Err(StoreError::Validation(vec![FieldError::new("reason", why)]));
    if reason.is_empty() {
        return refuse("say why the hold is on".to_owned());
    }
    if reason.chars().count() > HOLD_REASON_MAX {
        return refuse(format!("use at most {HOLD_REASON_MAX} characters"));
    }
    if reason.chars().any(char::is_control) {
        return refuse("must not contain control characters".to_owned());
    }
    Ok(reason.to_owned())
}

impl Store {
    pub async fn legal_hold(&self) -> Result<Option<LegalHold>> {
        let mut conn = self.pool.acquire().await?;
        legal_hold_in(&mut conn).await
    }

    /// Turns the hold on for `reason`, or changes the reason of the one that
    /// is on, which keeps its `since`; `None` turns it off. Returns the hold
    /// as it is now. The same again isn't written or recorded.
    ///
    /// It waits for a deletion under way, so once this returns with a hold,
    /// no record goes.
    pub async fn set_legal_hold(
        &self,
        reason: Option<&str>,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<Option<LegalHold>> {
        let reason = reason.map(check_reason).transpose()?;
        let mut tx = self.pool.begin().await?;
        lock_settings(&mut tx).await?;
        let before = legal_hold_in(&mut tx).await?;
        let after = reason.map(|reason| LegalHold {
            reason,
            since: before.as_ref().map_or(now, |hold| hold.since),
        });
        if before == after {
            return Ok(after);
        }
        let value = after
            .as_ref()
            .map(|hold| {
                let stored = StoredHold {
                    reason: hold.reason.clone(),
                    since: at(hold.since),
                };
                json(LEGAL_HOLD, &stored)
            })
            .transpose()?;
        write_setting(&mut tx, LEGAL_HOLD, value.as_deref(), now).await?;
        record_change(
            &mut tx,
            ctx,
            "audit.legal_hold_changed",
            setting_target(LEGAL_HOLD),
            Some(&LegalHoldRecord::from(before.as_ref())),
            Some(&LegalHoldRecord::from(after.as_ref())),
            now,
        )
        .await?;
        tx.commit().await?;
        Ok(after)
    }
}

const NPM_REGISTRY: &str = "npm_registry";
const PYTHON_REGISTRY: &str = "python_registry";

/// Install-wide package registries (D199): each machine's local MCP
/// servers fetch their packages from these. The API checks the URLs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackageRegistries {
    pub npm: Option<String>,
    pub python: Option<String>,
}

async fn package_registries_in(conn: &mut PgConnection) -> Result<PackageRegistries> {
    let rows: Vec<(String, Vec<u8>)> =
        sqlx::query_as("select name, value from install_settings where name = any($1)")
            .bind([NPM_REGISTRY, PYTHON_REGISTRY])
            .fetch_all(conn)
            .await?;
    let mut out = PackageRegistries::default();
    for (name, value) in rows {
        let value = String::from_utf8(value).map_err(|_| bad_column(&name, "not UTF-8"))?;
        match name.as_str() {
            NPM_REGISTRY => out.npm = Some(value),
            _ => out.python = Some(value),
        }
    }
    Ok(out)
}

impl Store {
    pub async fn package_registries(&self) -> Result<PackageRegistries> {
        let mut conn = self.pool.acquire().await?;
        package_registries_in(&mut conn).await
    }

    /// Replaces both registries; `None` removes one, and one that stays as it
    /// was isn't written or recorded. Environments are announced as changed,
    /// since every delivery document carries them.
    pub async fn set_package_registries(
        &self,
        registries: &PackageRegistries,
        now: OffsetDateTime,
        ctx: &AuditContext,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        lock_settings(&mut tx).await?;
        let current = package_registries_in(&mut tx).await?;
        let mut changed = false;
        for (name, kind, was, is) in [
            (NPM_REGISTRY, "npm", &current.npm, &registries.npm),
            (
                PYTHON_REGISTRY,
                "python",
                &current.python,
                &registries.python,
            ),
        ] {
            if was == is {
                continue;
            }
            changed = true;
            match is {
                Some(value) => {
                    sqlx::query(
                        "insert into install_settings (name, value, updated_at) \
                         values ($1, $2, $3) on conflict (name) \
                         do update set value = excluded.value, updated_at = excluded.updated_at",
                    )
                    .bind(name)
                    .bind(value.as_bytes())
                    .bind(now)
                    .execute(&mut *tx)
                    .await?;
                }
                None => {
                    sqlx::query("delete from install_settings where name = $1")
                        .bind(name)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            let state = |url: &Option<String>| url.as_deref().map(PackageRegistryRecord::new);
            record_change(
                &mut tx,
                ctx,
                match (was, is) {
                    (None, _) => "package_registry.created",
                    (_, None) => "package_registry.deleted",
                    _ => "package_registry.updated",
                },
                Target {
                    kind: "package_registry",
                    id: None,
                    name: Some(kind.to_owned()),
                },
                state(was).as_ref(),
                state(is).as_ref(),
                now,
            )
            .await?;
        }
        if !changed {
            return Ok(());
        }
        notify(&mut tx, ChangeKind::Environments).await?;
        tx.commit().await?;
        Ok(())
    }
}
