# MCP delivery per coding tool (plan 5, Task 16 research)

Date: 2026-12-11. Read only: no tool, ACH or Obot code was run. Sources are
the installed packages in the local image `sekisho-e2e-tools:dev` (extracted
to WSL `~/sekisho-tools-pkgs/node_modules`), a sparse Codex clone at tag
`rust-v0.169.0` (`d32063f9`) in the session scratchpad, and official docs
where named. Native binaries were read with `strings` (Claude Code,
OpenCode), `strings -el` (Kilo stores its JS as UTF-16LE), and for Copilot
the gzip'd npm tarball embedded in the binary (member at offset 109116290)
plus its `schemas/api.schema.json`, `changelog.json` and `strings` of
`prebuilds/linux-x64/runtime.node` (the MCP runtime is Rust there).
Minified identifiers are quoted only to help find the spot again.

Requirement checked throughout: the stdio entry must get SEKISHO_URL,
SEKISHO_KEY, SEKISHO_RUN_URL, SEKISHO_RUN_KEY, SEKISHO_CONFIG_DIR and, on
Linux, DBUS_SESSION_BUS_ADDRESS and XDG_RUNTIME_DIR; none written by value;
an unset one must be absent, not "".

## Part A: rule 7 (ACH and Obot)

### ACH, `C:\Users\arind\Projects\ach` at `a9d0384` (v1.3.29, 2026-12-10)

Fetched; 0 behind, nothing pulled.

- Tools: Claude Code, Codex, OpenCode, Pi, Antigravity.
- Writes remote entries only; no stdio bridge, no OAuth client ID ever.
  - Claude Code `.mcp.json`: `{type:"http", url, headers}` (`internal/cli/adapter/claudecode.go:136-167`).
  - Codex: `[mcp_servers.<id>] url` + `http_headers` (a generic `headers` table is ignored by Codex) (`codex.go:135-145, 204-226`).
  - OpenCode `type:"remote"`; Pi `url`; Antigravity `serverUrl` (`mcpservers.go`).
- Credentials in files: `HeadersWithCredential` (`internal/cli/adapter/adapter.go:276-300`) writes the
  key as header `x-ach-key` plus `x-ach-environment`. With a personal sign-in (the "OAuth hydrate")
  the credential is empty, no header is written, and the tool runs its own OAuth. The code comment
  and `docs/using/sign-in-to-an-mcp-server.md` say a credential header turns off Claude Code's own
  sign-in: "Do not add a header, a key or an OAuth setting to an MCP entry".
- Choosing own sign-in versus something else: by credential type (personal profile versus key), not by
  environment. No SSH_CONNECTION / SSH_TTY / CI detection anywhere in the source.
- Over SSH the docs say: paste the callback URL where the tool offers it, else `ssh -L` the callback port.
- Connections CLI: `ach-cli mcp list|search|describe|call|login` (`cmd/ach-cli/cmd/mcp.go`).
  - `list -o json` → `{servers:[{name,description,tools}], errors:[{server,error,reason}]}`; servers
    that need sign-in are counted on stderr ("N servers skipped, sign-in needed").
  - `mcp login <server>` (alias `auth`, `mcp_login.go`): `--device` (device flow, carries `resource`)
    and `--no-browser` (paste the final loopback URL, hidden input).
  - Unknown/unavailable server: "MCP server %q is unavailable to the active credential". A raw key is
    refused: "ask the key owner to run ach-cli mcp login %s with their personal profile".
  - Nothing to disconnect: no logout, no connections list, no such route in `internal/platformapi`.
- What went wrong (CHANGELOG):
  - line 47: DCR `client_id`s forgotten after 90 days or a Valkey loss ("unknown client_id") broke
    Claude Code and Codex, which cache the client; ACH now stores no registered client;
  - line 192: a browser already signed in as another account silently completed sign-in;
  - lines 107, 114: refresh-token losses ended every MCP login.

### Obot, `C:\Users\arind\Projects\obot` at `93411b823` (2026-12-10)

