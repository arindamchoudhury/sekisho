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
against:

1. When the provider reports how many tokens it used and the model has
   [its own prices](providers-and-models.md#models), Sekisho prices the
   provider's counts: input, cache reads, cache writes and output. The
   prices are the model's as the environment lists it, even when the
   provider reports a dated name such as `claude-sonnet-4-5-20250929`.
2. When the provider reports and the model has no prices of its own, the
   cost agentgateway's model catalog gives.
3. When a stream ends before the provider reports (the tool hung up, a
   revoked key cut it, or Sekisho stopped), or ends with no usage at all
   from a host that doesn't report it on streams, an estimate, at the
   model's prices or else at agentgateway's catalog prices:
   - input: the provider's count if it sent one, else agentgateway's own
     count of the prompt;
   - output: the answer text the tool received, counted the way
     agentgateway counts (OpenAI's `o200k_base` tokens, times 1.3 for
     Claude models, or 1.6 from Claude 4.7).

   When the tool hangs up, agentgateway stops the provider's answer too,
   so the provider never reports, and the charge is the prompt plus the
   answer relayed before the hang-up.

   Sekisho waits 5 seconds after a stream ends for agentgateway's report
   before it estimates, so a late report still wins. A request that seems
   to hang is estimated only after an hour without a change, so a long
   answer is never cut short.
4. When the provider answered with an error and reported nothing, nothing;
   nor when the request failed before any answer reached the tool.

agentgateway asks every Chat Completions stream for its usage
(`stream_options.include_usage`), whatever the tool sent, so a tool may
get a last chunk with the usage that it didn't ask for. Hosts that report
usage only when asked, such as Groq, therefore report it.

Counting tokens (Anthropic's `count_tokens`, Gemini's `countTokens`) is
never charged, whether the provider counts or agentgateway does for a
provider that can't. A request nothing can price (no prices of its own,
and none in the catalog) is charged nothing and logged as a warning. The
catalog is the one in the agentgateway release Sekisho pins, and a new
release can drop models: v1.8.1's dropped 137 that v1.7.0's priced, among
them OpenAI's `gpt-4` and `gpt-4-turbo`, and changed the prices of about
125. Give a model its own prices if it must always be charged, and at
exactly those prices. A request made with a
session token counts against its person's budgets, like one made with
their key.
