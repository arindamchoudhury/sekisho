# Plan 5b review: agents and narrower keys (Tasks 1-10)

Reviewer: Opus, read-only, fresh context. Scope: the commit range
`6665edc..f04e4bf` (Tasks 1-9; commits touching only `.private/`,
`.superpowers/` or `CLAUDE.local.md` read but not reviewed) plus the
uncommitted Task 10 working tree (`crates/sekisho-e2e/tests/agents_acceptance.rs`,
`README.md`, `docs/README.md`, `docs/testing-on-linux*.md`, `Makefile`). I
read code with `git diff`, `git show` and the file tools only; I ran no cargo
or docker and changed nothing but this file. Earlier per-task minors that the
ledger already carries are not repeated unless still wrong and important.

### Spec Compliance

- ✅ **Nothing widens.** `key_limits::reach` and `agent_reach`
  (`crates/sekisho-core/src/key_limits.rs:110-190`) only intersect: a key's
  entries and tools with the environment's list, an agent's own tool set with
  both; a tool list with nothing in common drops the server, never "all of
  it"; unsafe names are filtered out (narrowing). `None` and `Some([])` are
  kept apart end to end (store `text[]`/`uuid[]` NULL vs `{}`, migration
  0024; header `,,` for nothing).
- ✅ **Fail closed.** `AuthCache::key_refusal` gives "invalid" for an agent
  key whose creator is unknown, an agent, disabled, out of the environment or
  without Run; `may_call` refuses an unknown user or key; `mcp_reach` treats an
  unknown cache user as an agent (read-only, never unlimited); the 64 KiB
  header cap refuses (`agent_tools_too_many` / `limits_too_large`), never
  truncates.
- ✅ **No Sekisho token upstream.** `x-sekisho-mcp-tools` is set by the hook on
  the public MCP route (overwriting any client value) and removed on the
  own target and on every upstream target
  (`crates/sekisho-gateway/src/render/mcp.rs`); delegated tokens never reach an
  A2A route (refused before the guard) and the services exchange refuses a
  delegated subject token.
- ✅ **Algorithm from the stored key.** `pinned_key` requires header `typ`,
  `kid` and `header.alg == stored key's alg`; the acceptance test checks
  `alg: none`, HS256 keyed with a public key, a foreign ES384/EdDSA key with a
  real `kid`, and a tampered `exp`.
- ✅ **Token types can't be confused.** Session (`JWT`, aud Sekisho), caller,
  MCP endpoint (aud the endpoint), agent key (`sek_`) and delegated
  (`sekisho-delegated+jwt`, aud the gateway) are each verified by a verifier
  that pins its `typ` and audience; `authenticate` routes delegated tokens by
  type and never falls through to the session path; `Delegation::Refused` on
  A2A routes and `/api` (`caller()` accepts sessions only).
- ✅ **Revocation and caches.** The verified-token caches are keyed by
  SHA-256 of the token, drop an entry at its `exp`, and `finish_reload` drops
  every entry whose `kid` is no longer published; session end and the user's
  standing are read live on each request, so a delegated token stops with its
  session or person. Offboarding revokes the agent keys the leaver created
  (audit reason `offboarded`) and ends sessions.
- ✅ **Grants.** Approval stores the digest of the definition the approver
  read (`approve_grant_seen`, `crates/sekisho-store/src/tool_grants.rs:816-919`),
  refuses a self-request unless admin, re-checks the 64 KiB cap for every key
  of the agent inside the transaction, and a probe that sees a changed
  definition makes the grant stale with an audit event. A2A `*` grants are tied
  to the applied revision digest and an agent's own address can't be granted.
- ✅ **Migrations 0021-0025** are additive and nullable where old code still
  inserts (`env_keys.created_by`, the limit columns), with CHECKs
  (`users_agent_is_no_person`, 90-day agent keys, approved⇔digest/approver)
  and `ON DELETE CASCADE` where a row can't outlive its parent. No down
  migration, as documented. The mixed-version window is the one gap; see
  Important 1.
- ✅ **Logging.** Audit events carry IDs, names, `jti`, tool names and actors;
  none carries a token, key secret or a tool's description. The grant API
  strips control characters from descriptions before showing them
  (`agent_grants.rs:102`).
- ⚠️ **Docs.** `docs/agents.md`, `docs/environments-and-keys.md` and the API
  and CLI pages match the code I checked; `docs/running.md` understates the
  upgrade risk (Important 1), and two small lists are stale (Minor 3).
- ✅ **Task 10 rows** are each proved by a test that would fail if the
  feature were missing, with the caveats in Minors 1 and 2.

### Strengths

- One judgment per question: `key_refusal`, `may_run`, `may_call`,
  `delegation_refusal` are each used by the model, MCP, A2A and ext_proc paths,
  and by `sekisho-mcp`'s own tools, so a rule can't drift between them.
- The tools header is a whole-or-nothing list checked by one CEL `require`
  rule, with a hard cap that refuses rather than cuts; the inner hop is pinned
  to HTTP/1.1 so the header can't be smuggled.
