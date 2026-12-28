# Task 14 Part A, review: plan and decisions

BASE 6446af3, the uncommitted change in `crates/` and `docs/`.

## Findings

### Important

**P1. `docs/running.md:58-63` ("After an upgrade"): for an MCP server, turning
the switch on doesn't bring it back for up to a day, and it stops without
notice up to a day after the upgrade.**

- Case: a catalog source with `allow_private_network: false` holds an MCP
  server with the default sign-in (`sign_in` left out), whose host resolves to
  `198.18.0.5` or `64:ff9b::10.1.2.3`. Before the upgrade it was public, probed
  and served.
- After the upgrade, nothing happens until its daily check. Then
  `reachable` fails, `check` answers `ServerState::Unsupported`
  (`crates/sekisho-mcp/src/probe.rs:200-204`), and the gateway leaves the server
  out of every environment (`crates/sekisho-gateway/src/render/mcp.rs:72-77`).
- The admin follows the docs and sets `allow_private_network: true`.
  `record_check` has set the next check to a day later for every state but
  `Unknown` (`crates/sekisho-store/src/mcp/flows.rs:122-140`), and the source's
  update touches no server state (`crates/sekisho-store/src/catalog/sources.rs:250-268`;
  only `flows.rs` and `servers.rs` write `mcp_server_sign_in`, and there is no
  trigger). So the tools stay away for up to 24 hours.
- The docs say "Sekisho doesn't connect to them until you turn it on", which
  reads as: turn it on and it works.
- The mechanism is plan 5's, not this change's. This change is what makes
  servers that worked fall into it, and the task asks the docs to say what an
  upgrade needs.
- Smallest fix, docs only: "Turn it on **before** you upgrade" (the old
  version has the switch), and say that an MCP server Sekisho has already found
  at such an address is asked again only within a day. Better, and small, but
  outside this task's Files: make the entries' servers due when a source's
  switch changes.
- Related and older: `docs/mcp.md:555-558` says anything but "answers" or "401"
  is "unknown, and asked again after 1, 5 and then every 30 minutes". An
  address that isn't allowed is `unsupported`, asked again daily.
- Reach: only installs with MCP servers in these ranges. Read from the code,
  not run against a stack.

### Minor

**P2. `docs/running.md:37-39` and `58-63` don't say that the gateway's own
connections to MCP servers and agents aren't checked.**

- Case: an applied entry with `sign_in: none` at a host that resolves to
  `10.1.2.3`, in a source without the switch. `check_due` skips it
  (`probe.rs:28`), so it is never `Unsupported`; the gateway gets it, since
  `refusal` looks only for loopback and unspecified literals
  (`render/mcp.rs:95-129`). A person's tool call reaches 10.1.2.3. The same goes
  for the A2A route of an agent whose pinned card is kept
  (`render/a2a.rs:55-78`).
- This is a decision, not a bug: plan 5 says agentgateway makes these calls,
  "so as for providers this isn't checked on every call, and plan 8's egress
  rules are the backstop".
