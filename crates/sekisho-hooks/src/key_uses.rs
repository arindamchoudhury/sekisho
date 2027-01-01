//! Which keys were used today (D407), remembered here so that no request
//! waits for the database, and saved in the background.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

use sekisho_core::keys::EnvKeyId;
use sekisho_store::{Store, StoreError};
use time::{Date, OffsetDateTime, UtcOffset};

/// The keys this Sekisho accepted, until they are saved. One per
/// [`crate::cache::AuthCache`].
#[derive(Default)]
pub struct KeyUses(Mutex<Uses>);

#[derive(Default)]
struct Uses {
    /// The UTC day `seen` is about.
    day: Option<Date>,
    /// The keys already marked that day, saved or not.
    seen: HashSet<EnvKeyId>,
    /// What isn't saved yet: each key's latest day.
    unsaved: HashMap<EnvKeyId, Date>,
}

impl Uses {
    /// Keeps the later day: two requests around midnight can come here in the
    /// other order, and a key can be marked again while it is being saved.
    fn unsaved_on(&mut self, key: EnvKeyId, day: Date) {
        let latest = self.unsaved.entry(key).or_insert(day);
        *latest = day.max(*latest);
    }
}

impl KeyUses {
    /// Notes that `key` was accepted at `now`. Only the first time in a UTC
    /// day leaves anything to save.
    pub fn mark(&self, key: &EnvKeyId, now: OffsetDateTime) {
        let today = now.to_offset(UtcOffset::UTC).date();
        let mut uses = self.lock();
        if uses.day != Some(today) {
            uses.day = Some(today);
            uses.seen.clear();
        }
        if !uses.seen.contains(key) {
            uses.seen.insert(key.clone());
            uses.unsaved_on(key.clone(), today);
        }
    }

    /// Saves what was marked since the last time. What can't be saved, all of
    /// it when the database fails, is kept for the next call.
    pub async fn save(&self, store: &Store) -> Result<(), StoreError> {
        let batch: Vec<(EnvKeyId, Date)> = {
            let mut uses = self.lock();
            std::mem::take(&mut uses.unsaved).into_iter().collect()
        };
        let (left, saved) = match store.record_key_uses(&batch).await {
            Ok(left) => (left, Ok(())),
            Err(error) => (batch, Err(error)),
        };
        let mut uses = self.lock();
        for (key, day) in left {
            uses.unsaved_on(key, day);
        }
        saved
    }

    fn lock(&self) -> MutexGuard<'_, Uses> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sekisho_core::keys::generate_key;
    use time::macros::datetime;

    fn unsaved(uses: &KeyUses) -> Vec<(EnvKeyId, Date)> {
        uses.lock()
            .unsaved
            .iter()
            .map(|(id, day)| (id.clone(), *day))
            .collect()
    }

    #[test]
    fn a_key_is_to_be_saved_once_a_utc_day() {
        let (uses, key) = (KeyUses::default(), generate_key().id);
        uses.mark(&key, datetime!(2027-01-01 23:00 UTC));
        let first = datetime!(2027-01-01 0:00 UTC).date();
        assert_eq!(unsaved(&uses), [(key.clone(), first)]);

        uses.lock().unsaved.clear();
        uses.mark(&key, datetime!(2027-01-01 23:59 UTC));
        assert_eq!(unsaved(&uses), []);

        // 23:30 in New York is the next day in UTC.
        uses.mark(&key, datetime!(2027-01-01 23:30 -5));
        assert_eq!(unsaved(&uses), [(key, first.next_day().unwrap())]);
    }

    /// Two requests around midnight can come here in the other order.
    #[test]
    fn an_earlier_day_never_replaces_a_later_one() {
        let (uses, key) = (KeyUses::default(), generate_key().id);
        uses.mark(&key, datetime!(2027-01-02 0:00:01 UTC));
        uses.mark(&key, datetime!(2027-01-01 23:59:59 UTC));
        let later = datetime!(2027-01-02 0:00 UTC).date();
        assert_eq!(unsaved(&uses), [(key, later)]);
    }
}
