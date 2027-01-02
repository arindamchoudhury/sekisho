# Audit records

Sekisho keeps a record of the requests it refuses, and why, and of
[sign-ins, sessions and connected accounts](#sign-ins-sessions-and-accounts),
and of [changes](#changes): to people, keys, agents, budgets and how people
sign in, and to providers, models, environments, catalogs and settings.
Not every refusal is recorded: [What isn't recorded](#what-isnt-recorded)
lists those that aren't. Each model call it lets through is recorded too, in
another form ([Model calls](#model-calls)), and so is each call to an MCP
server's tool or to an agent ([MCP and agent calls](#mcp-and-agent-calls)).
The records are stored in PostgreSQL. You read them [through the
API](#reading-and-exporting) and save them [as files](#exports), also with
`sekisho audit export`; there is no page for them yet. Sekisho [deletes them
when they are old enough](#how-long-records-are-kept).

No record, and no `audit` line in the server's log, holds a token, a key's
secret, a cookie, a prompt, an answer, or a tool's arguments or result. agentgateway's
log is its own: at its `TRACE` level it writes whole requests, query
included, so a token can appear there. A record can't be changed or deleted
in place: its tables are append-only, and the database refuses `UPDATE`,
`DELETE` and `TRUNCATE` on them. The only way a record leaves is with its
whole month.

## What is recorded

| Event | Recorded when | `reason` |
|---|---|---|
| `auth.refused` | A credential doesn't authenticate, or a model, MCP or agent request has none. Also an A2A request that spells a JSON key in another way (`respelled_key`) | `no_credential`, `malformed_credential`, `unknown_key`, `revoked`, `expired`, `suspended`, `invalid`, `invalid_token`, `token_expired`, `session_ended`, `user_disabled`, `invalid_client`, `invalid_grant`, `respelled_key`, `unavailable` |
| `access.refused` | A caller whose credential passed is refused; also a request refused for what it is or asks for, whoever sends it (`bad_origin`, `not_found`, `invalid_target`, `unauthorized_client`) | `wrong_environment`, `no_access`, `delegation_refused`, `not_admin`, `forbidden`, `bad_origin`, `not_found`, `server_quarantined`, `tool_not_granted`, `model_not_found`, `model_not_allowed`, `api_not_served`, `respelled_key`, `second_model_not_allowed`, `second_model_hidden`, `unreadable_fields`, `budget_exhausted`, `key_limits`, `limits_too_large`, `agent_tools_too_many`, `wrong_person`, `invalid_target`, `unauthorized_client`, `not_json`, `batch`, `duplicate_key`, `method_not_allowed`, `push_notifications`, `list_tasks`, `too_large`, `invalid_request`, `unavailable` |
| `token.refresh_refused` | A refresh token is refused | `session_expired`, `session_ended`, `refresh_reused`, `invalid_grant`, `invalid_target`, `idp_refused`, `user_disabled`, `no_access`, `unavailable` |
| `token.exchange_refused` | An exchange for a token [for an MCP endpoint](people-and-sign-in.md#a-token-for-one-mcp-endpoint) or [for an agent](people-and-sign-in.md#a-token-for-an-agent) is refused | `invalid_token`, `token_expired`, `session_ended`, `user_disabled`, `no_access`, `delegation_refused`, `invalid_target` |
| `mcp.scope_beyond_cap` | A call to an MCP server needs more than its [scope cap](mcp.md#scope-caps) allows | `scope_beyond_cap` |
| `agent.call_ended` | A call to an agent that was let through ends ([MCP and agent calls](#mcp-and-agent-calls)) | |
| `tool_probe.failed` | A [probe](agents.md#what-an-agent-may-call) of an MCP server's tools fails. It names the server, and one word says why: `sign_in`, `unreachable`, `too_many_pages`, `too_many_tools`, `unreadable`, `invalid_header`, `not_kept` or `entry_unreadable` | |
| `audit.viewed` | An admin, an auditor or an [audit key](#audit-keys) [reads records](#who-reads-what), with what they asked for; not when a person reads only their own | |
| `audit.exported` | An [export](#exports) ends, with what was asked for, how much was sent and its SHA-256 | |
| `audit.started` | A `serve` replica starts, with its version and an ID for this run | |
| `audit.records_lost` | Records were lost ([below](#when-records-are-lost)), with how many | |
| `audit.retention_applied` | Sekisho deletes [records that are old enough](#how-long-records-are-kept): one record for each month of a table, with the month and the days that were set, and one for the daily totals, with the day before which they went, the days and how many rows. It is saved with the deletion, or neither is. The target is the table | |

The reasons are the ones the answers carry, where the answer names one
([When the gateway says no](gateway.md#when-the-gateway-says-no)). Some
cover more than their name says:

- `no_credential`: no `Authorization` header. Sekisho reads no other, so a
  key sent only as `x-api-key` or `x-goog-api-key` is recorded this way.
- `wrong_person`: an `mcp-session-id` that isn't this person's, whether it
  is another person's or one that was made up.
- `invalid_request`: two `mcp-session-id` headers, or an MCP request that
  could be read two ways or not whole ([gateway](gateway.md#when-a-server-says-no)).
- `server_quarantined`: the MCP server or the agent asked for is
  [quarantined](catalogs.md#quarantine), or the environment gets it only
  through quarantined toolkits. The caller is answered as for one that isn't
  there. The record names neither the server nor the agent; its reason says
  only that a quarantine was why. Also recorded when a quarantine cuts a
  running call, or a stream that went to all the environment's MCP servers. A
  call to an MCP server's tool, prompt, resource, skill or task is recorded
  when it is answered with an HTTP error status, normally the gateway refusing
  it, and when the server answers it in the moment before the gateway has
  taken the quarantine, which Sekisho cuts, unless the quarantine is lifted
  before that answer comes.
- `tool_not_granted`: a call to a tool of an MCP server the caller can use,
  when the tool itself is left out by their key's
  [limits](environments-and-keys.md#narrower-keys), by an agent's
  [grants](agents.md#what-an-agent-may-call) or by the environment's list of
  tools. The gateway refuses it, as a tool that isn't there. The refusal
  doesn't name the tool; the [record of the call](#mcp-and-agent-calls), which
  has the same request ID, does.

A refusal can come after the request was let through: a key revoked, a
session ended or access to the environment lost while an answer is streaming
cuts the stream, and that is recorded too. Lost access is `no_access` for a
signed-in person, `invalid` for a key and `delegation_refused` for a
[token for an agent](people-and-sign-in.md#a-token-for-an-agent).

## Sign-ins, sessions and accounts

These are recorded whether they succeed or fail.

| Event | Recorded when | `reason` |
|---|---|---|
| `auth.succeeded` | A person signs in, in the browser or for a device or to connect an account. It holds the connector, the flow (`code`, `device` or `connect`) and the client's ID | |
| `auth.failed` | A sign-in fails after Sekisho sent the person to Dex, or a device's code is refused. It holds the flow and the client's ID, where they are known | `idp_refused`, `user_disabled`, `unknown_account`, `other_browser`, `expired`, `denied`, `unavailable` |
| `session.opened` | A session starts: a sign-in's code, or a device's, is exchanged for tokens. It holds the session, the client's ID and the MCP endpoint the session is for, if it is for one | |
| `session.ended` | A session ends. It holds the session and the client's ID | `revoked`, `disabled`, `offboarded`, `password_reset`, `connector_deleted`, `idp_refused`, `absolute_limit`, `reused`, `code_reused` |
| `token.delegated_issued` | A person gets a [token for an agent](people-and-sign-in.md#a-token-for-an-agent). It holds the token's `jti`, the session, the environment and when the token ends | |
| `account.client_registered` | An MCP client registers itself. It holds the name it gave and its redirect URLs | |
| `account.client_approved` | A person approves an MCP client for an environment. It holds how the client is known to Sekisho (`cli`, `tool`, `metadata_document` or `registered`) and where it is sent back to | |
| `account.client_denied` | An MCP client isn't approved. It holds the same, where it is known | `denied`, `cancelled`, `no_access`, `other_browser`, `expired`, `not_found` |
| `account.connected` | A person connects their account at an [MCP server](mcp.md). It holds the server, its URL, the scopes granted and whether it replaced a connection | |
| `account.connect_refused` | A person can't connect one. It holds the server and its URL, where they are known | `not_found`, `not_needed`, `expired`, `other_browser`, `wrong_person`, `scope_beyond_cap`, `no_oauth_client`, `server_failed`, `wrong_issuer`, `server_refused`, `superseded` |
| `account.disconnected` | A connected account is removed. It holds the server, its URL, the scopes and the connection's ID | `by_person`, `disabled`, `offboarded`, `idp_refused`, `connector_deleted`, `source_removed`, `client_removed`, `cap_changed`, `server_moved`, `no_environment` |

**Who did it, and whom it is about.** A record says who acted: the person, the
admin, `system` where Sekisho acts by itself (a session whose time is up, a
scheduled catalog sync, the deletion of old records), or `anonymous`. It also has a target. For
`session.ended`, `account.connected`, `account.connect_refused` and
`account.disconnected` that is the person whose session or account it is. So
when an admin offboards someone, the actor is the admin, the credential is the
admin's session, and the target is the person who left. For the
`account.client_…` events the target is the client.

Why a sign-in failed (`auth.failed`):

- `idp_refused`: Dex answered with a refusal, or didn't take the code it had
  given. [A wrong password isn't one](#what-isnt-recorded).
- `user_disabled`: the person proved who they are, and is disabled. The
  record names them.
- `unknown_account`: Dex signed in a local account that Sekisho doesn't have.
- `other_browser`: the answer came back in a browser that didn't start the
  sign-in.
- `expired`: the sign-in had run out or was already used, or the device code
  isn't one that is waiting.
- `denied`: the person chose *Deny* for a device. Nobody is signed in on that
  page, so the record names nobody.
- `unavailable`: Dex couldn't be reached, or failed.

Why an MCP client isn't approved (`account.client_denied`), where the word
doesn't say it: `not_found` is a client that was deleted, or whose [metadata
document](mcp.md#a-client-id-metadata-document) Sekisho stopped accepting, while its
person was signing in. The record names the person, and the client by its ID
alone.

Why a session ended (`session.ended`):

- `revoked`: its person signed out, or one of its tokens was sent to
  [`/oauth/revoke`](people-and-sign-in.md#tokens).
- `disabled`, `offboarded`, `password_reset`, `connector_deleted`: an admin
  did that.
- `idp_refused`: the identity provider no longer vouches for the person.
- `absolute_limit`: [its time was
  up](people-and-sign-in.md#how-long-a-session-lasts); the record says when
  (`expired_at`). Sekisho looks once a minute, so the record can be a little
  later than the end.
- `reused`, `code_reused`: a refresh token, or a sign-in's code, was used
  twice, so someone may have stolen it. The actor is `system`, because
  Sekisho can't tell who sent it; the address is that of the request that
  ended the session, which may be the person's own.
- `idle`: nobody had used it for 30 days. Found in records from before
  sessions had a limit.

Why an account can't be connected (`account.connect_refused`), where the word
doesn't say it: `wrong_person` is a link that someone else opened, and the
record names both; `server_failed` is a server whose sign-in Sekisho can't
use, and what the server answered isn't kept; `wrong_issuer` is an answer that
didn't come from the server's authorization server; `superseded` is a sign-in
that a newer one overtook.

Why a connected account was removed (`account.disconnected`): `by_person` is
the person's own doing. `cap_changed` means that the server's
[scope cap](mcp.md#scope-caps) changed, `server_moved` that its URL did, and
`no_environment` that no environment has the server any more. Refreshing a
connection's token isn't recorded.

Losing access to an environment doesn't remove a person's connections, so there
is no record of it here. Sekisho then
[refuses their requests there](mcp.md#connecting-your-accounts), but keeps the account
and its tokens. Disabling or offboarding the person does remove them.

## Changes

A change to a person, a group, a key, an audit key, an agent, a budget or how
people sign in is a record, whoever made it: an admin, someone who holds Manage on an agent,
or a person with their own keys. So is a change to
[a provider, a model, an environment, a catalog or a
setting](#providers-environments-catalogs-and-settings), whether an admin made
it or a catalog sync.

| Event | Recorded when | What `details` holds |
|---|---|---|
| `user.admin_granted`, `user.admin_revoked` | A person gets or loses the admin mark | `via`: `api`, `setup` (the [first admin](people-and-sign-in.md#the-first-admin)) or `setup_link` (a link from `sekisho admin-link`) |
| `user.auditor_granted`, `user.auditor_revoked` | A person gets or loses the [auditor mark](people-and-sign-in.md#admins-and-auditors) | |
| `user.disabled`, `user.enabled` | A person is disabled or enabled | |
| `user.updated` | The identity provider sends other groups or another email than Sekisho has, at a sign-in or when Sekisho checks a session. The first sign-in is recorded if it brings groups | The groups added and removed |
| `user.offboarded` | A person is [offboarded](people-and-sign-in.md#offboarding) | The new owner, how many environments, entries, sources, keys and sessions it touched, and how many active [audit keys](#audit-keys) they had made (`audit_keys_made`), which go on. `after` lists what was handed over |
| `group.created`, `group.deleted` | A Sekisho group is made or deleted | |
| `group.members_changed` | Someone joins or leaves a group; one record per person. Deleting a group records each member it had | The group, and `joined` or `left` |
| `local_account.created` | A local account is made: by an admin, by `sekisho admin-link` or as the first admin | |
| `local_account.password_reset` | An admin resets a password | When the new link expires |
| `local_account.password_set` | A setup link is used to set a password. The actor is `anonymous`: whoever has the link can use it. [Two records](#when-records-are-lost), the second with the reason `unavailable` or `superseded` if the password wasn't set | |
| `local_account.admin_link_created` | `sekisho admin-link` makes a link | When the link expires |
| `local_account.deleted` | An admin deletes a local account's password. `user.disabled` is there too, unless the person was disabled already | |
| `key.created`, `key.suspended`, `key.resumed`, `key.revoked` | A person's [key](environments-and-keys.md) changes. Offboarding records each key it revokes, with the reason `offboarded`, and Sekisho itself each one it revokes after [7 days without access](environments-and-keys.md#keys-without-access), with the reason `no_access` | The key's ID and name; whether it may use personal connections; for a suspension, whether an admin made it |
| `audit_key.created`, `audit_key.revoked` | An admin makes or revokes an [audit key](#audit-keys) | The key's ID, and when it expires |
| `agent.created`, `agent.updated`, `agent.disabled`, `agent.enabled`, `agent.linked`, `agent.unlinked` | An [agent](agents.md) changes: its description, or the A2A entry that is its address | |
| `agent_access.granted`, `agent_access.taken` | A person or a group gets or loses a level on an agent | The level, and the person or group |
| `agent_key.created`, `agent_key.suspended`, `agent_key.resumed`, `agent_key.revoked`, `agent_key.rotated` | An agent's key changes. A rotation is one record. A key that Sekisho revokes itself has the reason `no_access` (after [7 days without access](environments-and-keys.md#keys-without-access)) or `offboarded` (the person who made it was offboarded) | As for a person's key, with the person who made it. For a rotation, also the key replaced, who made that one and when it ends |
| `tool_grant.requested`, `tool_grant.approved`, `tool_grant.refused`, `tool_grant.revoked` | A [tool for an agent](agents.md#what-an-agent-may-call) is asked for or decided; one record per tool | The grant's ID, the entry, the tool, and who asked |
| `tool_grant.stale` | What was approved has changed, so the approval no longer counts; one record per grant | The same |
| `tool_grant.carried_over` | After an [upgrade](running.md#agents-tool-grants-after-the-upgrade), an approval was moved to the digest of the whole definition of the same tool; one record per grant, once | The same; before and after hold the two digests |
| `tool.first_seen_read_only` | Sekisho finds tools that a server says are read-only, and that it hadn't seen before; one record per check of a server | The entry, the tools and how many |
| `budget.created`, `budget.deleted` | A [budget](budgets-and-spend.md) is made or deleted | |
| `agent_budget.created`, `agent_budget.deleted` | The same for a budget on an agent | |
| `connector.created`, `connector.updated`, `connector.deleted` | An [identity provider](people-and-sign-in.md#identity-providers) is set or deleted | For an update, `config_replaced`; for a deletion that found the connector gone at Dex, `already_gone`, `people` and `sessions` |
| `signing_key.rotated` | Sekisho makes a new key to sign session tokens with, by itself (`system`) or because an admin asks | |

**Whom it is about.** A record has who did it as its actor, and as its target
whom or what the change is about:

- For a person, their account, or whether they are in a group: the person.
- For a person's key: **the person who owns the key**, whoever changed it. So
  when an admin revokes someone's key, the actor is the admin and the target is
  the key's owner. The key is in `details`, and the record's environment is the
  key's.
- For an audit key: the key itself (`audit_key`), with its name. It is nobody's,
  so whoever made it is only the actor.
- For an agent, its levels, its keys and its grants, or an agent joining or
  leaving a group: the agent.
- For a group made or deleted, a budget, a connector or a signing key: itself.
- For a tool first seen: the MCP server.
- For everything [below](#providers-environments-catalogs-and-settings): the
  thing itself. A catalog entry's name is its path, such as
  `mcp-servers/tools/github`.

**Before and after.** `before` and `after` hold what the change is about as it
was and as it is: what was made has only `after`, what is gone only `before`.
They hold what decides access, such as a person's admin and auditor marks and their identity
provider's groups, a key's expiry and [limits](environments-and-keys.md#narrower-keys),
or a budget's limit and window. They never hold a password, a key's secret or
its hash, a link, a client secret or any of a connector's `config`, and they
leave out when something was last used and what was spent. A group shows how
many are in it, not who. A long list is cut, with a note of how many were left
out; a person's identity provider groups, and the access groups in
`environment.access_changed`, are cut only past about 14 KB, which is
a few hundred groups. A state over 16 KiB is replaced by its size. Some records
have neither,
because `details` says it all: joining a group, getting a level, what
happens to a local account's password and links, a quarantine and its lifting,
and a catalog sync.

**Connectors.** They live at Dex, so a connector's record is written once Dex
has taken the change, or [may have](#when-records-are-lost), through the queue.
`before` is
what Dex had, so Sekisho asks Dex first, and changes nothing if it can't be
asked. A record shows a connector's ID, type and name. Because the `config`
isn't shown, an update that changed only a client secret would look like no
change: `config_replaced` is `true` on every update, and nothing of the
`config` is kept. When Dex no longer had a connector that is deleted, but
some of its people hadn't been refused yet or still had a session,
`connector.deleted` holds `already_gone`, how many `people` were refused now
(disabled ones too) and how many `sessions` ended. The type and name are no
longer known. That record is written with the change, not through the queue.

**What changes nothing is not recorded:** disabling someone who is disabled,
revoking a revoked key, adding someone to a group they are in, giving a level
that is already held, asking for a tool again, or saving the same description,
environment, source or settings.
Nor is a change that is refused or that fails, except [a password set with a
setup link](#when-records-are-lost). (Deleting or resetting a local
account is recorded each time, and so is
[a secret that is given again](#providers-environments-catalogs-and-settings).)

### Providers, environments, catalogs and settings

| Event | Recorded when | What `details` holds |
|---|---|---|
| `provider.created`, `provider.updated`, `provider.deleted` | A [provider](providers-and-models.md) is added, changed or deleted | |
| `provider.key_replaced` | A provider's key or other credential is given again. If something else changed too, `provider.updated` is there as well | `secret_replaced` when a key was given, and not a cloud identity |
| `model.created`, `model.deleted` | A [model](providers-and-models.md) is added, with its provider and prices, or deleted | |
| `environment.created`, `environment.updated` | An [environment](environments-and-keys.md) is made or changed, by an admin or by [Git mode](environments-and-keys.md#git-mode), or gets a new owner. A handover by offboarding is in `user.offboarded` alone | For an update, `changed` names the fields, with the models, catalog entries and tools added and removed |
| `environment.access_changed` | An environment admits other groups, or is made with some. If nothing else changed, it is the only record | The groups added and removed |
| `environment.deleted` | An environment is deleted. `key.revoked` or `agent_key.revoked`, with the reason `no_environment`, is there for each of its keys that wasn't revoked yet, and `webhook.deleted`, with the same reason, for each of its [webhooks](alerts.md) | How many keys were revoked, and the budgets that went with it |
| `catalog_source.created`, `catalog_source.updated` | A [catalog source](catalogs.md#sources) is added or changed | `secret_replaced` when a token was given |
| `catalog_source.deleted` | A source is deleted | How many entries, MCP clients, agent credentials and tool approvals went with it |
| `catalog_source.synced` | A sync works and finds something: a source's first always, and another when it finds new or changed entries, or when other entries are missing than the last time | The commit, and how many entries are new, updated and missing. What the sync refused, such as an invalid file, is only in its report |
| `catalog_source.applied` | What a sync found is put to use, by the first sync or by an admin. `before` and `after` are the commits | How many entries were updated, removed and refused, and their paths. `refused` counts only what the apply refused; what the sync had refused, such as an invalid file, is in its report |
| `catalog.entry_owner_changed` | A catalog entry gets a new owner. A handover by offboarding is in `user.offboarded` alone | |
| `catalog.entry_quarantined`, `catalog.entry_quarantine_lifted` | An entry is [quarantined](catalogs.md#quarantine), or its quarantine is lifted | The reason, and the commit and digest of the version in use. A lifting has the reason of the quarantine it ends |
| `git_mode.enabled`, `git_mode.updated`, `git_mode.disabled` | [Git mode](environments-and-keys.md#git-mode) is turned on, given its settings again, or turned off | `secret_replaced` when its settings are given, since that takes a token |
| `git_mode.applied` | Git mode applies a commit. `before` and `after` are the commits | How many files were applied and refused, how many environments are no longer in Git, and the names of the last two |
| `registry_credential.created`, `registry_credential.updated`, `registry_credential.deleted` | A [container registry's credential](catalogs.md#registry-credentials) is set or deleted | `secret_replaced` when it was set |
| `package_registry.created`, `package_registry.updated`, `package_registry.deleted` | The [npm or the Python registry](catalogs.md#package-registries) that machines use is set, changed or taken away; one record for each of the two | |
| `setting.changed` | [How long sessions last](people-and-sign-in.md#how-long-a-session-lasts) changes, or [how long people's keys last](environments-and-keys.md#how-long-a-key-lasts). The target's name is `session_lifetime_hours` or `key_max_life_days` | For keys, `keys_shortened`: how many end sooner because of it. Those keys get no record of their own |
| `audit.log_level_changed` | An admin sets [how much `serve` logs](running.md#logs), or goes back to `SEKISHO_LOG`. The level is `null` where none is set | |
| `audit.retention_changed` | An admin changes [how long records are kept](#how-long-records-are-kept) | |
| `audit.legal_hold_changed` | An admin turns the [legal hold](#legal-hold) on or off, or gives another reason. The states hold whether it is on, its reason and since when, so when it is turned off, `before` has the reason it had | |
| `mcp_settings.updated` | The [settings for MCP clients](mcp.md#settings) change | |
| `mcp_client.set`, `mcp_client.deleted` | An admin sets or deletes [the OAuth client Sekisho uses](mcp.md#the-oauth-client-sekisho-uses) at an MCP server | `secret_replaced` when it was set |
| `webhook.created`, `webhook.updated`, `webhook.deleted` | A [webhook endpoint](alerts.md) is added, changed, turned off or on by an admin, or deleted. The states have its URL's host, and no more of the URL | `url_replaced` when a URL was given |
| `webhook.secret_rotated` | An endpoint gets [a new secret](alerts.md#a-new-secret) | `secret_replaced` |
| `webhook.disabled` | A receiver answers 410, which turns the endpoint off. The actor is `system` | The `status`, 410 |
| `agent_credential.set`, `agent_credential.deleted` | An admin sets or deletes the header Sekisho sends to an [A2A agent](a2a-agents.md#agent-credentials). The record has the header's name, never its value | `secret_replaced` when it was set |

**When only a secret changed.** Sekisho doesn't compare a key, token, password
or client secret that it is given with the one it has. So giving one is always
recorded, even if it is the same, and `secret_replaced` says so. A webhook's
URL can be a secret too, so it is the same there, with `url_replaced`. No record
holds the secret, its hash or how long it is. A state says `has_token` where a
token can be missing.

**Long lists.** An environment's record cuts its lists to a few kilobytes each
and its description and notice to 200 characters, and shows control characters
in those two, such as line breaks, as spaces. `changed` and the lists of what
was added and removed are worked out before that, so they name a change that the
cut or the spaces hide in `before` and `after`. They are cut too, to about 500
bytes each.

**Syncs.** A sync that finds nothing new, or that fails, isn't recorded: its
report says what happened (`GET …/syncs/latest`). Who asked for the sync is the
actor, or `system` for a scheduled one. Git mode's repository has no
`catalog_source.…` records of its own. A new commit there has a record for each
environment it changed and one `git_mode.applied`. If a sync fails partway, the
environments it had already saved have their records; the next sync writes
`git_mode.applied`.

**Quarantines from before.** When this version first starts, it copies the
quarantines Sekisho already knew of into the audit, once, each at the time it
was made or lifted and with the person who did it. Those records have
`backfilled: true` and don't say which version of the entry was in use. A
person's email is the one they have now. If the copy fails, Sekisho doesn't
start. During an upgrade with several replicas, a quarantine made or lifted by
one that still runs the older version after the copy isn't in the audit. It is
in the entry's `quarantine_history`. Those older than the
[retention](#how-long-records-are-kept) of security records are deleted again
with their month; the entry's `quarantine_history` keeps them.

## What a record holds

This is for the events above. Model, MCP and agent calls have records of their
own, described below.

- When it happened, the event, the reason, and the outcome (`failure` for a
  refusal, `unknown` for a change that Dex [may have
  made](#when-records-are-lost)).
- Who: a person or an agent, with their ID and their name or email as they
  were, and who was behind an agent (the person acting as it, or its key's
  creator). An [audit key](#audit-keys) acts for nobody: the record has its
  name and no ID, and which key it was is the credential. Otherwise
  `anonymous`: a token that doesn't verify names nobody,
  and only its `kid` is kept. An agent key's secret presented wrongly names
  nobody either.
- The credential's kind and public ID: a key's or an audit key's ID, a
  session's ID or a token's ID. A key ID Sekisho never issued is not kept.
- The environment asked for, if one has that name.
- The client's address, behind the
  [proxies you trust](running.md#settings), the `User-Agent`, the coding tool
  with its version and session where it says, and the trace ID of a
  `traceparent` header. A refusal that comes from the stream check, after
  the request was let through (a cut stream, for one), has no client address.
- The request ID, where the request has one: a model request that the gateway
  had already given one, and a request to the MCP endpoint or a call to an
  agent that was let through at first and refused later. Of the
  [changes](#changes), a password set with a setup link has one, and so does
  the `user.admin_granted` of a link that makes an admin.
- The route: `model`, `mcp`, `a2a`, `a2a_card` (an agent's card), `api`,
  `oauth` or `internal`.
- For `budget_exhausted`, the budget's name.

Two kinds of record hold less, because Sekisho makes them without the
request's headers: a `server_quarantined` record for a call to one of its
[agent tools](a2a-agents.md#as-tools), and an `mcp.scope_beyond_cap` record.
Neither has a client address, a `User-Agent`, a coding tool or its session, a
trace ID or a request ID. Also:

- On the agent-tool record, a person acting as an agent has the credential
  `session` with the ID of their session. Other records show them as
  `delegated`, with the token's ID.
- An `mcp.scope_beyond_cap` record has a credential only for a key, and
  doesn't say who was behind an agent.

What a client chooses is cut to a fixed length before it is stored. The name
of a model, an agent or a tool that was asked for is not recorded, nor is the
name of an environment that doesn't exist.

An event that isn't a refusal is never merged with another, except
`audit.viewed`: the [same read](#who-reads-what) within 60 seconds is one
record.

Each refusal is also a line in the server's log at `info`, target `audit`,
with the event, the reason and the request ID where there is one. The
exception is a client that a person turns down: that is saved with the change
it makes. At the [levels](running.md#logs) `warn` and `error` those lines
stop; the records don't.

## Identical refusals are one record

A client that keeps trying doesn't fill the database. Refusals with the same
event, reason, person or agent, credential, client address, route and
environment within 60 seconds become one record with a `count`, a first and a
last time. Refused clients and connected accounts must also be about the same
client or person. For this, IPv6 addresses in one /64 count as one address, and
an IPv4-mapped address (`::ffff:192.0.2.1`) counts as its IPv4 address. The rest
of the record (the MCP server, the coding tool, the address in full) is the
first refusal's. So when one person can't connect to two servers of one
environment for the same reason within a minute, the record names only the
first server.

Refusals that name nobody are counted together by what else they share. So
those from one /64 can become one record that counts several machines while
showing one address: the machines on a network usually share a /64, and
every link-local address is in `fe80::/64`.

Records with no client address ([What a record holds](#what-a-record-holds))
merge across machines: one person's calls in one environment from several
machines with one credential are one record. An `mcp.scope_beyond_cap` record
without a credential counts all the calls in one environment that name the same
person or agent.

Reads of the audit by an admin, an auditor or an audit key (`audit.viewed`) are
counted the same way, though they aren't refusals: those of one person or one
key that ask for the same, with the same filter. Two audit keys with the same
name are counted apart.

This is per `serve` replica, and in memory: a record is written when its
minute ends, or when Sekisho stops.

## When records are lost

Writing a record never delays a request and never changes its answer (where
a record names a person, their name may be read first). Records wait in a
queue of 10,000 and are written in batches. If the database is away, a
batch is tried again for 30 seconds and then dropped; a record that finds the
queue full is dropped at once. Each loss is counted and logged, and once the
database answers, an `audit.records_lost` record says how many.

What changes something is different: a sign-in, a session, an approval or a
connected account, and each of the [changes](#changes) above, is saved
together with its record, or not at all. If the
record can't be written, the change isn't made. The exceptions are
`token.delegated_issued`, a device that is turned down or refused, and a
change to a connector (except the deletion of one Dex no longer had), which
go through the queue.

Connectors and local accounts' passwords are kept by Dex, which has no part in
that. Sekisho finishes the change and its record even if whoever asked for it
hangs up (only `/setup`, for the first admin, can stop halfway, and is then
done again). If Dex may have made the change but never answered, the caller gets a
503 and the record of a connector's change has the outcome `unknown`: its
`after` is then what was asked for. After an `unknown` deletion of a connector nobody's sessions are ended, since it may
still be there. Delete it again: that ends them, also when Dex no longer has
the connector. An admin's reset or deletion of a password that Dex didn't
answer for has no record until it is tried again and works. Except for a setup
link's password, what Dex refused, or was never reached for, changed nothing and
has no record.

A password set with a setup link leaves two `local_account.password_set`
records with the same request ID:

1. Before Dex is asked, one with the outcome `unknown`. If it can't be saved,
   Dex isn't asked and the password stays as it was.
2. How it ended, where Sekisho knows: `success`, or `failure` if the password
   is surely not set. Its reason is `unavailable` when Dex couldn't be reached,
   or the database failed before Dex was asked, and `superseded` when the link
   was used, replaced or ended in the meantime. If the database failed before
   Dex was asked, this can be the only record.

An `unknown` record with no second one means that the password may have been
set: Dex never answered or answered with an error, Sekisho stopped halfway, or
the second record was lost. Dex's error is the same whether or not its database
saved the password. To count the passwords that were set, count the `success`
records.

If the database fails once Dex has the password, the second record waits in the
queue, and is dropped and counted like any other if the database stays away for
longer than the retries. The first was saved before, and stays. The link then
still works, unless the database had marked it as used and only its answer was
lost.

MCP and agent calls go through the same queue. An MCP call is recorded when it
ends, so a replica that is killed in the middle of one leaves no record of it;
of a call to an agent it leaves the first record and no `agent.call_ended`.

Model calls don't go through this queue: they are saved with their charge,
and lost only [with it](budgets-and-spend.md#how-a-request-is-charged).

## Model calls

A model request that is let through is one record of its own kind: who made
it, for which environment, on which model, what it used and what it cost.
[What is kept of each call](budgets-and-spend.md#what-is-kept-of-each-call)
lists it all. Requests that a provider answered with an error are there too,
and those no provider answered. A model request that Sekisho refuses is a
refusal, as above, and one agentgateway refuses by itself is neither. Counting
tokens isn't a model call and isn't recorded.

## MCP and agent calls

Each `tools/call` on an environment's [MCP endpoint](mcp.md) is one record,
Sekisho's [own tools](mcp.md#sekishos-own-tools) included, and so is each
request to an [agent](a2a-agents.md) that is let through: a message, or a
request about one of its tasks. Starting a session, listing tools and pinging
aren't recorded, nor are prompts, resources, an MCP client's `tasks/get` and
`tasks/cancel`, or fetching an agent's card.

A record holds:

- the time, and a request ID that Sekisho makes, never one that a client
  sent. In one case, during an upgrade, a client's ID can be recorded as the
  parent of other records: see the end of this section;
- who called, with which credential, for which environment, with the coding
  tool, its `User-Agent` and trace ID, as in
  [What a record holds](#what-a-record-holds) but without the client's
  address;
- the server or the agent called, and the tool or the A2A method. The tool's
  name is kept as the client wrote it (at most 256 characters, without control
  characters), even if there is no such tool. That goes for a server the
  environment lists, for one of its servers that is quarantined and for
  Sekisho's own tools. Where a call names any other server, neither the server
  nor the tool is kept, because both are only what the client wrote;
- where the caller is one of Sekisho's [agents](agents.md), with its own key
  or as a person acting as the agent, the
  [grant](agents.md#what-an-agent-may-call) it used and the SHA-256 of the
  definition approved. A tool it may call because the tool is read-only has
  the SHA-256 alone;
- for an agent, the task that the request names, if any.

**How an MCP call went** is what the server said, not what the client was
told. Sekisho answers some of a server's refusals
[in its own words](mcp.md#when-a-server-says-no), with status 200; the record
keeps both statuses, and it is the server's 401 or 403 that makes the call a
failure. The outcome is:

| Outcome | When | Kind of error |
|---|---|---|
| `success` | The tool's result came | |
| `failure` | The server answered with a JSON-RPC error, whatever the status, or the gateway refused the call with one | the error's code |
| `failure` | The server answered with an HTTP error status and no such code, or the gateway answered with one: it had no token for the server, it no longer knew the session, or the request wasn't well-formed MCP | the status, such as `401` |
| `failure` | The server answered with status 200 and an error that has no numeric code | `_OTHER` |
| `failure` | The result says it is an error (`isError`) | `tool_error` |
| `unknown` | No complete answer came, whatever the status: the server was down, too slow or answered with something that is no answer, its stream broke off, the client left, or Sekisho cut the call. Also when Sekisho couldn't read the result, or replaced one that asked for a web page to be opened | |

An `unknown` call may have been carried out: the server may have had it
before the connection broke. It stays `unknown` even if its result reaches the
client later on another stream.

**The server's status** is the one the server sent; a stream that broke off
keeps the 200 it began with. A record has none where Sekisho can tell that no
server got the call, or that the gateway got no answer it could use: the
client may then have been told a status, such as 500, that is the gateway's
own. The gateway doesn't say which errors are its own. Sekisho knows some of
them by their exact form, and what it doesn't know it records as the server's.
These are the known cases where the record is wrong:

- a request that isn't well-formed MCP. The gateway refuses it itself, and no
  server gets it, but the gateway's status is usually recorded as the
  server's. Examples are a call without a session from a client of the older
  protocol (400), missing headers or headers that don't match the body on the
  newer one (400), and a wrong `Accept` (406) or `Content-Type` (415);
- a server that people sign in to answers 400, 500 or 502, or any server 404,
  with a content type of `text/plain` without a charset and a body exactly as
  long as the gateway's own message for that status. It is recorded without
  the server's status;
- a server behind an agentgateway of its own passes on that gateway's words
  for a call that got no answer. The record is `unknown`, which is true of
  such a call too;
- for a moment after a change to what a caller may use, the gateway may
  refuse a call that Sekisho still counts as allowed, or the other way round.
  The gateway's status is then recorded as the server's, or the server's is
  left out.

The time is when the call ended, with how long it took.

**A call to an agent** is recorded when it is let through, with the outcome
`unknown`. How it went is a second record, the event `agent.call_ended`, with
the same request ID. It holds how long the call took and the agent's status, or
no status if the agent never answered. Its outcome is `success` for a whole
answer, `failure` for an HTTP error status and `unknown` for an answer that
broke off or never came. An error that an agent words in an answer with
status 200 is not told apart from any other answer.

A call is recorded the same way whether it comes by the agent's address or as
one of [Sekisho's tools](mcp.md#asking-an-agent). A tool call that asks an
agent leaves a record of its own, and one for each request it makes to the
agent: `ask_<agent>` sends the message and may then ask for the task several
times. Each of those has the tool call's request ID as its parent. Those made
for an MCP client's `tasks/get` or `tasks/cancel` have no parent. The coding
tool is named on the tool call's record; on the requests to the agent it is
`unknown`. There, a person acting as an agent has the credential `session`,
not `delegated`.

While Sekisho is upgraded, a gateway that still has the older version's
configuration doesn't tell Sekisho which agent call ended. Such a call has no
`agent.call_ended`, and the server logs a warning. The calls themselves go on.
Nor does such a gateway remove an `x-sekisho-request` header that a client
sends with a tool call. If the client makes up an ID in Sekisho's form (32
lowercase hexadecimal digits) and the tool asks an agent, the client's ID is
recorded as the parent of those requests. The tool call's own ID is always
Sekisho's.

## Reading and exporting

Three routes read the records. They are for anyone signed in, with a session
token, and for a program with an [audit key](#audit-keys). An environment key, an
agent's key and a token for the gateway get 401.

| Route | What it answers |
|---|---|
| `GET /api/v1/audit/events` | Everything above but the calls: `{"records": […], "next_cursor": …}` |
| `GET /api/v1/audit/calls` | The same for model, MCP and agent calls, together |
| `GET /api/v1/audit/calls/{request_id}` | What one request left: `{"calls": […], "events": […]}`, oldest first, at most 1,000 of each. A tool call that asked an agent has the requests it made with it. 404 if there is nothing you may read |

```bash
curl -s -H "Authorization: Bearer $TOKEN" \
  'https://sekisho.example.com/api/v1/audit/events?event=key.&key=k3x7m2qa5tzd'
```

Without a time you get the last 24 hours, newest first.

| Parameter | Meaning |
|---|---|
| `from`, `to` | Times with an offset, such as `2026-12-01T00:00:00Z`; in a URL, write a `+` as `%2B`. `from` is included and `to` isn't. With only `to` you get the 24 hours before it, with only `from` everything since |
| `limit` | 1 to 1,000 records a page; 100 without it |
| `cursor` | The `next_cursor` of the page before, with the same filters. It is `null` on the last page. The cursor keeps the times and the order, so you needn't send them again |
| `order` | `occurred`, by when it happened, newest first; or `recorded`, by when it was written, oldest first: for [a program that wants each record once](#into-a-siem). `recorded` needs a `from` or a `cursor`, and takes no `to` |
| `format` | `ndjson` or `csv`: [an export](#exports) |

### Filters

Every filter you give must match, exactly and case included.

| Filter | Events | MCP calls | Agent calls | Model calls |
|---|---|---|---|---|
| `actor`: the ID of the person or agent who acted | yes | yes | yes | yes |
| `on_behalf_of`: the ID of the person behind an agent | yes | yes | yes | yes |
| `environment`: its ID, or its name as it was | yes | yes | yes | yes |
| `credential`: the ID of the key, audit key, session or token used | yes | yes | yes | a key's only |
| `request_id` | yes | yes | yes | yes |
| `coding_tool`, such as `claude-code` | yes | yes | yes | yes |
| `event`: a name, or the start of names up to a dot, such as `key.` | yes | | | |
| `reason` | yes | | | |
| `key`: the ID of the key that was made or changed, whoever did it. Calls made with a key have it as `credential` | yes | | | |
| `outcome`: `success`, `failure` or `unknown` | yes | yes | yes | |
| `target`: `<kind>:<id>`, such as `person:<ID>` or `mcp_server:<ID>` | yes | yes | yes | |
| `tool`: the MCP tool's name | | yes | | |
| `model` | | | | yes |
| `kind`: `mcp`, `agent` or `model` | | yes | yes | yes |

On calls, a filter that not every kind has needs the `kind` with it, and the
answer says which. A parameter that isn't there, is empty or is given twice is
an error (400), never ignored. A rotated agent key's `agent_key.rotated` is
about the new key; `replaces` in its details is the old one's ID.

### Who reads what

- **An admin** and [**an auditor**](people-and-sign-in.md#admins-and-auditors)
  read everything. An auditor can do nothing else that others can't.
- **An [audit key](#audit-keys)** reads everything too, for a program.
- **Anyone else** reads what they did, what was done on their behalf by an
  agent, and the events that are about them, such as an admin revoking their
  key. `actor`, `on_behalf_of` and `target=person:` then take their own ID
  only: any other, whether it is somebody's or nobody's, is the same 403, which
  is recorded as every refusal is.
- Where they are only the one an event is about, some of it is left out,
  because it is about whoever did it: the client's address, the `User-Agent`,
  the coding tool with its version and session, the credential, the request ID
  and the trace ID. Filtering by those doesn't find the record either. The name
  of who did it stays.
- Managing or running an agent doesn't show its records, only those of what it
  did on your behalf.

**Reading is recorded too.** Each page that an admin, an auditor or an audit key
reads leaves `audit.viewed`, unless the filter names the reader's own ID as
`actor`, `on_behalf_of` or `target`; a key has none, so each of its reads is
recorded. Its `details` have the `route`, the `order`, the `kind` and the
`filter` as it was given with its times, or the `request_id`. A page asked for
by its cursor, without `from`, has the cursor's times there. The same read
within 60 seconds is one record with a `count`, and so are its further pages if
they are asked for with the same filter and times. The people whose records are
read aren't told: the record names nobody as its target.

### Audit keys

An audit key lets a program read the audit without a person: a SIEM's
collector, for one. It reads everyone's records, on the three routes above and
nowhere else. Only admins make, list and revoke them.

```bash
umask 077
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/audit-keys -d '{"name": "siem"}' |
  jq -r .token > audit-key
```

| Call | What it does |
|---|---|
| `POST /api/v1/audit-keys` with `{"name": "siem"}` | Make one. The answer has its `token`, which is never shown again. It lasts 90 days, or until the `expires_at` you give, at most 365 days away |
| `GET /api/v1/audit-keys` | Every key, newest first: `id`, `name`, `state` (`active`, `expired` or `revoked`), `created_by`, `created_by_email`, `created_at`, `expires_at` and `revoked_at` |
| `POST /api/v1/audit-keys/{id}/revoke` | End it for good, at once. Again, it changes nothing |

- **Send it** as `Authorization: Bearer`. A key that is revoked, expired or
  wrong gets 401 at its next request. An export it is running is cut before the
  next 1,000 records.
- **It opens nothing else.** Any other route of the API answers it with 401, and
  so does the gateway. The refusal on the API has the key's ID as its
  credential, so if someone tries out a leaked key there, you see which one to
  revoke; the gateway's refusal doesn't name it.
- **What it read** is on the record: filter `audit.viewed` and `audit.exported`
  with `credential=` and the key's ID. `key=` and the ID show when it was made
  and revoked, and by whom.
- **To replace one,** make another, which may have the same name, give it to the
  program, and then revoke the old one. The program's cursor works with the new
  key, so it misses nothing. Nothing warns you before a key expires: put its
  `expires_at` in a calendar.
- **It outlives whoever made it,** so that a SIEM doesn't stop unnoticed when an
  admin leaves. [Offboarding](people-and-sign-in.md#offboarding) names the
  active ones they made in `audit_keys_made`. They may have kept the token, so
  replace each of those keys.
- **Secret scanners** can look for `sekaudit_[a-z2-7]{12}_[A-Za-z0-9_-]{43}`.

### Exports

With `format=ndjson` (a JSON object on each line) or `format=csv`, `events`
and `calls` answer everything between `from` and `to` as a file. An `Accept`
header whose first type is `application/x-ndjson` or `text/csv` does the same.
[`sekisho audit export`](cli.md#exporting-the-audit) saves one for you:

```bash
sekisho audit export events --from 2026-12-01T00:00:00Z \
  --to 2027-01-01T00:00:00Z -o events-2026-12.ndjson
```

- `from` and `to` are both needed, at most 31 days apart, and go by when a
  record was **written**, oldest first. So exports whose times follow on each
  other have every record once. `to` must be 5 seconds past. If something from
  before `to` is still being written, the answer is 503: try again.
- It takes the filters, and people get what they may read, as above. `limit`,
  `cursor` and `order` don't go with it.
- **A file that was cut never looks whole:** the connection breaks, and `curl`
  exits with an error. An export is cut when Sekisho stops, when the client
  takes nothing for 30 seconds, and when the right to it ends: the session of
  who asked ends, an admin or auditor who asked is neither any more, or the
  audit key is revoked or expires.
- An export needs HTTP/1.1 or later: over HTTP/1.0 a cut one can't be told from
  a whole one, so it is refused (400). If a proxy such as nginx stands in front,
  set it to HTTP/1.1 (`proxy_http_version 1.1`).
- Each export leaves one `audit.exported`, whoever asked. Its `details` have the
  `route`, `kind`, `format` and `filter`, the `rows` and `bytes` sent, the
  `sha256` of those bytes, and whether it was `complete`; if not, `ended` says
  why: `client_gone`, `stalled`, `stopped`, `not_allowed` or `error`. For one
  that was cut, `rows`, `bytes` and `sha256` may include a last piece that
  didn't arrive.

An export holds what the records hold, people's names and addresses included,
so keep the file accordingly.

### Fields

The answers and both formats have the same fields. Where OpenTelemetry has a
name for one, it is that; the others start with `sekisho.`. JSON leaves out
what a record doesn't have. A CSV has a column for every field of its route,
always in the same order, and an empty cell.

| Field | What it is |
|---|---|
| `sekisho.id`, `sekisho.occurred_at`, `sekisho.recorded_at` | The record's ID, when it happened and when it was written |
| `sekisho.event`, `sekisho.reason`, `sekisho.outcome` | As in the tables above |
| `sekisho.kind` | On a call: `model`, `mcp` or `agent` |
| `sekisho.actor_kind`, `sekisho.actor_id`, `sekisho.actor_name` | Who acted; an audit key has no ID |
| `sekisho.on_behalf_of_id`, `sekisho.on_behalf_of_name` | Who was behind an agent |
| `sekisho.credential_kind`, `sekisho.credential_id` | The credential used; on a model call, `sekisho.key_id` |
| `sekisho.environment_id`, `sekisho.environment_name`, `sekisho.labels` | The environment, and on a model call its labels |
| `client.address`, `user_agent.original` | The client's address and its `User-Agent` |
| `user_agent.name`, `user_agent.version`, `gen_ai.conversation.id` | The coding tool, its version and its session |
| `sekisho.request_id`, `sekisho.parent_request_id`, `trace_id` | The request, the one it was made for, and the trace |
| `sekisho.route` | Where a request was refused |
| `sekisho.target_kind`, `sekisho.target_id`, `sekisho.target_name` | Whom or what it is about; on a call, the server or agent |
| `sekisho.before`, `sekisho.after`, `sekisho.details` | JSON objects |
| `sekisho.count`, `sekisho.first_seen`, `sekisho.last_seen` | How many one record stands for, and when they came |
| `mcp.method.name`, `gen_ai.tool.name`, `sekisho.a2a_method`, `sekisho.a2a_task_id` | What was called |
| `sekisho.client_status`, `sekisho.upstream_status`, `sekisho.jsonrpc_code`, `sekisho.tool_error`, `error.type`, `sekisho.duration_ms` | How an MCP or agent call went |
| `sekisho.grant_id`, `sekisho.definition_sha256` | What allowed an agent's call |
| `gen_ai.provider.name`, `gen_ai.request.model`, `sekisho.status` | A model call's provider, model and HTTP status |
| `gen_ai.usage.input_tokens`, `gen_ai.usage.output_tokens` | Its tokens. The input **includes** what was read from and written to the cache |
| `gen_ai.usage.cache_read.input_tokens`, `gen_ai.usage.cache_write.input_tokens` | The cached part of the input |
| `sekisho.cost.input_usd`, `sekisho.cost.output_usd`, `sekisho.cost.cache_read_usd`, `sekisho.cost.cache_write_usd`, `sekisho.cost.total_usd` | What it cost in US dollars, as a string such as `"1.234567"` |
| `sekisho.priced_by`, `sekisho.estimated` | [How it was priced](budgets-and-spend.md#what-is-kept-of-each-call) |
| `sekisho.schema_version` | The version of these names, now 1 |

Times are UTC with six decimals.

**Opening a CSV in a spreadsheet.** Much of a record is text that a client
chose, and a spreadsheet runs a cell that starts like a formula. So such a cell
gets a `'` in front, which isn't in the record. Import the columns as text, so
that IDs and long numbers stay as they are. NDJSON has the exact values.

### Into a SIEM

Sekisho doesn't push its records anywhere; a small program can fetch them.
`order=recorded` goes on from where it was: every page has a `next_cursor`, and
an empty one gives back a cursor to ask with again later. This keeps a file up
to date, with an [audit key](#audit-keys) that it reads from a file:

```bash
umask 077
server=https://sekisho.example.com
key_file=/etc/sekisho/audit-key
next=$(cat cursor 2>/dev/null || echo "from=2026-12-27T00:00:00Z")
while true; do
  key=$(cat "$key_file") || exit 1
  case $key in
    sekaudit_*) ;;
    *) echo "$key_file holds no audit key" >&2; exit 1 ;;
  esac
  # On curl's input: others on this machine can see its arguments.
  status=$(printf 'Authorization: Bearer %s\n' "$key" |
    curl -sS -m 300 -H @- -o page.json -w '%{http_code}' \
      "$server/api/v1/audit/events?order=recorded&limit=1000&$next") || status=000
  case $status in
    200) ;;
    401) echo "the audit key is revoked, expired or wrong" >&2; exit 1 ;;
    400) cat page.json >&2; exit 1 ;;
    *) echo "HTTP $status; trying again in a minute" >&2; sleep 60; continue ;;
  esac
  # Send them on here. Keep the cursor only once they are stored.
  jq -c '.records[]' page.json >> events.ndjson || exit 1
  cursor=$(jq -er .next_cursor page.json) || exit 1
  next="cursor=$cursor"
  echo "$next" > cursor.new && mv cursor.new cursor || exit 1
  [ "$(jq '.records | length' page.json)" -gt 0 ] || sleep 60
done
```

- Run another for `/api/v1/audit/calls`, in a directory of its own: it needs its
  own cursor and files. Both can use one key.
- If the program stops between storing a page and keeping its cursor, it gets
  that page again: drop repeats by `sekisho.id`.
- **A 401 or a 400 stops it.** After a 401, put a new key in the file. A 400
  `invalid_cursor` won't go away by itself: the filters or the file with the
  cursor were changed. Everything else is printed and tried again after a
  minute, a page that was cut short too (`HTTP 000`).
- **To replace the key,** put the new one in the file before you revoke the old
  one: the loop reads the file for each page. Put the key's `expires_at` in a
  calendar, since nothing warns before it.
- **A program that runs as a person** instead, with `sekisho token`, stops when
  that session ends: [7 days after signing
  in](people-and-sign-in.md#how-long-a-session-lasts) by default. And if the
  person is no longer an admin or an auditor, **the answers don't fail**: they
  hold only the person's own records, and the cursor passes everyone else's by.
  Such a program must ask `/api/v1/me` after each page, and stop before it
  stores one if both `admin` and `auditor` are `false`. The loop above takes
  nothing but an audit key for this reason.
- A record comes about 5 seconds after it was written. Refusals and
  `audit.viewed` are written up to a minute after they happened, and a model
  call whose answer was cut up to a day after. They aren't missed, but
  `sekisho.occurred_at` can be older than that of records you have.
- A long transaction that writes to the audit tables holds the pull back until
  it ends. Nothing is lost.
- The polling is itself recorded: one `audit.viewed` a minute, which the next
  page brings.

**For OCSF 1.10**, these are the classes that fit. It is a guide for your own
mapping; Sekisho doesn't write OCSF.

| Events | Class |
|---|---|
| `auth.succeeded`, `auth.failed` | Authentication (3002) |
| `session.…`, `token.delegated_issued` | Authorize Session (3003) |
| `account.…`, `local_account.…`, `user.…`, `tool_grant.…`, `agent_access.…`, `group.members_changed`, `environment.access_changed` | User Management (3007) |
| `key.…`, `agent_key.…`, `audit_key.…`, `agent.…` but `agent.call_ended` | Entity Management (3004) |
| `provider.…`, `model.…`, `environment.…`, `catalog.…`, `catalog_source.…`, `budget.…`, `webhook.…`, `connector.…`, settings and the other changes | Entity Management (3004) |
| `auth.refused`, `access.refused`, `token.refresh_refused`, `token.exchange_refused`, `mcp.scope_beyond_cap` | API Activity (6003) |
| `audit.viewed`, `audit.exported` | API Activity (6003) |
| Model, MCP and agent calls, `agent.call_ended` | API Activity (6003) |

3007 replaces Account Change (3001) and User Access Management (3005),
deprecated since OCSF 1.9.

| OCSF field | From |
|---|---|
| `time` | `sekisho.occurred_at`, in milliseconds since 1970 |
| `actor.user.uid`, `actor.user.name` | `sekisho.actor_id`, `sekisho.actor_name`. An audit key as the actor has a name and no `uid` |
| `src_endpoint.ip` | `client.address` |
| `status_id` | `sekisho.outcome`: 1 for `success`, 2 for `failure`, 0 for `unknown` |
| `message` | `sekisho.event`, with `sekisho.reason` |

Calls have no event and no client address. An MCP or agent call has a
`sekisho.outcome`; a model call has only its HTTP status, `sekisho.status`.

### Keeping records longer

To keep records past [their time](#how-long-records-are-kept), export `events`
and `calls` once for each month (UTC), a day or more after it ended and before the
records are deleted. The months are those in which records were written, so
exports from the first of one month to the first of the next leave nothing out
between them. A longer setting or the [legal hold](#legal-hold) keeps them in
the database instead.

### Checking a file

The SHA-256 of a file is on the record of its export:

```bash
sha256sum events-2026-12.ndjson
curl -s -H "Authorization: Bearer $TOKEN" \
  'https://sekisho.example.com/api/v1/audit/events?event=audit.exported&from=2027-01-02T00:00:00Z' |
  jq -r '.records[]."sekisho.details" | [.complete, .rows, .sha256] | @tsv'
```

Give a `from` a little before the export was made: without one you see the last
24 hours. If they are the same, the file is what Sekisho sent. Saving a CSV from
a spreadsheet changes it. An export that was running when `serve` was killed
leaves no record.

## How long records are kept

| Records | Tables | Kept for, by default | You can set | A record stays at most |
|---|---|---|---|---|
| Security records: everything [above](#what-is-recorded) but the calls | `audit_events` | 365 days | `security_days`, 90 to 3,650 | 31 days longer than set |
| [Model calls](#model-calls), and [MCP and agent calls](#mcp-and-agent-calls) | `model_calls`, `tool_calls` | 90 days | `usage_days`, 30 to 730 | 31 days longer than set |
| [Daily totals of spend](budgets-and-spend.md#what-is-kept-of-each-call) | `spend_daily` | 400 days | `spend_days`, 90 to 3,650 | a day longer than set |
| [Webhooks' messages and their delivery log](alerts.md#the-delivery-log) | `webhook_outbox`, `webhook_deliveries`, `webhook_attempts` | 90 days | `usage_days`, as for the calls | an hour longer than set, but for a message with a delivery that still waits |

An admin reads the three settings with `GET /api/v1/audit-retention` and sets them, all
at once, with `PUT`:

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" \
  -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/audit-retention \
  -d '{"security_days": 730, "usage_days": 90, "spend_days": 400}'
```

Records leave a whole month (UTC) at a time, once the month ended as many days
ago as you set; daily totals leave by the day, and webhooks' messages one by
one. Sekisho looks every hour, first
an hour after it starts, and goes by the database's clock. **A shorter setting
acts at the next look, and what is deleted can't be brought back.** To keep
more, raise the setting or turn on the [legal hold](#legal-hold) before the
records are due. If Sekisho can't read the setting or the hold, it deletes
nothing and logs an error.

Good to know:

- PCI DSS asks for 12 months of security records, and a SOC 2 audit often
  covers 12 months. The default keeps that long; a shorter `security_days`
  doesn't.
- The end of an agent call (`agent.call_ended`) is kept as long as security
  records: by default, longer than the call's own record.
- Deleting a month needs its table for a moment. While it waits for the table,
  for two seconds at most, new records of that table wait too. A long read of
  the table, such as a `pg_dump`, puts the deletion off to a later hour, and
  the log says so at `warn`. An [export](#exports) reads in short pages and
  doesn't; records deleted while it runs are missing from it.
- A backup of the database keeps records past their time. If you restore an
  old one to look at its records, turn the legal hold on in the first hour.
- `serve` drops tables that `migrate` made, so both must use the same database
  role.
- Budgets don't go by these records: deleting them changes no budget.

### Legal hold

An admin stops every deletion of old records with
`PUT /api/v1/legal-hold`:

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" \
  -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/legal-hold \
  -d '{"on": true, "reason": "Case 2026-114"}'
```

The answer, and that of `GET`, is `{"on", "reason", "since"}`. A `PUT` while
the hold is on changes the reason and keeps `since`. `{"on": false}`, without
a reason, turns it off, and what is due by then goes at the next look. The
reason is one line of at most 500 characters.

While it is on, Sekisho deletes no audit record, no model, MCP or agent call,
no daily total and no webhook's message or delivery log, for the whole install. Once the request has answered, nothing
more goes. It doesn't bring back what is gone. It doesn't cover ended sessions
and used links, which are removed after a week and whose events are in the
audit, what an admin deletes, or the logs of Sekisho, Dex and agentgateway.
The reason is kept in the audit: put no personal data in it.

## What isn't recorded

- What Dex refuses by itself: **a wrong password, an unknown email address,
  and a refusal at the identity provider** (the person says no there, or isn't
  in a group the connector requires). Dex answers on its own page and never
  sends the browser back, so Sekisho doesn't hear of it. Look in Dex's log: a
  wrong password or an unknown address is `failed login attempt: Invalid
  credentials.` with the address that was typed, and a refusal at the provider
  is `failed to authenticate` with the provider's reason. For an OIDC
  connector's required groups that reason is `user not a member of allowed
  groups`, which doesn't say who it was. Dex's metrics count its 401 answers
  by route.
- A request to Sekisho's API with no credential at all, which is only asked
  to sign in, and a 404 for something the caller may not see.
- A device's request for its tokens while its sign-in is pending or was
  denied. The *Deny* itself is recorded, as `auth.failed`.
- Requests to the sign-in, consent and connect pages that are malformed, such
  as an answer without a `state` or a form without its token, and what fails
  there because Sekisho's own database does.
- A sign-in whose `resource` is refused before the person is sent to Dex, and
  one that ends because the client's metadata document can't be fetched just
  then.
- MCP clients whose registration is refused, for what they sent or because
  there were too many.
- Requests past a [limit on sign-in
  requests](people-and-sign-in.md#limits-on-sign-in-requests). The wrong
  codes and refused tokens before it are recorded as usual; a device that
  polls too fast isn't.
- What Sekisho's services listener refuses, which only the gateway calls.
- What agentgateway refuses by itself, such as a query it doesn't pass. A
  call to a tool the caller isn't granted is the exception
  (`tool_not_granted`).
- Asking for the answer to an earlier call of a quarantined agent
  (`agent_result`, or a long call's `tasks/get` and `tasks/cancel`): it is
  answered as for an agent that is gone.
- A call refused in the moment between a quarantine taking effect and
  Sekisho's check learning of it: a call to an MCP server that the gateway
  refuses, and a call to a quarantined agent's tool (`ask_<agent>`), which is
  answered as for an agent that is gone.
- A quarantine in an environment where two listed MCP servers, or two listed
  agents, would have the same name. None of that kind is served there, for the
  clash and not for the quarantine, so nothing is recorded as
  `server_quarantined`: a call to an MCP server's tool records nothing, and a
  request to an agent's address is recorded as `not_found`.
- A token request that is malformed: a parameter is missing, or there is one
  Sekisho doesn't take.
- A stream cut because the MCP server or the agent it was using was removed
  or changed.
- Why an apply kept an entry's old version, because of a key's
  [limits](environments-and-keys.md#narrower-keys) for one.
  `catalog_source.applied` names the entry; the reason is only in the answer
  to the apply.
- Tests and redeliveries of [webhooks](alerts.md), and deliveries that fail. The
  endpoint's [delivery log](alerts.md#the-delivery-log) has them.
- A catalog sync that fails or finds nothing new, and a proposal in Git mode,
  which only opens a pull request.
