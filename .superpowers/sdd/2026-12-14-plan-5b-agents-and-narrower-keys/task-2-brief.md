### Task 2: The hybrid post-quantum key exchange first (D331, D344)

The fork cherry-picks upstream agentgateway #4670 (`bb98295b`) onto
`sekisho/v1.8.1`, tagged `sekisho-v1.8.1-2`, pinned by digest. Read the
note's Part B. **Steps 5–7 wait for the user** (pushing and the digest);
carry on with Task 3 meanwhile and come back.

**Files:**
- Modify: `crates/sekisho-testkit/src/main.rs` (the recorder),
  `crates/sekisho-e2e/tests/hosts.rs`, `e2e/docker-compose.yml` (the
  recorder's port, then the image pin), `.claude/CLAUDE.md` (pin row),
  `.claude/skills/working-with-agentgateway/SKILL.md` (tag, digest, fixes,
  "after a bump"), `CLAUDE.local.md` ("Patched agentgateway")
- Docs: `docs/running.md` (the gateway is v1.8.1 with three fixes, the
  third being the hybrid key exchange first on every TLS backend)
- Outside this repository: `C:\Users\arind\Projects\agentgateway-sekisho`

**Interfaces:**
- Produces: `sekisho-mock-model` listens on `:8443` (plain TCP), parses a
  TLS ClientHello and records `{sni, supported_groups: Vec<u16>,
  key_shares: Vec<{group: u16, len: usize}>}`; `GET /_tls/hellos` on
  `:8000` returns them as JSON.

- [ ] **Step 1: Write the parser's unit tests** in the testkit on a
  captured ClientHello (built with rustls' client in the test): groups,
  key shares and SNI are read; a truncated or oversized record is refused
  without a panic.
- [ ] **Step 2: Write the e2e test** in `hosts.rs`,
  `the_gateway_offers_the_hybrid_key_exchange_first`: an
  `openai_compatible` provider at `https://mock-model:8443/v1`
  (`allow_private_network`); one chat call (any 5xx is fine); then read
  `/_tls/hellos` and assert for SNI `mock-model`: `supported_groups[0] ==
  0x11EC`, `key_shares[0] == {0x11EC, 1216}`, and a `0x001D` share of 32
  bytes is also present.
- [ ] **Step 3: Implement the recorder** (about 80 lines, bounds-checked)
  and wire the port. **Run the e2e test against `1.8.1-1`** on a fresh
  stack: it must FAIL (first share `0x001D`). That shows it bites.
- [ ] **Step 4:** Ask, then commit the recorder and test:
  `test(e2e): record what the gateway offers in a TLS handshake`.
- [ ] **Step 5 (with the user's yes, in the fork's worktree):** `git
  cherry-pick -x bb98295b` onto `sekisho/v1.8.1` (head `7c706b39`) and run
  the fork's checks that its CI runs. **The user** pushes the branch and the
  tag `sekisho-v1.8.1-2` (never a `v*.*.*` tag) to
  `https://github.com/arindamchoudhury/agentgateway.git`, watches the image
  workflow (its first run with the Node 24 actions), and reads the **index**
  digest (`docker buildx imagetools inspect
  ghcr.io/arindamchoudhury/agentgateway-sekisho:1.8.1-2`).
- [ ] **Step 6: Pin** `e2e/docker-compose.yml` to
  `…:1.8.1-2@sha256:<index digest>`; update the other files above and the
  fork's head and tag in `CLAUDE.local.md`. Run the new e2e test: PASS.
- [ ] **Step 7:** Run every e2e suite once in WSL2 on a fresh stack (`scale`
  last). Record D344 in the SKILL.md "after a bump" list: re-run the hybrid
  test, and drop the patch at the first release that carries #4670. Ask,
  then commit `build: gateway 1.8.1-2 offers the hybrid key exchange first
  (D331)`.

---

