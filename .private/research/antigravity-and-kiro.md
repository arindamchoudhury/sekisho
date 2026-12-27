# Supporting Antigravity and Kiro

Research note, 2026-12-27. Asked by the owner: how should Sekisho support
Google's Antigravity and AWS's Kiro? Section 7 has what the owner decided
(D384); the design is in the release 1 design, section 13 (D385). Nothing here was tried on a real install: section 6 is
what to try first.

Read:

- ACH `16928ae` (v1.5.2), Obot `145ca3fe1` (v0.30.0) and Microsoft APM
  `c4c9fcdd19` (v1.0.2), all fetched 2026-12-27.
- Google's gateway pages (`connect-enterprise-gateway`,
  `deploy-enterprise-gateway`, `configure-mdm` under
  <https://docs.cloud.google.com/gemini/enterprise/docs/ai-developer-tools/>),
  <https://antigravity.google/docs/>, <https://antigravity.google/terms/>.
- Kiro's full docs export (<https://kiro.dev/llms-full.txt>) and issues.

Two Opus passes did the reading, one per tool. Statements marked **[v]**
were then checked again at the source. **[r]** is reported by others, and
**[i]** is our inference.

## 1. The answer

| | Antigravity CLI (`agy`) | Antigravity app, IDE extensions | Kiro (IDE and CLI) |
|---|---|---|---|
| Models through Sekisho | **Yes**, documented | Yes, but machine-wide | **No** |
| Spend caps, model rules, call records | Yes | Only when set up that way | No |
| MCP, skills, subagents, instructions | Yes | Yes, the same files | Yes |
| How | An adapter, plus `sekisho run` | The adapter's files; model routing opt-in | An adapter without models |

- **Antigravity: full support, starting with the CLI.** It fits what
  Sekisho already has.
- **Kiro: MCP and content only**, saying each time that its model use isn't
  governed.
