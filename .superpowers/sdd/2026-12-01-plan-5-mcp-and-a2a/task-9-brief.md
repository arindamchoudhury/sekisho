### Task 9: Subject tokens, the exchange and the services listener

**Files:**
- Create: `crates/sekisho-core/src/subject_token.rs`,
  `crates/sekisho-mcp/src/{exchange,services}.rs`
- Modify: `crates/sekisho-store/src/install.rs`,
  `crates/sekisho-gateway/src/snapshot.rs` (`HookTargets.services`),
  `crates/sekisho-server/src/{config,main,app}.rs`,
  `e2e/docker-compose.yml`
- Test: those modules, `crates/sekisho-mcp/tests/exchange.rs`
- Docs: `docs/running.md`

**Interfaces:**
- Produces:

  ```rust
  // sekisho_core::subject_token: HS256, typ "sekisho-subject+jwt", aud "sekisho-services"
  pub const SUBJECT_LIFETIME: Duration = Duration::seconds(60);
  pub struct Subject { pub user: Uuid, pub credential: SubjectCredential, pub env: EnvName }
  pub enum SubjectCredential { Session(Uuid), Key { id: EnvKeyId, personal_connections: bool } }
  pub struct SubjectKey(/* 32 bytes, no Debug */);
  pub fn issue(key: &SubjectKey, s: &Subject, now: OffsetDateTime) -> String;
  pub fn verify(key: &SubjectKey, token: &str, now: OffsetDateTime) -> Option<Subject>;

  // sekisho_store::install: made once, sealed
  pub async fn gateway_secrets(&self, b: &SecretBox) -> Result<GatewaySecrets>;
  pub struct GatewaySecrets { pub subject_key: SubjectKey, pub exchange_secret: String }
  ```

- `POST`, `GET` and `DELETE /mcp/{env}`: Sekisho's own MCP server. It
  accepts only a subject token for that environment, and has no tools
  until Task 14, so Task 11's routes have a target. It always offers
  `tools.listChanged`. agentgateway passes that on only when a server
  offers it, and tools ignore Task 15b's notifications without it. It is
  stateless, so its GET and DELETE answer 405. With several targets,
  agentgateway skips a GET's 405. With one, `failOpen` keeps the client's
  stream open.
- Settings: `SEKISHO_SERVICES_LISTEN` (default `0.0.0.0:9082`) and
  `SEKISHO_SERVICES_TARGET` (`host:port`, required, as agentgateway
  reaches it). Like the hooks, it is never published.

`POST /oauth/exchange` (RFC 8693, D255):
- The client authenticates with Basic `sekisho-gateway:<exchange_secret>`,
  compared in constant time; otherwise 401. A Sekisho access token or a
  key is never accepted as the subject, so no one can use this endpoint
  to take their own upstream tokens out.
- The audience is `urn:sekisho:mcp:<env>:<target>`. The environment must
  be the subject's, and the target must be one of its current,
  unquarantined servers.
- **The exchange is bound to the server's URL (D292):** the `resource` is
  the URL the gateway will call. Exactly one
  is required, and it must equal that server's current `EnvServer.url`
  byte for byte. Otherwise the answer is `invalid_target`, and a warning
  names the environment and target (never a token), since it means a
  gateway is on an old config. The connection is then looked up by that
  URL, so a token is only ever issued for the URL it will be sent to.
- The credential is checked again as `extAuthz` does: an active key or a
  live session, and access to the environment. A key needs
  `personal_connections`, read from the store rather than the token.
- Success answers a bearer `access_token` with `expires_in` and
  `Cache-Control: no-store`. A personal header's value comes back the
  same way. Failures are RFC 6749 errors: `invalid_grant` for
  `not_connected`, `needs_sign_in` or a refused caller,
  `invalid_target` for a wrong audience, and 503 for `Unavailable`.

- [ ] **Step 1:** Write the failing tests:
  - subject tokens: valid, expired, tampered with, another key's, and a
    session token presented as one. The token never holds an upstream
    token;
  - the exchange: each rule has a refusal, including another
    environment's target, a quarantined or removed server, a session that
    ended a moment ago, a revoked key, and a key without
    `personal_connections` whatever its subject token says;
  - **a gateway on an old config (D292, Review Focus 6):** connect at
    U1; apply an update moving the server to U2 and connect there. An
    exchange naming U1 gets `invalid_target`, and one naming U2 gets the
    U2 token. Then remove `foo@a` and add `foo@b`, so target `foo` names
    another entry: an exchange with `foo@a`'s URL gets `invalid_target`.
    No `resource`, two, and one differing by a trailing slash or case are
    refused too;
  - no answer or log line holds a token or a secret (checked with a
    `tracing` subscriber that records them);
  - two replicas share the secrets, and they are sealed in the table;
  - the MCP server offers `tools.listChanged`, lists no tools on either
    protocol, answers 405 to GET and DELETE, and refuses a
    missing, expired or other environment's subject token;
  - settings: a missing or malformed target names its variable.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3: Docs.** The listener, both settings, and that its port
  must be reachable only from agentgateway. The gateway's two secrets
  can't be rotated yet (plan 8, with D147's data keys).
- [ ] **Step 4:** Ask, then commit:
  `feat(mcp): a private token exchange for the gateway`