Fetched; 0 behind, nothing pulled.

- Writes no tool config files. The UI shows copy-paste snippets
  (`ui/user/src/lib/services/user/mcp.ts:1160-1185`): `claude mcp add --transport http <id> <url>`,
  `codex mcp add <id> --url <url>`, Cursor/VS Code links `{type:"http",url}`; client list in
  `constants.ts` (Claude, Codex, Cursor, VS Code, OpenClaw, OpenCode, Hermes, Goose, Zed, Windsurf).
  No headers, client ID or token in any snippet: every client does OAuth to Obot (DCR or CIMD,
  `authorize.go:801`).
- `obot setup --clients claude-code|agents` (`pkg/cli/setup.go`) installs skills only.
- No stdio bridge; no SSH/CI detection (only `--non-interactive` / `OBOT_NON_INTERACTIVE`).
- CLI: `obot mcp search [--json]`; `obot mcp login <attempt URL>`
  (ADR `adr/2026-10-09-http-localhost-mcp-login.md`: a temporary localhost listener for upstreams that
  insist on a localhost callback; CLI and browser must be on the same machine; attempts expire in
  10 min; the CLI stores no tokens).
- Connections API (`pkg/api/router/router.go:229-232`, handlers `pkg/api/handlers/mcp.go:1220-1330`):
  `GET /api/vmcps/{id}/oauth-status` → `{authenticatedComponents:[ids]}`;
  `DELETE /api/vmcps/{id}/oauth`; `DELETE /api/vmcps/{id}/components/{component_id}/oauth`
  (per-component disconnect, deletes all tokens under the connect ID).
