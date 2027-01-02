# Budgets and spend

Sekisho records what every model request costs, in US dollars, and refuses
new requests once a budget they count against is used up. Only admins
manage budgets; anyone can read [their own spend](#your-spend).

## Budgets

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/budgets \
  -d '{"name": "data team", "scope": "environment", "environment": "data-team",
       "limit": "500", "window": "month"}'
```

| Field | Meaning |
|---|---|
| `name` | Up to 100 characters, shown in refusals |
| `scope` | What the budget counts, with the field it needs: `person` with `person` (a user ID) and optionally `environment` to count only that environment; `environment` with `environment`; `key` with `key` (an environment key's ID) |
| `limit` | Dollars, such as `"500"` or `"12.50"` |
| `window` | `day`, `week` or `month` |
| `calendar` | `true` (the default): UTC days, ISO weeks from Monday, calendar months. `false`: rolling windows of 1, 7 or 30 days, counted from when the budget was made |

A request counts against every budget that applies to it: its person's
(the key's owner, or whoever signed in), its environment's, and its key's.
`GET /api/v1/budgets` lists every budget and `DELETE /api/v1/budgets/{id}`
deletes one. Deleting an environment deletes its budgets and its keys'.

### Budgets on an agent

An [agent](agents.md) is a person budget's person like any other: its
requests are charged to it, under every budget that counts the agent. What an
agent's keys spend is the agent's, not the person's who made the key. An admin
can add one with `scope: person` and the agent's ID (`GET /api/v1/agents`
shows it), and so can anyone who holds Manage on the agent, without being an
admin:

```bash
curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' \
  https://sekisho.example.com/api/v1/agents/reports-bot/budgets \
  -d '{"name": "reports bot", "limit": "25", "window": "month", "environment": "data-team"}'
```

The body is the table's fields without `scope` and `person`; `environment` is
optional and limits the budget to one environment. The answer is the budget,
with `person` set to the agent's ID. `DELETE
/api/v1/agents/{name}/budgets/{id}` deletes one, and only one of the agent's.
An agent's budgets are listed in `GET /api/v1/agents/{name}` for those who
hold Manage, and in `GET /api/v1/budgets` for admins. Nothing about how a
request is charged changes.

`GET /api/v1/me/spend` called with an agent's key answers the key's budgets
and its environment's, like any key's. It does not list the agent's own person
budgets, though they count the key's requests: to see them, read `GET
/api/v1/agents/{name}` (for those who hold Manage) or `GET /api/v1/budgets`
and `…/budgets/{id}/status` (admins).

## How much is left

`GET /api/v1/budgets/{id}/status` answers the budget with `spent` in its
current window, `resets_at`, and `exhausted`.

When a budget is used up, the gateway refuses new requests that count
against it with 402 `budget_exhausted`, naming the budget and when it
resets ([refusals](gateway.md#when-the-gateway-says-no)), and the header
`x-should-retry: false`: a retry can't help until then. In the end-to-end
tests every coding tool of release 1 showed the message within 30 seconds,
where on a 429 most retried for minutes; Codex retries five times first,
and none of those retries reaches the provider. If several are
used up, it names the one that resets last. Requests already running are
not cut off, so spend can go a little over a limit.

## Your spend

`GET /api/v1/me/spend` answers anyone signed in the budgets that count
them: their own (in any environment), those of the environments they may
use, and those of their keys that aren't revoked. Called with an
environment key, it answers the key's own budgets and its environment's.

```json
[{"scope": "environment", "name": "data team", "environment": "data-team",
  "limit_usd": "500", "spent_usd": "123.45", "resets_at": "2026-12-01T00:00:00Z"}]
