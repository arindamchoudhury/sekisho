# Which coding tool made each call: attribution for spend and audit

Research note, 2026-11-22. Prompted by Hacker News thread 46988596,
"Improving 15 LLMs at Coding in One Afternoon. Only the Harness Changed"
(the post now at stencil.so/blog/the-harness-problem). Its point is that
the same model scores very differently by harness. Commenters cited Opus
almost doubling on one benchmark inside Claude Code against its own
harness. Not a decision; section 7 lists what the user is asked.

Read:

- ACH `fc69e6c` and Obot `1bdd468d5` (both fetched 2026-11-22), and
  agentgateway `v1.7.0`.
- The tools, from shallow clones in that session's scratchpad: Codex
  `2ef0f66`, Gemini CLI `eecccfc`, Qwen Code `2ad81c6e`, OpenCode
  `d9dacaf`, Kilo `3c674d7`, Pi `fb248c7`.
- Docs read 2026-11-22: Claude Code's "Claude Code gateway compatibility
  guide" (`/docs/en/llm-gateway-protocol`) and env vars; Copilot CLI's
  BYOK docs and Cloudflare AI Gateway's Copilot CLI page; LiteLLM's
  "Track Usage for Coding Tools"; OpenTelemetry's `user_agent.*`
  registry.

## 1. Why Sekisho, and what it lacks

Sekisho sees one team, one model and one budget across eight harnesses,
which no vendor and no single tool does. But design 9.11 records each
model call's person, environment, key, model, tokens, cost and status,
and plan 6's reports (9.6, D180) group by person, environment, key and
model. Nothing says which coding tool, or which version, made the call.
So an admin can't answer:

