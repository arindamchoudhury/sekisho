# Plan 3: Catalogs — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Admins add Git repositories as catalog sources (Obot's MCP
catalogs, Agent Skills, Claude Code plugins including APM's bundles,
prompts, A2A agents, toolkits) and see their entries appear, pinned to
commits. Environments list those entries, toolkits (reusable sets of
entries, such as a FinOps toolkit), their default models and labels. An admin
can quarantine an entry in every environment at once, hand entries over at
offboarding, import Obot catalogs and virtual servers, and keep
environments in Git, editing them through GitHub pull requests.

**Architecture:**
- **One library holds every rule a sync applies.** A new crate,
  `sekisho-catalog`, reads a checked-out folder of any source kind and
  answers which entries it holds, which it refuses and why. It does no
  network and no database work, so plan 4's `sekisho check` reuses it on
  developers' machines and in CI. It also holds the environment YAML
  format, labels and exact-version parsing.
- **The server syncs.** `sekisho serve` runs the system `git`, hardened, to
  fetch each source's ref; hands the folder to the library; resolves
  container image tags to digests and fetches A2A agents' cards through an
  address-checked HTTPS client; and records the result. The store keeps
  sources, syncs, entries, their revisions and every synced file
  (content-addressed in PostgreSQL), so nothing is fetched from Git again.
- **Revisions separate what a sync found from what environments use.** A
  source's first sync is applied at once; later ones wait for an admin's
  apply. Environments reference entries by ID, and always deliver each
  entry's applied revision.
- **Toolkits are catalog entries that list other entries** (D181–D186):
  written in Sekisho's format in `catalog` sources, their references bound
  to entries when a sync records their version. An environment delivers
  its own entries and its toolkits', each once.
- **Environments gain catalog entries, toolkits, default models and
  labels**, through
  the same `PUT /api/v1/environments/{name}`, as JSON or as YAML. Git mode
  is one more source kind, `environments`, applied on every new commit,
  with edits proposed as GitHub pull requests.
- **Nothing here changes agentgateway's config.** Remote MCP servers and A2A
  agents reach the gateway in plan 5, which renders only applied,
  unquarantined entries; plan 3 provides the store query plan 5 reads.

**Tech Stack:** as plans 1–1d (Rust 1.99.1, edition 2024, axum 0.8.9, sqlx
0.9.0, serde_json 1.0.154, serde_yaml_ng 0.10.0, reqwest 0.13.5,
testcontainers 0.28.0, sha2 0.11.1, base64 0.23.1, url 2.5.8). New:
`semver` 1.0.28, `glob` 0.3.4, `rustls` 0.23.46 with `ring` (already in
`Cargo.lock`), reqwest's `rustls-no-provider` feature (which brings
`rustls-platform-verifier` 0.7.1). The system `git` (2.31 or later, for
`GIT_CONFIG_COUNT`) in the server image, with `ca-certificates`.
PostgreSQL 18. agentgateway v1.7.0 and Dex v2.46.1 in the e2e stack,
unchanged.

