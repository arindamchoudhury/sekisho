"""Task 9 mutants: break each guarantee and check the test meant for it fails.
Sources are written back (fresh mtime), so cargo never keeps a mutant build."""
import re
import subprocess
import sys

S = 'crates/sekisho-server/src/'
MUTANTS = [
    ("P1 a non-admin passes the admin check", S + 'auth.rs',
     [("        Ok(caller) if caller.admin => {", "        Ok(caller) if caller.admin || true => {")],
     'admin_routes_need_an_admin_session'),
    ("P2 SEKISHO_ADMIN_GROUPS ignored", S + 'auth.rs',
     [("    let admin = is_admin(user.admin, &user.access(), state.admin_groups());",
       "    let admin = is_admin(user.admin, &user.access(), &[]);")],
     'admin_routes_need_an_admin_session'),
    ("P3 the bootstrap token not named", S + 'auth.rs',
     [("    if verify_secret(token, state.bootstrap_sha256()) {",
       "    if false && verify_secret(token, state.bootstrap_sha256()) {")],
     'admin_routes_need_an_admin_session'),
    ("P4 ended sessions accepted", S + 'auth.rs',
     [("    if cache.session_ended(&session) {", "    if false && cache.session_ended(&session) {")],
     'connectors_api_never_returns_config'),
    ("P5 disabled users accepted until the cache learns", S + 'auth.rs',
     [("    if user.disabled_at.is_some() {", "    if false && user.disabled_at.is_some() {")],
     'users_api_disables_and_ends_sessions'),
    ("P6 an admin can un-mark themselves", S + 'api/users.rs',
     [("    if id == caller.user.id && (body.admin == Some(false) || body.disabled == Some(true)) {",
       "    if false && id == caller.user.id && (body.admin == Some(false) || body.disabled == Some(true)) {")],
     'admins_cannot_remove_themselves'),
    ("P7 an admin can leave the group that makes them one", S + 'api/groups.rs',
     [("    if ends_own_admin(caller, group, state.admin_groups()) {",
       "    if false && ends_own_admin(caller, group, state.admin_groups()) {")],
     'admins_cannot_remove_themselves'),
    ("P8 an unknown environment answers differently", S + 'api/me.rs',
     [("        Err(StoreError::NotFound) => return Err(not_usable(&body.environment)),",
       "        Err(StoreError::NotFound) => return Err(ApiError::NotFound),")],
     'keys_are_created_by_their_owner'),
    ("P9 someone else's key can be acted on", S + 'api/me.rs',
     [("        Some((key, _)) if key.owner == caller.user.id => {}", "        Some(_) => {}")],
     'keys_are_created_by_their_owner'),
    ("P10 every environment listed", S + 'api/me.rs',
     [("            .filter(|e| can_use(&access, &e.spec.access_groups))",
       "            .filter(|e| can_use(&access, &e.spec.access_groups) || true)")],
     'me_lists_only_usable_environments'),
    ("P11 Dex's revocation always reported done", S + 'api/users.rs',
     [("        Some(subject) => {", "        Some(_) if true => true,\n        Some(subject) => {")],
     'offboarding_completes_when_dex_is_down'),
    ("P12 sign-ins start before Dex registration", S + 'app.rs',
     [("    if state.dex_ready() || !starts_a_sign_in(req.uri().path()) {",
       "    if true || state.dex_ready() || !starts_a_sign_in(req.uri().path()) {")],
     'sign_in_waits_for_dex_registration'),
    ("P13 an admin can delete their own connector", S + 'api/connectors.rs',
     [("    if caller.user.dex_connector.as_deref() == Some(id.as_str()) {",
       "    if false && caller.user.dex_connector.as_deref() == Some(id.as_str()) {")],
     'connectors_api_never_returns_config'),
    ("P14 a connector config of any shape", S + 'api/connectors.rs',
     [("    if !body.config.is_object() {", "    if false && !body.config.is_object() {")],
     'connectors_api_never_returns_config'),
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
        r = subprocess.run(['cargo', 'test', '-p', 'sekisho-server', '--test', 'people', '--', test],
                           capture_output=True, text=True)
        out = r.stdout + r.stderr
        res = re.findall(r'test result: \w+\. \d+ passed; \d+ failed', out)
        status = 'KILLED' if r.returncode != 0 and res else (
            'BUILD-FAIL' if r.returncode != 0 else 'SURVIVED')
        print(f'{name}: {status} {res}', flush=True)
        if status == 'BUILD-FAIL':
            print('\n'.join(l for l in out.splitlines() if l.startswith(('error', 'warning')))[:1500])
    finally:
        open(path, 'w', encoding='utf-8', newline='\n').write(src)
