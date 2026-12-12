# MCP, A2A and their audit: ACH, Obot and the standards

Research for plan 5 (and plan 6's account events), done on **2026-12-01**
at the owner's request: check how ACH and Obot do it, evaluate it
properly, and build the best design. It tests plan 5's first version
against the evidence. Section 4 lists what changed.

**Read, not run.** agentgateway's behaviour is still unproved until plan
5's Task 2. Real third-party MCP servers weren't tested.

## 1. Sources

- **ACH** `97dabcd` (2026-12-01): in `internal/platformapi/auth`, all of
  `oauth_register.go`, `oauth_store.go`, `oauth_probe.go`,
  `oauth_authorize.go`, `oauth_chain.go` and `oauth.go`, and part of
  `oauth_token.go`; `internal/forwarder/a2amcp/a2amcp.go` (all), and in
  `internal/forwarder`, `jwt/{metadata,signer}.go` and
  `proxy/{wellknown,challenge,headers,handlers}.go` (the last two in
  part); `internal/audit/{events,emit}.go`;
  `platformapi/subscriptions/handler.go` (part) and `middleware.ClientIP`;
  `docs/integrate/trust-path.md` (part).
- **Obot** `508b6443d` (2026-11-30): under
  `pkg/api/handlers/mcpgateway/`, `oauth/client_id_metadata.go` and
  `redirect_uri.go` (all), parts of `oauth/{authorize,token,upstream,vmcp}.go`,
  `oauth/mcpoauthhandler.go` and `client_session.go`;
  `pkg/mcp/{oauth,tokenstore,oauth_target}.go` (part);
  `pkg/gateway/client/mcpoauthtoken.go` (part);
  `pkg/gateway/types/{apikeys,mcpauditlog}.go` (part);
  `pkg/gateway/server/apikey_auth.go`, `pkg/api/server/audit/logger.go`,
  `requestinfo.go`, `ValidateClientConfig`; and the decision records
  `adr/2026-10-27-deferred-upstream-oauth.md` and
  `adr/2026-10-29-upstream-oauth-grant-identity.md`.
- **MCP 2026-07-28** (tag `5f5440b`), from GitHub: the four authorization
  pages in full; `security_best_practices.mdx` (consent, SSRF against
  authorization servers, state handles, localhost and CIMD trust in full,
  the rest by its MUST and SHOULD lines); from 2025-11-25's transport
  page, the session rules only.
- **RFC 8707** section 2.2, and the **CIMD draft -00** section 6.
- The earlier notes `a2a.md` and `agent-credentials.md` for A2A, LiteLLM
  and scope caps. LiteLLM wasn't re-read.

## 2. What each one does

| Question | ACH | Obot |
|---|---|---|
| Who may register | Anyone, public clients only. 4 KiB; about 1 request per 10 s per address (burst 80) and 1 per 5 s per replica (burst 300), the second spent only on valid bodies; kept 90 days. Sized from a real rollout | Anyone; no limit found in the handler. Also CIMD |
| Redirects | Loopback with any port (RFC 8252), or a listed `https` host, optionally `*.domain`. Its reason: registration is anonymous and Dex signs people in silently, so any other host could take a code | Whatever the client registered; any port for "native" clients |
| Consent | None of its own in the code flow. Sign-in is bound to the browser by a cookie. If the server needs the provider's consent, its broker asks | Always a page: **approve first, then connect servers**, then the code |
| Token audience | One, `ach`, for every client. `resource` only picks which server to check | The `resource`, with groups that reach only `/mcp-connect` |
| Accounts during sign-in | For the server in `resource`, it calls `initialize` **and `tools/list` as the person**. If sign-in is needed, it sends them to the server's broker, then checks again | Connects every pending part of the endpoint |
| Knowing that a server needs sign-in | Checks `tools/list`, not only `initialize` | Checks in advance, but its ADR says this **can't be reliable**: some servers list tools freely and refuse only a call. Real challenges are captured and start a new sign-in |
| A server's 401/403 | Points the client back at ACH | Answers 403 `insufficient_scope` with a one-time scope, so the client asks for more access and Obot shows its page |
| Upstream tokens | Not stored (a broker keeps them). `key_share` lets a server encrypt its own copies | Stored encrypted, one per user and server, **with the OAuth client and endpoints that issued them**. A grant ID stops a late refresh or callback from replacing a newer grant. The exact URL must match. A rotated token is kept if saving it fails |
| Resource checks | — | Same origin, and the same or a parent path. Refuses `%`, `;`, `\` and dot segments; a query must match |
| Keys on MCP servers | **Always act as their owner** (`sub` and `email` are the owner's; `azp: ek:<env>` is only for audit) | **No MCP access unless the key lists servers**, then as the owner. Tools send the key as a bearer header |
| Signed-token reuse | Refuses consent audiences its own services accept (`ach`, `mcp:`, `a2a:`), because the same key signs both | — |
| Agent tool | One server per agent, one tool. Polls for up to 30 min; every failed poll is retried. An appended artifact chunk counts as a separate artifact (its code says so) | No A2A |
| Audit | Structured events with an action and an **outcome, failures included**, request ID, source IP, user agent, environment and key ID. Key changes and connecting a ChatGPT subscription are covered; MCP clients and consent aren't | A log of API requests (off by default), with source IP and user agent. Each MCP call is recorded with its client name, key and session. Consent goes only to the server log |
| Client address | The **first** `X-Forwarded-For` value, which a client can fake | The **last** one, right only behind exactly one proxy |

## 3. What the standards say

1. An MCP server **MUST** accept only tokens issued for it, and **MUST
   NOT** pass on the token it received. (Authorization; Security.)
2. OAuth client credentials **MUST** be tied to the `issuer` that gave
   them, and never used with another. A changed issuer should be an error
   for pre-registered credentials. The metadata's `issuer` must equal
   the one asked for.
3. Redirect URIs **MUST** match exactly. Loopback ports are the RFC 8252
   exception.
4. The consent page **MUST** name the client, show the scopes the third
   party will be asked for and where tokens go, and resist CSRF and
   framing. **Consent comes before the third-party sign-in,** and its
   state cookie is set only after approval. The server **MUST** show the
   redirect host, and **SHOULD** warn more strongly about
   localhost-only clients: any local program can use a public client's
   ID. Servers may trust CIMD documents by domain.
5. Dynamic registration is **deprecated**. Clients should try
   pre-registered IDs, then CIMD, then registration.
6. Handles and session IDs aren't authentication, and **SHOULD** be bound
   to the signed-in user. A client that gets 404 for its session **MUST**
   start a new one (2025-11-25).
7. Step-up asks for the earlier scopes plus the challenged ones, or
   handles the error another way. Retries should be limited.
8. RFC 8707 lets a client ask for a token for one resource when it
   refreshes. A CLI could use that to get a narrow MCP token.

## 4. Verdicts on plan 5

**Changed** (the decision's number, if it has one):

| # | First version | Why it was wrong | Now |
|---|---|---|---|
| D252 | The CLI's `aud: sekisho` tokens also worked on MCP endpoints | Standard 1 | Only that endpoint's own tokens, and environment keys |
| D253 | 10 registrations a minute, at most 1,000 clients | A team setting up together would be refused, and anyone could fill the limit and lock everyone out for a day. ACH sized its limits from real use | Limits per address and per replica like ACH's, valid requests only, and no limit on the total. Unused clients go after 24 hours, so one replica adds at most about 70 MiB in that time |
| D253 | Pre-registered clients could redirect to any local path | Standard 3 | The exact local URIs each tool uses, with any port. CIMD can be limited to some hosts |
| D254 | Servers were connected before approval, without showing scopes | Standard 4; Obot's order | Approve, then connect, then continue, with the scopes, the redirect host and a localhost warning shown |
| D260 | A connection knew only its issuer | A refresh token works only with its own client, so changing the admin's client would break every refresh. A server that changed its metadata could have been sent the admin's secret (standard 2) | Each connection keeps the client and endpoints that issued it. Admins give the client's issuer, and the secret never goes elsewhere. A sign-in that finishes late can't remove newer access. A rotated token is saved again if saving fails |
| D261 | Asked `initialize` once. A real 401 only repeated the check | The server would look open again, so **no one could ever connect**. ACH and Obot both found `initialize` isn't enough, and Obot says no check in advance is | Also checks `tools/list`. A real challenge with valid metadata wins, and later checks don't undo it. Entries can set `sign_in` (D278) |
| D265, D266 | Only `typ` stopped a caller token working as a session token | ACH also refuses audiences its own services accept. Sekisho's URLs as servers or agents would loop too | Both: `typ`, and Sekisho's own addresses refused |
| D268 | Didn't say how to join artifact chunks, or which poll errors to retry | ACH's code notes both shortcuts | Chunks are joined by artifact ID; a task the agent doesn't know ends the polling; progress only when asked for |
| D275 | What happened and who | Failures and where a request came from matter most after a leak. Both projects keep the address and user agent | Adds the outcome (refusals too), the address and the user agent |
| **New, D276** | A CI tool couldn't send its key to the MCP endpoint, so D249 did nothing | Obot's keys go in a header. ACH writes the key in plain text, which the design forbids | First a header naming `SEKISHO_KEY`, then the bridge (section 6), which works in every tool |
| **New, D277** | No rule for a client's address | ACH's first value can be faked; Obot's last is right behind only one proxy | `SEKISHO_TRUSTED_PROXIES`, empty by default, then the first address from the right that isn't trusted |

**Kept, with more evidence:**
- **D249 (the owner's): keys opt in to connected accounts.** ACH always
  uses them. Obot needs servers listed on the key. Plan 5b adds that
  narrowing.
- **D251:** ACH serves any well-formed name for the same reason.
- **D255:** standard 1 forbids passing on the client's token.
- **D258:** neither project combines an allow-list with prompts and
  resources as strictly, but the rule is simple, and a tool list that
  left resources open would be misleading.
- **D259:** neither project makes every connect link check that the same
  person opens it, which is what stops someone else's account being
  attached. Obot checks the user in its browser flow.
- **D262: a link in a tool error, not a new 401 or 403.** Obot's 403
  opens the client's own sign-in, which is smoother where the client
  supports it. But it depends on the client re-asking for scopes it
  doesn't understand, and not every release 1 tool is known to. A tool
  error with a link works in all of them. Task 17 records which tools
  handle step-up. If most do, revisit this after release 1.
  **Measured 2026-12-12 (Task 17): none of the eight does** (see §5), so
  D262 stands.
- **D263:** standard 6, and Obot's fix #8409. The MAC needs no database
  write.
- **D268: 270 s, then a later call fetches the answer.** ACH waits up to
  30 minutes, but Codex gives up after 5.
- **D247, D248, D265:** ACH's agent tool is JSON-RPC only too, and its
  forwarder has no rules for push or task lists. Obot has no A2A.
- **D273: the `x-sekisho-tool` header.** Obot reads `clientInfo`, and
  needs a stored session to keep it for older clients. Plan 6 could add
  it for tools Sekisho didn't set up.

**D274 (the owner's): account events.** Neither project records MCP
client approvals. ACH records connecting a ChatGPT subscription, its
nearest match, and Obot keeps consent only in its server log. Sekisho
goes further than both here.

## 5. Still open

- ~~Which release 1 tools handle `insufficient_scope`, recover from a 404
  on their session, and use CIMD or a pre-registered ID (Tasks 16, 17).~~
  Answered by Task 17 for two of the three:
  - **CIMD or a pre-registered ID:** Claude Code, Codex and (for a project
    install) Copilot CLI send a metadata-document URL as the client ID;
    Gemini CLI registers dynamically; OpenCode, Kilo CLI, Pi, Qwen Code and
    Copilot CLI's `--global` install use a `sekisho-<tool>` ID
    (`docs/mcp.md`, "What the eight tools do").
  - **`insufficient_scope`: none of the eight steps up.** Each tool was
    pointed straight at a mock server (no Sekisho between) wanting scopes
    `a` and `b` whose 401 names none, with a mock authorization server
    that takes any client at a loopback address and logs what it is asked
    for. Every tool signed in once, with no scope, presented that token,
    was refused with 403 `Bearer error="insufficient_scope", scope="a b"`,
    and **never made a second authorization request**; no call worked.
    Codex's own log shows its client reading the error
    (`InsufficientScope`, `required_scope: "a b"`) and quitting. This is
    the headless run each test drives (plus the session that signs in for
    Copilot CLI and Qwen Code); a tool might step up in an interactive
    session, which was not tried. The "revisit if most do" condition is
    not met, so a link in the tool error (D262) stays the only way a person
    is told to grant more.
  - **A 404 on a session:** not measured (still open).

## 6. Signing in over SSH

Added on **2026-12-01**, when the owner chose to include it (D279). It was
this note's first open question. Also read: ACH
`docs/using/sign-in-to-an-mcp-server.md` and, by its comments and function
names, `internal/cli/oauthlogin/client.go`; Obot's
`pkg/cli/mcplogin.go`, `pkg/cli/internal/mcplogin/run.go` (most of it),
`oauth/local_login.go` and `docs/docs/faq.md`; MCP's 2026-07-28 pages on
HTTP, stdio and cancellation; 2025-11-25's page on HTTP; RFC 8693
section 2.1; and Sekisho's own `run.rs`, `token.rs`, the Codex adapter's
`run_spec`, and plan 4's e2e tests.

| | How it works | Over SSH |
|---|---|---|
| **ACH** | The CLI signs in with a device code, or by pasting the callback URL, for its own MCP calls. Coding tools sign in themselves. With an environment key, the key is written into each tool's config | Paste the URL if the tool allows it, or forward its port with `ssh -L` |
| **Obot** | `obot mcp login` finishes a sign-in started in its web UI. It listens on `localhost` on the machine that runs it, and never handles tokens | It still needs the browser on that machine. Its FAQ suggests `mcp-remote`, a local bridge, for clients that can't sign in, or an API key when a client can't send `resource` |

**Ways to do it:**
1. **Send MCP through `sekisho run`** (the first idea). Claude Code and
   Codex don't need `run` today, so people would have to start them
   differently. The proxy's port changes on every run, so each tool's MCP
   config would need a variable in its URL, which the tools support
   unevenly (Kilo CLI fills in variables only in its global or managed
   config, per the design's risk 8). **Rejected.**
2. **A token in a header, from a variable or a file.** It expires after an
   hour and can't be refreshed, and the design keeps long-lived secrets
   out of files. **Rejected.**
3. **A helper command for headers.** Claude Code's `headersHelper` wasn't
   checked here, and one tool's feature wouldn't serve all eight.
   **Rejected.**
4. **A local bridge that each tool starts. Chosen (D280).** Plan 4's
   adapters already write local servers for all eight tools. It also
   solves CI (D276), and can restart an expired session itself, which
   helps Review Focus 1.

**Limits of the evidence:** plan 4's e2e tests run the command `use`
writes, not the tool that should start it. So it isn't proved yet that
each tool starts a local server and passes it the variables it needs.
Codex passes only a few, and Gemini CLI removes names like `*KEY*`. Plan
5's Task 17 proves all eight.

**The bridge's protocol:** a 2026-07-28 HTTP client must send
`Mcp-Method`, `Mcp-Name`, and `Mcp-Param-*` headers taken from each
tool's schema, and drop tools whose schema breaks the rules. It cancels
by closing the stream. A stdio client has none of these headers and
cancels with a message. Supporting both fully means tracking every tool's
schema. The bridge speaks 2025-11-25 instead. In that version:
- closing a stream doesn't cancel a call, so `cancelled` is passed on;
- a 404 for a session means starting a new one, which the bridge can do
  itself because the call didn't run;
- a dropped stream can be resumed only with an event ID. agentgateway
  v1.8.0 has no `Last-Event-ID` support, so the bridge reports a dropped
  call and never sends it again;
- a client may act on list-changed only if `initialize` offered it.
  agentgateway offers it only when a server does (`get_info` in
  `mcp/handler.rs`), so Sekisho's own MCP server always does.

The cost is stated in plan 5: no MCP tasks, and no servers that speak only
2026-07-28, through the bridge.

**The token (D281):** RFC 8707's refresh for one resource would rotate the
CLI's refresh token and ask Dex each time, under a lock every bridge would
wait for. RFC 8693's exchange needs neither. RFC 8693 warns that exchanges
without client authentication let a stolen token become others. Here the
result only works on one endpoint and never lasts longer than the token
given, so nothing is gained.

**Also found:** both MCP versions say servers **MUST** check `Origin`,
which plan 5 didn't do. D282 adds it. The check also has to run for
unknown environments, which reach the `llm:` block. Otherwise a bad
origin would show which environments exist.
