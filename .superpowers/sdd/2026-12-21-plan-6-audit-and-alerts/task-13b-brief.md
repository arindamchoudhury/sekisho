### Task 13b: The auditor role and audit keys (D382, D383)

**Added 2026-12-27** from the approved design,
`.private/superpowers/specs/2026-12-27-auditor-role-and-audit-keys-design.md`;
read it first. It lands before Task 14, so that Task 17 proves it. Tasks 14
and 16 now take migrations 0032 and 0033.

**Text reviewed before building (2026-12-27):** three Opus reviewers and a
judge (`task-13b-text-review-judge.md` in the ledger folder): 0 Critical, 1
Important and 12 Minor points upheld and applied below.

**Found in the code (2026-12-27, `268885d`):**
- The audit's three routes are in the `me` router, behind `require_user`, and
  their handlers take `Extension<Caller>`. `AuditContext`'s extractor
  (`api/mod.rs:407`) needs a `Caller` too: without one it answers 500.
- `caller.admin` decides four things in `api/audit.rs`: the reader, the 403
  for another person's ID, whether `audit.viewed` is written, and what
  `still_stands` asks again between the pages of an export.
- `Actor` has no way to name a credential that is nobody's. Only
  `audit_events` needs the new kinds: an audit key makes no call.
- A `sekaudit_…` token is neither a `sek_` key nor shaped like a JWT, so the
  hooks refuse it already (`Refusal::Malformed`, 401). Nothing changes there;
  a test holds it.
- `tests/audit_coverage.rs` reads the router's source: a new merged router,
  each changing route and each event must be named.
- An agent can't sign in to the API, and its keys and delegated tokens are
  refused on the audit's routes. So an agent already in a group that is later
  named in `SEKISHO_AUDITOR_GROUPS` gains nothing; the 422 is there so that
  nobody expects otherwise.

**Files:**
- Create: `crates/sekisho-core/src/audit_keys.rs`,
  `crates/sekisho-store/migrations/0031_auditors_and_audit_keys.sql`,
  `crates/sekisho-store/src/audit_keys.rs`,
  `crates/sekisho-server/src/api/audit_keys.rs`
- Modify: `crates/sekisho-core/src/{lib,access,keys,audit}.rs`;
  `crates/sekisho-store/src/{lib,users,offboarding}.rs` and
  `src/audit/{change,query,writer}.rs` (the last two: comments);
  `crates/sekisho-server/src/{auth,config,app,main}.rs`
  and `src/api/{mod,audited,audit,audit_export,users,local_accounts,me,groups}.rs`;
  `crates/sekisho-testkit/src/audit.rs` (`audit_key.` joins `CHANGES`)
