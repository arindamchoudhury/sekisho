# The gateway

Coding tools call models through agentgateway, at each environment's
routes. Sekisho writes agentgateway's configuration and checks every
request; agentgateway sends it on to the provider with the provider's own
credential, translating between APIs where needed.

## Calling a model

Send the request to the gateway (agentgateway's listener, port 3000) under
the environment's name, with a session token or an environment key as a
bearer token, and the model's name as Sekisho knows it:

```bash
curl -s https://gateway.example.com/env/data-team/openai/v1/chat/completions \
  -H "Authorization: Bearer $SEKISHO_KEY" -H 'content-type: application/json' \
  -d '{"model": "gpt-5", "messages": [{"role": "user", "content": "Hello"}]}'

curl -s https://gateway.example.com/env/data-team/anthropic/v1/messages \
  -H "Authorization: Bearer $SEKISHO_KEY" -H 'content-type: application/json' \
  -H 'anthropic-version: 2023-06-01' \
  -d '{"model": "claude-sonnet-4-5", "max_tokens": 256, "messages": [{"role": "user", "content": "Hello"}]}'
```

The credential must be in `Authorization: Bearer`. agentgateway removes
`Authorization`, `x-api-key`, `api-key` and `x-goog-api-key` before the
provider, so a Sekisho token never reaches a provider, and a provider key a
tool sends is never used.

A client's copy of a header of Sekisho's own never reaches a provider, MCP
server or agent either, and it can't choose an environment, a model or a
caller with one. Those headers are `x-sekisho-env`, `x-sekisho-model`,
`x-sekisho-fields`,
`x-sekisho-key`, `x-sekisho-person`, `x-sekisho-subject`,
`x-sekisho-caller`, `x-sekisho-mcp`, `x-sekisho-mcp-tools`,
`x-sekisho-instructions`, `x-sekisho-tool`, `x-sekisho-tool-version`,
`x-sekisho-session`, `x-sekisho-user-agent`, `x-sekisho-trace`,
`x-sekisho-on-behalf-of`, `x-sekisho-peer` and `x-sekisho-request`. Sekisho
and agentgateway use them between themselves, but for `x-sekisho-tool`, which names the coding tool
that made the call ([below](#which-coding-tool-made-a-call)). An
`x-sekisho-*` header by any other name isn't Sekisho's, and goes on.

[`sekisho use`](cli.md#installing-an-environment) writes these settings
for Claude Code, Gemini CLI and Qwen Code. Claude Code asks `sekisho
token` for its key and sends it as a bearer token. Gemini CLI and Qwen
Code send theirs as `x-goog-api-key` or to any URL they're given, so
[`sekisho run`](cli.md#starting-a-tool-with-sekisho-run) starts them
behind a proxy on the developer's computer, which sends the token as
`Authorization: Bearer`. A tool set up by hand must send its token as
`Authorization: Bearer`, which not every tool does by default.

### Which coding tool made a call

The eight coding tools, set up by
[`sekisho use`](cli.md#installing-an-environment) and, all but Claude
Code and Codex, started by
[`sekisho run`](cli.md#starting-a-tool-with-sekisho-run), name
themselves on every model call in an `x-sekisho-tool` header:
`claude-code`, `codex`, `gemini-cli`, `opencode`, `copilot-cli`, `pi`,
`qwen-code` or `kilo-cli`. It is there so that each call's
[record](budgets-and-spend.md#what-is-kept-of-each-call) names the tool, and
spend and usage can later be reported per tool; a tool's User-Agent alone
can't say this, since Qwen Code sends Claude Code's to every gateway but
Anthropic's.

The header is the client's own, so it never decides access, budgets or
prices: any client can send any value. agentgateway removes it before
the provider, MCP server or agent, so none of them sees it.

Sekisho's `authz` hook reads it on every model, MCP and A2A request, with
a few other things agentgateway shows it:

| Read from | What Sekisho takes |
|---|---|
| `x-sekisho-tool` | the tool: one of the eight names, `other` for any other value, `unknown` without the header |
| `User-Agent` | the tool's version, where the value starts with that tool's own form (such as `claude-cli/<version>`, or Codex's `codex_exec/<version>`, `codex-tui/<version>` or `codex_cli_rs/<version>`; none for Pi or Copilot CLI), and the User-Agent itself, its first 256 printable ASCII characters |
| `x-claude-code-session-id` (Claude Code), `session-id` (Codex) | the tool's session ID, at most 128 printable ASCII characters |
| `traceparent` | the trace ID, if the header is well formed |
| `x-sekisho-peer`, `X-Forwarded-For` | the client's address. agentgateway sets `x-sekisho-peer` to the address connected to it, over any copy the client sent. `X-Forwarded-For` counts only when that address is a proxy listed in [`SEKISHO_TRUSTED_PROXIES`](running.md#settings) |

Sekisho is shown every `X-Forwarded-For` line of a request, so a proxy may
add to the client's line or send one of its own. If any line isn't UTF-8,
Sekisho is shown none of them and takes the address connected to
agentgateway. Of any other header in the table that a client sends twice, it
is shown the first line alone.

All of these but `x-sekisho-peer` are the client's own words too. The
[record of a model call](budgets-and-spend.md#what-is-kept-of-each-call)
keeps them all but the address, and the
[record of a refusal](audit.md#what-a-record-holds) keeps the address too.

## Model requests

A model route takes a POST to one of these endpoints, with no query but
`?beta=true` or `?alt=sse`:

- `/env/<name>/anthropic/v1/messages`, and `…/messages/count_tokens`;
- `/env/<name>/openai/v1/chat/completions` and `/env/<name>/openai/v1/responses`;
- `/env/<name>/gemini/v1beta/models/<model>:generateContent`, also
  `streamGenerateContent` and `countTokens`, and under `v1` or `v1alpha`.

Any other method, path or query is refused before it reaches a provider,
so a key can't reach a provider's other endpoints (files, fine-tuning,
stored completions) with the provider's credential.

An environment lists models from any of its providers, and a request
reaches only those.

## Which API reaches which model

Each client API reaches some providers' models, passed through or
translated by agentgateway:

| Client API | Reaches |
|---|---|
| Anthropic Messages, OpenAI Chat Completions | every model |
| OpenAI Responses (Codex) | every model except Claude on the Anthropic provider and Claude on Azure Foundry, which agentgateway can't translate to |
| Gemini | Gemini models only |

So a Codex user who needs Claude needs it on Bedrock, or uses another
tool. One exception on Bedrock: a Claude model Bedrock serves only through
its newer Mantle endpoint (in agentgateway v1.8.1's catalog,
`anthropic.claude-mythos-5`) takes only the Messages API there, so Codex
gets agentgateway's own error for it rather than Sekisho's 400. An environment can offer the same kind of model from several
providers.

## Working as an agent

A [delegated token](people-and-sign-in.md#a-token-for-an-agent) is taken on a
model or MCP route of the one environment it names, as the agent
([Acting as an agent](agents.md#acting-as-an-agent)). Other places, A2A
routes among them, refuse it as an invalid token (401 `invalid_token`). The hooks judge it afresh on every request, so
the changes below show on the next request.

| Status | `reason` | When |
|---|---|---|
| 401 | `session_ended` | The person's session has ended, or they are disabled or gone |
| 401 | `invalid_token` | The token isn't one Sekisho signed, is unsigned, or its agent no longer exists |
| 401 | `token_expired` | The token's time is up. It lasts an hour at most, and never past the person's session: ask again, or sign in first if [the session's time is up](people-and-sign-in.md#how-long-a-session-lasts) too |
| 403 | `wrong_environment` | The route is another environment's |
| 403 | `delegation_refused` | The person no longer holds Run on the agent, the person or the agent may no longer use the environment, or the agent is disabled |

The request is then the agent's: the models it may use, the read-only default
and grants for MCP tools, and its budgets. Spend is charged to the agent.

## When the gateway says no

Sekisho answers its refusals as JSON, with an `error` code and a `message`
for people. It checks in this order, so nobody learns which models an
environment has before their credential and access pass. Two refusals
come after Sekisho's checks and are agentgateway's own, not Sekisho's
JSON: a query other than `?beta=true` or `?alt=sse` gets a 403, and a
request with a field named `$serde_json::private::RawValue`, at any depth,
gets a 400. agentgateway's JSON parser keeps that name for itself, and a
second model could hide behind it. Text that only mentions it is fine.

| Status | `error` | When |
|---|---|---|
| 401 | `unauthorized` | No `Authorization: Bearer` credential, or a session token that isn't valid (`reason`: `invalid_token`, `token_expired`, `session_ended`) |
| 403 | `forbidden` | The key or person may not use this environment (`reason`: `unknown_key`, `wrong_environment` for a key, `revoked`, `expired`, `suspended`, `invalid` when the key's owner lost access (for an agent's key, also its creator), `no_access` for a session, `delegation_refused` for a [token for working as an agent](#working-as-an-agent)) |
| 404 | `not_found` | Not a POST to a model endpoint |
| 404 | `model_not_found` | The environment lists no model by that name, or the request names none. The answer is the same whether or not Sekisho has the model in another environment. A key limited to other models ([Narrower keys](environments-and-keys.md#narrower-keys)) gets "this key may not use model X" for one the environment does list |
| 400 | `api_not_served` | The client's API can't reach the model; the message names the APIs that can |
| 400 | `unreadable_fields` | Sekisho couldn't check the body's fields: it isn't a JSON object (without a `model` in it, `model_not_found` comes first), it is [too large to look through](#a-request-that-names-another-model), or, just after an upgrade of Sekisho, the gateway hasn't loaded its new configuration yet |
| 400 | `respelled_key` | The body has a key such as `Model` or `STREAM`: another spelling of one Sekisho checks, which some providers would read as that one |
| 400 | `second_model_hidden` | A field or tool may run another model without saying which |
| 400 | `second_model_not_allowed` | The request [names another model](#a-request-that-names-another-model) that you may not use with this one |
| 402 | `budget_exhausted` | A budget the request counts against is used up; `budget` and `resets_at` say which and until when. The answer carries `x-should-retry: false`, so coding tools show it rather than retry for minutes (Codex retries five times first) |
| 503 | `unavailable` | Sekisho couldn't check the request; try again |

For example:

```json
{"error": "api_not_served",
 "message": "claude-sonnet-4-5 can't be reached through the Responses API; use the Anthropic Messages API or the Chat Completions API"}
```

An environment that doesn't exist answers like one you may not use, so
nobody can list environments by name. A person's session gets `no_access`
for both, and a key gets `wrong_environment` for both, on the model, MCP
and agent routes alike.

Once a request passes Sekisho's checks, any error comes from agentgateway
or the provider, as agentgateway relays it.

Sekisho [records](audit.md) the requests it refuses, on this route and on
the MCP and agent routes, with the reason and without any credential. What
agentgateway refuses by itself
[isn't recorded](audit.md#what-isnt-recorded), but for a call to a tool that the
caller isn't granted; some other refusals aren't either.
Calls it lets through to a [model](audit.md#model-calls), an MCP server's tool
or [an agent](audit.md#mcp-and-agent-calls) are recorded too.
agentgateway's access log writes each request's path without its query, so
a key put in `?key=` isn't logged there.

If Sekisho's hooks can't be reached, agentgateway refuses requests, unless
an operator chose otherwise ([`SEKISHO_HOOKS_FAIL_OPEN`](running.md#settings)).
That setting never applies to MCP or A2A requests: there the check is also
what picks whose account a server is called with, so without it nothing is
let through.

### A request that names another model

Some providers take more models than `model`: a list to fall back on, or a
tool that runs one of its own. Sekisho checks each of these like `model`:

- `models` (DeepInfra, OpenRouter) and `fallbacks` (Anthropic, OpenRouter);
- the model of a tool the provider runs, such as Anthropic's advisor,
  OpenAI's `image_generation` or OpenRouter's own tools, wherever the request
  defines it: in `tools`, in another OpenRouter tool, in the `input` items of
  a Responses request, or in an Anthropic message.

The environment must list that model, **from the same provider** as the
request's `model`, and [a key's own list](environments-and-keys.md#narrower-keys)
must allow it. A request that can run a model without naming it is refused:

- `"fallbacks": "default"`, or OpenRouter's `preset`;
- an `image_generation` or advisor tool with no `model` (OpenRouter's take it
  in `parameters`);
- `image_generation` with `"output_format": "svg"` and no `svg.model`;
- `openrouter:fusion` with no `analysis_models`.

Your own functions aren't affected, even when their parameters have a
property named `model`.

What providers do with these fields is taken from their documentation; none
was tried. Claude Code's advisor needs its model in the environment. When the
advisor or a fallback is refused, Claude Code is expected to try once more
without it. That hasn't been tried with Sekisho.

To keep the check fast, a request is also refused when it has:

- more than 3,000 tools, messages or `input` items, and one of them is or adds
  a tool that the provider runs. Without such a tool, a long session passes.
  Inside one message or item the limit is 500, or 100 changes to its tools;
- more than 64 tools that the provider runs, or more than 16 added by one
  message;
- more than 1,000,000 characters of JSON outside its strings, which takes
  several times the longest sessions tried. Long texts and images don't count.

Known limits:

- A listed model that is itself a router, such as `openrouter/auto`, picks
  others by itself. List it only if you accept any of them.
- Sekisho knows the fields above. A provider may have others, such as the
  model of a moderation check, OpenRouter's `plugins`, or `providerOptions` on
  Vercel's gateway. A type of tool Sekisho doesn't know passes unless it has a
  `model`.
- [What a second model uses](budgets-and-spend.md#a-second-model) may be
  charged at the wrong price.

## MCP requests

Each environment has one MCP endpoint, `/env/<environment>/mcp`
(streamable HTTP). It takes an environment key, or a session token that an
MCP client got for that endpoint ([MCP](mcp.md)), or that
[`sekisho mcp`](mcp.md#over-ssh-and-in-ci-sekisho-mcp) exchanged for it. A
`sekisho token` gets 401. No model or budget is checked.

A tool is named `<server>_<tool>`. Where the environment lists a server's
`tools`, only those are listed or can be called, and none of that server's
prompts, resources or tasks. A key limited to some servers or tools ([Narrower keys](environments-and-keys.md#narrower-keys)) gets only those, the same way: a tool it can't see is refused as an unknown tool (-32602), and a server it may not reach is not routed to (-32603); neither reaches the server. `prompts/list` and `resources/list` still go to every server, and their answers are cut down to what the key may see. A server that is down is left out; the others
keep working. A server's own instructions reach the client only when its
catalog entry says `instructions: keep`, and then in a limited form
([MCP](mcp.md#servers-instructions)).

| Status | `error` | When |
|---|---|---|
| 403 | `forbidden` (`reason`: `bad_origin`) | An `Origin` header that isn't the gateway's own. Checked first; most tools send none |
| 401 | `unauthorized` | As for a model request. `WWW-Authenticate` names the endpoint's metadata, with `error="invalid_token"` when a token was sent. The answer is the same whether or not the environment exists |
| 403 | `forbidden` | As for a model request. A key whose limits make a list of tools past 64 KiB gets `reason` `limits_too_large`; an agent's key whose allowed tools (the read-only ones and its grants) pass it, `agent_tools_too_many` |
| 404 | `not_found` | A method other than POST, GET or DELETE |
| 503 | `unavailable` | Sekisho couldn't check the request; try again |

An allowed request can use the environment's servers that need no sign-in,
and those the person has connected
([MCP servers](mcp.md#connecting-your-accounts)). A key uses its owner's
connected accounts only if it was created to. Quarantined servers, and ones
Sekisho hasn't checked yet, can't use or can't sign in to, are left out, as are
ones whose URL names the gateway's own computer.

A server gets the headers its catalog entry fixes and, if it signs people
in, the person's own token or header, and its own address in `Host`. It never gets the client's Sekisho
key or token, cookies or a
[header of Sekisho's own](#calling-a-model) that the client sent.

Connecting or disconnecting an account ends the sessions it affects: the
next request gets 404, and the client starts a new session. Quarantining a
server takes effect within 5 seconds, in running sessions too.

### Whose a session is

The `Mcp-Session-Id` a client is given is agentgateway's, with a proof of
whose it is added after a `~`. A request has to bring a session made for the
same person and the same environment, or it gets 404, the answer for a
session that doesn't exist: an ID someone else made, one that was changed or
cut off, one from another environment. A person's keys share their
sessions; two people's don't.

### When a server says no

Sekisho reads each answer on its way back. When a server refuses a call
(401 or 403), or Sekisho couldn't get the token the server needs, the
answer to the client is not the server's: it is the tool's own error, with
HTTP status 200, naming the server and what to do. (A request that isn't a
tool call gets the JSON-RPC error `-32603` with the same message.) Nothing
the server or the gateway said, its status or its headers, reaches the
client. What the person is told, and what Sekisho does, is in
[MCP](mcp.md#when-a-server-says-no).

A server can also ask the *client* to open a web page (URL-mode
elicitation), which would be a sign-in Sekisho never sees. Sekisho removes
that mode from what the client declares when it connects, so a server has
nothing to ask in, and replaces any such request that still comes with
a refusal. That includes one in the state of an MCP task: the client that
asks for the task (`tasks/get`) gets the refusal, and a notice that carries
one (`notifications/tasks`) is dropped while its stream goes on. Questions
in a form pass unchanged.

A client's MCP request that the gateway could read another way than Sekisho
is refused with 400 and the JSON-RPC error -32600: one with the key
`$serde_json::private::RawValue` anywhere, or one where `params`, `_meta`,
the client's capabilities or its `elicitation` is something else than an
object. No MCP client sends these. JSON that can't be read whole gets the same
answer: nested more than about 125 deep, a number too large, or half of a
surrogate pair in a text.

Sekisho reads each answer before the client gets it, the way a client
reads it: past a byte order mark, with bytes that aren't UTF-8 replaced.
What it can't read isn't passed on, since a request could hide in it.

**A successful answer** reaches Sekisho as JSON or as a stream of events:
the gateway has read what the server sent, decompressed it and written it
anew. These end the answer where they are:

- a JSON answer, or an event of a stream that has data, that doesn't parse, or
  that has the key `$serde_json::private::RawValue` or
  `$serde_json::private::Number` anywhere. Some clients read the text under
  such a key as other JSON, so they could find something there that Sekisho
  didn't;
- an answer, or one event of a stream, that grows past 4 MiB.

The gateway has passed the status on by then. The events before that point
still reach the client, and then the call gets an answer of Sekisho's: that
it couldn't get an answer from the server, and to try again. Where no call
is waiting, as on the stream a client opens with GET, the stream just ends.

**An error status that Sekisho takes over** never reaches the client: a 401
or 403, as above, and also any 400, 500 or 502 whose content type is
`text/plain`. That is how the gateway says that it couldn't get a token, and
a server's own answer can look the same. The call gets Sekisho's message with
HTTP status 200, whatever the server said. Where no call is waiting, the
client gets 502.

**Any other error status** is forwarded with its headers and its body as the
server sent them. The status, and headers such as `Retry-After`, reach the
client even where the body doesn't. Sekisho reads the body, whatever its
content type says. A body said to be JSON, or that starts like JSON (`{`, or
`[` with a `{` somewhere after it), is read like a JSON answer. Other text
passes, and so does an empty body. These don't, and the call gets the same
answer of Sekisho's in their place:

- a compressed body (any `Content-Encoding` other than `identity`). Sekisho
  asks servers for uncompressed answers, so one that compresses its errors
  ignores that;
- one with two content types, or one that isn't text, or one said to be a
  stream of events;
- text in a charset where a byte that is a letter in ASCII can be something
  else, since a request would look like something else in it: UTF-16,
  ISO-2022-JP, GBK, Big5, Shift_JIS and any name Sekisho doesn't know.
  UTF-8, ASCII, `iso-8859-*`, `windows-125*`, `koi8-*`, `latin1`,
  `macintosh` and EUC-JP are read;
- text that looks like such a charset without naming it: it starts with a
  UTF-16 byte order mark, holds a NUL, or holds an escape sequence that
  switches charset, as ISO-2022 does. A terminal's colour codes are fine;
- one said to be JSON, or that starts like it, that doesn't parse, has one of
  those keys, or has the same key twice in one object, at any depth. Parsers
  differ on which value of a repeated key counts. A successful answer never
  has one, since the gateway writes it anew with one value for each key; if
  one came, Sekisho wouldn't pass it on either;
- one past 4 MiB.

Where no call is waiting, the body is
`{"error":"not_passed_on","message":"…"}` instead.

A redirect from a server is answered with 502, since a client could
follow it past the gateway, with the call's arguments.

All of this is Sekisho's `extProc` hook on the MCP route, which reads the
request body and each event of a streamed answer as it passes. For MCP it
is always fail-closed, whatever
[`SEKISHO_HOOKS_FAIL_OPEN`](running.md#settings) says: without it a
session could be used by someone else, and a refusal would reach the client
as the server wrote it.

## A2A requests

Each A2A agent of an environment has a route,
`/env/<environment>/a2a/<agent>`, and a card at
`.../.well-known/agent-card.json`. They take an environment key or a
`sekisho token`; a token an MCP client got is refused. No model or budget is
checked. Sekisho's `authz` hook admits the call and its `extProc` hook reads
the body and each event of the answer, so a call that isn't a JSON-RPC
object of an allowed method (403 `a2a_refused`), or that names another
person's task or context (404, `-32001`), never reaches the agent, and
an answer that would hand a caller another person's task isn't passed
on (502). Neither is an answer or an event that can't be read, or a
redirect from the agent, which a client could follow past the gateway
([Tasks and contexts](a2a-agents.md#tasks-and-contexts-belong-to-a-person)). An agent that doesn't exist, isn't listed, has no usable
interface or is quarantined gets 404 `no such agent`, and so does a caller
who may not call it because it is a Sekisho agent's address ([Who may call an
agent](a2a-agents.md#who-may-call-an-agent)), or because the key is limited to other agents ([Narrower keys](environments-and-keys.md#narrower-keys)). Both hooks fail closed
here. Every call route passes on the caller token the `authz` hook signed for
the call, if it signed one, and removes any `x-sekisho-caller` the client
sent: the hook alone decides which agents are told who calls, so linking an
agent changes no gateway config. [A2A agents](a2a-agents.md) has every case.

## While a request runs

Sekisho checks a request when it starts, and keeps watching its stream: a
key that is revoked, suspended or expires, a key whose owner loses access,
a session that ends, or a signed-in person who may no longer use the
environment cuts the stream about a second later. Someone who is left with
another of the environment's groups keeps theirs. A group at an identity
provider counts [as Sekisho last heard of
it](people-and-sign-in.md#a-token-for-an-agent). When a
session's [time is up](people-and-sign-in.md#how-long-a-session-lasts), its
next request is refused at once, and a stream that runs is cut within about a
minute. This includes an MCP client's idle stream for server messages, and a
tool call that is running. It all takes longer when a replica has
[trouble reaching the
database](running.md#when-the-database-doesnt-answer).

A server that is quarantined, or removed from the environment, cuts the same
way every stream that was using it: a call for one of its tools, prompts,
resources, skills or tasks, and every request that went to all the
environment's servers and is still running, such as `initialize`, `ping`, a
list, or an MCP client's stream for server messages (a `GET`, or since
2026-07-28 `subscriptions/listen`). A cut stops the answer, not the server: a
call that was cut may already have run, so trying it again once a quarantine
is lifted can run it a second time.

A call can also reach a server in the moment between a change and the gateway
taking it. If the server was quarantined, the caller gets 403
`server_removed` instead of a successful answer, unless the quarantine is
lifted before the answer comes; an HTTP error from the server still reaches
the caller as an error, not as this 403. Two things are missed: a call to a server that was
removed, not quarantined, in that moment is neither watched nor cut, and a
stream for all the servers opened in that moment may stay open until something
else ends it.

The tool keeps its `200` and what it already got, and gets no more. An access
token that merely expires mid-stream doesn't cut it, and neither does a
budget used up: budgets refuse the next request. A stream still running when
Sekisho stops gets a grace to finish, and is cut the same way after it
([Running Sekisho](running.md#commands)).

Sekisho's hooks add about 1.3 ms to each request, and about 2.5–3 ms
together with agentgateway's prompt counting, which spend needs (medians
measured in Docker Desktop).

An MCP call costs more, since it passes agentgateway twice (the endpoint,
then the inner route to the server) and the hooks. A call to a trivial tool (`echo`) took a median of
1.7 ms straight to a server that needs no sign-in and 5.0 ms through the
endpoint, so the endpoint adds about 3.3 ms. To a server that signs the
person in it took 10.7 ms, 5.7 ms more: that holds the token exchange, the
person's token being added and the server's token check, and wasn't split
further. Medians of 200 calls, release image, one machine.
