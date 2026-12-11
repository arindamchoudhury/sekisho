### Task 5: Consent and MCP sign-in

**Files:**
- Create: `crates/sekisho-auth/src/consent.rs`
- Modify: `crates/sekisho-auth/src/{oauth,tokens,pages,lib}.rs`,
  `crates/sekisho-store/src/{oauth_state,sessions}.rs`
- Test: `crates/sekisho-auth/tests/mcp_sign_in.rs` (new),
  `crates/sekisho-store/tests/sign_in_state.rs`
- Docs: `docs/mcp.md`, `docs/people-and-sign-in.md`

**Interfaces:**
- Consumes: `Client::needs_resource`, `parse_mcp_resource`.
- Produces: `GET` and `POST /oauth/consent/{id}`, and tokens whose `aud`
  is the session's `resource`. Task 8 fills in the page's servers through
  this trait, which by default lists none:

  ```rust
  #[async_trait]
  pub trait ConsentServers: Send + Sync {
      async fn list(&self, user: Uuid, env: &EnvName) -> Result<Vec<ConsentServer>, StoreError>;
  }
  pub struct ConsentServer { pub label: String, pub connected: bool,
      /// What Sekisho will ask this server for.
      pub scopes: Vec<String>, pub connect_url: Option<String> }
  ```

Rules (D252, D254):
- Every client but the CLI sends one `resource` at the authorization
  endpoint: a valid MCP resource of this install, whether or not that
  environment exists. A missing or wrong one answers `invalid_target`
  (RFC 8707). At the token endpoint it may be left out, but it can't
  change. The CLI can't ask for one.
- **The order, as MCP requires and Obot does:** sign in at Dex, approve
  the client, connect accounts (optional), then get the code. No code
  exists before the last step, and no connect link or connect cookie
  before approval. The server list comes only after approval, on
  `GET /oauth/consent/{id}/connect`. **Continue** there issues the code.
  An environment with nothing to connect skips that page.
- The approval page always shows the client's name, **the host of the
  redirect URI**, the environment and the person's email. For CIMD it
  also shows the document's host, and says Sekisho can't check the name.
  **A client whose redirects are all local gets a warning:** any program
  on this computer can claim to be it, so only approve a sign-in you
  started. The connect page shows **the exact scopes** Sekisho will ask
  each server for, or says the server chooses them. A person without
  access sees the same refusal as for an unknown environment.
- Both pages are bound to their browser by a cookie and a form token. They
  have `frame-ancestors 'none'` and last 10 minutes. The cookie is
  `HttpOnly` and, over `https`, `__Host-` and `Secure`. It is
  **`SameSite=Lax`, not the device page's `Strict`**. People arrive
  through redirects from Dex and from servers' sign-ins, where browsers
  don't send `Strict` cookies, and MCP requires `Lax`. The form token
  guards every POST. Approval sets `approved_at` once, and Continue
  deletes the row before it makes the code, so neither can be replayed.
  Deny deletes the row and answers `access_denied`.
- Access to the environment is checked again at the code exchange and at
  every refresh. Losing it answers `invalid_grant`.

- [ ] **Step 1:** Write the failing tests:
  - sign-in gives a token with `aud` equal to the resource, and a refresh
    keeps it;
  - no resource, two, another origin's, and one changed at the token
    endpoint each answer `invalid_target`, and none of them issues a
    token;
  - no code exists before Continue, and no connect link or connect cookie
    before approval. A request for the connect page before approval is
    refused;
  - the page shows the redirect host, and the localhost warning when every
    redirect is local but not when one isn't;
  - a second approval, a second Continue, Continue before approval,
    another browser's cookie, a missing form token and an expired page are
    all refused;
  - the cookie's exact attributes over `http` and `https`, `SameSite=Lax`
    among them;
  - losing access between the code and its exchange, and before a
    refresh, answers `invalid_grant`;
  - an unknown environment's page has the same text as one the person
    can't use;
  - the client's name is escaped on the page
    (`<script>` becomes `&lt;script&gt;`);
  - every redirect to the client carries `iss`.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3: Docs.** What people see when a tool signs in, what its
  token can and can't do, and how to end it (`sekisho logout` doesn't;
  the tool's own sign-out and an admin can). Check these against the
  code.
- [ ] **Step 4:** Ask, then commit:
  `feat(auth): a consent page for MCP clients, tokens for one environment`

