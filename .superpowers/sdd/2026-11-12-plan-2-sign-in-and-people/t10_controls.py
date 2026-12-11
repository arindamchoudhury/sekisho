"""Task 10 negative controls: remove what a test depends on and check the
test fails. Proves the e2e assertions bite, without rebuilding the image.
Sources are written back afterwards."""
import re
import subprocess

P = 'crates/sekisho-e2e/tests/people.rs'
L = 'crates/sekisho-e2e/src/sign_in.rs'
CONTROLS = [
    ("C1 no logout: the stream runs to [DONE]", P,
     [("    revoke(&tokens).await;\n    stream.ends_after(Instant::now()).await;",
       "    stream.ends_after(Instant::now()).await;")],
     'people', 'logging_out_cuts_the_running_stream_under_2s'),
    ("C2 no offboarding: streams and key carry on", P,
     [('''        &format!("/api/v1/users/{id}/offboard"),''',
       '''        &format!("/api/v1/users/{id}"),''')],
     'people', 'offboarding_cuts_streams_revokes_keys_and_hands_over'),
    ("C3 the outsider in the group: no 403", P,
     [('''    let (_, password) = invite(&admin_token().await, &address, &[]).await;''',
       '''    let (_, password) = invite(&admin_token().await, &address, &[GROUP]).await;''')],
     'people', 'a_session_without_access_is_refused_with_no_access'),
    ("C4 another issuer expected in iss", L,
     [('''    assert_eq!(q.get("iss").map(String::as_str), Some(ADMIN), "{back}");''',
       '''    assert_eq!(q.get("iss").map(String::as_str), Some("http://elsewhere"), "{back}");''')],
     'people', 'the_device_flow_signs_in a_local_account_signs_in_and_reaches_the_gateway'),
    ("C5 Dex left running: the refresh works", P,
     [('''    compose(&["stop", "dex"]);''', '''    // compose(&["stop", "dex"]);''')],
     'people', 'refresh_rechecks_dex'),
]

for name, path, pairs, target, tests in CONTROLS:
    src = open(path, encoding='utf-8').read()
    mutated = src
    for old, new in pairs:
        assert mutated.count(old) == 1, (name, old)
        mutated = mutated.replace(old, new)
    try:
        open(path, 'w', encoding='utf-8', newline='\n').write(mutated)
        args = ['cargo', 'test', '-p', 'sekisho-e2e', '--test', target, '--', '--ignored',
                '--test-threads=1'] + tests.split()
        r = subprocess.run(args, capture_output=True, text=True)
        out = r.stdout + r.stderr
        res = re.findall(r'test result: \w+\. \d+ passed; \d+ failed', out)
        status = 'FAILED AS IT SHOULD' if r.returncode != 0 and res else (
            'BUILD-FAIL' if r.returncode != 0 else 'STILL PASSES')
        print(f'{name}: {status} {res}', flush=True)
        if status == 'BUILD-FAIL':
            print('\n'.join(l for l in out.splitlines() if l.startswith(('error', 'warning')))[:1500])
    finally:
        open(path, 'w', encoding='utf-8', newline='\n').write(src)
