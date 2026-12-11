"""Minors fixed after plan 2's review: our calls D128-D134 into the design,
section 14, plan 2's Final review section and decisions.tsv."""

DESIGN = '.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md'
PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
TSV = '.claude/skills/auditing-sekisho-docs/decisions.tsv'


def edit(path, pairs):
    s = open(path, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old[:70])
        s = s.replace(old, new)
    open(path, 'w', encoding='utf-8', newline='\n').write(s)


edit(DESIGN, [
    # Setup links and the bootstrap check.
    ('''    account. Setup links work once and for 7 days, and are stored hashed.''',
     '''    account. Setup links work once and for 7 days, and are stored hashed.
    A link is held from check to use, so a second submission waits and
    finds it used, and disabling an account deletes its unused links; one
    bootstrap token is checked at a time per replica, a wrong one keeps the
    check busy for a second, and a try meanwhile is answered 429 at once
    (our calls, 2026-11-14, after plan 2's independent review).'''),
    # Keys.
    ('''  - Keys are created by their owner, the signed-in user, for an environment
    they can use; admins list, suspend, resume and revoke anyone's keys.''',
     '''  - Keys are created by their owner, the signed-in user, for an environment
    they can use; admins list, suspend, resume and revoke anyone's keys.
    An admin's suspension holds against the key's owner: only an admin
    resumes it (our call, 2026-11-14, after plan 2's independent review).'''),
    # Discovery.
    ('''  `mcpAuthentication` policy, pointing at Sekisho, which serves
  authorisation-server metadata (RFC 8414). So Claude Code and other MCP''',
     '''  `mcpAuthentication` policy, pointing at Sekisho, which serves
  authorisation-server metadata (RFC 8414), at the root and, when
  `SEKISHO_PUBLIC_URL` has a path, also at the path-inserted URL of RFC
  8414 section 3.1 (our call, 2026-11-14). So Claude Code and other MCP'''),
    # Sessions, codes, the purge, the pool.
    ('''  - Refresh tokens rotate on every use and are stored hashed. A session ends
    after 30 days without a refresh, as in ACH. A refresh token presented
    again after its rotation ends the session, unless it comes within 10 s
    (two processes refreshing at once), when it is only refused.''',
     '''  - Refresh tokens rotate on every use and are stored hashed. A session ends
    after 30 days without a refresh, as in ACH. A refresh token presented
    again after its rotation ends the session, unless it comes within 10 s
    (two processes refreshing at once), when it is only refused. A reused
    code ends the session it issued (RFC 6749 section 4.1.2), even one still
    being issued. Ended and idle sessions, and used or expired setup links,
    are purged after a week, hourly, with expired authorisation requests,
    codes and device codes (our calls, 2026-11-14, after plan 2's
    independent review; Obot purges its expired sessions hourly too).'''),
    ('''    sessions, so a refresh stores what Dex said about the person only after
    letting its session go; a refusal recorded meanwhile stands, since it
    came from a later check at Dex.''',
     '''    sessions, so a refresh stores what Dex said about the person only after
    letting its session go; a refusal recorded meanwhile stands, since it
    came from a later check at Dex. As a backstop for any such wait, every
    database connection ends a transaction left idle for 60 s and a lock
    waited on for 30 s (migrations excepted), and the pool's size is
    `SEKISHO_DATABASE_MAX_CONNECTIONS`, 20 by default (our call,
    2026-11-14); ACH fixes its pool at 10 with no limits.'''),
    # Section 14.
    ('''  - deleting a connector treats its people as refused there.''',
     '''  - deleting a connector treats its people as refused there;
  - the database pool's size is `SEKISHO_DATABASE_MAX_CONNECTIONS`
    (default 20), with 60 s idle-transaction and 30 s lock limits;
  - an admin's suspension holds against the key's owner;
  - a setup link is held from check to use, and disabling deletes unused
    links;
  - a reused code ends the session it issued;
  - metadata also at the path-inserted URL of RFC 8414;
  - a bootstrap try while one is checked is answered 429 at once;
  - sign-in records past use are purged after a week.'''),
])

s = open(PLAN, encoding='utf-8').read()
assert '### Minors fixed' not in s
s = s.rstrip('\n') + '''

### Minors fixed (2026-11-14)

At the user's request, nine of the review's minors were fixed in a second
test-first pass (each RED shown, each fix with a mutant killed):

- the pool's size is `SEKISHO_DATABASE_MAX_CONNECTIONS` (default 20), and
  every connection carries 60 s idle-transaction and 30 s lock limits
  (`StoreOptions`, `CONNECTION_LIMITS`; migrations run without the lock
  limit) (D128);
- an admin's suspension holds against the key's owner:
  `env_keys.suspended_by_admin`, migration 0007,
  `Store::set_suspended_by_owner` answers 409 (D129);
- a setup link is held from check to use (`Store::claim_setup_link`,
  `SetupClaim::use_up`), so Dex keeps the password of the submission told it
  worked; disabling and offboarding delete unused links (D130);
- a reused code ends the session it issued, even one still being issued
  (`auth_codes.session_id` and `reused_at`, `Store::record_code_session`)
  (D131);
- the metadata is also at the path-inserted URL of RFC 8414 section 3.1
  (D132);
- a bootstrap try while one is checked is answered 429 at once, with
  `Retry-After: 1`; the lock is `AuthState::bootstrap_check`, one per
  replica (D133);
- `AuthCache::reload` keeps users read on demand after it began
  (`begin_reload`, `finish_reload`);
- identity providers' groups are stored sorted and once each, so a
  reordering announces nothing;
- sign-in records past use are purged after a week, hourly, in the sign-in
  upkeep (`Store::purge_sign_in_records`, `SIGN_IN_RECORDS_KEPT`) (D134).

Left for later: two sign-ins finishing out of order (plan 8), and an
upgrade note for migration 0005 (plan 7's release notes).
'''
open(PLAN, 'w', encoding='utf-8', newline='\n').write(s)

s = open(TSV, encoding='utf-8').read()
for key in ['D128', 'D129', 'D130', 'D131', 'D132', 'D133', 'D134']:
    assert '\n' + key + '\t' not in s, key
s = s.rstrip('\n') + '\n' + ''.join([
    "D128\tThe database pool's size is SEKISHO_DATABASE_MAX_CONNECTIONS (default 20), and every connection "
    "ends a transaction idle for 60 s and a lock waited on for 30 s (our call)\tSEKISHO_DATABASE_MAX_CONNECTIONS\tdesign plan2\n",
    "D129\tAn admin's suspension holds against the key's owner: only an admin resumes it (our call)\t"
    "admin's suspension holds\tdesign plan2\n",
    "D130\tA setup link is held from check to use, and disabling an account deletes its unused links (our call)\t"
    "held from check to use\tdesign plan2\n",
    "D131\tA reused authorisation code ends the session it issued, even one still being issued (our call)\t"
    "reused code ends the session\tdesign plan2\n",
    "D132\tAuthorisation-server metadata also at RFC 8414's path-inserted URL when SEKISHO_PUBLIC_URL has a path (our call)\t"
    "path-inserted\tdesign plan2\n",
    "D133\tOne bootstrap token is checked at a time per replica; a try meanwhile is answered 429 at once (our call)\t"
    "answered 429\tdesign plan2\n",
    "D134\tEnded and idle sessions and used or expired setup links are purged after a week, hourly (our call)\t"
    "purged after a week\tdesign plan2\n",
])
open(TSV, 'w', encoding='utf-8', newline='\n').write(s)
print('recorded')
