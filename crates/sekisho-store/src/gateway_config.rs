//! Published agentgateway configs, one version per distinct content.
//!
//! A config holds decrypted provider keys, so it is stored sealed with the
//! install's `SecretBox`, and only the newest version is kept: an older one could
//! hold a key that was replaced since (D402).
//!
//! Every replica reads the store, builds the config and saves it. A save is
//! refused if another replica saved a different config after this one began to
//! read, so a config never replaces one built from newer state (D400).

use std::time::Duration;

use sekisho_core::secret_box::{SecretBox, SecretError};
use sqlx::PgConnection;

use crate::{Result, Store, StoreError, patience};

/// The advisory lock that serialises config writers across replicas: the
/// ASCII bytes of "sekisho".
const GATEWAY_CONFIG_LOCK: i64 = 0x0073_656b_6973_686f;

/// The newest config as it was before a replica read the store: taken with
/// [`Store::gateway_config_mark`], and moved by every save since, also one
/// that found its config was the newest already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigMark(Option<(i64, i64)>);

/// What [`Store::save_gateway_config`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saved {
    /// The config is the newest version, this one: new, or there already.
    Newest(i64),
    /// Nothing was saved: another replica saved since the mark was taken, so
    /// this config may be from older state than the newest version. Read the
    /// store and build again.
    Stale,
}

fn open(secret_box: &SecretBox, sealed: &[u8]) -> Result<String> {
    let yaml = secret_box.open(sealed)?;
    String::from_utf8(yaml).map_err(|_| StoreError::Secret(SecretError::Decrypt))
}

/// Deletes every version but `newest`, which agents fetch whatever version they
/// have. Higher ones too: a table copied without its sequence counts from 1 again.
async fn keep_only(conn: &mut PgConnection, newest: i64) -> Result<()> {
    sqlx::query("delete from gateway_config where version <> $1")
        .bind(newest)
        .execute(conn)
        .await?;
    Ok(())
}

impl Store {
    /// Where the newest config stands. Take it before reading the store for a
    /// config, and give it to [`Store::save_gateway_config`].
    pub async fn gateway_config_mark(&self) -> Result<ConfigMark> {
        let newest = sqlx::query_as(
            "select version, confirmed from gateway_config order by version desc limit 1",
        )
        .fetch_optional(&self.pool)
        .await?;
        Ok(ConfigMark(newest))
    }

    /// Saves `yaml`, built from a read of the store that began after `mark` was
    /// taken, as a new version unless it equals the newest one. Refused if it
    /// differs and another save came since `mark`: that one may have read the
    /// store later. Unless it is refused, every other version is deleted.
    ///
    /// A save is only ever refused because another succeeded, so however often
    /// the store changes, some replica's config is saved.
    ///
    /// PostgreSQL gives the save up soon after `limit`, letting go of the
    /// lock that every replica's save needs.
    pub async fn save_gateway_config(
        &self,
        secret_box: &SecretBox,
        yaml: &str,
        mark: ConfigMark,
        limit: Duration,
    ) -> Result<Saved> {
        let mut tx = self.pool.begin().await?;
        patience::limit_transaction(&mut tx, limit).await?;
        sqlx::query("select pg_advisory_xact_lock($1)")
            .bind(GATEWAY_CONFIG_LOCK)
            .execute(&mut *tx)
            .await?;
        let newest: Option<(i64, i64, Vec<u8>)> = sqlx::query_as(
            "select version, confirmed, yaml_ciphertext from gateway_config \
             order by version desc limit 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        // Compared after decrypting, so no plaintext digest is stored. A
        // newest version sealed under another key counts as different.
        if let Some((version, _, sealed)) = &newest
            && open(secret_box, sealed).ok().as_deref() == Some(yaml)
        {
            // Counted even if the mark moved: this read may be the latest.
            sqlx::query("update gateway_config set confirmed = confirmed + 1 where version = $1")
                .bind(version)
                .execute(&mut *tx)
                .await?;
            // An earlier release kept more versions.
            keep_only(&mut tx, *version).await?;
            tx.commit().await?;
            return Ok(Saved::Newest(*version));
        }
        if mark.0 != newest.map(|(version, confirmed, _)| (version, confirmed)) {
            return Ok(Saved::Stale);
        }
        let version: i64 = sqlx::query_scalar(
            "insert into gateway_config (yaml_ciphertext) values ($1) returning version",
        )
        .bind(secret_box.seal(yaml.as_bytes()))
        .fetch_one(&mut *tx)
        .await?;
        keep_only(&mut tx, version).await?;
        tx.commit().await?;
        Ok(Saved::Newest(version))
    }

    /// The newest config, unless `after` (the version the caller has) is
    /// it. Usually the newest is newer; an older one means the database was
    /// re-created and versions started again, and the caller must take it.
    pub async fn gateway_config_after(
        &self,
        secret_box: &SecretBox,
        after: i64,
    ) -> Result<Option<(i64, String)>> {
        let newest: Option<(i64, Vec<u8>)> = sqlx::query_as(
            "select version, yaml_ciphertext from gateway_config where version <> $1 \
             and version = (select max(version) from gateway_config)",
        )
        .bind(after)
        .fetch_optional(&self.pool)
        .await?;
        newest
            .map(|(version, sealed)| Ok((version, open(secret_box, &sealed)?)))
            .transpose()
    }
}
