### Task 8: Signing people in to MCP servers

**Files:**
- Create: `crates/sekisho-mcp/` with `discovery.rs`, `clients.rs`,
  `flow.rs`, `scopes.rs`, `connections.rs`, `probe.rs`,
  `crates/sekisho-server/src/api/connections.rs`
- Modify: `crates/sekisho-auth/src/{oauth,pages,lib}.rs` (the
  `AuthFlow::Connect` variant), `crates/sekisho-store/src/oauth_state.rs`,
  `crates/sekisho-server/src/{app.rs,main.rs,api/mod.rs}`
- Test: `crates/sekisho-mcp/tests/{discovery,flow,refresh}.rs`,
  `crates/sekisho-server/tests/connections.rs`
- Docs: `docs/{mcp,api,people-and-sign-in,running}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_mcp
  pub async fn connect_link(s: &McpState, user: Uuid, env: &EnvName, target: &str,
      wanted: Option<Vec<String>>) -> Result<Url, ConnectError>;
  pub enum Upstream { Token(Secret), NotConnected, NeedsSignIn, Unavailable }
  /// Refreshes first when the token has under 60 s left.
  pub async fn upstream_token(s: &McpState, key: &ConnectionKey) -> Upstream;
  pub fn choose_scopes(challenge: Option<&[String]>, supported: &[String], held: &[String],
      cap: &ScopeCap, as_scopes: &[String]) -> Result<Vec<String>, BeyondCap>;
  pub struct BeyondCap { pub refused: Vec<String>, pub cap: Vec<String> }
  ```

- Public routes: `GET /connect/{token}`, `GET /connect/callback`,
  `GET` and `POST /connect/{token}/header` (the personal header form),
  and `GET /oauth/mcp-client.json` (Sekisho's own CIMD document, only on
  an `https` public URL). That document and Sekisho's dynamic
  registrations list `grant_types: ["authorization_code",
  "refresh_token"]`, as MCP 2026-07-28 says clients should.
- API: `GET /api/v1/me/connections`;
  `POST /api/v1/me/connections` with `{"environment", "server"}` answers
  `{"url", "expires_at"}`; `DELETE /api/v1/me/connections/{id}`. Admins:
  `PUT` and `DELETE
  /api/v1/catalog/mcp-servers/{source}/{name}/oauth-client`, whose `PUT`
  takes `{"issuer", "client_id", "client_secret"}`. Environment keys can't
  use these.

