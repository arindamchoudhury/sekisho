"""Task 8 mutants: break each guarantee and check the test meant for it fails.
Sources are written back (fresh mtime), so cargo never keeps a mutant build."""
import re
import subprocess
import sys

L = 'crates/sekisho-auth/src/local.rs'
MUTANTS = [
    ("L1 zxcvbn's score of 3 accepted", L,
     [("const MIN_SCORE: zxcvbn::Score = zxcvbn::Score::Four;",
       "const MIN_SCORE: zxcvbn::Score = zxcvbn::Score::Three;")],
     'password_rules'),
    ("L2 the account's words ignored", L,
     [("    let estimate = zxcvbn::zxcvbn(password, &context);",
       "    let estimate = zxcvbn::zxcvbn(password, &context[..0]);")],
     'password_rules'),
    ("L3 the minimum counted in bytes", L,
     [("    if password.chars().count() < PASSWORD_MIN_CHARS {",
       "    if password.len() < PASSWORD_MIN_CHARS {")],
     'password_rules'),
    ("L4 bootstrap guesses not queued", L,
     [("        let _turn = BOOTSTRAP_TURNS.lock().await;", "")],
     'wrong_bootstrap_tokens_wait_their_turn'),
    ("L5 no pause after a wrong bootstrap token", L,
     [("            tokio::time::sleep(WRONG_TOKEN_DELAY).await;", "")],
     'setup_needs_the_bootstrap_token'),
    ("L6 an admin link doesn't make an admin", L,
     [("    if make_admin && let Err(e) = state.store.set_admin(&user.id, true).await {",
       "    if false && make_admin && let Err(e) = state.store.set_admin(&user.id, true).await {")],
     'admin_link_recovers_a_local_admin'),
    ("L7 a reset leaves the sessions", L,
     [('        end_user_sessions(&mut conn, &id, "password_reset", now).await?;', "")],
     'a_reset_removes_the_old_password_and_ends_sessions'),
    ("L8 a setup link isn't used up", L,
     [("    match state.store.use_setup_link(&token, state.now()).await {",
       "    match Ok::<bool, StoreError>(true) {")],
     'a_setup_link_sets_the_password_in_dex_once'),
    ("L9 /setup never closes", L,
     [("    match state.store.complete_setup(now).await {",
       "    match Ok::<(), StoreError>(()) {")],
     'setup_creates_the_first_admin_once'),
]

ONLY = sys.argv[1:]
for name, path, pairs, test in MUTANTS:
    if ONLY and name.split()[0] not in ONLY:
        continue
    src = open(path, encoding='utf-8').read()
    mutated = src
    for old, new in pairs:
        assert mutated.count(old) == 1, (name, old)
        mutated = mutated.replace(old, new)
    try:
        open(path, 'w', encoding='utf-8', newline='\n').write(mutated)
        r = subprocess.run(['cargo', 'test', '-p', 'sekisho-auth', '--test', 'local', '--', test],
                           capture_output=True, text=True)
        out = r.stdout + r.stderr
        res = re.findall(r'test result: \w+\. \d+ passed; \d+ failed', out)
        status = 'KILLED' if r.returncode != 0 and res else (
            'BUILD-FAIL' if r.returncode != 0 else 'SURVIVED')
        print(f'{name}: {status} {res}', flush=True)
        if status == 'BUILD-FAIL':
            print('\n'.join(l for l in out.splitlines() if l.startswith('error'))[:1500])
    finally:
        open(path, 'w', encoding='utf-8', newline='\n').write(src)