- The delegated-token exchange gives one uniform `invalid_target` for every
  reason an agent or environment isn't usable, so it doesn't reveal which
  agents exist; `exp` is capped at the subject session's own.
- The acceptance tests time the "within 5 s" promises after the change, not
  from the start of the test, and the D342 test checks the routes a delegated
  token must not reach (A2A route and card, `/api`, re-exchange, another
  environment), not only the ones it may.

### Issues

#### Critical

None.

#### Important

1. **Old replicas fail open during the ES384 upgrade, and `docs/running.md:13`
   doesn't say so.**
   - Claim: the first new `serve` makes an ES384 signing key. An older
     replica's `signing_keys::published` (at `6665edc`,
     `crates/sekisho-store/src/signing_keys.rs:26-48`) accepts only 32-byte
     keys, and it is called from the auth snapshot (`keys.rs:352` at
     `6665edc`). So the old replica's whole auth-cache reload fails from then
     on, and `cache.rs:430` (at `6665edc`) "keeps the previous data". The docs
     say only that such a replica "can't sign tokens with it, its JWKS fails
     and it can't check tokens signed with it".
   - Failure scenario: an operator on Kubernetes upgrades with the default
     `RollingUpdate`. For the minutes both versions run, every old replica
     uses a frozen auth snapshot. A key revoked, a person offboarded or
     disabled, or a session ended in that window keeps working on the old
     replicas, and their hooks also ignore `created_by`, key limits and the
     agent read-only default (a key minted with limits on a new replica is
     unlimited on an old one). This is a security control failing open, and
     the docs would lead an operator to a rolling upgrade believing that only
     new sign-ins are affected.
   - Fix: in `docs/running.md` (and the upgrade note in `docs/README.md`),
     say to stop every old replica before the first new `serve` (Kubernetes:
     `strategy: Recreate`, or scale to zero), and state what an old replica
     does if left running: its revocations, disables and ended sessions stop
     being seen, and key limits and agents' read-only default aren't applied.
     Optionally, make the new server wait to create the ES384 key until no
     replica of the old version is heard from, but the doc fix is enough for
     release 1.

#### Minor

1. **Forgery rows assert only the status**
   (`crates/sekisho-e2e/tests/agents_acceptance.rs:359`, `:365`). Each forged
   token is checked for `401` only, which a merely malformed token would also
   get; the row would pass if, say, the HS256 or foreign-key forgery were
   rejected for a parse error before the signature path. Assert the reason
   (`invalid_token` in `WWW-Authenticate` or the body) and, for the HS256
   case, use the `x` of the key whose `kid` the token names (`:318` takes
   `jwks["keys"][0]`, which is the right key only while one key is published).
2. **The D342 test's 10 s retry** (`agents_acceptance.rs:754`). It waits for
   the Run grant to reach the cache before the exchange succeeds, which is the
   start-up direction only and fails closed; it doesn't mask the "within 5 s"
   promise for taking access away (that is timed separately in `s9_14`). No
   change needed beyond a comment saying so; the docs could say a new Run
   grant is usable "within seconds".
3. **Stale `sekisho --help` lists.** `Makefile:81-85` checks a command list
   without `agents` and `grants`, so `make build` doesn't catch their loss;
   `docs/testing-on-linux.md:10` lists an older set still (no `mcp`,
   `connections`, `status`, `check`, `agents`, `grants`). Add the missing
   commands to both.
4. **`docs/README.md`'s "not proven end to end" list** (around lines 42-50)
   omits that MCP tasks on a server limited to some tools are proven by a
   render test only (ledger carry-over). Add it.
5. **Rotating an admin-suspended agent key.**
   `crates/sekisho-server/src/api/agent_keys.rs:194-207` and
   `rotate_agent_key` (`crates/sekisho-store/src/agent_keys.rs:281-287`)
   refuse only a revoked key, so a Run holder can rotate a key an admin
   suspended and get an active one with the same limits. Not an escalation (a
   Run holder can create a key anyway), but it sidesteps the admin's
   suspension of that key's lineage silently. Refuse rotation of an
   admin-suspended key for non-admins, or document it.
6. **Plan wording.** The plan's Task 10 row for D327 says the JWKS is at
   `/.well-known/jwks.json`; it is `/oauth/jwks`, published as `jwks_uri` in
   discovery, and the test and docs use that. Correct the plan row; no code
   change.
7. **Grants approved by a person who is later offboarded stay valid.** The
   design is silent; an approval is the entry owner's decision for a given
   definition, and entry ownership moves to the new owner, so keeping it is
   defensible. Say so in `docs/agents.md` so an admin doesn't expect
   offboarding to drop them.

### Assessment

No Critical issue; one Important (a documentation gap about a real
fail-open window during the upgrade), seven Minor. The security rules of the
plan hold in the code as built: limits only narrow, every missing input fails
closed, token types are pinned and kept apart, delegated tokens are refused
outside the model and MCP paths, and revocation reaches the verified-token
caches. Ready to commit once Important 1 is fixed in `docs/running.md`
(and the upgrade note in `docs/README.md`); the minors can follow or go to
the ledger.
