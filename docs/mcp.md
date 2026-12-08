# MCP

Each environment has one MCP endpoint that coding tools sign in to
themselves: `SEKISHO_GATEWAY_URL` followed by `/env/<environment>/mcp`.
Through it a tool uses the environment's remote servers, with your own
account where a server needs one. What the endpoint accepts and refuses is
in [The gateway](gateway.md#mcp-requests).

## Using the endpoint

Give a tool the endpoint's URL, and let it sign in, or send an
[environment key](environments-and-keys.md#environment-keys) as a bearer
token. `sekisho use` doesn't set the endpoint up yet.

Limits:

- Connecting or disconnecting an account ends your running sessions, so
  that the tool lists the tools again. A tool that doesn't do that (Cursor
  was seen not to) shows a newly connected server only after a restart.
- Servers' own instructions are dropped: they would go into the model's
  prompt from a server nobody reviewed.

## How a client registers

All are public clients: no secret, and PKCE with S256 at sign-in. None may
use the device flow.

### Pre-registered

| `client_id` | Redirect address (any port) |
|---|---|
| `sekisho-claude-code` | `http://localhost/callback` |
| `sekisho-gemini-cli` | `http://localhost/oauth/callback` |
| `sekisho-qwen-code` | `http://localhost/oauth/callback` |
| `sekisho-opencode` | `http://127.0.0.1/mcp/oauth/callback` |
| `sekisho-kilo-cli` | `http://127.0.0.1/mcp/oauth/callback` |
| `sekisho-pi` | `http://127.0.0.1/callback` |
| `sekisho-copilot-cli` | `http://127.0.0.1/` |

The addresses were read from each tool at the version the
[CLI page](cli.md#the-tools-tested-end-to-end) lists; Copilot CLI is closed
source, so its address comes from a report on its issue tracker. No sign-in
by a real tool has been tried. Codex has no pre-registered client, since the
address it uses depends on the server's URL.

### A client ID metadata document

`client_id` may be an `https` URL with a path, without a user name,
fragment or dot segments. Sekisho fetches the JSON document there: at most
5 KiB, within 5 seconds, from a public address, following no redirect. It
must have:

- `client_id`, equal to that URL;
- `client_name`, 1 to 64 visible characters;
- `redirect_uris`, at least one.

A `client_secret`, or a `token_endpoint_auth_method` other than `none`, is
refused. A document is kept for its `max-age`, at least 5 minutes and at
most 24 hours, and at most 1,000 are kept. When one can't be fetched, the
token endpoint answers 503 `temporarily_unavailable`.

### Dynamic registration

`POST /oauth/register` (RFC 7591), for clients that support neither of the
above; MCP has deprecated it.

```sh
curl -s -H 'content-type: application/json' \
  -d '{"client_name":"Editor","redirect_uris":["http://localhost/callback"]}' \
  https://sekisho.example.com/oauth/register
```

The body is at most 4 KiB, with 1 to 10 `redirect_uris`, each `https` or
`http` on this computer. `client_name`, if given, is 1 to 64 visible
characters. The answer (201) has a random `client_id`. Refusals are 400
`invalid_client_metadata` or `invalid_redirect_uri`.

Anyone may call it, so it is limited:

| Limit | At once | Then |
|---|---|---|
| Per client address, every request | 80 | 1 every 10 s |
| Per Sekisho replica, valid requests | 300 | 1 every 5 s |

Beyond either, it answers 429 with `Retry-After`. There is no limit on how
many clients exist. One that never got a session is removed after 24 hours,
others 30 days after their last use.

Behind a proxy or load balancer, list it in
[`SEKISHO_TRUSTED_PROXIES`](running.md#settings), or everyone shares the
proxy's one allowance.

## Signing in

A client uses the authorization code flow with PKCE and names the endpoint
its tokens are for in `resource` (RFC 8707):
`SEKISHO_GATEWAY_URL` followed by `/env/<environment>/mcp`. A missing,
repeated or different value is refused with `invalid_target`. The token
request may leave `resource` out, but can't change it.

After signing in through Dex, the person sees two pages:

1. **Approve an application:** the client's name, the host the answer goes
   to, the environment and their own email address, with *Approve* and
   *Deny*. For a metadata document it also shows the document's host and says
   Sekisho can't check the name. For a client with no `https` redirect
   address it warns that any program on the computer can claim to be it:
   approve only a sign-in you started.
2. **Connect your accounts:** the environment's servers that use the
   person's own account, with a link to
   [connect](#connecting-your-accounts) each one not connected yet, the
   scopes it is capped at, and *Continue*. Connecting comes back to this
   page. Without such servers it is skipped.

The client gets a code only after that. *Deny* answers `access_denied`. The
pages work for 10 minutes, once, and only in the browser that signed in.

Someone who may not use the environment gets the same page as for one that
doesn't exist, and can only go back to the application.

### What the token can do

Its `aud` is that one endpoint, so the API and the gateway's other routes
refuse it. Access tokens and refresh tokens work as
[for the CLI](people-and-sign-in.md#tokens). Sekisho checks the person's
access again when the client exchanges the code and at every refresh; once
it is gone, the answer is `invalid_grant`.

### Ending it

`sekisho logout` ends the CLI's session, not a tool's. A tool's session ends:

- when the tool signs out through `/oauth/revoke`, if it does that;
- when an admin disables or [offboards](people-and-sign-in.md#offboarding)
  the person;
- after 30 days without a refresh.

## Connecting your accounts

Some servers act as you: they sign you in with OAuth, or take a header
value of your own, such as a personal token. You connect each one once, and
Sekisho keeps what it gets sealed. The coding tool never sees it.

Ask for a link, naming the environment and the server's name on its
endpoint, then open it in your browser:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/me/connections \
  -d '{"environment": "team", "server": "issues"}'
```

The answer has `url` and `expires_at`. It is 404 for a server or an
environment you can't use, and 409 with the reason when the server needs no
connection or Sekisho can't sign in to it.

**The link** works once, for 10 minutes. It sends you to sign in to
Sekisho first, and only the person who asked for it can use it: if someone
else signs in, nothing is connected and the link stops working. So a link
sent to somebody else can't attach their account to yours. After that:

- for OAuth, you sign in at the server, which sends you back to
  `<public URL>/connect/callback`. Only the browser that started can
  finish;
- for a personal header, Sekisho shows a form for the value: at most 4 KiB
  of visible ASCII. A server may ask for one such header, not more.

`GET /api/v1/me/connections` lists yours: the server, its source and URL,
the `scopes` the server granted, and `needs_sign_in` when it has to be
connected again. A connection belongs to a server's URL and scope cap, so
changing either means connecting again.

`DELETE /api/v1/me/connections/{id}` removes one. Sekisho then asks the
server to revoke the tokens, and answers `{"revoked": true}` if it did.
With `false`, the connection is gone from Sekisho, but a token may still
work at the server (a server without revocation, or a personal header):
remove it there if that matters. Connections of someone disabled or
offboarded, and those of a server that is removed, are revoked in the
background.

### Scope caps

An entry's [`oauth_scopes`](catalogs.md), narrowed by the
[environment](environments-and-keys.md#oauth-scopes), is the most Sekisho
asks a server for. With a cap of `[read:issues]`:

- a server that supports `read:issues` and `admin` is asked for
  `read:issues` only;
- a server that requires `admin` is refused, naming the scope and the cap;
- a server that grants more than was asked has its tokens revoked, and
  nothing is stored.

Scopes are compared as exact strings. `offline_access` is asked for when the
server offers it, so the connection can be refreshed, and doesn't count
against the cap.

### The OAuth client Sekisho uses

In this order:

1. the one an admin gave the server;
2. Sekisho's client ID metadata document,
   `<public URL>/oauth/mcp-client.json`, when the server supports those and
   the public URL is `https`;
3. dynamic registration.

A server whose entry says it needs a pre-registered client uses only the
first. For an admin's client, register `<public URL>/connect/callback` as
the redirect address at the server's authorization server, then:

```bash
curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/catalog/mcp-servers/SOURCE/NAME/oauth-client \
  -d '{"issuer": "https://auth.example.com", "client_id": "…", "client_secret": "…"}'
```

The secret is never returned. If the server later names another issuer,
sign-ins are refused until an admin sets the client again, so a secret never
goes to an authorization server it wasn't registered with. `DELETE` on the
same path removes it.

### How Sekisho knows a server signs people in

An entry's `sign_in: oauth` or `sign_in: none` settles it, and so does a
scope cap or a required pre-registered client. Otherwise Sekisho asks the
server without a credential (`server/discover` or `initialize`, then
`tools/list`):

- it answers: no sign-in;
- it refuses with 401 and publishes usable OAuth metadata: sign-in;
- anything else: unknown, and asked again after 1, 5 and then every 30
  minutes.

A known answer is checked again daily. Servers are asked at the addresses
their source allows (private networks only with
[`allow_private_network`](catalogs.md#sources)), never at Sekisho's own.

## Redirect addresses

- `http` on `localhost`, `127.0.0.1` or `[::1]`. One registered without a
  port matches any port.
- `https` only on a host an admin allowed, and exactly as registered.
- Nothing else: no custom schemes, user names or fragments.

The CLI's own rule is stricter: a loopback IP address and a port.

## Settings

Admins read and replace them with `GET` and `PUT /api/v1/mcp-settings`. A
`PUT` gives all of them:

```json
{
  "allowed_redirect_hosts": [],
  "metadata_document_hosts": null,
  "dynamic_registration": true
}
```

| Field | Meaning | Default |
|---|---|---|
| `allowed_redirect_hosts` | Hosts an `https` redirect address may name | none |
| `metadata_document_hosts` | The only hosts metadata documents are fetched from; `null` for any, `[]` for none | `null` |
| `dynamic_registration` | Whether `/oauth/register` works. Off, it answers 404 and the server metadata doesn't name it | `true` |

Hosts are names alone, without a scheme, port or path.
