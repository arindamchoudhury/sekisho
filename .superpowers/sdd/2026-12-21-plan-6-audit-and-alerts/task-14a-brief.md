### Task 14: Webhooks (D362, D363)

**Text reviewed 2026-12-28** by three reviewers and a judge:
`.superpowers/sdd/2026-12-21-plan-6-audit-and-alerts/task-14-text-review-judge.md`
has the reasons. Two commits: the address ranges, which change five
features that exist, then the webhooks.

#### Part A: the address ranges

`crates/sekisho-store/src/address.rs` `classify` guards every destination
Sekisho checks: providers, MCP servers, catalog sources, registries, agent
cards and now webhooks. It treats these as public today:

- **Never,** even with `allow_private_network`: 0.0.0.0/8, 224.0.0.0/4,
  ff00::/8, 255.255.255.255, Teredo 2001::/32, and as metadata
  `fd20:ce::254` (Google) and `fd00:ec2::23` (AWS EKS Pod Identity).
- **Private:** 192.0.0.0/24, 198.18.0.0/15, 240.0.0.0/4 but its last
  address (Google Cloud allows all three as private subnets), fec0::/10,
  and 64:ff9b:1::/48 unless its last 32 bits are an address that is Never.
- **The class of the IPv4 address inside:** 64:ff9b::/96, 2002::/16, and
  ::/96 after `::` and `::1`.
- Unchanged: everything else, the documentation ranges among it.

Only `classify` unwraps an address. `as_ipv4_if_mapped` stays as it is: the
connection goes to the address the lookup gave, which on an IPv6-only
network is the NAT64 one.

**Files:** `crates/sekisho-store/src/address.rs`. **Docs:**
`docs/running.md` (the paragraph on what Sekisho reaches),
`docs/providers-and-models.md`, `docs/catalogs.md`, `docs/mcp.md`: the
ranges, once in `docs/running.md` and linked from the others; that after an
upgrade a host in a range that is now private needs
`allow_private_network`.

- [ ] **Step 1: Write the failing test:** rows in `addresses_are_classified`
  (the module's own; its row for `fec0::1` becomes Private) for
  the first and last address of each range and the neighbours outside it;
  a public, a private, a loopback and a metadata IPv4 inside `64:ff9b::`,
  `2002:` and `::`; `resolve_checked` answers `64:ff9b::cb00:710a`
  unchanged. Run: FAIL.
- [ ] **Step 2: Implement; docs.** `cargo test -p` for `sekisho-store`,
  `-outbound`, `-mcp` and `-server` pass. Review, ask, then commit
  `fix(address): judge more private, relay and metadata ranges (D362)`.

