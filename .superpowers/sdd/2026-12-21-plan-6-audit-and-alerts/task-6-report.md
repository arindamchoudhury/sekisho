# Plan 6, Task 6 report: model calls, one row per request, which charges the budgets (D364)

Model ID: `claude-opus-5-6`, high effort. BASE `76aa3af`. Nothing is committed
or staged. `Cargo.lock` is unchanged. Status: DONE_WITH_CONCERNS (the concerns
are at the end; none is a failing test).

## What was built

- **Migration 0027**: `model_calls` (partitioned by month, append-only, like
  0026), `model_call_ids` (what makes a request count once), `spend_daily`, and
  the SQL function `sekisho_add`.
- **`sekisho_store::model_calls`**: `Store::record_model_call(call, budgets,
  now) -> Charged { new, crossings }`. One transaction: the request ID, the row
  with its day's total (one statement), then each budget. `crossings` gives the
  50, 80 and 100 % thresholds this charge crossed; nothing uses them until
  Task 15.
- **Hooks** (`ratelimit.rs`, `tally.rs`, `cache.rs`, `authz.rs`): reports,
  estimates, unpriced calls and errors all go through `record_model_call`. The
  old "no price" warnings are gone: the row says so.
- **Rendered config**: six new descriptor entries (`tool`, `tool_version`,
  `session`, `user_agent`, `trace_id`, `on_behalf_of`), all from
  `extauthz.*`/route metadata and each with a default; five new measures
  (`cost_input`, `cost_output`, `cost_cache_read`, `cost_cache_write`,
  `status`); three new hook answer headers (`x-sekisho-user-agent`,
  `x-sekisho-trace`, `x-sekisho-on-behalf-of`), stripped like the others.
- **Partitions**: `model_calls` is in the list Task 3's code makes partitions
  for, and a call whose month has none makes it and tries again.
- **e2e**: new `spend.rs`; `act_as.rs` checks the delegated call's row; the mock
  model has a new `x-mock-status: n` header (answers a provider error).
- **Docs**: `budgets-and-spend.md` (new section "What is kept of each call"),
  `audit.md`, `gateway.md`, `environments-and-keys.md`, `docs/README.md`,
  `README.md`.

## How each ruling was met

1. **Total unchanged.** Admin prices, else agentgateway's catalog cost. Parts of
   a catalog call are agentgateway's own (`llm.cost.*`), else
   `catalog::rates`. An unknown part is NULL. A cache part the catalog has no
   price for is NULL, and its tokens are in the input's cost. Rounding is
   documented; on the e2e stack the largest gap was 0.
2. **No request ID**: one is made once, before the first attempt.
3. **Unpriced and error calls** are rows with `priced_by = 'unpriced'` and NULL
   costs, enforced by a CHECK, so neither can look like a priced call that cost
   0. Status is NULL when no provider answered.
4. **Budgets commit with the row**; a deleted budget is skipped; lock order is
   the day's total, then budgets by ID, with a concurrency test in
   `tests/model_calls.rs`.
5. **Attribution** entries have defaults; an unparsable one is absent and the
   charge stands. Two `User-Agent` lines are charged, in hooks and e2e.
6. **`spend_daily`'s key** has no NULLs (nil ID, `''`, `unknown`, SHA-256 of the
   labels). `day` is the UTC day of `occurred_at`.
7. **Partitions**: see above; tested with a call from the previous month.
8. **Outage**: the same retries around the whole transaction. A repeat after a
   lost commit answer changes nothing.

No ruling proved wrong.

## RED and GREEN

RED, hooks tests against the old hooks code (WSL2,
`test -p sekisho-hooks --no-fail-fast`):

```
agent_keys  10 passed; 1 failed   an_agent_keys_spend_is_charged_to_the_agent
authz       40 passed; 1 failed   an_allowed_request_gives_the_record_its_user_agent_and_trace
delegated   15 passed; 1 failed   spend_is_charged_to_the_agent_and_a_person_budget_on_the_agent_counts_it
ratelimit   29 passed; 16 failed  a_repeated_report_is_charged_once, a_delegated_call_names_the_person,
                                  an_estimate_then_a_late_report_is_one_charge, labels_are_kept_as_they_were, ...
```

**Not test-first in two places.** The store code was written alongside its
tests, so there is no RED run for it; and the gateway crate didn't compile at
that point (new `Measure`s), so its render tests have no RED run either. The
mutations below stand in for the store's.

Mutations (WSL copy only, one at a time), each caught:

