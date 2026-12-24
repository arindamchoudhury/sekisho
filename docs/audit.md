# Audit records

Sekisho keeps a record of the requests it refuses, and why. Not every
refusal is recorded yet: [What isn't recorded](#what-isnt-recorded) lists
those that aren't. Each model call it lets through is recorded too, in
another form ([Model calls](#model-calls)). The records are stored in
PostgreSQL. **There is no
command, API or page to read them yet**, and Sekisho doesn't delete them.

No record, and no `audit` line in the server's log, holds a token, a key's
secret, a cookie, a prompt, an answer or a tool's arguments. agentgateway's
log is its own: at its `TRACE` level it writes whole requests, query
included, so a token can appear there. A record can't be changed or deleted
in place: its tables are append-only, and the database refuses `UPDATE`,
`DELETE` and `TRUNCATE` on them.

## What is recorded

| Event | Recorded when | `reason` |
|---|---|---|
| `auth.refused` | A credential doesn't authenticate, or a model, MCP or agent request has none. Also an A2A request that spells a JSON key in another way (`respelled_key`) | `no_credential`, `malformed_credential`, `unknown_key`, `revoked`, `expired`, `suspended`, `invalid`, `invalid_token`, `token_expired`, `session_ended`, `user_disabled`, `invalid_client`, `invalid_grant`, `respelled_key`, `unavailable` |
| `access.refused` | A caller whose credential passed is refused; also a request refused for what it is or asks for, whoever sends it (`bad_origin`, `not_found`) | `wrong_environment`, `no_access`, `delegation_refused`, `not_admin`, `forbidden`, `bad_origin`, `not_found`, `server_quarantined`, `model_not_found`, `model_not_allowed`, `api_not_served`, `budget_exhausted`, `key_limits`, `limits_too_large`, `agent_tools_too_many`, `wrong_person`, `invalid_target`, `unauthorized_client`, `not_json`, `batch`, `duplicate_key`, `method_not_allowed`, `push_notifications`, `list_tasks`, `too_large`, `invalid_request`, `unavailable` |
| `token.refresh_refused` | A refresh token is refused | `session_expired`, `session_ended`, `refresh_reused`, `invalid_grant`, `invalid_target`, `idp_refused`, `user_disabled`, `no_access`, `unavailable` |
| `token.exchange_refused` | An exchange for a token [for an MCP endpoint](people-and-sign-in.md#a-token-for-one-mcp-endpoint) or [for an agent](people-and-sign-in.md#a-token-for-an-agent) is refused | `invalid_token`, `token_expired`, `session_ended`, `user_disabled`, `no_access`, `delegation_refused`, `invalid_target` |
| `mcp.scope_beyond_cap` | A call to an MCP server needs more than its [scope cap](mcp.md#scope-caps) allows | `scope_beyond_cap` |
| `audit.started` | A `serve` replica starts, with its version and an ID for this run | |
| `audit.records_lost` | Records were lost ([below](#when-records-are-lost)), with how many | |

The reasons are the ones the answers carry, where the answer names one
([When the gateway says no](gateway.md#when-the-gateway-says-no)). Some
cover more than their name says:

- `no_credential`: no `Authorization` header. Sekisho reads no other, so a
  key sent only as `x-api-key` or `x-goog-api-key` is recorded this way.
- `wrong_person`: an `mcp-session-id` that isn't this person's, whether it
  is another person's or one that was made up.
- `invalid_request`: two `mcp-session-id` headers.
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

A refusal can come after the request was let through: a key revoked or a
session ended while an answer is streaming cuts the stream, and that is
recorded too.

## What a record holds

- When it happened, the event, the reason, and the outcome (`failure` for a
  refusal).
- Who: a person or an agent, with their ID and their name or email as they
  were, and who was behind an agent (the person acting as it, or its key's
  creator). Otherwise `anonymous`: a token that doesn't verify names nobody,
  and only its `kid` is kept. An agent key's secret presented wrongly names
  nobody either.
- The credential's kind and public ID: a key's ID, a session's ID or a
  token's ID. A key ID Sekisho never issued is not kept.
- The environment asked for, if one has that name.
- The client's address, behind the
  [proxies you trust](running.md#settings), the `User-Agent`, the coding tool
  with its version and session where it says, and the trace ID of a
  `traceparent` header. A refusal that comes from the stream check, after
  the request was let through (a cut stream, for one), has no client address.
- The request ID, only for a model request the gateway had already given one.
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

Each refusal is also a line in the server's log at `info`, target `audit`,
with the event, the reason and the request ID where there is one.

## Identical refusals are one record

A client that keeps trying doesn't fill the database. Refusals with the same
event, reason, person or agent, credential, client address and route within
60 seconds become one record with a `count`, a first and a last time. For
this, IPv6 addresses in one /64 count as one address, and an IPv4-mapped
address (`::ffff:192.0.2.1`) counts as its IPv4 address. The rest of the
record (the environment, the coding tool, the address in full) is the first
refusal's.

Refusals that name nobody are counted together by what else they share. So
those from one /64 can become one record that counts several machines while
showing one address: the machines on a network usually share a /64, and
every link-local address is in `fe80::/64`.

Records with no client address ([What a record holds](#what-a-record-holds))
merge across machines: one person's calls from several machines with one
credential are one record. An `mcp.scope_beyond_cap` record without a
credential counts all the calls that name the same person or agent.

This is per `serve` replica, and in memory: a record is written when its
minute ends, or when Sekisho stops.

## When records are lost

Writing a record never delays a request and never changes its answer (where
a record names a person, their name may be read first). Records wait in a
queue of 10,000 and are written in batches. If the database is away, a
batch is tried again for 30 seconds and then dropped; a record that finds the
queue full is dropped at once. Each loss is counted and logged, and once the
database answers, an `audit.records_lost` record says how many.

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

## What isn't recorded

- MCP tool calls and agent calls that are allowed. Some are in the server's
  log, with target `audit`
  ([acting as an agent](agents.md#acting-as-an-agent),
  [agents' keys](environments-and-keys.md#keys-an-agent-owns),
  [calls to agents](a2a-agents.md)).
- Sign-ins, admin changes and connected accounts.
- A request to Sekisho's API with no credential at all, which is only asked
  to sign in, and a 404 for something the caller may not see.
- A device sign-in that is pending or that the person denied.
- What the sign-in, consent and connect pages refuse.
- What Sekisho's services listener refuses, which only the gateway calls.
- What agentgateway refuses by itself, such as a query it doesn't pass.
- A refused tool: a call to a tool that the caller isn't granted or that
  their key doesn't list isn't recorded yet.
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
- A catalog sync that keeps an entry's old version because of a key's
  [limits](environments-and-keys.md#narrower-keys): the sync's report says
  so.
