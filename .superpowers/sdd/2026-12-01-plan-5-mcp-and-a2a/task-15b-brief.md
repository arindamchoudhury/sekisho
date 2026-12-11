### Task 15b: `sekisho mcp`: sign-in over SSH and in CI

The owner's D279: people can use the MCP endpoint over SSH without
forwarding a port. How it's built is D280 and D281. CI uses the same
bridge, so D276 no longer needs a header per tool.

**Files:**
- Create: `crates/sekisho-cli/src/mcp_bridge/{mod,http,sse}.rs`,
  `crates/sekisho-cli/src/endpoint_token.rs`,
  `crates/sekisho-auth/src/exchange.rs`
- Modify: `crates/sekisho-auth/src/{clients,oauth,tokens,lib}.rs`,
  `crates/sekisho-cli/src/{lib,commands,config}.rs`,
  `crates/sekisho-server/src/main.rs`, `Makefile` (its `--help` check)
- Test: `crates/sekisho-auth/tests/exchange.rs`,
  `crates/sekisho-cli/tests/mcp_bridge.rs`,
  `crates/sekisho-e2e/tests/mcp.rs`
- Docs: `docs/{cli,mcp,people-and-sign-in,api}.md`

**Interfaces:**
- Produces: `sekisho mcp <env> [--tool <name>]`, an MCP server on stdin
  and stdout, for Task 16's adapters. `--tool` must be one of the eight
  adapter names and sets `x-sekisho-tool` (D273).

  ```rust
  // sekisho_cli::endpoint_token
  /// `SEKISHO_KEY` as it is; else the current CLI token, exchanged.
  pub async fn for_endpoint(server: &Server, store: &dyn Store, sources: &Sources,
      lock: &Path, endpoint: &ServerUrl) -> Result<EndpointToken, CliError>;
  pub struct EndpointToken { /* no Debug of the value */ pub expires_at: Option<OffsetDateTime> }
  ```

**The exchange (D281),** at the public `POST /oauth/token`. It is separate
from Task 9's private exchange, and neither accepts the other's tokens:
- `grant_type` is RFC 8693's token exchange, with
  `client_id=sekisho-cli`, the CLI's access token as `subject_token`
  (type `access_token`), and one MCP `resource`. Any other client, type,
  `audience`, `scope` or actor token is refused.
- The subject must pass `verify`, so it can't be an endpoint's token, a
  caller token or a subject token. Its `client_id` must be `sekisho-cli`.
  The store must show its session live and the person enabled, and they
  must be able to use the environment. An unknown environment and one
  they can't use both answer `invalid_target`. A dead subject answers
  `invalid_grant`.
- The new token has the same `sub` and `sid` and the endpoint as its
  `aud`. It expires no later than the subject token. There is no
  refresh token, and nothing is stored or rotated, so many bridges can
  exchange at once without asking Dex. Logging out or ending the session
  ends these tokens too. The answer has `issued_token_type` and
  `Cache-Control: no-store`, and the metadata lists the grant.
- `sekisho-cli` is a public client. RFC 8693 warns that a stolen token
  could be exchanged for others. Here the result is always narrower and
  never lasts longer, so a thief gains nothing.
- There's no consent page: the person signed in to Sekisho's own CLI,
  which already holds a wider token.

**The bridge (D280):**
- **Where it connects.** The endpoint URL comes from the server's delivery
  document, through the same checks as `run::gateways`. It never comes
  from the arguments, the folder or the lock, because a repository could
  supply those. It is `https` or loopback, and redirects are never
  followed.
- **Protocol.** It speaks MCP 2025-11-25 and earlier, as a stdio server
  that is older than the new client. It answers `server/discover` itself
  with `-32601`, so new clients fall back to `initialize`. Every other
  message is sent unchanged, so fields it doesn't know survive. The new
  protocol would need headers built from each tool's schema
  (`x-mcp-header`). Two limits follow, and the docs state them: Claude
  Code gets plain calls rather than MCP tasks, with `agent_result` for
  the long ones, and servers that speak only 2026-07-28 aren't reachable.
- **Messages.** Each line is one JSON-RPC object, at most the body limit
  Task 2's row 21 found (2 MiB if it can be set). A batch, or a line that isn't an object, gets an error
  and isn't sent. Each message is one POST. JSON and SSE answers are
  written one per line, with any newlines between JSON tokens replaced by
  spaces and nothing else changed. Only MCP messages go to stdout. Logs
  go to stderr and never hold tokens or message contents.