**Spec:** `.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`:
sections 4 (goals 2 and 9), 8, 9.2 (all of it), 9.8 ("Sekisho serves the
reviewed card"), 9.9 (all of it), 10 (outside fetches), and section 14's
D163 (decided: Sekisho serves the reviewed copy of each agent's card) and the "Writing plan 3" calls (D164–D178); toolkits, decided after Task 2 (D181–D183, the owner's; D184–D186, ours; section 9.9 "Toolkits"). Research:
`.private/research/a2a.md` (sections 3 and 6, proposal 1). Plan 1d's
`sekisho_core::formats::reaches_format`. Plan 2's offboarding.

**Starting point:** `main` at `491bdd4`, plus this plan's decisions in the
docs audit (`decisions.tsv`, the README's A2A and APM lines).

**Out of scope:**
- the `sekisho check` command itself, delivery of entries to coding tools,
  the lock file, `npx --before`/`uvx --exclude-newer` on machines, and
  install-wide npm and Python registries (plan 4; this plan provides the
  library and records each entry's applied time);
- remote MCP servers and A2A agents in the gateway, tool allow-lists
  enforced by `mcpAuthorization`, serving pinned cards and the agents' MCP
  tools (plan 5); quarantine leaving the gateway within 5 s is proved
  there;
- audit events for quarantine and admin changes, and quarantine alerts
  (plan 6, reading this plan's quarantine history);
- the web UI's catalog pages and the read-only Git-mode view (plan 7);
- a review diff, entry lifecycle, scanners and signature checks (release
  2); hosted MCP servers (release 2); the MCP Registry as a source
  (release 2).

## What ACH, Obot and APM do (rule 7)

Read on 2026-11-17, each clone fetched first: ACH `f3e9348` (v1.1.17, no
newer commit), Obot `5e471f101` (pulled from `7df51969c`), APM `f574a62c`
(`v0.35.1`, no newer commit). Read only.

| Question | ACH | Obot | Sekisho |
|---|---|---|---|
| Reading Git | Shells out to `git` with `protocol.allow=never`, `protocol.https.allow=always`, the token as `http.extraHeader` through `GIT_CONFIG_COUNT`, never in argv or the URL; no submodules; `--` before the URL; a 512 MiB clone cap and 5 minutes (`internal/gitfetch/fetcher.go`) | go-git in process, onto a size-limited filesystem (100 MB default, `pkg/git/fs.go`), Basic auth with the token, GitHub's API asked for the size first (`pkg/git/git.go`) | ACH's hardening, plus no redirects, no system or global Git config, and the host checked and pinned with `http.curloptResolve` so DNS can't move it; 100 MiB, 5 minutes (D165). A pure-Rust Git client would add far more crates than the image's `git` |
| Pinning | A resource may pin a commit; otherwise each reconcile takes the ref's head (`gitprovider.FetchViaProvider`) | Hourly sync; every new commit applies at once; skills record their commit for download (`skillrepository`) | Every sync pinned to a commit; the first applies itself, later ones wait for an admin (D164); content kept in PostgreSQL by SHA-256 (D166) |
| MCP catalog format | Not Obot's; LiteLLM's MCP servers | YAML or JSON items, one or a list per file, chosen by `.obotcatalogs` patterns (default `*.json`, `*.yaml`, `*.yml`) minus `.ignoreobotcatalogs`, hidden folders and symlinks skipped, at most 1,000 files (`pkg/mcpcatalog/walker.go`); runtimes `uvx`, `npx`, `containerized`, `remote`, `openapi`, `vmcp`, `composite`; unknown fields allowed; `type: vmcp` items are virtual servers (`mcpcatalog.go` `readMCPCatalog`) | Obot's walker and item shapes; its four runtimes Sekisho can deliver; the rest refused or listed (D176); Sekisho's own format for A2A agents and MCP servers |
| Skills | Skills from marketplaces, `name@marketplace` references | A folder with a `SKILL.md` that isn't a symlink; frontmatter `name` equal to the folder, Agent Skills name rules, description 1–1,024 characters, `SKILL.md` at most 1 MiB (`pkg/skillformat/validate.go`, `skillrepository/scan.go`) | Obot's rules; a skill's folder is its files; no skill inside another |
| Plugins | Claude Code marketplaces; follows `github`, `url` and `git-subdir` sources to other repositories, resolving a branch to a commit (`marketplace_dispatch.go`); `plugin.json` at most 5 MiB, 50,000 entries | No plugin catalog | Only the marketplace's own repository (D170); manifests at `.claude-plugin/plugin.json` or `plugin.json` (APM) |
| APM bundles | — | — | `pack.bundle_files` checked as APM's `verify_bundle_integrity` does (`src/apm_cli/bundle/local_bundle.py`, D169) |
| Hidden characters | — | — | APM's critical set refuses, its warnings are listed (`src/apm_cli/security/content_scanner.py`, D168) |
| Owners, quarantine | Owners on environments only; no quarantine | Neither | Both, as decided |
| Git-managed environments | Kubernetes objects applied by Argo CD or Flux win over UI drafts (`internal/db/origin.go`) | — | One `environments` source, applied on each commit; edits as GitHub pull requests (D175) |
| Reusable sets of entries (read 2026-11-17, same commits) | None: the Environment is the only bundle; "Environment composition" is listed as not planned (`ROADMAP.md`, `e07f4a3`); several environments can be installed side by side, with a `--conflict` policy for clashing plugin files | No environments: additive rules per kind (`AccessControlRule`, `SkillAccessRule`, `ModelAccessPolicy`) can grant a whole MCP catalog or skill repository; vMCPs bundle MCP servers only; users ask for one bundle per skill and get a shared server twice (#8370) | Toolkits, a catalog entry kind listing MCP servers, A2A agents, skills, plugins and prompts, bound at sync, applied like any entry; environments deliver each entry once (D181–D186) |

## Global Constraints

- Everything in plans 1, 1b, 1c, 1d and 2 still applies:
  - agentgateway unmodified at v1.7.0; this plan renders nothing new;
  - hooks fail closed;
  - PostgreSQL the only stateful dependency;
  - money in integer micro-USD;
  - **a Sekisho token (environment key, session JWT, refresh token) never
    reaches a provider**, and none reaches a Git host, registry or agent:
    the only credentials Sekisho sends outward are the ones an admin set
    for that source, registry or GitHub.
- **Fail closed at sync:** anything the library can't read with certainty
  is refused with a reason, never guessed. A refused entry keeps the
  revision environments use.
- **Source kinds (D164):** `catalog`, `skills`, `plugins`, `prompts`,
  `environments`. Entry kinds, with their API path segments: `mcp_server`
  (`mcp-servers`), `a2a_agent` (`a2a-agents`), `skill` (`skills`),
  `plugin` (`plugins`), `prompt` (`prompts`), `toolkit` (`toolkits`;
  in `catalog` sources, D184). A toolkit holds catalog entries only, never
  models (D182).
- **Names (D167):**
  - a source is a slug, 1–63 lowercase letters, digits and hyphens (the
    rule of `EnvName`); `environments` is reserved for Git mode's source;
  - an entry is `^[a-z0-9]+(-[a-z0-9]+)*$`, 1–64 characters;
  - a reference is `<entry>` or `<entry>@<source>`; a bare one must be
    unique among its kind's entries, or the save is refused with the
    sources that have it; a saved reference stays bound to the entry it named (by ID).
- **Source URLs:** `https://` only (plain `http://` only in an `e2e` build
  with `SEKISHO_E2E_PLAIN_HTTP=1`, or in tests); no user info, query or
  fragment; never starting with `-`. A ref, when given, matches
  `^[A-Za-z0-9._/-]{1,255}$`, doesn't start with `-` or `/`, and has no
  `..`, `//` or `@{`; a folder is a relative path of the same characters
  with no `.` or `..` segment.
- **Git (D165):** every call is
  `git -c protocol.allow=never -c protocol.https.allow=always
  -c http.followRedirects=false -c http.curloptResolve=<host>:<port>:<ip>
  -c core.hooksPath=/dev/null -c credential.helper= -c core.symlinks=false
  -c submodule.recurse=false <subcommand> … -- <url> …`, with
  `GIT_TERMINAL_PROMPT=0`, `GIT_CONFIG_NOSYSTEM=1`,
  `GIT_CONFIG_GLOBAL=/dev/null`, `HOME` a fresh temporary folder,
  `GIT_HTTP_LOW_SPEED_LIMIT=1000`, `GIT_HTTP_LOW_SPEED_TIME=60`, and a token
  as `GIT_CONFIG_COUNT=1`, `GIT_CONFIG_KEY_0=http.extraHeader`,
  `GIT_CONFIG_VALUE_0=Authorization: Basic base64(<username>:<token>)`
  (username default `x-access-token`; GitLab takes any, Bitbucket wants
  `x-token-auth`). `ls-remote` finds the commit; `fetch --depth=1
  --no-tags` of the ref into a fresh repository, then `checkout --detach
  FETCH_HEAD`. A watcher stops git once the folder passes 100 MiB; the
  whole sync stops at 5 minutes. Errors keep git's message, cut to 512
  bytes, never the token, the header or the environment.
- **Limits (D166):** a file 10 MiB; an entry 50 MiB in 5,000 files;
  `SKILL.md` 1 MiB; a catalog source at most 1,000 catalog files; an
  agent card 1 MiB; plugin manifests and marketplace files 5 MiB.
  Symlinks anywhere in an entry, and any path that leaves its folder,
  refuse the entry.
- **Hidden characters (D168):** APM's critical hidden characters refuse an entry. In any file that is valid UTF-8, these
  refuse the entry: U+202A–U+202E, U+2066–U+2069, U+E0001–U+E007F,
  U+E0100–U+E01EF. These are listed as warnings: U+200B–U+200F, U+2060–U+2064,
  U+206A–U+206F, U+00AD, U+061C, U+FE00–U+FE0E, U+FFF9–U+FFFB, and U+FEFF
  anywhere but the first character.
- **Exact versions (decided 2026-11-12; D171):**
  - npm: `name@<semver>` (scoped names too), where `<semver>` parses as
    `semver::Version` (no range, tag, `x`, `*` or build of ranges); never
    `git+`, `http`, `file:` or a path;
  - Python: `name==<version>` or `name@<version>`, where `<version>` is
    `^[0-9][0-9A-Za-z.!+_-]*$` with no `*`; never `===`, `~=`, `>=`, `<`,
    `!=`, `,`, a URL or `git+`;
  - container images: `[registry/]repository[:tag][@sha256:<64 hex>]`;
    Docker Hub names become `registry-1.docker.io` and `library/` for one
    segment; a tag is resolved to its digest at every sync of a `catalog`
    source; a digest is kept.
- **Outside fetches (D178):** resolve the host, check every address with
  `sekisho_store::address` rules and the source's (or setting's)
  `allow_private_network`, and connect only to a checked address
  (`reqwest::ClientBuilder::resolve_to_addrs`); no redirects; 30 s per
  request; TLS by rustls with `ring` installed as the process default
  provider at start, and the platform verifier. Registries are always
  `https` except as Source URLs say.
- **Revisions:** a revision's digest is SHA-256 over the canonical JSON of
  `{spec, files: [[path, sha256, executable]]}`, files sorted by path. A
  sync makes a new revision only when the digest changes.
- **Labels (D172):** at most 32; key of 1–63 lowercase letters, digits, `.`, `_` or `-`, starting and ending with a letter or digit,
  not starting with `sekisho`; value 1–256 characters, no control
  characters (Unicode `Cc`), no leading or trailing whitespace. YAML
  numbers and booleans become their text; maps and lists are refused.
- **Default models (D173):** `default_models.{anthropic,openai,gemini}`,
  each optional, must be listed in `models` and satisfy
  `reaches_format(format, kind, model)`; `small_model`, optional, must be
  listed. Effective defaults: as named, or the first listed model the
  format reaches, or none.
- **The environment format (D174):** `api_version: sekisho/v1alpha1`,
  `kind: Environment` (required in YAML, optional in JSON), then the API's
  snake_case fields. YAML never carries `owner`, `id`, timestamps or
  budgets; a YAML `owner` is refused.
- **GitHub (D175):** REST API version `2026-03-10`
  (`X-GitHub-Api-Version`), `Accept: application/vnd.github+json`,
  `Authorization: Bearer <token>`, `User-Agent: sekisho`; `api.github.com`
  for `github.com`, an admin-set API URL for GitHub Enterprise Server.
- **Change notifications:** a new `ChangeKind::Catalog` (`"catalog"`) for
  sources, entries, revisions and quarantine; environments' changes stay
  `ChangeKind::Environments`.
- **Dependencies:** only those in Tech Stack, at the pins there. Any task
  that changes `Cargo.lock` runs
  `bash .claude/skills/writing-sekisho-plans/pin-versions.sh --lock --since HEAD`
  before its commit and applies the `cargo update --precise` pins it
  prints.
- **Hygiene:** LF line endings. Never `git add` anything under `.private/`,
  `.superpowers/` or `CLAUDE.local.md`; check
  `git status --short --ignored` before committing. Commit only the paths
  each task names.
- **Git:** work and commit directly on `main`, each commit after the user's
  yes; never push.
- **Bookkeeping after every task:**
  - tick its steps here;
  - append to `.superpowers/sdd/2026-11-17-plan-3-catalogs/progress.md`;
  - keep the plans index row current;
  - add the commit to `CLAUDE.local.md`;
  - add an *As built* note wherever the code differs from this plan;
  - **update `docs/` in the same task**, from the code as built, for
    anything the task lets people, admins, operators or clients do or see,
    and `README.md` likewise.

  When the plan is done, an independent reviewer (fresh context, the most
  capable model) reviews its whole range before the user pushes: the
  code, and `docs/` and the README against the code as built: every claim
  the range touched is true (statuses, error codes, fields, limits,
  settings, defaults, examples); everything the range changed that anyone
  can see is documented and nothing is still described the old way; the
  "not yet proven end to end" list is honest; links and anchors resolve.
  Wrong docs are findings like wrong code, graded by their effect.

## Review Focus

1. **A repository that points outside itself**: a symlink to `/etc` or to
   the server's secrets, a `../` path in a marketplace `source`, a
   `bundle_files` key or a folder setting, or a plugin manifest's
   `mcpServers` path. Nothing outside the entry's folder is ever read, and
   the entry is refused. Tests: `symlinks_and_escaping_paths_are_refused`
   (Task 2), `marketplace_sources_cannot_leave_the_repository` (Task 3),
   `bundle_file_keys_cannot_leave_the_plugin` (Task 3),
   `source_settings_cannot_be_options_or_escape` (Task 1).
2. **A Git, registry or card host that resolves to a metadata or private
   address**, or answers again with another address, or redirects. It is
   refused without `allow_private_network`, never reaches a metadata
   address, and the connection goes to the address checked. Tests:
   `git_goes_only_to_the_checked_address` (Task 6),
   `outside_fetches_never_follow_redirects_or_reach_metadata` (Task 6).
3. **A source's credential leaking**: into git's argv, an error message,
   a stored sync result, the API's answers or the log. Tests:
   `the_token_never_appears_in_errors_or_argv` (Task 6),
   `sources_never_answer_their_token` (Task 7).
4. **A sync changing what environments deliver by itself**: a changed
   skill, a moved image tag, a changed card, an entry removed or newly
   refused upstream. Environments keep the applied revision until an admin
   applies, and keep a removed or refused entry. Tests:
   `a_later_sync_waits_for_apply` and
   `refused_and_removed_entries_keep_their_revision` (Task 5),
   `an_update_reaches_environments_only_when_applied` (Task 11).
5. **The same entry name in two sources**: a bare reference is refused
   with both sources named, and a reference saved before the second
   source appeared still names its first entry. Tests:
   `a_bare_name_in_two_sources_is_refused` and
   `a_saved_reference_stays_bound` (Task 8).
6. **A toolkit changing environments by itself**: a toolkit's new version
   adds a server, its references meet a second source with the same name,
   or two toolkits share a server with different allow-lists. Environments
   keep the applied version until an admin applies; a version's references
   stay bound; a shared server reaches a tool once, with the union of its
   allow-lists. Tests: `a_toolkit_update_waits_for_apply` and
   `toolkit_references_stay_bound` (Task 7b),
   `toolkit_entries_reach_the_environment_once` (Task 8),
   `a_toolkit_reaches_the_environments_that_list_it` (Task 11).

---

### Task 1: The catalog library's rules

**Files:**
- Create: `crates/sekisho-catalog/Cargo.toml`, `crates/sekisho-catalog/src/lib.rs`, `src/names.rs`, `src/labels.rs`, `src/pins.rs`, `src/unicode.rs`, `src/source.rs`
- Modify: `Cargo.toml` (workspace member dependency `sekisho-catalog`, `semver`, `glob`)
- Test: unit tests in each module; `crates/sekisho-catalog/tests/rules.rs`

Docs: none (a library nothing calls yet).

**Interfaces:**
- Produces (`sekisho_catalog`):
  - `names::{SourceName, EntryName, EntryRef, EntryKind, SourceKind}`:
    `SourceName::parse(&str) -> Result<SourceName, NameError>` (slug, not
    `environments` unless `SourceName::git_mode()`); `EntryName::parse`;
    `EntryRef { name: EntryName, source: Option<SourceName> }` with
    `parse("name@source")` and `Display`; `EntryKind::{McpServer,
    A2aAgent, Skill, Plugin, Prompt}` with `as_str()` (`mcp_server`…),
    `path_segment()` (`mcp-servers`…) and `from_path_segment`;
    `SourceKind::{Catalog, Skills, Plugins, Prompts, Environments}` with
    `as_str`/`parse` and `entry_kinds() -> &'static [EntryKind]`.
  - `labels::Labels(BTreeMap<String, String>)`: `Labels::new(map) ->
    Result<Labels, Vec<(String, String)>>` (field `labels.<key>`, message);
    `Labels::from_yaml(&serde_yaml_ng::Value)` for scalar coercion.
  - `pins::{NpmPackage, PythonPackage, ImageRef, PinError}`:
    `NpmPackage::parse_exact(&str)`, `PythonPackage::parse_exact(&str)`,
    `ImageRef::parse(&str)` with `registry()`, `repository()`, `tag()`,
    `digest()`, `with_digest(String) -> ImageRef`, `Display` in canonical
    form.
  - `unicode::{scan, Scan, Finding}`: `scan(&str) -> Scan { critical:
    Vec<Finding>, warnings: Vec<Finding> }`, `Finding { line: usize,
    column: usize, codepoint: char, what: &'static str }`.
  - `source::{SourceUrl, GitRef, Folder}`: `SourceUrl::parse(&str,
    allow_plain_http: bool)` with `host()`, `port()`, `as_str()`;
    `GitRef::parse`; `Folder::parse` (empty = root) and `join(&Path)`.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/rules.rs
#[test] fn entry_names_follow_the_agent_skills_rule() {
    // ok: "pdf", "code-review", 64 chars; refused: "", 65 chars, "Pdf", "-a", "a-", "a--b", "a_b", "a.b"
}
#[test] fn references_name_an_entry_and_maybe_a_source() {
    // "pdf" -> source None; "pdf@team-skills" -> Some; "pdf@" , "@x", "a@b@c" refused; Display round-trips
}
#[test] fn environments_is_reserved_for_git_mode() {}
#[test] fn labels_follow_the_rules() {
    // "cost-centre" -> "4711" ok; 33 labels refused; "Cost" refused; "sekisho-env" refused; value "" and " x" and "a\u{7}" refused;
    // 256-char value ok, 257 refused; each error names labels.<key>
}
#[test] fn yaml_scalars_become_label_text() { /* cost-centre: 4711 -> "4711"; true -> "true"; {a: b} refused */ }
#[test] fn npm_packages_need_one_exact_version() {
    // ok: "@modelcontextprotocol/server-github@2025.4.8", "pkg@1.2.3-beta.1"; refused: "pkg", "pkg@latest",
    // "pkg@^1.2.3", "pkg@1.x", "pkg@>=1", "git+https://x", "file:../x", "https://x/y.tgz", "pkg@1.2"
}
#[test] fn python_packages_need_one_exact_version() {
    // ok: "mcp-server-fetch==0.6.2", "mcp-server-fetch@0.6.2", "pkg==1.0.0rc1"; refused: "pkg", "pkg>=1", "pkg~=1.0",
    // "pkg===1", "pkg==1.*", "pkg==1,<2", "git+https://x", "pkg @ https://x"
}
#[test] fn image_references_normalise_like_docker() {
    // "nginx:1.27" -> registry-1.docker.io / library/nginx / tag 1.27; "ghcr.io/a/b@sha256:<64 hex>" keeps digest;
    // "localhost:5000/x:1" keeps the registry; "x" has tag None; "x:Bad Tag" refused; digest of 63 hex refused
}
#[test] fn critical_characters_are_found_with_their_place() {
    // "ok\nab\u{202E}c": critical at line 2, column 3, U+202E; "\u{E0041}" critical; "\u{200B}" warning only;
    // a leading U+FEFF is neither; one elsewhere is a warning
}
#[test] fn source_settings_cannot_be_options_or_escape() {
    // URLs: "-x", "ssh://h/r", "file:///r", "git://h/r", "ext::sh", "https://u:p@h/r", "https://h/r?x", "http://h/r" refused
    //   (http allowed only with allow_plain_http); refs: "--upload-pack=x", "-b", "a..b", "a//b", "a@{1}", "/a" refused, "main", "v1.2.0", "release/2026" ok;
    // folders: "../x", "a/../b", "/abs", "a\\b" refused; "", "catalog", "a/b" ok
}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog`
Expected: compile errors (the crate is empty).

- [x] **Step 3: Implement the modules**

`sekisho-catalog` depends on `sekisho-core` (for slug rules: move core's
private `is_slug` to `pub(crate)` use through a `SourceName` built with
`name_type!` in `sekisho_core::names`, re-exported here), `serde`,
`serde_json`, `serde_yaml_ng`, `semver`, `thiserror`. `ImageRef` follows
Docker's reference grammar (`distribution/reference`): the first segment
is a registry when it has `.` or `:` or is `localhost`. `scan` walks
`char_indices` counting lines and columns from 1.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS, no warnings.

- [x] **Step 5: Pin and commit**

Run `pin-versions.sh --lock --since HEAD`, apply any pins, then:

```bash
git add Cargo.toml Cargo.lock crates/sekisho-catalog crates/sekisho-core/src/names.rs
git commit -m "feat(catalog): names, references, labels, exact versions and hidden characters"
```

*As built (2026-11-17):* `EntryName` lives in `sekisho_core::names` beside
`SourceName` (core's `NameError` can't be built outside core), re-exported
from `sekisho_catalog::names`. `ImageRef::with_digest` returns
`Result<ImageRef, PinError>`, checking the digest. Refused beyond the brief:
npm build metadata, Python extras and markers, URLs with whitespace,
control characters or backslashes, `https:///host`, folders with empty
segments. `EntryKind::parse` and `SourceKind::parse` return `Option`; both
have `ALL`. `Labels` keeps its map private (`as_map`, `into_inner`). Setting
errors never quote the value. 18 tests (11 in `tests/rules.rs`, 7 unit);
workspace 450 passed. Committed as `7e53a20`.