| Change | Tests that fail |
|---|---|
| A taken request ID is ignored | `a_repeated_charge_changes_nothing`, `the_same_request_at_once_is_charged_once` |
| A missing cache count is 0 | `cache_counts_are_null_when_the_provider_gives_none`, `a_catalog_price_has_agentgateways_parts` |
| The last call's names win | `labels_are_kept_as_they_were`, `a_call_belongs_to_the_month_it_started_in` |
| Requests without an ID share one | `a_call_without_attribution_is_still_charged` |
| No creator from the key | `an_agent_key_call_names_the_agent_and_its_creator` |

## Every check, with its real result (all in WSL2)

| Command | Result |
|---|---|
| `test --workspace --locked --no-fail-fast` | 1819 passed, 0 failed, 260 ignored. Run before the mutations and not repeated: since then only comments, the mock model's `x-mock-status` and the e2e test changed |
| `test -p sekisho-store --test model_calls` (last, forced rebuild) | 15 passed |
| `test -p sekisho-hooks --test ratelimit` (last, forced rebuild, twice) | 45 passed, twice |
| `validate.sh` on the golden config, against v1.8.1's schema | VALID |
| e2e `spend`, first run | **1 passed, 1 failed** (below) |
| e2e `spend`, after the fix | 2 passed |
| e2e `act_as`, `audit`, `e2e`, `hosts` | 1, 3, 28, 21 passed |
| e2e `a2a`, `agent_readonly`, `agents`, `key_limits`, `mcp` | 19, 2, 2, 7, 33 passed |
| `cargo fmt --check`; `clippy --workspace --all-targets --locked -- -D warnings` (last, on the final code) | both clean |
| `test -p sekisho-testkit` (last, after the mock changed) | 56 passed. The first try never started: WSL refused the connection (`0x8007274c`) |

Not run: the e2e suites `agents_acceptance`, `catalogs`, `delivery`, `people`,
`scale`, `tool_mcp` and `spike_plan6`.

The stack's own database after every suite: 131 calls and 131 request IDs taken;
the rows' total and `spend_daily`'s are both 306,392 micro-USD; no error and no
"spend not recorded" in Sekisho's log. The stack is removed (`down -v`).

### Failures on the way

- **e2e `spend`, first run**: `errors_estimates_and_counts_are_told_apart`
  expected a 404 from the mock at an unknown path, but the mock answers 200
  `{"mock":"unrouted"}` there. The test's assumption was wrong, not the
  recording. Fixed with `x-mock-status`, which answers a real provider error
  (429), and the suite run again.
- **After the mutations, two `ratelimit` tests and two `model_calls` tests
  failed on the right code.** Cause: `rsync -a` restored the sources with their
  old times, so cargo kept the mutated build. Confirmed: the sources' SHA-256
  matched the checkout's, and a forced rebuild passed. It also means mutation 1
  was still compiled in during mutations 2-5, so
  `a_repeated_report_is_charged_once` failed there too; the table leaves it out.
  Anyone who changes a file only in `~/sekisho` meets this.

## Added time per call: `record_model_call` against the old `charge`

WSL2, release build, PostgreSQL 18 with `fsync=off`, medians. "Old" is reading
the budget and an upsert per budget, each committed alone.

| Budgets | At once | Old | New | Difference |
|---|---|---|---|---|
| 3 | 1 | 3.3-3.8 ms | 2.2-2.4 ms | about 1.2 ms less |
| 3 | 16 | 9.0-9.3 ms (p95 13), ~1,650/s | 5.9-6.3 ms (p95 25-27), ~1,640/s | 3 ms less, worse p95 |
| 1 | 1 | 1.05-1.10 ms | 2.1-2.2 ms | about 1.1 ms more |
| 1 | 16 | 2.7-2.8 ms (p95 5), ~4,950/s | 5.4-5.6 ms (p95 25), ~1,690/s | 2.8 ms more, a third of the rate |
| 0 | 1 | nothing written | 1.6 ms | 1.6 ms more |
| 0 | 16 | nothing written | 3.0 ms, ~4,860/s | 3.0 ms more |

None of it is on the request's path: the charge runs on its own task after the
answer. With `fsync` on, each figure gains the disk's commit time, which was not
measured. e2e's `hooks_add_under_5ms_median` passed.

## Choices, and deviations from the brief

- `model_call_ids` is a table of its own: a unique key on a partitioned table
  must hold the partition key, and a repeat can carry another time.
- `spend_daily` also keeps `payer_name` and `environment_name` (latest), since
  the totals outlive what they name. `calls` counts errors and unpriced calls.
- `sekisho_add` stops totals at the largest bigint, budgets' too, so one
  overflow doesn't make every later charge fail.
