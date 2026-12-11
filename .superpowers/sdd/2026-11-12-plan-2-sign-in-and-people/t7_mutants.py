"""Task 7 mutants: break each guarantee and check the test meant for it fails."""
import re
import shutil
import subprocess

R = 'crates/sekisho-auth/src/'
MUTANTS = [
    ("D1 the callback ignores the browser binding", R + 'oauth.rs',
     [("    if !bound(headers, cookie, &request.nonce) {",
       "    if false && !bound(headers, cookie, &request.nonce) {")],
     ['device', 'a_forwarded_device_link_approves_nothing']),
    ("D1b (code flow)", R + 'oauth.rs',
     [("    if !bound(headers, cookie, &request.nonce) {",
       "    if false && !bound(headers, cookie, &request.nonce) {")],
     ['oauth', 'a_forwarded_dex_link_signs_nobody_in']),
    ("D2 the confirmation ignores its form token", R + 'device.rs',
     [("    if !same_form(&state, &headers, &params) {",
       "    if false && !same_form(&state, &headers, &params) {")],
     ['device', 'a_cross_site_confirm_is_refused']),
    ("D3 the device callback isn't on its own task", R + 'device.rs',
     [("        tokio::spawn(async move {\n            match finish_sign_in",
       "        Ok::<_, tokio::task::JoinError>((async move {\n            match finish_sign_in"),
      ("            }\n        })\n        .await\n    };\n    match outcome {",
       "            }\n        })\n        .await)\n    };\n    match outcome {")],
     ['device', 'a_browser_leaving_the_callback_still_approves_the_device']),
    ("D4 Dex's error leaves the device pending", R + 'device.rs',
     [("        return match state.store.deny_device(&device).await {",
       "        return match Ok::<bool, StoreError>(true) {")],
     ['device', 'a_dex_error_denies_the_device']),
    ("D5 a refused sign-in leaves the device pending", R + 'device.rs',
     [("                    state.store.deny_device(&device).await.map_err(|e| {",
       "                    Ok::<bool, StoreError>(true).map_err(|e: StoreError| {")],
     ['device', 'a_disabled_user_cannot_approve_a_device']),
    ("D6 a poll after expiry still approves", 'crates/sekisho-store/src/oauth_state.rs',
     [("        if expires_at <= now {\n            return Ok(DevicePoll::Expired);",
       "        if expires_at < now {\n            return Ok(DevicePoll::Expired);")],
     ['device', 'device_codes_expire_after_10_minutes']),
]

import sys
ONLY = sys.argv[1:]
for name, path, pairs, (target, test) in MUTANTS:
    if ONLY and name.split()[0] not in ONLY:
        continue
    src = open(path, encoding='utf-8').read()
    mutated = src
    for old, new in pairs:
        assert mutated.count(old) == 1, (name, old)
        mutated = mutated.replace(old, new)
    try:
        open(path, 'w', encoding='utf-8', newline='\n').write(mutated)
        r = subprocess.run(['cargo', 'test', '-p', 'sekisho-auth', '--test', target, '--', test],
                           capture_output=True, text=True)
        out = r.stdout + r.stderr
        res = re.findall(r'test result: \w+\. \d+ passed; \d+ failed', out)
        if r.returncode != 0 and res:
            status = 'KILLED'
        elif r.returncode != 0:
            status = 'BUILD-FAIL'
        else:
            status = 'SURVIVED'
        print(f'{name}: {status} {res}', flush=True)
        if status == 'BUILD-FAIL':
            print('\n'.join(l for l in out.splitlines() if l.startswith('error'))[:1500])
    finally:
        # Written back, not moved back: a fresh mtime, so cargo rebuilds it.
        open(path, 'w', encoding='utf-8', newline='
').write(src)
