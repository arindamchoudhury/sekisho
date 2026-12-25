### Task 8: Account and sign-in events (D274, D275, D277, D375, D376)

**Left by Task 5:** refusals by the sign-in, consent and connect pages and
a denied device sign-in leave no record yet. D359 covers them: record them
here, and take those lines out of `docs/audit.md`'s unrecorded list.

**Revised 2026-12-25, before it was built,** after a review of this text
against the code at `aec3f51`. What the review found, and the task now
settles:
- sessions end for nine reasons in the code, none of them `logout` or
  `admin`, and five are missing from `REASONS`;
- an idle session is deleted by the purge without ever being ended;
- `forget_users` is also called when a person is disabled, refused at the
  identity provider or loses their connector; `prune` also ends
  connections whose cap or URL changed; `Store::disconnect` doesn't go
  through `retire`;
- a consent page opened in another browser doesn't know who opened it;
  only a connect link does (`connect.rs:171`);
- a failed sign-in often changes nothing, so it has no transaction to
  join, and `auth.failed` didn't collapse, so anyone could make a row per
  request;
- `sekisho-server` depends on `sekisho-auth`, so an extractor in the server
  can't serve the sign-in pages;
- `Store::migrate` runs `mcp::prune` before `ensure_partitions`: once
  `prune` writes records, one retired row in a month without a partition
  would fail the migration, and every retry of it.

**Files:**
- Modify, `crates/sekisho-core/src/audit.rs`: `AuditContext`, `EVENTS`,
  `REASONS`, `COLLAPSING`.
- Modify, `crates/sekisho-store/src/`: `audit/{mod,writer}.rs`,
  `sessions.rs`, `users.rs` (`sign_in`, `set_disabled`), `dex_tokens.rs`
  (`save_dex_token`, `mark_idp_refused`), `offboarding.rs`,
  `oauth_state.rs` (`code_reused`, `approve_device`, `deny_device`),
  `oauth_clients.rs`, `consents.rs`, `mcp/{connections,servers}.rs`,
  `environments.rs` and `catalog/{sources,syncs}.rs` (they call `prune` or
  `forget_entries_of_source`), `lib.rs` (`migrate`: `ensure_partitions`
  before `prune`).
- Modify, `crates/sekisho-auth/src/`: `refusals.rs` (`audit_context`),
  `oauth.rs`, `consent.rs`, `clients.rs` (`kind_of`), `connect.rs`,
  `device.rs`, `registration.rs`, `tokens.rs`, `revalidate.rs`,
  `sweep.rs`, `local.rs`, `exchange.rs` (the `delegated_token.issued` line
  at `:311` becomes an event).
- Modify, `crates/sekisho-mcp/src/{flow,connections}.rs`.
- Modify, `crates/sekisho-server/src/`: `api/mod.rs` (the extractor),
  `api/{users,connectors,local_accounts,connections,environments,catalog_sources}.rs`
  (pass the context), `app.rs` (the hourly purge).
- Test: `crates/sekisho-store/tests/account_events.rs` (new),
  `crates/sekisho-auth/tests/{oauth,consent,connect,device}.rs` (those
  that exist; else in `oauth.rs`), `crates/sekisho-mcp`'s flow tests, e2e
  `people`, `mcp`. Tests that end a session with `"logout"` use
  `"revoked"`.