### Task 2: MCP servers and A2A agents from a `catalog` source

**Files:**
- Create: `crates/sekisho-catalog/src/tree.rs`, `src/model.rs`, `src/obot.rs`, `src/sekisho_format.rs`, `src/card.rs`, `src/check.rs`
- Test: `crates/sekisho-catalog/tests/catalog_source.rs`, fixtures under `crates/sekisho-catalog/tests/fixtures/catalog/`

Docs: none (the library only).

**Interfaces:**
- Consumes: Task 1's names, pins and `unicode::scan`.
- Produces (`sekisho_catalog`):
  - `tree::{read_entry_files, TreeFile, Limits, TreeError}`:
    `read_entry_files(root: &Path, dir: &Path, limits: &Limits) ->
    Result<Vec<TreeFile>, TreeError>`, `TreeFile { path: String /* posix,
    relative to dir */, bytes: Vec<u8>, executable: bool }`, sorted by
    path; `.git` skipped; symlinks, escapes and limits are errors with a
    reason. `Limits::DEFAULT` holds Global Constraints' values.
  - `model::EntrySpec` (serde, `#[serde(tag = "kind", rename_all =
    "snake_case")]`): `McpServer(McpServerSpec)`, `A2aAgent(A2aAgentSpec)`,
    `Skill(SkillSpec)`, `Plugin(PluginSpec)`, `Prompt(PromptSpec)`.
    `McpServerSpec { description, runtime: McpRuntime, config:
    Vec<ConfigField>, tool_preview: Vec<ToolPreview>, unsupported_tools:
    Vec<String>, static_oauth: bool }`; `McpRuntime::{Remote { url },
    Npx { package: NpmPackage, args }, Uvx { package: PythonPackage,
    command: Option<String>, args }, Container { image: ImageRef, command:
    Option<String>, args, port: Option<u16>, path: Option<String> }}`;
    `ConfigField { key, name, description, required, sensitive, value:
    Option<String>, target: ConfigTarget /* Env | Header */ }`;
    `A2aAgentSpec { description, url, card_url: Option<String>, card:
    Option<PinnedCard> }`; `PinnedCard { json: serde_json::Value,
    versions: Vec<String>, bindings: Vec<String> }`.
  - `model::{CheckedEntry, Refusal, Warning, SourceCheck, ObotVmcp,
    VmcpComponent}`: `CheckedEntry { kind: EntryKind, name: EntryName,
    path: String, spec: EntrySpec, files: Vec<TreeFile> }` with
    `digest(&self) -> String` (Global Constraints' revision digest, hex);
    `Refusal { path, kind: Option<EntryKind>, name: Option<String>, reason
    }`; `Warning { path, message }`; `SourceCheck { entries, refused,
    warnings, vmcps: Vec<ObotVmcp> }` (Task 4 adds `environments`). `ObotVmcp { key: EntryName,
    display_name, description, components: Vec<VmcpComponent>,
    differences: Vec<String> }`, `VmcpComponent { server: EntryName,
    tools: Option<Vec<String>> }`.
  - `card::{check_card, CARD_LIMIT}`: `check_card(bytes: &[u8]) ->
    Result<PinnedCard, String>` (D163: object, `name`, v1.0
    `supportedInterfaces[]` with `protocolBinding`/`protocolVersion`, or
    v0.3 `url` with `protocolVersion`/`preferredTransport`; critical
    hidden characters refused). Plan 5 reuses it.
  - `check::check_source(kind: SourceKind, root: &Path) ->
    Result<SourceCheck, CheckError>` and `check_source_with(kind, root,
    &CheckOptions { allow_plain_http: bool })`, the first being the
    second with `false`; for `Catalog` they run this task's
    readers, and `CheckError` is only for a source that can't be read at
    all (missing folder, over 1,000 catalog files).

The two catalog formats:

- **Obot** (any item without `apiVersion`): `type` absent or `entry`,
  else `vmcp`; name from `entryKey`, else `name`, made into an
  `EntryName` (lowercase, every run of other characters to one `-`,
  trimmed, cut to 64 then re-trimmed); `shortDescription`, else
  `description`; `runtime` and its config block as in Obot's
  `MCPServerCatalogEntryManifest`; `remoteConfig.fixedURL` is the URL;
  `config[]` kept (a `value` with `sensitive: true` refuses the entry,
  D168); `toolPreview`, `metadata.unsupportedTools` (comma-separated) and
  `remoteConfig.staticOAuthRequired` kept. Refused with a reason:
  `openapi`, `composite`, a `remoteConfig.urlTemplate` or `hostname`
  without `fixedURL`, `tunnelName`, an inexact package, a bad image.
  Ignored and listed as a warning: `egressDomains`, `denyAllEgress`,
  `resources`, `startupTimeoutSeconds`, `minObotVersion`,
  `maxObotVersion`, `injectObotHeaders`, `healthzPath`. A `vmcp` item
  becomes an `ObotVmcp`: components' `mcpServerCatalogEntryKey` made into
  names of this source; `toolOverrides[].enabled` names become the
  allow-list; a renamed tool (`overrideName`), `toolPrefix`, `profiles`,
  `configuration`, `forceSingleUser`, `toolSearch` and a key with `::`
  become `differences`.
- **Sekisho** (`apiVersion: sekisho/v1alpha1`, unknown fields refused):
  `kind: MCPServer` with `name`, `description`, exactly one of `remote:
  {url}`, `npx: {package, args}`, `uvx: {package, command, args}`,
  `container: {image, command, args, port, path}`, and `config` as
  above; `kind: A2AAgent` with `name`, `description`, `url`, optional
  `card_url`.

A remote or agent URL is `https://` (plain `http` only with
`CheckOptions::allow_plain_http`), with no user info or fragment. Every
catalog file is scanned for hidden characters (critical refuses each item
in the file). Two items with one name are both refused.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/catalog_source.rs (fixture folders per case)
#[test] fn obot_items_become_entries() {
    // a list file with npx (pkg@1.2.3), uvx (pkg==0.6.2), containerized (ghcr.io/o/i:1.0, port 8080, path /mcp) and remote (fixedURL)
    // -> four McpServer entries named from entryKey / name ("GitHub Issues" -> "github-issues")
}
#[test] fn obotcatalogs_patterns_choose_the_files() {
    // .obotcatalogs "servers/*.yaml"; .ignoreobotcatalogs "servers/old.yaml"; hidden folder skipped; README.md never read
}
#[test] fn more_than_1000_catalog_files_fail_the_source() {}
#[test] fn inexact_and_unsupported_items_are_refused_with_reasons() {
    // npx "pkg" -> reason names "exact version"; openapi, composite, urlTemplate, tunnelName -> refused, reasons name each;
    // the other items of the same file still become entries
}
#[test] fn hosting_fields_are_ignored_and_listed() { /* egressDomains, resources -> one Warning each, entry kept */ }
#[test] fn sensitive_values_in_a_catalog_are_refused() {}
#[test] fn duplicate_names_are_both_refused() {}
#[test] fn vmcp_items_become_offers_with_differences() {
    // components a, b; b has toolOverrides enabled [x, y] and one overrideName -> tools Some([x, y]) and a difference naming the rename;
    // profiles -> difference; "other::c" -> difference, component skipped
}
#[test] fn sekisho_format_has_agents_and_servers() {
    // kind A2AAgent with url and card_url; kind MCPServer remote; an unknown field refused; two runtimes refused
}
#[test] fn urls_must_be_https() { /* http remote refused unless allow_plain_http; user info refused */ }
#[test] fn critical_characters_refuse_the_items_of_a_file() {}
#[test] fn symlinks_and_escaping_paths_are_refused() {
    // tree.rs on a folder with a symlink to the parent, and a file named via "..": TreeError names the path, nothing outside is read
}
#[test] fn cards_are_checked() {
    // v1.0 card with supportedInterfaces [{protocolBinding: JSONRPC, protocolVersion: "1.0"}] -> versions ["1.0"], bindings ["JSONRPC"];
    // v0.3 card with url -> ok; no name -> refused; an array -> refused; 1 MiB + 1 -> refused; U+202E in description -> refused
}
#[test] fn the_digest_follows_spec_and_files() { /* same input same digest; one byte changed -> differs; file order irrelevant */ }
```

Symlink fixtures are created by the test at run time (a helper that
skips on Windows when symlinks need privileges, and says so).

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test catalog_source`
Expected: compile errors for `check_source` and the model types.

- [x] **Step 3: Implement `tree`, `model`, `obot`, `sekisho_format`, `card` and `check`**