- **Keep the Gemini CLI adapter.** Since 2026-06-18 Gemini CLI serves no
  free, Pro or Ultra accounts, but paid API keys and enterprise licences
  continue **[v]** ([Google's notice](https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/)).
  Our adapter uses a key and a base URL. Latest release: v0.74.1,
  2026-12-17 **[v]**.

Design section 5 had both tools in one row until this note. Its statement
about Kiro still holds.

## 2. Antigravity: model calls

"Enterprise Gateway" mode sends inference to any gateway, with no Google
sign-in **[v]**.

- **Versions [v]:** app 2.15.0, CLI 1.2.15 (also under the VS Code and
  Visual Studio extensions), JetBrains and Zed server 1.3.0. Latest CLI:
  1.6.4 (2026-12-24). Antigravity on the web isn't covered.
- **Settings, highest first [v]:** `admin_settings.json`, then
  `AGY_LLM_GATEWAY_*` variables, then `~/.gemini/config/config.json`.
- **Variables [v]:** `URL` (alone turns the mode on in the app and CLI),
  `API_KEY`, `WIRE_PROTOCOL`, `HEADERS`, `MODELS`, `TIER_FLASH_LITE`,
  `TIER_FLASH`, `TIER_PRO`, and TLS and proxy settings.
- **Plain `http` is accepted on loopback only [v]**, which is what
  `sekisho run` listens on.
- **Protocols [v]:** `genai` (default) posts to
  `/v1beta/models/<id>:streamGenerateContent?alt=sse` and
  `:generateContent`; `openai` posts to `/v1/chat/completions`. Both are
  appended to the URL, so `…/env/<name>/gemini` and `…/env/<name>/openai`
  should land on paths Sekisho already accepts **[i]**.
- **The key is read once, at start.** A credential helper is an open
  request (antigravity-cli#1645) **[v]**. Sekisho's tokens are short-lived,
  so a token written to a file would expire mid-session. The run's proxy
  already solves this.
- **Terms [v]:** forbidden are using Antigravity's own credentials in other
  tools, repurposing it as a raw model proxy, and pooling entitlements. The
  unmodified tool, configured through supported mechanisms, is allowed.
  Gateway mode is such a mechanism **[i, not legal advice]**. Sekisho should
  never proxy a Google subscription.
- **Not sent to the gateway:** MCP calls, web fetches, plugin marketplaces,
  remote agents.

### Known trouble in the tool

All open on 2026-12-27 **[v]**:

| Issue | Effect |
|---|---|
| #2496 | Gives up when the gateway's first byte takes over 60 s, as long thinking can |
| #2795 | Its context summary gets a 400 from Gemini 4 over `genai`, and the conversation sticks |
| #2154 | Its web search gets a 400 from the public Gemini API |
| #2765 | No cached input for Claude over `openai`, so Claude costs more |

## 3. Antigravity: files

`.agents/` in a project, `~/.gemini/config/` globally
(`%USERPROFILE%\.gemini\config\` on Windows) **[v]**. The app, CLI and
extensions share them.

| Content | Where | Watch for |
|---|---|---|
| MCP | `mcp_config.json`, `mcpServers.<name>.serverUrl` | Streamable HTTP or a local command **[v]** |
| Skills | `skills/<name>/SKILL.md` | Each is also a `/name` command |
| Prompts | None; deliver as skills | |
| Subagents | `agents/<name>.md` | An unknown tool name can hang one (ACH); keep name and description |
| Instructions | `rules/*.md` | Without a valid `trigger:` the rule is **silently discarded**; subfolders are ignored; 24,000 bytes each, 20,000 tokens in all **[v]** |
| Plugins | `plugins/<name>/` | |
| Hooks | `hooks.json` | Fail open **[v]**, so never a control |

**MCP sign-in needs a choice of ours.** Antigravity's OAuth returns to
`https://antigravity.google/oauth-callback` **[v]**. Sekisho allows no
`https` redirect host by default (`allowed_redirect_hosts` is empty) **[v]**,
so its own sign-in would be refused until an admin adds the host. Sending
codes through Google's page also puts a third party in the flow. The local
bridge, `sekisho mcp <env>` (D280), avoids both. Use the bridge by default
and leave the tool's own sign-in to admins who allow the host.

**Trust.** An untrusted folder's MCP servers and hooks are blocked in the
app until the person trusts it **[v]**. `use` should say so.

## 4. Kiro

- **No custom model endpoint, in the IDE or the CLI [v].** The docs export
  has no such setting. Kiro Crew, a separate product, takes "your own key
  and base URL", but only for its Strands backend.
- **Requested, not promised [v]:** kirodotdev/Kiro #34 (+93), #695 (+79),
  #8939 (+49), #10636 and #9568 are all open.
- **Don't work around it.** Kiro speaks AWS's own service, so Sekisho would
  have to imitate that or open its TLS. Kiro's terms also forbid
  third-party harnesses that route requests outside its native interfaces
  **[v]**.
- `KIRO_API_KEY` signs in to Kiro; it isn't a provider key.
- Kiro's own admin controls (credit limits per person, model rules) are the
  only spend control we found. Our docs should point there.

`.kiro/` in a project, `~/.kiro/` globally (moved by `KIRO_HOME`), shared
by IDE and CLI:

| Content | Where | Watch for |
|---|---|---|
| MCP | `settings/mcp.json`: `url`, `headers`, `oauth` | `https` except on localhost |
| Skills | `skills/<name>/SKILL.md` | Also slash commands |
| Prompts | Deliver as skills | `prompts/*.md` not documented for the IDE |
| Subagents | `agents/*.md` | See `includeMcpJson`, below |
| Instructions | `steering/*.md` | `inclusion: always`, or `fileMatch` for a path |
| Plugins | Take apart | Powers are per person only |
| Hooks | `hooks/*.json` | Exit code 2 or a `deny` answer blocks **[v]**; a timeout lets the call run, and one bad entry skips the file (Obot) |

- **MCP sign-in** returns to loopback with dynamic registration, which
  Sekisho accepts by default.
- **Subagents** see `mcp.json` servers only with `includeMcpJson: true`
  **[v]**, which gives them every server. To give one agent fewer, list its
  servers in its own file.
- **Registry mode is the trap.** Where a company sets an MCP registry URL,
  only registry servers run, and Kiro CLI V3 skips an entry with its own
  `url` **[v]**. Release 2's MCP Registry endpoint per environment could
  serve these companies, with entries of `{"type": "registry"}`. Kiro takes
  one registry per company while Sekisho's is per environment, so that needs
  design.
- **V2 engine:** gets no new features and ignores standalone hook files.
  Target the IDE and V3.

## 5. What the others do, and where we should differ

| | What it does | For Sekisho |
|---|---|---|
| ACH | Antigravity files at both scopes; **no model routing**; drops commands. No Kiro. Dropped Gemini CLI in the same change, giving no reason | Same paths. Route models too, deliver prompts as skills, keep Gemini CLI |
| Obot | Kiro: inventory, audit and tool-call checks through hooks; delivers nothing. Documents how a person can get around the hooks | Deliver content; enforce MCP at our gateway, not in hooks |
| APM | File targets for both tools. Won't write secrets from the environment into a project's MCP file | Same care: no token in any file |
| LiteLLM | Starts `agy` in gateway mode with the key only in the process **[r]**. Also proxies subscriptions | The first is the shape of `sekisho run`. Not the second |

Neither ACH nor Obot governs what these two tools spend.

## 6. Recommended design

### Antigravity

1. Adapter `antigravity`, writing the files in section 3 at both scopes.
2. `sekisho run antigravity` starts `agy` with the gateway variables aimed
   at the run's proxy, the run's key, and the proxy adding `x-sekisho-tool`.
   Nothing about models goes in a file.
3. **Protocol by environment:** `genai` when every model is Gemini, else
   `openai`, since Sekisho's Gemini API reaches Gemini models only.
4. **Always set `MODELS` and the three tiers.** Sekisho answers no
   model-list request, and without a list Antigravity asks for one. Unset
   tiers also send background calls to the first model listed **[r]**. Our
   small model fits flash-lite, our default model the other two.
5. **Warn when `admin_settings.json` sets a gateway**, since it outranks our
   variables.
6. **App and extensions:** content only at first. Routing their models means
   a long-lived key in a machine-wide file, against how Sekisho issues
   tokens. It fits release 2's enforced settings (`admin_settings.json`).
   Until then `use` says that the app's model use isn't governed.

Rejected: files only (gives up spend control the tool supports), and the
CLI's Gemini-key mode (Gemini models only).

### Kiro

1. Adapter `kiro`, writing the files in section 4 at both scopes, with no
   model settings and no `sekisho run`.
2. `use` and `status` say: "Kiro's model calls don't go through Sekisho:
   no spend cap, model rules or call records."
3. An environment holding only models has nothing for Kiro: say so.
4. MCP through Kiro's own OAuth; the bridge over SSH and in CI, as elsewhere.
5. Later: the registry endpoint, and `managed-settings.json` with release
   2's enforced settings.
6. Look again at #34, #8939 and #10636 when release 2 is planned.

### Work both share

The eight-tool list is fixed in the `Tool` enum, `ToolName`, the delivery
document's MCP client IDs, attribution, tests and docs. A tool **without
models** is new: `ContentKind::Models` needs a clear "not supported" answer
in `use`, `status` and later the web UI.

### Try by hand first

A short spike before any plan. The first two decide the Antigravity design:

1. `agy` through a loopback proxy to Sekisho, both protocols, on Windows and
   Linux: tools, streaming, thinking, summary, web search, a slow first byte.
   Also with a Google account already signed in.
2. Model list, tiers and background calls: is every call charged, and how do
   a refused model and a spent budget look?
3. Whether agentgateway passes on `User-Agent` and
   `X-Goog-Ext-525006001-bin`, which Google asks gateways to keep **[v]**.
4. Both tools on the MCP endpoint: Antigravity through the bridge, Kiro
   through OAuth (issuer, scopes, refresh).
5. Each kind of file at both scopes in both tools, trusted and untrusted.

## 7. What the owner decided

**Both in release 2 (the owner, 2026-12-27, D384);** release 1 keeps its
eight tools. The questions, as they were asked:

1. **When does Antigravity come?** The design says after release 1. We
   recommend bringing the CLI into release 1, after plan 6: individual
   Google users have been moved to it, and it can be fully governed.
2. **Is a tool without model control acceptable?** We recommend yes for
   Kiro, in release 2, with the plain statement above.
3. **The app and extensions:** content only until enforced settings exist?
   We recommend yes.
