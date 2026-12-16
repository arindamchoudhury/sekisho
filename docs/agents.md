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
- An agent can't be put in a group named in `SEKISHO_ADMIN_GROUPS`; the
  groups route answers 422 on `user`. No agent is an admin.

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

## The routes

All under `/api/v1`, JSON, with a session token. "Level" means the caller's.

| Call | Who | What it does |
|---|---|---|
| `POST /agents` `{name, description}` | admin | Make an agent. The name is a lowercase slug; `description` is optional |
| `GET /agents` | admin | Every agent with its grants, groups, link and whether it is disabled |
| `GET /me/agents` | anyone signed in | The agents you hold a level on, each with your own levels, and nobody else's grants |
| `GET /agents/{name}` | any level | One agent. `grants` (each `{level, user, email}` or `{level, group}`), `groups` and `budgets` are shown only to those who hold Manage |
| `PATCH /agents/{name}` | manage | `{description?, entry?}`. `entry` is `"a2a-agents/<source>/<name>"` of an A2A entry in the catalog, or `null` to unlink it. Another field is 400; an entry that isn't there or isn't an A2A entry (422 on `entry`) or is another agent's address (409) is refused |
| `POST /agents/{name}/disable`, `/enable` | admin | Disable or enable it. A disabled agent's keys are `invalid` |
| `PUT`, `DELETE /agents/{name}/access/{level}` `{user}` or `{group}` | `run` and `manage`: manage; `call`: admin | Give or take a level. Give exactly one of `user` (a person's ID) and `group`; 204 either way, and taking what isn't held is fine |
| `GET /agents/{name}/keys` | run or manage | The agent's keys, never their tokens |
| `POST /agents/{name}/keys` `{environment, name, expires_at?, limits?}` | run | Make a key; its token is in the answer, this once |
| `POST /agents/{name}/keys/{id}/{suspend,resume,revoke}` | run | Change one of the agent's keys (204). A key an admin suspended is resumed only by an admin (409 for anyone else) |
| `POST /agents/{name}/keys/{id}/rotate` `{name, expires_at?}` | run | Make a new key for the same environment, with its token in the answer, and end the old one within 24 hours |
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

A key made by someone who later loses Run stays in the list as `invalid`
until a person who holds Run revokes it, or the creator gets Run back. Anyone
holding Run can suspend, resume, revoke and rotate any of the agent's keys;
rotating makes the new key in your name, so it works while you hold Run.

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

Each grant, take, disable, enable, link change, description change, budget
change, key suspend or resume, and each time an agent joins or leaves a group
(`agent_group.joined`, `agent_group.left`, with the actor, the group and the
agent) is written to the server's log as an event with target `audit`
(`agent_access.granted`, `agent_access.taken`, `agent.created`,
`agent.disabled`, `agent.enabled`, and so on), naming the actor, the agent and,
for a level, its subject. Only a change is an event: a grant that was already
held, a take of one that wasn't, the same link or description again, a key
suspended that already was, and a group an agent is already in write nothing.
People joining or leaving groups write no event. No event holds a token or a
secret. Key creation, rotation and revocation are written by the store as
[described](environments-and-keys.md#keys-an-agent-owns).

## On the command line

`sekisho agents` acts as you; see [the CLI](cli.md#agents).