- But the new section names only the provider as the exception ("A provider that
  is already saved keeps working"), so it reads as if MCP servers and agents in
  a "Never" or private range stop. The section should say, in one sentence, that
  tool and agent calls that go through the gateway aren't checked at each call,
  so a network rule must keep the gateway from metadata addresses.

**P3. `crates/sekisho-store/src/address.rs:313-321`: the rule for
`64:ff9b:1::/48` refuses good hosts and lets metadata addresses through.** It is
the plan's text, built as written. See the open question.

**P4. The design doesn't state the new rule everywhere
(`2026-11-08-sekisho-release-1-design.md`).** Section 9.3 (lines 846-849) still
says "link-local, unspecified and cloud metadata addresses never are", and
section 10's bullet on provider base URLs (3436-3437) lists the old classes.
The amended bullet (3485-3488) leaves out `0.0.0.0/8` and unspecified addresses,
the newly private ranges, and the exception for `64:ff9b:1::/48`: by its words
("an IPv4 address inside a NAT64 or 6to4 one is judged as itself")
`64:ff9b:1::203.0.113.10` would be public, while the code and the docs make it
private. The code follows the plan; the design's text needs it (rule 5).

**P5. The docs miss places that use the check.**

- `docs/catalogs.md:42`: the switch's row names "the registries and agents its
  entries name", not the MCP servers. They are the commonest use, and after the
  upgrade this is the row an admin of such a server reads. (The omission is
  older; the row was edited here.)
- `docs/environments-and-keys.md:252`, Git mode's `allow_private_network`: no
  link to the ranges, though `running.md` names Git mode's setting. The task's
  Docs list left this page out too.
- A sixth user isn't named by the task or by `running.md`: clients' metadata
  documents (`crates/sekisho-auth/src/cimd.rs:126-129`). They are fetched with
  no switch at all, so a document on a host in a newly private range (say
  `198.18.0.5`) is now refused for good, while `running.md:43` says a private
  address works "with `allow_private_network`". `docs/mcp.md:77` says "from a
  public address", which stays true but doesn't link to what public means.

## The five features

| Feature | How the check reaches it | Affected as the task and docs say? |
|---|---|---|
| Providers | `check_destination` when created or changed (`providers.rs:410`), never after | Yes. A saved one keeps working; any `PATCH`, a new key too, checks it again |
| MCP servers | `resolve_checked` in the probes, the connection checks, the connect flow and `Outbound` | Yes for what Sekisho asks; but P1 and P2 |
| Catalog sources | `resolve_checked` before each sync, Git pinned to the answer (`sync.rs:115`); GitHub's API through `Outbound` | Yes. A failed sync changes no entry |
| Registries | `Outbound` for the digest and the token request (`registry.rs`) | Yes. A refused entry keeps the revision in use |
| Agent cards | `Outbound` at each sync (`cards.rs`); `sekisho_ask_*` tools through `may_connect` and `Outbound` | Yes for cards and tools; the A2A route: P2 |

All go through the one `judge` and `classify`; nothing has a list of its own.

## Checked and right

- Every range in the task has its class, compared line by line with `classify`,
  the judge's table and `docs/running.md`'s table: the three agree.
- Order: metadata first, so `fd00:ec2::23` and `fd20:ce::254` win over
  `fc00::/7`; `255.255.255.255` before `240.0.0.0/4`; `::` and `::1` before
  `::/96`; `fe80::/10` before `fec0::/10`.
- `as_ipv4_if_mapped` has the same body as before. `resolve_checked` still
  connects to the NAT64 address, with a test.
- The table's tests cover what Step 1 asks: ends, neighbours, the four kinds of
  IPv4 address inside the three forms, `fec0::1` now private.
- Documentation ranges stay public. Nothing is added to the code beyond the
  task: no new setting, dependency, migration or public function. The three new
  labels are needed.
- Docs: the ranges stand once, in `running.md`; the four pages link there and
  the anchor matches the heading. The corrected sentence in `catalogs.md`
  (metadata was never allowed by the switch) is right and belongs here.
- D362's words ("learns more ranges, for every destination it guards") match.
  No new decision is needed for the code as built.
- Only the task's files are changed in `crates/` and `docs/`.
- Run: `cargo test -p sekisho-store --lib address`: 4 passed. I didn't run the
  four crates again; 859 passed is the builder's claim.

## The open question: `64:ff9b:1::/48`

**Neither keep it nor only loosen it: read all four layouts, and refuse less in
each.**

I ran the code as built from a scratch crate, `resolve_checked` with the switch
on:

| Address | Meaning | Answer today |
|---|---|---|
| `64:ff9b:1:a01:2:300::` | 10.1.2.3, /48 | refused, "unspecified" |
| `64:ff9b:1:a:1:203::` | 10.1.2.3, /56 | refused, "unspecified" |
| `64:ff9b:1:0:a:102:e600:0` | 10.1.2.230, /64 | refused, "multicast" |
| `64:ff9b:1:0:a9:fea9:fe00:0` | **169.254.169.254, /64** | **allowed** |
| `64:ff9b:1:a9fe:a9:fe00:101:101` | **169.254.169.254, /48, with a suffix** | **allowed** |
| `64:ff9b:1:a9:fe:a9fe::` | 169.254.169.254, /56 | refused, only because it ends in zeros |

So the rule isn't "the one that refuses more" where it matters. It blocks every
/48 and /56 host by accident, and lets the metadata address through in /64, and
in /48 and /56 when the suffix isn't zero (RFC 6052 has translators ignore it).

**If it were only looser** (metadata and link-local in the last 32 bits alone),
the plain /48 and /56 forms of the metadata address, refused today by accident,
would open. Someone who can write a catalog entry, or the DNS of a host in a
source with the switch on, could then name the instance metadata service. So
don't loosen without reading the other layouts.

**The rule I'd take:** an address in `64:ff9b:1::/48` is Never when a cloud
metadata or link-local IPv4 address stands at any place RFC 6052 allows: the
last 32 bits, and, when byte 8 is zero, bytes 6-7+9-10 (/48), 7+9-11 (/56) and
9-12 (/64). Otherwise it is Private. Unspecified, `0.0.0.0/8`, multicast and
broadcast stop counting here: under a wrong layout they are only padding, and
under the right one a translator has nowhere useful to send them. What stays
reachable is private and loopback-looking IPv4 behind the translator, which the
admin's switch allows anyway.

Cost: about eight lines and a few rows. A wrong refusal needs `169.254` at a
shifted place, such as 10.169.254.x behind a /48 prefix. Obot reads the same
four layouts (`pkg/safehttp/ip.go`, `nat64LocalUseIPv4`, at `145ca3fe1`). The
judge of the text held one layout to be enough since an admin has allowed the
private network by then; but Never is there to hold with the switch on, and it
didn't have the false refusals before him. It changes the plan's text (Part A)
and `docs/running.md:54-56`, both our call.

It is Minor, not a stop: it takes a network with its own NAT64 at another prefix
than /96, the switch on, and a translator that can reach a metadata service.

## Counts and verdict

Critical 0, Important 1, Minor 4.

**Approve after fixes:** the code meets the task as written. Fix P1's text
before the commit; take P3 now, while the file is open; P2, P4 and P5 are a few
sentences.
