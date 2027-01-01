# People and sign-in

People sign in to Sekisho through [Dex](https://github.com/dexidp/dex), with
a local account or through their identity provider, and get session tokens
that work on the API and on the gateway. Sekisho runs its own OAuth 2.1
server for its clients; Dex is only the sign-in step behind it, and admins
never edit Dex's files.

## Signing in

People sign in with `sekisho login` ([The `sekisho` CLI](cli.md)), which
keeps the tokens in the operating system's credential store and refreshes
them. Without the CLI, a token comes from the **device flow** (RFC 8628),
which needs only `curl` and a browser:

```bash
curl -s -d client_id=sekisho-cli https://sekisho.example.com/oauth/device_authorization
```

Open `verification_uri_complete` from the answer, check that the code
matches, press *Continue* and sign in. The code looks like `BCDF-GHJK`:
eight consonants, typed in any case, with or without the dash. Then,
polling no faster than every 5 seconds (each `slow_down` answer, whether
400 or [429](#limits-on-sign-in-requests), adds 5 more) and within 10
minutes, fetch the tokens with the answer's `device_code`:

```bash
curl -s -d client_id=sekisho-cli -d grant_type=urn:ietf:params:oauth:grant-type:device_code \
  -d device_code=DEVICE_CODE https://sekisho.example.com/oauth/token
```

Programs with a browser can use the authorization code flow with PKCE
instead, redirecting to a loopback address (`http://127.0.0.1:<port>/…` or
`http://[::1]:<port>/…`, RFC 8252). The server's metadata is at
`/.well-known/oauth-authorization-server`, and its signing keys at
`/oauth/jwks`. The CLI's client is
`sekisho-cli`, a public client with no secret. Coding tools that sign in to
an environment's MCP endpoint do it [their own way](mcp.md#signing-in), with
an approval page and tokens for that endpoint only.

### Limits on sign-in requests

Anyone can reach the device flow and the token endpoint, so each client
address is limited:

| Requests | What counts | At once | Then |
|---|---|---|---|
| New device codes (`POST /oauth/device_authorization`) | every request | 200 | 1 every 3 s |
| The token endpoint (`POST /oauth/token`) | failures only | 300 | 1 every second |
| Device codes typed in the browser | wrong codes only | 30 | 1 every 30 s |

Beyond a limit, Sekisho answers 429 with `Retry-After`, and does nothing
else with the request. An IPv6 address counts as its /64. [Registration of
MCP clients](mcp.md#dynamic-registration) has limits of its own.

People who share an address, such as an office, share its allowances. Normal
use takes little from the last two: an expired session, a device code that
expired or was denied, or a mistyped code takes one. At the token endpoint
these never count: a request that works, a device that waits for approval and
polls no faster than it was told to, and an error of Sekisho's own (5xx). A
request there holds a place until it is answered, so more than 300 from one
address in the same moment can get 429 too. And one broken program that keeps
failing can use up the allowance of everyone at its address, until it stops.

- **At the token endpoint**, a device that polls gets `slow_down`, so it goes
  on at a slower pace. Any other request gets `temporarily_unavailable`, as
  one for a new device code does. The CLI then reports the error and keeps
  its session.
- **In the browser**, no code is accepted while the limit lasts, not even a
  right one. Codes are typed before anyone signs in, so the limit is on
  the address, not the person.

Sekisho neither logs nor [records](audit.md) these 429s. To see whether
anyone reaches a limit, look for that status in your proxy's access log.

**Each replica counts for itself, in memory.** With three replicas an
address may get up to three times as much, and a restart forgets what was
counted. For a firm limit, or one on all requests, limit these paths per
client address at your proxy:

| Path | What to keep in mind |
|---|---|
| `/oauth/token` | Every tool's tokens and every waiting device go through it: 200 waiting devices alone make 40 requests a second. Stay well above what your largest office needs |
| `/oauth/device_authorization` | One request for each `sekisho login --device` |
| `/oauth/device`, `/oauth/device/confirm` | Two or three requests for each device sign-in |
| `/oauth/revoke` | One request for each sign-out. Sekisho has no limit of its own here |

Let the proxy answer 429 with a JSON body on `/oauth/token` and
`/oauth/device_authorization`, such as `{"error":"temporarily_unavailable"}`:
some MCP clients take an answer that isn't JSON as a reason to sign in again.
**On `/oauth/token` that answer ends every device sign-in waiting at the
address**, since a device stops at any error but `slow_down`. So set the
proxy's limit there where normal use never reaches it.

Behind a proxy, list it in [`SEKISHO_TRUSTED_PROXIES`](running.md#settings),
or everyone shares the proxy's allowances.

### Tokens

- The **access token** works for an hour, or until the session ends if that
  is sooner, as a bearer token on the API and on the gateway's environment
  routes.
- The **refresh token** gets a new access token, and a new refresh token
  with it. Each works once: a used one that comes back later ends the
  session, since someone may have copied it. The session itself
  [ends 7 days after sign-in](#how-long-a-session-lasts) by default.

```bash
curl -s -d client_id=sekisho-cli -d grant_type=refresh_token \
  -d refresh_token=REFRESH_TOKEN https://sekisho.example.com/oauth/token
```

`/oauth/revoke` (RFC 7009) ends a session, given its refresh token, an
access token or a [token for an agent](#a-token-for-an-agent) that came from
it, and the `client_id` it was issued to, which is `sekisho-cli` for an
agent's. Every token of that session stops working. A request without
`client_id`, or with a token that is unknown, has expired or belongs to another
client, is answered 200 too, and ends nothing.

### How long a session lasts

A session ends 7 days after sign-in by default, however much it is used. Then
the person signs in again. This holds for the CLI's session, with the tokens
[exchanged](#a-token-for-one-mcp-endpoint) from it and those for
[working as an agent](#a-token-for-an-agent), and for the session of each
[MCP client](mcp.md#signing-in).

Admins read and replace the limit with `GET` and
`PUT /api/v1/sign-in-settings`:

```json
{"session_lifetime_hours": 168}
```

It is a whole number of hours from 1 to 720 (30 days); 168, 7 days, is the
default. A change is [recorded](audit.md#providers-environments-catalogs-and-settings)
as `setting.changed`.

A change applies to sessions opened after it. Shortening the limit ends no
session: to end someone's now, disable or [offboard](#offboarding) them, which
also stops their keys and removes their connected accounts. The limit itself
doesn't touch environment keys or connected accounts, so CI should use
[an agent's key](environments-and-keys.md#keys-an-agent-owns), not a signed-in
session.

**Leave Dex's `expiry.refreshTokens.absoluteLifetime` and `validIfNotUsedFor`
unset.** Unset means no limit, and Sekisho ends sessions itself. If you must
set `absoluteLifetime`, it is also how often everyone who owns an environment
key, or made an agent's, has to sign in: when it runs out, the daily check
ends their sessions, removes their connected accounts, and makes their keys,
and the agent keys they made, invalid until they sign in again. After [7 days
of that](environments-and-keys.md#keys-without-access) the keys are revoked for
good. Make it at least a day longer than the session lifetime.

### A token for one MCP endpoint

The CLI's access token can be exchanged for one that works on a single
[MCP endpoint](mcp.md) and nowhere else (RFC 8693 token exchange, with the
endpoint as an RFC 8707 `resource`). [`sekisho mcp`](mcp.md#over-ssh-and-in-ci-sekisho-mcp)
does this for you:

```bash
curl -s -d client_id=sekisho-cli \
  -d grant_type=urn:ietf:params:oauth:grant-type:token-exchange \
  -d subject_token=$TOKEN \
  -d subject_token_type=urn:ietf:params:oauth:token-type:access_token \
  -d resource=https://gateway.example.com/env/team/mcp \
  https://sekisho.example.com/oauth/token
```

The answer has `access_token`, `issued_token_type`, `token_type` and
`expires_in`, and no refresh token. The new token has the same person and
session, the endpoint as its `aud`, and expires when the subject token
does, never later. Nothing is stored and Dex isn't asked, so many
exchanges can run at once; ending the session ends these tokens too.

Only `sekisho-cli` may exchange, and only its own access token for
Sekisho: an endpoint's token, a key or another client's token is refused.
So is any `audience`, `scope`, actor token or other `requested_token_type`.

| Answer | When |
|---|---|
| `invalid_request` | The subject token isn't valid, its session has ended or the person is disabled: sign in again. Also a parameter that is missing (`resource` included) or not allowed |
| `invalid_target` | `resource` is repeated, isn't an environment's MCP endpoint, or names one the person may not use. An environment that doesn't exist gets the same answer |
| `invalid_scope` | `scope` was sent |

### A token for an agent

A person who holds Run on an agent can exchange the CLI's access token for a
token to work as the agent in one environment (RFC 8693, with `agent` and
`environment` instead of `resource`).
[`sekisho token --as`](cli.md#working-as-an-agent-sekisho-token---as) does it for
you:

```bash
curl -s -d client_id=sekisho-cli \
  -d grant_type=urn:ietf:params:oauth:grant-type:token-exchange \
  -d subject_token=$TOKEN \
  -d subject_token_type=urn:ietf:params:oauth:token-type:access_token \
  -d agent=report-bot -d environment=team \
  https://sekisho.example.com/oauth/token
```

The answer is the same shape as above, with no refresh token. The token is a
JWT signed with ES384 whose header `typ` is `sekisho-delegated+jwt`, so no
other verifier takes it, and these claims:

| Claim | Value |
|---|---|
| `iss` | `SEKISHO_PUBLIC_URL` |
| `aud` | the gateway's URL |
| `sub` | the agent's user ID |
| `act` | `{"sub": <the person's user ID>}` |
| `sid` | the person's session |
| `env` | the one environment it works in |
| `iat`, `nbf`, `exp` | `exp` is an hour on, or when the person's access token ends, if sooner |
| `jti` | unique to the token |

Only Run counts, and the person and the agent must both be able to use the
environment ([Acting as an agent](agents.md#acting-as-an-agent)). It is
for the gateway's model and MCP routes alone: it is not accepted as a subject
for another exchange, by Sekisho's API, on an A2A route or as a key. Issuing
one is [recorded](audit.md) as `token.delegated_issued`, with the `jti`.
Every refusal is the same `invalid_target` answer with the same words, so it
tells nothing about which agents exist: you don't hold Run, the agent or
environment isn't there, either may not use the environment, or the agent is
disabled. Sekisho [records](audit.md) the refusal.
`resource` can't be sent with `agent`. A subject token that is no
longer valid, or a person who is disabled, is `invalid_request` as above.
Ending the session ends the token within seconds, on every request.

Each refresh asks the identity provider again, through Dex. Keys never
refresh, so once a day Sekisho also asks again for each person who owns an
active environment key, or made an [agent's
key](environments-and-keys.md#keys-an-agent-owns) that is still active. Dex
v2.46.1 reports a provider's refusal as a failure of its own, which Sekisho
treats as Dex being unavailable rather than ending sessions, so **remove
someone who leaves by [offboarding](#offboarding) them in Sekisho**.

Dex keeps one sign-in per person and replaces it at each new one. When that
sign-in is no longer valid at Dex (revoked or expired, for example), the
person's sessions end, their keys stop working until they sign in again (within
[7 days](environments-and-keys.md#keys-without-access); after that the keys are
revoked for good), and their connected accounts are removed. Signing in on another machine doesn't
count as that: when sign-ins are in progress, Sekisho waits for them, 15 seconds
at most, and checks again before it ends anything. A refresh that can't wait
that long answers 503 and can be tried again. A new sign-in that Dex accepted
but Sekisho couldn't finish can still end the person's other sessions.

While Dex can't be reached, signing in and refreshing answer 503 and
change nothing; they never succeed unchecked.

On the gateway, a session that ends (logout, revocation, disabling,
offboarding) cuts that person's running streams about a second later, or later
when a replica has [trouble reaching the
database](running.md#when-the-database-doesnt-answer). So does losing the
environment the stream is on: the person is taken out of the Sekisho group
that let them in, the environment's `access_groups` no longer name any of
their groups, or the environment is deleted. They stay signed in, and what
they run in other environments goes on. A change to an identity provider's
group counts only once Sekisho learns of it: when the person signs in, when
their session is refreshed (an access token lasts an hour at most), or at the
daily check of people with keys. When a
session's [time is up](#how-long-a-session-lasts), new requests are refused
at once and its running streams are cut within about a minute. An access
token that merely expires during a stream doesn't cut it.

### Checking a session token

An access token is a JWT signed with ES384 (ECDSA on P-384 with SHA-384,
RFC 7518), with a `kid` in its header and these claims:

| Claim | Value |
|---|---|
| `iss` | `SEKISHO_PUBLIC_URL` |
| `aud` | `sekisho`; for an [MCP client](mcp.md#signing-in), or a token [exchanged](#a-token-for-one-mcp-endpoint) for one, that one endpoint |
| `sub` | the person's user ID |
| `sid` | the session's ID |
| `client_id` | the client that signed in, such as `sekisho-cli` |
| `iat`, `exp` | issued at; and an hour later, or when the session ends, if sooner. Sekisho allows no leeway |

The public keys are at `/oauth/jwks`, each as an EC key on P-384 with exactly
these members: `kty` `EC`, `crv` `P-384`, `use` `sig`, `alg` `ES384`, `kid`,
and `x` and `y` of 48 bytes each (64 base64url characters, leading zeros
kept). The signature is the fixed 96 bytes RFC 7518 describes, not DER. A
client takes the algorithm from the key it finds by `kid`, never from the
token's header: a token whose `alg` isn't its key's is refused, as are
`none` and every other algorithm. A valid signature isn't the whole check:
Sekisho also refuses a token whose session has ended or whose person is
disabled, which only Sekisho knows. A token whose signature was checked is
remembered by the hooks until it expires or its key stops being published
(up to 10,000 tokens), so one model call is not checked twice; the session
and the person are still checked on every request.

Sekisho rotates the signing key every 30 days by itself: the new key is
published a minute before it signs, and a retired key stays published for
65 minutes, past the last token it signed. `POST
/api/v1/signing-keys/rotate` rotates it now, the same way.

Each signing key records its algorithm, so the next change of algorithm is a
rotation too. Installs from before ES384 signed with Ed25519 (`EdDSA`): the
first `sekisho serve` after the upgrade makes an ES384 key at once, it signs
a minute later, and the Ed25519 key stays published for 65 minutes after
that, so the new key ends no session: an access token from before the upgrade
verifies until it expires, and the next refresh gets an ES384 one. The same
upgrade does end sessions
[whose sign-in is older than 7 days](running.md#what-it-needs).

### What is recorded

Sign-ins, failed sign-ins, and every session that starts or ends are
[audit records](audit.md#sign-ins-sessions-and-accounts), with who ended it
and why. A wrong password isn't: Dex refuses it on its own page, and only
[Dex's log](audit.md#what-isnt-recorded) has it.

Changes to people, local accounts, groups, connectors and signing keys are
[audit records](audit.md#changes) too, with what was there before and after.
So is a change that comes from the identity provider: when a person's groups or
email there are not what Sekisho had, `user.updated` says what changed.

## The first admin

A new install has no one. Open `/setup`, give the bootstrap token
(`SEKISHO_BOOTSTRAP_TOKEN`) with an email, a name and a password, and that
local account becomes the first admin. `/setup` works only until then.

An operator who has lost every admin can run `sekisho admin-link --email
<email>` on a machine with the database settings. It prints a one-time
link that makes that local account an admin, and needs nothing from Dex.
Making the link is [recorded](audit.md#changes), with `system` as the actor
because the command knows no person, and so is using it. The link itself is in
no record.

## Local accounts

Local accounts are people Sekisho knows by email and password, without an
identity provider:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/local-accounts \
  -d '{"email": "ada@example.com", "name": "Ada"}'
```

The answer is the new person with a `link`: `setup_url`, where they set
their password, and its `expires_at`, 7 days on. Send them the link. It
works once, and a newer link for the same person (from a reset) replaces
it.

A password needs at least 15 characters and at most 72 bytes (letters
outside plain ASCII take two to four), and must be hard to guess: zxcvbn's
top score, with the person's own name and email counted as known words. A
few unrelated words make one.

- `POST /api/v1/local-accounts/{id}/reset` removes the password at once,
  ends their sessions and answers a new link.
- `DELETE /api/v1/local-accounts/{id}` deletes the password and disables
  them.

Each of these is [recorded](audit.md#changes), and so is setting a password
with the link: whoever has the link can use it, so that record names the
account but nobody as the one who did it.

## Identity providers

People can sign in through GitHub, GitLab, Google, Microsoft, LDAP or any
OIDC provider, each a connector at Dex. SAML isn't supported: Dex v2.46.1
gives a SAML sign-in no refresh token, so it couldn't be checked again.
Connect such a provider through OIDC instead.

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/connectors/github \
  -d '{"type": "github", "name": "GitHub", "config": {"clientID": "...", "clientSecret": "...", "redirectURI": "https://sekisho.example.com/dex/callback"}}'
```

- The ID (`github` above) is 1–63 lowercase letters, digits or hyphens;
  `local` is Dex's own.
- `config` is the connector's Dex configuration, as Dex's documentation
  gives it for the connector's type; its `redirectURI` is Dex's callback,
  `SEKISHO_DEX_ISSUER` followed by `/callback`. It holds secrets, so it
  goes to Dex and is never answered back or logged.
- `GET /api/v1/connectors` lists the connectors by ID, kind and name.
- `DELETE /api/v1/connectors/{id}` deletes one. Everyone whose latest
  sign-in came through it is treated as refused by their provider: their
  sessions end, and their keys stop working until they sign in another way
  (within [7 days](environments-and-keys.md#keys-without-access); after that the
  keys are revoked for good).
  If it answers 5xx, send it again: that ends their access even when Dex has
  already deleted the connector. A 404 then means that nobody is left with
  access through it.

An identity provider's groups are named `<connector>/<group>` in Sekisho,
such as `github/acme:platform`, so they can never be mistaken for a Sekisho
group or another provider's group of the same name. Sekisho asks Dex for
the scopes `openid email profile groups offline_access federated:id`, but a
person's groups arrive only if the connector sends them, which some need
set in their `config` (Dex's documentation for each type says how).

## People

`GET /api/v1/users` lists everyone who has signed in or has a local
account, and `GET /api/v1/users/{id}` reads one: email, name, whether
they're local, an admin (`admin` for the mark, `admin_by_group`), an auditor
(`auditor` for the mark, `auditor_by_group`) or disabled, their Sekisho groups,
their identity provider's groups at their latest sign-in, and when they last signed in.

`PATCH /api/v1/users/{id}` with `admin` (`true` or `false`) sets or removes
the admin mark, with `auditor` the auditor mark, and with `disabled` disables
or enables them. Disabling
ends their sessions, stops their keys and the agents' keys they made, and
removes their [connected accounts](mcp.md#connecting-your-accounts). Enabling
them again within 7 days brings the keys back; after that they are [revoked for
good](environments-and-keys.md#keys-without-access). Either way they have to
connect their accounts again. The
[audit keys](audit.md#audit-keys) they made as an admin go on working, whether
you disable them or take their admin mark: `GET /api/v1/audit-keys` shows who
made each (`created_by`), so revoke those they may still have. Nobody
can remove their own admin mark or disable themselves, so there is always an
admin left. A `PATCH` with several is all or nothing.

### Admins and auditors

**An admin** has the admin mark, or is in one of the groups in
`SEKISHO_ADMIN_GROUPS`.

**An auditor** has the auditor mark, or is in one of the groups in
`SEKISHO_AUDITOR_GROUPS`. They
[read and export everyone's audit records](audit.md#who-reads-what), and each
read is on the record. That is all: they change nothing, and everywhere else
they are a person like any other. Only an admin gives or takes the mark, and may
do so for themselves too, since it takes nothing from them: an admin reads all
of the audit without it. Someone who is no longer an auditor reads only their
own records from their next request on.

An agent is never either. A program reads the audit with an
[audit key](audit.md#audit-keys).

### You

`GET /api/v1/me` answers who you are: your ID, email, name, whether your
account is local, whether you're an admin or an auditor (`admin`, `auditor`: by
the mark or a group), and every group you're in. An admin reads all of the audit
even where `auditor` is `false`.

You can also read [the audit records](audit.md#who-reads-what) of what you did,
and of what was done to you, such as an admin revoking your key or ending your
session: `GET /api/v1/audit/events` and `/calls`, or `sekisho audit export`.
Who did it is there, but not from where.

## Groups

Sekisho's own groups sit beside identity providers' groups. Either can be
in an environment's `access_groups`, in `SEKISHO_ADMIN_GROUPS` or in
`SEKISHO_AUDITOR_GROUPS`.

| Call | What it does |
|---|---|
| `POST /api/v1/groups` with `{"name": "data"}` | Make a group (1–63 lowercase letters, digits or hyphens) |
| `GET /api/v1/groups` | Every group with its members' user IDs |
| `PUT /api/v1/groups/{name}/members/{user}` | Add someone |
| `DELETE /api/v1/groups/{name}/members/{user}` | Remove someone |
| `DELETE /api/v1/groups/{name}` | Delete a group |

An [agent](agents.md) is added to a group the same way, by its ID: that is
how it gets an environment (the environment's `access_groups` names the
group). Only admins do this, so nobody else widens what an agent reaches. An
agent can't be added to a group named in `SEKISHO_ADMIN_GROUPS` or
`SEKISHO_AUDITOR_GROUPS`: 422 on `user`.

Being in a group can make someone [an admin or an
auditor](#admins-and-auditors). An admin can't remove themselves from, or
delete, the group that alone makes them an admin (409): another admin can.

Each person who joins or leaves a group is an [audit
record](audit.md#changes) about that person, also when the group is deleted.

## Offboarding

`POST /api/v1/users/{id}/offboard` removes someone in one step, all or
nothing: it disables them, ends their sessions (and cuts their running
streams), revokes their keys and their
[MCP connections](mcp.md#connecting-your-accounts), and hands their environments and
[catalog entries](catalogs.md#owners) to `new_owner`:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/users/USER_ID/offboard \
  -d '{"new_owner": "NEW_OWNER_ID"}'
```

`new_owner` is needed when they own environments or catalog entries, added
catalog sources, or turned [Git mode](environments-and-keys.md#git-mode)
on (the refusal names them all), and must be someone else who isn't
disabled. The answer lists `ended_sessions`, `revoked_keys`,
`handed_over` (the environments), `handed_over_entries` (the entries, as
`<kind>/<source>/<name>`, such as `skills/team/pdf`),
`handed_over_sources` (the sources whose new entries are now the new
owner's), `handed_over_git_mode` (environments Git mode creates are now
theirs), and
`dex_refresh_revoked`: whether Dex
dropped their sign-in too. It is `false` when Dex couldn't be reached;
Sekisho's part is done anyway. Nobody can offboard themselves.

Their audit records, calls and daily totals stay, with their name, until they
are [old enough](audit.md#how-long-records-are-kept).

The agent keys the person made are revoked too, and stay revoked if they
come back ([Keys an agent owns](environments-and-keys.md#keys-an-agent-owns)).
`revoked_agent_keys` lists each as `{"key", "agent"}`. `agents` names every
agent the person held a level on, directly or through a group, and who is
left to run it: each entry has `agent`, `run` and `manage` (the people, as
`{"user": id}`, and groups, as `{"group": name}`, who still hold that level),
and `admins_only`, which is `true` when nobody but the admins can Run or
Manage the agent now. It is the list to read before the person's agents are
left without an owner.

The [audit keys](audit.md#audit-keys) they made go on working, so that a SIEM
doesn't stop unnoticed. `audit_keys_made` lists the active ones, each as
`{"id", "name", "expires_at"}`. The person may have kept a token, so replace
each key and revoke the old one.
