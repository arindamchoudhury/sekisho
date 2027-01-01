//! The day each key was last used (D407).

use sekisho_core::keys::EnvKeyId;
use time::Date;

use crate::error::bad_column;
use crate::{Result, Store};

impl Store {
    /// Keeps, for each key, the day it was used if that is later than the
    /// day kept: at most one write per key and day, whatever the number of
    /// requests or replicas. Tells no replica, since nothing depends on it.
    ///
    /// Never waits for another change: the uses of keys whose row is locked
    /// are returned, to be saved the next time.
    pub async fn record_key_uses(
        &self,
        uses: &[(EnvKeyId, Date)],
    ) -> Result<Vec<(EnvKeyId, Date)>> {
        if uses.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<&str> = uses.iter().map(|(id, _)| id.as_str()).collect();
        let days: Vec<Date> = uses.iter().map(|(_, day)| *day).collect();
        // The last part reads the rows as they were before the update.
        let left: Vec<(String, Date)> = sqlx::query_as(
            "with used as ( \
               select id, max(day) as day from unnest($1::text[], $2::date[]) as u (id, day) \
               group by id \
             ), due as ( \
               select k.id, used.day from env_keys k join used on used.id = k.id \
               where k.last_used_on is null or k.last_used_on < used.day \
             ), free as ( \
               select k.id, due.day from env_keys k join due on due.id = k.id \
               where k.last_used_on is null or k.last_used_on < due.day \
               for no key update of k skip locked \
             ), saved as ( \
               update env_keys k set last_used_on = free.day from free where k.id = free.id \
               returning k.id \
             ) \
             select id, day from due where id not in (select id from saved)",
        )
        .bind(ids)
        .bind(days)
        .fetch_all(&self.pool)
        .await?;
        left.into_iter()
            .map(|(id, day)| {
                let id = EnvKeyId::parse(&id).ok_or_else(|| bad_column("key id", &id))?;
                Ok((id, day))
            })
            .collect()
    }
}
