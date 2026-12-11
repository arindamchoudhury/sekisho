### Task 7: Connections in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0017_mcp_connections.sql`,
  `crates/sekisho-store/src/mcp/{mod,names,servers,connections,links}.rs`
- Modify: `crates/sekisho-store/src/{lib,notify,offboarding,users,install,keys}.rs`
- Test: `crates/sekisho-store/tests/mcp.rs` (new)
- Docs: none. Nothing uses the tables until Task 8.

**Interfaces:**
- Produces:

  ```rust
  /// One remote server of an environment, as the gateway and the hook see it.
  pub struct EnvServer {
      pub target: String,            // its name on the endpoint
      pub entry: EntryKey, pub entry_id: Uuid,
      pub url: String,
      pub cap: ScopeCap,
      pub tools: Option<Vec<String>>,
      pub fixed_headers: Vec<(String, String)>,
      pub sign_in: ServerSignIn,
  }
  pub enum ServerSignIn {
      Unknown, None, OAuth,
      PersonalHeader { name: String, prefix: Option<String> },
      Unsupported(String), // why, shown to admins
  }
  /// `None` is uncapped; `Some(vec![])` lets nobody connect. Sorted, unique.
  pub struct ScopeCap(pub Option<Vec<String>>);
  pub fn effective_cap(entry: Option<&[String]>, env: Option<&[String]>) -> ScopeCap;
  pub struct ConnectionKey { pub user: Uuid, pub entry: Uuid, pub url: String, pub cap: ScopeCap }

  impl Store {
      pub async fn env_servers(&self, envs: &[Uuid]) -> Result<HashMap<Uuid, Vec<EnvServer>>>;
      pub async fn save_connection(&self, b: &SecretBox, k: &ConnectionKey, c: NewConnection) -> Result<()>;
      pub async fn lock_connection(&self, k: &ConnectionKey) -> Result<Option<ConnectionLock>>;
      pub async fn connections(&self, user: Uuid) -> Result<Vec<ConnectionInfo>>; // no tokens
      pub async fn disconnect(&self, user: Uuid, id: Uuid) -> Result<Option<Disconnected>>;
      pub async fn connected_keys(&self) -> Result<Vec<ConnectionKey>>; // for the auth cache
  }
  pub struct NewConnection { pub access: Secret, pub refresh: Option<Secret>,
      pub expires_at: Option<OffsetDateTime>, pub scopes: Vec<String>,
      /// What issued the tokens; `None` for a personal header.
      pub issued_by: Option<IssuedBy> }
  pub struct IssuedBy { pub client: Uuid, pub issuer: String, pub token_endpoint: Url,
      pub revocation_endpoint: Option<Url> }
  /// The row, locked; dropping it changes nothing (as `RefreshLock` in plan 2).
  impl ConnectionLock {
      pub fn tokens(&self, b: &SecretBox) -> Result<NewConnection>;
      pub async fn replace(self, b: &SecretBox, c: NewConnection) -> Result<()>;
      pub async fn needs_sign_in(self, wanted: Option<Vec<String>>) -> Result<()>;
  }
  pub struct ConnectionInfo { pub id: Uuid, pub entry: EntryKey, pub url: String,
      pub cap: ScopeCap, pub needs_sign_in: bool, pub scopes: Vec<String>,
      pub wanted_scopes: Vec<String>, pub updated_at: OffsetDateTime }
  /// What to revoke at the server, now deleted here.
  pub struct Disconnected { pub issued_by: Option<IssuedBy>, pub tokens: Vec<Secret> }
  ```

  `Secret` is a new type, `sekisho_core::secret::Secret(String)`, with
  `expose(&self) -> &str` and a `Debug` that shows nothing. The `secrecy`
  crate isn't in `Cargo.lock`, and this doesn't need it.

