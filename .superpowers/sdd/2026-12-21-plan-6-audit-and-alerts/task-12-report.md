# Task 12 report: the log level as a setting, retention by class, a legal hold

Status: DONE. Nothing is committed. e2e was not run (the controller's).

## What was built

- **Log level (D354).** `sekisho_server::log` (`init`, `subscriber`,
  `LogHandle`) replaces `init_logs`. `SEKISHO_LOG` is checked by all four
  service commands; a bad one prints the error to standard error and exits 1.
  `serve` reads the stored level at once and then every 10 s
  (`app::start_log_level`). Libraries never log below `info`; the `e2e`
  feature always keeps the hook's `debug` line.
- **Settings (D351, D354).** `Store::{log_level, audit_retention, legal_hold}`
  and their setters in `install.rs`: `lock_settings`, compare, write and
  record in one transaction; the same value again writes and records nothing.
- **Retention (D351, D360).** `Store::apply_retention` and `database_time`
  (`audit/retention.rs`), `partition_month` in `audit/partitions.rs`, and
  `app::start_retention`, hourly, first an hour after the start.
- **API.** `GET` and `PUT` on `/api/v1/log-level`, `/api/v1/audit-retention`
  and `/api/v1/legal-hold`, for admins, with their audit events.
- **Docs.** `audit.md`, `running.md`, `budgets-and-spend.md`,
  `people-and-sign-in.md`, `api.md` and `README.md` in `docs/`.

## RED

Store, on Windows, with `apply_retention` returning an empty report:

```
cargo test --offline -p sekisho-store --test retention --test offboarding --test admin_changes --no-fail-fast
```

All 9 tests of `retention.rs` written by then failed, each on its own
assertion, for example `each_class_keeps_its_own_days_to_the_second` with
`left: RetentionReport { held: false, dropped: [], ... }`.
`offboarding_keeps_the_persons_records` passed, as the brief expects.
`the_log_level_retention_and_hold_are_recorded` failed too, but because of a
mistake in the test, not for missing code: the settings in `install.rs` were
already written. Its last change was stamped earlier than the ones before it,
so it wasn't the newest row. **So there is no real RED for that test.**

Server: the tests were written before the code, but first run after it. RED was
taken by disabling the new code for one run (routes renamed, `apply` and
`apply_retention` doing nothing, a bad level taken as `info`):

```
cargo test --offline -p sekisho-server --test log --test api --no-fail-fast -- level admins_read old_records
admins_read_and_replace_the_audit_retention ... FAILED   (404)
admins_read_and_replace_the_log_level ... FAILED         (404)
admins_read_and_replace_the_legal_hold ... FAILED        (404)
old_records_go_by_themselves ... FAILED                  (still there)
a_bad_log_level_stops_the_start ... FAILED
the_level_follows_the_variable_then_the_setting ... FAILED
```

## GREEN: final code, WSL2 (Ubuntu)

```
cargo fmt --check                                                         exit 0
cargo clippy --workspace --all-targets -- -D warnings                     exit 0
cargo clippy -p sekisho-server --all-targets --features e2e -- -D warnings  exit 0
cargo test -p sekisho-store -p sekisho-server --no-fail-fast              exit 0
648 passed, 0 failed, 0 ignored
```

Of these: `retention` 10, `admin_changes` 75, `offboarding` 5, `api` 36, `log`
3, `audit_coverage` 6. This was the second WSL2 run. In the first, clippy
refused the type of `MONTHLY` (`type_complexity`), while the tests passed. The
fix is a type alias, `DaysOf`, and everything ran again after it.

## Rules broken on purpose

Each was broken alone, `--test retention` run on Windows, and the file
restored. This was before the alias above, which changes no behaviour.

| Broken | Tests that failed |
|---|---|
| Month's boundary `<=` made `<` | 5, `each_class_keeps_its_own_days_to_the_second` among them |
| Month due by its first day, not the next month's | `each_class_...` |
| Hold not read in the deleting transaction | `a_hold_turned_on_during_a_run_stops_the_rest` |
| Settings lock not taken there | the same, and `two_runs_at_once_...` |
| IDs deleted up to the end of the oldest month | `an_id_goes_only_after_its_call` |
| Unreadable days taken as the defaults | `an_unreadable_setting_deletes_nothing` |
| Unreadable hold taken as off | the same |
| Not checked that the partition is still attached | `two_runs_at_once_...` |
| `spend_daily`: `<` made `<=` | `daily_totals_go_by_their_day` |
| ID deletion ignoring the hold | **none at first** |

The last one was a gap. `a_hold_turned_on_before_the_ids_go_keeps_them` was
added; with the rule broken it fails (`left: (1, 1)`, `right: (1, 0)`).

## Files changed

- New: `crates/sekisho-store/src/audit/retention.rs`,
  `crates/sekisho-store/tests/retention.rs`,
  `crates/sekisho-server/src/log.rs`,
  `crates/sekisho-server/src/api/audit_settings.rs`,
  `crates/sekisho-server/tests/log.rs`
- `crates/sekisho-store/src/`: `install.rs`, `lib.rs`, `audit/change.rs`,
  `audit/mod.rs`, `audit/partitions.rs`
- `crates/sekisho-store/tests/`: `admin_changes.rs`, `offboarding.rs`
- `crates/sekisho-server/src/`: `main.rs`, `app.rs`, `lib.rs`, `api/mod.rs`,
  `api/audited.rs`
- `crates/sekisho-server/tests/`: `api.rs`, `audit_coverage.rs`
- `docs/`: the six pages above

`Cargo.toml`, `Cargo.lock`, the migrations, `ChangeKind`, `AppState::new` and
`docs/cli.md` are unchanged.

## Choices the brief didn't settle

- `"reason": null` with `on: false` counts as no reason, not as one present.
- A `SEKISHO_LOG` that isn't UTF-8 is refused, not taken as unset. A level with
  spaces around it is refused too.
- A partition whose name gives no month ends the run before any month of that
  table goes; tables done before it stay done.
- `apply_retention` answers only the error when it fails partway. What had
  gone by then is in the audit, not in the log line.
- `since` is stored as RFC 3339 text inside the hold's JSON.
- The reason for a hold isn't logged.
- The docs say that calls and daily totals go after 90 and 400 days "unless an
  admin sets another time" in substance: the brief's "90 days or more" alone is
  wrong when `usage_days` is 30.
- Extra tests: a partition with another name, no partition attached, the four
  words of a level, a bad level with all four commands, the hold and the IDs.

## Self-review

The diff was read against the brief. Docs, README and `--help` texts were
searched for sentences that became wrong; those found are changed. All links
to headings within `docs/` resolve. No CR characters, no new dependency.

## Concerns

- A stored setting that can't be read also can't be replaced through the API
  (the `PUT` fails, as for the session lifetime). It takes a change in the
  database. Until then nothing is deleted.
- `a_hold_turned_on_during_a_run_stops_the_rest` needs its steps to happen
  within the deletion's one-second lock limit. It never failed here, but a very
  loaded machine could make it.
- While a deletion waits for its table, inserts into that table wait too, for
  at most a second, as designed. So do other changes to install-wide settings.

## Fix round 1

J1 to J10 of `task-12-review-judge.md` are applied; C1 and T5 are not, as
rejected. J5's part in the design is the controller's. Nothing is committed and
e2e was not run.

**Files:** `crates/sekisho-store/src/audit/retention.rs` (J4),
`crates/sekisho-store/tests/retention.rs` (J1 to J3),
`crates/sekisho-server/src/app.rs` (J4), `crates/sekisho-server/src/log.rs` and
`crates/sekisho-server/tests/log.rs` (J7), `docs/audit.md` (J5, J6, J8, J9),
`docs/running.md` (J10).

**Where the code differs from the judge's text** (same meaning):

- J3: `set_legal_hold(..., &system())` is awaited in the `let`, not in the
  `assert!`. As written it didn't compile: `E0716`, the temporary `&system()`
  was dropped while borrowed.
- J7: with the `match` in `level_of`, its arms return the `Result`: no `?`, and
  `_ => Ok(LogLevel::Info)`. Break (c) was made on that line.
- `cargo fmt` laid some lines out anew.

**Deliberate breaks,** each alone, on Windows, then restored (`cmp` with the
copies made before). Clean first: `retention` 11 passed, server's unit tests 28,
`log` 3.

| Break | Failed | What it said |
|---|---|---|
| J1 (a) `drop_month` with the days of the start | `days_raised_during_a_run_count_at_once` | `left: ["audit_events_y2024m02", "tool_calls_y2024m02", "model_calls_y2024m02"]` |
| J1 (b) `delete_totals` with them | the same | `left: []`, `right: ["2024-02-25"]` |
| J2 `LOCK_WAIT` removed | `a_table_in_use_is_left_for_the_next_run` | `waited 29.9865619s` |
| J3 (a) hold not read in `deleting` | `a_hold_turned_on_during_a_run_stops_the_rest` | `held: false, dropped: [three months], spend_rows: 1` |
| J3 (b) `lock_settings` removed | the same, and `days_raised_...` | `no lock: granted and locktype = 'advisory'` |
| J7 (a) `Error` as `OFF` | `the_level_follows_the_variable_then_the_setting` | not the lines expected |
| J7 (b) target `sekisho_server` | the same | not the lines expected |
| J7 (c) unset as `Warn` | `the_variable_names_the_level` | `left: Warn`, `right: Info` |

**Final code, WSL2 (Ubuntu), once:**

```
### exit 0: cargo fmt --check
### exit 0: cargo clippy --workspace --all-targets -- -D warnings
### exit 0: cargo clippy -p sekisho-server --all-targets --features e2e -- -D warnings
### exit 0: cargo test -p sekisho-store -p sekisho-server --no-fail-fast
650 passed 0 failed 0 ignored
```

`retention` has 11 tests now. The two new ones are
`days_raised_during_a_run_count_at_once` and `the_variable_names_the_level`.

**No longer true above:** the concern that
`a_hold_turned_on_during_a_run_stops_the_rest` depends on one second (J3), and
that what went before an error isn't in the log (J4: each deletion is logged
as it commits).
