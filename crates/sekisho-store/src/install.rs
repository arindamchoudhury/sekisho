//! Values made once per install.

use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::keys::{hash_secret, random_secret};
use sekisho_core::secret_box::SecretBox;
use sekisho_core::subject_token::SubjectKey;
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::audit::change::{PackageRegistryRecord, SignInSettingsRecord, record_change};
use crate::error::{FieldError, bad_column};
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store, StoreError};

const SETUP_COMPLETED: &str = "setup_completed";
const DEX_CLIENT_SECRET: &str = "dex_client_secret";

/// `pg_advisory_xact_lock` key that changes to install-wide settings take, one
/// at a time: the package registries, the MCP settings, how long sessions
/// last and the container registries' credentials. One never set has no row to
/// lock.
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