The walker follows Obot's `WalkCatalogFiles` (Obot's basename patterns
match at any depth, path patterns from the root; `glob::Pattern` with
`require_literal_separator`). Items decode through `serde_yaml_ng::Value`
first, so one bad item doesn't lose its file's others.

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-catalog
git commit -m "feat(catalog): read Obot and Sekisho catalogs of MCP servers and A2A agents"
```

*As built (2026-11-17):* `EntrySpec` has `McpServer` and `A2aAgent` only;
Task 3 adds its three kinds. `ConfigField` has `prefix: Option<String>`
(Obot's header prefix). Obot config must be `usage: env` or `header` (file
usages, a missing usage and `userAllowed` are refused); keys take Obot's
`normalizeConfig` form. Obot's legacy `env`, `remoteConfig.headers` and
`multiUserConfig.userDefinedHeaders` are refused as Obot refuses them. A
symlinked catalog file is refused and listed; a symlinked `.obotcatalogs`
fails the source. Sekisho's format takes Obot's config field names.
`check_source` answers `CheckError::NotYet` for other kinds until Tasks 3
and 4. Core's name types, the pins and the kinds gain serde;
`source::endpoint_url` checks remote and agent URLs (a query allowed).
`Limits` also holds `card_bytes`. The symlink cases skip on Windows and
were run on Linux. 24 tests (15 in `tests/catalog_source.rs`, 9 unit);
workspace 474 passed. Committed as `c6b6839`.

### Task 3: Skills, plugins and prompts

**Files:**
- Create: `crates/sekisho-catalog/src/skills.rs`, `src/plugins.rs`, `src/apm.rs`, `src/prompts.rs`, `src/launch.rs`
- Modify: `crates/sekisho-catalog/src/check.rs`, `src/model.rs`
- Test: `crates/sekisho-catalog/tests/content_sources.rs`, fixtures under `tests/fixtures/{skills,plugins,prompts}/`

Docs: none (the library only).

**Interfaces:**
- Consumes: Task 2's `tree`, `model`, `CheckedEntry`; Task 1's pins.
- Produces:
  - `model::SkillSpec { description, license: Option<String>,
    compatibility: Option<String> }`; `PluginSpec { description, version:
    Option<String>, mcp_servers: Vec<PluginMcpServer>, apm_checked: bool
    }`; `PluginMcpServer { name: String, launch: Launch }`;
    `launch::Launch::{Npx(NpmPackage), Uvx(PythonPackage), Docker { image:
    ImageRef }, Remote { url }, Other { command: String }}`;
    `PromptSpec { description }`. Files live in `CheckedEntry::files`.
  - `launch::parse_stdio(command: &str, args: &[String]) ->
    Result<Launch, String>`: `npx` (skip `-y`, `--yes`, `-q`; `-p X`,
    `--package X`, `--package=X` name the package; else the first
    non-flag argument), `uvx` (`--from X`, else the first non-flag;
    `--with` refused, since it adds unpinned packages), `docker run`
    (skip `-i`, `-t`, `-it`, `--rm`, `-d`; flags with a value: `-e`,
    `--env`, `--env-file`, `-v`, `--volume`, `--mount`, `--name`,
    `--network`, `-p`, `--publish`, `-w`, `--workdir`, `--entrypoint`,
    `-u`, `--user`, `--platform`, `-l`, `--label`; the first other
    argument is the image; anything else after `docker` refused).
    Packages and images must pass Task 1's rules.
  - `apm::verify_bundle(dir: &Path, files: &[TreeFile]) ->
    Result<bool /* checked */, Vec<String>>` per D169: `Ok(false)` with no
    `apm.lock.yaml` or no `pack.bundle_files`; errors for a mismatch, a
    missing file, an unlisted file other than `apm.lock.yaml` and
    `plugin.json`, a symlink, a key that escapes, an unknown `algo:`
    prefix.

Discovery per kind:
- **skills:** every folder under the source folder with a regular-file
  `SKILL.md`; a skill's folder isn't searched for more skills; frontmatter
  by Obot's rules (`name` equal to the folder name and an `EntryName`,
  `description` 1–1,024 characters, `compatibility` at most 500); a
  `SKILL.md` without frontmatter is refused.
- **plugins:** `.claude-plugin/marketplace.json` in the source folder
  lists them (`plugins[].name`, `plugins[].source`, `metadata.pluginRoot`
  as the base of relative sources); a string source is a relative path
  inside the source folder; an object source (`github`, `url`,
  `git-subdir`, `npm`, …) is refused: "add <repo> as a source of its
  own" (D170). Without a marketplace, the folder itself if it has a
  manifest, else each child folder with one. A manifest is
  `.claude-plugin/plugin.json`, else `plugin.json`; its `name` must be an
  `EntryName` and equal the marketplace's name when both exist. MCP
  servers come from `.mcp.json` (`mcpServers`) and from the manifest's
  `mcpServers` (an object, or a path to a JSON file inside the plugin):
  `command` servers go through `parse_stdio`, `url` servers must be
  `https`; a server whose `npx`, `uvx` or `docker` launch isn't exact
  refuses the plugin. Then `apm::verify_bundle`.
- **prompts:** every `*.md` under the source folder except `README.md`
  (any case) and hidden folders; the name is the file stem, an
  `EntryName`; optional frontmatter `description`; the entry's one file
  is the Markdown file, stored as `<name>.md`.

Every text file of a skill, plugin or prompt is scanned (Task 1); a
critical finding refuses the entry, a warning is listed with its path,
line and column.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/content_sources.rs
#[test] fn skills_are_folders_with_skill_md() {
    // pdf/SKILL.md (name pdf) with scripts/x.py (executable kept) -> one entry, two files; nested pdf/inner/SKILL.md not an entry
}
#[test] fn skill_frontmatter_follows_obots_rules() { /* name mismatch, missing description, 1025-char description, no frontmatter -> refused */ }
#[test] fn a_marketplace_lists_its_plugins() { /* two relative sources, metadata.pluginRoot "./plugins" honoured */ }
#[test] fn marketplace_sources_cannot_leave_the_repository() {
    // "../outside", "/abs" -> refused; {"source":"github","repo":"o/r"} -> refused naming "o/r" and "add it as a source"
}
#[test] fn apm_bundles_are_plugins() {
    // root plugin.json + agents/, skills/, commands/, instructions/, hooks/ + apm.lock.yaml with matching bundle_files -> apm_checked true
}
#[test] fn apm_bundle_hashes_are_checked() {
    // one changed byte -> refused naming the file; a listed file missing; an unlisted extra file; "sha256:" prefix accepted;
    // "sha512:" refused; plugin.json and apm.lock.yaml unlisted but allowed
}
#[test] fn bundle_file_keys_cannot_leave_the_plugin() { /* "../x" key -> refused */ }
#[test] fn plugin_mcp_servers_need_exact_versions() {
    // .mcp.json: npx -y pkg@1.2.3 ok; npx pkg refused; uvx --from pkg==1 tool ok; uvx --with x pkg==1 refused;
    // docker run -i --rm -e K ghcr.io/o/i:1.0 ok (tag kept for the sync to resolve); node ./server.js -> Other, ok
}
#[test] fn prompts_are_markdown_files() { /* release-notes.md -> prompt "release-notes"; README.md skipped; "Bad Name.md" refused */ }
#[test] fn hidden_characters_refuse_or_warn() { /* U+202E in a skill's script -> refused; U+200B in a prompt -> entry plus a warning with line and column */ }
#[test] fn limits_refuse_an_entry() { /* a file over 10 MiB (sparse temp file) -> refused; 5,001 files -> refused */ }
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test content_sources`
Expected: compile errors.

- [x] **Step 3: Implement the readers and wire them into `check_source`**

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-catalog
git commit -m "feat(catalog): skills, plugins (with APM bundle checks) and prompts"
```

*As built (2026-11-17):* `apm::verify_bundle(files)` checks the files
already read (no `dir`); its keys are stricter than APM's (no empty
segment). Plugins: a marketplace entry stands for a plugin without a
manifest; the manifest's `mcpServers` may also be a list; `.mcp.json` may
hold the servers without the `mcpServers` wrapper; a broken or symlinked
`marketplace.json` fails the source. Launches refuse any `npx`, `uvx` or
`docker run` option not in the lists (fail closed); `Launch` serialises
externally tagged. Skills search hidden folders (as Obot) and refuse a
symlinked `SKILL.md`; limits are in characters. Prompts skip hidden files.
`check_source` scans every entry's text files and refuses duplicates for
all kinds. 20 tests (17 in `tests/content_sources.rs`, one Unix only; 3
unit); APM pulled to `2769573f` (bundle check unchanged); workspace 493
passed. Committed as `ff5b138`.

### Task 4: The environment format

**Files:**
- Create: `crates/sekisho-catalog/src/environment.rs`
- Modify: `crates/sekisho-catalog/src/check.rs` (the `Environments` kind)
- Test: `crates/sekisho-catalog/tests/environment_format.rs`

Docs: none here; Task 8 documents the format with the API that takes it.

**Interfaces:**
- Consumes: Task 1's `EntryRef`, `Labels`; `sekisho_core::names::{EnvName,
  ModelName}`.
- Produces (`sekisho_catalog::environment`):
  - `EnvironmentDoc { api_version: String, kind: Option<String>, name:
    EnvName, description: String, notice: String, access_groups:
    Vec<String>, models: Vec<ModelName>, default_models: DefaultModels,
    small_model: Option<ModelName>, labels: Labels, mcp_servers:
    Vec<McpServerUse>, a2a_agents: Vec<EntryRef>, skills: Vec<EntryRef>,
    plugins: Vec<EntryRef>, prompts: Vec<EntryRef>, toolkits:
    Vec<EntryRef> }` (`toolkits` after `prompts` in YAML too);
    `DefaultModels { anthropic, openai, gemini: Option<ModelName> }`;
    `McpServerUse { server: EntryRef, tools: Option<Vec<String>> }`
    (serialised as a bare string when `tools` is `None`).
  - `pub const API_VERSION: &str = "sekisho/v1alpha1"` (the server's
    `api::environments::API_VERSION` re-uses it).
  - `parse_yaml(&str) -> Result<EnvironmentDoc, Vec<Problem>>` and
    `from_json_value(serde_json::Value, require_kind: bool) ->
    Result<EnvironmentDoc, Vec<Problem>>`; `Problem { field: String,
    message: String }`, every problem at once, fields named as the API
    names them (`models[1]`, `labels.cost-centre`, `mcp_servers[0].server`).
  - `EnvironmentDoc::to_yaml(&self) -> String` (fields in the order
    above, empty lists and defaults left out).
  - `EnvironmentDoc::check(&self) -> Vec<Problem>`, offline: duplicate
    models or references within a kind, a default or small model not
    listed, tool names that are empty or repeated, the reserved name
    `models`, access-group syntax (`sekisho_core::access::is_group_reference`).
    What needs the install (entries exist, formats reach, owners) is the
    store's (Task 8).
  - In `check_source(Environments, root)`: every `*.yaml`/`*.yml` under
    the folder whose `kind` is `Environment` becomes `(path, doc)` in
    `SourceCheck::environments`; a file that fails is a `Refusal`; two
    files with one name are both refused; a file with `owner` is refused
    ("owners are set in Sekisho").

- [x] **Step 1: Write the failing tests**

```rust
#[test] fn the_yaml_round_trips() { /* the Global Constraints example; parse -> to_yaml -> parse equal */ }
#[test] fn yaml_needs_api_version_and_kind() {}
#[test] fn json_may_leave_out_kind() {}
#[test] fn mcp_servers_take_a_name_or_a_name_with_tools() { /* "github" and {server: "linear@obot", tools: [a]} */ }
#[test] fn toolkits_are_listed_like_entries() { /* toolkits: [finops, data@platform] round-trip; a repeated toolkit -> problem toolkits[1] */ }
#[test] fn every_problem_is_reported_at_once() { /* bad label, unlisted default, duplicate skill -> three problems with fields */ }
#[test] fn owners_and_budgets_are_not_in_the_format() { /* owner: refused; budgets: unknown field refused */ }
#[test] fn an_environments_source_finds_environment_files() { /* two files, one other-kind YAML ignored, one broken refused, a duplicate name refused */ }
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test environment_format`
Expected: compile errors.

- [x] **Step 3: Implement `environment.rs`**

- [x] **Step 4: Run the tests**

Run: `cargo test -p sekisho-catalog && cargo clippy -p sekisho-catalog --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-catalog
git commit -m "feat(catalog): the sekisho/v1alpha1 environment format"
```

*As built (2026-11-17):* JSON is read through the YAML reader, so numbers
and booleans become text in every text field. `from_json_value` ignores a
GET answer's read-only fields, `owner` among them; YAML refuses each.
`tools: []` is refused. Check problems name each item's position in the
input even after an earlier item was refused. An `environments` source
refuses invalid YAML and symlinked files, scans for hidden characters and
sorts its refusals by path. `Problem` is `Serialize`. Task 3's placeholder
test for `environments` sources is gone. 9 tests in
`tests/environment_format.rs`; workspace 501 passed. Committed as `0ef2e6a`.

### Task 5: Catalogs in the store

**Files:**
- Create: `crates/sekisho-store/migrations/0009_catalogs.sql`, `crates/sekisho-store/src/catalog/mod.rs`, `src/catalog/sources.rs`, `src/catalog/syncs.rs`, `src/catalog/entries.rs`, `src/catalog/registries.rs`
- Modify: `crates/sekisho-store/Cargo.toml` (`sekisho-catalog`), `src/lib.rs`, `src/notify.rs` (`ChangeKind::Catalog`)
- Test: `crates/sekisho-store/tests/catalog.rs`

Docs: none (nothing reaches the API until Task 7).

**Interfaces:**
- Consumes: Tasks 1–3's names, `EntrySpec`, `CheckedEntry`, `Refusal`,
  `Warning`, `ObotVmcp`; `SecretBox`.
- Produces (`sekisho_store`):
  - Tables (0009): `catalog_sources` (id, name unique, kind, url,
    git_ref, folder, username, sealed_token, allow_private_network,
    added_by → users, applied_commit, created_at, updated_at,
    next_sync_at, claimed_until); `catalog_syncs` (id, source_id →
    cascade, started_at, finished_at, commit, outcome `ok|unchanged|failed`,
    error, report jsonb, applied_at); `catalog_entries` (id, source_id →
    restrict, kind, name, owner_id → users, applied_revision_id,
    latest_revision_id, latest_sync_id, removed_at, quarantined_at,
    quarantine_reason, quarantined_by, created_at; unique (source_id,
    kind, name)); `catalog_revisions` (id, entry_id → cascade, commit,
    digest, spec jsonb, applied_at, created_at; unique (entry_id,
    digest)); `catalog_revision_files` (revision_id → cascade, path,
    sha256 → catalog_blobs, size, executable; pk (revision_id, path));
    `catalog_blobs` (sha256 bytea pk, bytes bytea); `catalog_quarantines`
    (id, entry_id → cascade, reason, quarantined_by, quarantined_at,
    lifted_by, lifted_at); `registry_credentials` (host pk, username,
    sealed_password, updated_at).
  - `NewSource { name: SourceName, kind: SourceKind, url: SourceUrl,
    git_ref: Option<GitRef>, folder: Folder, username: Option<String>,
    token: Option<String>, allow_private_network: bool }`; `SourcePatch`
    (each field optional; `token: Option<Option<String>>` clears with
    `Some(None)`); `Source { id, name, kind, url, git_ref, folder,
    username, has_token: bool, allow_private_network, added_by,
    applied_commit, latest_sync: Option<SyncSummary>, pending: bool,
    syncing: bool }`.
  - `Store::add_source(&self, &SecretBox, NewSource, actor: Uuid) ->
    Result<Source>` (Conflict on a taken name; `next_sync_at = now`);
    `update_source(&SecretBox, &SourceName, SourcePatch)`; changing `url`
    needs the token again unless the source has none, as providers do
    (D69); `delete_source(&SourceName)` (cascades its entries and
    revisions); `get_source`, `list_sources`;
    `source_token(&SecretBox, &SourceName) -> Result<Option<String>>`.
  - `Store::claim_due_source(now, lease: Duration) ->
    Result<Option<SourceName>>` and `claim_source(&SourceName, now,
    lease) -> Result<bool>` (one replica per source: `update … set
    claimed_until = now + lease where (claimed_until is null or
    claimed_until < now) … returning`).
  - `SyncRecord { commit: Option<String>, started_at, finished_at,
    outcome: SyncOutcome /* Ok(SyncFound) | Unchanged | Failed(String) */
    }`; `SyncFound { entries: Vec<FoundEntry>, refused: Vec<Refusal>,
    warnings: Vec<Warning>, vmcps: Vec<ObotVmcp>, environments:
    serde_json::Value /* Task 10's report */ }`; `FoundEntry { kind,
    name, spec: EntrySpec, digest: String, files: Vec<TreeFile> }`.
    `Store::record_sync(&SourceName, SyncRecord, next_sync_at) ->
    Result<SyncReport>`: in one transaction, blobs inserted `on conflict
    do nothing`, entries created (owner = the source's `added_by`) or
    found, a revision per new digest, each found entry's
    `latest_revision_id` and `latest_sync_id` set, the sync row with the
    report (refused, warnings, vmcps, which entries are new, updated,
    unchanged, missing). If the source has no `applied_commit`, the sync
    is applied in the same transaction (`apply_in`). Releases the claim.
    Never stores the token. (`delete_source`'s `in_use` refusal needs
    Task 8's `environment_entries`, so Task 8 adds it and its test.)
  - `Store::apply_source(&SourceName, now) -> Result<Applied { updated:
    Vec<(EntryKind, EntryName)>, removed: Vec<(EntryKind, EntryName)> }>`:
    the latest `ok` sync's entries get `applied_revision_id =
    latest_revision_id` (revision `applied_at = now` where null); entries
    not in that sync's found or refused lists get `removed_at`; an entry
    found again loses `removed_at`; `applied_commit` and the sync's
    `applied_at` set. Notifies `Catalog` and `Environments`. Conflict when
    there is no `ok` sync.
  - `EntryKey { kind: EntryKind, source: SourceName, name: EntryName }`;
    `Entry { id, key, owner, applied: Revision, pending: Option<Revision>,
    removed_at, quarantine: Option<Quarantine> }`; `Revision { id, commit,
    digest, spec: EntrySpec, applied_at, files: Vec<FileMeta> }`;
    `FileMeta { path, sha256: String, size: u64, executable: bool }`.
    `Store::list_entries(Option<EntryKind>) -> Result<Vec<Entry>>` (files
    left empty), `get_entry(&EntryKey)`, `resolve_entry(kind, &EntryRef)
    -> Result<Uuid, ResolveError /* NotFound | Ambiguous(Vec<SourceName>)
    */>`, `entry_file(&EntryKey, path) -> Result<Vec<u8>>` (applied
    revision), `blob(sha256) -> Result<Vec<u8>>`.
  - `Store::set_entry_owner(&EntryKey, owner: Uuid)` (enabled user, else
    Validation on `owner`); `quarantine(&EntryKey, reason: &str, actor,
    now)` (Conflict if quarantined; reason 1–500 characters) and
    `lift_quarantine(&EntryKey, actor, now)` (Conflict if not), each
    writing `catalog_quarantines` and notifying `Catalog`.
  - `Store::environment_catalog(env_id) -> Result<Vec<EnvEntry>>` for
    plan 5 and Task 8: each listed entry with its applied revision,
    `quarantined` and `removed` flags.
  - `Store::set_registry_credential(&SecretBox, host, username, password)`,
    `delete_registry_credential(host)`, `registry_hosts() -> Vec<(String,
    String /* username */)>`, `registry_credential(&SecretBox, host) ->
    Option<(String, String)>`. Hosts are lowercase `host[:port]`.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-store/tests/catalog.rs (each test its own postgres:18 via sekisho-testkit)
#[tokio::test] async fn a_source_is_added_with_a_sealed_token() { /* has_token true; the row's bytes don't contain the token */ }
#[tokio::test] async fn a_first_sync_applies_itself() { /* entries' applied == latest; applied_commit set; owner = adder */ }
#[tokio::test] async fn a_later_sync_waits_for_apply() {
    // second sync with a changed skill: applied stays the first revision, pending is the new one, source.pending true;
    // apply -> applied is the new one, revision applied_at set
}
#[tokio::test] async fn refused_and_removed_entries_keep_their_revision() {
    // sync 2 refuses "a" and drops "b": after apply, "a" keeps revision 1 (not removed), "b" keeps revision 1 with removed_at
}
#[tokio::test] async fn an_unchanged_digest_makes_no_revision() {}
#[tokio::test] async fn identical_files_are_stored_once() { /* two skills sharing a file -> one blob row */ }
#[tokio::test] async fn only_one_replica_claims_a_source() { /* two concurrent claim_source -> one true */ }
#[tokio::test] async fn a_failed_sync_changes_no_entry() {}
#[tokio::test] async fn bare_references_resolve_or_name_the_sources() { /* same skill in two sources -> Ambiguous([a, b]); "pdf@a" resolves */ }
#[tokio::test] async fn quarantine_is_kept_with_its_history() { /* quarantine, lift, quarantine again: three history rows with actors */ }
#[tokio::test] async fn owners_must_be_enabled_users() {}
#[tokio::test] async fn registry_passwords_are_sealed() {}
#[tokio::test] async fn sync_reports_never_hold_the_token() { /* record a Failed whose message the caller built; the stored report has no token */ }
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-store --test catalog`
Expected: compile errors.

