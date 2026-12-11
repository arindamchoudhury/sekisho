### Task 4: MCP clients register

**Files:**
- Create: `crates/sekisho-outbound/` (moved with its tests, no change in
  behaviour), `crates/sekisho-auth/src/{cimd,registration}.rs`,
  `crates/sekisho-server/src/api/mcp_settings.rs`,
  `crates/sekisho-store/migrations/0015_mcp_sign_in.sql`,
  `crates/sekisho-store/src/oauth_clients.rs`
- Modify: `crates/sekisho-auth/src/{clients,lib,oauth,tokens,device}.rs`,
  `crates/sekisho-store/src/{install,sessions}.rs`,
  `crates/sekisho-server/src/{app,config,main}.rs`,
  `crates/sekisho-server/src/{api,catalog}/mod.rs`
- Create also: `crates/sekisho-core/src/client_address.rs`
- Test: those modules, `crates/sekisho-auth/tests/oauth.rs`,
  `crates/sekisho-store/tests/sign_in_state.rs`
- Docs: `docs/mcp.md` (new: signing in, settings), `docs/README.md`,
  `docs/{api,people-and-sign-in,running}.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_auth::clients: clients are owned values now
  pub struct Client { pub id: String, pub name: String, pub kind: ClientKind, /* private */ }
  pub enum ClientKind { Cli, Tool, MetadataDocument, Registered }
  impl Client {
      pub fn allows(&self, grant: &str) -> bool;
      pub fn needs_resource(&self) -> bool; // every kind but Cli
      pub fn redirect_allowed(&self, uri: &str, extra_hosts: &[String]) -> bool;
  }
  pub async fn resolve(state: &AuthState, id: &str) -> Result<Option<Client>, ClientError>;
  pub struct ToolClient { pub id: &'static str, pub name: &'static str,
      pub redirects: &'static [&'static str] } // exact, without ports
  pub const TOOL_CLIENTS: &[ToolClient]; // one per tool

  // sekisho_core::client_address (D277), also for plan 6
  pub fn client_address(peer: IpAddr, forwarded_for: &[&str], trusted: &[IpNet]) -> IpAddr;

  // sekisho_outbound: Sekisho's public and gateway URLs, and its
  // internal targets (services, hooks, rate limit, the gateway listener)
  pub struct OwnAddresses { pub urls: Vec<Url>, pub internal: Vec<(String, u16)> }
  /// Same origin as one of `urls`, or the same host or resolved address
  /// and port as an internal target.
  pub fn is_own_address(url: &Url, resolved: &[IpAddr], own: &OwnAddresses) -> bool;
  ```

  `IpNet` is the `ipnet` crate's, at the version already in `Cargo.lock`.

- Migration 0015:
  - `oauth_clients(id text primary key, name, redirect_uris text[],
    created_at, last_used_at)`;
  - `resource text` on `auth_requests`, `auth_codes` and `sessions`, null
    for the CLI;
  - `consents(id_sha256 bytea primary key, user_id, client_id,
    client_name, redirect_uri, client_state, code_challenge, resource,
    browser_sha256, approved_at, expires_at)`, where `approved_at` is null
    until the person approves.

  Expired rows join the hourly purge.

Rules (D253):
- **Pre-registered:** `sekisho-<tool>` for each of the eight adapters,
  with **the exact loopback URIs that tool uses**, on any port. Read them
  in each tool's source, or its docs if it's closed, at the pin in
  `e2e/tools.Dockerfile`, and record where. A tool whose URI can't be
  found gets no pre-registered client, and uses CIMD or registration.
- **CIMD:** when `client_id` is an `https` URL with a path, and without
  user info, a fragment or dot segments. Sekisho fetches at most 5 KiB of
  JSON within 5 s. The document needs its own URL as `client_id`, a
  `client_name` of 1–64 visible characters, and at least one redirect
  URI. A document with a client secret, or an auth method other than
  `none`, is refused. Documents are cached for their `max-age`, between
  5 minutes and 24 hours, at most 1,000 at a time. Admins can limit the
  hosts documents come from (`metadata_document_hosts`, `null` for any).
- **Dynamic registration** (RFC 7591), kept for clients that support
  nothing better, since MCP has deprecated it: public clients only, with a
  random ID, 1–10 redirect URIs and at most 4 KiB. `application_type` is
  accepted and changes nothing. The limits follow ACH's, which come from
  real rollouts: 1 request per 10 s for each address, with bursts of 80;
  and 1 valid request per 5 s for each replica, with bursts of 300.
  Everything else is checked first, so bad requests never use up the
  second limit. Beyond either, the answer is 429 with `Retry-After`.
  **There's no limit on the total**, since anyone could fill it and lock
  everyone out. A client that never got a session goes after 24 hours, so
  one replica adds at most about 70 MiB in that time. One that did goes
  30 days after its last session. Admins can turn registration off.
- **A client's address (D277):** `SEKISHO_TRUSTED_PROXIES`, a list of IPs
  and CIDRs, empty by default. The connection's address is used unless it
  is trusted. Then `X-Forwarded-For` is read from the right, skipping
  trusted addresses, and the first other one is used. If a value isn't an
  address, the search stops at the last good one. Behind a proxy that
  isn't listed, everyone shares one limit, so `docs/running.md` says to
  list it.
- **Redirects:** `http` on `localhost`, `127.0.0.1` or `[::1]`. A URI
  registered without a port matches any port (RFC 8252 section 7.3). An
  `https` host that an admin allowed must match exactly. Custom schemes
  are refused. The CLI keeps its stricter rule.
- **Settings:** `GET` and `PUT /api/v1/mcp-settings` for admins:
  `{"allowed_redirect_hosts": [], "metadata_document_hosts": null,
  "dynamic_registration": true}`.

- [ ] **Step 1:** Write the failing tests:
  - the redirect table: `http://localhost:1/cb` matches
    `http://localhost/cb`. Refused: another path, another loopback host,
    `http://localhost.evil.com/cb`, user info, a fragment, `myapp://cb`,
    and any `https` host an admin hasn't allowed;
  - CIMD against a local server: each rule has a refusal. Two requests
    within `max-age` cause one fetch. A host resolving to a private
    address is refused, and so is a redirect;
  - registration: a confidential client gets 400
    `invalid_client_metadata`. The 81st request in a burst from one address
    gets 429 and another address still works. The 301st valid request on a
    replica gets 429, but 1,000 invalid ones don't use up that limit. After
    2,000 registrations, another still works. When off, the route answers
    404 and the metadata has no `registration_endpoint`. The purge keeps
    clients that got a session;
  - addresses: no trusted proxy, one, and a chain of two; a faked first
    value; no header, a bad value, IPv6, and an untrusted peer that sends
    the header;
  - a CIMD host that isn't listed is refused before anything is fetched;
  - `is_own_address`: the public and gateway URLs with and without a
    default port, `sekisho:9082`, its resolved IP, and another port on
    the same host (not own);
  - each pre-registered URI matches on any port, and no other path does;
  - the metadata names `client_id_metadata_document_supported: true` and
    the registration endpoint.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3: Docs.** The three ways to register, their limits, the
  redirect rules, the settings and their defaults. List the new routes.
- [ ] **Step 4:** Run the workspace tests. Ask, then commit:
  `feat(auth): MCP clients register by ID, metadata document or dynamically`

