"""Final review fixes into the docs: D124 (the user's: identity providers'
groups named by connector) and our calls D125-D127."""

DESIGN = '.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md'
PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
COMPARISON = '.private/comparison.md'
README = 'README.md'
TSV = '.claude/skills/auditing-sekisho-docs/decisions.tsv'
E2E_DEX = 'e2e/dex.yaml'


def edit(path, pairs):
    s = open(path, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old[:70])
        s = s.replace(old, new)
    open(path, 'w', encoding='utf-8', newline='\n').write(s)


edit(README, [
    ('''- **Sign-in** with local accounts, GitHub, GitLab, Google, Microsoft Entra,
  LDAP and Active Directory, or any OIDC provider. Several can be on at once.
  There is no SAML: Dex can't refresh a SAML sign-in, so identity providers
  connect through OIDC, which they all offer. Offboarding a person ends their sessions, revokes their keys and hands
  what they own to a new owner, in one step.''',
     '''- **Sign-in** with local accounts, GitHub, GitLab, Google, Microsoft Entra,
  LDAP and Active Directory, or any OIDC provider. Several can be on at once.
  There is no SAML: Dex can't refresh a SAML sign-in, so identity providers
  connect through OIDC, which they all offer. An identity provider's groups
  are named after its connector, such as `github/acme:platform`, so they
  never mix with Sekisho's own groups or another provider's; environments'
  access groups and `SEKISHO_ADMIN_GROUPS` name them that way. Offboarding a
  person ends their sessions, revokes their keys and hands what they own to a
  new owner, in one step.'''),
])

edit(DESIGN, [
    ('''  plus the Sekisho groups they're in. Sekisho group names follow the rules
  for environment names, so they can't look like a GitHub team
  (`org:team`).''',
     '''  plus the Sekisho groups they're in. Sekisho group names follow the rules
  for environment names, so they can't look like a GitHub team
  (`org:team`).
- **An identity provider's groups are named after its connector (decided,
  2026-11-14, after plan 2's independent review):** `github/acme:platform`,
  `gitlab/acme/ops`, that is `<connector>/<group>`. Neither a connector's ID
  nor a Sekisho group's name holds a `/`, so an identity provider's group can
  never stand in for a Sekisho group, or for another connector's group of
  the same name. Before, anyone able to create a GitLab or GitHub group named
  after an admin group became an admin through a connector with no group
  allow-list. Environments' access groups and `SEKISHO_ADMIN_GROUPS` name a
  Sekisho group or `<connector>/<group>`; anything else is refused. Obot
  prefixes each auth provider's groups the same way and refuses groups
  outside the prefix (`pkg/auth/group.go` at `8443600ab`); ACH matches bare
  group names from any connector (`sso_admin.go` at `f3e9348`).'''),
    ('''    under a row lock, on a task the client can't cancel, as ACH learned to.
    Dex refusing it ends every session of the user; Dex unreachable answers
    503 and the session stays.''',
     '''    under a row lock, on a task the client can't cancel, as ACH learned to.
    Dex refusing it ends every session of the user; Dex unreachable answers
    503 and the session stays.
  - **Lost answers and lock order (our calls, 2026-11-14, after plan 2's
    independent review).** Dex may rotate its token and then lose the answer
    (a dropped connection, or Sekisho's 10 s wait running out), and later
    refuse the old token. So Sekisho asks again at once with the same token:
    within Dex's reuse interval Dex hands back the token it rotated to,
    without asking the identity provider. Sekisho's Dex runs with
    `reuseInterval: 30s` (Dex's default is off), longer than the wait; Dex's
    refresh tokens never leave Sekisho, so the longer window gives nothing
    away. A refresh holds its session's row while Dex answers, and
    disabling, offboarding and refusals lock the person's row before their
    sessions, so a refresh stores what Dex said about the person only after
    letting its session go; a refusal recorded meanwhile stands, since it
    came from a later check at Dex.'''),
    ('''    `invalid` (section 9.5) until they sign in again. Every connector
    Sekisho offers asks the identity provider again at a refresh (SAML's
    couldn't, which is why release 1 has none).''',
     '''    `invalid` (section 9.5) until they sign in again. Every connector
    Sekisho offers asks the identity provider again at a refresh (SAML's
    couldn't, which is why release 1 has none). Deleting a connector treats
    the people who signed in through it as refused there: their sessions end
    and their keys are `invalid` until they sign in another way (our call,
    2026-11-14).'''),
    ('''- No SAML in release 1 (2026-11-14; 9.1, after plan 2's end-to-end work):
  Dex v2.46.1 issues no refresh token for a SAML sign-in, so it could never
  be checked again; identity providers connect through OIDC instead.''',
     '''- No SAML in release 1 (2026-11-14; 9.1, after plan 2's end-to-end work):
  Dex v2.46.1 issues no refresh token for a SAML sign-in, so it could never
  be checked again; identity providers connect through OIDC instead.
- Identity providers' groups are named `<connector>/<group>` (2026-11-14;
  9.1, after plan 2's independent review), such as `github/acme:platform`,
  so they can't collide with Sekisho's groups or another connector's;
  access groups and `SEKISHO_ADMIN_GROUPS` name them that way, as in Obot.'''),
    ('''  - OAuth details: 60 s codes with PKCE `S256`, 10-minute device codes,
    the pre-registered `sekisho-cli` client with loopback redirects.''',
     '''  - OAuth details: 60 s codes with PKCE `S256`, 10-minute device codes,
    the pre-registered `sekisho-cli` client with loopback redirects.
- After plan 2's independent review (2026-11-14; 9.1):
  - a refresh stores what Dex said about the person only after letting its
    session go, and a refusal recorded meanwhile stands;
  - a Dex answer lost after the rotation is asked for again at once, and
    Sekisho's Dex runs with `reuseInterval: 30s`;
  - deleting a connector treats its people as refused there.'''),
])

