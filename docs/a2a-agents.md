# A2A agents

Each environment can list A2A agents from the [catalog](catalogs.md). A
person's tool calls an agent at Sekisho, not at the agent: Sekisho checks who
calls, what is asked and whose tasks are named, then passes the call on with
the agent's own credential, if an admin gave it one. What the gateway
refuses is in [The gateway](gateway.md#a2a-requests); this page is what an
admin and an agent's author need to know.

## The route and the card

An environment's agent is at `SEKISHO_GATEWAY_URL` followed by:

| Path | Method | Is |
|---|---|---|
| `/env/<environment>/a2a/<agent>` | `POST` | The agent: JSON-RPC over HTTP, answered as one JSON body or as server-sent events |
| `/env/<environment>/a2a/<agent>/.well-known/agent-card.json` | `GET` | Its card, as Sekisho serves it |

`<agent>` is the entry's name, or `<name>-<source>` where two agents of the
environment share a name, as for [MCP servers](mcp.md). The environment
lists an agent in `a2a_agents` ([Environments and keys](environments-and-keys.md)).
An agent has a route only when it has a usable interface (below) and isn't
[quarantined](catalogs.md#quarantine); a change reaches the gateway within a
few seconds.

Calls and cards take the same credentials as the model routes: an
[environment key](environments-and-keys.md#environment-keys), or a token from
`sekisho token` or the CLI's sign-in, held by a person who may use the
environment. A token that an MCP client got for the environment's MCP
endpoint is bound to that endpoint and is refused here. No model or budget is
checked. An agent that doesn't exist, isn't listed, has no usable interface
or is quarantined gets the same 404, `{"error": "not_found", "message": "no
such agent"}`, so the route, the card and the tools tell a person nothing
about agents they can't call. (The environment's delivery document still lists
every entry it has, so the entry's name isn't secret.) The credential and the
environment are checked first.

### Who may call an agent

An entry that is the address of a [Sekisho agent](agents.md#call) (the agent is
"linked" to it) is called only by a person who holds Call on that agent: an
admin, or a person or group that was given Call. An entry that isn't any
agent's address is called by anyone who may use an environment that lists it.
Someone who may not call a linked agent gets the same 404 as for an agent that
isn't there, on the route, on its card and in the tools, and the call is not
started. A key that an agent owns never may call a linked agent, and may call another
only with an approved grant on `*` ([What an agent may
call](agents.md#what-an-agent-may-call)). An admin who
clears the link (or a Manager of the agent) makes the entry callable by anyone
who can use its environments again ([the A2A link](agents.md#the-a2a-link)).

Each request to an agent that Sekisho lets through, linked or not, is [kept in
the database](audit.md#mcp-and-agent-calls): one record when it is let
through, the same whether it came by the agent's address or from a tool, and
an `agent.call_ended` event when it ends, with the agent's status if it
answered. It is one record per request to the agent, not per call: a
`sekisho_ask_<agent>` tool call sends the message and may then send more
requests for the task, each its own record. The record is made when the
request has passed every check and is about to be passed on, so a refused
request gets none: it is [recorded](audit.md) as a refusal instead. Nothing
that was asked or answered is kept, and no token or secret. Fetching the card
isn't recorded.

At its `debug` level the server's log also has a line for each of those
requests, with target `audit` and action `a2a.call`, naming the caller, whether
it is a person or an agent, the key's ID if a key made the call (`none`
otherwise), the environment, the agent called and the Sekisho agent it is the
address of (empty when it is nobody's).

### The card Sekisho serves

A card is static text. Sekisho serves its own, made from the card it pinned
when the entry was synced ([A2A agents and their
cards](catalogs.md#a2a-agents-and-their-cards)), and never fetches the
agent's card for a caller, so it works while the agent is down. It holds the
fields people read (`name`, `description`, `version`, `provider`, `skills`
without their own security, the input and output modes, `documentationUrl`,
`iconUrl`), then:

- one interface: the route above, JSON-RPC, speaking the version the agent
  does;
- `capabilities` with only `streaming`;
- one security scheme: a bearer token for Sekisho.

It never holds the agent's URL, its security schemes, its signatures or its
extensions: those are the agent's, not Sekisho's, and a caller must not send
the agent's credential anywhere but Sekisho.

## Which interface Sekisho uses

From the pinned card, Sekisho takes the JSON-RPC interface, A2A v1.0's before
v0.3's, whose URL is on the same origin as the entry's `url`: a card is the
agent's own word and must not be able to send a call, or the agent's
credential, somewhere else. An agent has no usable interface, and so no route,
when:

- its card hasn't been fetched yet;
- it offers no JSON-RPC interface (only REST or gRPC);
- it offers no version Sekisho speaks (1.0 and 0.3);
- its JSON-RPC interface is on another origin than its entry;
- it is at one of Sekisho's own addresses, which would loop.

An admin's entry page says which, in words:

```
GET /api/v1/catalog/a2a-agents/<source>/<name>
```

has an `a2a` object: `callable`, the `version` Sekisho speaks (`1.0` or
`0.3`), the `reason` there is no route, and the `credential_header` (below).

## What may be asked

Sekisho reads each request body (at most 2 MiB; a larger one gets 413 from
the gateway) and allows only these methods, for the version of the agent's
interface:

| v1.0 | v0.3 |
|---|---|
| `SendMessage` | `message/send` |
| `SendStreamingMessage` | `message/stream` |
| `GetTask` | `tasks/get` |
| `CancelTask` | `tasks/cancel` |
| `SubscribeToTask` | `tasks/resubscribe` |
| `ListTasks` (only for an agent that is told who calls) | `tasks/list` (the same) |

A method of the other version is refused. So is everything else, including
every push-notification method, and a `configuration` that carries a push
notification setting: a push would send an agent's events to an address
Sekisho never checked (and an agent that wants to be told who calls can't
tell whose address it is). The same words in a message's data part are
allowed.

The body must be one JSON object, read the way the agent will read it: a
batch, a repeated key at any depth (parsers differ on which one wins), more
than 64 levels, invalid UTF-8, an empty body and anything after the object
are refused too. So is a key Sekisho reads (`method`, `params`, `id`, `name`,
`message`, `configuration`, `taskId`, `contextId`, `referenceTaskIds`) spelled
another way: in another case (`Params`, `ID`) or with underscores
(`task_id`). Some agents' parsers read those as the same key, and Sekisho
reads only the exact spelling.

A refusal is 403 with:

```json
{"error": "a2a_refused", "reason": "method_not_allowed",
 "message": "this agent's version 1.0 doesn't take message/send"}
```

`reason` is one of `not_json`, `batch`, `duplicate_key`, `respelled_key`,
`method_not_allowed`, `push_notifications` and `list_tasks`. The agent
receives nothing.

`ListTasks` asks the agent for every task it has, and the agent can only
filter them by who is calling if it is told. So it passes only for an agent
that is told who calls (its entry has `caller_identity`, or it is a Sekisho
agent's address), and then the agent must filter by the caller.

## Tasks and contexts belong to a person

An agent answers `GetTask` for any task ID, but a task is one person's. Sekisho
records the task and context IDs each person's calls create, from the answers
as they pass, and refuses a request that names an ID it hasn't recorded for the
caller:

- an ID another person made, one nobody made, and one not used for 30 days
  all get the same answer: JSON-RPC error `-32001` ("Task not found") with
  the request's `id`, at HTTP status 404, and the agent receives nothing.
  Some A2A SDKs raise an HTTP error for a 404 instead of reading the error
  object;
- a message that continues a task, or brings a context, works only for the
  person who started it;
- a context ID a person brings that nobody owns becomes theirs at that call.
  Two first messages racing for one new ID leave it with exactly one
  person;
- an answer that names a task or context another person owns is not passed
  on: the caller gets 502 `unrecorded_ids` (a stream that has begun ends
  instead), and the agent should be looked at.

IDs belong to the person, not to the key: a person's second key, or their
signed-in session, reaches the same tasks. An agent that calls an unlinked
agent through its own key is a caller like a person: the IDs are its own, not
its creator's. Each use renews an ID for 30 days.

Sekisho reads each answer before the caller does. A JSON answer is held whole
and a stream is read one event at a time, and the IDs are recorded before the
event is released, so an ID Sekisho can read reaches a caller only after it is
theirs. It reads the IDs of:

- a task, a message, a status update and an artifact update, whether they are
  wrapped (`{"task": …}`, as in v1.0) or not (as in v0.3), whichever version
  the agent's interface has;
- the message in a task's or an update's `status`;
- the same in the `data` of a JSON-RPC error, alone or in a list, and beside a
  result or an error.

It reads them under every spelling of their key (`contextId`, `context_id`),
since a client may read any of them. [Limits](#limits) says where an ID isn't
read. Answers and events are read the way a client reads them, past a byte
order mark and with bytes that aren't UTF-8 replaced. An answer whose content
type names JSON in any way (`application/json`, `text/json`), or that has no
content type, is read as JSON.

What can't be read for certain isn't passed on, and the agent should be
looked at:

- A compressed answer gets the caller 502 `encoded_answer`. Sekisho asks the
  agent for an uncompressed one, but it may come with a `Content-Encoding`
  other than `identity` anyway.
- An answer with two content types, or one that isn't text, gets the caller
  502 `unreadable_answer`.
- An answer said to be JSON, or an event with data, that isn't JSON, repeats
  a key or is an array is also `unreadable_answer`. It is found in the body,
  after the status has gone to the caller, so the answer is cut off there.
  The events before it still arrive.
- So is an answer, or an event, that names more than 1,000 different IDs or
  has an error whose `data` lists more than 1,000 entries. Each ID is a write
  before the answer goes on, and a real answer names a task and a context.
- A JSON answer over 8 MiB, or one event over 4 MiB, is cut off the same way
  (`too_large`).

An event with no data, such as a keep-alive comment, names no IDs and passes.
So does an answer of another type, such as `text/plain`: it isn't read, so if
it does hold an ID, that ID isn't recorded ([Limits](#limits)).

A redirect from the agent is not passed on either (502 `redirect`): a client
could follow it past the gateway, with its message.

## What the agent receives

The call goes to the agent's own host and path, with the `Host` it is
addressed by. These are removed first: `Authorization`, `x-api-key`,
`api-key`, `x-goog-api-key`, `Cookie`, `Proxy-Authorization` and any
[header of Sekisho's own](gateway.md#calling-a-model) the caller sent. The
agent never sees the caller's key or session.

Then two things are added, if they apply:

- the **admin's credential** for the agent, if there is one (below);
- the **caller token** in `x-sekisho-caller`, if the agent's entry says
  `caller_identity: true` **or the entry is a Sekisho agent's address**: a
  linked agent gets it on every call, from the moment it is linked (the
  gateway's route always passes on the token Sekisho signs, and Sekisho signs
  one for every call to such an agent, so linking needs no new gateway
  configuration).

### Agent credentials

An admin can give an agent one header that Sekisho sends on every call, such
as `Authorization: Bearer …` or `x-api-key: …`:

```
PUT    /api/v1/catalog/a2a-agents/<source>/<name>/credential
DELETE /api/v1/catalog/a2a-agents/<source>/<name>/credential
```

`PUT` takes `{"header": "Authorization", "value": "Bearer …"}` and answers
`{"header": "Authorization"}`; a second `PUT` replaces the first. The value is
sealed in the database and never answered: not by the API, the entry page
(which shows only the header's name), the logs or the gateway's debug output.
Whatever a caller sent in that header is removed before the admin's is added.

After you replace or delete a credential, revoke the old one at the agent too;
after replacing one, only once the gateways use the new one, as with a
[provider's key](providers-and-models.md#changing-a-provider).

The header's name must be a real header name and may not be `Host`, `Cookie`,
`Content-Length`, a hop-by-hop header (`Connection`, `Keep-Alive`,
`Proxy-Authenticate`, `Proxy-Authorization`, `Proxy-Connection`, `TE`,
`Trailer`, `Transfer-Encoding`, `Upgrade`) or any `x-sekisho-*`. The value is
printable ASCII of at most 8 KiB, so it is one header line. A credential
belongs to the catalog entry, so every environment that lists the agent
sends it.

### Telling the agent who calls

With `caller_identity: true` in its entry, or when it is a Sekisho agent's
address, an agent gets `x-sekisho-caller`: a signed token that says who is
calling, so it can serve each caller their own data. An agent with neither
gets no `x-sekisho-caller` at all: it sees only Sekisho. The header on every
call is Sekisho's or none, whatever the caller sent, so a caller can't forge
it.

The token is a JWT: algorithm `ES384` (ECDSA on P-384 with SHA-384), header
`typ` `sekisho-caller+jwt`, and a `kid` naming one of the keys in Sekisho's
JWKS at `SEKISHO_PUBLIC_URL/oauth/jwks`. It lasts 120 seconds and holds:

| Claim | Is |
|---|---|
| `iss` | `SEKISHO_PUBLIC_URL` |
| `sub` | The caller's user ID: a person's, or an agent's |
| `kind` | `person` or `agent`: what `sub` is. A token without it doesn't verify |
| `aud` | The agent's URL, exactly as its catalog entry has it |
| `env` | The environment the call was made in |
| `key` | The environment key's ID, when a key made the call |
| `iat`, `exp` | Issue and expiry, 120 seconds apart |
| `jti` | Unique to the token, for an agent that wants to refuse a replay |

No email, name or groups: the agent asks Sekisho (or its own directory) for
what it needs about `sub`. The token has a claim `act`, `{"sub": "<person>"}`,
reserved for the person acting as an agent that calls. Sekisho doesn't send it
yet: no token holds `act` today. An agent should ignore a claim it doesn't
know.

**What an agent's author must do.** Keep each caller's memory, tasks and
answers apart, by the token's `sub` and `kind`, and never answer one caller
with another's data. Sekisho keeps tasks and contexts apart at its own route
([whose tasks are whose](#tasks-and-contexts-belong-to-a-person)) but only the agent knows what
it holds. An agent that has one memory for everyone gives it to anyone who may
call it. An agent has to check **all** of these, because
Sekisho's keys also sign other tokens:

```python
import jwt  # PyJWT, with the cryptography package

ISSUER = "https://sekisho.example.com"        # SEKISHO_PUBLIC_URL
MY_URL = "https://agents.example.com/billing"  # the entry's url, exactly
keys = jwt.PyJWKClient(f"{ISSUER}/oauth/jwks")

def caller(token: str) -> dict:
    if jwt.get_unverified_header(token).get("typ") != "sekisho-caller+jwt":
        raise PermissionError("not a caller token")
    key = keys.get_signing_key_from_jwt(token).key
    return jwt.decode(
        token, key, algorithms=["ES384"],
        audience=MY_URL, issuer=ISSUER,
        options={"require": ["exp", "iss", "aud", "sub", "kind"]},
    )
```

Without the `typ` check, a session token Sekisho signed for someone could
pass as a caller token; without `aud`, a token made for another agent could.
Without requiring `kind`, an agent can't tell a person's token from an agent's
and may serve an agent's call as a person's data; Sekisho's own check refuses
a token that has none.
Name the algorithm in `algorithms`, as above, and never read it from the
token.

**An agent that pinned `EdDSA` must change to `ES384`.** Sekisho's keys were
Ed25519 before this release. Upgrading makes an ES384 key that signs a minute
after the first `sekisho serve` starts, and a server keeps the key it signs
with for up to 30 seconds more, so for about a minute and a half after an
upgrade a caller token may still be `EdDSA`. An agent that
allows both for that long (`algorithms=["ES384", "EdDSA"]` in the sample
above) sees no failed call, and can drop `EdDSA` afterwards.
The signing key is read at most every 30 seconds, so a key that was just
retired may still sign for up to 30 seconds; Sekisho keeps retired keys in
the JWKS for longer than a token lives. A `ListTasks` call arrives only for an
agent that is told who calls.

## While a call runs

A call is checked when it starts and again while it streams, as for the
[other routes](gateway.md#while-a-request-runs): a key that is revoked, suspended or expires, or a
person who loses access, cuts the stream about a second later, and so does
removing the agent from the environment, quarantining it, or the caller
losing Call on the agent it is the address of. The agent sees the connection close.

The route's hooks never fail open: `SEKISHO_HOOKS_FAIL_OPEN` doesn't apply,
because the hook is what decides whose tasks a request may name. If Sekisho's
hooks can't be reached, A2A calls and cards are refused.

## As tools

A coding tool that speaks only MCP uses the agents as tools of the
environment's [MCP endpoint](mcp.md#sekishos-own-tools): `ask_<agent>` and
`agent_result`. Sekisho makes the request itself, with the checks of this
page, and keeps the agent's task and context under a conversation ID of its
own, which only the person who started it can use. A call waits up to 270
seconds, then says the agent is still working; cancelling a call doesn't
cancel the agent's task.

### Long calls as MCP tasks

A client that speaks MCP 2026-07-28 and declares the
`io.modelcontextprotocol/tasks` extension **on the request** gets a task
instead of a wait. When the agent has named its task but not answered within
10 seconds, the call returns a task that polls every 5 seconds. A client that
doesn't declare the extension on that request, or speaks 2025-11-25, gets the
plain call above, and so does one whose agent answers within 10 seconds or
never names a task. It applies to `ask_<agent>` and `agent_result`.

- **The task's ID is the conversation ID.** Nothing more is stored, so any
  Sekisho replica answers the polls. Through the environment's endpoint the
  gateway shows it as `sekisho+<conversation ID>`. The task lives as long as
  the conversation: 30 days from its last use, which each poll renews.
- **`tasks/get`** asks the agent with one `GetTask` and shows the result as a
  plain call would. An agent that is working stays `working`. One that is
  completed, wants input or authorization, failed or refused the work ends
  the MCP task as `completed`, with the result a plain call gives (an error
  result for the last three, as the specification counts that as completed).
  An agent that wants input ends the task with a result that asks for it, and
  the `ask` tool continues the conversation. A canceled task is `cancelled`.
  An agent that can't be reached for one poll is `working`, with a note, and
  is asked again. An answer that is no good, an agent that was removed or
  quarantined, or a person who lost access ends the task as `failed`.
- **`tasks/cancel`** sends `CancelTask` to the agent, because the person asked
  for it. An agent that refuses gives an error, and the task goes on.
- **`tasks/update`** is refused: a task never asks for input.
- A task that isn't yours, never was, or has expired gets the same answer:
  "There is no such task."

Every task request goes through the same checks as a call on the A2A route.

Checked on a running stack with a 2026-07-28 client that declares the
extension, beside another MCP server: a finished task, a cancelled one and
another person's. Checked by hand with Claude Code 2.1.341's terminal app: a
six-minute agent call went to the background after about 10 seconds, and its
answer arrived in the chat when the agent finished. Other clients and
versions haven't been tried.

## Limits

- Only JSON-RPC. An agent with only REST or gRPC has no route.
- A2A v1.0 and v0.3. Methods an agent adds are refused.
- Push notifications are refused.
- A request body is at most 2 MiB.
- Tasks and contexts are the caller's for 30 days after their last use.
- Some IDs in an agent's answer are not recorded: in an answer that is neither
  JSON nor an event stream by its content type, in a list of tasks, in a
  task's history, anywhere else than the places
  [listed above](#tasks-and-contexts-belong-to-a-person) (such as `metadata`,
  an artifact or a message's parts), and an ID that is longer than 1,024 bytes
  or not text. Nor is the `id` of a task that has neither a `contextId`, nor a
  `status` that is an object, nor the `kind` `task`.
  The caller can't use such a task. A context no one holds yet becomes the
  first caller's who names it, so another person who learned its ID could
  take it.
- An agent's own extended card (`GetExtendedAgentCard`) is refused.
