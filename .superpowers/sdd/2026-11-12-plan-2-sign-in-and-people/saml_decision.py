"""The user's decision (2026-11-14, D123): release 1 offers no SAML; identity
providers connect through OIDC. Into the design, section 14, the plan, the
comparison, the README and decisions.tsv."""

DESIGN = '.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md'
PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'
COMPARISON = '.private/comparison.md'
README = 'README.md'
TSV = '.claude/skills/auditing-sekisho-docs/decisions.tsv'


def edit(path, pairs):
    s = open(path, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old)
        s = s.replace(old, new)
    open(path, 'w', encoding='utf-8', newline='\n').write(s)


edit(DESIGN, [
    ('''    IDP["External identity providers<br/>GitHub, Google, Entra, LDAP, SAML, OIDC"]''',
     '''    IDP["External identity providers<br/>GitHub, Google, Entra, LDAP, OIDC"]'''),
    ('''  - **GitHub, GitLab, Google, Microsoft Entra, LDAP and Active Directory,
    SAML, and any OIDC provider** (Okta, Keycloak, Auth0 and others).''',
     '''  - **GitHub, GitLab, Google, Microsoft Entra, LDAP and Active Directory,
    and any OIDC provider** (Okta, Keycloak, Auth0 and others).
  - **No SAML in release 1 (decided, 2026-11-14, after plan 2's end-to-end
    work).** Dex v2.46.1 gives a sign-in no refresh token when its connector
    can't refresh, and its SAML connector can't, so a SAML sign-in could
    never be checked again at the identity provider; Sekisho, which
    re-checks every refresh at Dex, refuses it. Identity providers connect
    through OIDC instead: every major one (Entra, Okta, OneLogin, Google,
    Keycloak, ADFS) offers it. Obot has no SAML either; ACH lets SAML users
    in and ends their sessions at the first refresh.'''),
    ('''- **Groups:** groups for GitHub, LDAP, SAML and OIDC users come from Dex's''',
     '''- **Groups:** groups for GitHub, LDAP and OIDC users come from Dex's'''),
    ('''    `invalid` (section 9.5) until they sign in again. SAML users are checked
    against Dex's cached identity only, since Dex's SAML connector can't ask
    the identity provider again.''',
     '''    `invalid` (section 9.5) until they sign in again. Every connector
    Sekisho offers asks the identity provider again at a refresh (SAML's
    couldn't, which is why release 1 has none).'''),
    ('''- Local account passwords (2026-11-14; 9.1, following NIST SP 800-63B-4):''',
     '''- No SAML in release 1 (2026-11-14; 9.1, after plan 2's end-to-end work):
  Dex v2.46.1 issues no refresh token for a SAML sign-in, so it could never
  be checked again; identity providers connect through OIDC instead.
- Local account passwords (2026-11-14; 9.1, following NIST SP 800-63B-4):'''),
])

edit(PLAN, [
    ('''  `microsoft`, `ldap`, `saml`, `oidc`. The CLI's client ID is `sekisho-cli`;''',
     '''  `microsoft`, `ldap`, `oidc` (no `saml`: D123, decided 2026-11-14 in Task 10). The CLI's client ID is `sekisho-cli`;'''),
])

edit(COMPARISON, [
    ('''| Sign-in | Local accounts plus GitHub, GitLab, Google, Entra, LDAP, SAML and any OIDC provider, all through Dex, with no registration. SCIM in release 2 |''',
     '''| Sign-in | Local accounts plus GitHub, GitLab, Google, Entra, LDAP and any OIDC provider, all through Dex, with no registration; no SAML (Dex can't refresh it), as in Obot. SCIM in release 2 |'''),
])

edit(README, [
    ('''- **Sign-in** with local accounts, GitHub, GitLab, Google, Microsoft Entra,
  LDAP and Active Directory, SAML or any OIDC provider. Several can be on at
  once.''',
     '''- **Sign-in** with local accounts, GitHub, GitLab, Google, Microsoft Entra,
  LDAP and Active Directory, or any OIDC provider. Several can be on at once.
  There is no SAML: Dex can't refresh a SAML sign-in, so identity providers
  connect through OIDC, which they all offer.'''),
])

s = open(TSV, encoding='utf-8').read()
assert '\nD123\t' not in s
s = s.rstrip('\n') + '\n' + (
    "D123\tNo SAML in release 1: Dex v2.46.1 gives a SAML sign-in no refresh token, so identity providers "
    "connect through OIDC (decided 2026-11-14)\tno SAML\tdesign plan2 README comparison\n")
open(TSV, 'w', encoding='utf-8', newline='\n').write(s)
print('recorded')