- [x] **Step 3: Write migration 0009 and the store functions**

Lock order as everywhere: users, then sources, then entries. `record_sync`
takes the source's row `for update`.

- [x] **Step 4: Run every store test**

Run: `cargo test -p sekisho-store`
Expected: PASS (Docker Desktop running).

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-store Cargo.lock
git commit -m "feat(store): catalog sources, syncs, entries, revisions and quarantine (migration 0009)"
```

*As built (2026-11-17):* `environment_catalog` is Task 8's, with the table
it reads. `record_sync(&SecretBox, …)` redacts the token and its Basic
value from the stored error, commit and report. `Entry.applied` is an
`Option`; entries keep their latest `path`, and a nameless refusal at that
path keeps them (not removed, not missing). `catalog_syncs.seq` orders
syncs. `delete_source` deletes entries itself; `apply_source` is Conflict
when nothing waits. Added `quarantine_history`, `FoundEntry::from_checked`.
Usernames and tokens are checked for what reaches a header. 15 tests in
`tests/catalog.rs`; workspace 516 passed. Committed as `632b9a1`.

### Task 6: The sync engine

**Files:**
- Create: `crates/sekisho-server/src/catalog/mod.rs`, `src/catalog/outbound.rs`, `src/catalog/git.rs`, `src/catalog/registry.rs`, `src/catalog/cards.rs`, `src/catalog/sync.rs`; `crates/sekisho-testkit/src/git_http.rs`, `crates/sekisho-testkit/src/registry.rs`, `crates/sekisho-testkit/src/agents.rs`
- Modify: `Cargo.toml` (reqwest `rustls-no-provider`, `rustls` with `ring`), `crates/sekisho-server/Cargo.toml`, `src/main.rs` (install the provider; start the scheduler), `src/app.rs` (`Settings::catalog`), `src/config.rs` (`SEKISHO_CATALOG_SYNC_INTERVAL`, `SEKISHO_E2E_PLAIN_HTTP`), `crates/sekisho-store/src/address.rs` (`resolve_checked`), `crates/sekisho-testkit/src/lib.rs`, `crates/sekisho-testkit/Cargo.toml`, `Dockerfile` (`git`, `ca-certificates`)
- Test: `crates/sekisho-server/tests/catalog_sync.rs`, unit tests in `catalog/git.rs` and `catalog/registry.rs`
- Docs: `docs/running.md`

**Interfaces:**
- Consumes: Tasks 1–5.
- Produces (`sekisho_store::address`):
  `resolve_checked(host: &url::Host, port: u16, allow_private: bool) ->
  Result<Vec<SocketAddr>, String>`; `check_destination` becomes a wrapper
  that drops the addresses (its tests unchanged).
- Produces (`sekisho_server::catalog`):
  - `outbound::Outbound { allow_plain_http: bool }` with `get(&self, url:
    &Url, allow_private: bool, headers: HeaderMap, limit: usize) ->
    Result<Fetched { status, headers, body: Vec<u8> }, String>`,
    `head(…)` and `send(&self, method, url, allow_private, headers, body,
    limit)` for Task 10; each call resolves and checks, builds a client
    with `resolve_to_addrs`, `redirect::Policy::none()`, 30 s timeout, and
    reads at most `limit` bytes.
  - `git::Git { program: PathBuf, allow_plain_http: bool }` with
    `ls_remote(&self, src: &GitSource<'_>) -> Result<String /* 40 hex */,
    GitError>` and `checkout(&self, src: &GitSource<'_>, dest: &Path) ->
    Result<String /* commit */, GitError>`; `GitSource { url: &SourceUrl,
    git_ref: Option<&GitRef>, username: &str, token: Option<&str>, pin:
    SocketAddr }`; `GitError` carries a message with no secret.
    `ls_remote` without a ref reads `HEAD`.
  - `registry::resolve_digest(out: &Outbound, image: &ImageRef, creds:
    Option<(String, String)>, allow_private: bool) -> Result<String,
    String>`: `HEAD https://<registry>/v2/<repo>/manifests/<tag>` with
    `Accept` for the OCI index and manifest and Docker's manifest list and
    v2 manifest; on 401 the `WWW-Authenticate: Bearer
    realm=…,service=…,scope=…` token flow (Basic with credentials when
    held), then once again; the answer's `Docker-Content-Digest`, which
    must be `sha256:<64 hex>`.
  - `cards::fetch_card(out, spec: &A2aAgentSpec, allow_private) ->
    Result<PinnedCard, String>` per design 9.8 (D163), through
    `sekisho_catalog::card::check_card`.
  - `sync::sync_source(state: &AppState, name: &SourceName, force: bool)
    -> Result<SyncReport, ApiError>`: claim (Conflict "a sync is running"
    for an on-demand sync of a claimed source), resolve and check the
    host, `ls_remote`; when the commit equals the latest sync's and the
    kind isn't `catalog`, record `Unchanged`; otherwise `checkout` into a
    temporary folder, `check_source_with`, then for `catalog` sources and
    plugins resolve every image tag (`McpRuntime::Container`,
    `Launch::Docker`) with the registry credential for its host, and
    fetch every agent's card; an entry whose lookup fails becomes a
    `Refusal`; record. The `environments` kind hands the check to Task
    10's applier (a no-op until then).
  - `sync::start_scheduler(state: AppState, every: Duration) ->
    JoinHandle<()>`: every 30 s, `claim_due_source` and sync it; next due
    time is `every` after it finishes (one minute for `environments`).
  - `Settings.catalog: CatalogSettings { sync_every: Duration /* default
    1 h */, allow_plain_http: bool, git_program: PathBuf /* "git" */ }`.
- Produces (`sekisho_testkit`): `git_http::serve(root: PathBuf) ->
  axum::Router` (smart HTTP through `git http-backend` as a CGI, under
  `/git/`) and `git_http::Repo::create(root, name)` with `commit(files:
  &[(&str, &[u8])], message) -> String` and `branch(name)`;
  `registry::router(images: Arc<Mutex<HashMap<String /* repo:tag */,
  String /* digest */>>>, require_token: bool) -> Router` under `/v2/`
  and `/token`; `agents::router(cards: Arc<Mutex<HashMap<String,
  Value>>>) -> Router` serving `/a2a/{agent}/.well-known/agent-card.json`.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/catalog_sync.rs: postgres:18, a temp bare repo served by sekisho_testkit::git_http on 127.0.0.1,
// sources with allow_private_network and Settings.catalog.allow_plain_http
#[tokio::test] async fn a_skills_source_syncs_and_applies_itself() {}
#[tokio::test] async fn a_new_commit_is_found_and_waits() { /* commit again, sync: pending; nothing applied */ }
#[tokio::test] async fn an_unmoved_ref_is_unchanged() { /* skills source: outcome unchanged, no checkout */ }
#[tokio::test] async fn a_ref_and_a_folder_choose_what_is_read() { /* ref "release", folder "skills" */ }
#[tokio::test] async fn image_tags_resolve_to_digests() { /* containerized ghcr-like image on the testkit registry: spec's image carries the digest; with require_token the token flow is used */ }
#[tokio::test] async fn a_moved_tag_is_an_update() { /* change the registry's digest, sync: new revision pending */ }
#[tokio::test] async fn an_unresolvable_image_refuses_its_entry() {}
#[tokio::test] async fn agent_cards_are_pinned() { /* card served by testkit agents: pinned in the spec; changed card -> pending update; 404 at first sync -> refused */ }
#[tokio::test] async fn the_v02_card_path_is_tried_after_a_404() {}
#[tokio::test] async fn git_goes_only_to_the_checked_address() {
    // a source on 127.0.0.1 without allow_private_network: failed, "needs allow_private_network", git never ran (the repo server saw no request);
    // https://169.254.169.254/r.git (an address literal) is refused even with allow_private_network
}
#[tokio::test] async fn outside_fetches_never_follow_redirects_or_reach_metadata() { /* card URL answering 302 to another host: refused, the target saw nothing */ }
#[tokio::test] async fn the_token_never_appears_in_errors_or_argv() {
    // a source with token "s3cr3t-token" on a repo that answers 401: the stored error and the logs (tracing test subscriber) lack it;
    // git::Git's argv builder (unit test) never contains it
}
#[tokio::test] async fn a_huge_repository_is_stopped() { /* git::Git with a 1 MiB test limit on a 2 MiB commit: GitError names the limit */ }
#[tokio::test] async fn the_scheduler_syncs_due_sources() { /* sync_every 1 s in the test */ }
// unit tests in catalog/git.rs
#[test] fn every_git_call_is_hardened() { /* the built argv starts with the -c pins, ends "-- <url>", has no token; env has GIT_CONFIG_* */ }
// crates/sekisho-server/src/config.rs
#[test] fn plain_http_needs_an_e2e_build() { /* as the bare route's test */ }
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test catalog_sync`
Expected: compile errors.

- [x] **Step 3: Implement the testkit servers, `resolve_checked`, `Outbound`, `Git`, the registry and card lookups, `sync_source` and the scheduler**

Install `rustls::crypto::ring::default_provider()` once in `main` (and in
the test helper that builds `AppState`); reqwest's `rustls-no-provider`
uses it. The size watcher sums file sizes under the destination every
500 ms (the test can lower its limit through `Git::with_limit`). The
testkit's CGI passes `GIT_PROJECT_ROOT`, `GIT_HTTP_EXPORT_ALL=1`,
`PATH_INFO`, `QUERY_STRING`, `REQUEST_METHOD`, `CONTENT_TYPE`,
`HTTP_GIT_PROTOCOL` and the body, and turns `Status:` into the answer's
status.

- [x] **Step 4: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 5: Docs**

`docs/running.md`: under "What it needs", `git` 2.31 or later on the
server (in the image), and that Sekisho reaches Git hosts, container
registries and A2A agents itself; under "Settings",
`SEKISHO_CATALOG_SYNC_INTERVAL` (default `1h`, its syntax as the other
durations) and, for e2e builds only, `SEKISHO_E2E_PLAIN_HTTP`. Write from
the code as built.

- [x] **Step 6: Build the image**

Run: `docker build -t sekisho-check .` (or the vendored build of
`CLAUDE.local.md` when Norton blocks crates), then
`docker run --rm --entrypoint git sekisho-check --version`.
Expected: a git version, from the image's `git` package.

- [x] **Step 7: Pin and commit**

Run `pin-versions.sh --lock --since HEAD` and apply its pins, then:

```bash
git add Cargo.toml Cargo.lock Dockerfile crates/sekisho-server crates/sekisho-store/src/address.rs crates/sekisho-testkit docs/running.md
git commit -m "feat(server): sync catalog sources with hardened git, digests and pinned agent cards"
```

*As built (2026-11-17):* outside requests use hyper and hyper-rustls with
ring and the platform verifier passed to that client alone, not reqwest's
`rustls-no-provider`, which would make every reqwest client in the
workspace panic without a process-wide provider; reqwest stays plain HTTP.
`GitSource` takes `pins: &[SocketAddr]`. git 2.37 or later is needed
(`http.curloptResolve`); the image has 2.47.3. Git's environment is
cleared to an allowlist; `core.fsmonitor=false`, `http.sslVerify=true` and
`init.templateDir=` are added. A sync is Unchanged only for skills,
prompts and environments, and only when its settings haven't changed since
(`Source.updated_at`). `SEKISHO_CATALOG_SYNC_INTERVAL` takes `30m`, `1h`,
`1d`, from 1m to 7d. New test `git_pins_the_checked_address`. 15 tests in
`tests/catalog_sync.rs`, unit tests in `git`, `registry`, `config`,
`address`; workspace 538 passed. Image built offline from vendored crates
(Norton). Committed as `1714f8c`.

### Task 7: The catalog API, owners and offboarding

**Files:**
- Create: `crates/sekisho-server/src/api/catalog_sources.rs`, `src/api/catalog_entries.rs`, `src/api/registry_credentials.rs`; `docs/catalogs.md`
- Modify: `crates/sekisho-server/src/api/mod.rs` (routes), `src/api/users.rs` (offboarding answer), `crates/sekisho-store/src/offboarding.rs`
- Test: `crates/sekisho-server/tests/catalog_api.rs`, `crates/sekisho-store/tests/people.rs` (offboarding)
- Docs: `docs/catalogs.md` (new), `docs/api.md`, `docs/README.md`, `docs/people-and-sign-in.md`, `README.md` (docs index line only)

**Interfaces:**
- Consumes: Tasks 5 and 6.
- Produces (admin routes; answers in the API's conventions):

  | Route | Does |
  |---|---|
  | `GET`, `POST /api/v1/catalog-sources` | List; add `{name, kind, url, ref?, folder?, username?, token?, allow_private_network?}` → 201, then a sync starts in the background |
  | `GET`, `PATCH`, `DELETE /api/v1/catalog-sources/{name}` | Read (never the token: `has_token`), change, delete (409 `in_use`) |
  | `POST /api/v1/catalog-sources/{name}/sync` | 202; 409 `conflict` while one runs |
  | `GET /api/v1/catalog-sources/{name}/syncs/latest` | The latest sync's report: commit, outcome, error, entries new/updated/unchanged/missing, refused (path, kind, name, reason), warnings |
  | `POST /api/v1/catalog-sources/{name}/apply` | Apply the latest sync: `{updated, removed}`; 409 when there's nothing to apply |
  | `POST /api/v1/catalog-sources/import-obot` | `{urls: [...], token?}` → 201 `{sources: [...]}` (kind `catalog`; Obot's URL forms, D176; names `obot-<repo>`, then `-2`, `-3`… when taken) |
  | `GET /api/v1/catalog/{kind}` | Entries of a kind (`mcp-servers`, `a2a-agents`, `skills`, `plugins`, `prompts`), with source, owner, quarantine, removed, pending |
  | `GET`, `PATCH /api/v1/catalog/{kind}/{source}/{name}` | An entry with its applied and pending revisions (spec, files with size and SHA-256) and the environments that list it; change `{owner}` |
  | `GET /api/v1/catalog/{kind}/{source}/{name}/files/{*path}` | A file of the applied revision, `application/octet-stream` |
  | `POST`, `DELETE /api/v1/catalog/{kind}/{source}/{name}/quarantine` | Quarantine `{reason}` (409 if already); lift (409 if not) |
  | `GET /api/v1/registry-credentials`, `PUT`, `DELETE /api/v1/registry-credentials/{host}` | Hosts and usernames; set `{username, password}`; delete |

- Produces (`sekisho_store`): `Offboarded` gains `handed_over_entries:
  Vec<EntryKey>`; offboarding refuses without `new_owner` when the person
  owns environments or entries, and hands both over. The users API's
  offboarding answer gains `handed_over_entries` as `"<kind>/<source>/<name>"`.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/catalog_api.rs (a signed-in admin, a git_http repo on 127.0.0.1)
#[tokio::test] async fn an_admin_adds_a_source_and_sees_its_entries() { /* POST, wait for latest sync ok, GET /catalog/skills lists it */ }
#[tokio::test] async fn people_who_are_not_admins_are_forbidden() {}
#[tokio::test] async fn sources_never_answer_their_token() { /* POST with token; GET, list, PATCH and syncs/latest bodies lack it */ }
#[tokio::test] async fn invalid_sources_are_refused_per_field() { /* ssh URL, "--x" ref, "../" folder, unknown kind, name "environments" -> 422 with fields */ }
#[tokio::test] async fn apply_moves_an_update_to_environments() { /* new commit, sync, entry pending; apply; applied revision changed */ }
#[tokio::test] async fn a_running_sync_conflicts() {}
#[tokio::test] async fn obot_urls_become_catalog_sources() {
    // "https://github.com/obot-platform/mcp-catalog" -> url https://github.com/obot-platform/mcp-catalog.git, no ref;
    // ".../mcp-catalog/release" -> ref "release"; "https://git.example.com/a/b.git/dev" -> ref dev; "ssh://..." -> 422
    // (sources are added with a sync that will fail offline: only the source rows are checked here)
}
#[tokio::test] async fn entries_show_files_and_serve_them() {}
#[tokio::test] async fn quarantine_and_lift() { /* 409s for the wrong order; entry shows reason, who, when */ }
#[tokio::test] async fn registry_credentials_never_answer_the_password() {}
// crates/sekisho-store/tests/people.rs
#[tokio::test] async fn offboarding_hands_over_catalog_entries() {}
#[tokio::test] async fn offboarding_without_a_new_owner_is_refused_for_entry_owners() {}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test catalog_api && cargo test -p sekisho-store --test people`
Expected: compile errors, then failures.

