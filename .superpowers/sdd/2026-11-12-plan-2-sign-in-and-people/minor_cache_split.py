"""Minors: AuthCache::reload in two steps (behaviour unchanged), and the RED
test for a user read on demand after a reload began."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-hooks/src/cache.rs', [
    ('''    /// Reads everything again and swaps it in. On error the old data stays.
    pub async fn reload(&self, store: &Store) -> Result<(), StoreError> {
        let snapshot = store.auth_snapshot(OffsetDateTime::now_utc()).await?;
        let keys = snapshot''', '''    /// Reads everything again and swaps it in. On error the old data stays.
    pub async fn reload(&self, store: &Store) -> Result<(), StoreError> {
        let start = self.begin_reload();
        let snapshot = store.auth_snapshot(OffsetDateTime::now_utc()).await?;
        self.finish_reload(start, snapshot);
        Ok(())
    }

    /// [`AuthCache::reload`]'s first step, taken before its snapshot is
    /// read.
    pub fn begin_reload(&self) -> ReloadStart {
        ReloadStart(())
    }

    /// [`AuthCache::reload`]'s second step: swaps in a snapshot read after
    /// `start`.
    pub fn finish_reload(&self, start: ReloadStart, snapshot: AuthSnapshot) {
        let ReloadStart(()) = start;
        let keys = snapshot'''),
    ('''        // The snapshot has everyone read before it.
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        Ok(())
    }''', '''        // The snapshot has everyone read before it.
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }'''),
    ('''pub struct AuthCache {''', '''/// When a reload began, from [`AuthCache::begin_reload`].
#[derive(Debug)]
pub struct ReloadStart(());

pub struct AuthCache {'''),
])

edit('crates/sekisho-hooks/tests/cache.rs', [
    ('''#[tokio::test]
async fn refresh_stops_when_the_cache_is_dropped() {''', '''/// A user read on demand while a reload's snapshot was being read is kept
/// when the reload swaps in: the snapshot is older than them, so without
/// them their first stream would look like an ended session.
#[tokio::test]
async fn a_reload_keeps_users_read_after_it_began() {
    let (store, _) = sekisho_testkit::store().await;
    let cache = AuthCache::load(&store, ISSUER.into()).await.unwrap();
    let start = cache.begin_reload();
    let snapshot = store.auth_snapshot(OffsetDateTime::now_utc()).await.unwrap();
    // Dave signs in on another replica after the snapshot was read.
    let dave = sekisho_testkit::people::person(&store, "dave@example.com", &["eng"]).await;
    assert!(cache.user_or_load(&store, &dave).await.unwrap().is_some());
    cache.finish_reload(start, snapshot);
    assert!(
        cache.user(&dave).is_some(),
        "the reload dropped a user read after it began"
    );

    // A user read before a reload began is in its snapshot.
    let erin = sekisho_testkit::people::person(&store, "erin@example.com", &["eng"]).await;
    assert!(cache.user_or_load(&store, &erin).await.unwrap().is_some());
    cache.reload(&store).await.unwrap();
    assert!(cache.user(&erin).is_some());
}

#[tokio::test]
async fn refresh_stops_when_the_cache_is_dropped() {'''),
])
print('ok')
