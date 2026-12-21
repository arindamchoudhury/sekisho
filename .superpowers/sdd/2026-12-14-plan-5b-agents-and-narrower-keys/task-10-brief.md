### Task 10: Acceptance

Prove the design sections this plan owns against a real agentgateway, run
every suite once, and bring the docs and status up to date.

**Files:**
- Create: `crates/sekisho-e2e/tests/agents_acceptance.rs` (only what the
  earlier tasks' e2e files don't already prove)
- Modify: `docs/README.md` (the not-proven list), `README.md` (status),
  `docs/testing-on-wsl.md` if the steps changed
- Not committed: the plans index, `CLAUDE.local.md`, the ledger

**Interfaces:** none new.

- [ ] **Step 1: Write the acceptance rows** as tests, each naming its
  design section and decision, where an earlier task's test doesn't
  already prove it end to end against the gateway:

  | Row | Proof |
  |---|---|
  | 9.1 / D327 | tokens verify with ES384 JWKS fetched from `/.well-known/jwks.json`; an EdDSA token issued before the switch verifies until it expires; a token with `alg: none` or HS256 is refused |
  | D331 | the ClientHello recorder shows the hybrid group first with a key share (D344) |
  | 9.14 | an admin creates an agent, a group gives a person Run, they make a key, the agent calls a model and a read-only tool; remove the person from the group: the key stops within 5 s; offboard them: it is revoked and the answer names the other holders |
  | 9.14 / D300 | Call: a stranger gets 404 on the linked agent; a Call holder works; the agent's own model calls are charged to the agent |
  | 9.5 / D337 | a key limited to one model, one MCP server and one tool reaches only those; `[]` reaches nothing; a removed entry matches nothing |
  | D306, D339, D340 | an agent key sees only read-only tools; a grant needs approval; a changed definition makes it stale |
  | D342 | `--as` works, ends with the session and with Run, and is refused on the other paths |

- [ ] **Step 2: Run each new and changed suite once on a fresh stack**
  (WSL2), then every suite once, `scale` last: `make e2e` equivalents
  (`cargo test -p sekisho-e2e -- --ignored --test-threads=1`). Record the
  numbers. Anything that fails is investigated; a timing test is repeated
  alone, not with the set.
- [ ] **Step 3: `make check` in WSL2** (minus the e2e target, which Step 2
  already ran once); `pin-versions.sh --lock --since <first commit of
  this plan>` clean.
- [ ] **Step 4: Docs.** `docs/README.md`'s list of what isn't proven end to
  end: remove what this plan proved, add what it didn't (a negotiated
  hybrid group (D344), the fork image index digest if the user hasn't
  pushed it, Kubernetes service-account exchange (plan 8), the audit
  records (plan 6)). The README's status paragraph. Check every page this
  plan touched against the code (`docs/agents.md`, `environments-and-keys.md`,
  `people-and-sign-in.md`, `a2a-agents.md`, `mcp.md`, `gateway.md`, `cli.md`,
  `api.md`, `budgets-and-spend.md`, `running.md`, `catalogs-and-toolkits.md`).
- [ ] **Step 5: Audit.** `auditing-sekisho-docs` skill: 346/346.
- [ ] **Step 6: Independent review.** A fresh-context Opus agent at high
  effort reviews the plan's whole commit range, code and `docs/`, against
  this plan's Review Focus, its decisions and the rules above (the
  independent-review section below says what it checks). Fix every
  Critical and Important finding in a follow-up commit (asking first), then
  record the minors in the ledger.
- [ ] **Step 7:** Ask, then commit `test: acceptance for agents and narrower
  keys; docs and status`.

---

## Spec coverage

| Design | Task |
|---|---|
| 9.1, D327: ES384 tokens | 1 |
| D331: hybrid key exchange | 2 (the user pushes the fork branch and tag) |
| 9.14: agents, access levels, groups, spend | 3, 4, 5 |
| 9.14: keys, creators, offboarding | 4 |
| 9.14: Call, caller identity | 6 |
| 9.14: acting as an agent | 9 |
| 9.5: keys narrower than their environment | 7 |
| D306: agents start read-only | 8 |
| 9.14: audit | `tracing` events in Tasks 4–9 (D345); the records are plan 6's |
| Obot's service accounts correction (9.14 "How the others do it") | the design, when this plan was written |

## Self-review

- **Coverage:** every row of the plans index's 5b entry (agents as service
  accounts; Run, Call, Manage; keys; spend; groups; caller token; `--as`;
  offboarding; narrower keys; read-only default; ES384; the hybrid
  exchange) has a task above.
- **Names:** `AgentName`, `AgentLevel`, `AccessGrant`, `Subject`,
  `held()` (Task 3); `create_agent_key`, `rotate_agent_key`, `key_refusal`
  (Task 4); `may_call`, `CallerKind`, `Actor` (Task 6); `Reach`,
  `tools_header`, `TOOLS` (Task 7); `ToolDef`, `record_probe`,
  `request_grant`, `approve_grant` (Task 8); `DelegatedClaims`,
  `Authenticated::Delegated`, `delegated_refusal` (Task 9). Each is
  defined in the task that creates it and used only in later ones.
- **Decisions:** D334 (3), D335 (3, 5), D336 (4), D337 (7), D338 (7), D339
  (8), D340 (8), D341 (6), D342 (9), D343 (1), D344 (2), D345 (4–9), D346
  (7, 8).
- **Open items for the owner** (flagged when the plan is handed over):
  D344 ("offered", not "negotiated"); D336's revoke, which changes 9.14's
  "become invalid"; D339 and D340's reading of D306 (every grant needs the
  owner's approval, tied to the definition's digest); the all-replicas-at-once
  ES384 upgrade; agents that pinned `EdDSA`; whether an agent principal
  under `--as` may call linked agents (here: no).

## Independent review

When Task 10 is done and before the user pushes, a reviewer with a fresh
context, on the most capable model (Opus, high effort), reviews the range
from this plan's first commit to HEAD: the code, and `docs/` and the README
against the code as built. For the code: the Review Focus, the security
rules above (nothing widens; fail closed; `NULL` ≠ `[]`; no Sekisho token
upstream; the algorithm from the stored key), races between the cache and
store changes, and every place an agent, a limited key or a delegated token
could reach more than its rules say. For the docs: that every claim the
range touched is true (statuses, error codes, fields, limits, settings,
defaults, examples); that everything it changed that anyone can see is
documented and nothing is still described the old way; that the "not yet
proven end to end" list is honest; and that links and anchors resolve. Wrong
docs are findings like wrong code, graded by their effect. Fix every
Critical and Important finding; record the minors in the ledger.
