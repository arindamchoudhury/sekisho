# Agents

An agent is a service account: a name that a machine works under, so a job
or a bot needs no person's login. It is not a person. It owns
[environment keys](environments-and-keys.md#keys-an-agent-owns), takes
[budgets](budgets-and-spend.md#budgets-on-an-agent) and can be linked to an A2A
entry, and it gets its environments the way a person does: through groups.
Agents are not in the people lists (`GET /api/v1/users`) and can't sign in.

People hold three levels on an agent. Each is given to a person or to a group
(an identity provider's group included), and admins hold all three on every
agent.

| Level | What it lets you do |
|---|---|
| `run` | Make, rotate, suspend, resume and revoke the agent's keys, and list them |
| `call` | Call the agent's A2A entry, when the agent is linked to one ([Call](#call)) |
| `manage` | Change the agent's description and A2A link, give and take Run and Manage, set its budgets, and see who holds what |

The levels don't add up: Manage doesn't include Run, so a manager who
wants to make a key needs Run as well. They are given as follows.

- Only an admin makes an agent, disables or enables it, gives or takes
  Call, and puts it in a group. Putting an agent in a group is what gives it
  an environment, so a manager can never widen what an agent reaches.
- A manager gives and takes Run and Manage, to a person or a group. Someone
  who holds only Run can't give Run to anyone else.
- An agent holds no level: giving one to an agent is refused (422 on `user`).
- An agent can't be put in a group named in `SEKISHO_ADMIN_GROUPS` or
  `SEKISHO_AUDITOR_GROUPS`; the groups route answers 422 on `user`. No agent is
  an admin or an auditor.

A person who holds no level on an agent, and isn't an admin, gets the
answer for an agent that doesn't exist (404, the same body), whatever they
ask: nothing in the API tells them an agent is there. The answers for a level they are
missing on an agent they do see are 403 `forbidden`, saying which level.

## Call

When an agent is linked to an A2A entry (below), the entry is the agent's
address, and only a **person** who holds Call on the agent may call it, at the
A2A route and its card, with `sekisho_ask_<agent>` and when fetching its
result with `sekisho_agent_result` ([A2A agents](a2a-agents.md#who-may-call-an-agent)).
An admin, or a member of an admin group, holds Call. An agent never does: a
key that an agent owns can't call a linked agent, whatever the agent or its
groups were given. A person who doesn't hold Call gets the answer for an
agent that isn't there, the same status and body, so the route, the card and
the tools tell them nothing about it (the environment's delivery document
still lists the entry, since entry names aren't secret). An entry no agent is linked to is called as before, by anyone
who may use an environment that lists it.

Losing Call ends a call that is running within about two seconds (the stream is
cut, and `sekisho_ask_<agent>` says the agent is no longer available).

## What an agent may call

An agent's key starts **read-only**. Of the servers its environment lists, it
reaches only the tools each server says are read-only, and of the A2A agents
none: more has to be asked for and approved. A person's key in the same
environment is not affected: it reaches what the environment and its own
limits allow, as before.

**How Sekisho knows what a tool does.** Every MCP server that needs no
sign-in (`sign_in: none`) is probed: Sekisho asks it for `tools/list`, as
a client with no person's credential, sending only the headers the catalog
fixes for the server. It does so about every 10 minutes for each server, within about 30
seconds of one being listed, and again within a minute when the server's
URL changes (if that try fails, the next waits 2 minutes, then 4, then 8, up to
the usual 10). The probes run on their own timer, not with the other upkeep, up to
eight servers at once, and a server that fails or hangs holds up no other. It follows the server's pages (at most 20 pages,
2,000 tools and 1 MiB a page) and stores, for each tool, a digest of its whole definition (every
field the server gives it: title, description, schemas, annotations, icons,
`_meta` and any other) and whether it is read-only. Only `traceparent`,
`tracestate` and `baggage` in `_meta` are left out: they trace one request. A
server that answers with a sign-in challenge, can't be reached, answers badly
or lists a name twice stores nothing from that probe (a `tool_probe.failed`
event says why), and what the last good probe saw still holds. A server whose
tools were never probed, or that needs a person to sign in (so Sekisho can't
ask it), gives an agent no tools.

**Read-only is a default, not a promise.** A tool is read-only when its
annotations say `readOnlyHint: true` and don't say `destructiveHint` true;
a hint that isn't a boolean means not read-only. A server writes its own
annotations, so they are only a hint, and Sekisho treats them so:

- A tool that was **ever** seen not read-only never rejoins the default, even
  if the server later says it is. It is reached only by a grant.
- A tool the server lists for the first time as read-only is written to the
  log as `tool.first_seen_read_only` (the server's entry and the tool),
  for whoever watches what the default grows by.
- The default counts only for the URL that was probed: a server that moved
  gives agents nothing until it is probed again at its new address.

**Asking for more.** Someone who holds Manage on the agent asks for tools of a
server with `POST /agents/{name}/grants`; the request names tools the probe
saw and the server lists now, which aren't read-only by default already. The
**owner of the server's catalog entry, or an admin**, approves or refuses
([Owners](catalogs.md#owners)). A person who asked for a tool can't approve
it, unless they are an admin; and a person who owns no entry the request is
about doesn't see it, can't decide it and gets the answer for a request that
isn't there.

An approval holds for the tool as the owner saw it: Sekisho stores the digest
of the definition then. If the server changes anything in the definition, if
only the title or an icon, or stops listing the tool, the grant is **stale**
(`stale: true`) and reaches nothing until the owner approves again, which stores
the new digest. A grant also works again by itself if the tool returns exactly as
it was approved. So a server that changes a tool on every listing (an icon's
signed URL, say) can't keep a grant. A stale grant whose tool is still listed
waits in `grants pending` beside the requests.

`grants pending` and `GET /grants/pending` show each one's `digest`, and an
approval that names it (`{"digest": "<hex>"}`) is refused with 409, approving
nothing, if the tool has changed since. `sekisho grants approve` always names
one: the definition it shows before it asks, or the one given with `--digest`.
They show the description, not the other fields: a grant can go stale with
nothing different to see there, and then the server's own `tools/list` tells
what changed. An API call that names no digest approves the definition that is
current when it is made.
Approving a grant that is approved and fresh changes nothing and writes nothing. A refused request can be asked for again; a grant is taken away at any
time, in any state, by those who Manage the agent, the entry's owner and
admins. A grant goes with its entry when the entry's source is deleted, and with
the agent. Offboarding the person who approved a grant does not end it: the
approval was the entry owner's decision about that definition, and it holds
until someone revokes it or the definition changes. A grant can't take an agent's key past what its environment and the
key's own `limits` allow: those can only narrow.

**A2A agents.** An agent's key may call an A2A entry that is no agent's address
only with an approved grant on the tool `*`, asked for and approved the same
way. It holds while the entry's revision is the one the owner approved: a sync
that finds a new card makes it stale (written once as `tool_grant.stale` with the tool `*`). Without it, the route, the card and
`sekisho_ask_<agent>` give an agent key the answer for an agent that doesn't
exist, as they do for a person who may not call it. An agent never calls
another Sekisho agent's address ([Call](#call)).

**The limit on the list.** The tools an agent's key may call travel to the
gateway in a header that holds at most 64 KiB. Approving a tool that would pass
it is refused (422 on `tool`, and recorded); if the probes make the default itself pass it,
the agent's MCP requests are refused with `agent_tools_too_many` (403, saying the
agent's allowed tools are past 64 KiB; the `key_limits.refused` line in the server's log names the
agent, and the refusal is [recorded](audit.md)) until grants are revoked, the key's `limits` name fewer tools or the entries listed shrink. A person's key
whose limits make a list that large gets `limits_too_large`. The list is never cut.

Each request, approval, refusal, revocation and stale grant is an
[audit record](#audit).

## The routes

All under `/api/v1`, JSON, with a session token. "Level" means the caller's.

| Call | Who | What it does |
|---|---|---|
| `POST /agents` `{name, description}` | admin | Make an agent. The name is a lowercase slug; `description` is optional |
| `GET /agents` | admin | Every agent with its grants, groups, link and whether it is disabled |
| `GET /me/agents` | anyone signed in | The agents you hold a level on, each with your own levels, and nobody else's grants |
| `GET /agents/{name}` | any level | One agent. `grants` (each `{level, user, email}` or `{level, group}`), `groups` and `budgets` are shown only to those who hold Manage |
| `PATCH /agents/{name}` | manage | `{description?, entry?}`. `entry` is `"a2a-agents/<source>/<name>"` of an A2A entry in the catalog, or `null` to unlink it. Another field is 400; an entry that isn't there or isn't an A2A entry (422 on `entry`) or is another agent's address (409) is refused |
| `POST /agents/{name}/disable`, `/enable` | admin | Disable or enable it. A disabled agent's keys are `invalid`, and revoked for good after [7 days](environments-and-keys.md#keys-without-access) |
| `PUT`, `DELETE /agents/{name}/access/{level}` `{user}` or `{group}` | `run` and `manage`: manage; `call`: admin | Give or take a level. Give exactly one of `user` (a person's ID) and `group`; 204 either way, and taking what isn't held is fine |
| `GET /agents/{name}/keys` | run or manage | The agent's keys, never their tokens |
| `POST /agents/{name}/keys` `{environment, name, expires_at?, limits?}` | run | Make a key; its token is in the answer, this once |
| `POST /agents/{name}/keys/{id}/{suspend,resume,revoke}` | run | Change one of the agent's keys (204). A key an admin suspended is resumed only by an admin (409 for anyone else) |
| `POST /agents/{name}/keys/{id}/rotate` `{name, expires_at?}` | run | Make a new key for the same environment, with its token in the answer, and end the old one within 24 hours |
| `POST /agents/{name}/grants` `{entry, tools}` | manage | Ask for tools. `entry` is `mcp-servers/<source>/<name>` with the server's tool names, or `a2a-agents/<source>/<name>` with `["*"]`. A tool that isn't there, isn't seen yet, is read-only already or is `*` for a server is 422 on `tools`; an entry that isn't there is 422 on `entry`. Answers the grants, `requested`; asking again changes nothing, and a refused one is asked again |
| `GET /agents/{name}/grants` | manage | Every grant of the agent, in every state: `{agent, entry, tool, state, requested_by, requested_by_email, requested_at, approved_by, approved_by_email, approved_at, stale, description, digest}`. `state` is `requested`, `approved` or `refused`; `description` is what the server said the tool does, with control characters and hidden ones (bidirectional overrides, zero-width and tag characters) replaced by spaces: written by the server, so never to be trusted; `digest` is the hex SHA-256 of the definition an approval would be for now |
| `GET /grants/pending` | anyone signed in | The `requested` grants on entries you own, and the stale ones whose tool is still there to approve again, in the same shape as the grants of an agent; all of them for an admin. Nobody else sees any |
| `POST /grants/{agent}/{entry}/{tool}/{approve,refuse}` `{digest?}` | the entry's owner, or an admin | Decide. `{entry}` is `mcp-servers/<source>/<name>` or `a2a-agents/<source>/<name>`, as three path segments. Approving stores the tool's current digest; with `digest` (64 hexadecimal digits, from the listing) it is 409, approving nothing, if the tool's digest is another, and 422 on `digest` if it is not a digest. Approving what is approved and fresh changes nothing; refusing also ends an approved grant. Someone who is neither the owner nor an admin gets 404, as for a grant that isn't there; the one who asked, 403 (an admin may approve their own) |
| `DELETE /agents/{name}/grants/{entry}/{tool}` | manage, the entry's owner, or an admin | Take a grant away, in any state (204). Anyone else gets 404 |
| `POST /agents/{name}/budgets` | manage | Add a budget on the agent |
| `DELETE /agents/{name}/budgets/{id}` | manage | Delete one of the agent's budgets (any other budget is 404) |

Group membership uses the [groups routes](people-and-sign-in.md#groups),
which are for admins: an agent's ID goes where a person's does.

An agent as the API shows it:

```json
{"id": "…", "name": "reports-bot", "description": "Writes the reports",
 "entry": "a2a-agents/main/reports", "disabled": false,
 "created_at": "2026-12-15T09:00:00Z", "levels": ["run", "manage"],
 "grants": [{"level": "run", "user": "…", "email": "ada@example.com"},
            {"level": "manage", "group": "github/eng"}],
 "groups": ["bots"], "budgets": []}
```

`levels` is the caller's, in the order `run`, `call`, `manage`.

## Keys

`POST /agents/{name}/keys` makes a key that belongs to the agent and
remembers its creator: you. The rules of
[Keys an agent owns](environments-and-keys.md#keys-an-agent-owns) apply, and
you must hold Run on the agent. The agent and you must both be able to use
the environment; if you can't, or it doesn't exist, the answer is the same
422 on `environment`, so it names no environment. If the agent can't use it,
the 422 is on `agent`.

`limits` narrows the key to some models, servers, agents or tools, as for a person's key ([Narrower keys](environments-and-keys.md#narrower-keys)); rotating the key copies them to the new key. `expires_at` is within 90 days; left out, it is 90 days from the server's
clock. The key works only while its creator still holds Run, may use the
environment and the agent is enabled: otherwise its state is `invalid` in
the key list, and the gateway refuses it. It is revoked for good when its
creator is [offboarded](people-and-sign-in.md#offboarding).

A key made by someone who later loses Run is `invalid` at once, so a job that
uses it stops. It works again if they get Run back within [7
days](environments-and-keys.md#keys-without-access); after that it is revoked
for good. To get the job going again without them, someone else who holds Run
rotates the key within those 7 days, or makes a new one at any time, and gives
the job the new token.
The list shows the day each key was last used (`last_used_on`).

Anyone holding Run can suspend, resume, revoke and rotate any of the agent's keys;
rotating makes the new key in your name, so it works while you hold Run.

## Acting as an agent

A person who holds Run on an agent can work as it for a while, with no key:
`sekisho token --as <agent>` and `sekisho run --as <agent>` ([CLI](cli.md#working-as-an-agent-sekisho-token---as)).
The CLI's session token is [exchanged](people-and-sign-in.md#a-token-for-an-agent)
for a delegated token for that agent in one environment. It lasts an hour at
most, never past the person's session, and names both: the agent as `sub`, the
person as `act.sub`.

- **The agent's rules apply, never the person's wider ones.** The gateway
  treats the request as the agent's: its environments, its models, its
  [read-only default and grants](#what-an-agent-may-call), and the one tool
  list that comes with them. A person who may do more than the agent gets no
  more by acting as it.
- **Only Run counts.** Call and Manage give no token. An admin holds Run on
  every agent, so an admin gets one too.
- **Both may use the environment.** The person and the agent must each be
  able to use it, and the agent must be enabled.
- **No agent is called through it.** A2A routes don't take a delegated token at
  all (401 `invalid_token`, as for any token that isn't valid there): an agent
  holds no Call, and a person who needs an A2A agent calls it as themselves.
  An agent's own key still reaches an A2A entry that is not linked if the agent
  has a `*` [grant](#what-an-agent-may-call).
- **Checked on every request.** The gateway asks again whether the session
  lives, the person still holds Run (through a group, or as an admin), the
  person and the agent may still use the environment and the agent is enabled.
  The next request after any of these changes is refused within seconds: 401
  `session_ended` for a session that has ended or a person who is disabled,
  403 `delegation_refused` for the rest, 403 `wrong_environment` for another
  environment's route. When [the session's time is
  up](people-and-sign-in.md#how-long-a-session-lasts), so is the token's: 401
  `token_expired`.
- **It can be ended early.** If a token leaks, run `sekisho logout`, or send
  the token to [`/oauth/revoke`](people-and-sign-in.md#tokens) with the client
  `sekisho-cli`. Both end the person's session and every token that came from
  it.
- **Spend is the agent's.** The call is charged to the agent and counts against
  the agent's own [budgets](#budgets), whether they cover all environments or
  only this one, and the environment's; a person's budget doesn't see it. There
  is no key, so no key limits apply.
- **The audit records name both.** Issuing a token is an [audit record](audit.md),
  `token.delegated_issued`, and each model call and MCP tool call has its own
  record, which names the agent, the person behind it and the token's `jti`. At
  its `debug` level the server's log has a `delegated_token.used` line for each
  request too. Never the token.
- **Everyone acting as the agent is the agent.** People who act as it, and its
  own keys, share its conversations and A2A contexts: they can read and
  continue one another's `ask_*` tasks. Separate work is separate agents.
- **No personal accounts.** An agent has none, so servers that need a
  person's [connected account](mcp.md) refuse it, and `connect` is not offered.

The token works on the model and MCP routes of its environment and nowhere
else: Sekisho's `/api`, the A2A routes, the MCP endpoint's own token check and
the A2A caller check all refuse it.

## Budgets

`POST /agents/{name}/budgets` takes `{name, limit, window, environment?,
calendar?}`, which are the [`/budgets` fields](budgets-and-spend.md#budgets)
without `scope` and `person`: it makes a person budget whose person is the
agent, across all environments or only the one named. Any other field is 400.
`DELETE …/budgets/{id}` deletes a budget only if it is the agent's.

- **Environment.** An admin may name any environment that exists. Anyone else
  who holds Manage may name only an environment the agent can use, meaning
  one whose access groups include a group the agent is in. Any other name, one
  that doesn't exist included, gets the same 422 on `environment`, so the route
  tells a Manager of no environment's name.
- **Who deletes.** A budget an admin set on the agent can be deleted by a
  Manager: nothing marks a budget as an admin's, unlike a key an admin
  suspended.

## The A2A link

`PATCH /agents/{name}` with `entry` sets or clears the agent's A2A link, and
anyone who holds Manage may, not only admins. The link is what limits who may
call an A2A entry: a linked entry is callable by the agent's Call holders, an
unlinked one by anyone who may use an environment that lists it
([Call](#call)). So **a Manager who clears the link
makes the entry callable by anyone who can use its environments**, as for any
unlinked A2A entry. That is how it works: there is no setting that stops a
Manager from clearing the link. An admin who wants Call to stay restricted
gives Manage only to people they trust with the link.

A Manager who asks for an entry that is another agent's address gets 409
without that agent's name; an admin gets the name. A Manager still learns
whether an A2A entry exists, since a missing one is 422 and an existing one
isn't.

## What a Run holder sees

`GET /agents/{name}/keys` shows every key of the agent, whatever its
environment, so a person who holds Run sees the names of environments they
may not use themselves, when a key of the agent is in one.

## Audit

Each change to an agent is an [audit record](audit.md#changes) about the agent,
saved with the change: making it, its description, its A2A link, disabling and
enabling it, a level given or taken, joining or leaving a group, and its keys
being made, rotated, suspended, resumed or revoked. A record says who made the
change and what the agent, the key or the grant was before and after. The
record of a budget on an agent is about the budget, and names the agent in its
`details`.

So is each tool request (`tool_grant.requested`), approval
(`tool_grant.approved`), refusal (`tool_grant.refused`) and revocation
(`tool_grant.revoked`), and a grant found stale (`tool_grant.stale`, for an MCP
tool or an A2A agent's `*`, once when it goes stale and again if its server
then moves) or moved to the new digest after [an
upgrade](running.md#agents-tool-grants-after-the-upgrade)
(`tool_grant.carried_over`). Each names the entry, the
tool, who asked and the grant's ID, by which the
[records of calls](audit.md#mcp-and-agent-calls) name it too. Tools first seen
read-only (`tool.first_seen_read_only`) are one record for each check of a
server, about the server.

Only a change is recorded: a level that was already held, a take of one that
wasn't, the same link or description again, a key suspended that already was, a
group an agent is already in, a repeated request, an approval of a grant that
is approved and fresh, and a refusal of one already refused write nothing. No
record holds a token, a secret or a header.

A failed probe (`tool_probe.failed`) is an [audit record](audit.md#what-is-recorded)
too, naming the server, with one word for why; the server's log says more in a
warning.

Running or managing an agent doesn't show its records. An admin or an auditor
[reads them](audit.md#who-reads-what) with `actor=` and the agent's ID; anyone else
reads those of what the agent did on their behalf.

## On the command line

`sekisho agents` acts as you; see [the CLI](cli.md#agents). Tool requests are
`sekisho agents grants`, and an owner's decisions are
[`sekisho grants`](cli.md#grants).
