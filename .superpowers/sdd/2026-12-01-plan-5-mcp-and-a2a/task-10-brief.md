### Task 10: `extAuthz` for MCP routes

**Files:**
- Modify: `crates/sekisho-hooks/src/{authz,cache}.rs`,
  `crates/sekisho-store/src/keys.rs` (`AuthSnapshot`),
  `crates/sekisho-server/src/main.rs`
- Test: `crates/sekisho-hooks/tests/{authz,cache}.rs`
- Docs: `docs/gateway.md`

**Interfaces:**
- Consumes: `RouteKind`, `Accept`, `EnvServer`, `ConnectionKey`,
  `subject_token::issue`.
- Produces: `HooksState.mcp: McpAuthz { subject_key: SubjectKey,
  gateway_url: String }`, and on success these headers:
  `x-sekisho-subject`, `x-sekisho-mcp` (the target names this caller can
  use now, sorted and comma-separated, possibly empty), `x-sekisho-person`,
  `x-sekisho-key` and `x-sekisho-env`.

`decide` now branches on `RouteKind::of(path)`. Model routes don't change.
For an MCP route:
- The methods are POST, GET and DELETE, and anything else gets 404
  `not_found` after sign-in.
- **`Origin` (D282),** which MCP requires servers to check. If one is sent
  and isn't exactly `SEKISHO_GATEWAY_URL`'s origin, the answer is 403
  `bad_origin`, before any other check. Most tools send none. Task 11
  adds `origin` to `includeRequestHeaders` on MCP routes **and on the
  `llm:` block**, which handles unknown environments. Otherwise a bad
  origin would get 403 for a known environment and 401 for an unknown
  one. Only MCP paths are checked.
- The order is credential, the key's environment and state, then access.
  There is no model or budget check. `Accept::Resource` is used with
  this environment's resource, so the CLI's tokens get 401 (D252).
- **Every 401 carries** `WWW-Authenticate: Bearer
  resource_metadata="<resource_metadata_url>"`, built from the path
  alone, plus `error="invalid_token"` when a token was sent. The body is
  Sekisho's usual JSON. Nothing about this answer reads the cache, so
  known and unknown environments get the same one.
- A server is listed when its sign-in is `None`, or when the caller has a
  `connected` connection for exactly its key (person, entry, URL and cap).
  A key needs `personal_connections` for the second case.
- An A2A route answers 404 until Task 13.

The cache loads `env_servers` and `connected_keys` with each snapshot, and
reloads on `Catalog`, `McpServers` and `McpConnections`.

- [ ] **Step 1:** Write the failing tests:
  - no credential: known and unknown environments get byte-identical
    answers, and the model routes' 401 doesn't change;
  - the MCP token works for its own environment and gets 401 on another
    environment's MCP route. A `sekisho token` gets 401 on both. A key
    works only on its own;
  - `x-sekisho-mcp` for each case: no sign-in, connected, not connected,
    `needs_sign_in`, another cap, another URL, quarantined, `Unknown`, a
    key with and without `personal_connections`, and no servers at all
    (an empty header, not a missing one);
  - `Origin`: none, the gateway's, another host, another port or scheme,
    `null`, two, and a bad one with and without a valid token. Known and
    unknown environments answer alike. Model routes don't change;
  - an exhausted budget doesn't refuse an MCP call;
  - the subject token verifies and names the caller. A client's own
    `x-sekisho-*` headers change nothing;
  - the cache picks up a connection, a disconnection and a quarantine.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3: Docs.** The MCP route's answers, with each status and
  reason.
- [ ] **Step 4:** Ask, then commit:
  `feat(hooks): check MCP requests and say which servers a person can use`