- Docs: `docs/audit.md` (the events, their reasons, who a record names and
  who it is about; what still isn't recorded),
  `docs/people-and-sign-in.md`, `docs/mcp.md` (connections Sekisho ends
  are recorded with the reason).

**Interfaces:**

*Who acts.*
- `AuditContext` gains `credential: Option<Credential>`, which
  `with_context` copies, and `AuditContext::system()` (no address, no
  User-Agent). Its actor is a verified person or agent, `anonymous`, or
  `system`; its address and User-Agent come from the connection (D277),
  never from a field the client wrote.
- `sekisho_auth::refusals::audit_context(actor, &RequestContext) ->
  AuditContext`, from `api_context`'s result, serves the sign-in pages. The
  server's extractor in `api/mod.rs` calls it for the verified caller,
  with their session as the credential. `sekisho-mcp` can't see
  `sekisho-auth` and is handed a finished context.
- Store functions that write these events gain a trailing `ctx:
  &AuditContext`. Background work (the hourly purge, the key-owner sweep,
  a scheduled sync, `migrate`) passes `AuditContext::system()`; a sync an
  admin applies passes the admin.

*Whom a record is about (decided by the owner, 2026-12-25, D375).* The
actor is who did it: the admin, or `system`. The **target** of
`session.ended`, `account.connected`, `account.connect_refused` and
`account.disconnected` is the person whose session or account it is: kind
`person`, their user ID, their email. What was ended or connected goes in
`details`. Task 13 lets a person read the rows that target them.

*Which way a record goes in (D376).*
- A change writes its record with `audit::record` in its own transaction
  (D358). Functions that change more than one row, or that have no
  transaction today (`create_session_for`, `approve_consent`,
  `delete_consent`, `deny_device`, `register_oauth_client`,
  `save_dex_token`, the password reset's `end_user_sessions`), get one.
- What changes nothing goes through `AuditWriter`: refusals with
  `refused`, and `token.delegated_issued` with `submit`.
- `COLLAPSING` gains `auth.failed`, `account.client_denied` and
  `account.connect_refused`. The collapse key gains the target's ID for
  `account.*` events, so refusals about two people never share a row.
- `audit::record_many(conn, &[AuditEvent])` inserts in chunks of 500, for
  a change that ends many sessions or connections.

*Events:*

| Event | Written | Outcome and reason | Holds |
|---|---|---|---|
| `auth.succeeded` | By `save_dex_token`, the sign-in's last write, in its transaction: never for a sign-in that then failed | success | Actor the person; `details`: connector, flow (`code`, `device`, `connect`), client ID |
| `auth.failed` | By the callback, `finish_sign_in` and the device pages | failure: `idp_refused` (Dex refuses the code, or the callback carries `access_denied`, which Dex v2.46.1's sign-in never sends), `user_disabled` (actor the person: `SignInOutcome::Disabled` carries their ID and email), `unknown_account`, `other_browser`, `expired`, `denied` (Deny on the device page: nobody is signed in there, so `anonymous`), `unavailable` | Flow and client ID, where known |
| `session.opened` (new) | By `create_session_for`, in its transaction | success | Credential the session; client ID, `resource` if any. Joins a session to the address that redeemed its code |
| `session.ended` | Beside each write of `end_reason`, one row per session | success; the reason is `end_reason`, word for word | Target the person; `details`: the ended session's ID and client ID. The credential stays the actor's: the admin's session, the person's own on `/oauth/revoke`, none for `system` |
| `token.delegated_issued` | By the exchange, through the writer | success | Actor the agent on behalf of the person; environment; credential the `jti`; `details`: session, expiry |
| `account.client_registered` | By `register_oauth_client` | success | Actor `anonymous`; target the client; redirects |
| `account.client_approved` | By `approve_consent` | success | Target the client, its name and ID; environment; `details`: how it registered, redirect |
| `account.client_denied` | By `delete_consent`, or the writer when nothing changes | failure: `denied`; `cancelled` (Cancel after approving); `no_access` (the person can't use the environment); `other_browser` and `expired` (actor `anonymous`) | As an approval, where known |
| `account.connected` | By `save_connection` only; a token refresh (`ConnectionLock::replace`, `try_replace`) records nothing | success | Server, its URL, scopes granted; `replaced` when there was one before |
| `account.connect_refused` | By `connect.rs` and `flow.rs`, through the writer | failure; reasons below | Server and URL, where known |
| `account.disconnected` | By `retire` and `Store::disconnect` | success; reasons below | Server, its URL, scopes, connection ID |

- **Why a session ended:** `revoked` (`/oauth/revoke`; the actor is the
  session's person), `disabled`, `offboarded`, `password_reset` and
  `connector_deleted` (the admin), `idp_refused`, `idle`, `reused` and
  `code_reused` (`system`: whoever holds a stolen token is unknown). Task
  11 adds `absolute_limit`.
- **Idle sessions are ended before they are purged.**
  `purge_sign_in_records` first ends, in batches of 500, open sessions
  past `idle_expires_at` (`ended_at = now`, `idle`, the idle time in
  `details`; `now`, so that the month has a partition), one record each.
  It then deletes sessions that ended more than 7 days ago. Two replicas
  can't record one session twice: the update holds only where `ended_at is
  null`.
- **Why a connection ended:** `retire(conn, ended: &[(Uuid, &'static
  str)], ctx, now)` reads the rows' person, server and URL before it
  deletes them. `forget_users` takes the reason from its caller:
  `offboarded`, `disabled`, `idp_refused` or `connector_deleted`.
  `forget_entries_of_source` passes `source_removed`;
  `delete_admin_oauth_client` passes `client_removed`;
  `Store::disconnect` writes `by_person`. `prune` compares each unusable
  connection with what is usable now: the same entry and URL under another
  cap is `cap_changed` (a wider cap ends it too, so the name isn't
  `cap_narrowed`); the same entry at another URL is `server_moved`;
  otherwise `no_environment`.
- **Why a connection was refused:** each `ConnectError` maps to one code:
  `NoSuchServer` `not_found`, `NotNeeded` `not_needed`, `Gone` `expired`,
  `OtherBrowser` `other_browser`, `BeyondCap` `scope_beyond_cap` (the
  scopes in `details`), `OtherIssuer` and `NoClient` `no_oauth_client`,
  `Server` `server_failed`, `WrongAnswer` `wrong_issuer`, `Refused`
  `server_refused`, `Superseded` `superseded`. `Store` is a failure, not a
  refusal: no record. The text in `Server` comes from outside and is never
  recorded. A link opened by someone else is `wrong_person`: the actor is
  who opened it, the target whose link it was. In `flow::finish` the actor
  is `anonymous` until the browser's cookie is checked.
- `clients::kind_of(id) -> ClientKind` tells from the ID alone how a
  client registered (built in, a document's URL, or registered), so an
  approval fetches nothing and `consents` needs no column.
- The page a person without access sees sends `decision=leave`, not
  `deny`: its refusal is already recorded, so leaving adds no row.
- `REASONS` gains `denied`, `cancelled`, `unknown_account`,
  `other_browser`, `not_needed`, `no_oauth_client`, `server_failed`,
  `wrong_issuer`, `server_refused`, `superseded`, `disabled`,
  `connector_deleted`, `password_reset`, `reused`, `code_reused`,
  `cap_changed`; it loses `logout`, `admin` and `cap_narrowed`, which
  nothing writes. `EVENTS` gains `session.opened`.
- `key.created` is Task 9's, with `personal_connections` (D249).

*Not recorded, and `docs/audit.md` says so:* malformed requests (no
`state`, a bad form token), refused registrations (429 or bad metadata),
and **what Dex refuses itself: a wrong password, an unknown email, a
refusal at the identity provider** (the person says no, or isn't in a
required group). Checked against Dex v2.46.1 on 2026-12-25: it answers on
its own page and never sends the browser back, so Sekisho hears nothing
(all run live: wrong passwords, an unknown email, a GitHub
`access_denied`, and an OIDC connector's `allowedGroups`). The docs say to
look in Dex's log: `failed login attempt: Invalid credentials.` with the
email typed, and `failed to authenticate` with the provider's reason. For
an OIDC connector's groups that is `user not a member of allowed groups`,
which doesn't name the person. Dex's metrics count the 401s by route.

- [ ] **Step 1: Write the failing tests.**
  - Store: `each_way_a_session_ends_is_recorded_once` (every reason
    above, with its actor and target); `an_idle_session_is_recorded_
    before_it_is_purged` (nobody refreshes it; two purges at once leave one
    row); `each_way_a_connection_ends_is_recorded_with_its_reason` (every
    reason above, `cap_changed` for a wider and a narrower cap);
    `a_rolled_back_connection_leaves_no_record`;
    `refreshing_a_connection_records_nothing`;
    `migrate_prunes_in_a_month_without_a_partition`;
    `ending_3000_sessions_at_once_records_each`.
  - Auth: `a_sign_in_whose_dex_token_isnt_kept_is_not_a_success`;
    `each_refused_sign_in_has_its_reason`;
    `refused_sign_ins_collapse` (100 callbacks with
    `error=access_denied` from one address are one row, `count` 100);
    `a_link_opened_by_someone_else_names_both`;
    `refusals_about_two_people_are_two_rows`;
    `a_consent_in_another_browser_names_nobody`;
    `deny_cancel_and_leave_differ`;
    `an_approval_says_how_the_client_registered` (each `ClientKind`);
    `a_session_leads_to_its_sign_in`;
    `a_delegated_token_is_recorded_without_the_token`.
  - Both: every reason written is in `REASONS`; no token, code, `state`,
    cookie, header value, PKCE verifier or server error text in any row.
  - e2e `people`: a wrong password on Dex's page, then the right one:
    exactly one `auth.succeeded` and no `auth.failed` (a Dex upgrade that
    starts reporting it fails here).
- [ ] **Step 2: Run** them. Expected: FAIL.
- [ ] **Step 3: Implement.** Keep the lock order: the person, then their
  sessions, then their Dex token, then their connections.
- [ ] **Step 4: Run** the tests, `cargo test -p sekisho-core -p
  sekisho-store -p sekisho-auth -p sekisho-mcp -p sekisho-server`, e2e
  `people` and `mcp` once. PASS.
- [ ] **Step 5: Docs** as listed. Ask, then commit `feat(audit): account
  and sign-in events, each with its reason and whom it is about (D274,
  D275, D375, D376)`.

---

