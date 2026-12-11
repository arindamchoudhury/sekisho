# Keeping credentials away from coding agents

Research from a Hacker News thread, done on **2026-11-17**. Nothing here is
decided. Proposals are marked as such and need the user's call before they
go into the design.

The thread is
[Running coding agents without handing them my credentials](https://news.ycombinator.com/item?id=50526152)
(posted 2026-11-17, 113 points and 74 comments when read). It links to
[a blog post about lend](https://blog.antonio.cx/running-agents-with-lend).
Every tool below was checked on 2026-11-17 against its own repository or
docs, listed under each claim. Commenters' opinions are attributed as
opinions. One incident a commenter mentioned (a Cursor credential exposure)
was not checked and is left out.

## Short answer

- **lend** is a laptop-side approval proxy for one developer's SSH agent and
  local commands. It doesn't overlap with Sekisho, which governs model, MCP
  and A2A traffic for a whole company. The two could run side by side.
- The thread's main split is a debate Sekisho's design already answers.
  - One side says keep the key out of the agent's reach.
  - The other side says an agent that can use the key still has the key's
    authority, so only a narrower identity or narrower permissions at the
    service help.
  - Sekisho does both:
    - Provider keys and per-user MCP tokens are held server-side, and the
      gateway adds them per request.
    - Agents are service accounts with expiring keys that can be narrowed
      to some models, MCP servers and tools (design 9.14, D152–D161).
- **One gap found, now in the design (D179):** the design didn't say which OAuth scopes
  Sekisho asks for when it signs a person in to a remote MCP server
  (design 9.7). Whatever those tokens can do, any agent using the
  environment's MCP endpoint can do, within the tool allow-list. See
  section 4.

## 1. lend

[`antoniomika/lend`](https://github.com/antoniomika/lend). MIT, Go. Created
2026-11-13; v0.0.6 on 2026-11-17; 17 stars. The author calls it early.

- **Shape:** a proxy on the laptop in front of the developer's SSH agent.
  `lend ssh` forwards a socket to the remote VM in place of the real agent
  socket. SSH and Git work as usual. The VM also sends command requests over
  that socket through an SSH agent extension, the same approach as
  `ssh-rev-exec` and `op-forward`.
- **Entry points on the VM:**
  - `lend exec`;
  - `lend mcp`, an MCP server with one tool, `run_local_command`;
  - `lend approve`, a hook that sends an agent's permission prompts to the
    laptop's dialog. It runs nothing.
- **Policy:** deny by default. A list of allowed executables, optionally
  narrowed by `args_prefix`. Each request needs approval on the laptop,
  with Touch ID on macOS. Leases cover a set time or number of uses, only
  for the exact command approved. They end with the session or when the
  screen locks. SSH keys can be filtered per key, with `max_signatures`.
- **Secrets:** the approved command runs on the laptop with the
  developer's own logins. A rule can also read a secret (for example with
  `op read`) and pass it to the command as an environment variable. The VM
  can't choose which variables are set or which secrets are read.
- **Limits the author states:**
  - An approved shell, interpreter or `op`, or any command that reads
    stdin, amounts to arbitrary execution. Stdin isn't shown in the
    approval dialog.
  - The caller details shown in the dialog come from the VM, so they can be
    faked.
  - There is no PTY, so interactive programs don't work.
  - Biometric approval is macOS only.
  - Requests fail while the SSH connection is down.

## 2. Other tools named in the thread

| Tool | How it keeps secrets from the agent | Licence and status (2026-11-17) |
|---|---|---|
| [Docker Sandboxes](https://docs.docker.com/ai/sandboxes/configuration/credentials/) (`sbx`) | The sandbox sees a sentinel (`proxy-managed`) or a generated placeholder (`sbx-cs-<rand>`). A host proxy adds the real value as a request header, only for that service's domains, or for the `--host` domains of a custom secret (experimental). Request bodies are never changed. Egress is deny-by-default | Part of Docker; organisation-wide policy is a separate paid subscription |
| [Agent Vault](https://github.com/Infisical/agent-vault) (Infisical) | An HTTPS proxy with a TLS-intercepting CA mounted in the sandbox. Agents use placeholders such as `__anthropic_api_key__`, swapped on the way out | MIT outside `ee/`; 2.5k stars. The README now says the standalone repo "is no longer the recommended way" to run it and points to the version inside Infisical's platform. Not archived |
| [fnox](https://fnox.jdx.dev/guide/proxy) (jdx) | `fnox proxy run`: a local HTTPS proxy with a temporary CA for the session. Each `[[proxy.rules]]` entry names a secret, a domain, header or query placement, and optionally methods and paths (`/repos/example/**`). Anything else is refused (`egress = "strict"`). It checks the real server's certificate before swapping. It can mint and revoke short-lived credentials (`lease`). It refuses private addresses unless allowed. `fnox mcp` can ask a person for a missing secret | MIT, Rust; v1.48.0 (2026-11-09); 2.4k stars |
| [latchkey](https://github.com/imbue-ai/latchkey) (Imbue) | A CLI around curl that adds auth for 25+ known APIs (GitHub, Slack, AWS signatures and others). Tokens are encrypted under `~/.latchkey` with a keyring password. No approval step or scoping is described | MIT; 133 stars |
| [KeyContain](https://keycontain.com) | A per-agent key per service, with rules per API operation (Gmail `messages.send`, GitHub push only to `agent/*` branches). Each rule allows, asks a person, or refuses (the default), and can depend on request fields | Commercial, priced per capacity unit |
| [microsandbox](https://github.com/superradcompany/microsandbox), smolvm, nono, yoloai, [skynot](https://github.com/tarsgate/skynot), [clank](https://clank.talk) | Sandboxes, VMs, an unprivileged user account, or a restricted scripting language in place of bash. These are isolation, not credential tools | Not checked further |

## 3. The argument in the thread

For keeping secrets out of reach:

- A prompt injection can't steal or leak a key the agent never sees.
- Keys pasted into chats spread through transcripts, shell history and
  synced files. One commenter pointed to Atuin's secret redaction for
  shell history.

Against relying on it (commenters' views):

- An agent that can use a key through a proxy, with an "approve" button,
  still acts with that key's authority. With account access it may be able
  to create new credentials.
- An approval prompt or an LLM judge can't add permissions a service
  doesn't offer. As one commenter put it: "You can't magically add
  fine-grained access controls if a service doesn't have them."
- Many services lack fine-grained or short-lived tokens.

What commenters do instead:

- a second GitHub account for the agent, behind a proxy that enforces
  access rules;
- read-only tokens (one uses `keepassxc-cli`);
- a separate laptop or user account for the agent.

One commenter runs agents with full access and reports no incidents.

## 4. Against Sekisho

**Already covered by the design:**

| Thread's concern | Sekisho |
|---|---|
| Keys on the agent's machine | Provider keys stay in Sekisho. The tool holds a `sek_` key or a session token, and agentgateway adds the provider credential per request (built: plans 1, 1b, 1d) |
| Per-service tokens on the agent's machine | Per-user OAuth tokens for remote MCP servers are stored encrypted in Sekisho and given to agentgateway per request through token exchange (design 9.7, plan 5) |
| A narrower identity for the agent | Agents are service accounts with keys of their own, at most 90 days. A key can be narrowed to some models, MCP servers and tools. An agent can't sign in, can't be an admin, and can't hold access to other agents, so its key can't create keys or widen its access (design 9.14, D152–D161) |
| Caller details that can be faked (lend's dialog) | A linked agent gets a signed token naming the caller with every call, and audit records it (D160) |
| Approval bound to the exact action, valid once or leased | Release 3: approval of tool calls, valid once, per session or always, including CIBA on a phone (design section 14) |
| Revocation | Keys can be suspended or revoked, and running streams end within 2 s |

**Not covered, and not proposed:**

- **Local commands and SSH keys** on the developer's machine or VM. In
  release 1, local (stdio) MCP servers run on the developer's machine with
  the developer's own access. lend, Docker Sandboxes or fnox can sit beside
  Sekisho for this.
- **Placeholder injection for any HTTP API**, as in Docker Sandboxes, Agent
  Vault and fnox. Sekisho only handles model, MCP and A2A traffic. Its
  device agent (release 4) is the place to look again.
- **Secrets pasted into prompts.** Plan 1's M1 keeps config values out of
  Sekisho's own logs, but Sekisho doesn't scrub prompt text. Release 3's
  guardrails would be where secret detection goes (Obot already has it).

**Proposals for the user:**

1. **OAuth scopes per remote MCP server.** Design 9.7 says nothing about
   scopes. Each catalog entry for a remote server that uses OAuth could
   name the scopes Sekisho requests. Ideally an environment could narrow
   them further, so a team can take a read-only GitHub token. This is the
   lever the thread's critics say actually limits an agent. Plan 3
   (catalogs) or plan 5 (per-user OAuth) would carry it.

   How ACH and Obot handle it (read 2026-11-17, both fetched and current):

   - **Obot** `5e471f101`, in `pkg/mcp/oauth.go`:
     - It requests the `scope` named in the server's `WWW-Authenticate`
       challenge. If there is none, it requests every value in the
       protected resource metadata's `scopes_supported`. This follows the
       MCP spec's scope selection strategy (2025-11-25).
     - It adds `offline_access` when the authorization server supports it.
     - When a person signs in again, it combines the new scopes with the
       ones already held. The comment says "Replacing a grant must retain
       its scopes", so access only grows.
     - No admin setting caps the scopes.
   - **ACH** `f3e9348`:
     - It stores no per-person tokens for remote servers. It forwards an
       identity JWT, and a server that needs consent names its own OAuth
       broker on its `BackendIdentityPolicy`.
     - `docs/integrate/trust-path.md` section 1.6 says ACH's tokens "carry
       identity only" and that the forwarder has no scope gate.

   Neither caps scopes. The improvement over both would be a scope
   **ceiling**:
   - A catalog entry names the scopes Sekisho may request, and an
     environment can narrow them further.
   - Sekisho requests the server's challenged scopes intersected with that
     ceiling.
   - A step-up (`403 insufficient_scope`) beyond the ceiling is refused with
     a clear error, not granted.
   - The 2026-07-28 MCP authorization text says a step-up SHOULD request
     the earlier scopes plus the challenged ones, so Obot's growing scope
     set follows the specification. The cap keeps that, but only within
     the ceiling. The same text lets a client "handle the errors in other,
     appropriate ways", which covers refusing a step-up beyond the cap.

   **Taken into the design** on 2026-11-17 as our call (design 9.7 and
   section 14, D179; plan 5 builds it).
2. **Rules per operation, with conditions** (KeyContain's model, fnox's
   method and path rules) are finer than tool allow-lists. For MCP, the
   equivalent is a rule on a tool's arguments. That fits release 3's
   guardrails and its "rules that depend on earlier actions", so no
   release-1 change is proposed. Record it as evidence when release 3 is
   designed.

## Sources

All read on 2026-11-17.

- [Hacker News thread 50526152](https://news.ycombinator.com/item?id=50526152)
- [Running agents with lend](https://blog.antonio.cx/running-agents-with-lend); [antoniomika/lend](https://github.com/antoniomika/lend) (GitHub API: created, releases, licence)
- [Docker Sandboxes credentials](https://docs.docker.com/ai/sandboxes/configuration/credentials/), [security](https://docs.docker.com/ai/sandboxes/security)
- [Infisical/agent-vault](https://github.com/Infisical/agent-vault) README and GitHub API
- [fnox](https://fnox.jdx.dev/), [its proxy guide](https://fnox.jdx.dev/guide/proxy); [jdx/fnox](https://github.com/jdx/fnox) (GitHub API)
- [latchkey](https://imbue.com/product/latchkey); [imbue-ai/latchkey](https://github.com/imbue-ai/latchkey) (GitHub API)
- [KeyContain](https://keycontain.com)
- Sekisho's release 1 design, sections 9.7, 9.14 and 14