- [x] **Step 3: Implement the routes and the offboarding change**

- [x] **Step 4: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 5: Docs**

- `docs/catalogs.md` (new): sources and their kinds; what each kind reads
  (Obot's YAML and `.obotcatalogs`, Sekisho's format with an example of
  each kind, skills, marketplaces and plugins, APM bundles and the hash
  check, prompts); sync, the first sync applying itself, apply, refused
  and removed entries; exact versions and image digests; agent cards;
  hidden characters; limits; credentials, `allow_private_network` and
  registry credentials; importing Obot catalogs; owners; quarantine and
  what it does today (environments keep listing; the gateway part comes
  with MCP and A2A routes). Every status, field and limit from the code.
- `docs/api.md`: every new route in the table, linking `catalogs.md`
  anchors.
- `docs/README.md`: the page in the table; catalogs leave the "doesn't
  exist yet" sentence (MCP servers and A2A agents still can't be called).
- `docs/people-and-sign-in.md`: offboarding hands over catalog entries,
  and refuses without a new owner when the person owns any.
- `README.md`: nothing beyond the docs table if it lists pages.

- [x] **Step 6: Commit**

```bash
git add crates/sekisho-server crates/sekisho-store/src/offboarding.rs crates/sekisho-store/tests/people.rs docs/catalogs.md docs/api.md docs/README.md docs/people-and-sign-in.md
git commit -m "feat(api): catalog sources, entries, quarantine and registry credentials; offboarding hands over entries"
```

### Task 7b: Toolkits

Added 2026-11-17, after Task 2, for the owner's D181–D183 (our calls
D184–D186; design 9.9 "Toolkits"). Built before Task 8, so environments
list toolkits from the start.

**Files:**
- Create: `crates/sekisho-store/migrations/0010_toolkits.sql`, `crates/sekisho-store/src/catalog/toolkits.rs`, `crates/sekisho-catalog/tests/fixtures/catalog/toolkits/`
- Modify: `crates/sekisho-catalog/src/names.rs` (`EntryKind::Toolkit`), `src/model.rs` (`EntrySpec::Toolkit`), `src/sekisho_format.rs` (`kind: Toolkit`); `crates/sekisho-store/src/catalog/syncs.rs` (binding in `record_sync`), `src/catalog/entries.rs`, `src/catalog/sources.rs` (`in_use`); `crates/sekisho-server/src/api/catalog_entries.rs`
- Test: `crates/sekisho-catalog/tests/catalog_source.rs`, `crates/sekisho-store/tests/catalog.rs`, `crates/sekisho-server/tests/catalog_api.rs`
- Docs: `docs/catalogs.md` (toolkits: the format with an example, binding, apply, quarantine), `docs/api.md`

**Interfaces:**
- Consumes: Task 1's `EntryRef`; Task 2's `sekisho_format` and
  `CheckedEntry`; Task 5's `record_sync`, `apply_source`, `resolve_entry`,
  `quarantine`, `delete_source`; Task 7's entry routes.
- Produces (`sekisho_catalog`):
  - `EntryKind::Toolkit` (`toolkit`, path segment `toolkits`), listed in
    `SourceKind::Catalog.entry_kinds()` after `A2aAgent`.
  - `model::ToolkitSpec { description: String, mcp_servers:
    Vec<ToolkitServer { server: EntryRef, tools: Option<Vec<String>> }>,
    a2a_agents: Vec<EntryRef>, skills: Vec<EntryRef>, plugins:
    Vec<EntryRef>, prompts: Vec<EntryRef> }` and `EntrySpec::Toolkit`. The
    spec keeps references as written; their bindings live in the store,
    outside the digest.
  - Sekisho's format gains `kind: Toolkit`: `name`, `description`,
    `mcp_servers` (a string, or `{server, tools}` as environments write
    them), `a2a_agents`, `skills`, `plugins`, `prompts`. Unknown fields
    are refused, `models` (D182) and `toolkits` (D185) among them, with a
    reason naming the rule. Also refused: a toolkit with no member, a
    member repeated within its kind, a tool name empty or repeated.