- ADRs worth reading: `2026-10-27-deferred-upstream-oauth.md` (upstream 401 surfaced as 403
  `insufficient_scope` with an opaque `obot:upstream:` scope, issue #8384);
  `2026-10-29-upstream-oauth-grant-identity.md` (tokens keyed by exact URL);
  `2026-10-27-mcp-attribution-headers.md` (opt-in `injectObotHeaders`, client-supplied ones stripped);
  `2026-12-08-composite-component-connections-and-catalogs.md`.

### Where they have nothing

- Neither writes an OAuth client ID, neither has a local stdio bridge, neither detects SSH or CI.
- ACH has no disconnect and no connections list; Obot has no CLI for connections (API only) and no
  headless connect (browser on the same machine).

## Part B: per tool at the pinned versions

### Claude Code 2.1.325 (strings of the native binary)

- Files: project `.mcp.json`; global `mcpServers` in `~/.claude.json` (Sekisho `docs/cli.md`).
- Remote: `{type:"http"|"streamable-http"(→http)|"sse", url, headers?, headersHelper?, oauth?:{clientId,
  callbackPort, authServerMetadataUrl (https only), scopes, xaa}, timeout}`.
- Client ID: `oauth.clientId` → "Using pre-configured" client, no DCR. But a client stored from an
  earlier DCR with a matching redirect is used first (`resolveClientInformation`). CIMD is supported
  (`clientMetadataUrl` when the AS advertises `client_id_metadata_document_supported`).
  `redirectUriOnly` contexts (remote control) refuse servers that set `oauth.clientId`.
- Redirect `http://localhost:<port>/callback`, port from `callbackPort` or random.
- Headers: `headers`; `${VAR}` expanded in url, headers, headersHelper. The token-store key is
  `name|sha256({type,url,headers})[:16]`, so changing url or headers loses stored tokens.
  A configured `Authorization` header likely disables OAuth (unconfirmed; ACH's docs say any
  credential header does).
- Stdio env: `{...baseEnv, CLAUDE_PROJECT_DIR, CLAUDE_CODE_SESSION_ID, CLAUDECODE:"1", ...entry.env}`;
  baseEnv is the whole environment unless `CLAUDE_CODE_MCP_ALLOWLIST_ENV` is truthy (then an
  allowlist). Expansion: unset `${X}` with no default stays literal and is reported as a missing
  variable (warning/error); `${X:-}` gives "".
- So: write no `env`; the whole environment, including SEKISHO_* when set, reaches the server and an
  unset one is absent. (If `CLAUDE_CODE_MCP_ALLOWLIST_ENV` is set, SEKISHO_* are dropped: unconfirmed
  which names the allowlist holds.)

### Codex 0.169.0 (`codex` tag `rust-v0.169.0`, `d32063f9`)

- Files: `.codex/config.toml` (trusted projects) and `~/.codex/config.toml`.
- Remote: `[mcp_servers.<n>] url = ...`; no `type` key (`config/src/mcp_types.rs:395-460`).
- Client ID: `[mcp_servers.<n>.oauth] client_id, client_secret, token_endpoint_auth_method, callback_url,
  callback_port, authorization_server_issuer` (`mcp_types.rs:~161-195`). Order: pre-registered client,
  then CIMD (if advertised, loopback, and `none` auth supported), then DCR
  (`rmcp-client/src/oauth_client_registration.rs:~50-105`).
- Redirect `http://127.0.0.1:<ephemeral>/callback/<id>`, id = base64url(sha256(MCP URL)[..9]); plain
  `/callback` only when the AS advertises `authorization_response_iss_parameter_supported`
  (`rmcp-client/src/oauth_callback.rs:52-88`; `perform_oauth_login.rs:560-660`). Global
  `mcp_oauth_callback_port` / `mcp_oauth_callback_url` (`config_toml.rs:314-322`).
- Headers: `http_headers` (literal), `env_http_headers` (header ← variable name),
  `bearer_token_env_var`, `http_headers_helper`; inline `bearer_token` is rejected.
- Stdio env: cleared (`utils/pty/src/child_command.rs:101`), then DEFAULT_ENV_VARS (Unix: HOME LOGNAME
  PATH SHELL USER __CF_USER_TEXT_ENCODING LANG LC_ALL TERM TMPDIR TZ) + names in `env_vars` + CA vars +
  literal `env`, minus NON_INHERITABLE (`rmcp-client/src/utils.rs:16-59`;
  `protocol/src/shell_environment.rs:15-22`). `env_vars` entries are a name or `{name, source}`
  (`mcp_types.rs:101-140`) and use `env::var_os` filter_map: unset → absent.
- So: `env_vars = ["SEKISHO_URL", ..., "DBUS_SESSION_BUS_ADDRESS", "XDG_RUNTIME_DIR"]`. Exactly right.
- CLI: `codex mcp list [--json] | get | add | remove | login [--no-browser] [--scopes] | logout`
  (`cli/src/mcp_cmd.rs`).

### Gemini CLI 0.68.0 (`bundle/chunk-RCB6BI5H.js`, `chunk-AAYJUGGU.js`)

- Files: `.gemini/settings.json`, `~/.gemini/settings.json`.
- Remote: `{url, type:"http"}` (`httpUrl` deprecated) or `{url}` / `type:"sse"`; `headers`.
- Client ID: `oauth:{enabled, clientId, clientSecret, authorizationUrl, tokenUrl, scopes, redirectUri,
  allowPrivateNetwork}`; `clientId` skips DCR; no CIMD found. Redirect
  `http://localhost:<random>/oauth/callback` (or `redirectUri` / `OAUTH_CALLBACK_PORT`).
  Requires `iss` in the callback when the issuer is known
  (`requireIssInResponse = authorizationResponseIssParameterSupported ?? Boolean(issuer)`,
  docs `bundle/docs/tools/mcp-server.md:329-397`). Tokens `~/.gemini/mcp-oauth-tokens.json`.
- Stdio env (around line 373666): needs a trusted folder; base env =
  `sanitizeEnvironment(process.env, {redaction on})` (255848-256005): drops names matching TOKEN,
  SECRET, PASSWORD, KEY, AUTH, CREDENTIAL, PRIVATE, CERT…, values like JWTs/`ghp_`/`sk_live`, and in
  strict mode (GITHUB_SHA set) everything not always-allowed. Names in
  `security.environmentVariableRedaction.allowed` pass after the value-pattern check and before the
  name check. SEKISHO_KEY and SEKISHO_RUN_KEY match "KEY": dropped by default.
- `env` values: `${X}` unset stays literal at settings load (`resolveEnvVarsInString`,
  chunk-AAYJUGGU.js:37236), then becomes "" at spawn (dotenv-expand, 240048-240100); docs line 203
  say it "resolves to an empty string". So an `env` reference violates the requirement.
- So: list the names in `security.environmentVariableRedaction.allowed` and write no `env`. Caveats:
  a value matching a secret pattern (a JWT) is still redacted (unconfirmed whether `allowed` overrides
  the value check: it is reached after it); whether the project settings file may set `allowed` is
  unconfirmed.

### Qwen Code 0.27.3 (`chunks/chunk-ARONLIV5.js`, `chunk-C6KSOOGV.js`, `chunk-QL74SOQ5.js`)

- Files: `.qwen/settings.json`, `~/.qwen/settings.json`.
- Remote: `httpUrl` = streamable HTTP; `url` = SSE; `headers`. `oauth.enabled` or a stored token adds
  `Authorization: Bearer`.
- Client ID: `oauth.clientId` skips DCR; no CIMD; DCR client_name "Qwen Code MCP Client".
  Redirect fixed: listener always binds 127.0.0.1:7777, redirect `http://localhost:7777/oauth/callback`
  even when `redirectUri` is set (`OAUTH_REDIRECT_PORT=7777`). Two sign-ins at once collide; over SSH
  the user must forward 7777.
- Stdio env: `{...sanitizeChildEnv(process.env), ...entry.env}`; removes only QWEN_SERVER_TOKEN,
  QWEN_DAEMON_TOKEN, QWEN_CODE_EXTERNAL_TOOL_GUARD_TOKEN, QWEN_MANAGED_RUNTIME_BROKER_TOKEN,
  PRIVATE_ACP_CAPABILITY_ENV. An unset `$X` reference stays literal ("$X" reaches the server).
- So: write no `env`; inherit.

### OpenCode 1.19.5 (strings of `opencode-linux-x64/bin/opencode`)

- Files: `.opencode/opencode.json` (or `opencode.json`), `~/.config/opencode/opencode.json`.
- Remote: `{type:"remote", url, enabled?, headers?, oauth?: McpOAuthConfig | false, timeout?}`;
  `oauth:false` "disable[s] OAuth auto-detection".
- Client ID: `oauth:{clientId, clientSecret, scope, callbackPort, redirectUri}`; "If not provided,
  dynamic client registration (RFC 7591) will be attempted." The provider class sets no
  `clientMetadataUrl`, so no CIMD. Redirect default `http://127.0.0.1:19876/mcp/oauth/callback`
  (fixed port 19876 unless `callbackPort`/`redirectUri`). DCR client_name "OpenCode".
- Stdio: `{type:"local", command:[...], cwd?, environment?, enabled?, timeout?}`; spawned with
  `env:{...process.env, ...entry.environment}` (`MCP.connectLocal`): whole environment.
- `{env:X}` is text substitution over the whole config file, `(env[X] ?? process.env[X]) || ""`:
  unset → "". Allowed in project files (no refusal string found).
- So: write no `environment`; inherit.

### Kilo CLI 7.8.28 (`strings -el` of `cli-linux-x64/bin/kilo`)

- Files: `.kilo/...` (project), `~/.config/kilo/kilo.json`.
- Remote: same schema as OpenCode (`McpRemoteConfig`: `type:"remote"`, `url`, `enabled`, `headers`,
  `oauth: McpOAuthConfig | false`, `timeout`).
- Client ID: same `McpOAuthConfig` fields and default redirect
  `http://127.0.0.1:19876/mcp/oauth/callback`. Unlike OpenCode, CIMD is used
  (`https://kilo.ai/docs/oauth/kilo/client.json`) when no clientId/clientSecret is set and the redirect
  is the default; otherwise DCR.
- Stdio: `{type:"local", command, environment | env (alias), enabled, timeout}`; spawned with
  `env: f({...entry.environment})` where f = `{...process.env, ...extra}` filtered to strings, minus
  KILO_SERVER_PASSWORD, KILO_SERVER_USERNAME, KILO_BROWSER_BROKER_URL/TOKEN, KILO_CONFIG,
  KILO_CONFIG_CONTENT, KILO_CONFIG_DIR. Whole environment otherwise.
- `{env:X}` in an untrusted (project) config throws "environment references are not allowed in
  project config"; in a trusted one unset → "" (plus a blocklist check "blocked environment
  reference").
- So: write no `environment`; inherit.

### GitHub Copilot CLI 1.0.112 (embedded package `schemas/api.schema.json`, `changelog.json`; docs)

- Files: `~/.copilot/mcp-config.json`; project `.mcp.json` in any directory from cwd up to the repo
  root, and `.github/mcp.json` (`.mcp.json` wins in the same directory). Doc:
  https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers .
  `-p` mode loads workspace MCP only with `GITHUB_COPILOT_PROMPT_MODE_WORKSPACE_MCP` (changelog).
- Remote (`McpServerConfigHttp`, required `url`): `type: "http"|"sse"` (default http), `url`, `headers`,
  `headersRefreshTtlMs`, `tools`, `oauthClientId`, `oauthPublicClient`, `oauthScopes` (needs
  `oauthClientId`), `oauthGrantType: authorization_code|client_credentials`, `auth: true |
  {redirectPort,...}` ("Fixed callback port. A busy port fails without fallback"). Legacy
  `oauth.clientId` / `oauth.callbackPort` are migrated (changelog).
- Client ID: `oauthClientId` pins a pre-registered client instead of DCR; CIMD supported ("Add Client
  ID Metadata Document (CIMD) support"); device code (RFC 8628) "as a fallback for MCP OAuth in
  headless and CI environments" (changelog). Redirect path: `http://127.0.0.1:<port>/...` seen; exact
  path unconfirmed.
- Stdio (`McpServerConfigStdio`): `type:"stdio"|"local"`, `command`, `args`, `cwd`, `env`, `tools`.
  The server does not inherit the whole environment: "a small set of platform-specific environment
  variables are automatically inherited" plus PATH (docs). Changelog: "Interactive CLI sessions pass
  local MCP server environment values literally; use ${NAME} to reference a host environment
  variable"; "env vars referenced in command, args, or cwd fields are automatically included".
- So SEKISHO_* need `env: {"SEKISHO_URL": "${SEKISHO_URL}", ...}`. What an unset `${NAME}` becomes is
  unconfirmed (no resolver message found in `runtime.node`); `${NAME:-}` (which Sekisho's adapter
  writes today) would give "" if the default syntax is supported, which breaks the requirement.
  Also unconfirmed: whether DBUS_SESSION_BUS_ADDRESS / XDG_RUNTIME_DIR are in the inherited set
  (both strings appear in the runtime only in its own D-Bus client).

### Pi 1.5.2 (`@earendil-works/pi-coding-agent` `docs/mcp.md`; `dist/extensions/mcp/runtime.js`;
`node_modules/@earendil-works/pi-mcp/dist/transports/stdio.js`)

- Files: `~/.pi/agent/mcp.json`; `.pi/mcp.json` only in trusted projects.
- Remote: `{url, type?: "http"|"streamable-http", headers?, oauth?}`; `sse` rejected.
- Client ID: `oauth:{clientId, clientSecret, callbackPort, callbackUrl, clientName, clientRegistration:
  auto|dcr|cimd, authServerMetadataUrl, scope}`; default CIMD (pi.dev) then DCR. Redirect
  `http://127.0.0.1:<port>/callback`. OAuth applies only without an `Authorization` header. Tokens in
  `~/.pi/agent/mcp-auth.json`, keyed by name + URL. Over SSH: paste the redirected URL into the
  sign-in screen (docs). `pi mcp login|logout|list`.
- Stdio: `{command, args, env, cwd}`; spawned with `{...process.env, ...entry.env}` unless
  `inheritEnv === false` (stdio.js:81): whole environment. `env` values go through
  `resolveConfigValueOrThrow` (runtime.js:62-65, `core/resolve-config-value.js`): an unset or empty
  `${X}` makes the server fail to start ("Failed to resolve ... from environment variable: X").
- So: write no `env`; inherit.

## Table

| Tool | Remote shape | Client ID field (instead of DCR/CIMD?) | Headers | Stdio env inheritance | By-name, no value | Unset reference becomes |
|---|---|---|---|---|---|---|
| Claude Code 2.1.325 | `{type:"http",url}` | `oauth.clientId`; yes, but a stored DCR client wins; CIMD supported | `headers` | whole env (allowlist if `CLAUDE_CODE_MCP_ALLOWLIST_ENV`) | write nothing (inherit) | `${X}` literal + warning; `${X:-}` "" |
| Codex 0.169.0 | `url` (no type) | `oauth.client_id`; yes, then CIMD, then DCR (`mcp_types.rs:~161`) | `http_headers`, `env_http_headers` | cleared; defaults + `env_vars` (`utils.rs:16-59`) | `env_vars = [names]` | absent (correct) |
| Gemini 0.68.0 | `{url,type:"http"}` | `oauth.clientId`; yes; no CIMD | `headers` | whole env, redacted by name/value | `security.environmentVariableRedaction.allowed` | `env` ref → "" (docs:203) |
| Qwen 0.27.3 | `{httpUrl}` | `oauth.clientId`; yes; no CIMD | `headers` | whole env minus 5 Qwen tokens | write nothing | `$X` literal |
| OpenCode 1.19.5 | `{type:"remote",url}` | `oauth.clientId`; yes; no CIMD | `headers` | whole env | write nothing | `{env:X}` → "" |
| Kilo 7.8.28 | `{type:"remote",url}` | `oauth.clientId`; yes; CIMD (kilo.ai) when unset | `headers` | whole env minus KILO_* (incl. KILO_CONFIG_DIR) | write nothing | `{env:X}` "" (global); project file refused |
| Copilot 1.0.112 | `{type:"http",url}` | `oauthClientId` (+`oauthPublicClient`); yes; CIMD and device code | `headers` | small platform set + PATH (docs) | `env:{X:"${X}"}` | unconfirmed |
| Pi 1.5.2 | `{url}` | `oauth.clientId`; yes (`clientRegistration`); CIMD default | `headers` | whole env (`stdio.js:81`) | write nothing | server fails to start |

## Sign-in blockers (point 5)

- Codex: redirect path `/callback/<sha-id>` on a random port unless the AS advertises
  `authorization_response_iss_parameter_supported`; a pre-registered client at Sekisho must accept any
  loopback port (RFC 8252) and that path, or Sekisho should advertise RFC 9207 and send `iss`.
- Gemini: requires `iss` in the authorization response when the issuer is known.
- Qwen: fixed 127.0.0.1:7777 listener; port clash or SSH blocks it.
- OpenCode/Kilo: fixed default port 19876; `oauth:false` turns OAuth off entirely.
- Copilot: `auth.redirectPort` busy → fails without fallback; device code fallback when headless.
- Claude Code: a cached DCR client is preferred over `oauth.clientId`; changing headers or url
  orphans stored tokens; `oauth.clientId` refused in remote-control contexts.
- Any tool: a credential/`Authorization` header suppresses its OAuth (Pi documented; Claude Code per
  ACH, unconfirmed in binary).
- No tool ties port-forwarding guidance to SSH detection; Codex (`--no-browser`), Pi (paste URL), and
  Copilot (device code) have built-in headless paths. Claude Code, Gemini, Qwen, OpenCode, Kilo:
  none found (unconfirmed for Claude Code's paste prompt).
