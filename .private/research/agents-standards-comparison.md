# Agents and service accounts against the standards

Research note, 2026-12-21. Private: not linked from `docs/`. Read-only
review of plan 5b as committed (`6fbce74`, `02558ff`); nothing was run.

## What was read

**Sekisho.** `docs/agents.md`, `docs/environments-and-keys.md` (keys, narrower
keys, keys an agent owns), `docs/people-and-sign-in.md` (tokens, a token for an
agent, checking a session token, offboarding), `docs/cli.md` (`token --as`,
`run --as`, `grants`), `docs/running.md` (ES384 upgrade, listeners, logs); the
design, sections 9.1, 9.14 and 10 and decisions D306, D327, D331, D334-D348
in section 14. Code: `sekisho-core` `delegated_token.rs`, `session_token.rs`,
`keys.rs`, `caller_token.rs`, `tool_defs.rs`; `sekisho-auth` `exchange.rs`,
`oauth.rs`, `tokens.rs`; `sekisho-hooks` `credential.rs`, `cache.rs`,
`authz.rs`; `sekisho-store` `agent_keys.rs`, `sessions.rs`, `notify.rs`,
migrations 0021-0025; `sekisho-server` `api/agent_keys.rs`.

**Standards, and which text.**

| Standard | Version read | How |
|---|---|---|
| OWASP ASVS | 5.0 (GitHub `master`, `5.0/en`: V7, V8, V9, V10, V11, V13, V16) | Fetched 2026-12-21 |
| OWASP Non-Human Identities Top 10 | 2025 | Fetched |
| OWASP API Security Top 10 | 2023 | From knowledge, not re-fetched |
| RFC 8693 (token exchange) | RFC text | Fetched (sections 1.1, 2.1, 2.2, 4.1-4.4, 5) |
| RFC 9700 (OAuth 2.0 Security BCP, Jan 2025) | RFC text | Fetched, section 2 and part of 4 |
| NIST SP 800-63B-4 | Final (pages.nist.gov, AAL and session pages) | Fetched |
| RFC 7519/7518/8725/9068/7009/7662/8705/9449; SP 800-57 Pt 1 Rev 5; SP 800-207; SP 800-204A-C; SP 800-227, FIPS 203, FIPS 186-5, NIST IR 8547; SPIFFE; Kubernetes projected tokens; Google Cloud service-account guidance; CIS AWS and GCP benchmarks | Current published texts as known | From knowledge, not re-fetched (see "Could not verify") |
| IETF agent drafts | `draft-oauth-ai-agents-on-behalf-of-user-02`, `draft-mishra-oauth-agent-grants-02`, `draft-sweeney-wimse-credential-delegation-00`, `draft-niyikiza-oauth-attenuating-agent-tokens-02`, `draft-ietf-oauth-identity-chaining` | Titles and abstracts from a datatracker search only |

## Facts checked in the code

These hold for the tables below.

- **Agent keys.** `sek_<id>_<secret>`: a 12-character base32 id (60 bits,
  public, indexes the key) and a 32-byte secret from the OS RNG
  (`keys.rs:16-20`, `69-81`). Only SHA-256 of the secret is stored; it is
  compared in constant time (`keys.rs:106-118`). A fast hash is right for a
  256-bit random secret (ASVS 11.4.2 asks for a slow hash for passwords
  only). Expiry is required and at most 90 days, enforced in the API
  (`agent_keys.rs:42-54`) and by a database CHECK (`0023_agent_keys.sql`).
  Rotation makes a new key under the same 90-day cap, copies the limits and
  sets the old key's expiry to at most now + 24 h (`agent_keys.rs:249-330`).
  The key operations route checks `key.owner == agent` before acting
  (`api/agent_keys.rs:158-161`), so a key ID of another agent is 404.
- **Who a key belongs to.** `key_refusal` refuses an agent key unless its
  creator exists, is a person, isn't disabled or refused, holds Run, and may
  use the environment (`cache.rs:452-475`); an agent row can't be a Dex
  identity, local account or admin (`0022_agents.sql`, CHECK
  `users_agent_is_no_person`).