Rules:
- **Discovery** follows the 2026-07-28 authorization specification:
  the challenge's `resource_metadata`, else the path-inserted and then
  the root well-known URL; then RFC 8414 metadata, else OpenID
  discovery, in the specification's order. The resource must have the
  server's origin and the same or a parent path, and no query, since
  server URLs have none (D294). As in Obot, a path with `%`, `;`, `\` or dot segments is
  refused, since proxies read them differently. The metadata's `issuer`
  must equal, character for character, the one asked for. PKCE with
  `S256` must be supported. Every URL is `https` (plain HTTP only in the
  e2e build). **Private networks:** every request to a server's
  authorization server (metadata, CIMD-backed sign-in, registration,
  token, refresh, revocation) is checked with the server's own source's
  `allow_private_network`, the same rule as the server itself, so a
  private server may use a private authorization server and a public one
  never reaches a private address.
- **Issuers (D260).** An admin's client belongs to the `issuer` given with
  it. If discovery finds another, connecting fails and tells the admin.
  The secret is never sent there. CIMD and dynamic clients are kept per
  issuer. Tokens and secrets go only to the endpoints in that issuer's
  checked metadata, and the stored ones after that.
- **Probing (D261).** A server applied, or at a new URL, is asked
  `server/discover`, or else `initialize` (with its notification), and
  then `tools/list`, all without a credential, because some servers only
  refuse `tools/list`. The session it opens is ended. A 401 at any step
  with usable metadata is `OAuth`. If all succeed, it is `None`. Anything
  else stays `Unknown` and is tried again after 1, 5 and then every 30
  minutes. Servers are checked again daily.
- **A real challenge outweighs every probe.** Obot found that no check in
  advance is reliable, because some servers refuse only the call itself.
  When the stream hook sees a 401 from a `None` server (Task 12), its
  metadata is checked as above. If it is valid, the server becomes
  `OAuth` and stays so until its URL or `sign_in` changes. Later probes
  never undo that. If it isn't valid, nothing changes. So one challenge
  turns sign-in on for everyone, because a server that is sometimes open
  can't be told apart safely. An entry with `sign_in: none` keeps it
  open, and the call fails with the server's refusal.
- `static_oauth`, a list of `oauth_scopes` or `sign_in: oauth` always means
  `OAuth`. `sign_in: none` always means `None` (D278). A server at one of
  Sekisho's own addresses (`is_own_address`) is `Unsupported`. A change notifies
  `McpServers`. `Unknown` and `Unsupported`
  servers aren't served. Each probe checks the server's address with its
  source's `allow_private_network`; one that fails becomes `Unsupported`.
  agentgateway makes the calls themselves, so as for providers this
  isn't checked on every call, and plan 8's egress rules are the backstop.
- **Sekisho's client at a server (D260):** the admin's, else CIMD when
  the server supports it and Sekisho's URL is `https`, else dynamic
  registration. With none, the error tells the person to ask an admin.
- **Connecting (D259):** the link works once and for 10 minutes. Opening
  it signs the person in at Dex in that browser. If it isn't the link's
  own person, nothing is stored, the link is used up, and the page names
  no one. Then the browser goes to the server's authorization endpoint
  with `state`, PKCE, `resource` and the chosen scopes. The callback
  needs the same browser. Its `iss` follows the specification's table:
  an exact match when sent, and a refusal when the server advertises it
  but sends none. After a mismatch, nothing from the answer is shown, not
  even its error. From the connect page (Task 5), the link returns there,
  because the person has just signed in in that browser.
- **Scopes (D179):** the challenge's, else `scopes_supported`, plus those
  already held, all within the cap; `offline_access` only when the server
  offers it, and it never counts against the cap. If nothing was asked
  for, the cap itself is requested when there is one. A challenged scope
  outside the cap is `BeyondCap`. If the granted scopes go beyond the
  cap, the token is revoked and not stored. A missing `scope` in the
  answer means exactly what was requested (RFC 6749 section 5.1).
  `offline_access` counts as offered when it is in `scopes_supported`,
  even if the metadata has no `grant_types_supported` (Entra omits it;
  Obot `dae2cdd29`, 2026-12-04).
- **Refreshing** holds the connection's row and runs on a task the caller
  can't cancel, as Dex's does in plan 2. **The upstream request is
  limited to 10 s**, under agentgateway's exchange timeout, so a slow
  authorization server can't hold rows and pool connections for long.
  `invalid_grant` sets `needs_sign_in`. **A token that has expired with
  no refresh token is `NeedsSignIn` too, and sets `needs_sign_in`**, so
  the person gets a link rather than a failure (D295). A failed connection,
  a timeout or a 5xx changes nothing and answers `Unavailable`, or the
  old token while it is still valid. If
  saving a rotated token fails, saving is tried again after 100 ms and
  400 ms, as charges are. The old token is never sent again, because
  many servers would take that as theft.
- Disconnecting deletes the tokens first, then revokes them at the
  server, trying each one once. The answer says whether that worked.
- **The personal header form** has the OAuth connect flow's protections:
  opening the link signs the person in at Dex in that browser, and
  anyone else is refused exactly as above; the form is bound to that
  browser by the same `SameSite=Lax` cookie and a form token; it has
  `frame-ancestors 'none'`, `Cache-Control: no-store` and
  `autocomplete="off"`; the link is used up when the value is saved; the
  value is at most 4 KiB of visible ASCII and is never echoed back.

- [ ] **Step 1:** Write the failing tests against `upstream_oauth`:
  - discovery: each way of finding the metadata, plus a refusal for a
    foreign resource, a resource with a query, each kind of unsafe
    path, an issuer that differs only by a slash, missing `S256`, plain
    HTTP, a redirect, a private address and an answer over 1 MiB;
  - **a server whose metadata changes to another issuer:** the mock at the
    new issuer never receives the admin's client secret or a refresh
    token, and the admin sees why;
  - clients: the order, and that a dynamic client is registered once for
    two people at once;
  - `choose_scopes`, as a table of every rule above, including
    `offline_access` in `scopes_supported` with no
    `grant_types_supported`;
  - Sekisho's metadata document and a dynamic registration both list
    `refresh_token`;
  - a private authorization server is reached for a source that allows
    private networks and refused for one that doesn't, at each step;
  - the flow: a wrong or missing `iss`, a callback in another browser, a
    reused `state` and a reused link are refused. **A forwarded link
    opened by someone else stores nothing for either person, and can't be
    used again;**
  - a token granted beyond the cap is revoked at the mock and not stored;
  - **two calls refreshing at once** make one refresh request and both
    get the new token. **A caller dropped mid-refresh** still stores the
    rotated token, so the next call works. A 503 keeps the old token;
    `invalid_grant` gives `NeedsSignIn`, and so does an expired token
    with no refresh token, which also sets `needs_sign_in`. An
    authorization server that never answers releases the row after 10 s
    with `Unavailable`;
  - probing: no sign-in; OAuth; a server that refuses only `tools/list`;
    down, then up; and each value of `sign_in`;
  - a real challenge turns `None` into `OAuth` and a later probe doesn't
    undo it. Invalid metadata, or `sign_in: none`, changes nothing;
  - saving fails twice, then works: one refresh request in all;
  - the personal header form stores the value sealed, and the value is
    never shown again. It refuses another person's sign-in, another
    browser, a missing form token, a reused link and framing, with the
    exact headers checked;
  - the API answers only the caller's own connections, refuses keys and
    never returns a token. The admin routes never return the secret.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Put `ConsentServers` on the connect page, with
  **Connect** links and each server's scopes. Extend `mcp_sign_in.rs`:
  approve, connect a server, come back, continue, and the token works.
- [ ] **Step 4: Docs.** Connecting and disconnecting, what a link does
  and who can use it, scope caps with an example, admins' OAuth clients
  and their redirect URI (`<public URL>/connect/callback`), how sign-in is
  detected, and one personal header per server.
- [ ] **Step 5:** Run the workspace tests. Ask, then commit:
  `feat(mcp): people connect their accounts to MCP servers, within scope caps`

