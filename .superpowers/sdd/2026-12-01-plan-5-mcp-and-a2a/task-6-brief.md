### Task 6: New catalog, environment and key fields

**Files:**
- Create: `crates/sekisho-store/migrations/0016_mcp_fields.sql`
- Modify: `crates/sekisho-catalog/src/{model,sekisho_format,environment,check}.rs`,
  `crates/sekisho-store/src/{environments,keys}.rs`,
  `crates/sekisho-server/src/api/{me,keys,environments}.rs`,
  `crates/sekisho-cli/src/commands/keys.rs`
- Test: the catalog format, environment, keys, API and CLI tests beside
  those files
- Docs: `docs/{catalogs,environments-and-keys,api,cli}.md`

**Interfaces:**
- Produces:
  - `McpServerSpec.oauth_scopes: Option<Vec<String>>`, for remote servers
    only. `None` means uncapped. An empty list is refused;
  - `McpServerSpec.sign_in: SignIn` (D278), for remote servers only:
    `auto` (the default), `oauth` or `none`, for a server that works
    without sign-in but also offers it;
  - `McpServerSpec.instructions: ServerInstructions` (D296), for remote
    servers only: `drop` (the default) or `keep`;
  - `A2aAgentSpec.caller_identity: bool`, `false` by default;
  - `McpServerUse.scopes: Option<Vec<String>>` (D271), written
    `{server, tools, scopes}`. Toolkits have no such field;
  - `Delivered.scopes`, the environment's own narrowing only;
  - `EnvKey.personal_connections: bool`, `false` by default.
- Migration 0016: `environment_entries.scopes text[]` and
  `env_keys.personal_connections boolean not null default false`.

The new fields are left out of the stored form when unset
(`skip_serializing_if`), so digests don't change and no entry looks
updated. Both formats refuse a scope that isn't an RFC 6749
`scope-token`, or repeats. `sign_in: none` with `oauth_scopes` is refused. `instructions: keep` on a local server is refused: a tool reads a local server's instructions itself. With both lists set, an environment's scopes
must be a subset of the entry's. If an applied update later drops one,
the cap is what's left, and an empty cap means no one can connect.
`PATCH` can't change `personal_connections`, so a suspicious owner makes
a new key instead of widening one already copied elsewhere.

**Server URLs (D294).** A remote MCP server's `url` with a query, user
info or a fragment is refused by `check_source`, so at sync, by
`sekisho check` and in Git mode, with a message saying agentgateway
would drop the query. An entry already applied with one keeps its row;
Task 11 leaves it out of the config with a warning, and its page says
why.

- [ ] **Step 1:** Write the failing tests:
  - both formats round-trip, and each refusal above has a test with its
    message;
  - **digests don't change:** fixed SHA-256 values for one remote
    `McpServerSpec` and one `A2aAgentSpec`, computed on the commit before
    this task, still match;
  - an environment's scope outside its entry's cap is a 422 on
    `mcp_servers[0].scopes`, and Git mode reports the same;
  - narrowing a server that only a toolkit brings means listing it in the
    environment. The delivered scopes are then the environment's, and the
    tools are still unioned;
  - a key made without the field gets `false`. `true` survives a read
    and shows in `sekisho keys list`. `sekisho keys create
    --personal-connections` sets it;
  - a remote server's URL with `?x=1`, `#f` or `user@` is refused with
    its message, by sync and by `sekisho check`; one with an encoded `?`
    in the path is accepted as a path;
  - `instructions` is `drop` when unset, in both formats (Obot's has no
    such field), and `keep` on a local server is refused with its
    message.
- [ ] **Step 2:** Run them and expect FAIL. Implement and expect PASS.
- [ ] **Step 3: Docs.** Each field, with an example. For
  `personal_connections`, say plainly that anyone with that key acts as
  its owner on their connected servers. In `docs/catalogs.md`, a remote
  server's URL can't have a query, and why; and `instructions: keep`,
  without which a server's instructions never reach a tool.
- [ ] **Step 4:** Ask, then commit:
  `feat(catalog): OAuth scope caps, caller identity, keys that use connections`

