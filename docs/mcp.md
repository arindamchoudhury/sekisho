# MCP

Sekisho will give each environment one MCP endpoint that coding tools sign
in to themselves. **That endpoint isn't built yet.** What works today is
everything before it: registering a client, signing in and getting a token
for that endpoint.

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
   person's own account, what Sekisho will ask each for, and *Continue*.
   No server can be connected yet, so this page is skipped.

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