- Produces (`sekisho_store`):
  - 0010: `catalog_toolkit_members (revision_id → catalog_revisions on
    delete cascade, kind, position, written text /* as in the spec */,
    entry_id → catalog_entries on delete cascade, tools text[] /* null =
    all */, primary key (revision_id, kind, entry_id))`.
  - `record_sync` binds each new toolkit revision once the sync's own
    entries exist, through `resolve_entry`. A reference with no entry, or
    one in several sources, refuses the toolkit in that sync's report
    (`Refusal { kind: Some(Toolkit), reason: "no skill named x" | "x is in
    sources a, b: write x@a or x@b" }`), as a sync refuses any entry: no
    revision is made, so environments keep the applied one. A revision
    with an unchanged digest keeps the bindings it has, so a later second
    source changes nothing (D185).
  - `ToolkitMember { kind, written: String, key: EntryKey, tools:
    Option<Vec<String>> }`; `Store::toolkit_members(revision_id) ->
    Result<Vec<ToolkitMember>>`; `Entry` gains `toolkits: Vec<EntryKey>`
    (the toolkits whose applied revision lists it).
  - `delete_source` answers `InUse` when an applied or pending toolkit
    revision lists one of its entries, naming the toolkit (bindings of
    older revisions cascade).
- Produces (API): `toolkits` is a kind segment of Task 7's entry routes
  (`GET /api/v1/catalog/toolkits`, …, quarantine included). A toolkit's
  answer gains `members` for the applied and the pending revision
  (`[{kind, reference, source, name, tools, quarantined, removed}]`); every
  entry's answer gains `toolkits` (`["<source>/<name>"]`).

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-catalog/tests/catalog_source.rs (fixtures/catalog/toolkits/)
#[test] fn toolkits_list_entries_of_every_kind() { /* finops: a server with tools, one without, an agent, a skill@source, a plugin, a prompt */ }
#[test] fn toolkits_cannot_hold_models_or_toolkits() { /* models: [..] and toolkits: [..] each refused, reasons name the rule */ }
#[test] fn empty_and_repeating_toolkits_are_refused() {}
// crates/sekisho-store/tests/catalog.rs
#[tokio::test] async fn toolkit_members_are_bound_at_sync() { /* members of the source and of another source, by ID */ }
#[tokio::test] async fn toolkit_references_stay_bound() { /* bare "pdf"; source b adds pdf; re-sync, same digest: still a's pdf */ }
#[tokio::test] async fn a_toolkit_naming_no_entry_or_two_is_refused() { /* the report says why; the applied revision stays */ }
#[tokio::test] async fn a_toolkit_update_waits_for_apply() { /* a member added upstream: pending until apply_source */ }
#[tokio::test] async fn a_source_a_toolkit_uses_cannot_be_deleted() {}
// crates/sekisho-server/tests/catalog_api.rs
#[tokio::test] async fn toolkits_show_members_and_entries_their_toolkits() {}
#[tokio::test] async fn a_toolkit_can_be_quarantined() {}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-catalog --test catalog_source && cargo test -p sekisho-store --test catalog && cargo test -p sekisho-server --test catalog_api`
Expected: compile errors (`EntryKind::Toolkit`, `ToolkitSpec`, `toolkit_members`).

- [x] **Step 3: The library: the kind, the spec and `kind: Toolkit`**

- [x] **Step 4: 0010, binding in `record_sync`, `toolkit_members`, `in_use`, the API**

- [x] **Step 5: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 6: Docs**

`docs/catalogs.md`: what a toolkit is, a full example, references and
`name@source`, when references are bound and that they stay bound, that a
change waits for apply, quarantine, why a source can't be deleted while a
toolkit lists its entries. `docs/api.md`: `toolkits` among the kinds,
`members` and `toolkits` in entry answers.

```yaml
apiVersion: sekisho/v1alpha1
kind: Toolkit
name: finops
description: Cloud cost questions and reports.
mcp_servers:
  - aws-cost-explorer
  - server: github
    tools: [search_issues, get_issue]
a2a_agents: [cost-analyst]
skills: [finops-report]
plugins: [focus-export@platform-plugins]
prompts: [monthly-review]
```

- [x] **Step 7: Commit**

```bash
git add crates/sekisho-catalog crates/sekisho-store crates/sekisho-server docs/catalogs.md docs/api.md
git commit -m "feat(catalog): toolkits, reusable sets of catalog entries (migration 0010)"
```

### Task 8: Environments list catalog entries, toolkits, default models and labels

**Files:**
- Create: `crates/sekisho-store/migrations/0011_environment_catalog.sql`
- Modify: `crates/sekisho-store/src/environments.rs`, `src/catalog/entries.rs` (InUse), `crates/sekisho-server/src/api/environments.rs`, `src/api/mod.rs` (`PATCH`)
- Test: `crates/sekisho-store/tests/environments_keys.rs`, `crates/sekisho-server/tests/api.rs`
- Docs: `docs/environments-and-keys.md`, `docs/api.md`, `docs/catalogs.md`

**Interfaces:**
- Consumes: Task 4's `EnvironmentDoc`; Task 5's `resolve_entry`,
  `environment_catalog`; Task 7b's `toolkit_members`; `reaches_format`.
- Produces:
  - 0011: `environments` gains `labels jsonb not null default '{}'`,
    `default_anthropic_model_id`, `default_openai_model_id`,
    `default_gemini_model_id`, `small_model_id` (→ models, `on delete
    restrict`), `git_path text`; `environment_entries (environment_id →
    cascade, entry_id → catalog_entries restrict, kind, position, written
    text /* the reference as saved */, tools text[] /* null = all */, pk
    (environment_id, entry_id))`.
  - `EnvironmentSpec` gains `default_models: DefaultModels`, `small_model:
    Option<ModelName>`, `labels: Labels`, `mcp_servers: Vec<McpServerUse>`,
    `a2a_agents`, `skills`, `plugins`, `prompts`, `toolkits: Vec<EntryRef>`
    (`environment_entries` rows of kind `toolkit`, `tools` null).
    `Environment` gains `entries: Vec<EnvEntry { kind, written: String,
    key: EntryKey, tools: Option<Vec<String>>, quarantined: bool, removed:
    bool }>` and `effective_defaults: EffectiveDefaults { anthropic,
    openai, gemini, small: Option<ModelName> }`.
  - `environment_catalog(env_id)` answers what the environment delivers
    (D186): its own entries and the entries of its unquarantined toolkits'
    applied revisions, each entry once, as `Delivered { key, revision,
    tools: Option<Vec<String>> /* the union; None if any grant allows
    all */, listed: bool /* by the environment itself */, via:
    Vec<EntryKey> /* toolkits */, quarantined, removed }`. A quarantined
    toolkit brings nothing; what the environment lists itself or gets
    from another toolkit stays. Plan 5 renders from it and plan 4
    delivers from it.
  - `upsert_environment` validates with `EnvironmentDoc::check` plus: each
    reference resolves (`no <kind> named x`, or `x is in sources a, b:
    write x@a or x@b`); a newly added entry is neither quarantined nor
    removed (one already listed may stay); defaults reach their format.
    On save, a reference already listed keeps its stored entry ID when
    written the same way (D167), so a later second source changes
    nothing.
  - `Store::set_environment_owner(&EnvName, owner)` (both modes).
  - API: the PUT body and GET answer gain `default_models`, `small_model`,
    `labels`, `mcp_servers` (string or `{server, tools}`), `a2a_agents`,
    `skills`, `plugins`, `prompts`, `toolkits` and, read-only,
    `effective_default_models`, `catalog_status` (`[{kind, reference,
    source, name, quarantined, removed}]`, toolkits included) and
    `delivered` (`[{kind, source, name, tools, via}]`); `kind` accepted. `PUT` with `Content-Type:
    application/yaml` parses YAML; `GET` with `Accept: application/yaml`
    answers `EnvironmentDoc::to_yaml`. `PATCH
    /api/v1/environments/{name}` takes `{owner}` only.
  - Deleting a catalog source or a model listed as a default is refused
    with `in_use`.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-store/tests/environments_keys.rs
#[tokio::test] async fn environments_list_catalog_entries() { /* each kind, order kept, tools kept */ }
#[tokio::test] async fn a_bare_name_in_two_sources_is_refused() { /* message names both sources */ }
#[tokio::test] async fn a_saved_reference_stays_bound() { /* save "pdf"; add source b with pdf; re-save the same spec: still a's entry */ }
#[tokio::test] async fn toolkit_entries_reach_the_environment_once() { /* github listed and in two toolkits: one Delivered, via both */ }
#[tokio::test] async fn allow_lists_from_toolkits_are_unioned() { /* [a] + [b] -> [a, b]; [a] + all -> all */ }
#[tokio::test] async fn a_quarantined_toolkit_drops_only_what_it_alone_brings() {}
#[tokio::test] async fn quarantined_and_removed_entries_cannot_be_added_but_stay() {}
#[tokio::test] async fn defaults_must_be_listed_and_reach_their_format() {
    // openai default = an Anthropic-provider Claude model -> refused (Responses can't reach it); a Gemini default on OpenAI -> refused
}
#[tokio::test] async fn effective_defaults_fall_back_to_the_first_reachable_model() {
    // models [claude (anthropic kind), gpt (openai kind)], none named: anthropic -> claude, openai -> gpt, gemini -> None,
    // small -> None (plan 4 falls back to each tool's default model); with small_model named: that model
}
#[tokio::test] async fn labels_are_stored_and_checked() {}
#[tokio::test] async fn a_source_with_listed_entries_cannot_be_deleted() {}
// crates/sekisho-server/tests/api.rs
#[tokio::test] async fn an_environment_round_trips_as_yaml() { /* PUT YAML, GET YAML equal; GET JSON then PUT it back unchanged */ }
#[tokio::test] async fn yaml_with_an_owner_is_refused() {}
#[tokio::test] async fn the_owner_changes_with_patch() {}
#[tokio::test] async fn environments_made_before_plan_3_still_load() { /* a row from 0010's shape: empty lists, no defaults */ }
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-store --test environments_keys && cargo test -p sekisho-server --test api`
Expected: failures and compile errors.

- [x] **Step 3: Write 0011, the store changes and the API**

- [x] **Step 4: Run every test, the e2e build included**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo build -p sekisho-e2e --tests`
Expected: PASS (e2e helpers that build environment bodies still compile).

- [x] **Step 5: Docs**

`docs/environments-and-keys.md`: the new fields with a full JSON and YAML
example; references and `name@source`; toolkits, and what the environment
delivers from them (`delivered`: each entry once, allow-lists unioned); default models, how they're
checked and how they fall back (`effective_default_models`); labels and
their rules; `catalog_status`; YAML in and out; `PATCH` for the owner.
`docs/api.md`: the `PATCH` route and the YAML content types.
`docs/catalogs.md`: environments that list an entry keep it when it's
quarantined or removed; new ones can't add it.

- [x] **Step 6: Commit**

```bash
git add crates/sekisho-store crates/sekisho-server docs/environments-and-keys.md docs/api.md docs/catalogs.md
git commit -m "feat(environments): catalog entries, default models and labels; YAML in and out (migration 0011)"
```

### Task 9: Environments from Obot's virtual servers

**Files:**
- Create: `crates/sekisho-server/src/api/obot_vmcps.rs`
- Modify: `crates/sekisho-server/src/api/mod.rs`, `crates/sekisho-store/src/catalog/syncs.rs` (read offers)
- Test: `crates/sekisho-server/tests/catalog_api.rs`
- Docs: `docs/catalogs.md`, `docs/api.md`

**Interfaces:**
- Consumes: Task 2's `ObotVmcp` (kept in the latest applied sync's
  report); Task 8's `upsert_environment`.
- Produces:
  - `GET /api/v1/catalog-sources/{name}/vmcps`: the applied sync's offers
    `[{key, display_name, description, servers: [{server, tools}],
    differences: [...], missing: [...]}]`, where `missing` names
    components whose server isn't an applied entry of the source (refused
    or absent).
  - `POST /api/v1/catalog-sources/{name}/vmcps/{key}/environment` with
    `{name, access_groups?, models?}` → 201 `{environment, differences,
    missing}`: an environment whose `mcp_servers` are the offer's servers
    as `server@source` with their tools, and whose `description` is the
    offer's; missing components are left out and listed. Conflict when
    the environment exists; refused in Git mode (Task 10 adds the check).

- [x] **Step 1: Write the failing tests**

```rust
#[tokio::test] async fn vmcp_offers_are_listed_with_differences() {}
#[tokio::test] async fn an_offer_becomes_an_environment() { /* servers with tool lists, @source references; differences returned */ }
#[tokio::test] async fn components_without_an_entry_are_left_out_and_listed() {}
#[tokio::test] async fn an_existing_environment_is_never_overwritten() {}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test catalog_api`
Expected: failures.

