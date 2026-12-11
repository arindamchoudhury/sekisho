import subprocess, sys, shutil, re
R='crates/sekisho-auth/src/'
mutants = [
 ("M1 revalidate not on its own task", R+'revalidate.rs',
  """    tokio::spawn(async move { conclude(&state, user, held).await })
        .await
        .unwrap_or_else(|e| {
            error!(%user, error = %e, "the re-check at Dex failed");
            Err(Revalidation::Internal)
        })""", """    conclude(&state, user, held).await""",
  "a_client_hanging_up_mid_refresh_keeps_the_rotated_dex_token"),
 ("M2 Dex token unlocked during the Dex call", R+'revalidate.rs',
  """        let identity = match timeout(DEX_TIMEOUT, state.dex.refresh(&token)).await {""",
  """        drop(lock);
        let answer = timeout(DEX_TIMEOUT, state.dex.refresh(&token)).await;
        let mut lock = state.store.lock_dex_token(&state.secret_box, user).await.map_err(internal)?;
        let identity = match answer {""",
  "concurrent_refreshes_share_one_dex_token"),
 ("M3 no second look after a refusal", R+'revalidate.rs',
  """Ok(Err(DexError::Refused(why))) if refused.is_none() =>""",
  """Ok(Err(DexError::Refused(why))) if refused.is_none() && false =>""",
  "a_sign_in_during_a_refresh_ends_no_session"),
 ("M4 sweep gives the claim back after Dex's 500", R+'sweep.rs',
  """            Err(Revalidation::Unavailable | Revalidation::Disabled) => report.kept += 1,""",
  """            Err(Revalidation::Disabled) => report.kept += 1,
            Err(Revalidation::Unavailable) => give_back(state, &user, &mut report).await,""",
  "the_sweep_makes_a_dropped_owners_keys_invalid"),
 ("M5 sweep doesn't stop when Dex is unreachable", R+'sweep.rs',
  """                for rest in owners.by_ref() {
                    give_back(state, &rest, &mut report).await;
                }""", "",
  "the_sweep_makes_a_dropped_owners_keys_invalid"),
 ("M6 a refusal isn't marked", R+'revalidate.rs',
  """    if outcome == Err(Revalidation::Refused) {""",
  """    if outcome == Err(Revalidation::Refused) && false {""",
  "a_dex_refusal_ends_every_session_of_the_user"),
 ("M7 callback not on its own task", R+'oauth.rs',
  """        tokio::spawn(async move {
            let user = finish_sign_in""",
  """        (async move {
            let user = finish_sign_in""",
  "a_browser_leaving_the_callback_keeps_dex_s_new_token"),
 ("M7b", R+'oauth.rs', "    match finish.await {", "    match Ok::<_, tokio::task::JoinError>(finish.await) {", None),
 ("M8 no iss on client redirects", R+'oauth.rs',
  """        query.append_pair("iss", &state.issuer());""", "",
  "authorize_errors_redirect_with_state_and_iss"),
 ("M9 the refreshed groups aren't stored", R+'revalidate.rs',
  """        .sign_in(&sign_in_of(&identity), state.now())""",
  """        .sign_in(&SignIn { groups: account.idp_groups.clone(), ..sign_in_of(&identity) }, state.now())""",
  "refresh_rechecks_dex_and_rotates"),
]
only = sys.argv[1:]
for name, path, old, new, test in mutants:
    if only and name.split()[0] not in only: continue
    if test is None: continue
    src = open(path, encoding='utf-8').read()
    assert src.count(old) == 1, (name, src.count(old))
    shutil.copy(path, path + '.bak')
    try:
        open(path, 'w', encoding='utf-8', newline='\n').write(src.replace(old, new))
        r = subprocess.run(['cargo', 'test', '-p', 'sekisho-auth', '--test', 'oauth', '--', test],
                           capture_output=True, text=True)
        out = r.stdout + r.stderr
        res = re.findall(r'test result: \w+\. \d+ passed; \d+ failed', out)
        status = 'KILLED' if r.returncode != 0 and res else ('BUILD-FAIL' if r.returncode != 0 else 'SURVIVED')
        print(f"{name}: {status} {res}", flush=True)
        if status == 'BUILD-FAIL':
            print('\n'.join(l for l in out.splitlines() if l.startswith('error'))[:800])
    finally:
        shutil.move(path + '.bak', path)