- **Delegated token.** ES384, header `typ: sekisho-delegated+jwt`, `kid`;
  claims exactly `iss aud sub act sid env iat nbf exp jti`
  (`deny_unknown_fields`); `jti` is 128 random bits (`delegated_token.rs:41-96`).
  Verification: `typ` pinned, algorithm taken from the key the `kid` names,
  never from the header (`session_token.rs:372-387`); `iss` and `aud` exact;
  `exp` with no leeway; `nbf`/`iat` at most 5 s ahead; life at most 1 h;
  `sub` != `act.sub`; IDs must be UUIDs (`delegated_token.rs:141-181`).
  Issued only to `sekisho-cli`'s own live session token, with `audience`,
  `scope`, `actor_token` and other token types refused
  (`exchange.rs:58-88`, `137-165`); every refusal reason is the same
  `invalid_target` text (`exchange.rs:171-179`); `exp` = min(now + 1 h, the
  subject access token's `exp`) (`exchange.rs:233-246`).
- **Per-request checks.** Delegated tokens are accepted only where the hook
  passes `Delegation::Accepted` (model and MCP routes; `credential.rs:145-150`,
  `extproc.rs:237-249`); each request checks the session against the cache's
  ended-sessions set, the person not disabled, the agent present
  (`credential.rs:241-290`), then Run, both parties' use of the environment
  and the agent enabled (`authz.rs:274-291`, `cache.rs:501-511`).
- **Caches.** The verified-signature caches hold at most 10,000 entries each,
  never past `exp`, and drop every entry whose `kid` is no longer published
  on each reload (`cache.rs:33-36`, `315-327`, `580-639`). The auth cache
  reloads on `LISTEN/NOTIFY` changes, reloads everything after the listener
  reconnects, and every 30 s regardless (`cache.rs:865-904`,
  `notify.rs:94-130`). Revocation latency is therefore about a second, at
  worst about 30 s.
- **Signing keys.** Rotated every 30 days, published 1 minute before
  signing, kept 65 minutes after retiring; `kid` is 8 random bytes in hex;
  JWKS members fixed; algorithm stored per key (`0021_signing_key_algorithms.sql`).
  `/oauth/jwks` sends no `Cache-Control` (`oauth.rs:200-215`).
- **Logging.** Successful uses write `agent_key.used` and
  `delegated_token.used` at `info` with target `audit` (`authz.rs:202-266`);
  issuance writes `delegated_token.issued` (`exchange.rs:249-259`). A
  **refused** gateway request is logged only at `debug`
  (`authz.rs:193-195`), and `docs/running.md` says the server logs at `info`
  with no setting, so refusals are not recorded. No event carries a token
  or secret (checked in the events above).
- **Sessions.** `SESSION_IDLE` = 30 days, slid on each refresh
  (`sessions.rs:27`, `113-129`); there is no absolute session lifetime.
  The e2e Dex config sets no `absoluteLifetime` (`e2e/dex.yaml:26-30`).
- **Revocation endpoint.** `/oauth/revoke` verifies a JWT only as a session
  or MCP-endpoint token (`tokens.rs:442-465`); a delegated token fails that
  check and the endpoint answers 200 having done nothing.

## Tables of controls

Status: **Conforms**; **Deviates** (deliberate; "recorded" when the design
says so); **Falls short**; **N/A**; **Not built yet**.

### OWASP ASVS 5.0

| Control | What Sekisho does | Status |
|---|---|---|
| 7.1.1 document idle and absolute lifetimes | Idle 30 days documented (`people-and-sign-in.md` "Tokens"); no absolute lifetime exists or is justified | Falls short |
| 7.2.1 verify tokens in a trusted backend | Hooks verify every token (`credential.rs`) | Conforms |
| 7.2.2 dynamic tokens, not static API keys | Environment and agent keys are static bearer secrets by design, next to 1-hour JWTs | Deviates (recorded: keys are the CI path, 9.5 and 9.14) |
| 7.2.3 reference tokens ≥128 bits CSPRNG | Key secret 256 bits, refresh tokens 256 bits, `jti` 128 bits (`keys.rs`) | Conforms |
| 7.3.2 absolute session lifetime | None: a session refreshed within 30 days lives forever, so `--as` can be renewed forever (`sessions.rs:27`) | Falls short |
| 7.4.1 block use after termination | Ended sessions refused on the next request; delegated tokens follow the session (`credential.rs:260`) | Conforms |
| 7.4.2 end sessions on disable | Disable and offboard end sessions; agent keys invalid or revoked | Conforms |
| 7.4.5 admin can end a user's sessions | Disable, offboard, local-account reset | Conforms |
| 8.1.1 documented access rules | `agents.md` level table and routes table | Conforms |
| 8.2.1 function-level access | Run/Call/Manage checked per route (`api/agents.rs` `require`) | Conforms |
| 8.2.2 data-level (BOLA) | Agent keys acted on only when `owner == agent`; grants routes owner-scoped; 404 for no level | Conforms |
| 8.2.3 field-level (BOPLA) | `grants`, `groups`, `budgets` shown only to Manage; `PATCH` rejects unknown fields (400) | Conforms |
| 8.3.1 enforce in trusted layer | Hooks and API; the tools header is set by the hook and overwritten if a client sends it | Conforms |
| 8.3.2 apply changes immediately | Per-request re-check, ~1 s via NOTIFY, 30 s safety net; running streams cut | Conforms |
| 8.3.3 originating consumer's permissions, not intermediary's | Call lends the agent's access to the caller (D300); `--as` uses the agent's rules, not the person's (both must use the environment) | Deviates (recorded, D300, D342) |
| 9.1.1 verify signature first | Signature before any database read (`credential.rs` module doc) | Conforms |
| 9.1.2 algorithm allowlist, no `none` | Algorithm from the stored key; `none` and others refused (`session_token.rs:372-387`) | Conforms |
| 9.1.3 keys only from trusted source | Own keys from the database; `jku`/`x5u`/`jwk` headers never used | Conforms |
| 9.2.1 validity period | `exp` (no leeway), `nbf`/`iat` (5 s skew) for delegated; session tokens check `exp` only (they carry no `nbf`) | Conforms |
| 9.2.2 token type and purpose | Distinct `typ` per kind: `JWT`, `sekisho-caller+jwt`, `sekisho-delegated+jwt`; each verifier pins its own | Conforms |
| 9.2.3 audience | `aud` exact: `sekisho`, the MCP endpoint, the gateway URL, or the A2A entry URL | Conforms |
| 9.2.4 one key, many audiences | One signing key for all kinds; separated by `typ` + `aud` + `env` | Conforms |
| 10.3.1 RS accepts only its tokens | Delegated tokens refused on API, A2A, MCP endpoint token check | Conforms |
| 10.3.3 non-reassignable subject | UUIDs; users never deleted | Conforms |
| 10.3.5 / 10.4.14 sender-constrained tokens (L3) | Bearer only: no DPoP, no mTLS binding | Falls short (L3 only) |
| 10.4.5 refresh-token replay for public clients | Rotation with session end on reuse (10 s grace) | Conforms |
| 10.4.8 refresh tokens absolute expiry | None | Falls short |
| 10.4.9 / 10.7.3 user can revoke | `logout`, `/oauth/revoke`; but a delegated token can't be revoked by itself (`tokens.rs:442-465`) | Partly |
| 11.1.1 key-management policy | Rotation, publication and retirement documented; the install key that seals signing keys can't rotate yet | Not built yet (plan 8) |
| 11.2.2 crypto agility | Algorithm stored per signing key; switch is a rotation (D327) | Conforms |
| 11.2.3 ≥128-bit security | P-384 (192-bit), SHA-256, AES-256-GCM | Conforms |
| 11.2.4 constant-time compares | Key hash compare is constant time (`keys.rs:111-118`) | Conforms |
| 11.5.1 CSPRNG ≥128 bits, not UUIDs | OS RNG for secrets, `jti`, `kid`; UUIDs only as identifiers | Conforms |
| 13.1.4 secret inventory and rotation schedule | Signing keys 30 days; services-listener secrets "can't be rotated yet" (`running.md`) | Falls short |
| 13.2.1 authenticate backend communication | Hook listeners (HTTP 9080, gRPC 9081) take requests from the network with no authentication and in plain text; protected by network placement only (`running.md`) | Falls short |
| 13.2.2 backend least privilege | Agents can't be admins, hold no levels, can't own things (DB CHECK and store) | Conforms |
| 13.3.4 secrets expire and rotate | Agent keys ≤90 days; person keys may never expire | Partly |
| 16.2.1 who/what/when in events | Audit events name actor, agent, key, creator, environment, `jti` | Conforms |
| 16.2.5 no credentials in logs | Tokens and secrets never logged; `Debug` impls hide secrets (`keys.rs:51-58`) | Conforms |
| 16.3.1 log all authentication attempts | Successes yes; failures at `debug`, so not recorded at the fixed `info` level | Falls short |
| 16.3.2 log failed authorization | `delegation_refused`, `wrong_environment`, failed exchanges: not recorded | Falls short |
| 16.4.2 / 16.4.3 protect logs, ship to separate system | stdout `tracing` only; stored, exportable audit is plan 6 (D345) | Not built yet |
| 16.5.3 fail closed | Hooks fail closed by default; unknown users, keys, creators fail closed (`cache.rs:446-475`) | Conforms |

### OWASP API Security Top 10 (2023)

| Item | What Sekisho does | Status |
|---|---|---|
| API1 BOLA | Agent's keys and grants scoped to the agent in the path; non-holders get the not-found answer (`api/agent_keys.rs:158-161`, `agents.md`) | Conforms |
| API2 broken authentication | Strong keys, pinned JWT validation, per-request liveness; bearer-only, no absolute session end | Conforms, with M1/M4 below |
| API3 BOPLA | Manage-only fields; unknown fields 400; `deny_unknown_fields` on delegated claims | Conforms |
| API4 unrestricted resource consumption | No rate limit on `/oauth/token` exchange; a well-formed JWT with a published `kid` and a bad signature costs a ~1.1 ms ES384 verify, unauthenticated, at the hooks and at `/oauth/token` | Falls short (Low) |
| API5 BFLA | Only admins create, disable, give Call, set groups; Managers can't widen reach; requester can't approve own grant | Conforms |
| API8 misconfiguration | Fail-open hooks are opt-in; `SEKISHO_HOOKS_FAIL_OPEN` documented as unsafe; hook ports must not be published (documented) | Conforms, with M2 |
| API9 inventory | Admin key lists show agent, creator and state | Conforms |

### OWASP Non-Human Identities Top 10 (2025)

| Item | What Sekisho does | Status |
|---|---|---|
| NHI1 improper offboarding | Creator offboarded: agent keys revoked for good; creator loses Run: keys `invalid` (but revive if Run returns); no detection of unused keys or agents; orphaned agents reported at offboarding (`admins_only`) | Partly |
| NHI2 secret leakage | Shown once, hashed, never logged; `sek_` prefix is scannable but no checksum and no secret-scanning registration | Partly |
| NHI4 insecure authentication | ES384, 256-bit keys; static bearer keys only | Partly (M1) |
| NHI5 overprivileged NHI | Read-only default, owner-approved per-tool grants tied to definition digest, narrowing limits, no admin agents | Conforms, beyond the norm |
| NHI6 insecure cloud deployment config | No OIDC/workload federation for CI; static key in CI secret store | Deviates (recorded: release 2) |
| NHI7 long-lived secrets | Agent keys ≤90 days, 24 h overlap; person keys can be unlimited and are the documented CI path (`cli.md:85-90`) | Partly (M5) |
| NHI8 environment isolation | Keys are per environment; one agent may hold keys in several environments | Conforms |
| NHI9 NHI reuse | One agent shared by its keys and all `--as` users ("Separate work is separate agents", `agents.md:236-238`) | Conforms (documented) |
| NHI10 human use of NHI | `--as` is human use of an NHI by design; mitigated by `act.sub` on every use and per-use audit | Deviates (recorded, D342) |

### IETF

| Control | What Sekisho does | Status |
|---|---|---|
| RFC 8693 §2.1 `subject_token` = party on whose behalf; `actor_token` = actor | `subject_token` is the person's token; the agent is named by an extension parameter `agent`; no `actor_token` accepted | Deviates (partly recorded: D342 notes the order, not the request shape) |
| RFC 8693 §2.1 `audience`/`resource` | `audience` refused; `resource` refused with `agent`; extension parameters `agent`, `environment` instead | Deviates (not recorded) |
| RFC 8693 §2.2.1 response | `access_token`, `issued_token_type`, `token_type: Bearer`, `expires_in`, `Cache-Control: no-store`; no refresh token | Conforms |
| RFC 8693 §2.2.2 errors | `invalid_request` for bad subject; `invalid_target` for every policy refusal | Conforms |
| RFC 8693 §4.1 `act` | `sub` = agent, `act.sub` = person; only `act` used for access via the live check | Conforms to §4.1's meaning (see deviations) |
| RFC 8693 §4.4 `may_act` | Not used; the AS reads Run live instead | N/A (equivalent check) |
| RFC 8693 §2.1 public-client risk | Only `sekisho-cli`, no client authentication; risk stated in `exchange.rs:12-19`, not in public docs | Conforms, doc gap |
| RFC 7518 §3.4 ES384 | P-384, SHA-384, fixed 96-byte signature, JWK members fixed | Conforms |
| RFC 8725 §3.1 algorithm verification | From the key, not the header | Conforms |
| RFC 8725 §3.8/3.9 iss, aud | Exact match | Conforms |
| RFC 8725 §3.10 don't trust received claims (`kid` lookup only) | `kid` is a map key into published keys | Conforms |
| RFC 8725 §3.11 explicit typing | Delegated and caller tokens typed; session tokens `typ: JWT` | Partly |
| RFC 8725 §3.12 mutually exclusive validation | Each verifier pins its own `typ`; `typ: JWT` only on session tokens | Conforms |
| RFC 9068 §2.1 `typ: at+jwt`; §2.2 `client_id`, `jti` required | Session tokens: `typ: JWT`, no `jti`; delegated: no `client_id`, custom `typ` | Deviates (not recorded; tokens are consumed only by Sekisho) |
| RFC 9700 §2.2.1 sender-constrained access tokens (SHOULD) | None | Falls short |
| RFC 9700 §2.2.2 refresh tokens for public clients | Rotation | Conforms |
| RFC 9700 §2.3 privilege restriction, audience | One environment, gateway `aud`, model and MCP routes only, agent's rules | Conforms |
| RFC 9700 §2.6 end-to-end TLS | Hooks, Dex and the gateway agent speak plain HTTP on the private network | Falls short (M2) |
| RFC 7009 revocation | Refresh and session/endpoint access tokens revoke the session; delegated tokens are silently ignored | Partly (L1) |
| RFC 7662 introspection | None; no third party verifies these tokens | N/A |
| RFC 8705 / RFC 9449 | Not used | Not built (comparison) |
| Identity chaining / delegation splicing (`draft-sweeney-wimse-credential-delegation-00`) | No `actor_token`, single hop, AS checks Run itself, so the splice described there can't happen | Conforms |

### NIST

| Control | What Sekisho does | Status |
|---|---|---|
| SP 800-63B-4 §2.1.3 / §2.2.3 overall reauthentication timeout SHALL be established (SHOULD ≤30 days at AAL1, ≤24 h at AAL2) | None established; each refresh asks the IdP through Dex, which is not a reauthentication | Falls short (M4) |
| SP 800-63B-4 session secrets ≥64 bits | 128-256 bits | Conforms |
| SP 800-63C-4 RP/IdP session coordination | Dex refresh replay on each refresh; daily recheck for key owners; Dex can't pass refusals (documented) | Partly (documented limit) |
| SP 800-57 Pt 1 Rev 5 cryptoperiod (signature keys: originator use about 1-3 years) | 30 days, overlap windows | Conforms (stricter) |
| SP 800-57 key protection | Private keys sealed with AES-256-GCM under one install key, which can't be rotated yet | Not built yet (plan 8) |
| SP 800-207 tenet: per-session/request access, dynamic policy | Every request re-evaluated against live state | Conforms |
| SP 800-207 tenet: all communication secured regardless of location | Internal listeners trusted by location | Falls short (M2) |
| SP 800-204A/B: service-to-service authentication (mTLS) and ABAC at the proxy | Policy at the proxy (extAuthz, CEL on `x-sekisho-mcp-tools`); no mTLS between proxy and policy service | Partly |
| FIPS 186-5 | ECDSA P-384 approved (so was Ed25519; D327 was a choice, not a compliance need) | Conforms |
| SP 800-227 / FIPS 203: hybrid KEM | X25519MLKEM768 offered first on gateway-to-backend TLS (D331); Sekisho's own fetches (rustls `ring`) classical; inbound TLS is the operator's | Partly |
| NIST IR 8547 (draft) ECDSA deprecated after 2030 | Per-key algorithm makes ML-DSA a rotation once JOSE registers it | Conforms (plan exists) |

### Workload identity and cloud service-account hygiene

| Practice | What Sekisho does | Status |
|---|---|---|
| Prefer short-lived, attested workload credentials (SPIFFE SVIDs, Kubernetes projected tokens default 1 h, cloud workload identity federation through STS) over stored keys | Release 1 has only stored `sek_` keys for machines; release 2 adds workload identity (9.14) | Deviates (recorded) |
| Google Cloud: key creation disabled by default for new orgs; avoid keys; expire keys | 90-day maximum; keys still the only way | Partly |
| CIS GCP: rotate user-managed keys ≤90 days | ≤90 days, enforced in the database | Conforms |
| CIS GCP: don't grant "act as" / token-creator broadly | Run is per agent, per person or group; Managers can't widen reach | Conforms |
| CIS GCP/AWS: no admin privileges on service accounts | Agents can't be admins (DB CHECK) | Conforms |
| CIS AWS: disable credentials unused for 45 days; rotate keys ≤90 days | No last-used record, no automatic disable; agent keys ≤90 days, person keys unbounded | Falls short (L2, M5) |
| Limit keys per service account (Google: 10) | No limit | Falls short (Low) |
| Network conditions on keys (AWS `aws:SourceIp`, GCP conditions) | None | Not built (Low) |

## 1. Gaps, ranked

**Counts: High 0, Medium 5, Low 12.**

No High: nothing found lets a person or an agent reach more than the
design allows, bypass a check, or keep access after offboarding.

### Medium

**M1. Machine credentials are static bearer secrets only (design; recorded
as a release-2 item).** An agent's only credential is a `sek_` key: a
90-day bearer secret kept in a CI secret store, with no binding to a
workload, host or network, and no proof of possession. Delegated tokens are
bearer too (RFC 9700 §2.2.1 SHOULD; ASVS 10.3.5, 10.4.14 L3; NHI4, NHI6,
NHI7). Risk: a leaked key works from anywhere for up to 90 days until
someone notices and revokes it; the industry norm for CI and Kubernetes is
a credential that lives about an hour and is never stored. Smallest fix in
Sekisho's shape: before release 2, add an optional exchange at
`/oauth/token` from a CI OIDC token (GitHub Actions, GitLab, Kubernetes
projected token) to a short-lived token for one agent, checked against a
per-agent trust rule (`iss`, `sub` pattern, `aud`) that only an admin sets.
It reuses the delegated token's shape and per-request checks. Until then,
document that agent keys belong in a CI secret store and that
`suspend`/`revoke` is the response to a leak.

**M2. The internal trust boundary is the network (design; partly planned:
plan 8's chart adds mTLS for Dex only).** The `extAuthz` HTTP listener and
the gRPC hooks take requests unauthenticated and in plain text; the
gateway trusts their answers, including the `x-sekisho-mcp-tools` list that
decides which tools a key reaches. The services listener's two secrets
can't be rotated (`running.md`). (ASVS 13.2.1, 13.1.4; SP 800-207's
"regardless of network location"; SP 800-204A; RFC 9700 §2.6.) Risk:
anything that can sit between agentgateway and Sekisho on the pod network
can answer "allow" with `,*,`, and bearer tokens cross that hop in clear.
Smallest fix: plan 8 adds mTLS (or at least TLS plus a shared rotating
secret checked by the hook) on all three listeners, and makes the
services secrets rotatable with a two-secret overlap; until then, say in
`running.md` that these ports carry bearer tokens in clear.

**M3. Refusals are not recorded, and the audit trail is stdout only
(implementation; storage planned for plan 6).** A refused gateway request
is logged at `debug` (`authz.rs:193-195`) while the server logs at `info`
with no setting (`running.md` "Logs"), so failed key use, invalid or
expired delegated tokens, `delegation_refused`, `wrong_environment` and
refused exchanges (`exchange.rs:171-179`) leave nothing. Successful
`*.used` events go to stdout with no integrity protection. (ASVS 16.3.1,
16.3.2, 16.4.2, 16.4.3.) Risk: a credential-stuffing run against keys, or
someone probing which agents they can act as, is invisible. Smallest fix
now: log refusals at `info` with target `audit` (reason, key ID or `jti`,
route, environment; never the token), rate-limited per key ID to keep
volume down; plan 6's record store then takes them unchanged. Make sure
plan 6's list includes gateway authentication refusals, not only MCP and
agent-call refusals.

**M4. Sessions have no absolute lifetime, so `--as` never has to sign in
again (design).** A session ends only after 30 days without a refresh
(`sessions.rs:27`); each refresh slides it. The delegated token is capped
at the access token's hour, but can be re-exchanged forever while the
session is refreshed. (SP 800-63B-4 §2.1.3 and §2.2.3 "SHALL be
established"; ASVS 7.1.1, 7.3.2, 10.4.8.) The refresh's call to the IdP
through Dex is not a reauthentication, and Dex v2.46.1 can't pass on an
IdP's refusal (documented). Risk: a stolen refresh token, or an unattended
machine, keeps working as the agent indefinitely. Smallest fix: an
absolute session lifetime (for example `SEKISHO_SESSION_MAX`, default 7 or
30 days) stored at session creation and checked at refresh; record it as a
decision. Optionally document Dex's `expiry.refreshTokens.absoluteLifetime`
(note: Sekisho would currently treat that refusal as Dex being
unavailable and answer 503, not end the session).

**M5. Person-owned keys may never expire and are the documented CI path
(design and documentation).** `expires_at` is optional for a person's key
(`environments-and-keys.md:395`), and `cli.md:85-90` sends people without a
credential store to `SEKISHO_KEY`; the agent-key alternative isn't
suggested there. (NHI7; NHI10 in reverse: a person's credential used by a
machine; CIS rotation rules.) Risk: unbounded secrets tied to a person
land in CI, and the job breaks or keeps the person's wider access instead
of an agent's narrower one. Smallest fix: an admin-set maximum life for
person keys (default, say, 365 days, `null` allowed only if the admin sets
none), and a sentence in `cli.md` and `environments-and-keys.md` that CI
should use an agent's key.

### Low

**L1. A delegated token can't be revoked on its own, and `/oauth/revoke`
ignores it silently (implementation and documentation).**
`revoke_access` only verifies session and endpoint tokens
(`tokens.rs:442-465`), while `people-and-sign-in.md:55-56` says the
endpoint takes "an access token". Fix: verify a delegated token there too
and end its session (the same effect as revoking the subject token), or
say in the docs that it must be ended with `sekisho logout`.

**L2. Nothing tracks when a key or agent was last used (design).** No
`last_used_at`; no report or automatic disable of keys or agents unused for
N days (CIS AWS "unused 45 days"; Google's unused service-account
insights; NHI1). Fix: record the last-use day per key (batched, at most once
a day per key, so the hot path stays a cache write) and show it in key
lists; disabling can come later.

**L3. An invalid agent key revives when its creator gets Run back
(design).** Documented (`agents.md:193-196`), but the person who lost Run
still holds a working secret that comes back silently, and stays countable
as "invalid" forever. Fix: revoke an agent key after it has been invalid
for some days (for example 7), or on losing Run outright, as offboarding
already does.

**L4. Exchange request shape is non-standard (design; partly recorded).**
`agent` and `environment` are unregistered request parameters and the
subject token is the actor's (RFC 8693 §2.1). Generic RFC 8693 clients
can't use it. Fix if interoperability ever matters: accept
`audience=<agent URN>` and `resource=<environment's gateway URL>`, with the
person's token as `actor_token` and a subject token type of the agent URN;
or simply record the current shape as a decision, which costs nothing.

**L5. Token typing short of RFC 9068 (design; not recorded).** Session
tokens use `typ: JWT` and carry no `jti`; delegated tokens carry no
`client_id`. Harmless while only Sekisho verifies them. Fix: record it as
"our call"; if any external resource server is ever meant to accept these,
move session tokens to `at+jwt` with `jti`.

**L6. JWKS has no caching guidance (implementation and documentation).**
No `Cache-Control` on `/oauth/jwks` (`oauth.rs:200-215`), and a new key is
published only one minute before it signs. A2A agents verifying caller
tokens with a library that caches JWKS for longer will see an unknown
`kid`. Fix: send `Cache-Control: max-age=60` and tell agent builders
(`a2a-agents.md`) to refetch on an unknown `kid`.

**L7. The grant digest leaves out fields a client shows or uses
(implementation).** The digest covers `name`, `description`,
`inputSchema`, `annotations` (`tool_defs.rs`), not top-level `title`,
`outputSchema` or `_meta`. A server can change those under an approved
grant. Fix: include them (a one-time re-approval wave on upgrade, which
should be announced).

**L8. An approval binds to whatever is current unless a digest is given
(design, D348).** Between reading `grants pending` and approving, the
server can change the tool. Fix: make the CLI pass the digest it last
showed by default, keeping the API's optional field.

**L9. No rate limit on the exchange and no cheap pre-check before ES384
(implementation).** `/oauth/token` exchanges and the hooks verify any
well-formed JWT whose `kid` is published (about 1.1 ms each). Fix: a
per-address limit on `/oauth/token` like registration's, and a small cache
of recently failed token hashes in the hooks.

**L10. `sek_` keys carry no checksum and aren't registered for secret
scanning (implementation).** GitHub's partner program and tools such as
gitleaks find prefixed tokens more reliably with a checksum. Fix: add a
CRC32 suffix in a new key format version (old keys still parse) and publish
a gitleaks rule in the docs.

**L11. No limit on how many keys an agent may have (design).** Anyone with
Run can mint any number of 90-day keys in each environment. Fix: a per-agent,
per-environment cap (for example 10), with 409 past it.

**L12. The read-only default trusts the server's first annotation
(design, D306/D348; recorded).** A tool first listed with `readOnlyHint:
true` reaches agents with no approval; only a log line marks it. The
server already controls what the tool does, so the added risk is small.
Fix, if wanted: an admin setting that makes new read-only tools wait for
the entry owner's acknowledgement.

Documentation-only items are folded into M5, L1 and L6. One more: the risk
that a stolen CLI access token can be exchanged for a delegated token that
spends the agent's budget rather than the person's is written only in
`exchange.rs:12-19`; one sentence in `people-and-sign-in.md` would cover it.

## 2. Where Sekisho does better than the standards ask

- **Least privilege for non-human identities by default.** Agent keys start
  read-only, each wider tool needs the entry owner's approval, and the
  approval is tied to a SHA-256 of the tool definition, so a "rug pull"
  (a changed description or schema) stops the grant until it is approved again. A
  ratchet keeps a tool once seen as writable out of the default. None of
  ASVS, NHI Top 10 or CIS ask for this at the tool level.
- **Creator-bound agent keys.** A key stops working the moment its creator
  loses Run or environment access and is revoked at the creator's
  offboarding, so a leaver's copied secret dies with their access. Cloud
  providers' service-account keys outlive the person who made them.
- **No one gains reach through an agent.** Run requires the person to use
  the environment too; only admins widen an agent's reach; agents can't be
  admins or hold levels (DB CHECK). This is stricter than CIS's "don't grant
  token creator broadly".
- **Per-request re-evaluation of delegation,** with revocation in about a
  second and running streams cut. Most JWT deployments trust the token until
  `exp`.
- **Strict JWT handling.** Algorithm from the key, distinct `typ` per token
  kind, exact `aud`, zero `exp` leeway, `deny_unknown_fields` on delegated
  claims, 30-day signing-key rotation with published overlap, and a
  verified-token cache that drops entries when their key is unpublished.
- **Uniform refusals** on the exchange and the agent routes, so nothing
  tells an outsider which agents or environments exist.
- **Crypto agility in place.** The algorithm is stored per signing key, so
  moving to ML-DSA will be a rotation; hybrid post-quantum key exchange is
  offered first on gateway-to-backend TLS.
- **Agent keys capped at 90 days in the database,** not only in the API.

## 3. Deliberate deviations

**`sub` = agent, `act.sub` = person.** The design (9.14, D342) calls this
the reverse of RFC 8693's order. It is the reverse of the common
"agent acts on behalf of a user" profile (Obot; `draft-oauth-ai-agents-on-
behalf-of-user`: `sub` = user, `act` = agent), not of RFC 8693 itself.
§4.1 says `sub` is the party the token is about and `act` the party
exercising delegated authority, so "the person is acting for the service
account" maps onto it correctly. It is justified: the agent's access,
limits and spend are what apply, and resource-side code that keys on `sub`
gets the right principal. Cost: low. Anyone reading such tokens with the
user-centric profile in mind will misread who is responsible; nothing
external reads them today. The design's wording should be corrected to
"the reverse of Obot's and the on-behalf-of-user profile, consistent with
RFC 8693 §4.1".

**The request shape** (person's token as `subject_token`, the agent as a
custom `agent` parameter, no `actor_token`) is where RFC 8693 is actually
bent (§2.1 makes the subject token the party on whose behalf). Justified by
simplicity: there is no token that represents the agent to present, and
refusing `actor_token` removes the delegation-splicing class of bugs. Cost:
no off-the-shelf RFC 8693 client can ask for it; only `sekisho` can. Not
recorded as a decision; L4.

**Human use of an NHI (`--as`, NHI10).** Justified: it replaces the worse
practice of copying an agent key to a laptop, every use names the person
(`act.sub`, `jti`, `delegated_token.used`), and the person's access is a
ceiling. Cost: humans and the agent share the agent's conversations and
A2A contexts, and a person can spend the agent's budget after exhausting
their own. Both documented.

**Call lends the agent's access (ASVS 8.3.3).** Justified and recorded
(D300): agents meant to do what their callers can't need it; only admins
give Call. Cost: an assessor following 8.3.3 strictly will flag it.
D347 adds that a Manager clearing the link opens the entry to anyone in
its environments, recorded as the owner's decision.

**Static keys instead of workload identity in release 1** (recorded,
9.14): see M1. The 90-day cap and creator binding make it better than a
plain service-account key, but it is still a stored bearer secret.

**Audit in `tracing` until plan 6** (recorded, D345): see M3. The
deviation is recorded; the missing refusal events are not.

**ES384 over Ed25519** (D327): both are FIPS 186-5 approved; ES384 costs
about 25 times more CPU per verify, which the verified-token cache offsets.
A choice, not a compliance need. Cost: CPU, and L9's amplification.

## 4. Could not verify

- **Standards texts not fetched this time:** OWASP API Top 10 2023, RFC
  8725, 9068, 7009, 7662, 8705, 9449, SP 800-57, 800-207, 800-204A-C,
  800-227, NIST IR 8547, SPIFFE, Kubernetes, Google Cloud guidance. Section
  numbers for these are from the published texts as known, not re-checked
  today. CIS benchmark item numbers are not given because the benchmarks
  sit behind registration; the rules cited (rotate at most every 90 days,
  disable after 45 days unused) are the well-known ones. RFC 9700 §4.14 was
  past the part fetched.
- **Whether JOSE has registered ML-DSA** (relevant to D327's migration path).
- **ECDSA nonce generation:** `jsonwebtoken` with `p384` is expected to use
  RFC 6979 deterministic nonces; not read in the dependency's source.
- **Timing side channels on the exchange:** an unknown agent returns before
  the cache lookups (`exchange.rs:201-204`), so the uniform answer may
  differ in timing; not measured.
- **The gateway's handling** of `x-sekisho-mcp-tools` (overwrite and
  removal) was checked in the rendered config tests (`render_mcp.rs`), not
  by running agentgateway.
- **Dex refresh-token absolute lifetime** in production configs: only the
  e2e config was read.
- **Revocation latency** is inferred from the code (NOTIFY plus a 30 s
  safety net); the "within about a second" figure in the docs was not
  re-measured.
