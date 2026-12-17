# Task 8 review: Agents start read-only (D339, D340, D346)

Reviewer: Opus, read-only, from the review package diff plus focused checks
of code outside it, each named below. I ran no cargo, docker or git
commands that change anything.

### Spec Compliance

- ✅ Migration 0025 only (`0025_tool_probes_and_grants.sql`). Two
  deviations, both stronger than asked: `agent_tool_grants.agent_id`
  references `agents(id)` ON DELETE CASCADE (the brief said `users`), and
  there is an extra `mcp_tool_probes` table for the claim and the probed URL.
  The state CHECK and the two approved⇔digest/approver CHECKs are in place.
  `Cargo.lock` is unchanged.
- ✅ `list_tools` (probe.rs diff 529-603) follows `nextCursor` and stops at
  20 pages or 2,000 tools. The 1 MiB per page is the existing outbound
  `LIMIT = 1 << 20` (`discovery.rs:14`, used at `probe.rs:213`). Duplicate
  names, unreadable pages and non-string cursors are errors, never partial
  results.
- ✅ The digest is SHA-256 of sorted-key canonical JSON of name,
  description, inputSchema and annotations (`tool_defs.rs`). The unit and
  mcp tests show field order does not matter and a description change
  does.
- ✅ Read-only means `readOnlyHint == true` and `destructiveHint` is absent
  or `false`. No annotations, or a non-boolean hint, is not read-only. This
  is stricter than the brief, which is fine.
- ✅ `record_probe` holds the ratchet (`ever_not_read_only = m.ever OR
  excluded.ever`), handles vanished tools with `present`, emits first-seen
  once, and is all-or-nothing in one transaction.
- ✅ request, approve, refuse, revoke, grants and pending all have the
  authorization the brief asked for (store diff 5217-5576, API
  `agent_grants.rs`).
- ✅ Hooks: for an agent-owned key, `mcp_reach` (cache.rs 604-647) uses
  `agent_reach` = env servers ∩ (default ∪ fresh grants) ∩ key limits.
  Sign-in servers are already left out by `usable_servers` for
  non-personal keys (cache.rs 576-588). A never-probed server, or one
  probed at another URL, gives nothing. An unknown user fails closed.
- ✅ A2A: `may_call` (cache.rs 366-374) says a linked entry is never
  callable, and an unlinked one only with a fresh `*` grant. Route, card,
  `ask_*` listing and dispatch, and the running-call guard all use
  `may_call`. Checked: `a2a.rs:147`, `a2a_guard.rs:110`, `authz.rs:556`,
  `sekisho-mcp/src/tools.rs:234,552`.
- ✅ API and CLI as briefed, with the entry as three path segments
  (documented). There is no existence oracle (tests compare 404 bodies).
- ✅ e2e `agent_readonly.rs` covers every Step 6 behaviour and checks the
  mock's own request log, with positive controls (`reached("wipe") == 1`
  after approval), so the log filter really detects calls.
- ✅ The e2e override `SEKISHO_E2E_TOOL_PROBE_SECONDS` is refused at
  startup by a non-e2e build (`config.rs` diff 740-759). This is the same
  pattern as the other two e2e variables.
- ❌ "Emit audit events for each … stale grant found (D345)" is done only
  for MCP grants. An A2A `*` grant made stale by a new applied revision
  emits no `tool_grant.stale` event. Grep: the only emitter is
  `tool_grants.rs:611`, inside `record_probe`. See Important 1.
- ⚠️ Brief Step 3 says ungranted `ask_*` calls are refused with "-32602".
  Sekisho's own server answers with an `is_error` result identical to an
  unknown tool's, which is the existing convention. The gateway-level
  refusal is -32602, as the e2e asserts. That is acceptable, but no test
  calls `ask_<unlinked, ungranted agent>` and compares it with an unknown
  tool. The only such test is for a linked agent (`tools.rs:1052-1059`).
- ⚠️ `connect` and `agent_result` "stay": unchanged, under the existing
  rules. `agent_result` is listed only next to an `ask_*` tool, and
  `connect` only for sessions. So an agent with no grants lists no Sekisho
  tool at all. This is pre-existing behaviour and matches the e2e
  (`agents.rs:372`), but it is not literally what the brief says.

### Strengths

