//! Keys that sign session tokens, with their private parts sealed.
//!
//! Each key records its algorithm (D327): a new key is ES384, a key made
//! before the switch is Ed25519 and is replaced by the first rotation after
//! the upgrade (an unretired key whose algorithm isn't
//! [`SIGNING_ALGORITHM`] is rotated out as if forced). Its private part, the
//! Ed25519 seed or the P-384 scalar, is sealed in `seed_ciphertext`.
//!
//! A new key is published [`KEY_LEAD`] before it signs, so every replica
//! knows it first; a retired key stays published for [`KEY_TAIL`], until the
//! last token it signed has expired.

use sekisho_core::audit::{AuditContext, Target};
use sekisho_core::secret_box::SecretBox;
use sekisho_core::session_token::{
    PublicKey, SIGNING_ALGORITHM, SigningAlgorithm, SigningKey, Zeroizing,
};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

use crate::audit::change::{SigningKeyRecord, at, record_change};
use crate::error::bad_column;
use crate::notify::{ChangeKind, notify};
use crate::{Result, Store};

/// How long a key signs before the next one is made.
pub const KEY_ROTATION: Duration = Duration::days(30);
/// How long a new key is published before it signs.
pub const KEY_LEAD: Duration = Duration::seconds(60);
/// How long a retired key stays published: an access token's hour and a
/// margin.
pub const KEY_TAIL: Duration = Duration::minutes(65);
/// `pg_advisory_xact_lock` key that serialises rotations across replicas.
const ROTATION_LOCK: i64 = 0x5e4b_1501;

fn algorithm(name: &str) -> Result<SigningAlgorithm> {
    SigningAlgorithm::parse(name).ok_or_else(|| bad_column("signing key alg", "not EdDSA or ES384"))
}

/// The keys published at `now`, oldest first.
pub(crate) async fn published(
    conn: &mut PgConnection,
    now: OffsetDateTime,
) -> Result<Vec<PublicKey>> {
    let rows: Vec<(String, String, Vec<u8>)> = sqlx::query_as(
        "select kid, alg, public_x from signing_keys \
         where retired_at is null or retired_at > $1 order by not_before, kid",
    )
    .bind(now - KEY_TAIL)
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(kid, alg, public_x)| {
            PublicKey::from_bytes(kid, algorithm(&alg)?, public_x)
                .map_err(|_| bad_column("signing key", "wrong length or not valid for its alg"))
        })
        .collect()
}

async fn insert(
    conn: &mut PgConnection,
    secret_box: &SecretBox,
    not_before: OffsetDateTime,
) -> Result<SigningKeyRecord> {
    let key = SigningKey::generate();
    // Read back so the record carries the database's precision.
    let not_before: OffsetDateTime = sqlx::query_scalar(
        "insert into signing_keys (kid, alg, seed_ciphertext, public_x, not_before) \
         values ($1, $2, $3, $4, $5) returning not_before",
    )
    .bind(key.kid())
    .bind(key.alg().as_str())
    .bind(secret_box.seal(&key.private_bytes()))
    .bind(key.public().key)
    .bind(not_before)
    .fetch_one(conn)
    .await?;
    Ok(described(key.kid(), key.alg().as_str(), not_before))
}

/// A signing key in a record: its ID, algorithm and first moment.
fn described(kid: &str, alg: &str, not_before: OffsetDateTime) -> SigningKeyRecord {
    SigningKeyRecord {
        kid: kid.to_owned(),
        alg: alg.to_owned(),
        signs_from: at(not_before),
    }
}

impl Store {
    /// Makes a signing key when there is none, or when `force` is set, the
    /// newest has signed for [`KEY_ROTATION`] or its algorithm isn't
    /// [`SIGNING_ALGORITHM`] (a key from before the switch to ES384); then the
    /// new key signs from `now` + [`KEY_LEAD`], when the older keys retire.
    /// Deletes keys retired more than [`KEY_TAIL`] ago. `true` if it made a
    /// key. Replicas rotating at once make one key.
    pub async fn rotate_signing_key(
        &self,
        secret_box: &SecretBox,
        now: OffsetDateTime,
        force: bool,
        ctx: &AuditContext,
    ) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("select pg_advisory_xact_lock($1)")
            .bind(ROTATION_LOCK)
            .execute(&mut *tx)
            .await?;
        let deleted = sqlx::query("delete from signing_keys where retired_at <= $1")
            .bind(now - KEY_TAIL)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        let newest: Option<(String, OffsetDateTime, String)> = sqlx::query_as(
            "select kid, not_before, alg from signing_keys where retired_at is null \
             order by not_before desc limit 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let made = match &newest {
            None => Some(insert(&mut tx, secret_box, now).await?),
            Some((_, newest, alg))
                if force || now - *newest >= KEY_ROTATION || alg != SIGNING_ALGORITHM.as_str() =>
            {
                let switch = now + KEY_LEAD;
                sqlx::query("update signing_keys set retired_at = $1 where retired_at is null")
                    .bind(switch)
                    .execute(&mut *tx)
                    .await?;
                Some(insert(&mut tx, secret_box, switch).await?)
            }
            Some(_) => None,
        };
        if let Some(after) = &made {
            let before = newest.map(|(kid, since, alg)| described(&kid, &alg, since));
            let target = Target {
                kind: "signing_key",
                id: Some(after.kid.clone()),
                name: Some(after.kid.clone()),
            };
            let event = "signing_key.rotated";
            record_change(
                &mut tx,
                ctx,
                event,
                target,
                before.as_ref(),
                made.as_ref(),
                now,
            )
            .await?;
        }
        if made.is_some() || deleted > 0 {
            notify(&mut tx, ChangeKind::SigningKeys).await?;
        }
        tx.commit().await?;
        Ok(made.is_some())
    }

    /// The key that signs at `now`: the newest whose time has come.
    pub async fn active_signing_key(
        &self,
        secret_box: &SecretBox,
        now: OffsetDateTime,
    ) -> Result<Option<SigningKey>> {
        let row: Option<(String, String, Vec<u8>)> = sqlx::query_as(
            "select kid, alg, seed_ciphertext from signing_keys \
             where not_before <= $1 order by not_before desc limit 1",
        )
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|(kid, alg, sealed)| {
            let plain = Zeroizing::new(secret_box.open(&sealed)?);
            SigningKey::from_private(kid, algorithm(&alg)?, &plain)
                .map_err(|_| bad_column("signing key", "wrong length or not valid for its alg"))
        })
        .transpose()
    }

    /// The keys to publish at `now`: every key not retired for longer than
    /// [`KEY_TAIL`], including one that doesn't sign yet.
    pub async fn published_keys(&self, now: OffsetDateTime) -> Result<Vec<PublicKey>> {
        let mut conn = self.pool.acquire().await?;
        published(&mut conn, now).await
    }
}