- Test: `crates/sekisho-store/tests/{audit_keys,people,offboarding,admin_changes}.rs`
  (the last calls `update_user` and lists a person's fields),
  `crates/sekisho-server/tests/{audit_keys,audit_api,audit_coverage,people}.rs`
  and `tests/common/mod.rs` (the reader of the router's source moves here from
  `audit_coverage.rs`), `crates/sekisho-cli/tests/common/mod.rs` (its
  `Settings`), unit tests beside the code, e2e `audit`
- Docs: Step 7's table

**No new crate.**

**Interfaces: core.**

```rust
// access.rs: never while disabled, like `is_admin`
pub fn is_auditor(marked: bool, access: &Access, auditor_groups: &[String]) -> bool;

// audit_keys.rs
pub const AUDIT_KEY_LIFE: Duration = Duration::days(90);
pub const AUDIT_KEY_MAX_LIFE: Duration = Duration::days(365);
pub struct AuditKeyId(/* 12 characters, as an EnvKeyId */);
pub struct GeneratedAuditKey { pub id: AuditKeyId, pub token: String, pub secret_sha256: [u8; 32] }
pub fn generate_audit_key() -> GeneratedAuditKey;
pub fn parse_audit_token(token: &str) -> Option<(AuditKeyId, String)>;
```

- The token is `sekaudit_` + a 12-character ID + `_` + 32 random bytes in
  base64url (43 characters). `keys.rs` and this file share the code that makes
  and parses the two; `hash_secret` and `verify_secret` serve both.
  `GeneratedAuditKey`'s `Debug` hides the token.
- `ActorKind::AuditKey` and `CredentialKind::AuditKey`, both `"audit_key"`.
  `Actor::audit_key(name)` has no ID.
- `EVENTS` gains `user.auditor_granted`, `user.auditor_revoked`,
  `audit_key.created`, `audit_key.revoked`. `REASONS` stays as it is.

**Interfaces: migration `0031`.**
- `users.auditor boolean NOT NULL DEFAULT false`; `users_agent_is_no_person`
  is made again with `NOT auditor` among what an agent must be.
- `audit_keys (id text primary key, name text not null, secret_sha256 bytea
  not null check (octet_length(secret_sha256) = 32), created_by uuid not null
  references users, created_at timestamptz not null default now(), expires_at
  timestamptz not null, revoked_at timestamptz)`. The name isn't unique, and
  nothing deletes a row: records name its ID.
- `audit_events_actor_kind_check` and `audit_events_credential_kind_check`
  are made again with `'audit_key'` added, dropped and added in one `ALTER
  TABLE`: PostgreSQL carries both to every partition and then reads each only
  once to check them. Every replica is stopped meanwhile, as `docs/running.md`
  asks; it adds only that this upgrade takes longer the more audit records
  there are.

**Interfaces: store.**

```rust
pub struct AuditKey { pub id: AuditKeyId, pub name: String, pub created_by: Uuid,
    pub created_at: OffsetDateTime, pub expires_at: OffsetDateTime,
    pub revoked_at: Option<OffsetDateTime> }
impl AuditKey { pub fn state(&self, now: OffsetDateTime) -> KeyState; }
    // Revoked before Expired before Active; never another

// impl Store
pub async fn create_audit_key(&self, name: &str, created_by: &Uuid,
    expires_at: Option<OffsetDateTime>, ctx: &AuditContext) -> Result<(AuditKey, String)>;
pub async fn list_audit_keys(&self) -> Result<Vec<AuditKey>>;   // newest first
pub async fn find_audit_key(&self, id: &AuditKeyId) -> Result<Option<(AuditKey, [u8; 32])>>;
pub async fn revoke_audit_key(&self, id: &AuditKeyId, ctx: &AuditContext) -> Result<()>;

pub struct UserChange { pub admin: Option<bool>, pub auditor: Option<bool>, pub disabled: Option<bool> }
pub async fn update_user(&self, id: &Uuid, change: UserChange, now: OffsetDateTime,
    ctx: &AuditContext) -> Result<()>;   // replaces its two Option<bool>
```

- `create_audit_key` checks the name with `check_label`, as `env_keys` does.
  `expires_at`: 422 "must be in the future", or "an audit key lasts at most
  365 days"; none is now + `AUDIT_KEY_LIFE`. It locks its maker's row `FOR
  SHARE` and refuses a disabled one: `StoreError::Conflict`, "a disabled person
  can't make an audit key" (409; it is reached only when they are disabled
  while they ask). So offboarding, which locks that row `FOR UPDATE`, either
  lists the key or stops it.
- Revoking again changes nothing and records nothing. `NotFound` for an ID
  that isn't there. None of this calls `notify`: nothing caches these keys.
- The records' target is `audit_key:<id>` with the key's name; `details` holds
  `key_id`, so that the filter `key` finds them, and `expires_at`. They commit
  with the change (D358).
- `User` and `PersonRecord` gain `auditor`. A state still fits its 16,384
  bytes: `GROUPS_MAX_BYTES` stays, and the test with the largest groups holds
  it. `user.auditor_granted` and `user.auditor_revoked` target the person,
  with the states before and after, only when the mark changes, and without
  the admin mark's `via`: only the users API sets this one. The mark for an
  agent is a 422 on `auditor`, by `agent_cannot`.
- `Offboarded.audit_keys_made: Vec<AuditKey>`: the leaver's keys that are
  neither revoked nor expired, read in the same transaction, by name then ID.
  They are left alone. `user.offboarded`'s `details` gains the count,
  `audit_keys_made`.

**Interfaces: server.**

```rust
// auth.rs
pub struct Caller { /* as now */ pub auditor: bool }   // the mark or a group
#[derive(Clone)]
pub enum AuditCaller { Person(Box<Caller>), Key(AuditKey) }
impl AuditCaller {
    pub fn reads_everything(&self) -> bool;   // an admin, an auditor, any key
    pub fn id(&self) -> Option<Uuid>;         // the person's; none for a key
}
pub async fn require_audit_reader(State(state): State<AppState>, req: Request, next: Next) -> Response;
pub(crate) async fn still_stands(state: &AppState, caller: &AuditCaller) -> Result<bool, StoreError>;
```

- `require_audit_reader` guards a router `audits` with the audit's three
  routes, taken out of `me`. A bearer that `parse_audit_token` reads is judged
  as an audit key alone; any other goes to `caller()`, as `require_user` does.
  It puts an `AuditCaller` in the request, and for a person the `Caller` too.
- An audit key is found in the database at every request. Unknown, or known
  with a wrong secret: 401 "unknown key", reason `unknown_key`, actor
  anonymous, the ID recorded only when the key exists. Revoked: `revoked`;
  past its end: `expired`; both with the key as the actor.
- Anywhere else on the API an audit key is a token that doesn't verify, so
  `caller()` answers 401 and records `auth.refused` with `invalid_token`,
  anonymous. `bad_token` adds the key's ID if there is such a key, as it does
  for an environment key, so that a leaked one that is tried out can be found
  and revoked. That is one read of the database, only for a token
  `parse_audit_token` reads; if it fails, the ID is left out and the answer is
  the same 401. The message says where each kind of key works. `/internal` and
  the gateway (`malformed_credential`) name no key.
- `still_stands`: a person as now, except that who read everything must still
  read everything, as an admin or an auditor, whichever it was; a key must
  still be active. An export asks before each page of 1,000.
- `AuditContext`'s extractor takes the actor and the credential from an
  `AuditCaller::Key` when there is no `Caller`.
- `audit.viewed`: a key's every read; an auditor's as an admin's, not when the
  filter names only themselves. The collapsing key holds the credential, so
  two audit keys with one name never share a record.
- The 403 says "only admins and auditors read other people's records: …".
- `SEKISHO_AUDITOR_GROUPS`: parsed and refused at the start exactly as
  `SEKISHO_ADMIN_GROUPS`; `Settings.auditor_groups`, `AppState::auditor_groups()`.
- Adding an agent to an auditor group is 422 on `user`: "an agent can't be in
  an auditor group".

| Route (an admin's) | Body and answer |
|---|---|
| `POST /api/v1/audit-keys` | `{"name", "expires_at"?}`, unknown fields refused. 201: the key below and `token`, this once |
| `GET /api/v1/audit-keys` | Every key: `id`, `name`, `state` (`active`, `expired`, `revoked`), `created_by`, `created_by_email`, `created_at`, `expires_at`, `revoked_at` |
| `POST /api/v1/audit-keys/{id}/revoke` | 204, again too; 404 for one that isn't there |
| `PATCH /api/v1/users/{id}` | also takes `auditor`. An admin may change their own: it takes nothing from them |
| `POST /api/v1/users/{id}/offboard` | `audit_keys_made`: `[{"id", "name", "expires_at"}]` |

`GET /api/v1/me` gains `auditor` (the mark or a group). The users API gains
`auditor` (the mark) and `auditor_by_group`. An admin who is neither has
`false` in both and reads everything all the same.

- [ ] **Step 1: Core, test first.** Unit tests: `an_auditor_by_mark_or_group`
  (the cases of `is_admin`'s test, disabled ones included);
  `an_audit_token_round_trips`; `neither_kind_of_key_parses_as_the_other`;
  `a_malformed_audit_token_is_none` (the cases of `parse_token`'s test);
  `an_audit_key_never_prints_its_secret` (`{:?}` of `GeneratedAuditKey`).
  They fail, then `cargo test -p sekisho-core` passes.
- [ ] **Step 2: The migration and the store, test first.**
  - `an_audit_key_is_kept_hashed_and_expires`: no column holds the secret; no
    `expires_at` gives 90 days; now + 365 days is taken, 366 days and a past
    time are 422 on `expires_at`.
  - `two_audit_keys_may_share_a_name`; `revoking_an_audit_key_is_recorded_once`.
  - `a_disabled_admin_makes_no_audit_key`, and
    `offboarding_and_a_new_audit_key_never_miss_each_other`: with the leaver's
    row locked by an open offboarding, a creation waits, then is refused; the
    other way round, the key is in `audit_keys_made`.
  - `offboarding_lists_the_audit_keys_made`: the active ones only, not another
    admin's, still active afterwards, and the count in `user.offboarded`.
  - `an_agent_is_never_an_auditor`: 422 from `update_user`, and the CHECK
    refuses a direct `UPDATE`.
  - `the_auditor_mark_is_recorded`: granted and revoked, before and after, one
    record each, none when nothing changes; `admin`, `auditor` and `disabled`
    in one call leave three.
  - `an_audit_key_can_be_an_actor_in_every_partition`: a database migrated
    only to 0030 (as `tests/people.rs` does for 0004), with a partition and a
    record in it, then to 0031: a record with the new kinds goes into that
    partition and into one made afterwards, and an unknown kind into neither.
  Run `cargo test -p sekisho-store`: PASS.
- [ ] **Step 3: The role in the server, test first** (`tests/people.rs`,
  `tests/audit_api.rs`).
  - `an_auditor_reads_everything`, by the mark and by a group: `/events`,
    `/calls`, `/calls/{request_id}` and an export hold others' records, the
    actor's address included; a filter on another person's ID is 200;
    `audit.viewed` and `audit.exported` name the auditor. A filter on their
    own ID leaves no `audit.viewed`.
  - `an_auditor_changes_and_reads_nothing_else`: every route of the `admin`
    router, taken from the source of `api/mod.rs` with its path parameters
    filled in, answers an auditor 403. The reader learns to say which router a
    route is in and to read `get`; `audit_coverage` keeps what changes
    something. The test fails if it finds 70 methods or fewer there (79 at
    `268885d`). Elsewhere an auditor is an ordinary person: another person's
    agent and its keys are 404, and `GET /api/v1/grants/pending` leaves out a
    request that waits for someone else.
  - `only_an_admin_makes_an_auditor`: an auditor's `PATCH` on themselves and on
    another is 403; an admin sets and removes even their own.
  - `losing_the_role_ends_it`: after the mark goes, the next read holds only
    their own records, and an export under way is cut and recorded as
    `not_allowed`. The same for a group; and an admin who is also an auditor
    keeps the export when only the admin mark goes.
  - `me` and the users API show the fields above; an agent into an auditor
    group is 422; `SEKISHO_AUDITOR_GROUPS` refuses what
    `SEKISHO_ADMIN_GROUPS` does, naming itself (beside its unit tests in
    `src/config.rs`).
- [ ] **Step 4: Audit keys in the server, test first** (`tests/audit_keys.rs`).
  - `an_audit_key_reads_everything`: the three routes and both export formats,
    everyone's records, with the actor kind, name and credential above and no
    actor ID. The same read with two keys of one name leaves two
    `audit.viewed`.
  - `an_audit_key_opens_nothing_else`: **every** route of `api/mod.rs`, by the
    same reader, each method, `get` included: 401, and the routes that let the
    key in are exactly the audit's three. A route added later is in the test
    by itself. One of the refusals is read back: `invalid_token`, anonymous,
    the key's ID; with an ID that doesn't exist, no credential.
  - `an_admin_lists_and_revokes_audit_keys`: newest first, each `state`, the
    maker's email, no secret; revoking again is 204, an ID that isn't there
    404; a field the route doesn't know is 400, a bad name 422.
  - `only_admins_manage_audit_keys`: a person, an auditor, an environment key
    and an audit key get 403, 403, 401, 401.
  - `a_refused_audit_key_is_recorded`: an unknown ID, a wrong secret, revoked
    and expired: the status, the reason, the actor and the credential above.
  - `a_revoked_audit_key_ends_its_export`, and the same for one that expires
    during it: the body ends in an error, `audit.exported` says `not_allowed`.
  - `replacing_a_key_misses_nothing`: a pull with key A, its cursor taken on by
    key B while records are written, A revoked: every record once.
  - `an_audit_key_outlives_its_maker`: offboarded, `audit_keys_made` names the
    key and it still reads.
  - `the_token_is_shown_once`: only the creation's answer has it; no record, no
    list and no captured log line has the token or its secret.
- [ ] **Step 5: The bookkeeping tests.** `api/audited.rs`: the two new changing
  routes with their events, and `user.auditor_granted` and
  `user.auditor_revoked` on `PATCH /api/v1/users/{id}`; `merged` in
  `audit_coverage.rs` gains `"audits"`. `cargo test -p sekisho-server`: PASS.
- [ ] **Step 6: The e2e tests** (`crates/sekisho-e2e/tests/audit.rs`), which
  run in Step 8.
  - `an_audit_key_reads_the_audit_and_the_gateway_refuses_it`: made by the
    admin, it pulls a record of a model call another person made; as a bearer
    on a model route, the MCP endpoint and an A2A route it gets 401, each with
    an `auth.refused`; revoked, its next pull is 401.
  - `an_auditor_exports_the_audit`: an admin marks a person, whose `sekisho
    audit export` holds another person's records.
- [ ] **Step 7: Docs**, from the code as built:

  | Page | What |
  |---|---|
  | `docs/audit.md`, "Who reads what" | Admins, auditors and audit keys read everything; `audit.viewed` for each |
  | the same, the start of "Reading and exporting"; "Exports"; "What a record holds"; "Changes" | An audit key works there too, not only a session token. An export is also cut when an auditor stops being one, or the key ends. An audit key can be the actor, with a name and no ID, and the credential. Whom an `audit_key.…` record is about |
  | the same, new "Audit keys" after it | Making, listing, revoking and replacing one; how long it lasts; that it works nowhere else, and that a refusal on another API route names it (one at the gateway doesn't); that it outlives its maker and what to do when they leave; a pattern for secret scanners, `sekaudit_[a-z2-7]{12}_[A-Za-z0-9_-]{43}` |
  | the same, "Into a SIEM" | The loop below, with an audit key. Its notes that change: one for `calls` runs in a directory of its own; a 401 and a 400 stop it, everything else is printed and tried again; a new key is put in the file before the old one is revoked. The key's `expires_at` belongs in a calendar: nothing warns before it. The warning about a person who loses the role stays, for programs that run as one |
  | the same, the tables | The four events; for OCSF, `audit_key.…` is Entity Management (3004), and a key as the actor has no `actor.user.uid`; "an admin" becomes "an admin, an auditor or an audit key" for `audit.viewed`, its collapsing and `audit.exported` |
  | `docs/people-and-sign-in.md` | "People": the mark, which an admin may remove from themselves, unlike the admin mark; "You": `auditor`; "Groups": `SEKISHO_AUDITOR_GROUPS` and agents; "Offboarding": `audit_keys_made` |
  | `docs/api.md` | Who may call what: auditors, and audit keys on three routes, so not every call needs a session token; the IDs that aren't UUIDs; the 401 and 403 rows; the new routes and fields |
  | `docs/running.md` | `SEKISHO_AUDITOR_GROUPS`; that the upgrade reads all of `audit_events` once, so it takes longer the more there is |
  | `docs/agents.md` | An agent and the auditor groups; who reads an agent's records |
  | `docs/cli.md` | Who `sekisho audit export` exports everything for |
  | `README.md`, `docs/README.md` | The role and the keys where audit is described; what e2e now proves |
  | Comments | Those that say only an admin's reads are recorded, or that only admins read everything |

  The loop for "Into a SIEM". The key reads everyone's records for months, so
  it is in no command's arguments, which others on the machine can see. A
  person's token is refused at the start, since it could answer with fewer
  records and no error. curl's own exit counts besides the status: a page cut
  short also says 200. Run it once by hand against the e2e stack, with a good
  key and then a revoked one.

  ```bash
  umask 077
  server=https://sekisho.example.com
  key_file=/etc/sekisho/audit-key
  next=$(cat cursor 2>/dev/null || echo "from=2026-12-27T00:00:00Z")
  while true; do
    key=$(cat "$key_file") || exit 1
    case $key in
      sekaudit_*) ;;
      *) echo "$key_file holds no audit key" >&2; exit 1 ;;
    esac
    # On curl's input: others on this machine can see its arguments.
    status=$(printf 'Authorization: Bearer %s\n' "$key" |
      curl -sS -m 300 -H @- -o page.json -w '%{http_code}' \
        "$server/api/v1/audit/events?order=recorded&limit=1000&$next") || status=000
    case $status in
      200) ;;
      401) echo "the audit key is revoked, expired or wrong" >&2; exit 1 ;;
      400) cat page.json >&2; exit 1 ;;
      *) echo "HTTP $status; trying again in a minute" >&2; sleep 60; continue ;;
    esac
    # Send them on here. Keep the cursor only once they are stored.
    jq -c '.records[]' page.json >> events.ndjson || exit 1
    cursor=$(jq -er .next_cursor page.json) || exit 1
    next="cursor=$cursor"
    echo "$next" > cursor.new && mv cursor.new cursor || exit 1
    [ "$(jq '.records | length' page.json)" -gt 0 ] || sleep 60
  done
  ```

- [ ] **Step 8: Review, then commit.** Three reviewers and a judge (the rule at
  the top). After their fixes, in WSL2 on the final code: the workspace, fmt
  and clippy, and the e2e suites `audit` and `people` (offboarding and the
  users API change) once each on a fresh stack. Ask, then commit this task's
  files as `feat(audit): an auditor role and audit keys (D382, D383)`.

---