- The core access path is a single, small intersection (`agent_reach`).
  Every input narrows it: env allow-list, key `limits.entries` and
  `limits.tools`, `safe_tool_name`, the probed URL equal to the current
  URL, `present`, the ratchet and fresh digests. I found no way for an agent
  key to reach a tool outside (default ∪ fresh grants):
  - case or prefix variants are separate rows, and the header is delimited;
  - a later toolkit member is unprobed, so it gives nothing (tested);
  - a moved URL gives nothing until re-probed, and approved MCP grants
    reset to `requested`;
  - vanished-then-returned tools keep the ratchet;
  - claims are atomic per row;
  - `record_probe` takes the entry ID it claimed, and stores the URL it
    actually probed.
- People are untouched. `payer.person` is the key's owner (`authz.rs:353`),
  so an agent key is judged as the agent, never as its creator. Tested for
  person keys and sessions in hooks and e2e.
- Locking is consistent: entry row FOR NO KEY UPDATE first, in
  `record_probe`, `approve_grant`, `refuse_grant`, `revoke_grant` and
  `request_grants`. So probe/approve/apply races serialize per entry.
- Probes notify `ChangeKind::Agents` only on a real change, and
  `ChangeKind::Agents` does not re-render gateway config
  (`app.rs:519 assert!(!changes_config(ChangeKind::Agents))`). So there is
  no reload storm, and unchanged probes only touch `seen_at`.
- Probe credential safety: the session carries only the entry's fixed
  catalog headers. These come from the applied revision's spec, not
  per-environment or per-person (`servers.rs:102-145, 203`). Reserved
  headers make the server Unsupported, so it is never probed. The same
  `reachable()` URL and own-address rules as the checker apply. Failure
  reasons carry no header values.
- The 64 KiB cap still refuses rather than cutting (`authz.rs:395-405`),
  with an `audit` warning. Approval checks the cap per live agent key and
  refuses with a 422 on `tool` (tested at the boundary).
- Tests are thorough on authorization: requester vs owner vs admin vs
  manager vs Run-only vs stranger, with 404-body equality. The mutation
  table names the tests that catch each mutation.

### Issues

#### Critical

None.

#### Important

1. **A2A grants that go stale emit no audit event, and the docs say they
   do.**
   - Where: `crates/sekisho-store/src/tool_grants.rs:611` is the only
     `tool_grant.stale` emitter, and it runs only in `record_probe` for
     MCP tools. `docs/agents.md` (new "What an agent may call",
     "…approval, refusal, revocation and stale grant is an audit event")
     and the Audit section both claim it covers every stale grant.
   - Why it matters: the brief's Step 5 asks for an event for each stale
     grant found (D345). An operator watching `tool_grant.stale` to learn
     that an agent lost access to an A2A agent after a card change will
     never see one. This requirement was dropped silently: the report does
     not mention it.
   - Fix: where an entry's `applied_revision_id` changes (the
     apply-source path), in the same transaction select the approved `*`
     grants of that entry whose `approved_digest` differs from the new
     revision digest. Emit `tool_grant.stale` for each after commit. Add an
     `Audit::capture` assertion to the store test
     `an_a2a_grant_is_for_the_revision_approved`. Alternatively, narrow
     the docs to say MCP only, but the brief asks for the event.

#### Minor

1. **Probes share the MCP upkeep loop, with no time budget.**
   - Where: `crates/sekisho-server/src/app.rs:340-350` and
     `probe_tools_due`.
   - Every due server is probed one after another, and a hanging server
     costs up to the outbound `TIMEOUT` of 30 s (`sekisho-outbound`
     `lib.rs:29`). Twenty hanging servers keep the loop busy about 10
     minutes per round, which delays `check_due` and `revoke_retired`
     (revoking retired upstream tokens) from every 30 s to every ~10 min.
   - A `StoreError` from one `record_probe` (`?` in diff 345) also
     abandons the remaining claimed servers until the next interval.
   - Fix: run probes in their own task, or with bounded concurrency and a
     per-tick budget. Log and continue per server.
2. **`claim_tool_probes` recomputes `servers_in` for every environment on
   every tick.**
   - Where: `tool_grants.rs` diff 4979-4984.
   - That is every 30 s per replica, and every 5 s in the e2e stack, which
     also runs the 3,000-environment `scale` suite. Change propagation is
     already measured at 4.9-7.2 s against a 5 s target.
   - Run the `scale` e2e suite before commit. If it moves, select only the
     distinct remote MCP entries referenced by any environment or toolkit.
     The e2e suites not run (`scale`, `tool_mcp`, `catalogs`, `hosts`,
     `people`) should be run once anyway, because the tick also changes to
     5 s in e2e.