edit(COMPARISON, [
    ('''all through Dex, with no registration; no SAML (Dex can't refresh it), as in Obot. SCIM in release 2 |''',
     '''all through Dex, with no registration; no SAML (Dex can't refresh it), as in Obot. Identity providers' groups named by connector (`github/acme:platform`), as in Obot; ACH matches bare names. SCIM in release 2 |'''),
])

edit(PLAN, [
    ('''  root's) and `admin_groups` (any group name, such as GitHub's `org:team`).''',
     '''  root's) and `admin_groups` (any group name, such as GitHub's `org:team`;
  since the final review, a Sekisho group or `<connector>/<group>`: D124).'''),
])
s = open(PLAN, encoding='utf-8').read()
assert '## Final review' not in s
s = s.rstrip('\n') + '''

## Final review (2026-11-14)

An independent review of the whole plan (`dedc2cd..fcc8077`, fresh context,
Opus) found one Critical and two Important; one Minor was re-graded
Important. Fixed test first, each RED shown:

- **Critical: a refresh deadlocked with disabling, offboarding, deleting a
  local account or a refusal.** The refresh held its session's row while it
  stored Dex's answer through `Store::sign_in`, which locks the person's
  row; the others lock the person's row, then the sessions. PostgreSQL saw
  no cycle (the session's holder waited in the application), so both hung
  for good and drained the pool. Now `revalidate_session` hands back the
  lock and Dex's identity; the handler rotates and commits, then
  `revalidate::record` stores the identity through
  `Store::confirm_identity` (by user ID, on its own task), which never
  clears a refusal recorded meanwhile (our call D127). Four race tests
  (`*_mid_refresh_*`) hung before and pass after.
- **Important: a Dex answer lost after the rotation became a refusal.** A
  timeout or a dropped connection after Dex had rotated its token left
  Sekisho with the old one, which Dex later refused, ending every session
  and making keys invalid. Now an unreachable answer is asked for again at
  once with the same token, and Sekisho's Dex runs with
  `reuseInterval: 30s` (D125, our call; `e2e/dex.yaml`). `FakeDex` gained
  `reuse_interval` and `lose_refresh_answers`.
- **Important: identity providers' groups shared one namespace with
  Sekisho's (D124, decided by the user).** They are stored as
  `<connector>/<group>` (`sekisho_core::access::idp_group`); access groups
  and `SEKISHO_ADMIN_GROUPS` must name a Sekisho group or one of those
  (`is_group_reference`). Every fixture that relied on a GitHub group
  matching a bare access group now names `github/eng`.
- **Important (re-graded from Minor): deleting a connector left its
  people's keys working until the daily check.** `Store::connector_deleted`
  now treats them as refused there (D126, our call).
'''
open(PLAN, 'w', encoding='utf-8', newline='\n').write(s)

edit(E2E_DEX, [
    ('''expiry:
  refreshTokens:
    reuseInterval: 3s''',
     '''expiry:
  refreshTokens:
    # Longer than Sekisho's 10 s wait for Dex, so a refresh whose answer was
    # lost can be asked for again and get the rotated token back.
    reuseInterval: 30s'''),
])

s = open(TSV, encoding='utf-8').read()
for key in ['D124', 'D125', 'D126', 'D127']:
    assert '\n' + key + '\t' not in s, key
s = s.rstrip('\n') + '\n' + ''.join([
    "D124\tIdentity providers' groups are named <connector>/<group>, such as github/acme:platform; access "
    "groups and SEKISHO_ADMIN_GROUPS name a Sekisho group or one of those (decided 2026-11-14)\t"
    "<connector>/<group>\tdesign plan2 README comparison\n",
    "D125\tA Dex answer lost after the rotation is asked for again at once, and Sekisho's Dex runs with "
    "reuseInterval: 30s (our call)\treuseInterval: 30 ?s\tdesign plan2\n",
    "D126\tDeleting a connector treats the people who signed in through it as refused there: sessions end, "
    "keys invalid until they sign in another way (our call)\tdeleting a connector\tdesign plan2\n",
    "D127\tA refresh stores what Dex said about the person only after letting its session go; a refusal "
    "recorded meanwhile stands (our call)\trefusal recorded meanwhile stands\tdesign plan2\n",
])
open(TSV, 'w', encoding='utf-8', newline='\n').write(s)
print('recorded')