- [x] **Step 3: Implement**

- [x] **Step 4: Run every test**

Run: `cargo test --workspace`
Expected: PASS.

- [x] **Step 5: Docs**

`docs/catalogs.md`: "Importing Obot catalogs" gains virtual servers, what
carries over and what is listed as a difference. `docs/api.md`: both
routes.

- [x] **Step 6: Commit**

```bash
git add crates/sekisho-server crates/sekisho-store/src/catalog docs/catalogs.md docs/api.md
git commit -m "feat(api): environments from Obot virtual MCP servers"
```

### Task 10: Git mode

**Files:**
- Create: `crates/sekisho-server/src/catalog/git_mode.rs`, `src/catalog/github.rs`, `src/api/git_mode.rs`; `crates/sekisho-store/src/catalog/git_mode.rs`; `crates/sekisho-testkit/src/github.rs`
- Create also: `crates/sekisho-store/migrations/0012_git_mode.sql`
- Modify: `crates/sekisho-server/src/catalog/sync.rs` (the `environments` kind), `src/api/environments.rs` (refusals), `src/api/obot_vmcps.rs` (refusal), `src/api/mod.rs`
- Test: `crates/sekisho-server/tests/git_mode.rs`
- Docs: `docs/environments-and-keys.md` (a "Git mode" section), `docs/api.md`, `docs/catalogs.md` (the `environments` kind)

**Interfaces:**
- Consumes: Task 4's `SourceCheck::environments`; Tasks 5, 6 and 8.
- Produces:
  - 0012: `git_mode (singleton boolean primary key default true check
    (singleton), source_id → catalog_sources on delete cascade,
    github_api_url text not null, sealed_github_token bytea not null,
    enabled_by → users, enabled_at)`.
  - Store: `enable_git_mode(&SecretBox, GitModeSettings { url, git_ref,
    folder, username, token, allow_private_network, github_api_url,
    github_token }, actor) -> Result<GitMode>` (adds or replaces the
    `environments` source named `environments`), `disable_git_mode()`
    (deletes the source; environments stay, `git_path` cleared),
    `git_mode() -> Result<Option<GitMode>>`, `github_token(&SecretBox)`;
    `apply_git_environment(spec: EnvironmentSpec, git_path: &str, owner:
    Uuid) -> Result<Environment>` (keeps a stored owner; validation as a
    save); `set_git_paths_missing(names_found) -> Vec<EnvName>` (the
    environments whose `git_path` is set but weren't found).
  - Server: the `environments` sync applies every found document (D175),
    recording in the sync report `{applied: [names], refused: [{path,
    name, fields}], not_in_git: [names]}`; it runs every minute.
  - `github::GitHub { api: Url, token, out: Outbound }` with
    `propose(&self, repo: &RepoPath /* owner/name */, base: Option<&str>,
    path: &str, content: Option<String> /* None deletes */, title: &str,
    body: &str) -> Result<PullRequest { number: u64, url: String },
    String>`: `GET /repos/{o}/{r}` (`default_branch`) when no base, `GET
    /repos/{o}/{r}/git/ref/heads/{base}` (`object.sha`), `POST
    /repos/{o}/{r}/git/refs` (`refs/heads/sekisho/<env>-<8 hex>`), `GET
    /repos/{o}/{r}/contents/{path}?ref=<branch>` (`sha`, 404 = new), `PUT`
    or `DELETE /repos/{o}/{r}/contents/{path}` (`message`, base64
    `content`, `sha`, `branch`), `POST /repos/{o}/{r}/pulls` (`title`,
    `head`, `base`, `body`); headers per Global Constraints. `RepoPath`
    comes from the source URL's last two segments without `.git`.
  - API: `GET`, `PUT`, `DELETE /api/v1/git-mode` (`PUT` body: `{url, ref?,
    folder?, username?, token?, allow_private_network?, github_api_url?,
    github_token}`; `github_api_url` defaults to `https://api.github.com`
    for `github.com` and is required otherwise; tokens never answered);
    `POST /api/v1/environments/{name}/proposals` with `{environment}`
    (JSON or YAML document, checked as a save would, without saving) or
    `{delete: true}` → 201 `{number, url}`; the pull request's body names
    the proposing admin's email and says it was proposed in Sekisho; path
    is the environment's `git_path`, else `<folder>/<name>.yaml`.
  - While Git mode is on: `PUT /api/v1/environments/{name}` and the vMCP
    route → 409 `conflict` "environments are kept in Git: propose the
    change with POST /api/v1/environments/{name}/proposals"; `DELETE` of
    one with a `git_path` → the same; `DELETE` of one without (gone from
    Git, or made before Git mode) works.
- Produces (`sekisho_testkit::github`): `router(repos_root: PathBuf) ->
  Router` that implements those six calls against the `git_http` bare
  repos (with `git` plumbing) and `POST /_github/{o}/{r}/pulls/{n}/merge`
  for tests; it records requests and checks the version header.

- [x] **Step 1: Write the failing tests**

```rust
// crates/sekisho-server/tests/git_mode.rs (git_http + testkit github on 127.0.0.1)
#[tokio::test] async fn git_mode_applies_the_repository() { /* two environment files -> both exist, owned by the admin who enabled it */ }
#[tokio::test] async fn each_new_commit_is_applied() { /* change a file, sync: applied without apply */ }
#[tokio::test] async fn a_bad_file_keeps_its_environment() { /* invalid default model -> refused with fields; the old version stays */ }
#[tokio::test] async fn a_sync_never_deletes_an_environment() { /* remove a file -> not_in_git lists it; it still exists; DELETE works */ }
#[tokio::test] async fn the_api_refuses_edits_in_git_mode() { /* PUT, DELETE of a git env, vMCP create -> 409; PATCH owner works */ }
#[tokio::test] async fn a_proposal_opens_a_pull_request() {
    // POST proposals: the mock saw the version header, a new branch, the YAML at environments/<name>.yaml, a PR naming the admin's email;
    // merging it and syncing applies it
}
#[tokio::test] async fn a_proposal_is_checked_first() { /* an unknown model -> 422, nothing reached the mock */ }
#[tokio::test] async fn a_delete_proposal_removes_the_file() {}
#[tokio::test] async fn turning_git_mode_off_keeps_the_environments() {}
#[tokio::test] async fn the_github_token_is_never_answered() {}
```

- [x] **Step 2: Run them to see them fail**

Run: `cargo test -p sekisho-server --test git_mode`
Expected: compile errors.

- [x] **Step 3: Implement 0012, the store, the applier, the GitHub client, the API and the mock**

- [x] **Step 4: Run every test**

Run: `cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [x] **Step 5: Docs**

`docs/environments-and-keys.md`: "Git mode": turning it on and off, the
token's permissions (contents and pull requests, read and write, on that
repository), the file layout and format, what each sync does (applies,
refuses per file, never deletes), what the API refuses, proposals and
the pull request they open, GitHub Enterprise Server. `docs/api.md`: the
routes. `docs/catalogs.md`: the `environments` kind points to that
section.

- [x] **Step 6: Commit**

```bash
git add crates/sekisho-store crates/sekisho-server crates/sekisho-testkit docs/environments-and-keys.md docs/api.md docs/catalogs.md
git commit -m "feat: Git mode: environments applied from a repository, changes proposed as GitHub pull requests"
```

### Task 11: Acceptance end to end

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (mount `git_http`, `registry`, `agents` and `github` on the mock, with `/_git/{repo}/commit` to commit JSON-described files and `/_registry/{repo}/{tag}` and `/_cards/{agent}` to change answers), `e2e/docker-compose.yml` (`SEKISHO_E2E_PLAIN_HTTP: "1"`), `crates/sekisho-e2e/src/lib.rs` (helpers)
- Create: `crates/sekisho-e2e/tests/catalogs.rs`
- Docs: `docs/README.md` (what isn't proven end to end), `docs/catalogs.md` (corrections), `README.md` (status paragraph), `.claude/CLAUDE.md` (status line)

Docs: as listed; this task proves what the earlier tasks documented.

**Interfaces:**
- Consumes: everything above; the e2e stack of plan 1d with the mock
  serving Git, a registry, agent cards and GitHub at
  `http://mock-model:8000`.

- [x] **Step 1: Write the e2e tests**

```rust
// crates/sekisho-e2e/tests/catalogs.rs (#[ignore], run against the stack; sources on http://mock-model:8000 with allow_private_network)
#[tokio::test] #[ignore] async fn obot_catalogs_and_skills_appear() {
    // the first-hour story's step 2: an Obot catalog with npx, uvx, containerized and remote entries, plus a vmcp; a skills repo:
    // entries listed; the containerized one carries the mock registry's digest; refused entries listed with reasons
}
#[tokio::test] #[ignore] async fn an_update_reaches_environments_only_when_applied() {
    // environment lists the skill; commit a change; sync: GET entry shows pending, environment's catalog_status unchanged; apply: changed
}
#[tokio::test] #[ignore] async fn plugins_and_apm_bundles_sync() { /* a marketplace with a plain plugin and an APM bundle; then a tampered bundle commit is refused and the old revision stays */ }
#[tokio::test] #[ignore] async fn agent_cards_are_pinned_and_updates_wait() {}
#[tokio::test] #[ignore] async fn quarantine_marks_every_environment() { /* two environments list it; both show quarantined; a third can't add it; lift restores */ }
#[tokio::test] #[ignore] async fn a_toolkit_reaches_the_environments_that_list_it() {
    // a finops toolkit in a catalog source naming a server, a skill of a skills source and a prompt; two environments list it,
    // one also lists the server itself: `delivered` has it once; a toolkit commit adding a member waits for apply, then reaches both
}
#[tokio::test] #[ignore] async fn obot_virtual_servers_become_environments() {}
#[tokio::test] #[ignore] async fn git_mode_round_trip() { /* enable, environments appear, propose a change, merge on the mock, applied within 2 sync intervals */ }
```

- [x] **Step 2: Build and start the stack**

Run: `docker compose -f e2e/docker-compose.yml up -d --build --wait`
(or the vendored offline build in `CLAUDE.local.md`).
Expected: every service healthy.

- [x] **Step 3: Run the whole e2e suite twice**

Run: `cargo test -p sekisho-e2e -- --ignored --test-threads=1` (twice), then `docker compose -f e2e/docker-compose.yml down -v`.
Expected: every test passes both times (plan 1d's 56 plus this task's).

- [x] **Step 4: Docs and status**

- `docs/README.md`: catalogs are proven end to end against a Git server,
  a registry and agents in the mock, not against GitHub, GitLab, Docker
  Hub, GHCR or real agents; Git mode's pull requests are proven against
  a mock of GitHub's API, not GitHub itself.
- `docs/catalogs.md`: correct anything the e2e run showed differently.
- `README.md`: the status paragraph says plan 3 is built.
- `.claude/CLAUDE.md`: the status line adds plan 3.

- [x] **Step 5: Commit**

```bash
git add crates/sekisho-testkit crates/sekisho-e2e e2e/docker-compose.yml docs/README.md docs/catalogs.md README.md .claude/CLAUDE.md
git commit -m "test(e2e): catalogs, quarantine, Obot import and Git mode end to end"
```

Then the independent review of the whole range, as Global Constraints say.

## Independent review (2026-11-18)

Fresh-context Opus, read-only, over `41132c8..f548d07`, code and docs.
No Critical. Important, fixed test first as `949905c`:
- I1: symlinks and submodules in Git were checked out as plain files and
  accepted; the sync now reads the commit's modes and refuses what holds
  them;
- I2: catalogs could fix, and plugins' server `env` could set, variables
  that steer npm, uv or pip (or load code), undoing exact versions;
  refused now;
- I3: launchers known by file name; the docs no longer promise that every
  plugin launch is pinned, and list docker's allowed options;
- I4: offboarding the admin who turned Git mode on broke it; offboarding
  now hands over Git mode and the sources a person added;
- minor 5, raised to Important: GitHub contents paths are encoded per
  segment.
Workspace 601 passed (1 known-flaky hooks test), e2e 65/65. Open for the
user: toolkit bare references preferring their own source (D185), other
package runners and shell wrappers in plugin launches (D171), 17 deferred
minors (ledger `Final: minor (deferred)` lines), the flaky hooks test.

**Toolkit references (D187, the owner's, 2026-11-18, after the review):**
a toolkit's bare reference means the entry in its own source when it has
one, and only otherwise must be unique among the other sources; built in
`toolkits::bind` after the review fix pass. Environments keep the strict
rule.

**Plugin launches through other runners (D188, the owner's, 2026-11-18,
after the review):** `bunx`, `pnpm dlx`, `yarn dlx`, `npm exec`/`npm x`,
`uv tool run` and `pipx run` need one exact version, as `npx` and `uvx`;
a shell command line is refused; built in `sekisho_catalog::launch`.