3. **Two false details in the Audit docs** (`docs/agents.md`):
   - "`tool.first_seen_read_only` (the server, the tool and its digest)":
     the event carries `entry` (a UUID) and `tool`, no digest
     (`tool_grants.rs:599-606`).
   - "A repeated request, approval or revocation writes nothing":
     `approve_grant` re-stamps `approved_by` and `approved_at`, notifies,
     and emits `tool_grant.approved` every time, even when the grant is
     already approved and fresh.
   - Fix the text, or skip the write and event when the grant is already
     approved for the current digest.
4. **The approval binds to the digest at write time, not the one the
   approver read.**
   - `approve_grant` stores whatever digest is current at commit. Neither
     the API nor the CLI exposes a digest, so the approver cannot name the
     definition they reviewed. A probe that lands between `GET
     /grants/pending` and `POST …/approve` binds the approval to a
     definition the owner never saw.
   - The window is small and the server can't time it, so this is not a
     bypass. But the docs overclaim: "An approval holds for the tool as
     the owner saw it".
   - Fix: return `digest` (hex) in `GrantBody`, accept an optional
     `{"digest": …}` on approve (409 on mismatch), and have
     `sekisho grants approve` send it. Or reword to "as it is when
     approved".
5. **Tool descriptions keep bidi and format characters.**
   - `tool_defs::shown` drops only `char::is_control` (Cc), and the CLI's
     `plain()` does the same. The catalog's own scanner refuses bidi
     overrides, isolates and tag characters (`docs/catalogs.md:495-504`).
   - A server can use U+202E or tag characters to make a description read
     differently to the approver.
   - Fix: also drop Unicode `Cf` (or reuse the catalog scanner's sets).
6. **`limits_too_large` misleads for agent keys.**
   - When the probes grow an agent's default past 64 KiB, the hook logs
     `key_limits.refused` "a key's limits make a list of tools past the
     cap", but an unlimited agent key has no limits.
   - Nothing shows the key in `over_cap` or a listing, so an operator only
     learns of it from a 403.
   - Consider a distinct log message, or a reason that names the default.
7. **A moved server that never probes cleanly is re-claimed every 60 s
   forever.**
   - The claim's moved clause (`p.url <> $4 and claimed_at <= now - 60s`)
     stays true while the probe at the new URL keeps failing, so a
     `tool_probe.failed` event fires every minute per such server.
   - Fix: back off, for example by keeping the moved retry only once, or
     using `every` after a failure.
8. **Test gaps.** No biting test for:
   - the moved-URL 60 s re-claim;
   - probe-level duplicate-name rejection (store-level only);
   - `SEKISHO_E2E_TOOL_PROBE_SECONDS` being refused by a non-e2e build and
     its 5..=3600 range (the two older e2e variables have such tests,
     `config.rs:559-608`);
   - the unknown-user fail-closed branches in `mcp_reach` and `may_call`;
   - `tools/call ask_<unlinked, ungranted>` being equal to unknown;
   - the oversized-page test asserting a specific error (it only asserts
     `is_err`).

   The hooks suite does not catch the ratchet mutation (the store and e2e
   suites do).
9. **Delivery is not narrowed for agent keys.**
   - What it is: `api/delivery.rs` narrows only by key limits, so an
     agent's delivered document lists every server and A2A agent of its
     environment, including ones it can't use.
   - Judgment: acceptable carry-over. There is no leak, since the
     environment's composition is already known to any key holder of it.
     The gateway, Sekisho's own tools and the A2A routes all enforce the
     default and grants, so the document only over-promises.
   - It should be recorded in the ledger as an open item for Task 9 or 10.
     The report already says so.

### Process

There were no RED runs. For a security feature the mutation table is
reasonable compensation. It covers the owner check, the own-request check,
the digest check, agents treated as people, revoke opened to all, A2A
opened, and the ratchet. Each mutation is caught by named store, hooks or
server tests, and the e2e independently proves the gateway refusal and
that nothing reached the mock. Behaviours with no biting test are listed in
Minor 8.

Changes outside the brief's file list are each justified and safe:
- `api/mod.rs`: routes.
- `app.rs` and `main.rs`: tick and CLI.
- `config.rs`: gated override.
- compose: e2e var.
- testkit `mcp_server.rs`: mock modes.
- `keys.rs`: snapshot `tool_access`, bounded by probed read-only rows plus
  fresh grants.
- `notify.rs`: doc comment only.
- `servers.rs`: visibility only.

### Assessment

**Needs fixes**, small ones. The access-control core is sound: no path for
an agent key past the read-only default, no approval bypass, no oracle, no
fail-open, and no production-reachable override. But the A2A stale-grant
audit event the brief requires is missing while the docs claim it. Fix that
together with the two false Audit doc details. Run the `scale` and
`tool_mcp` e2e suites before committing.
