"""Minors: one mutant per fix; each must fail its test. Sources are written
back afterwards."""
import re
import subprocess
import time


def write(path, text):
    for attempt in range(10):
        try:
            open(path, 'w', encoding='utf-8', newline='\n').write(text)
            return
        except OSError:
            time.sleep(1)
    raise RuntimeError('could not write ' + path)

AUTH = ['cargo', 'test', '--no-fail-fast', '-p', 'sekisho-auth']
STORE = ['cargo', 'test', '--no-fail-fast', '-p', 'sekisho-store']
MUTANTS = [
    ("M7 an admin's suspension ignored", 'crates/sekisho-store/src/keys.rs',
     '        if !by_admin && !suspended && admin_suspended {\n',
     '        if !by_admin && !suspended && admin_suspended && false {\n',
     ['cargo', 'test', '-p', 'sekisho-server', '--test', 'people', '--', 'keys_are_created_by_their_owner']),
    ("M8 the link not held", 'crates/sekisho-store/src/setup_links.rs',
     '             and u.disabled_at is null for update of l",\n',
     '             and u.disabled_at is null",\n',
     AUTH + ['--test', 'local', '--', 'one_link_submitted']),
    ("M9 unused links kept on disable", 'crates/sekisho-store/src/users.rs',
     '            setup_links::delete_unused_in(&mut tx, id).await?;\n', '',
     AUTH + ['--test', 'local', '--', 'disabling_an_account']),
    ("M10 a reused code ends nothing", 'crates/sekisho-store/src/oauth_state.rs',
     '        if let Some(Some(session)) = reused {\n',
     '        if let (false, Some(Some(session))) = (true, reused) {\n',
     AUTH + ['--test', 'oauth', '--', 'a_code_works_once']),
    ("M11 the bootstrap check queues", 'crates/sekisho-auth/src/local.rs',
     '        let Ok(_checking) = state.bootstrap_check.try_lock() else {\n',
     '        let Ok(_checking) = Ok::<_, ()>(state.bootstrap_check.lock().await) else {\n',
     AUTH + ['--test', 'local', '--', 'bootstrap_guesses']),
    ("M12 metadata at any path", 'crates/sekisho-auth/src/oauth.rs',
     '    if path.is_empty() || uri.path() != format!("/.well-known/oauth-authorization-server{path}") {\n',
     '    if path.is_empty() && uri.path() != format!("/.well-known/oauth-authorization-server{path}") {\n',
     AUTH + ['--test', 'oauth', '--', 'metadata_is_found']),
    ("M13 a reload drops every loaded user", 'crates/sekisho-hooks/src/cache.rs',
     '            .retain(|_, (seen, _)| *seen >= start);\n',
     '            .retain(|_, (seen, _)| *seen > start + 1000);\n',
     ['cargo', 'test', '-p', 'sekisho-hooks', '--test', 'cache', '--', 'a_reload_keeps']),
    ("M14 groups kept in the provider's order", 'crates/sekisho-store/src/users.rs',
     '    let groups: BTreeSet<String> = s\n',
     '    let groups: Vec<String> = s\n',
     STORE + ['--test', 'people', '--', 'sign_in_replaces']),
    ("M15 idle sessions never purged", 'crates/sekisho-store/src/sessions.rs',
     '                 where ended_at < $1 or (ended_at is null and idle_expires_at < $1)",\n',
     '                 where ended_at < $1",\n',
     STORE + ['--test', 'sign_in_state', '--', 'old_sign_in_records']),
    ("M16 no connection limits", 'crates/sekisho-store/src/lib.rs',
     '            .options(CONNECTION_LIMITS);\n', ';\n',
     STORE + ['--test', 'pool']),
]
for name, path, old, new, cmd in MUTANTS:
    src = open(path, encoding='utf-8').read()
    assert src.count(old) == 1, name
    try:
        open(path, 'w', encoding='utf-8', newline='\n').write(src.replace(old, new))
        r = subprocess.run(cmd, capture_output=True, text=True)
        out = r.stdout + r.stderr
        status = 'KILLED' if r.returncode and re.search(r'test result', out) else (
            'BUILD-FAIL' if r.returncode else 'SURVIVED')
        print(name, status, re.findall(r'^test (\S+) \.\.\. FAILED', out, re.M), flush=True)
        if status == 'BUILD-FAIL':
            print('\n'.join(l for l in out.splitlines() if l.startswith('error'))[:600])
    finally:
        open(path, 'w', encoding='utf-8', newline='\n').write(src)