```

Each is `{scope, name, limit_usd, spent_usd, resets_at}` for the current
window, with `environment` for an environment's budget or a person's
within one, and `key` (its ID) for a key's.

## How a request is charged

Each request is charged once, when it ends, to every budget it counts
against. It has an ID, which Sekisho takes with the first charge: a report
that comes a second time, or a charge tried again after a database error,
changes nothing. What it cost comes from the first of these that applies:

1. When the provider reports how many tokens it used and the model has
   [its own prices](providers-and-models.md#models), Sekisho prices the
   provider's counts: input, cache reads, cache writes and output. The
   prices are the model's as the environment lists it, even when the
   provider reports a dated name such as `claude-sonnet-4-5-20250929`.
2. When the provider reports and the model has no prices of its own, the
   cost agentgateway's model catalog gives.
3. When an answer ends before the provider reports (the tool hung up, a
   revoked key cut it, or Sekisho stopped), or comes from a host that
   reports no usage for it, or with a count of no output tokens although
   the tool received text, an estimate, at the model's prices or else at
   agentgateway's catalog prices:
   - input: the provider's count if it sent one, else agentgateway's own
     count of the prompt;
   - output: the answer text the tool received, counted the way
     agentgateway counts (OpenAI's `o200k_base` tokens, times 1.3 for
     Claude models, or 1.6 from Claude 4.7), or the provider's count so
     far if that is more.

   This goes for a stream and for an answer that comes whole, as one JSON
   body, in every API format but one. The answer text is what the model
   wrote: its text, its reasoning where the host sends it, and the
   arguments of its tool calls. Of a whole answer, Sekisho reads the first
   1 MiB, images and other data in it included, so text beyond that isn't
   counted. That much text alone is over 200,000 tokens of English.

   The format that isn't read is a Gemini stream asked for without
   `?alt=sse`, which comes as one JSON array. If it ends before
   agentgateway reports its usage, only its prompt is charged.

   A model that has a price only under the name the provider answered with
   is found by agentgateway and not by Sekisho. The charge is then what
   agentgateway's report came to, even if the answer went on after it.

   Some hosts send the usage so far with every chunk, as vLLM can. Sekisho
   then takes the last count of a finished answer, from the answer itself.
   That is the provider's figure and no estimate.

   When the tool hangs up, agentgateway stops the provider's answer too,
   so the provider never reports, and the charge is the prompt plus the
   answer relayed before the hang-up.

   Sekisho waits 5 seconds after an answer ends for agentgateway's report
   before it estimates, so a late report still wins. A request that seems
   to hang is estimated only after an hour without a change, so a long
   answer is never cut short.
4. When the provider answered with an error and reported nothing, nothing;
   nor when the request failed before any answer reached the tool.
5. When there was an answer but nobody counted anything of it, nothing: its
   record is an estimate without a cost.

agentgateway asks every Chat Completions stream for its usage
(`stream_options.include_usage`), whatever the tool sent, so a tool may
get a last chunk with the usage that it didn't ask for. Hosts that report
usage only when asked, such as Groq, therefore report it.

Counting tokens (Anthropic's `count_tokens`, Gemini's `countTokens`) is
never charged, whether the provider counts or agentgateway does for a
provider that can't. A request nothing can price (no prices of its own,
and none in the catalog) is charged nothing, and its
[record](#what-is-kept-of-each-call) says it had no price. The server's
log warns of it, once for each model until Sekisho restarts. The
catalog is the one in the agentgateway release Sekisho pins, and a new
release can drop models: v1.8.1's dropped 137 that v1.7.0's priced, among
them OpenAI's `gpt-4` and `gpt-4-turbo`, and changed the prices of about
125. Give a model its own prices if it must always be charged, and at
exactly those prices. A request made with a
session token counts against its person's budgets, like one made with
their key.

If the database is away when a request ends, Sekisho tries twice more within
a second. If it still can't write, the server's log says so at `error`, and
neither the budgets nor the record have the request, unless another replica
relayed its answer or [keeps a report of it](#with-several-replicas), and
charges it later.

### A second model

A request may [name another model](gateway.md#a-request-that-names-another-model),
as a fallback or for a tool. Its record names the model in `model`, and what is
charged depends on that model:

- if it has prices of its own, all the tokens the provider counts are charged
  at those prices, whichever model used them. That is too little when the
  other model costs more, and too much when it costs less;
- if it has none, agentgateway's catalog prices the model that answered, and
  each step of an Anthropic answer at its own model. Where it doesn't know
  that model, it takes the prices of the one in `model`. Prices that an admin
  gave the other model aren't used.

When an answer is cut off, the estimate uses the prices of the model in
`model`, whichever answered, and leaves out what an Anthropic advisor used.
The image tokens that OpenAI's `image_generation` tool reports apart from
the others are never charged.

To limit the error, don't list two models of one provider at different prices
in an environment whose tools use such fields.

### With several replicas

An answer passes through one replica, and agentgateway may report its usage to
another. A complete report is charged by whichever replica gets it. Any other
request is charged by the replica that relayed its answer: it knows whom to
charge, what the tool received and which counts the provider sent, whatever
reaches the others. The database takes each request once.

A replica that gets an incomplete report of another's request keeps it, and
looks every 30 seconds whether the request is recorded. It charges the
request itself only once the other replica is gone: that one said it stopped,
or hasn't renewed its row in the table `replicas` for a minute (it does so
every 10 seconds). The charge is then what the report says: the prompt, and
the output tokens counted so far if it has them. The server's log warns of it.
A replica that stops, or already keeps 4,096 reports, looks at once, and
leaves the request to the other if that one is still there. A database error
at that look is tried twice more, as a charge is.

A request can then still be charged too little, or not at all, when the
replica that relays its answer:

- is killed or crashes before the answer ends. If agentgateway reported to
  another replica, that one charges what the report says; if not, nobody
  does. Nor does anyone if that other replica itself stops, or has no room
  for the report, within a minute of the first one's end: it still takes the
  first for running;
- can't reach the database for more than a minute while it runs;
- runs, but couldn't write the request. If another replica keeps a report, it
  charges what the report says once the first one stops, or after 24 hours at
  the latest. The charge then counts in the budgets' window of that moment,
  not of when the request ended;
- never records the request, as during an upgrade while agentgateway still
  has the configuration of an older Sekisho. A report another replica keeps
  is then charged after a little over an hour.

Run one version of Sekisho at a time: an older replica doesn't check with the
others, so an old and a new one running together can charge a request twice.

## What is kept of each call

Every model request that got past Sekisho's checks becomes one record, saved
together with what it adds to the budgets: both are there, or neither is.
It is there a moment after the answer ends. A request that failed or was cut
off can take about five seconds more, while Sekisho waits for its usage.
You can [read and export](audit.md#reading-and-exporting) them, there with an
input count that includes the cache. They are in PostgreSQL, in the table
`model_calls`, and Sekisho deletes them after [90 days
or more](audit.md#how-long-records-are-kept). A record can't be changed or
deleted in place. It never holds a prompt, an answer, a
token or the client's address. It holds:

- when the request started, and its ID;
- who is charged: the person or the agent, with their name or email as it
  was, and for an agent the person behind it (its key's creator, or whoever
  acts as it); and the key's ID, if a key was used;
- the environment, with the [labels](environments-and-keys.md#labels) it had
  when the request started: changing them later doesn't change old records;
- the provider and the model;
- the tokens: input, output, cache reads and cache writes, each apart, so
  input is the prompt without what was read from or written to the cache;
- what it cost: the total, which is what the budgets were charged, and its
  parts for input, output, cache reads and cache writes;
- how it was priced (`priced_by`): `admin` for the model's own prices,
  `catalog` for agentgateway's catalog, `unpriced` for neither; and whether
  it is an estimate, which it is when Sekisho and not the provider counted
  the prompt or the answer, or when only part of the answer was priced;
- the answer's HTTP status;
- the coding tool with its version and session, the `User-Agent` and the
  trace ID, [where the client gives them](gateway.md#which-coding-tool-made-a-call).

A figure nobody gave is left empty, never 0. OpenAI, Gemini and the hosts
that speak OpenAI's API don't say how many tokens they wrote to the cache, so
those calls have no count of cache writes, and some hosts don't count cache
reads either. A cache part also has no cost when the catalog has no price for
it: its tokens are then in the cost of the input.

Each part is rounded to a millionth of a dollar by itself, so the parts can
differ from the total by a few of those. The total is the figure that counts.

An `unpriced` record has no cost, rather than a cost of 0. It is a request
nothing can price; one that was answered, but nobody counted anything of the
answer; or one that failed: that has the provider's error status, or none if
no provider answered, and no tokens.

Sekisho also adds each call to a total for its day (UTC), in the table
`spend_daily`, by person or agent, environment, key, model, coding tool and
labels. A request that runs past midnight, or into a new month, belongs to
the day it started. Budgets go by when it is charged, which is as it ends
unless another replica had to [do it later](#with-several-replicas).
Sekisho deletes daily totals after [400
days](audit.md#how-long-records-are-kept), so they normally outlive the calls
they add up. An admin can set another time for either.
No budget changes when calls or totals are deleted.
