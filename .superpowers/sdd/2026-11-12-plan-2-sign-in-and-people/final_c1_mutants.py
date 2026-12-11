"""Final review, Critical 1: mutants of the fix; each must fail a race test.
Sources are written back afterwards."""
import re
import subprocess

T = 'crates/sekisho-auth/src/tokens.rs'
U = 'crates/sekisho-store/src/users.rs'
RECORD = '''    match record(state, session.user_id, identity).await {
        Ok(()) => {}
        Err(Revalidation::Refused | Revalidation::Disabled) => return invalid_grant(),
        Err(_) => return oauth_error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", None),
    }
'''
COMMIT = '''    if let Err(e) = lock.commit().await {
        return server_error(&e);
    }
'''
MUTANTS = [
    ("M1 identity stored before the commit", T,
     [(COMMIT + "    // Only now, with the session's row let go: storing who Dex confirmed\n"
       "    // locks the person's row. A person disabled or refused meanwhile has had\n"
       "    // this session ended.\n" + RECORD,
       RECORD + COMMIT)]),
    ("M2 the stored answer ignored", T,
     [(RECORD, "    let _ = record(state, session.user_id, identity).await;\n")]),
    ("M3 a recorded refusal doesn't stop a confirmation", U,
     [("            Some((_, false, true, _)) => return Ok(Confirmation::Refused),\n",
       "            Some((_, false, true, _)) if false => return Ok(Confirmation::Refused),\n"),
      ("            Some((subject, false, false, groups)) => {\n",
       "            Some((subject, false, _, groups)) => {\n")]),
]
import sys
for name, path, pairs in [m for m in MUTANTS if not sys.argv[1:] or m[0].split()[0] in sys.argv[1:]]:
    src = open(path, encoding='utf-8').read()
    mutated = src
    for old, new in pairs:
        assert mutated.count(old) == 1, (name, old[:60])
        mutated = mutated.replace(old, new)
    try:
        open(path, 'w', encoding='utf-8', newline='\n').write(mutated)
        r = subprocess.run(['cargo', 'test', '-p', 'sekisho-auth', '--no-fail-fast', '--test', 'oauth',
                            '--test', 'local', '--', 'mid_refresh'], capture_output=True, text=True)
        out = r.stdout + r.stderr
        res = re.findall(r'test result: \w+\. \d+ passed; \d+ failed', out)
        failed = re.findall(r'^test (\w+) \.\.\. FAILED', out, re.M)
        status = 'KILLED' if r.returncode != 0 and res else ('BUILD-FAIL' if r.returncode != 0 else 'SURVIVED')
        print(f'{name}: {status} {res} {failed}', flush=True)
    finally:
        open(path, 'w', encoding='utf-8', newline='\n').write(src)