- `ChangeKind` gains `McpServers` (sign-in modes and admins' OAuth
  clients, which change the gateway config) and `McpConnections` (people's
  connections, which don't).
- Migration 0017: `mcp_server_sign_in(entry_id, url, mode, metadata jsonb,
  checked_at, next_check_at)`; `mcp_oauth_clients(entry_id, issuer, kind
  admin|cimd|dynamic, client_id, secret_ciphertext, replaced_at)`;
  `mcp_connections(id, user_id, entry_id, url, cap_sha256, cap text[],
  status connected|needs_sign_in, access_ciphertext, refresh_ciphertext,
  expires_at, scopes, wanted_scopes, oauth_client_id (references
  mcp_oauth_clients), issuer, token_endpoint, revocation_endpoint,
  generation bigint, checked_at (D289, Task 14), created_at, updated_at,
  unique (user_id, entry_id, url, cap_sha256))`;
  `mcp_connect_links(token_sha256, user_id, entry_id, environment_id,
  wanted_scopes, expires_at, used_at)`; `mcp_connect_flows(state_sha256,
  link_sha256, browser_sha256, verifier_ciphertext, issuer, redirect_uri,
  consent_sha256, expires_at)`.

Rules (D257, D260):
- **Target names.** A server's target is its entry name. When two servers
  of an environment share one, or a server is called `sekisho`, it
  becomes `<name>-<source>`. If that still clashes, the config is refused
  for that environment only, with the reason in its status. Sekisho's own
  target is `sekisho`. The order of entries and toolkits never matters.
  `names::targets` is the only place this is worked out.
- **A connection keeps the OAuth client and endpoints that issued it,** and
  refreshes and revokes only with those. Replacing an admin's client sets
  `replaced_at` on the old one. The old one is kept until no connection
  uses it, so no one's refresh breaks. Deleting an admin's client instead
  ends its connections.
- **A sign-in that finishes late can't remove newer access.** Each flow
  stores the connection's `generation` when it starts (0 for none).
  Saving raises it. If the generation has changed and the stored scopes
  include one the new token lacks, the save is refused, the new token is
  revoked and the person starts again.
- A new URL or cap means a new key, so no earlier connection matches.
  Every `apply`, environment save and upgrade deletes connections that no
  current environment can use, in the same transaction, and marks their
  tokens for revocation.
- Disabling, offboarding or a refusal at Dex deletes the person's
  connections and their links. Deleting an entry or a source deletes
  theirs.
- `env_servers` leaves out quarantined, removed and unapplied servers.
- `EnvServer.sign_in` for config headers: every header with a fixed value
  goes to `fixed_headers`. One header a person supplies gives
  `PersonalHeader`, `Authorization` and `X-API-Key` included: the route
  removes the client's copy before the server's is added. Two or more
  give `Unsupported`. So does any header, fixed or personal, named
  `host`, `cookie`, `mcp-*`, `x-sekisho-*` or a hop-by-hop header.

- [ ] **Step 1:** Write the failing tests:
  - target names: no clash, two sources, and an entry called `sekisho`,
    in every listing order;
  - `effective_cap`: none, the entry's, the environment's, their
    intersection, and an empty intersection that stays `Some(vec![])`;
  - **a new URL matches no connection:** save one, apply a revision with
    another URL, and `lock_connection` answers `None` and the row is
    gone; changing it back doesn't bring it back;
  - **replacing an admin's client:** old connections still refresh with
    the old client, new ones use the new client, and the old one goes
    with its last connection;
  - **two sign-ins that finish out of order:** the older one can't remove
    the newer scopes. The same two in order both save;
  - narrowing a cap retires only the wider connection. Another
    environment using the wider cap keeps its own;
  - disabling, offboarding, a refusal at Dex and deleting the source each
    leave no rows;
  - the ciphertexts hold none of the plaintext, and `Debug` shows no
    tokens;
  - a link works once and only until it expires, also when two requests
    use it at once.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3:** Ask, then commit:
  `feat(store): people's MCP connections, per server, URL and scope cap`