- what each tool costs per active person, per environment and model;
- whether one tool rebuilds the prompt cache more (D180's report);
- which tool's calls are refused, and why (budget, model, API);
- who still runs an old tool version, for example one with a known
  vulnerability: an inventory Sekisho gets for free at the gateway, long
  before release 4's device agent.

Sekisho can't judge correctness, since prompts and answers aren't
recorded (9.11). Cost, tokens, cache use, refusals and versions are what
it can add.

## 2. ACH and Obot

- **ACH** (`fc69e6c`):
  - its EE observability report (`ee/observability/evidence/workloads.go`)
    sorts traces into runtimes by **substring of the User-Agent**: `claude`
    → `claude_code`, `opencode`, `codex`, `python`/`httpx`, `node`/`undici`,
    otherwise `other`, or `unknown` with no User-Agent. No versions; nothing
    inferred from tool or model names;
  - its LiteLLM audit callback records `source.user_agent` raw;
  - its own API middleware keeps `source.user_agent` for forensics.
- **Obot** (`1bdd468d5`):
  - the LLM audit log stores the raw `UserAgent` (filterable by exact
    string), the client IP, and a `ClientSessionID`: Claude Code's
    `X-Claude-Code-Session-Id` header, else `client_metadata.session_id` in
    a Responses body (Codex), else `session_id` inside Anthropic's
    `metadata.user_id` (`pkg/gateway/server/llmaudit.go`);
  - the MCP audit log records the MCP client's name from `initialize`
    (`ClientName`) and its User-Agent.
- **LiteLLM** (third-party docs): since v1.73.0 every request is tagged
  with its raw `User-Agent` by default; spend metrics carry a `user_agent`
  label; clients can add `x-litellm-tags` and
  `x-litellm-spend-logs-metadata`.

All three trust the User-Agent. Section 3 shows why that misattributes.

## 3. What each tool sends

| Tool | User-Agent to a custom base URL | Session and other headers | Can `use` add a header? |
|---|---|---|---|
| Claude Code | `claude-cli/<version> (external, cli)` | `x-claude-code-session-id`, `x-claude-code-agent-id`, `x-claude-code-parent-agent-id` by default; with `CLAUDE_CODE_GATEWAY_HINT_HEADERS=1` (off for custom base URLs), `x-claude-code-request-class` (`main`, `subagent`, `workflow`, `compaction`, `auxiliary`), `x-claude-code-compaction`, `x-claude-code-prompt-id` and others; every value printable ASCII, never prompt text | Yes: `ANTHROPIC_CUSTOM_HEADERS` in the settings' `env` |
| Codex | `<originator>/<version> (<os> <os version>; <arch>) <terminal>`, where the originator is `codex_exec` under `codex exec` (`set_default_originator` in `exec/src/lib.rs`), `codex-tui` in the TUI (its client name), and `codex_cli_rs` only before anything sets another (`login/src/auth/default_client.rs`). `codex exec` 0.169.0 sent `codex_exec/0.169.0` to a local listener (2026-12-22); the TUI's was not captured | `originator`, `session-id` (`codex-api/src/requests/headers.rs`), `x-client-request-id` | Yes: `http_headers` on the model provider |
| Gemini CLI | `GeminiCLI/<version>/<model> (<platform>; <arch>; <surface>)` (`contentGenerator.ts`) | — | Yes: `GEMINI_CLI_CUSTOM_HEADERS`, set by `sekisho run` |
| Qwen Code | **`claude-cli/<Qwen's version> (external, cli)` and `x-app: cli`** for any base URL not under `anthropic.com`, on purpose, "to satisfy proxy Team rules that restrict usage by client identity" (`anthropicContentGenerator.ts`); its own `QwenCode` agent only towards Anthropic | — | Yes: `generationConfig.customHeaders` |
| OpenCode | `opencode/<channel>/<version>/<app>` where it sets one (`app.ts`); otherwise its AI SDK's (not checked) | — | Yes: provider `headers` |
| Kilo CLI | `kilo/<version>` on its OpenAI path; otherwise as OpenCode | — | Yes: provider `headers` |
| Pi | its SDK's; `claude-cli/<version>` and `x-app: cli` only with a Claude subscription OAuth token, never with a Sekisho key | — | Yes: `headers` in `models.json` |
| Copilot CLI | not documented | — | No custom headers (Cloudflare's docs: "cannot send custom request headers"); plan 4 starts it through `sekisho run`, whose proxy can add one |

What follows:

- **A User-Agent alone misattributes.** Through Sekisho's gateway, Qwen
  Code calls look like Claude Code's, with Qwen's version number. ACH's
  substring rule and LiteLLM's tags would count them as Claude Code.
- **Every tool can carry a header of Sekisho's own.** Seven tools take
  one in the config `use` writes; Copilot CLI gets it from `sekisho run`'s
  proxy. The run proxy also covers Gemini CLI, Qwen Code, OpenCode, Kilo
  and Pi.
- **Versions do come from the User-Agent**, read per tool once the tool
  is known (Qwen's `claude-cli/<v>` is Qwen's own version).
- **Sessions**: Claude Code and Codex send a session header; the others
  don't. Claude Code's request class splits main turns from subagents,
  compaction and side calls (titles, classifiers). That is exactly what
  D225's gateway spike must measure.

## 4. Standards

- **OpenTelemetry**: `user_agent.original` is the only stable attribute;
  `user_agent.name` and `user_agent.version` are in development, the
  name "usually the browser's", the most significant one for non-browser
  clients. Sekisho's fields can follow these names in its export, with
  the tool from Sekisho's header as `user_agent.name`.
- **MCP**: `initialize` carries `clientInfo` (`Implementation`: `name`,
  `version`, `title`), the client's own name for itself. Obot records it.
  Whether agentgateway v1.7.0 exposes it to Sekisho's hooks is for plan 5:
  its `mcp/session.rs` builds agentgateway's own `clientInfo` towards
  upstreams, and no client-side use turned up.
- **HTTP's User-Agent** (RFC 9110, section 10.1.5) is free-form text the
  client chooses, with nothing to authenticate it, so it can be copied, as
  Qwen Code does. It suits reports, never access decisions.

## 5. Design options

- **A. Raw User-Agent only** (Obot, LiteLLM): stored as sent, grouped by
  string. Simple, but versions make every tool many groups, and Qwen
  Code counts as Claude Code.
- **B. Parsed User-Agent** (ACH): a rule table maps strings to tools.
  Fewer groups, but still misattributes Qwen Code, and every tool release
  can break a rule.
- **C. Sekisho's own header, User-Agent for the version (recommended).**
  - `use` (or `sekisho run`'s proxy) sends `x-sekisho-tool:
    <tool-id>` on model calls, the tool IDs being plan 4's adapter names
    (`claude-code`, `codex`, `gemini-cli`, `qwen-code`, `opencode`,
    `kilo-cli`, `pi`, `copilot-cli`).
  - `extAuthz` reads it, checks it against that list (anything else is
    `other`; none is `unknown`), and parses the version from the
    User-Agent with that tool's rule (at most 32 characters of `[0-9A-Za-z.+-]`,
    else none). It hands `tool`, `tool_version` and, where the tool sends
    one, `session` to the charges as metadata, beside `key` and `person`.
  - The header is removed before the provider, like `x-sekisho-model`.
  - The audit keeps the raw User-Agent too, truncated to 256 printable
    ASCII bytes (OTel's `user_agent.original`), for forensics, as ACH and
    Obot do.
  - Calls made without `use` (a script with a key) show as `unknown`,
    with their User-Agent kept.

Whatever is chosen:

- **report-only**: the tool never decides access, budgets or prices,
  since any client can send any header;
- **bounded**: a fixed list of tool IDs and a checked version, so a
  client can't fill reports with junk;
- **private**: a person sees their own, admins everyone's, as for spend
  today. Codex's User-Agent carries the OS and terminal, which is why
  only the audit keeps it and reports don't.

Claude Code's hint headers would add the request class, but they are off
for custom base URLs "because a proxy that rejects unknown headers would
fail the request". `use` could set `CLAUDE_CODE_GATEWAY_HINT_HEADERS=1`
once a spike shows agentgateway forwards them, or strips them, safely for
every provider kind: Anthropic, Bedrock, Azure, the open-weight hosts.

## 6. Where it goes

- **Plan 4 (running)**: each adapter writes `x-sekisho-tool` where its tool
  takes headers, and `sekisho run`'s proxy adds it for the rest. The
  rendered config removes it before the provider. It's small now, and
  would otherwise need every adapter revisited later.
- **Plan 6**: `extAuthz` reads it with the User-Agent and session
  headers; charges and audit rows gain `tool`, `tool_version`, `session`
  and (audit only) `user_agent`. The reports (spend, D180's cache rebuilds,
  refusals) group by tool, and a "tool versions in use" view lists each
  tool's versions with who uses them and when they were last seen.
- **Plan 5**: the same for MCP calls, from MCP `clientInfo` if agentgateway
  exposes it, else from the header on the MCP endpoint's config.
- **Later**: Claude Code's request class, after the spike above, as part
  of D225's gateway spike.

## 7. For the user

1. Record which coding tool and version made each model call, for
   reports only: option C (recommended), A, B, or not in release 1?
2. Plan 4 writes the header now, with plan 6 recording and reporting it
   (recommended), or all of it in plan 6?
3. Our calls, open to change: the header name and tool IDs; the session
   header where a tool sends one; the raw User-Agent in the audit only;
   the versions view; Claude Code's request class waiting for a spike.
