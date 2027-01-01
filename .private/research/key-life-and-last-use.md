# How long keys last, when they were used, and keys without access (research, 2027-01-01)

For issues #69 and #70 (D405 to D409). Done by two Opus subagents at high
effort: one read ACH at `9f72ecb` and Obot at `ad06e3400`, the other the
standards and vendors, all on 2027-01-01. Nothing was run. What no source
states is marked *(ours)*.

## ACH and Obot

| | ACH | Obot |
|---|---|---|
| Admin limit on a key's life | None; only a limit on the number of keys | None |
| A key's end | Optional, "Never" preselected (`internal/platformapi/envkeys/handler.go:557`) | Optional; keys made by `obot login` 7 days |
| Last use | Written every 5 min at most, in the statement that checks the key (`internal/db/ek_resolve.go:42`) | Every minute at most, in the transaction that checks the key (`pkg/gateway/client/apikey.go:513`) |
| If that write fails | The request is refused | The request is refused |
| Access lost, then back | The same key works again (`internal/forwarder/precheck/check.go:91`) | The same; an agent's key doesn't depend on its maker |
| Revoked after some time without access | No | No |
| Unused keys removed | No | No |

ACH's closest precedent is its exchange keys, revoked at once when a
`KeyGrant` no longer covers them. ACH never takes a failed lookup for lost
access.

## Standards

- **NIST SP 800-63B-4** doesn't cover API keys; SP 800-63-4 says it leaves
  out machine-to-machine authentication. By analogy, section 4.5 wants
  authenticators invalidated promptly when eligibility ends. No day count.
- **NIST SP 800-53 5.2.0**: AC-2(3) tells ownerless accounts from unused
  ones and leaves the periods to the organisation.
- **OWASP**: the NHI Top 10 2025 warns against secrets with a far-off end or
  none (NHI7) and against orphaned identities (NHI1); the Secrets Management
  cheat sheet wants a record of the last use. No day counts.
- **Unused accounts**: CIS Controls 8.1 (5.3) 45 days (read in a secondary
  source), PCI DSS 4.0.1 (8.2.6) 90 days.

## Vendors: the limit on a key's life

| Vendor | Default | Keys that exist |
|---|---|---|
| [GitHub](https://docs.github.com/en/enterprise-cloud@latest/admin/enforcing-policies/enforcing-policies-for-your-enterprise/enforcing-policies-for-personal-access-tokens-in-your-enterprise), fine-grained tokens | 366 days | Blocked from the organisation, not revoked |
| [GitLab](https://docs.gitlab.com/administration/settings/account_and_limit_settings/) | 365 days, when an end is required | Revoked after 3 hours |
| [Azure DevOps](https://learn.microsoft.com/en-us/azure/devops/organizations/accounts/manage-pats-with-policies-for-administrators) | Off | Valid to their own end |
| [Google Cloud](https://cloud.google.com/resource-manager/docs/organization-policy/restricting-service-accounts) | Never expire | Unaffected |
| [npm](https://github.blog/changelog/2025-09-29-strengthening-npm-security-important-changes-to-authentication-and-token-management/) | 7 days, 90 at most | Kept their dates |

Shortening to the change plus the limit is between GitLab's way and Azure's
*(ours)*. Google warns that an expiry can cause an outage: hence the notice of
a whole limit, and the docs sending CI to an agent's key.

## Vendors: last use, and access lost

- GitLab wrote the last use every 24 hours, then
  [every 10 minutes](https://gitlab.com/gitlab-org/gitlab/-/issues/410168),
  because a day hides how a stolen token is used.
- [AWS](https://docs.aws.amazon.com/IAM/latest/APIReference/API_AccessKeyLastUsed.html)
  says that no date can also mean "before tracking began".
- No vendor was found that documents "without access for N days, then revoked
  for good". The nearest number is the 30 days to undo a deletion at
  [Entra](https://learn.microsoft.com/en-us/entra/fundamentals/users-restore)
  and [Google](https://cloud.google.com/iam/docs/service-accounts-delete-undelete).
  The 7 days are ours: an agent's key lasts 90 days at most, and the key
  doesn't work meanwhile.
