# MCP

Sekisho will give each environment one MCP endpoint that coding tools sign
in to themselves. **That endpoint isn't built yet, and an MCP client can't
finish signing in:** `/oauth/authorize` checks the client and its redirect
address, then sends it back `access_denied`. What works today is the first
part, registering a client, and its settings.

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
