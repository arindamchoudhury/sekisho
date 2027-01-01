# MCP

Each environment has one MCP endpoint that coding tools sign in to
themselves: `SEKISHO_GATEWAY_URL` followed by `/env/<environment>/mcp`.
Through it a tool uses the environment's remote servers, with your own
account where a server needs one. What the endpoint accepts and refuses is
in [The gateway](gateway.md#mcp-requests).

## Using the endpoint

Give a tool the endpoint's URL, and let it sign in, or send an
[environment key](environments-and-keys.md#environment-keys) as a bearer
token. Over SSH and in CI, give it [`sekisho mcp`](#over-ssh-and-in-ci-sekisho-mcp)
as a local server instead. `sekisho use` sets the endpoint up in each
tool as the server `sekisho-<environment>`, one way or the other
([The CLI](cli.md#the-mcp-endpoint)).

Limits:

- Connecting or disconnecting an account ends your running sessions, so
  that the tool lists the tools again. A tool that doesn't do that (Cursor
  was seen not to) shows a newly connected server only after a restart.
  Of the eight coding tools, through [`sekisho mcp`](#over-ssh-and-in-ci-sekisho-mcp)
  in a run with a prompt, only Kilo CLI listed the new server's tools
  without one ([below](#what-the-eight-tools-do)).
- A server's own instructions reach the model only when its catalog entry
  says `instructions: keep`, and then in a limited form
  ([below](#servers-instructions)): they would go into the model's prompt
  from a server nobody reviewed.
- A server can't send you to a web page (URL-mode elicitation): that could
  be a sign-in Sekisho never sees, and the account it signs in to would be
  the server's to use. The tool is told the endpoint doesn't support it, and
  a server that asks anyway gets a refusal instead. Questions in a form are
  passed on to the tool, and none of the eight answered one in a run with a
  prompt ([below](#questions-and-web-pages)).
- A key [limited to some servers or tools](environments-and-keys.md#narrower-keys) lists only those. A tool of a listed server that it can't see is refused as an unknown tool (JSON-RPC -32602), and a tool of a server it may not reach as a failed send (-32603); neither is asked of the server. A server with a tool list serves tools only: a request for one of its prompts, resources or tasks by name is refused without being sent to the server, and `prompts/list` and `resources/list` still go to every server but their answers are cut down to what the key may see.
- A session belongs to the person who started it
  ([The gateway](gateway.md#whose-a-session-is)). A tool that is given
  someone else's session ID gets 404.
- The endpoint serves MCP 2025-11-25, and speaks 2026-07-28 with a client
  only when every server you reach in the environment speaks it too.
  Otherwise it answers `server/discover` with "method not found", and the
  client falls back to `initialize`. A server that speaks **only**
  2026-07-28 is then left out of the list, and a call to it fails with 404
  "Session not found". To use such a server, give it an environment whose
  servers all speak 2026-07-28.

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
[CLI page](cli.md#the-tools-tested-end-to-end) lists, and each tool has
signed in with its own ([What the eight tools do](#what-the-eight-tools-do)).
Copilot CLI is closed source: its address for `sekisho-copilot-cli` came
from a report on its issue tracker, and a `--global` install of it sent that
address. Codex has no pre-registered client, since the address it uses
depends on the server's URL.

### A client ID metadata document

`client_id` may be an `https` URL with a path, without a user name,
fragment or dot segments. Sekisho fetches the JSON document there: at most
5 KiB, within 5 seconds, from a
[public address](running.md#private-and-refused-addresses), following no
redirect. It must have:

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
| Per client address (an IPv6 address's /64), every request | 80 | 1 every 10 s |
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

`sekisho logout` ends the CLI's session, not a tool's, except for a tool
that uses [`sekisho mcp`](#over-ssh-and-in-ci-sekisho-mcp), whose tokens
belong to the CLI's session. A tool's own session ends:

- when the tool signs out through `/oauth/revoke`, if it does that;
- when an admin disables or [offboards](people-and-sign-in.md#offboarding)
  the person;
- 7 days after it signed in, however much it is used, unless an admin set
  [another limit](people-and-sign-in.md#how-long-a-session-lasts); the tool
  then signs in again.

The tool's open streams end with it, within about a second, and so do those
of a key that is revoked or suspended
([While a request runs](gateway.md#while-a-request-runs)). Someone who may no
longer use the environment has their streams there cut too, though the tool
stays signed in until its next refresh. When a session's
time is up, they are cut within about a minute. What runs with nobody at the
keyboard to sign in again should use an
[environment key](environments-and-keys.md#environment-keys).

## What the eight tools do

Each of the eight coding tools signed in to an environment's endpoint with
its own flow in the end-to-end tests, with a script standing in for the
person's browser at Sekisho's sign-in pages. It then listed the endpoint's
tools to its model and called one, and the server behind the endpoint was
called with what the model sent. This is `sekisho use --mcp-sign-in tool`,
at the versions the [CLI page](cli.md#the-tools-tested-end-to-end) lists:

| Tool | How it signs in | Registers as | Redirect address | Checks `iss` |
|---|---|---|---|---|
| Claude Code | `claude mcp login <server>`, which wants a terminal | a [metadata document](#a-client-id-metadata-document), `https://claude.ai/oauth/claude-code-client-metadata` | `http://localhost:<port>/callback` | yes |
| Codex | `codex mcp login <server>` | a metadata document, `https://chatgpt.com/oauth/codex/client.json` | `http://127.0.0.1:<port>/callback` | yes |
| Gemini CLI | in a run with a prompt it asks `[Y/n]`, then signs in | [dynamic registration](#dynamic-registration): it ignores the client ID in its settings | `http://localhost:<port>/oauth/callback` | yes |
| OpenCode | `opencode mcp auth <server>` | `sekisho-opencode` | `http://127.0.0.1:19876/mcp/oauth/callback` | no |
| Kilo CLI | `kilo mcp auth <server>` | `sekisho-kilo-cli` | `http://127.0.0.1:19876/mcp/oauth/callback` | no |
| Pi | `pi mcp login <server>` | `sekisho-pi` | `http://127.0.0.1:<port>/callback` | yes |
| Copilot CLI | no command: an interactive session starts it | a project install: a metadata document, `https://github.com/copilot/cli/client-metadata.json`; `--global`: `sekisho-copilot-cli` | project: `http://127.0.0.1:<port>/callback`; `--global`: `http://127.0.0.1:<port>/` | yes |
| Qwen Code | not in a run with a prompt: in a session, `/mcp`, the server, *Authenticate* | `sekisho-qwen-code` | `http://localhost:7777/oauth/callback` | no |

*Checks `iss`* is what happened when the callback named another issuer
than Sekisho (RFC 9207, the answer a mix-up attack would give): a tool that
checks refused it and didn't sign in; OpenCode, Kilo CLI and Qwen Code
signed in anyway. Sekisho names itself in every callback and says in its
metadata that it does, which is all it can do.

Other things a person meets:

- **Copilot CLI connects late.** Signed in with its own flow, a run with a
  prompt connects to the endpoint without the token first, then with it. A
  tool call that comes before it has connected again fails inside Copilot
  CLI, with `MCP server "…" requires authentication`, and never reaches
  Sekisho. With a scripted model, which answers at once, the test failed
  four times in five; with the model waiting 3 seconds it passed five times
  in five. A real model takes a while to answer, but this wasn't tried with
  one. Through `sekisho mcp` it didn't happen.
- **A folder is trusted first.** Claude Code, Codex, Gemini CLI, Pi and
  Copilot CLI use a project's MCP server only once the person has said yes
  to the folder, and Qwen Code once they have run `qwen mcp approve
  <server>`. OpenCode and Kilo CLI ask nothing.
- **How the model is shown the tools.** Claude Code keeps an MCP server's
  tools behind its search tool (`ENABLE_TOOL_SEARCH=false` lists them),
  Codex offers one tool per server that holds them, Pi offers one tool
  that runs a script, which searches and calls them, and Qwen Code offers
  `tool_search` and `tool_call` unless the server's entry says
  `alwaysLoadTools: true`, which `sekisho use` doesn't write. Gemini CLI,
  OpenCode, Kilo CLI and Copilot CLI list each tool by name.
- **Over SSH, all eight work through the bridge.** After `sekisho login
  --no-browser` and `sekisho use` in an SSH session, each tool started
  `sekisho mcp`, listed the tools and called one, with no sign-in address
  and no port forwarded. With no keyring, `sekisho run` signs the person in
  with a device code for Codex, Gemini CLI, OpenCode, Kilo CLI, Pi and Qwen
  Code. Claude Code isn't started by `sekisho run`, and Copilot CLI doesn't
  hand a run's variables to its servers ([The CLI](cli.md#the-mcp-endpoint)),
  so those two have the environment's key there.
- **A server connected mid-session.** With the model's first call to a tool
  that takes 20 seconds, the person connected an account at a second server
  meanwhile, and the model's next call was to that server's tool. In a run
  with a prompt, only Kilo CLI found it. The other seven needed a restart,
  and each had the tool in a new run. In some of the tests' runs,
  Copilot CLI's new run still offered its model the old list. An
  interactive session may list again sooner; it wasn't tried.
- **A server that asks for more access.** None of the eight does anything
  with a server's 403 `insufficient_scope`. Pointed straight at a server
  that wants two scopes and whose 401 names none, each tool signed in once
  with no scope, was refused with a 403 naming both, and never asked the
  authorization server again; its call failed. (Codex's own log shows it
  reading the error and giving up.) That is why Sekisho keeps a server's
  403 from the tool and gives it a link instead ([When a server says
  no](#when-a-server-says-no)). It was tried in the runs the tests drive,
  with no one at the keyboard; a tool might ask again in a session.

### With an environment's servers and agents

The rest was tried with each tool through [`sekisho mcp`](#over-ssh-and-in-ci-sekisho-mcp),
in runs with a prompt, with a scripted model in place of a real one. No
interactive session was driven.

- **Keys.** Set up by `sekisho use` with `SEKISHO_KEY`, each tool reached
  only the servers that need no sign-in with a key made without
  `personal_connections`, and acted as the key's owner with one made with
  it, until the account was disconnected or the key revoked.
- **Agents.** Each listed an environment's agent, asked it and got the
  answer. Codex also waited out an agent that took 5 minutes 30 seconds:
  the call said "still working" after 270 seconds, `sekisho_agent_result`
  gave the answer about 340 seconds after the first call, and the message
  was sent once. It did so both through the bridge and with its own
  sign-in.
- **A token revoked at the server.** After a connected server stopped
  accepting the token, each tool's first new run had `sekisho_connect` for
  that server, between 2 and 14 seconds after the run began.

#### Questions and web pages

A server that asked for a web page to be opened got none of the eight tools
to show it: each got Sekisho's error, without the address.

A question in a form reached no one in these runs: Claude Code answered
"cancel", Codex and Copilot CLI "decline", and Gemini CLI, OpenCode, Kilo
CLI, Pi and Qwen Code "method not found". Whether they ask you in an
interactive session wasn't tried.

#### Instructions and protocol versions

A server kept with [`instructions: keep`](#servers-instructions) had its
text in the model's requests in Claude Code, Codex, Gemini CLI, OpenCode,
Kilo CLI and Qwen Code. Copilot CLI and Pi didn't pass it to the model. A
server without it never had its text reach a model, in any of the eight.

Codex and Gemini CLI spoke MCP 2025-06-18 and the other six 2025-11-25, so
none of them needs 2026-07-28.

#### Long names

Each tool builds its own name for a tool from the server's name in its
settings (`sekisho-<environment>`), the server's name on the endpoint and
the tool's. With an environment, a server and an agent each named with 63
characters:

| Tool | What it does with a long name | Result |
|---|---|---|
| Claude Code | leaves out a tool whose full name, `mcp__sekisho-<environment>__<server>_<tool>`, is over 128 characters | those tools are missing |
| Codex | cuts it to 50 characters, ending in a hash | works |
| Copilot CLI | cuts it to 64 | works |
| Gemini CLI | cuts it to 63 | works |
| Qwen Code | cuts it to 63 | works |
| Kilo CLI, OpenCode | send it uncut (147 characters) | the scripted model took it; a real model's API may refuse it |
| Pi | keeps names inside its script tool | works |

So for Claude Code, keep the environment's, server's and tool's names to 112
characters together, and an environment's and an agent's to 101.

## Over SSH and in CI: `sekisho mcp`

A tool's own sign-in sends the browser back to `localhost`, which over SSH
is the remote machine, not the one with your browser; and in CI nobody
signs in. For both, the tool starts `sekisho mcp` as a local MCP server
(stdio), and the bridge forwards everything to the environment's endpoint
with a token of its own:

```json
{"mcpServers": {"sekisho-team": {"command": "sekisho", "args": ["mcp", "team", "--tool", "claude-code"]}}}
```

`--tool` names the coding tool to the gateway as
[`x-sekisho-tool`](gateway.md#which-coding-tool-made-a-call): `claude-code`,
`codex`, `gemini-cli`, `opencode`, `copilot-cli`, `pi`, `qwen-code` or
`kilo-cli`. `sekisho use` writes this entry for each tool over SSH and
with `SEKISHO_KEY`, or with `--mcp-sign-in cli`, and passes it the
variables it needs by name ([The CLI](cli.md#the-mcp-endpoint)).

The endpoint's address comes from Sekisho's
[delivery document](environments-and-keys.md#what-sekisho-use-reads) for
the environment, never from the arguments, the folder or its lock file,
which a repository could carry. It must be `https`, or plain HTTP to this
computer, and a redirect is never followed.

### Signing in over SSH, from start to finish

1. On the remote machine, sign in with a device code:

   ```bash
   sekisho login --device https://sekisho.example.com
   ```

   It prints a code and a link. Open the link on your own computer, check
   the code and sign in there. Nothing comes back to a port, so no port
   is forwarded.
2. Add the entry above to the tool's MCP settings on the remote machine,
   and start the tool as usual.
3. To use a server that acts as you, connect your account: ask the tool to
   run `sekisho_connect`, or [ask for a link](#connecting-your-accounts)
   with `curl` and `sekisho token`. Open the link on your own computer. The
   server's sign-in returns to Sekisho's `/connect/callback`, not to
   `localhost`, so it finishes in that browser, whichever machine it is on.
   Connecting ends the tool's session at the gateway; the bridge starts a
   new one by itself and tells the tool its list of tools changed, so the
   new server's tools appear without a restart, in tools that act on that
   notice.

Without a credential store on the remote machine (see
[Where tokens are kept](cli.md#where-tokens-are-kept)), `login` refuses;
inside [`sekisho run`](cli.md#starting-a-tool-with-sekisho-run) the run
signs you in with a device code and the bridge asks the run for tokens.

### In CI

Set `SEKISHO_URL` and `SEKISHO_KEY`, best [an agent's
key](environments-and-keys.md#keys-an-agent-owns): it belongs to no person and
starts read-only. The bridge sends the key as it is, and no file holds it. A key
reaches its own environment's servers. Only a person's key can use [personal
connections](environments-and-keys.md#environment-keys), and only when it was
made with them.

### Its token

With a session, the bridge
[exchanges](people-and-sign-in.md#a-token-for-one-mcp-endpoint) the CLI's
access token for one that works on this endpoint alone and expires no
later. It keeps the token in memory and gets a new one when under 2
minutes are left. On a 401 it gets a new one and tries once more, since a
refused request didn't run. When you log out, or the session ends
otherwise, the bridge's open streams end within about a second (within
about a minute when the session's time is up) and each request gets the
sign-in error below; after `sekisho login` the same process works again, so
**the tool needn't restart**.

### What it speaks

The bridge speaks MCP 2025-11-25 and earlier, as a local server older
than a new tool. It answers `server/discover` itself with "method not
found", so tools that ask fall back to `initialize`. Every other message
goes to the endpoint unchanged, one POST each, and fields the bridge
doesn't know survive both ways. Messages that arrive before `initialize`
is answered wait for it; after that, requests run at the same time.
`notifications/cancelled` is passed on. After `initialized`, the bridge
opens the endpoint's GET stream for messages the server sends unasked,
and opens it again after a drop.

Each line on stdin is one JSON-RPC message, at most 2 MiB. A batch, a line
that isn't a JSON object or a longer line gets an error and isn't sent.

Two limits follow from the older version:

- **No MCP tasks.** A tool gets plain calls; a long call to an agent
  stops waiting and gives a `conversation_id`, whose result
  `sekisho_agent_result` gives ([Asking an agent](#asking-an-agent)).
- **Servers that speak only MCP 2026-07-28 aren't reachable** through it.
  A tool that speaks 2026-07-28 and signs in itself reaches them, in an
  environment whose servers all speak it
  ([Using the endpoint](#using-the-endpoint)).

When the gateway has forgotten the session (after a restart, or after you
connect an account), the bridge starts a new one once, sends the waiting
requests again and says the lists changed. State a server kept for the old
session, such as subscriptions, is gone.

### Its errors

A request the bridge can't send gets a JSON-RPC error with one of these
codes, and the tool shows the message:

| Code | Meaning |
|---|---|
| `-32060` | Sign in again: run `sekisho login` (`--device` over SSH). The next request tries again |
| `-32061` | The connection dropped after the request was sent: it **may have run**. The bridge never sends it twice; check before trying again |
| `-32062` | Sekisho or the gateway can't be reached, refused the environment, or forgot the session again right after a new one. The message says which |
| `-32700` | A line that isn't UTF-8 or JSON |
| `-32600` | A batch, a line that isn't an object, or one over 2 MiB |
| `-32601` | `server/discover` |

### Its log and stopping

Only MCP messages go to stdout. The log goes to stderr, prefixed
`sekisho mcp:`, and never holds a token or what a message says.
`SEKISHO_MCP_LOG` sets how much: `off`, `error` (the default), `info` or
`debug`.

When stdin closes, or on SIGTERM or Ctrl+C, the bridge closes its streams,
asks the gateway to end the session and exits within 2 seconds, whether
or not the gateway answers.

## Connecting your accounts

Some servers act as you: they sign you in with OAuth, or take a header
value of your own, such as a personal token. You connect each one once, and
Sekisho keeps what it gets sealed. The coding tool never sees it.

From the CLI ([`sekisho connections`](cli.md#your-accounts-at-mcp-servers-sekisho-connections)):

```bash
sekisho connections                       # what you have connected, everywhere
sekisho connections connect team issues   # opens a one-time link in your browser
sekisho connections disconnect team issues
```

Through the API, ask for a link, naming the environment and the server's
name on its endpoint, then open it in your browser:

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

`GET /api/v1/me/environments/{name}/connections` lists, for one
environment you may use, each server that signs people in: its name on
the endpoint, `source`, `url`, and your `connection` as above, or `null`.
It is 404 for an environment you can't use. Like the routes above, it
takes a signed-in person, not an environment key.

`DELETE /api/v1/me/connections/{id}` removes one. Sekisho then asks the
server to revoke the tokens, and answers `{"revoked": true}` if it did.
With `false`, the connection is gone from Sekisho, but a token may still
work at the server (a server without revocation, or a personal header):
remove it there if that matters. Connections of someone disabled or
offboarded, and those of a server that is removed, are revoked in the
background.

Losing access to an environment doesn't remove a connection. Sekisho refuses
your requests to that environment, so nobody uses the connection there, but it
stays in your list with its tokens. It still works through another environment
you may use that has the same server, URL and scope cap, and works again if you
get your access back. To end it, delete it by its ID as above.

Connecting an account, a refusal to connect one, and each connection that ends
are [audit records](audit.md#sign-ins-sessions-and-accounts). When Sekisho ends
a connection, its record says why and who caused it: an admin who changed the
server's scope cap, for example.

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

The issuer is an `https://` URL without a user name, password, query or
fragment (400 otherwise), kept exactly as you type it, since it is compared as
text with the one the server names. The secret is never returned. If the
server later names another issuer, sign-ins are refused until an admin sets
the client again, so a secret never goes to an authorization server it wasn't
registered with. `DELETE` on the same path removes it.

### How Sekisho knows a server signs people in

An entry's `sign_in: oauth` or `sign_in: none` settles it, and so does a
scope cap or a required pre-registered client. Otherwise Sekisho asks the
server without a credential (`server/discover` or `initialize`, then
`tools/list`):

- it answers: no sign-in;
- it refuses with 401 and publishes usable OAuth metadata: sign-in;
- it answers anything else, or nothing: unknown;
- its host doesn't resolve, or is at an address its source doesn't allow, or
  is Sekisho's own: it can't be used, and Sekisho sends it nothing.

In the last two cases the server is left out of the tools, and checked again
after 1, 5 and then every 30 minutes. A known answer is checked again daily.
Two kinds of server stay in the tools: one that takes a header of each person's
own, when the answer is unknown, and one whose refusal of a call turned sign-in
on (below), whatever a later check finds. That one is checked daily.

When the entry settles the sign-in, Sekisho checks only the server's host and
address, soon after the entry is new or its URL changes, then daily. This check
sends the server nothing ([listing its tools](agents.md#what-an-agent-may-call)
is separate). A server at an address its source doesn't allow, or at Sekisho's
own, is left out of the tools and checked again after 1, 5 and then every 30
minutes. It comes back once its address passes; editing `sign_in` doesn't bring
it back sooner. A host that doesn't resolve is checked again at the same times,
and until it does the server stays as it was: in the tools, or out of them if it
was left out before.

Whenever a server's host or address fails a check, Sekisho logs a warning with
the server's name, its source and the reason ([Logs](running.md#logs)).

Sekisho looks for servers to check every 30 seconds, so a new entry, or one set
back to `sign_in: auto`, usually stays out of an environment's tools for up to
that long. One that settles the sign-in is in at once, and leaves if its address
is refused. Servers are asked at the addresses their source allows (private
networks only with
[`allow_private_network`](catalogs.md#sources); [which addresses are
private](running.md#private-and-refused-addresses)), never at Sekisho's own.

A server that lists its tools to anyone but refuses a call is found out by
its first refusal: when its 401 names usable OAuth metadata, sign-in is
turned on for it, and the person who was refused gets a link (see below).
A challenge Sekisho can't read cleanly (a parameter given twice, a quote
that never ends, scopes that aren't scope names, more than 8 KiB) is not
believed at all.

## Sekisho's own tools

Sekisho's own server sits beside the environment's servers on the same
endpoint. The gateway gives its tools the prefix `sekisho_`, as it does
for any server. A client sees these, and only what the caller may use:

| Tool | Offered when | What it does |
|---|---|---|
| `sekisho_ask_<agent>` | The environment lists the [A2A agent](a2a-agents.md), and the caller may call it: it isn't a [Sekisho agent's address](a2a-agents.md#who-may-call-an-agent), or the caller is a person who holds Call on that agent | Sends `message` to the agent, and `conversation_id` to continue a conversation |
| `sekisho_agent_result` | The caller may call any agent the environment lists | Gives the result of a conversation whose call stopped waiting: `conversation_id` |
| `sekisho_connect` | The caller is a person's tool, not a key, and a server needs sign-in that they haven't given | Without `server`, names the servers to connect. With it, gives the link ([Connecting your accounts](#connecting-your-accounts)) |

A key gets no `connect`, with or without `personal_connections`: a key
can't sign in. Nothing of Sekisho's is listed in an environment with no
agents and nothing to connect.

Each tool says what it does in its annotations: `sekisho_connect` and `sekisho_agent_result` are `readOnlyHint: true`, and an ask tool is `readOnlyHint: false` and `openWorldHint: true`, since an agent may act on the world.

A key [limited to some agents](environments-and-keys.md#narrower-keys) gets an ask tool, and `sekisho_agent_result`, for those agents only; a conversation with another agent is answered as if it were not there.

A tool's description is `Agent: ` and the agent's own card description and
skills, cut at 2,000 characters. The full name of an ask tool is
`sekisho_ask_` and the agent's name, which may have 63 characters, and a
coding tool puts its own prefix in front: keep agent names short
([Long names](#long-names)).

### Asking an agent

Every request is checked as the [A2A route](a2a-agents.md#what-may-be-asked)
checks one, on the exact bytes Sekisho sends, and the agent gets the same
things: its own credential, a [token that says who is
calling](a2a-agents.md#telling-the-agent-who-calls) only when its entry says
so, and nothing of the person's credentials. A request that would be refused
is a tool error and nothing is sent. Sekisho connects only to addresses
the entry's source allows: a
[private one](running.md#private-and-refused-addresses) needs the source's
`allow_private_network`, and Sekisho's own address is never allowed.

**Conversations.** When an agent gives a task or a context, Sekisho keeps
them under a conversation ID of its own, and the tool's answer says
`conversation_id: <id>`. Pass it back to continue. The ID belongs to the
person, the agent and the environment: anyone else's, one that was never
made and one that is gone all get the same error. The agent's own IDs are
never shown to the model. A conversation lasts 30 days after its last use.
An agent that answers with a message and no task has no conversation.

**What comes back.**

- Text is text. A part holding data is given as JSON text, and also as the
  result's `structuredContent`.
- A file of at most 256 KiB comes embedded. A larger one is left out, and
  the answer says so. A file given by an `https` URL is a resource link;
  any other URL is not linked, since a model may follow it.
- An answer over 1 MiB is cut, with a note saying so.
- `input-required` is a normal answer: the agent's question, and the
  conversation ID to answer in. `failed`, `canceled`, `rejected` and
  `auth-required` are tool errors, with what the agent said.

**Long calls.** A call waits up to 270 seconds. A client that sent a progress
token gets a progress note at least every 20 seconds. If the agent isn't done,
the call ends with "still working", and the conversation ID: call
`agent_result` with it, as often as wanted. The message is sent once.
The gateway waits up to 300 seconds for a reply on the endpoint (agentgateway's
own default is 10), so a call to Sekisho's tools can last its 270 seconds.

A client that declares the MCP tasks extension is given a task after 10 seconds
instead: see [long calls as MCP tasks](a2a-agents.md#long-calls-as-mcp-tasks).

**What is not cancelled.** A client that cancels a call, or goes away,
stops waiting: Sekisho doesn't send `CancelTask`, so the agent's work goes on
and `agent_result` finds it. Shutting Sekisho down ends calls as the 270
seconds do. A call ends within about two seconds of the person losing access
to the environment, a key being revoked or suspended, or the agent being
quarantined or removed.

### How Sekisho notices a connection that stopped working

A server can end a token without telling Sekisho. So when a client sends
`initialize`, `server/discover` or `tools/list` to Sekisho's own server,
Sekisho asks each server the caller has an account at, in the background
(the answer to the client isn't delayed). A connection is checked at most
once every 10 minutes, however many replicas there are.

- 401: the connection needs a sign-in at once (Sekisho doesn't try the
  refresh token first), and the next session doesn't list that server but
  offers `connect`, which names it. As for any 401, one within 30 seconds of
  connecting is ignored.
- 403 `insufficient_scope`, for scopes within the [cap](#scope-caps): the
  connection remembers them, as for a call.
- Anything else, a slow server included, changes nothing.

A key without `personal_connections` causes no check of a server that needs
sign-in, and no token is ever sent to an address the source doesn't allow.

### Servers' instructions

A server's `instructions` are text it writes for the model. They reach the
model only for an entry with `instructions: keep`, and only through a check
like the one above, so they arrive in the session after the first:

- A server that needs no sign-in is read once for everyone. One that needs
  sign-in is read with the person's own account, and kept for that person
  only; disconnecting removes it.
- Text over 4,096 UTF-16 units, or holding hidden characters (zero-width,
  bidirectional or tag characters), is kept as nothing.
- The answer to `initialize` puts each kept server's text under a
  `[<server>]` heading, in the order of the names, so a server can't pass
  its text off as another's: a line of its own that starts with `[` gets a
  space put before it. The whole is at most 4,096 UTF-16 units. A text
  that doesn't fit whole is left out, not cut, and a last line names it.

## What is recorded

Each `tools/call` on the endpoint is [one record](audit.md#mcp-and-agent-calls):
who called which tool of which server, and how it went. It keeps the status
the server sent, also where Sekisho answers the client in other words
([below](#when-a-server-says-no)), and never the arguments or the result.
Where the server is down or Sekisho had no token for it, the record has no
server status. Where the gateway refuses a request itself because it isn't
well-formed MCP, the record usually shows the gateway's status as the server's
([the known cases](audit.md#mcp-and-agent-calls)). A call to a tool that the
caller isn't granted is recorded as a refusal too. A call that ends without a
complete answer, because the server is down, its stream broke off or the client
left, is `unknown`. Lists, prompts, resources and starting a session aren't
recorded. [Reading and exporting](audit.md#reading-and-exporting) says how to
read the records.

## When a server says no

When a server refuses a call, or Sekisho can't get the token the server
needs, the tool gets an error written by Sekisho, never what the server said.
It is the tool's own error (HTTP status 200: the call failed, not the
session), so a model reads it and can tell you what to do.

A tool you signed in is you, so it gets a link where one helps. A key can't
sign in: it gets the same news without a link, and says that the key's owner
has to connect the server in Sekisho.

| What happened | What the person is told | What Sekisho does |
|---|---|---|
| A server you connected says 401 | It no longer accepts your sign-in; a link to connect it again | Marks the connection as needing a sign-in, unless it was made or changed less than 30 seconds ago: a call made before the gateway had the new config goes without the token, so that 401 says nothing about it. The message and link are given either way |
| A server that listed tools to anyone says 401 to a call | The same, with a link | Turns sign-in on for the server, if its metadata is good |
| 401, and Sekisho can't sign in to the server | It refused, Sekisho can't sign you in, ask an admin to check the server | Nothing |
| 403 `insufficient_scope`, for scopes within the [cap](#scope-caps) | It needs more access than you gave it, and which; a link that asks for those | Remembers the scopes. The connection keeps working until you use the link |
| 403 `insufficient_scope`, for scopes beyond the cap | It needs more than Sekisho may give, which scopes and what the cap is; ask an admin. No link | Logs a warning for the admin and [records](audit.md) `mcp.scope_beyond_cap` |
| Any other 403 | It refused, so your account may not be allowed; ask an admin if it should be | Nothing. What the server said stays out of the message |
| No token to send: not connected, a sign-in that has ended, or an expired token with no refresh token | It needs you to sign in (again); a link | The connection is marked as needing a sign-in |
| Sekisho got no answer from the server | Try again, and ask an admin if it keeps failing | Nothing |
| The server asks you to open a web page | It asked, and Sekisho doesn't allow that; where signing in would help, a link to do it | Nothing |
| The server answers with a redirect | Nothing of Sekisho's: the request fails (502) | Logs a warning |
| The server answers with an error status whose body Sekisho can't read, such as a compressed one | Sekisho couldn't get an answer from the server; try again. The status is the server's, except for a 400, 500 or 502 in `text/plain`, which counts as a refusal (status 200) | [What can't be read](gateway.md#when-a-server-says-no) |
| The server's answer can't be read | That Sekisho couldn't get an answer from the server, and to try again | Logs a warning. [What can't be read](gateway.md#when-a-server-says-no) |

Scopes a message names are at most five, cut at 64 characters each, since
the server chose them. After using a link, ask for the call again.

## Trying it with a real server: GitHub

Every test used a mock server. This is the check to run by hand with a real
one, GitHub's remote MCP server, with a read-only cap. Use a GitHub account
you can spare, and note what you see: **none of it has been run**. What
follows about GitHub was read from what GitHub publishes (its MCP server's
and authorization server's metadata, and its documentation, on 2026-12-14),
and may have changed.

What GitHub publishes, and what it means here:

- The server is `https://api.githubcopilot.com/mcp/`. Its path
  `/mcp/readonly` offers only the read tools. A refused call is a 401 with
  `resource_metadata`, as Sekisho expects.
- Its authorization server, `https://github.com/login/oauth`, names no
  registration endpoint and says nothing of client ID metadata documents, so
  neither of Sekisho's first two ways of getting a client
  ([above](#the-oauth-client-sekisho-uses)) is likely to work: the check uses
  a client you register at GitHub, as an admin's client.
- It names no revocation endpoint, so Sekisho can't revoke a token there.
- The scopes the server lists include `read:user`, `read:org`, `read:project`
  and `read:packages`, and also `repo`, which also lets a token write. GitHub's
  scopes can't make a repository read-only, so the read-only guarantee for
  repositories is the `/readonly` path, and the cap's job is to keep `repo`
  and the other write scopes out of what a token is granted.

The steps:

1. At GitHub, register an OAuth App (or a GitHub App) with the redirect
   address `<public URL>/connect/callback`. Keep its client ID and secret.
2. In a catalog source, add the entry, and apply it:

   ```yaml
   apiVersion: sekisho/v1alpha1
   kind: MCPServer
   name: github
   remote:
     url: https://api.githubcopilot.com/mcp/readonly
   sign_in: oauth
   oauth_scopes: [read:user, read:org]
   ```

3. Give Sekisho the client, with GitHub's issuer, as
   [above](#the-oauth-client-sekisho-uses):

   ```bash
   curl -s -X PUT -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
     https://sekisho.example.com/api/v1/catalog/mcp-servers/SOURCE/github/oauth-client \
     -d '{"issuer": "https://github.com/login/oauth", "client_id": "…", "client_secret": "…"}'
   ```

4. List `github` in an environment, and connect your account:

   ```bash
   sekisho connections connect <environment> github
   ```

Then look at each of these, and write down what you saw:

| Look at | What the mock showed, so what to expect |
|---|---|
| GitHub's sign-in page | Asks for `read:user` and `read:org` and nothing else, and not `repo` |
| `sekisho connections`, or `GET /api/v1/me/connections` | `connected`, with the `scopes` GitHub granted. A grant of more than the cap would be refused and nothing stored (here Sekisho can't revoke it, so remove it at GitHub, under Settings, Applications) |
| A coding tool signed in to the environment's endpoint | Lists `github_` tools, and only read ones; a call returns your own data (`github_get_me`) |
| Tokens | Whether GitHub sent a refresh token and when the access token ends: with neither, `needs_sign_in` shows after it ends |
| A second person | Their calls reach GitHub as them, and never with your token |
| `sekisho connections disconnect <environment> github` | `revoked: false`, since GitHub has no revocation endpoint to ask; the grant is still at GitHub until you remove it there |
| Narrowing the cap in the environment to `[read:user]`, then a call | The wider token stops at the next call; connecting again asks for less |

If GitHub refuses Sekisho's registration or token request, note the exact
answer: it is the first real case of a server that differs from the mock.
Linear, Slack and Atlassian's servers haven't been tried either.

## Redirect addresses

- `http` on `localhost`, `127.0.0.1` or `[::1]`. One registered without a
  port matches any port.
- `https` only on a host an admin allowed, and exactly as registered.
- Nothing else: no custom schemes, user names or fragments.

The CLI's own rule is stricter: a loopback IP address and a port.

## Agents and a server's tools

Sekisho asks each MCP server that needs no sign-in for its tool list, about
every 10 minutes, with no person's credential, and keeps a digest of each
tool and whether its annotations say it is read-only. A key that an
[agent](agents.md) owns reaches only those read-only tools until the entry's
owner approves more, and a tool that says one thing and then another never
rejoins the default. A person's key is not affected. The rules, the probe's
limits and the audit events are in [What an agent may
call](agents.md#what-an-agent-may-call).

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
