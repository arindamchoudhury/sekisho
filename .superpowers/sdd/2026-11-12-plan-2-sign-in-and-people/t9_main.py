"""Task 9: `sekisho serve` starts sign-in: the Dex client, a signing key
before listening, registration with Dex and the upkeep jobs."""

P = 'crates/sekisho-server/src/main.rs'
s = open(P, encoding='utf-8').read()


def rep(old, new):
    global s
    assert s.count(old) == 1, old
    s = s.replace(old, new)


rep('''use sekisho_server::app::{AppState, router, start_publisher};''',
    '''use sekisho_auth::dex::{DexClient, DexConfig};
use sekisho_server::app::{
    AppState, IDP_SWEEP_EVERY, KEY_ROTATION_CHECK, register_with_dex, router, start_publisher,
    start_sign_in_upkeep,
};''')
rep('''    // Session tokens name SEKISHO_PUBLIC_URL as their issuer once sign-in
    // arrives (plan 2 Task 9). Until then no signing key exists, so every
    // session token is refused as signed by an unknown key.
    let cache = AuthCache::load(&store, String::new())
        .await
        .context("loading keys for the hooks")?;''',
    '''    // A key signs from the start, before any replica answers a sign-in.
    store
        .rotate_signing_key(&config.secret_box, OffsetDateTime::now_utc(), false)
        .await
        .context("making the first signing key")?;
    // Session tokens name SEKISHO_PUBLIC_URL, without a trailing slash.
    let issuer = config
        .settings
        .public_url
        .as_str()
        .trim_end_matches('/')
        .to_owned();
    let cache = AuthCache::load(&store, issuer.clone())
        .await
        .context("loading keys for the hooks")?;''')
rep('''    let state = AppState::new(store, config.secret_box, config.settings);
    start_publisher(&state)
        .await
        .context("starting the gateway config publisher")?;''',
    '''    // Sekisho's client at Dex: its secret is made once and kept sealed, so
    // Dex's config file holds none.
    let dex = DexClient::new(DexConfig {
        issuer: config.dex.issuer.clone(),
        http_url: config.dex.http_url.clone(),
        grpc: config.dex.grpc.clone(),
        client_id: "sekisho".to_owned(),
        client_secret: store
            .dex_client_secret(&config.secret_box)
            .await
            .context("reading Sekisho's client secret at Dex")?,
        redirect_uri: Url::parse(&format!("{issuer}/oauth/callback"))
            .context("SEKISHO_PUBLIC_URL with /oauth/callback is not a URL")?,
    });
    let state = AppState::new(
        store,
        config.secret_box,
        config.settings,
        Arc::clone(&guard.cache),
        Arc::new(dex),
    );
    start_publisher(&state)
        .await
        .context("starting the gateway config publisher")?;
    // Sign-ins answer 503 until Sekisho is registered at Dex.
    register_with_dex(&state, Duration::from_secs(5));
    start_sign_in_upkeep(&state, KEY_ROTATION_CHECK, IDP_SWEEP_EVERY);''')
open(P, 'w', encoding='utf-8', newline='\n').write(s)
print('main ok')