- **Order.** Nothing is sent until `initialize` is answered. Then requests
  run at the same time, with their own streams. Replies to the server's
  requests go back as POSTs. `MCP-Protocol-Version` is the negotiated
  version. After `notifications/initialized`, a GET stream opens. A 405
  means there is none, and a dropped one is reopened after 1 s and then
  up to 30 s, or after its `retry` value. `notifications/cancelled` is
  passed on, because in this version closing a stream doesn't cancel.
- **An expired session.** A 404 for a request that had a session ID means
  the request wasn't processed. The bridge sends the saved `initialize`
  and `initialized` messages once, whatever number of requests failed. It
  then sends the request again once, and sends the list-changed
  notifications that the first `initialize` answer offered. A tool that
  acts on them **sees a server connected mid-session without a restart**
  (Review Focus 1). agentgateway offers `tools.listChanged` only when one
  of the servers does, so Sekisho's own server always offers it (Task 9).
  Replies to the old session's server requests are dropped.
- **A request is never sent twice if the server may have run it.** If the
  connection drops after it was sent, the client gets an error saying the
  call may have run. There's nothing to resume: agentgateway v1.8.0 has
  no `Last-Event-ID` support (its source, searched on 2026-12-01).
- **Tokens** are kept in memory and replaced when under 2 minutes remain.
  On 401, the bridge gets a new one and tries once more, because a
  refused request didn't run. If that fails, each request gets an error
  that says to run `sekisho login` (`--no-browser` over SSH), and the
  bridge tries again on the next request. So **signing in again doesn't
  need a restart of the tool**. `SEKISHO_KEY` is sent as it is. Inside
  `sekisho run` without a keyring, it asks the run's proxy for the token.
- **Stopping.** When stdin closes, the bridge ends its streams, sends a
  DELETE for the session and exits within 2 s, whether or not the
  gateway answers. SIGTERM, and Ctrl+C on Windows, do the same.

- [ ] **Step 1:** Write the failing exchange tests: a good exchange, with
  its exact claims and expiry; every refusal above, including another
  client's token, an endpoint's, a caller token, Task 9's subject token,
  two resources, and an unknown environment beside one they can't use,
  with identical answers. A token of a session that just ended, or of a
  disabled person, is refused. 20 exchanges at once leave the refresh
  token as it was and never call Dex. Ending the session makes the new
  token fail.
- [ ] **Step 2:** Write the failing bridge tests, with a scripted HTTP
  server. The bridge runs as a real process for the stdout and exit tests:
  - unknown fields, large integers, Unicode and spaces in strings all
    arrive unchanged both ways, and an answer spread over several lines
    becomes one;
  - ten requests finishing in another order, and progress arriving before
    its answer; a server request and its reply; `cancelled` passed on;
    `server/discover` answered without any HTTP request;
  - messages sent early wait for `initialize`. A batch, a bare number,
    invalid JSON and a line over the limit;
  - GET: 405, a drop and `retry`. A POST stream that drops before its
    answer, **with the number of POSTs counted: exactly one;**
  - **five requests that all get 404** make one new `initialize`. Each is
    sent once more, and list-changed is sent once. A second 404 is an
    error;
  - a 401 makes one exchange and one retry. After `invalid_grant` each
    request gets the sign-in message, and after signing in the same
    process works;
  - a redirect, another host and plain HTTP to a host that isn't local
    are refused before any token is sent. **A lock and arguments naming
    another host change nothing;**
  - closing stdin during a slow call, with a server that never answers the
    DELETE: it exits within 2 s, and stdout holds only MCP messages;
  - nothing in stderr holds a token or a message's text, even at the most
    detailed log level.
- [ ] **Step 3:** Run both and expect FAIL. Implement and expect PASS,
  also on Linux. If `pin-versions.sh` shows a suitable SSE parser, use
  `sse-stream` 0.3.0, which agentgateway also uses; otherwise write a
  small one.
- [ ] **Step 4:** Add e2e tests through agentgateway, with `rmcp`'s stdio
  client:
  - a device-flow sign-in with no browser on that machine, then listing
    and calling tools;
  - a session longer than its tokens, using `sekisho-short`;
  - connecting a server mid-session, whose tools then appear without a
    restart;
  - a logout that ends the GET stream within 2 s, and later calls that say
    to sign in;
  - a key with and without `personal_connections`;
  - old, new and mixed servers, recording what is missing;
  - the bridge's overhead: 200 `echo` calls with it and without it
    (medians).
- [ ] **Step 5: Docs.** When the bridge is used, how to sign in over SSH
  from start to finish (including connecting an account on your own
  computer, whose sign-in returns to Sekisho, not `localhost`), its
  errors and its two limits.
- [ ] **Step 6:** Ask, then commit:
  `feat(cli): sekisho mcp, the MCP endpoint over SSH and in CI`

