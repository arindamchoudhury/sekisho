# F1c review 3 of 3: tests and docs

Read at `e45e8f5` plus the working tree. Nothing was run: every statement is
from reading. **0 Critical, 1 Important, 6 Minor.**

## Important

### I1. The upgrade notes don't warn about the servers this change newly removes
`docs/running.md:71-78` ("Before you upgrade") and `:87-95`.

The list of hosts to look for holds only the ranges "that an earlier version
took for public" (`192.0.0.0/24`, `198.18.0.0/15` and so on). This change also
removes, within about 30 seconds of the upgrade, a server whose entry settles
the sign-in and

- is at an ordinary private address (`10.0.0.0/8`, `192.168.0.0/16`, ...) from a
  source without `allow_private_network`; or
- has a host that only the gateway's network resolves, not Sekisho's.

Both worked before: agentgateway makes the calls, `docs/running.md:66-69` says
Sekisho doesn't check where those connect, and the entry was never checked. It
mostly concerns `sign_in: none`, since connecting an account already needed an
allowed address. An admin who follows the notes finds nothing to do, upgrades,
and the tools go. The second case can't be cured with `allow_private_network`
either, and no page says so.

Fix: after the "Before you upgrade" paragraph (line 78), add:

> Look too for remote MCP servers whose entry [settles the
> sign-in](mcp.md#how-sekisho-knows-a-server-signs-people-in), such as with
> `sign_in: none`. An earlier version didn't check their addresses. Now one
> leaves its environments' tools within about 30 seconds of the upgrade if it is
> at any private address in the table and its source lacks
> `allow_private_network`, or if its host doesn't resolve from the Sekisho
> server, even if it does from the gateway.

## Minor

### M1. No test shows that a settled server is sent nothing
`crates/sekisho-mcp/tests/refresh.rs:393-429`.

The brief and `docs/mcp.md:568` promise it, but a version that calls `check()`
for a settled entry and keeps only the refusal passes every test: the entry, not
the stored answer, decides `sign_in`, so `open` and `oauth` look the same.

Fix: in `an_entry_that_settles_its_sign_in_has_its_address_checked_daily` add
`let quiet = common::Site::start().await;`, the server
`("quiet", quiet.url("/mcp/quiet"), &closed)`, and after the first `check_due`
`assert_eq!(quiet.hits("/mcp/quiet"), 0);`. `Site` counts every request by path,
POST included.

### M2. The private-address case has no test for a settled entry
`refresh.rs:359` and `:406` both pass `allow_private = true`.

It is the effect most admins will meet (I1), and nothing would notice
`reachable` being given `true` for settled entries.

Fix: a short test with `world(vec![("open", "/mcp/open".into(), &closed)], false)`
(the mock is on `127.0.0.1`): after `check_due`, `sign_in(&w, "open")` is
`Unsupported(_)`.

### M3. An entry set back to `auto` loses an answer Sekisho already had
`crates/sekisho-store/src/mcp/flows.rs:142-153`; `docs/mcp.md:564-566, 578-580`.

A passed address check stores `unknown` over `none` or `oauth`, also for a
server that has challenged. Set back to `auto`, the server is out of the tools
until the next round (up to about 30 s). Before this change the stored answer
stayed and it was in at once. The docs say a server whose refusal turned sign-in
on stays "whatever a later check finds", and only "a new entry" stays out. No
test covers a challenged server here: the store test uses one that never
challenged.

Fix, at least in the docs, `mcp.md:578`: "so a new entry, or one set back to
`sign_in: auto`, stays out of an environment's tools for up to that long, unless
it settles the sign-in". For the challenged server, either accept it, or have
`record_address_check` store `OAuth` instead of `Unknown` when the address passes
and `challenged` is true, and test it in the store: challenge, pass, back to
`auto`, and `env_servers` still says `OAuth`.

### M4. "Sends it nothing" is too broad
`docs/mcp.md:568-569`.

`docs/agents.md:63-68` says every listed `sign_in: none` server is asked for
`tools/list` about every 10 minutes. The new text says Sekisho "checks only the
server's host and address, and sends it nothing". An admin reading a server's
log would find the two at odds.

Fix: "When the entry settles the sign-in, this check looks only at the server's
host and address, and sends the server nothing. It runs soon after the entry is
new or its URL changes, then daily. ([Listing its
tools](agents.md#what-an-agent-may-call) for agents is separate.)"

### M5. "Checking MCP servers" wasn't updated
`docs/running.md:213-217`.

It still says `serve` only asks servers whether they sign people in. Settled
servers are now checked there too, and every server's host must resolve from
Sekisho, which is a network requirement an operator needs here.

Fix: "Every 30 seconds `serve` checks the remote MCP servers that are due: their
host and address, and, unless the entry settles it, [whether they sign people
in](mcp.md#how-sekisho-knows-a-server-signs-people-in). It also asks servers to
revoke the tokens of connections that were removed. So Sekisho must be able to
resolve the host of every server in your catalogs, and needs outbound HTTPS to
them and to their authorization servers."

### M6. The new test mixes two clocks
`refresh.rs:444` (the same pattern as the older `:253`).

`next_check_at = now()` is PostgreSQL's clock; `due_checks` compares it with the
test process's. If the container's clock is ahead by more than the few
milliseconds between them, nothing is due and the last loop fails. Docker
Desktop's clock can drift; I have not seen it fail.

Fix: `set next_check_at = now() - interval '1 minute'`, in both places.

## The tests otherwise

- They prove the behaviour. The daily test covers all four ways to settle (`none`,
  `oauth`, a scope cap, a required client), a first refusal with no earlier one,
  23 h against 25 h, and a refusal after a challenge. Using `record_check` for
  settled entries would fail it on `oauth`.
- The store test catches dropping `failures = 0` (its last assertion) and
  dropping the `settles_sign_in()` condition (the 23-hour assertion, or the one
  after `update`), and shows that a pass resets the count.
- The assertion removed from
  `an_entry_that_settles_its_sign_in_comes_back_once_its_address_passes` ("still
  due") was about the old behaviour. What it protected, being asked at once when
  set back to `auto`, is now in the store test. Nothing worth keeping is lost.

## Other tests this change could break: none found

`check_due` runs only from `start_mcp_upkeep`, started only in
`crates/sekisho-server/src/main.rs:1087`. So no test in `sekisho-hooks`,
`sekisho-gateway`, `sekisho-testkit`, `sekisho-auth` or `sekisho-server` runs it
(the only test that starts `serve`, `sekisho-server/tests/log.rs:149`, expects
the start to fail). `refused_servers` has no caller left.

In e2e, every settled server:

| Where | Host |
|---|---|
| `a2a.rs:1473, 1642`, `act_as.rs:168`, `agents_acceptance.rs:187`, `agent_readonly.rs:164`, `audit.rs:289, 512`, `delivery.rs:415`, `key_limits.rs:174`, `scale.rs:77`, `tool_mcp.rs:66` (its `item`), `mcp.rs:266` (its `item`) | `mock-model:8000` |
| `mcp.rs:973`, `mcp.rs:1562` (servers that are down on purpose) | `mock-model:9` |

- **Resolves:** `mock-model` is a Compose service that no test stops
  (`e2e.rs:958` stops `moved-model`, a model provider). Port 9 doesn't matter:
  the check never connects, so both "down" servers stay in the config, which
  `mcp.rs:1562` needs.
- **Private allowed:** every e2e source comes from `add_source`, which sets
  `allow_private_network: true` (`sekisho-e2e/src/lib.rs:1003`).
- **Sekisho's own:** those are `sekisho:9080`-`9082`, `127.0.0.1:18080` and
  `127.0.0.1:3000` (`e2e/docker-compose.yml:81-99`). `mock-model` is another
  container on other ports.
- `catalogs.rs:422` names `mcp.example.com`, but doesn't settle its sign-in, so
  nothing changes for it.

Two effects to know if a run fails, neither needing a change:

- The first check of each settled entry now writes a row and notifies, so the
  hooks reload and the config is rendered once more, up to 30 s into a test. The
  config comes out the same and isn't published again, so no session or stream
  should end.
- One failed lookup of `mock-model` inside the container now takes a settled
  server out for a minute, and `session_with` (`mcp.rs:229`) waits 30 s. The
  sign of it is the log line "an MCP server failed the check of its host and
  address".

Suites worth starting: `mcp`, `a2a`, `audit`, and `scale` if time allows.

## Docs otherwise

The other changed sentences match the code: the retry times, daily after a pass,
in at once and out if the check fails, `sign_in` edits not bringing a refused
server back sooner, and in `running.md` the "within about 30 seconds ... never
checked it" and "One kind stays" statements. `docs/gateway.md:278-280`,
`docs/catalogs.md:281-300`, `docs/environments-and-keys.md` and the README need
no change.
