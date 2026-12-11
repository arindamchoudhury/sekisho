"""Minors: a reload keeps users read on demand after it began."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-hooks/src/cache.rs', [
    ('''/// When a reload began, from [`AuthCache::begin_reload`].
#[derive(Debug)]
pub struct ReloadStart(());''', '''/// When a reload began, from [`AuthCache::begin_reload`].
#[derive(Debug)]
pub struct ReloadStart(u64);'''),
    ('''    /// Users read from the database since the last reload (they signed in on
    /// another replica a moment ago).
    loaded: Mutex<HashMap<Uuid, CachedUser>>,''', '''    /// Users read from the database since the last reload (they signed in on
    /// another replica a moment ago), each with the count of reloads begun
    /// when their read began.
    loaded: Mutex<HashMap<Uuid, (u64, CachedUser)>>,
    /// How many reloads have begun.
    reloads: AtomicU64,'''),
    ('''            loaded: Mutex::new(HashMap::new()),
            issuer,''', '''            loaded: Mutex::new(HashMap::new()),
            reloads: AtomicU64::new(0),
            issuer,'''),
    ('''    pub fn begin_reload(&self) -> ReloadStart {
        ReloadStart(())
    }''', '''    pub fn begin_reload(&self) -> ReloadStart {
        ReloadStart(self.reloads.fetch_add(1, Ordering::SeqCst) + 1)
    }'''),
    ('''        let ReloadStart(()) = start;
        let keys = snapshot''', '''        let ReloadStart(start) = start;
        let keys = snapshot'''),
    ('''        // The snapshot has everyone read before it.
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }''', '''        // The snapshot has everyone whose read began before it; those whose
        // read began later may be newer than it.
        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, (seen, _)| *seen >= start);
    }'''),
    ('''        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .cloned()
    }''', '''        self.loaded
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map(|(_, user)| user.clone())
    }'''),
    ('''        if let Some(user) = self.user(id) {
            return Ok(Some(user));
        }
        let user = match store.user(id).await {''', '''        if let Some(user) = self.user(id) {
            return Ok(Some(user));
        }
        let seen = self.reloads.load(Ordering::SeqCst);
        let user = match store.user(id).await {'''),
    ('''            .insert(cached.id, cached.clone());''', '''            .insert(cached.id, (seen, cached.clone()));'''),
])
print('ok')
