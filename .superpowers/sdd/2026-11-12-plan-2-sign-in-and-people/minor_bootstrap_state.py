"""Minors: the bootstrap check's lock lives in AuthState, one per replica."""


def edit(p, pairs):
    s = open(p, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (p, old[:60])
        s = s.replace(old, new)
    open(p, 'w', encoding='utf-8', newline='\n').write(s)


edit('crates/sekisho-auth/src/lib.rs', [
    ('''    /// SHA-256 of `SEKISHO_BOOTSTRAP_TOKEN`, for `/setup`.
    pub bootstrap_sha256: [u8; 32],''', '''    /// SHA-256 of `SEKISHO_BOOTSTRAP_TOKEN`, for `/setup`.
    pub bootstrap_sha256: [u8; 32],
    /// Held while a bootstrap token is checked, one at a time on this
    /// replica; a try while it is held is answered 429.
    pub bootstrap_check: Arc<tokio::sync::Mutex<()>>,'''),
])

edit('crates/sekisho-auth/src/local.rs', [
    ('''/// Bootstrap tokens are checked one at a time, and a wrong one keeps the
/// check busy for a second. A try while one is being checked is answered
/// 429 at once, so parallel guesses gain nothing and nobody queues behind a
/// flood of them.
static BOOTSTRAP_CHECK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
''', ''),
    ('''        let Ok(_checking) = BOOTSTRAP_CHECK.try_lock() else {''',
     '''        // One token at a time, and a wrong one keeps the check busy for a
        // second. A try meanwhile is answered 429 at once, so parallel
        // guesses gain nothing and nobody queues behind a flood of them.
        let Ok(_checking) = state.bootstrap_check.try_lock() else {'''),
])

edit('crates/sekisho-auth/tests/common/app.rs', [
    ('''        bootstrap_sha256: hash_secret(BOOTSTRAP),''', '''        bootstrap_sha256: hash_secret(BOOTSTRAP),
        bootstrap_check: Arc::default(),'''),
])
print('ok')