- Entries `trace_id` and `on_behalf_of`, the `cost_*` and `status` measures and
  the three hook headers are beyond the brief's list (rulings 1, 3 and 5 need
  them).
- The names, labels and times are those of the request's first report, not its
  last.
- An environment missing from the cache gets a nil ID, its name and `{}`
  labels; an unknown person has an ID and no name. The charge stands.
- `Store::charge` stays as a `#[doc(hidden)]` test fixture.

## Concerns

1. **Charges that share one budget queue behind each other** for the whole
   transaction: about 1,650 a second for one budget here, a third of before.
   The p95 at 16 at once is about 25 ms. Fine for release 1; worth knowing.
2. **`model_call_ids` has no retention yet.** Task 12's text doesn't name it. It
   has `occurred_at` but no index on it.
3. **`input_tokens` leaves out cached tokens**, while OpenTelemetry's
   `gen_ai.usage.input_tokens` includes them: Task 13's export must add them.
4. **Failed and cut-off calls are recorded about 5 s late** (`TALLY_WAIT`),
   documented.
5. **A request whose stream was on another Sekisho replica and that got no
   report has no row** (as before, it isn't charged either): plan 8.
6. If reading prices or budgets fails after the retries, neither row nor charge
   is written (as before, logged at `error`).
7. Deleting an environment cascades over several budgets and could, rarely,
   deadlock with a charge; the retries cover it. Not tested.
8. "The commit went through but its answer was lost" is covered by repeating the
   call, not by cutting a connection.

## For the design to record

- The guard table, and that a repeat changes nothing whatever it carries.
- `priced_by = 'unpriced'` with NULL costs for both an unpriced call and an
  error; status NULL when no provider answered.
- Parts are rounded alone and may be NULL; the total is what was charged.
- `occurred_at` (the request's start) decides the day and the month; the budget
  window goes by when the charge is made.
- `spend_daily`'s two name columns; totals stop at the largest bigint.
- The skill `working-with-agentgateway` could gain that `response.code` and
  `llm.cost.*` work as descriptor costs (seen on the e2e stack). Not edited.

## Files changed

- `crates/sekisho-core`: `src/{pricing,coding_tool,lib}.rs`, `tests/coding_tool.rs`
- `crates/sekisho-store`: `migrations/0027_model_calls.sql` (new),
  `src/model_calls.rs` (new), `src/{budgets,keys,lib}.rs`,
  `src/audit/partitions.rs`, `tests/model_calls.rs` (new), `tests/{audit,people}.rs`
- `crates/sekisho-hooks`: `src/{authz,cache,ratelimit,tally}.rs`,
  `tests/{agent_keys,authz,delegated,extproc,ratelimit}.rs`
- `crates/sekisho-gateway`: `src/render/mod.rs`, `tests/{render,render_a2a,render_mcp}.rs`,
  `tests/golden/basic.yaml`
- `crates/sekisho-testkit/src/main.rs`; `crates/sekisho-e2e`: `src/lib.rs`,
  `tests/spend.rs` (new), `tests/act_as.rs`
- `README.md`, `docs/{README,audit,budgets-and-spend,environments-and-keys,gateway}.md`

# Fix round 1

Still uncommitted, nothing staged, `Cargo.lock` unchanged. Tests first, all in WSL2.

## 1. An incomplete report no longer takes the request's ID (Important): fixed

**What agentgateway does** (read at v1.8.1, `crates/agentgateway/src/llm/mod.rs`):

- A buffered answer is reported as soon as the provider's whole body is in,
  *before* the client or ext_proc gets any of it. So an incomplete report can
  come before the tally ends, by as long as the finished answer takes to relay.
  agentgateway puts no limit on a slow client there.
- A stream is reported when the usage chunk comes, or when the provider's side
  ends. Its report has no `response.code`.

**What Sekisho does now.** An incomplete report (no output count, or no usage
with a 2xx) that has an ID and no tally here is kept in a task the drain counts,
then written as an estimate. The database's first writer wins.

- `FALLBACK_WAIT` is 3 minutes: the other replica's `TALLY_WAIT` (5 s), its
  pauses (0.5 s) and three tries each held by a lock for at most 30 s are 96 s,
  which leaves over 80 s for relaying a finished answer.
- `FALLBACKS_MAX` is 4,096 kept at once, a few KB each. One more is written at
  once.
- On shutdown a kept report is written 5.5 s after streams are told to end,
  inside the 7 s a stop already waits for charges. Later ones are written at
  once. The drain now remembers when it told streams to end.
- Errors, and reports without an ID, are written at once, as before.
- An answer nobody gave any count for is now an unpriced estimate, not a priced 0.

**Limits that remain** (in `docs/budgets-and-spend.md`, "With several replicas"):

- A Claude stream that broke off after `message_start` is reported with that
  event's output count. A replica without the tally can't tell it from a real
  one and charges it as it stands. `llm.finishReasons` exists in
  agentgateway's CEL and might tell them apart with one more measure; not tried.
- A buffered answer that takes the client over about 80 s to receive, or that is
  still on its way when the replica holding its report stops.
- A stream without any usage whose request-side call reached another replica has
  no row and no charge, as before (concern 5 above).

## 2. A warning for each unpriced model: fixed

One `warn` per model per process, for a reported or an estimated call: "no price
for this model: its calls are recorded but charged nothing until it is given
prices", with `model` and `environment`. Not for errors. At most 1,000 names are
remembered; then it starts over. `budgets-and-spend.md` and
`providers-and-models.md` say so.

## 3. Charges can't starve request checks: fixed

`extAuthz` does use the same pool: it reads the budgets for every model request,
and refuses the request when that fails. `Store` now lets at most a quarter of
the pool (5 of 20, at least 1) record calls at once. The place is held for one
attempt, not during a retry's pause. Charges waiting for a place are still
counted by the drain. In `docs/running.md`.

One shared budget, a person per task, release build, PostgreSQL 18 with
`fsync=off`, three rounds, with a request check every 2 ms beside it. "No bound"
is a pool of 64, so 16 places:

| At once | Bound | Charge, median | p95 | Rate | Request check, p95 |
|---|---|---|---|---|---|
| 1 | 5 | 2.2 ms | 2.5 ms | 440/s | 1.5 ms |
| 16 | none | 5.7-6.0 ms | 26 ms | 1,641-1,661/s | 2.6-3.1 ms |
| 16 | 5 | 9.4-9.5 ms | 10-11 ms | 1,658-1,689/s | 2.0-2.1 ms |
| 64 | 5 | 37 ms | 40-43 ms | 1,672-1,695/s | 2.0 ms |

The rate is the same, the median is longer (it includes the wait for a place)
and the p95 falls from 26 to about 10 ms. **This replaces the p95 in concern 1.**
Not in last round's table: when all calls are also the same person's, model's and
tool's, they share the day's total too, and the rate is about 850/s with the
bound and 730/s without.

## 4. The month's boundary: test added, passed at once

`a_month_ends_at_midnight_utc` checks the partition and the `spend_daily` day at
23:59:59.999999 UTC and at 00:00:00 UTC. No code change was needed.

## Commands and output

RED, with the new API but no behaviour:

```
$ cargo test -p sekisho-hooks --test ratelimit
a_model_without_a_price_is_warned_about_once          left: []  right: ["no-such-model", "other-model"]
a_kept_report_is_charged_when_no_one_has_the_tally    left: [3000 x3]  right: [0 x3]
a_report_there_is_no_room_for_is_charged_at_once      left: [9000 x3]  right: [6000 x3]
a_stop_charges_the_reports_still_kept                 left: [6000 x3]  right: [6600 x3]
an_answer_without_any_count_has_no_cost               left: estimated false  right: true
an_incomplete_report_leaves_the_charge_to_the_replica_with_the_tally   (the review's finding: 0 charged, not 3,600)
test result: FAILED. 46 passed; 6 failed
$ cargo test -p sekisho-store --test model_calls
charges_on_a_busy_budget_leave_connections_for_request_checks: a connection for a request check: Elapsed
test result: FAILED. 17 passed; 1 failed
```

(The `left`/`right` lines are shortened.) Three new tests passed already:
`a_month_ends_at_midnight_utc`, `an_error_report_is_recorded_at_once` and
`a_failed_charge_gives_its_place_back`, which only guards the new bound.

GREEN, on the final code with a forced rebuild (the server too, since `main.rs`
changed; the other e2e suites were not run again, and no e2e suite runs two
replicas):

```
$ cargo fmt --check                                                   clean
$ cargo clippy --workspace --all-targets --locked -- -D warnings      exit 0
$ cargo test --no-fail-fast --locked -p sekisho-core -p sekisho-store -p sekisho-hooks \
    -p sekisho-gateway -p sekisho-testkit -p sekisho-server
1161 passed, 0 failed, 1 ignored
  core 155, store 317 (model_calls 18), hooks 367 (ratelimit 52), gateway 79, testkit 56, server 187
$ docker compose -f e2e/docker-compose.yml up -d --build --wait       (fresh volumes)
$ cargo test --locked -p sekisho-e2e --test spend -- --ignored --test-threads=1
test each_model_call_is_one_row_with_what_was_charged ... ok
test errors_estimates_and_counts_are_told_apart ... ok
test result: ok. 2 passed; 0 failed
$ docker compose -f e2e/docker-compose.yml down -v                    removed
```

## For the design to record

- The fallback's wait and bound, and the bound on charges (a quarter of the pool).
- An answer without any count is an unpriced estimate.

## Files changed this round

`crates/sekisho-hooks/src/{ratelimit,drain,extproc,tally}.rs`,
`crates/sekisho-hooks/tests/ratelimit.rs`, `crates/sekisho-store/src/{lib,model_calls}.rs`,
`crates/sekisho-store/tests/model_calls.rs`, `crates/sekisho-server/src/main.rs`,
`docs/{budgets-and-spend,running,providers-and-models}.md`

# Round 2

## Round 2: design

Written before the code. Sources are agentgateway v1.8.1.

**B1, a broken Claude stream reported where there is no tally.** Cause:
`messages.rs:1444` `passthrough_stream` (crates/llm/src/conversion) takes the
output count from `message_start`, and `AmendOnDrop` (`llm/mod.rs:3827`)
reports it when the stream is dropped. Only `message_delta` sets the final
count, and with it the finish reason (1535).

- Options: (a) refuse a small output count, a guess; (b) a descriptor entry
  that says the answer finished: impossible, since entries are evaluated once,
  at the request (`remoteratelimit.rs:216`); (c) a new measure, whose cost is
  evaluated when the usage is reported (`apply_token_amend`, 157).
- Choice: (c), `finished`: `size(default(llm.finishReasons, [])) > 0 ? 1 : 0`,
  which always has a value. All chat conversions set `llm.finishReasons`.
  A stream's report (no status) with `finished` 0 is incomplete: the replica
  with the tally decides at the stream's end, and another keeps the report. A
  config without the measure is read as before.

**B3, no request-side call at the replica with the tally.** Cause: only the
rate-limit call says whom to charge, and it may reach another replica.

- Options: (a) share the start through PostgreSQL: a write for each request;
  (b) the stream hook works out payer and client itself from the headers: a
  second reading of what `extAuthz` read already, from raw headers; (c)
  `extProc.requestAttributes` (`ext_proc.rs:306`, 1914), CEL evaluated with the
  request like the descriptors' entries.
- Choice: (c), with the descriptors' own entries, the charge secret included,
  so one function renders both and one reads both. The replica that opens the
  tally then always starts it, and records the request whatever reaches it.
  Attributes without the secret or a person are ignored, and the request-side
  call starts the tally as before. `responseAttributes` (1580) give the prompt
  count, and for a buffered answer every count, since its usage is in the
  response's context before its headers are (`llm/mod.rs:2728`). `count_tokens`
  is left out by its path.
- Cost: a complete report on another replica makes the tally's own attempt a
  repeat. One lookup by ID after the stream finds that out.

**B2, the kept report is charged before the replica with the tally is done.**
Cause: `FALLBACK_WAIT` is a guess at how long that takes, and a stop can't
wait at all.

- Options: (a) wait longer: a crash is then charged late, and a stop still
  guesses; (b) a marker for each running request: writes for each; (c) a marker
  for each replica, renewed every few seconds, with the replica named in the
  request's ID.
- Choice: (c), a table `replicas (id, seen_at)`. The first 8 digits of a
  request's ID are its replica's; 96 random bits remain. A kept report is
  dropped once the request is recorded, and charged only when that replica is
  gone: it took its row away, or hasn't renewed it for 60 s by the database's
  clock. A stop, or no room, asks at once instead of guessing. Nothing here is
  on the request path. A replica that lives but never records (a gateway still
  on an old config) is waited for a little over an hour.

**C, running usage.** Cause as the reviewer read it: `completions.rs:1468`
calls `report_usage()` at each chunk with usage, and the guard gives its
report away at the first (`self.pol.take()`). Reproduced below. With
`finished`, that first report is incomplete, so the answer's own last count
decides, on one replica or several. Once an incomplete report has come nothing
more will, so the 5 s grace after the stream is skipped.

**Estimates.** `estimated` means that Sekisho counted. Where the stream or the
buffered answer showed the provider's final counts, it is now false. A kept
report charged for a replica that is gone takes the report's own output count
as a floor.

## Round 2: state

| Case | State |
|---|---|
| B1, a broken Claude stream reported where there is no tally | Closed while the relaying replica runs |
| B2, a slow buffered answer, or its replica stopping | Closed for a slow answer and for a clean stop; a killed replica remains |
| B3, no request-side call where the tally is | Closed while the relaying replica runs |
| C, running usage | Real at v1.8.1, reproduced; closed, on one replica and on two |

## Round 2: as built

- `Measure::Finished` (`finished`), a twelfth descriptor.
- `extProc.requestAttributes` carry the descriptors' own entries but
  `request` and `measure`, the charge secret included; `responseAttributes`
  carry the prompt, cache and output counts, -1 for one that isn't there. One
  function renders the entries for both, one reads them for both.
- `Charger::begin` starts and watches the tally at the request headers;
  `count_tokens` is left out by its path. `Charger::answered` keeps the counts
  that came with the answer's headers.
- Table `replicas (id, seen_at)`, in this task's own migration 0027. `serve`
  renews its row every 10 s on a task of its own and takes it away after the
  drain (1 s at most).
- Kept reports: a look every 30 s; charged at the second look in a row that
  finds the replica gone (60 s without a renewal); at most 4,096; a stop, or no
  room, looks once.
- `SEKISHO_E2E_RATELIMIT_TARGET`: read only by a build with the `e2e` feature,
  refused by a release build. It sends the rate-limit calls to the second
  replica, so that every request in the test has its two hooks in two replicas.
- No new dependency; `Cargo.lock` is unchanged. Nothing is written or waited
  for on the request path.

## Round 2: RED

The tests against stubs of the new functions without behaviour:

    replicas.rs   2 passed; 6 failed
      a_broken_claude_stream_is_charged_what_was_relayed
        left:  [1000, 1, 3015, false, null]     right: [1000, 130, 4950, true, 200]
      a_slow_buffered_answer_is_charged_by_the_replica_that_relays_it
        left:  [0, 0, null, true, 200]          right: [1000, 0, 3000, true, 200]
      a_broken_stream_is_charged_by_the_replica_that_relayed_it      [], expected 1
      an_answer_whose_report_is_lost_is_charged_the_providers_counts [], expected 2
      a_kept_report_is_charged_once_its_replica_is_gone, one_replica_records_each_request_once
    ratelimit.rs  52 passed; 2 failed
      a_report_there_is_no_room_for_is_charged_at_once    18000 instead of 6000
      a_running_count_gives_way_to_the_streams_last       3015 instead of 0

C on the real stack (the pinned agentgateway, a mock host that sends its usage
so far in every chunk with `x-mock-usage: running`, one replica), before the
fix: charged from the first chunk, one output token (3,015) and not an
estimate, instead of 20 (3,300):

    a_host_that_sends_running_usage_is_charged_its_last panicked at spend.rs:290
      left: Number(1)   right: 20

## Round 2: GREEN

On the final code, each command after touching every source file:

    cargo fmt --all --check                                       clean
    clippy --workspace --all-targets --locked -- -D warnings      clean
    core, store, hooks, gateway, testkit, server, cli, e2e        1406 passed; 0 failed; 262 ignored
      (hooks: replicas 8/8, ratelimit 54/54, extproc 18/18; store model_calls 19/19)
    validate.sh on the golden config, v1.8.1                      VALID

The ignored tests are the e2e suites, run on their own, once each on one fresh
stack:

    spend   4 passed; 0 failed    128.01s
    e2e    28 passed; 0 failed    110.17s   (hooks_add_under_5ms_median: 1.17 ms bare, 3.55 ms with hooks)
    hosts  21 passed; 0 failed    108.50s
    mcp    32 passed; 1 failed    207.60s   (a race in the test, below)
    a2a    19 passed; 0 failed    158.36s

Rows of `two_replicas_charge_each_request_once`, with the stream hook in one
real `serve` and the rate-limit service in another (every ID starts with the
relaying replica's `f309e8c2`):

    case                           input  output  total  estimated  status
    Claude, the provider breaks off 1000    20    3300   true       200
    Claude, the client hangs up     1000    23    3345   true       200
    no usage, the client hangs up      8    15     249   true       200
    no usage, whole                    8    60     924   true       200
    buffered, with usage            1000    20    3300   false      200
    stream, with usage              1000    20    3300   false      null
    stream, running usage           1000    20    3300   false      200

The test then waits 70 s, two looks at the kept reports, and finds no more
rows. The null is a stream's complete report at a replica that didn't relay
it: agentgateway gives a stream's report no status, so it is left unknown.

**The `mcp` failure** was `a_server_cannot_get_round_the_ban_on_web_pages`:
"the gateway asks for an answer that isn't compressed" was checked on every
request the server got, and one was Sekisho's own tool probe (`user-agent:
sekisho`, `server/discover`), which the e2e stack sends every 5 s. Nothing in
this task touches the probe. With a 15 s pause before the check, to let a probe
in, it failed again (16.67s); leaving out Sekisho's own requests, and requiring
that some of the gateway's are left, it passed with the same pause (16.40s).
The pause is gone; the change is in `crates/sekisho-e2e/tests/mcp.rs` only.

After that fix, on another fresh stack:

    mcp    33 passed; 0 failed    212.67s

Its image was built with `--no-cache`, all 13 crates compiled again; the
`sekisho` binary (sha256 `28679810...9b85`) and the mock's are byte for byte
those the five suites above ran on. The formatter then wanted the new assertion
on four lines; `fmt --check` and clippy are clean after it, and only that
layout has changed since the run. The stack is down, volumes included.

## Round 2: what remains

All in the docs ("With several replicas"), and all when the replica that relays
an answer can't finish its work:

1. It is killed or crashes before the answer ends. Another replica that has the
   report charges what it says (about a minute and a half later); if the report
   came to the killed one too, or never came, nobody charges.
2. It can't reach the database for more than a minute while it runs: another
   may charge the smaller figure first.
3. The gateway still has an older Sekisho's config, so the hook isn't told whom
   to charge: a report kept by another replica is charged after a little over an
   hour.

Closing 1 takes tallies that outlive their replica: plan 8's shared ones, or
each running stream's state written away every few seconds. Neither is
half-built here. No change to the agentgateway fork would close it alone.

Smaller things:

- A request that fails between the stream hook and the rate-limit call now
  gets an unbilled row; before it got none.
- A finish reason that comes with smaller counts than a later usage chunk would
  be charged the smaller. No host is known to do this.
- With 4,096 reports kept, one more is left to the other replica if that is
  still there, and not looked at again.

## Round 2: decisions for the design (D364)

1. A report is complete when it has a status (a buffered answer) or says the
   answer finished (`finished`); any other never charges on its own.
2. The replica that relays an answer charges it unless a complete report comes
   first; the stream hook is told whom to charge by `requestAttributes`, which
   hold the charge secret like the descriptors.
3. A request's ID starts with its replica's 8 hex digits; `replicas` says which
   are running (10 s, 60 s, two looks 30 s apart).
4. `estimated` means Sekisho counted. It is false when the provider's final
   counts were seen, whoever recorded the row.
5. Of an answer that broke off, the largest output count anyone gave is
   charged.

## Round 2: fix round 1

Where this differs from "Round 2: what remains" above, this section holds.

1. **Zeros for no usage: fixed.** `ProviderUsage::count` in `tally.rs` takes
   every format's usage events. An output count of 0 is taken only where the
   prompt was counted, in that event or before it; `finished` is set as before.
   So agentgateway's all-zero `message_delta` leaves the output unknown and the
   relayed text is counted. This is a little narrower than "zero input, cache
   and output means no count": a native Claude `message_delta` that gives only
   `output_tokens: 0`, after a `message_start` with a real prompt, is a genuine
   count and stays exact. The other translations, read at v1.8.1: Responses to
   Messages writes the same zeros (covered by the same rule); Chat Completions
   to Responses sends a null usage, which was already right; nothing is
   translated to Gemini's format. The unit test covers all of them, the e2e
   test the Chat Completions to Messages one.
2. **Priced by agentgateway, not by us: fixed.** `Start.catalog` keeps the
   incomplete report's cost and parts. `record_estimate` uses them only where
   there is neither an admin price nor one in our copy, so a first-chunk cost
   never replaces a fuller figure. The row is `estimated` unless the final
   counts are the very ones the report was priced from. **Left:** an answer that
   went on after the report is charged only what the report came to. Scaling it
   up would need a rate worked out from a cost rounded to a micro-dollar, which
   for one token can be off by half or more. In the docs.
3. **`say_running`: fixed.** Each attempt has 5 s, so five fit in the 60 s.
4. **Last look: fixed.** It is tried again like a charge (after 100 and 400 ms),
   and still charges if the database keeps failing. **Killed under 60 s ago: in
   the docs, not closed.** A live replica renews every 10 s, and a stop has only
   about 7 s for charges, so it can't tell a live replica from one just killed.
   Charging anyway would put the smaller first count ahead of the live one's.
5. **Kept while its replica runs: fixed.** A report without the `finished`
   measure (only an older config leaves it out) is still charged after 65
   minutes; any other waits up to 24 hours. Memory stays bounded by the 4,096
   places. The 24 hours are for a replica that runs but failed to write.
6. **Wording: done.** Mixed versions can charge twice
   (`docs/budgets-and-spend.md`); `env` needs no default because `extAuthz`
   refuses a path without one (`render/mod.rs`); a stop takes about 9 s past the
   grace, 29 s by default (`docs/running.md`), which leaves 1 s of Kubernetes'
   default 30.

`test-util` is a new dev feature of tokio in `sekisho-hooks` and
`sekisho-server`; `Cargo.lock` didn't change.

### RED

The new tests on round 2's code (WSL2; for e2e, round 2's image). In the server
the renewal was first made a parameter, without the timeout.

```
tally::tests::zeros_all_through_are_no_counts
  left: ProviderUsage { prompt: None, output: Some(0), start_output: None, finished: true }
 right: ProviderUsage { prompt: None, output: None, start_output: None, finished: true }
a_failed_last_look_is_taken_again
  left: [MicroUsd(3000), MicroUsd(3000), MicroUsd(3000)]
 right: [MicroUsd(0), MicroUsd(0), MicroUsd(0)]
a_report_is_kept_as_long_as_its_replica_may_charge_it
  left: 2   right: 1        (rows after 70 minutes)
a_report_agentgateway_priced_is_never_free
  spent [MicroUsd(0), MicroUsd(0), MicroUsd(0)], expected MicroUsd(10050) each
tests::a_renewal_that_hangs_is_tried_again_in_time
  panicked at crates/sekisho-server/src/main.rs:1380:9: [0ns]   (renewed once, then never)
e2e hosts a_translated_stream_without_usage_is_charged_an_estimate
  left: 8   right: 128      (the prompt alone)
```

### GREEN

The final code, every `.rs` file touched before each command, the images built
with `--no-cache`, a fresh stack:

```
fmt exit 0
clippy exit 0        (--workspace --all-targets -D warnings)
test exit 0          (core, store, hooks, gateway, testkit, server, cli, e2e)
1411 passed, 0 failed, 263 ignored
spend: test result: ok. 4 passed; 0 failed; ... finished in 127.07s
hosts: test result: ok. 22 passed; 0 failed; ... finished in 50.55s
hooks_add_under_5ms_median ... median without hooks 1.115758ms, with hooks 3.44949ms
```

`down -v` left no container. The e2e suites `e2e` (but for the timing test),
`mcp` and `a2a` were not run again this round.

## Round 2: fix round 2

1. **Log: fixed.** `record_estimate` logs the row's own `estimated`, copied
   before `priced` moves. No test of its own.
2. **A count of 0: fixed**, in three places.
   - `ProviderUsage::count` never lets 0 replace a larger count. The larger one
     is then only the count so far: `finished` goes back to false, so the
     charge is the largest of it and the relayed text, marked `estimated`.
   - `record_estimate` takes a final 0 as exact only if no text was relayed.
   - `complete` no longer charges a streamed report of 0 output at once.
     agentgateway passes such a 0 on as a finished count, so without this the
     answer would still be free. The stream's end decides; a true 0 without
     text stays exact. A buffered answer (it has a status) is still taken whole.

   The old comment is gone with its case, now in
   `a_count_of_0_never_replaces_a_larger_one`.
3. **Docs: done**, in `docs/budgets-and-spend.md`: a kept report may be charged
   up to 24 hours later and counts in the budgets' window of that moment; a
   failed write may still be charged by a replica that keeps a report. "Budgets
   go by when it ends" now says when it is charged.

### RED

```
test tally::tests::a_count_of_0_never_replaces_a_larger_one ... FAILED
  left: (Some(0), true)
 right: (Some(4), false)
test a_final_count_of_0_is_exact_only_without_text ... FAILED
spent [MicroUsd(3000), MicroUsd(3000), MicroUsd(3000)], expected MicroUsd(3600) each
```

### On the way

The first full run of sekisho-hooks failed one older test,
`a_call_belongs_to_the_month_it_started_in`: it reported 0 output tokens on a
stream it never ended, which now waits for the end. The 0 had nothing to do with
what it tests; it reports 20 now (3,300 instead of 3,000).

### GREEN

The final code, every `.rs` file touched before each command, images built with
`--no-cache`, one fresh stack. One sentence of the docs changed while it ran.

```
fmt exit 0
clippy exit 0        (--workspace --all-targets -D warnings)
test exit 0          (sekisho-hooks) 386 passed, 0 failed, 0 ignored
spend: ok. 4 passed; 0 failed; finished in 126.56s
hosts: ok. 22 passed; 0 failed; finished in 50.31s
mcp:   ok. 33 passed; 0 failed; finished in 204.58s
a2a:   ok. 19 passed; 0 failed; finished in 155.36s
e2e:   ok. 28 passed; 0 failed; finished in 191.98s
hooks_add_under_5ms_median ... median without hooks 1.197355ms, with hooks 3.780688ms
```

`down -v` left no container.
