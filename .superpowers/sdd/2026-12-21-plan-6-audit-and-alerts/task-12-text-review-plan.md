# Task 12, text review: plan and decisions

Reviewer 1 of 3, 2026-12-26, against `1511b30`. Text only; nothing is built.
Read: Task 12 and the plan parts it touches (Tasks 3, 6, 7, 9-11, 13-17), the
design (9.11, 9.12, section 14), the plan-6 research notes, the code, ACH
`16928ae` and Obot `145ca3fe1` (read, not run), PostgreSQL 18's `ALTER TABLE`
page and the source of `tracing-subscriber` 0.3.23.

**Counts: 0 Critical, 8 Important, 8 Minor.** The owner is needed for I3 and
I4; the rest are our calls.

Short names: *plan* is `2026-12-21-plan-6-audit-and-alerts.md`, *design* is
`2026-11-08-sekisho-release-1-design.md`.

## Important

### I1. One `PUT` for the log level, retention and the hold lets a log-level change lift a legal hold

- **Text:** "`GET /api/v1/audit-settings` and `PUT` (admin only): `{ log_level,
  retention: {…}, legal_hold: { on, reason, since } }`."
- **Wrong or missing:** it doesn't say whether `PUT` replaces the whole body
  or part of it. The three settings routes there are now (`mcp-settings`,
  package registries, `sign-in-settings`) all replace the whole
  (`api/mcp_settings.rs`, "Replaces all three"; plan, Task 11: "`PUT` takes and
  answers the same body"), so the builder would copy that.
- **What would go wrong:** admin A reads the settings to set `debug`. Admin B
  turns the hold on. A sends the body read earlier, with `on: false`. The hold
  is gone, answered 200, and the next run drops the months it protected. The
  advisory lock doesn't help: the stale body is valid.
- Also open: whether `since` may be sent (it is the server's to set), what
  `reason` does with `on: false`, whether a new reason while the hold is on
  keeps `since`, and the statuses.
- **Change:** three resources, each a whole `PUT` of its own thing:
  `/api/v1/log-level`, `/api/v1/audit-retention`, `/api/v1/legal-hold`. For the
  hold: `PUT {"on": true, "reason": "…"}`; `since` only in answers; `reason`
  required with `on: true` and refused with `on: false`; a new reason while it
  is on is a recorded change and keeps `since`. As Task 11: 422 naming the field
  out of bounds, 400 for a missing or unknown field, 403/401 on `GET` and `PUT`.
  If one route is preferred, make it a `PATCH` whose absent parts don't change.

### I2. What the hold stops isn't settled, and a run in progress can drop a month after the hold was accepted

- **Text:** "never while the legal hold is on; `spend_daily` rows by `day`; …
  Sessions' and sign-in records' purge (`purge_sign_in_records`) is unchanged."
- **Decision:** D351, design 9.11: "plus a legal hold that **stops every
  deletion**".
- **Scope:** the sentence ties the hold to partitions. Whether it covers
  `spend_daily` and `model_call_ids` can be read either way. The purges that
  go on under a hold (ended sessions after a week, `sessions.rs:291-316`; used
  setup links; A2A IDs, `mcp/agents.rs:483`) contradict "every deletion" unless
  the text says why that is right.
- **Timing:** a run handles several tables and months, and `DETACH …
  CONCURRENTLY` "waits for all other transactions using the partitioned table"
  (PostgreSQL 18). If the hold is read once at the start, an admin gets 200 and
  a partition is dropped minutes later. That can't be undone, and it is the one
  thing a hold is for. `legal_hold_stops_every_drop` passes anyway.
- **Change:** say: "The hold stops every deletion of the three classes and of
  traces: partitions, `spend_daily`, `model_call_ids`, and `drop_chunks` from
  Task 16. It doesn't stop the purge of sign-in state or A2A IDs, whose events
  are in the audit already, nor what an admin deletes; `docs/audit.md` says so.
  The hold is read again before each deletion under a lock that turning it on
  also takes, so once the `PUT` has answered nothing more goes." Add a test
  that turns the hold on between two drops of one run.

### I3. "Plus one month of margin" has no reason, keeps records far past the owner's figures, and doesn't do what its test's name says

- **Text:** "each monthly partition whose **whole range** ends before `now`
  minus its class's days, plus one month of margin"; test
  `shortening_retention_waits_for_the_margin`.
- **Evidence:** no decision has a margin. D351 says 365, 90 and 400 days. The
  research it comes from has none either: "a 90-day setting keeps 90-120 days;
  document 'at least N days'" (`plan-6-audit-ach-obot.md`, section 7).
- **Effect:** a usage record of 1 January is in a partition that ends on 1
  February. 90 days later is 2 May; with the margin it goes in early June, after
  about 151 days. At the minimum of 30 days it is kept about 90. A security
  record is kept up to about 14 months.
- **The test's name** suggests the margin protects against an admin who
  shortens retention to destroy evidence. It doesn't: it is a constant, so going
  from 730 usage days to 30 drops some 23 months at the next daily run. What
  the research asked for was a delay: "Shortening retention takes effect after 7
  days, sends an `audit.retention_reduced` alert, and is recorded"
  (`plan-6-standards.md:277`, a "should"). The text drops that without saying so.
- Also open: a month of 30 days or a calendar month, and whether the margin
  applies to `spend_daily`, which is deleted by day.
- **Change:** drop the margin: a partition goes when its whole range is older
  than the class's days, so records are kept "at least N days, and up to a month
  more"; `spend_daily` where `day` is more than N days before today (UTC). If
  shortening should be delayed, say so as a rule: a shorter setting is used from
  7 days after it was set, and the hold can be turned on meanwhile. Rename the
  test to what is chosen.
- **Owner:** yes, for whether shortening waits. Keeping a margin would also need
  the owner's word, since it changes what "90 days" means.

### I4. The bounds are in no decision, and 365 and 400 as minimums mean two classes can't be shortened at all

- **Text:** "Bounds: security 365–3,650 days (default 365), usage 30–730 (90),
  spend 400–3,650 (400)".
- **Evidence:** D351 (decided): three classes, "**each settable**". The design
  gives bounds for traces only (D356). The research proposed security 90 days to
  3 years, usage 30 days to 3 years, spend 90 days to 7 years
  (`plan-6-standards.md`, sections 6 and 9, item 16). The plan's figures differ
  from all three without a reason.
- **What would go wrong:** security records hold names, addresses and
  User-Agents. The project's own notes give the CNIL's figure as "kept 6-12
  months; longer only if justified" (`plan-6-standards.md:274`; a search today
  gave the same range for délibération 2021-122). With a floor of 365 days,
  month-wide partitions and I3's margin, such an install can't get below 13 to
  14 months. Obot lets an operator set any number of days (`config.go:151-158`).
- There is a case for a floor: an admin can't then shorten the evidence of what
  they did (AU-9, ISO 27002 8.15). But it is a choice, and it narrows what the
  owner decided.
- **Change:** ask the owner. Suggested: security 90–3,650, usage 30–1,095,
  spend 90–3,650, defaults as decided, with I3's delay as the protection. Record
  the bounds in design 9.11, section 14 and `decisions.tsv`, as was done for
  traces. The same record should hold the other choices made here (I1, I2, I5,
  I6, I7).
- **Owner:** yes.

### I5. Cleaning `model_call_ids` is asked for in a note and built by nothing

- **Text:** "**Left by Task 6:** `model_call_ids` … must be cleaned too. Remove
  an ID only once its `model_calls` row is gone and no late or repeated report
  can still come, or a repeat would be charged again."
- **Missing:** `apply_retention`'s description doesn't mention the table, no
  test does, and "no late report can still come" isn't turned into a time. The
  note says `occurred_at` has no index, but **Files** has no migration, and the
  Global Constraints give 0030 to Task 13, 0031 to Task 14 and 0032 to Task 16.
- **What would go wrong:** either the table, one row per model call ever made,
  grows for good, or the builder invents a rule for the one table that stops a
  double charge.
- **Change:** state the rule, which the code already supports: a report waits
  at most 24 hours (D371; `FALLBACK_MAX`, `ratelimit.rs:121`) and usage is kept
  at least 30 days, so an ID may go once it is older than the start of the
  oldest `model_calls` partition still attached. That depends on what is there
  and not on "what this run dropped", so a run that broke off is made good by
  the next. Delete in batches; the hold stops it. Add a migration for the index
  (0030, moving Tasks 13, 14 and 16 up by one, in the Global Constraints, the
  file table and those tasks), or say the scan is accepted. Tests: an ID whose
  row is still there stays; one whose month was dropped goes; a repeat of a kept
  ID isn't charged.

### I6. Which wins, `SEKISHO_LOG` or the stored level, isn't said

- **Text:** "an `EnvFilter` from `SEKISHO_LOG` (default `info`), behind
  `reload`"; "`ChangeKind::AuditSettings`, so every replica applies a new
  level". Design (D354): "`SEKISHO_LOG`, and an admin setting at run time".
- **Open:** whether a restarted replica starts from the variable or the stored
  level; what `GET` shows when no admin set one; how an admin goes back to the
  variable; what an operator's `SEKISHO_LOG=debug` on one replica does once a
  level is stored.
- **What would go wrong:** if stored levels aren't read at start, a restarted
  or added replica logs at another level than the rest, and `GET` is wrong for
  it. If they are read and always win, then with a whole `PUT` the first change
  of any other setting stores `info`, and `SEKISHO_LOG` is ignored from then on
  with no way back.
- **Change:** "`log_level` is null until an admin sets it, and null again to
  clear it. A stored level wins on every replica, from the moment `serve` has
  read it at start; `SEKISHO_LOG` is what each uses before that, and while it is
  null. `GET` answers the stored level, null included. `serve` logs which one it
  uses. If the stored value can't be read, the variable's stays and an error is
  logged." Tests: a restart keeps the stored level; clearing it brings back the
  variable's.

### I7. A free `EnvFilter` string accepts typing mistakes, and "an invalid filter is refused" isn't true of it

- **Text:** "`LogHandle::set(&self, filter: &str) -> Result<(), LogError>` (an
  invalid filter is refused, the old one kept)".
- **Evidence:** `tracing-subscriber` 0.3.23 takes a word that isn't a level as
  the name of a target, at `TRACE` (`src/filter/env/directive.rs:160-163` and
  `:216-220`). `PUT {"log_level": "inof"}` is therefore valid. It turns on
  `TRACE` for a target nobody has and turns everything else off, on every
  replica: errors, too. It would be recorded as a success.
- The string also reaches every crate: `h2=trace,hyper=trace,sqlx=debug`. The
  docs line the task asks for, "no level logs a token or body", would then be a
  promise about all of them. The tests at `TRACE` cover a few flows
  (`sekisho-auth/tests/local.rs:31`, `sekisho-mcp/tests/exchange.rs:402`,
  `catalog_sync.rs:739`), not a running server's. I found no crate that leaks a
  token; the point is that nothing proves it. The Global Constraints say no
  token may be "written to … a log line".
- **More than is needed:** the server uses `tracing_subscriber::filter::Targets`
  already (`main.rs:39, 857`), which needs no new feature and no lockfile change.
- **Change:** the setting is one word: `error`, `warn`, `info`, `debug` or
  `trace`, else 422. It applies to Sekisho's own targets (`sekisho*`, `audit`);
  other crates stay at `info`, or at the level if that is quieter. `SEKISHO_LOG`
  takes the same words, and any other stops the start, as other bad `SEKISHO_*`
  values do. Build it with `Targets` and drop the `env-filter` feature, the
  `Cargo.toml` edits and the `pin-versions.sh` step. If an operator should be
  able to name targets, allow that in the variable only, and refuse a bare word
  that isn't a level.
- Say which commands read it, too: `init_logs` (`main.rs:855`) also serves
  `migrate`, `admin-link` and `gateway-agent`. The gateway agent has no
  database, so the admin's setting never reaches it. `docs/running.md` must say
  so.

### I8. The drop and its record can't be one transaction, and a run that breaks off leaves records nobody deletes

- **Text:** "`DETACH PARTITION … CONCURRENTLY` then `DROP` each monthly
  partition …; records `audit.retention_applied` with the partitions dropped".
- **Evidence:** PostgreSQL 18: "`CONCURRENTLY` cannot be run in a transaction
  block"; an interrupted one needs `FINALIZE`, and "at most one partition in a
  partitioned table can be pending detach at a time". The project's pattern for
  a lock, `pg_advisory_xact_lock` (`partitions.rs:90`, `install.rs:29`), can't
  span it either.
- **What would go wrong:**
  - a stop between `DETACH` and `DROP` leaves a plain table. A run that looks
    for partitions never sees it again: personal data is kept for good, out of
    reach of every query and with no record of it;
  - a stop between `DROP` and the record deletes a month of evidence without
    a trace, against D360;
  - a detach left pending makes every later one on that table fail.
- **Change:** settle the order: under a session lock on one connection, for each
  partition: finish a pending detach; `DETACH … CONCURRENTLY`; then one
  transaction that does `DROP TABLE` and writes `audit.retention_applied` for it.
  Each run first looks for detached tables by name (`<table>_y<year>m<month>`)
  that are past retention, and finishes them the same way. Test: a run stopped
  after the detach is completed, and recorded once, by the next. (Plain `DETACH`
  in the record's transaction with a short `lock_timeout` is simpler, but it
  blocks inserts while it waits: the correctness reviewer can judge.)

## Minor

### M1. What the records hold isn't settled

- **Text:** "Each change is recorded as `audit.log_level_changed`,
  `audit.retention_changed` (old and new) or `audit.legal_hold_changed`".
- Unsaid: the target, `before` when nothing was set (Task 11 settled 168), that
  the same value again records nothing (D378), where the hold's reason goes and
  how long it may be. It is free text in an append-only table, so it can't be
  taken out later.
- For `audit.retention_applied`: whether a run that dropped nothing writes a
  row (365 empty rows a year from each replica, if so), and whether the
  `spend_daily` rows and IDs removed are counted. `RetentionReport` has no fields.
- **Change:** `record_change` with target `setting` and the setting's name,
  `before` holding the defaults when never set; nothing for the same value;
  reason 1–500 characters, control characters as spaces, and the docs say not to
  put personal data in it. `retention_applied`: actor `system`, only when
  something was removed, with table, month and the class's days, and the counts
  for the two other tables.

### M2. The file list misses files that must change

- `api/mod.rs` (the routes). `api/audited.rs`: the new `PUT`s in `AUDITED`,
  three `Writer::Pending(12)` out of `ELSEWHERE` and `audit.retention_applied`
  to `Writer::By` (lines 413-416). `tests/audit_coverage.rs`: `12..=17` becomes
  `13..=17`. `audit/mod.rs` (the module) and `audit/change.rs` (record structs).
  `sekisho-testkit/src/audit.rs`, whose `CHANGES` has no `audit.` prefixes.
  `sekisho-server/tests/api.rs` for the routes.
- `changes_config` (`app.rs:498`) must not list the new kind, or each change
  republishes the gateway's config.
- Task 11's list named all of these, and its text review is why.

### M3. The docs list misses pages this makes wrong, and asks for a feature that doesn't exist yet

- `docs/budgets-and-spend.md:205-206` ("Sekisho doesn't delete them") isn't
  listed and becomes false. So does `docs/audit.md:12`; that page is listed, but
  only for additions.
- "how to keep records longer by exporting them": there is no export before
  Task 13, and `docs/` describes what works today. Move that to Task 13; here,
  say to raise the days or turn on the hold.
- `docs/README.md` needs its row for audit extended, and its "not proven end to
  end" list if no e2e test covers this (none is asked for).
- Say there is no `sekisho` command for these settings, as in Task 11, so
  `docs/cli.md` doesn't change.

### M4. When the first run happens, and what the upgrade deletes, isn't said

- **Text:** "the retention loop, daily".
- The loop beside it, `start_partition_upkeep`, skips its first tick
  (`app.rs:379-380`). Copied, an install that restarts every day never deletes
  anything. If the first tick is at once, the upgrade deletes before an admin
  can reach the API to set a longer time or a hold.
- What goes at once is mostly backfilled quarantines: Task 10 copies them at
  their original times and makes partitions for those months in all three tables;
  those older than 365 days then go (plan, Task 10, says so).
- **Change:** "The first run is an hour after `serve` starts, then daily."
  `docs/running.md`, upgrading: from this version records are deleted, with the
  defaults; to keep more, set it or turn on the hold within the hour; old
  quarantines stay in each entry's `quarantine_history`.

### M5. `traces_days` is a setting without an effect until Task 16

- Task 16 makes the table and adds `drop_chunks` to "Task 12's loop". Until then
  the setting would be shown and recorded and do nothing.
- "at most usage" is a rule across two fields: lowering usage below a raised
  traces value needs an answer. Say 422 on `traces_days`.
- **Change:** leave the field to Task 16 (with I1's split, adding one is easy),
  or keep it and have the docs say nothing uses it yet. Name what Task 16 takes
  from here: the function that reads retention and the hold.

### M6. An agent call's end is a usage record kept as a security one

- D351: "usage records (model, MCP and **agent calls**) 90 days". The end of an
  agent call is `agent.call_ended`, a row of `audit_events` (D372;
  `docs/audit.md:486`), so it is kept 365 days, while the call it belongs to goes
  after 90. For nine months the ends point at a request ID that isn't there.
- **Change:** accept it and say so in the task and in `docs/audit.md`'s
  retention table. Moving the rows isn't worth it.

### M7. What an unreadable retention or hold setting does isn't said

- "Fail closed" (Global Constraints) can be read both ways for a deletion. Obot
  settled it: "If the entitlements can't be read, every audit log is kept"
  (`pkg/gateway/client/retention.go:48-60`).
- **Change:** "If the retention or the hold can't be read or is out of bounds,
  the run deletes nothing and logs an error." One test.

### M8. The description of today's logging is stale, and quieter levels hide the `audit` lines

- "`main.rs:850-852` fixes the log level with `with_max_level(Level::INFO)`": it
  is now `init_logs`, `main.rs:853-866`, with `Targets`. Under the `e2e` feature
  it also keeps `sekisho_hooks::context` at `debug`, which e2e tests read, and
  its comment warns that a per-layer filter lost lines. The task must keep both,
  also after a stored level is applied.
- `docs/audit.md:332` says each refusal is also a line at `info`, target
  `audit`. At `warn` or `error` those lines stop, and someone who ships them to a
  SIEM loses them because an admin changed a level. Say in both pages that the
  records go on and the lines don't, or keep `audit` at `info` always.

## Checked, no finding

- Offboarding: no audit table has a foreign key (0026, 0027), as D351 needs.
- The classes match the tables: `audit_events` security, `tool_calls` and
  `model_calls` usage, `spend_daily` spend (but see M6).
- Traces' bounds are D356's. Deleting `spend_daily` rows doesn't break D358: it
  isn't an append-only table.
- ACH leaves retention to Loki, with a fixed log level, and has no legal hold.
  Obot deletes in batches, has no legal hold, and sets the level by flag. Neither
  is a reason to change the design.

Sources outside the repository:
[PostgreSQL 18, ALTER TABLE](https://www.postgresql.org/docs/18/sql-altertable.html);
[CNIL on logging](https://www.cnil.fr/fr/la-cnil-publie-une-recommandation-relative-aux-mesures-de-journalisation)
(seen as search extracts, not read in full).
