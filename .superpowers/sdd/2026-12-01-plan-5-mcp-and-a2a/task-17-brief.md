### Task 17: Acceptance

It proves goals 7 and 8, and closes risks 1, 3, 10, 11, 12 and 14 with the
real server and tools.

**Files:**
- Modify: `crates/sekisho-e2e/tests/{mcp,a2a,delivery,scale}.rs`,
  `crates/sekisho-e2e/src/{lib,sign_in}.rs`, `e2e/docker-compose.yml`
  (`agentgateway-2`, same config and `SESSION_KEY`), `Makefile`,
  `.claude/CLAUDE.md` (status), `.claude/skills/working-with-agentgateway/SKILL.md`
- Docs: all the pages above, `docs/README.md` and `README.md` (status, and
  the list of what isn't proven yet), `docs/testing-on-linux*.md`

| Proves | Test |
|---|---|
| 9.1, risk 3 | Each of the eight tools signs in through its **real** OAuth flow in the `tools` container. A script stands in for the browser, at Dex and on the consent page. Record for each tool: pre-registered, CIMD or dynamic; whether it checked `iss`; and whether it answers a 403 `insufficient_scope` by asking for more access (the evidence for revisiting D262). A tool that can't finish is listed as a limit, with the reason |
| 9.7, risk 1 | Two people use two tools, and each call reaches `github` as that person. A leaked MCP token can't use the API, a model, an agent or another environment |
| 9.7 (caps) | A step-up within the cap, one beyond it, and a server granting too much. Narrowing a cap stops the wider token at the next call |
| **D279, D280** | **Each of the eight tools, with no browser:** `sekisho login --no-browser`, then `use` over SSH, then the tool starts the bridge, lists the tools and calls one, with no port forwarded. A script stands in for the browser on another machine. Connecting a server mid-session works, recording which tools show its tools without a restart. Repeated without a keyring, through `sekisho run`. Earlier tests only ran the commands `use` writes, so this is the first proof that each tool starts a local server and passes it the named variables |
| 9.5, D249, D276 | **In each of the eight tools, set up by `sekisho use` with `SEKISHO_KEY`:** without the option, the key reaches only servers without sign-in. With it, the key acts as its owner until the key is revoked or the account disconnected |
| MCP's authorization rules | The CLI's token is refused on the endpoint, and its exchanged one works there and nowhere else. A bad `Origin` gets the same answer for known and unknown environments (D282). Nothing is asked of a server before approval. Metadata that moves to another issuer never receives a secret |
| 9.7, D261 | A server that lists tools to anyone and refuses only a call can still be connected |
| 9.8 | Every tool lists and asks an agent, and gets its answer. A 5 min 30 s call ends cleanly in Codex, through `agent_result` |
| 9.9 | A quarantined server and agent are gone from open sessions and every tool within 5 s |
| 9.5 | Ending the tool's session, disabling the user and revoking the key each end MCP and A2A streams within 2 s |
| 10, risk 11 | For a known and an unknown environment, over GET, POST, DELETE and OPTIONS on the endpoint, its metadata, an agent and its card: the same status, headers and body, and no clear difference in time over 50 requests each |
| Risk 10 | A session opened through one gateway works through the other, also after the first restarts |
| Risk 12 | An old and a new client, each with old, new and mixed servers: sign-in, allow-lists, the person's own token and revocation all work. Which of the eight tools speak only the new protocol, if any |
| Review Focus 1 | **Each tool:** connect a server during a session. Record whether it recovers by itself or needs a restart. If one stays broken, tell the user and put it in the docs |
| D292, Review Focus 6 | **A gateway on an old config:** stop the gateway agent, so agentgateway keeps its config; apply an update moving `github` to another URL on the mock, and connect there. Calls through the old config get a tool error, and neither URL receives a token. Start the agent: within 5 s calls reach the new URL with the new token |
| D293 | With `SEKISHO_HOOKS_FAIL_OPEN=authz,ratelimit,extproc` and the hooks stopped: model routes pass as configured, while the MCP endpoint, an agent and its card are refused and no mock receives anything |
| D289, Review Focus 7 | **In each of the eight tools:** a connected server's token is revoked at the mock. The next session (or `tools/list`) leads to `connect` naming the server with a link, recording how long each tool takes to show it |
| D290 | Two people through the real gateway: Ben's `GetTask` and follow-up message with Ana's IDs get `TaskNotFound`, and the agent receives nothing; Ana's work |
| D291 | A server's URL-mode elicitation never shows its URL in any of the eight tools, which get the tool error; a form-mode one reaches the tools that support it. Record which do |
| D296, D297 | **In each of the eight tools:** a kept server's marker reaches the model's requests at the mock model, for the tools that load server instructions, and a dropped server's never does. Record which tools load them |
| Tool names | An agent and a server with 63-character names in an environment with a 63-character name: record, for each tool, whether its tools are listed and callable, and the longest qualified name each accepts |
| Section 2 | Add `echo` through the endpoint to the latency test: the hooks still add under 5 ms (median). Report the exchange's cost separately |
| Scale | `scale` gives each of its 300 environments five servers and an agent. A change is live within 5 s, and the last of a burst too, with each version written once (D311). **With 1,000 idle GET streams open** (each sending a keep-alive through `ext_proc` every second, risk 4), the hooks' median and the reload still hold; record their CPU. If not, stop and raise it with the user |

- [ ] **Step 1:** Write each row as an e2e test. Tests check what the mock
  servers and agents received, never only a status.
- [ ] **Step 2:** On a fresh stack, run every suite once with
  `--no-fail-fast`, then `scale` once. Expected: all pass. Fix a
  failure in the task that owns the code, test first.
- [ ] **Step 3:** Run `make check` on Linux (WSL 2).
- [ ] **Step 4: Docs.** Read every page from start to finish against the
  code. Say honestly in `docs/README.md` what isn't proven end to end,
  such as real third-party servers (GitHub, Linear, Slack). Give the
  manual check: connect a real GitHub server, with a read-only scope cap.
  Update the README status, and move the risks' answers into the skill.
- [ ] **Step 5:** Record each risk's answer in the design. Run the
  workspace tests, clippy and the audit. Ask, then commit:
  `test(e2e): MCP and A2A with every coding tool; docs and status`
- [ ] **Step 6:** Start the independent review (Global Constraints) over
  `<start>..HEAD`. Besides the Review Focus, it looks hard at these:
  - any path by which a Sekisho token, an upstream token or a challenge
    crosses a boundary in Global Constraints;
  - the consent, connect and callback pages (forwarded links, reused
    state, mix-up, CSRF, framing, open redirects);
  - the exchange and the services listener, and the exchange's binding
    to the URL (D292);
  - the A2A parser, against what an agent's own parser would read, and
    task and context IDs (D290);
  - that no setting makes an MCP or A2A route fail open (D293), and
    that no URL-mode elicitation reaches a client (D291).

  Fix every Critical and Important finding, test first, then ask and
  commit. Record the Minors in the ledger. Then plan 5 is complete, and
  the push is the user's.

---

## Spec coverage

| Requirement | Task |
|---|---|
| 7: pin, DNS fix, low `maxTTL` | 1 |
| 9.1: sign-in, metadata, `iss`, three ways to register, redirects | 3–5, 10, 11, 16, 17 |
| 9.4: the MCP and A2A routes, stable names, what they remove | 10–13 |
| 9.5: keys, revocation, running streams; keys and connections (D249) | 6, 9, 10, 12, 17 |
| 9.7: endpoint, allow-lists, people's own tokens, scope caps, admins' OAuth clients, disconnecting, both protocols | 2, 6–12, 16, 17 |
| 9.8: agents' routes, cards, tools, progress, tasks, dropped streams, other kinds of answer; caller ID (D247), push (D248) | 13–15, 17 |
| 9.9: quarantine leaves the gateway within 5 s; toolkits' servers and agents once each, with their tools unioned | 7, 11–14, 17 |
| 9.10: the endpoint in each tool's config, with no token | 16 |
| 9.6: the coding tool's header on the endpoint (D273) | 11, 16 |
| MCP 2026-07-28: audience, exact redirects, consent order and contents, issuers | 3–5, 8, 10, 17 |
| Sign-in over SSH (D279–D281), and CI keys through the same bridge (D276) | 15b, 16, 17 |
| Clients' addresses (D277); `sign_in` (D278); `Origin` (D282) | 4, 6, 8, 10, 11, 17 |
| v1.8.1 (D288) | 1 |
| A connection checked by Sekisho (D289) | 2 (row 19), 7, 14, 17 |
| Task and context IDs per person (D290) | 13, 14, 17 |
| No URL-mode elicitation (D291) | 2 (row 20), 12, 17 |
| The exchange bound to the URL (D292) | 2 (row 17), 9, 11, 17 |
| MCP and A2A routes always fail closed (D293) | 2 (row 22), 11–13, 17 |
| Server URLs without a query (D294) | 2 (row 16), 6, 8, 11 |
| A failed exchange is a tool error (D295) | 2 (row 18), 8, 12 |
| The internal MCP route (D309) | 2, 11, 12, 14, 17 |
| Servers' instructions dropped unless kept (D296, D297) | 2 (row 23), 6, 11, 14, 17 |
| 10: no oracle, stripped credentials, sealed secrets, checked addresses | 4, 7–13, 17 |
| Risks 1, 10, 11, 14, and the gateway half of 12 | 2, then 17 |
| Risk 3 | 16, 17 |
