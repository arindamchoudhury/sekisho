# Plan 6, task 2 review (spike), BASE ab82b5b, uncommitted tree

**Verdict:** the answers hold up. No Critical findings and one Important.

## Checked, with evidence

- **Compile (WSL2, after rsync and touch):** `cargo fmt --check` is clean, and so is `cargo clippy -p sekisho-testkit -p sekisho-e2e --all-targets --locked -D warnings`. `spike_plan6` builds, and testkit `stand_in_hooks` passes 4/4. The IDE diagnostics (stand_in_hooks.rs:451, spike_plan6.rs:936, unused `attr`/imports) are stale: none of them is real.
- **validate.sh:** re-run on the kept `/tmp/spike-plan6-{ids,headers,grpc,http}.json`, all four are VALID, and `broken` fails at `frontendPolicies/tracing`. `pin-versions.sh --lock --since HEAD` reports 0 new packages.
- **Honesty:** the key claims are asserted against observed behaviour, not only against what the config sets:
  - the forged peer is a parseable IP for the hook (:1042-1045) and `forged` at the provider, MCP server and agent (:1065) and in descriptors (:1104);
  - an absent header drops its descriptor while the default forms still give a value (:1107-1112);
  - `Bearer <key>` arrives on every export over both protocols (:1197-1203);
  - the `-00` request still gets a span parented to the client (:1229-1232), and the hooks see `-01` (:1244);
  - the public hop's guard sees the 401 (:921-925).

  The inner hop's missing ID follows from the config, but that config mirrors production (`render/mcp.rs:307-338` has no `extProc`), so it is fair.
- **Scope:** no production crate is touched.
  - The compose services sit under profile `spike`, reuse the digest-pinned `*agentgateway` anchor, and add no new secrets. Ports 3002, 18100 and 18101 are used nowhere else.
  - The stand-in hooks are used only by the spike and testkit's own test. `metadata()` returns the same result as before when the map is empty.
  - `preserve_order` was already on in workspace builds through sekisho-gateway. serde_json `Map` equality ignores key order, and no e2e test compares serialised key order.
- **Plan corrections** (Tasks 4, 6, 7 and 16, now in the plan file): they agree with the note and with production render shapes.

## Important

1. **The spike tests now run in every `make e2e` / `make check`, and the report doesn't say so.** `Makefile:156` runs every `--ignored` test in `sekisho-e2e`. That means two extra containers beside the full stack (Docker Desktop memory is limited), about 50 s more, and two timing assumptions that will flake in a loaded run:
   - `spike_plan6.rs:822-862`: `seen("rls")` is read right after `model_call`, which reads only the status and never the body, yet it asserts both RLS calls arrived. The note itself says the end-of-request call finishes after the request span. Poll until 2 calls arrive or a timeout passes.
   - `spike_plan6.rs:1241, 1247-1253`: hook records are `zip`ped with sink spans by position, which assumes export order is request order. Match by trace ID instead.

   The owner should decide whether to keep the spike in the suite (fix the two above) or skip `spike_` in the Makefile.

## Minor

1. Some claims in the note, the plan and the skill are not asserted by any test:
   - that the forged `x-sekisho-peer` reaches ext_proc (note:88-89, plan Task 4);
   - that the reversed `set` order gives 404;
   - that the exporter sends no `content-encoding`.

   "Every descriptor of both RLS calls" is tested only as "at least one per call" (:873). The "5 distinct IDs" check (:878-884) proves one guard stream per request: distinctness comes from the stand-in's `{n}` counter. Either assert these or soften the wording.
2. The SKILL.md row says "HTTP needs `path: /v1/traces`", but the test sets `path` for both protocols, so that is untested.
3. Bookkeeping: `progress.md` has no Task 2 entry recording the plan corrections (brief step 2: "say so in the ledger"). The report calls them "proposed", but the plan file is already edited (uncommitted, and not in the report's file list).
