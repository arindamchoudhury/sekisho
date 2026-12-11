### Task 3: Tokens for one MCP endpoint

Today every access token has `aud: sekisho`, so any client that could
register would hold a token for the admin API.

**Files:**
- Create: `crates/sekisho-core/src/routes.rs`
- Modify: `crates/sekisho-core/src/{lib,session_token}.rs`,
  `crates/sekisho-hooks/src/{cache,credential,authz,extproc}.rs`,
  `crates/sekisho-auth/src/tokens.rs`, and every caller of `verify` or
  `authenticate` (`git grep -n 'session_token::verify\|authenticate('`)
- Test: in those modules; `crates/sekisho-hooks/tests/authz.rs`,
  `crates/sekisho-server/tests/api.rs`
- Docs: none. No client can get such a token until Task 5.

**Interfaces:**
- Produces:

  ```rust
  // sekisho_core::routes
  pub enum RouteKind { Model, Mcp(EnvName), A2a { env: EnvName, agent: EntryName, card: bool } }
  impl RouteKind { pub fn of(path: &str) -> Option<RouteKind>; }
  /// `<gateway_url>/env/<env>/mcp`
  pub fn mcp_resource(gateway_url: &str, env: &EnvName) -> String;
  pub fn parse_mcp_resource(gateway_url: &str, resource: &str) -> Option<EnvName>;
  /// `<origin>/.well-known/oauth-protected-resource/env/<env>/mcp`
  pub fn resource_metadata_url(gateway_url: &str, env: &EnvName) -> String;

  // sekisho_core::session_token: `verify` still accepts only AUDIENCE
  pub fn verify_for_resource(token: &str, key: impl Fn(&str) -> Option<PublicKey>,
      issuer: &str, resource: &str, now: OffsetDateTime) -> Result<SessionClaims, TokenError>;

  // sekisho_hooks::credential
  /// `Resource` takes only that resource's tokens. Both also take keys.
  pub enum Accept<'a> { Sekisho, Resource(&'a str) }
  // `authenticate` gains a last parameter: `accept: Accept<'_>`
  ```

- [ ] **Step 1:** Write the failing tests:
  - `routes`: `/env/a/mcp` is `Mcp`; `/env/a/a2a/triage` and its
    `/.well-known/agent-card.json` are `A2a`, with `card` set only for
    the second; a model endpoint is `Model`. These are `None`:
    `/env/a/mcp/`, `/env/A/mcp`, `/env/a%2Fb/mcp`, `/env/a/mcp/x`,
    `/env//mcp`, `/env/a/a2a/` and `/env/a/a2a/x/y`.
    `parse_mcp_resource` accepts only exactly what `mcp_resource` builds:
    not a trailing slash, another origin, upper case, a query or a
    fragment.
  - `session_token`: `a_resource_token_is_not_a_sekisho_token` and the
    reverse; `a_resource_token_for_another_environment_is_refused`; and
    `a_token_of_another_type_is_refused` (a properly signed token whose
    `typ` isn't `JWT`).
  - hooks: with `Accept::Resource`, the CLI's token and another
    environment's are `InvalidToken`, and a key still works. A resource
    token on a model route gets 401 `invalid_token`.
    API: it gets 401 on `GET /api/v1/me` and on `GET /api/v1/users`, even
    for an admin.
- [ ] **Step 2:** Run them and expect FAIL.
- [ ] **Step 3:** Implement. `verify` keeps its strictness, so callers
  that don't change stay safe, and both functions require `typ: JWT`. The
  `ext_proc` guard picks `Accept` from `RouteKind::of(":path")`. Token
  revocation accepts either kind of token, still only from the client it
  was issued to.
- [ ] **Step 4:** Run the crates' tests and expect PASS. Ask, then
  commit: `feat(auth): access tokens bound to one MCP endpoint`

