# Task 14 Part A, review: the judge

BASE `6446af3`, the uncommitted change in `crates/` and `docs/`. Read-only:
nothing but this file was written in the checkout.

**Verdict: approve after fixes.** The code does what the task's text asks.
Upheld: 0 Critical, 1 Important, 10 Minor. One rule of the task's own text
(`64:ff9b:1::/48`) changes. Nothing here is the owner's decision.

Reviews: P = plan, C = correctness, T = tests and docs.

| # | Point | From | Grade | Who |
|---|---|---|---|---|
| J1 | The upgrade note misleads for MCP servers, and says too little for the rest | P1, T-I1 | Important | builder |
| J2 | `64:ff9b:1::/48`: read the four RFC 6052 layouts | P3, C1, T-M1, builder | Minor | builder; plan: controller |
| J3 | Oracle's, Akamai's and Scaleway's IPv6 metadata addresses | C2 | Minor | builder; plan: controller |
| J4 | A public name can resolve into a newly private range | C3 | Minor | builder (in J1's text) |
| J5 | The gateway's own calls aren't checked, and the section doesn't say so | P2, T-M3 | Minor | builder |
| J6 | Client metadata documents have no switch; GitHub's API isn't named | P5, T-M2 | Minor | builder |
| J7 | Two rows about the switch: no link, and MCP servers left out | P5, T-M4 | Minor | builder |
| J8 | Two breaks of the connection address pass every test | T-M5 | Minor | builder |
| J9 | `fc00::/7` has no edge rows | T-M6 | Minor | builder |
| J10 | "All of them must pass" has no test | T-M7 | Minor | builder |
| J11 | The design's text doesn't have the new rule | P4 | Minor | controller |

A separate follow-up, not part of this commit: F1, at the end of J1.

## J1. The upgrade note (Important, builder)

**Checked, true.** `check_due` asks only servers with `sign_in: auto`, no
required pre-registered client and no scope cap (`probe.rs:24-31`).
`reachable` fails on an address the source doesn't allow, `check` answers
`Unsupported` (`probe.rs:200-204`), the renderer drops the server
(`render/mcp.rs:72-77`), and `record_check` asks again after one day for
every state but `Unknown` (`flows.rs:122-140`). `update_source` writes only
`catalog_sources` (`catalog/sources.rs:250-268`). So turning the switch on
later changes nothing for up to a day, while the note says "until you turn it
on". Tried to disprove it by the `challenged` flag: a server that has once
challenged stays `oauth`, so those aren't dropped; all other `auto` ones are.

Important by the brief's grades: the page's one instruction leaves working
servers off. The reach is small.

**What happens to each kind, from the code:**

| Destination | After the upgrade | After the switch is on |
|---|---|---|
| Saved provider | Keeps working; checked at the next change, a new key alone too (`validate` in `update_provider`) | - |
| Git source, Git mode | Syncs fail; a failed sync changes no entry (`sync.rs:115-124`) | The next sync; the switch alone doesn't make it due (`rereads`) |
| Registry, agent card | The entry is refused at the sync and keeps the revision in use | The next sync |
| MCP server, `auto` | Leaves the tools at its next daily check | Up to a day later |
| Other MCP servers | Stay: the gateway calls them. Sekisho's own requests fail: connecting an account, listing tools, instructions | At once, or at the next round |
| `sekisho_ask_<agent>` | Fails (`tools.rs:1078`) | At once |
| The agent's own route | Keeps working (`render/a2a.rs:55-78`) | - |

**Fix: replace the whole section "Private and refused addresses" in
`docs/running.md`** (it carries J1 to J6; rewrap as needed):

```markdown
### Private and refused addresses

Sekisho checks the addresses of a provider's `base_url` when the provider is
saved, and those of the outside hosts above, and of GitHub's API in [Git
mode](environments-and-keys.md#git-mode), at each connection it makes. If a
host has several addresses, all of them must pass.

| Address | Rule |
|---|---|
| Private and local: `10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`, `100.64.0.0/10`, `127.0.0.0/8`, `192.0.0.0/24`, `198.18.0.0/15`, `240.0.0.0/4`, `::1`, `fc00::/7`, `fec0::/10`, `64:ff9b:1::/48` | Only with `allow_private_network` on the provider or the catalog source, or in Git mode's settings |
| Cloud metadata: `169.254.169.254`, `100.100.100.200`, `168.63.129.16`, `fd00:ec2::254`, `fd00:ec2::23`, `fd20:ce::254`, `fd00:c1::a9fe:a9fe`, `fd00:a9fe:a9fe::1`, `fd00:42::42` | Never |
| Link-local, unspecified, reserved, multicast and Teredo: `169.254.0.0/16`, `0.0.0.0/8`, `224.0.0.0/4`, `255.255.255.255`, `::`, `fe80::/10`, `ff00::/8`, `2001::/32` | Never |
| Any other | Allowed |

"Never" holds with `allow_private_network` too, and for the addresses that
are inside a private range.

An IPv6 address that carries an IPv4 one is judged by the IPv4 one: NAT64
(`64:ff9b::/96`), 6to4 (`2002::/16`), and the forms `::ffff:10.0.0.1` and
`::10.0.0.1`. So on an IPv6-only network a public host works as usual, and a
private one needs `allow_private_network`. An address in `64:ff9b:1::/48`, a
network's own NAT64, is private whatever it carries. It is refused if a cloud
metadata or link-local IPv4 address is at any place where NAT64 may put one
(RFC 6052, for a prefix of 48, 56, 64 or 96 bits). With a 48- or 56-bit prefix
that also refuses a few private hosts whose own address has `169.254` in it,
such as `10.169.254.5`.

Two things have no `allow_private_network`:

- A client's [metadata document](mcp.md#a-client-id-metadata-document) must be
  at an address in the last row, "Any other".
- agentgateway makes the model calls, the calls to MCP servers' tools and the
  calls to an agent's address. Sekisho doesn't check the addresses of those
  calls: keep the gateway away from cloud metadata addresses with a rule in
  your network.

**Before you upgrade**, look for hosts that an earlier version took for
public: those in `192.0.0.0/24`, `198.18.0.0/15`, `240.0.0.0/4`, `fec0::/10`
and `64:ff9b:1::/48`, and those at a private IPv4 address inside an IPv6 one.
A public name counts too if your network's DNS answers it with such an
address, as Istio's DNS proxy (`240.240.0.0/16`) and some VPN clients do. Turn
`allow_private_network` on for them **before** the upgrade: the earlier
version has the setting, and nothing stops. A host in a "Never" row must move.

If you turn it on only afterwards:

- A provider that is already saved keeps working. It is checked the next time
  you change it, even if you change only its key.
- A repository there can't be synced, and an entry whose registry or agent
  card is there is refused at the next sync. Environments keep what they have.
  The first sync after the change puts it right; you can [start
  one](catalogs.md#syncs).
- An MCP server whose sign-in Sekisho [finds out
  itself](mcp.md#how-sekisho-knows-a-server-signs-people-in) leaves its
  environments' tools at its next daily check, and comes back up to a day
  after you turn the setting on. Other MCP servers stay, but until then nobody
  can connect an account to them.
- `sekisho_ask_<agent>` tools fail until then.
```

In
`docs/providers-and-models.md` "says what an upgrade changes" stays right.

**And `docs/mcp.md`, "How Sekisho knows a server signs people in".** Its list
says anything but an answer or a 401 is asked again after 1, 5 and 30 minutes.
Not so for `Unsupported`. After "- anything else: unknown, …" add:

```markdown
- its host doesn't resolve, or is at an address its source doesn't allow, or
  is Sekisho's own: left out of the tools, and asked again a day later.
```

and start the "anything else" item with "- it answers anything else, or
nothing:".

**The delay itself: docs only in this commit, a follow-up of its own (F1).** It is
older than this change, and wider than the reviewers say: `resolve_checked`
also fails when the **DNS lookup** fails or passes 5 s. So one DNS failure at the
daily check takes a working server's tools away for a day. The smallest fix
needs no link between sources and servers: in `record_check` ask an
`Unsupported` server again like an unknown one,

```rust
let soon = matches!(state, ServerState::Unknown | ServerState::Unsupported(_));
```

bound where `unknown` is now. The retry costs one lookup and sends nothing. Test:
in `crates/sekisho-store/tests/mcp.rs`, beside the 1, 5, 30 minute loop, the
same loop with `ServerState::Unsupported("…".into())`; then change the two
docs passages above ("a day later" becomes "after 1, 5 and then every 30
minutes", "up to a day" becomes "within half an hour"). I'd do it right after
this commit. I read this in the code and didn't run it.

## J2. `64:ff9b:1::/48` (Minor, builder; plan and design: controller)

**Decision: read the four layouts, refuse less in each, and don't look at
byte 8.** P's and C's rule, with one change.

**The rule.** For an address in `64:ff9b:1::/48`, with bytes counted from 0,
read an IPv4 address at each of these places:

| Prefix | Bytes |
|---|---|
| /96 | 12, 13, 14, 15 |
| /48 | 6, 7, 9, 10 |
| /56 | 7, 9, 10, 11 |
| /64 | 9, 10, 11, 12 |

- **Never** if any of them is a cloud metadata or link-local address.
- **Private** otherwise. A reading in 0.0.0.0/8, multicast or broadcast
  doesn't count.
- **Byte 8 (the `u` octet) is skipped and never a condition.**

**Evidence.** RFC 6052 section 2.2, figure 1, has these places, and says
translators SHOULD ignore a suffix that isn't zero. RFC 8215 section 4.1 says the
shortest prefix reported from a live network was a /64, and picked the /48 to
hold several of those. So a /64 is a normal case, and it is the one where the
metadata address passes today; a /56, or the whole /48 as one prefix, is
allowed but rarer. I ran the code as built
and the new rule side by side:

- As built, every host behind a /48 or /56 prefix with a zero suffix is
  refused with the switch on ("an unspecified address"). Before this change
  they worked.
- As built, 169.254.169.254 behind a /64 prefix
  (`64:ff9b:1:0:a9:fea9:fe00:0`) is Private: allowed with the switch, against
  "Never".

**Why not Obot's byte 8 condition** (also P's and C's). RFC 6052 says byte 8
MUST be zero in every layout, the /96 one too, so an address with another
value is never a valid one and refusing it costs nobody anything. But a
translator may not check: Jool's `__rfc6052_6to4`
(`src/mod/common/rfc6052.c`, `main`) reads bytes 6, 7, 9, 10 and never looks
at byte 8; TAYGA drops such a packet. With the condition,
`64:ff9b:1:a9fe:ffa9:fe00::` would open, which the current rule refuses by
its zeros. Without it, the code is shorter too.

**What the new rule opens.** Compared on 40 million addresses in the range made
of awkward bytes: every address that goes from Never to Private was Never only
for a last reading in 0.0.0.0/8, multicast or broadcast. No address with a
metadata or link-local reading, at any place, is allowed. What is opened
matters to nobody: TCP doesn't connect to multicast or broadcast; 0.0.0.0 at
worst is the translator itself, as is 127.0.0.1, which is Private already.
All of it still needs the switch.

**What it refuses wrongly:** an address `a.169.254.x` or `a.b.169.254` behind a
/48, and `a.169.254.x` behind a /56 prefix; also every host behind a prefix
that itself holds 169.254. Acceptable, and in the docs text.

**Not "keep it and document it" (T):** the docs sentence would tell admins that
two of the RFC's layouts can't be used, while the metadata hole stays. The fix
is six lines in a branch this change adds. **Not "only loosen" (the builder):**
`64:ff9b:1:a9fe:a9:fe00::` would open.

**Code** (compiled and run in a scratch crate):

```rust
} else if segments[..3] == [0x64, 0xff9b, 1] {
    // 64:ff9b:1::/48, a network's own NAT64 (RFC 8215), usually to
    // private IPv4. The IPv4 address is where RFC 6052 puts it for a
    // prefix of 96, 48, 56 or 64 bits, and only that network knows
    // which. So all four are read, for the two classes that a wrong
    // reading of zeros or of a prefix doesn't give. Byte 8 is skipped:
    // it must be zero, but not every translator checks.
    let bytes = a.octets();
    [[12, 13, 14, 15], [6, 7, 9, 10], [7, 9, 10, 11], [9, 10, 11, 12]]
        .map(|at| classify(IpAddr::V4(at.map(|i: usize| bytes[i]).into())))
        .into_iter()
        .find(|class| matches!(class, Class::Never(METADATA | LINK_LOCAL)))
        .unwrap_or(Class::Private(PRIVATE))
}
```

`inside(6)` stays for `64:ff9b::/96` and `::/96`.

**Test rows,** in place of the ones from `64:ff9b:1::` to
`64:ff9b:1:2:3:4:169.254.0.1` (the neighbours `64:ff9b:0:ffff:…` and
`64:ff9b:2::` stay Public; correct the comment above them). Every class below
is from a run:

| Address | What | Class |
|---|---|---|
| `64:ff9b:1::` | first | Private(PRIVATE) (was Never) |
| `64:ff9b:1:ffff:ffff:ffff:ffff:ffff` | last | Private(PRIVATE) (was Never) |
| `64:ff9b:1::10.1.2.3` | /96 | Private(PRIVATE) |
| `64:ff9b:1::203.0.113.10` | /96, public | Private(PRIVATE) |
| `64:ff9b:1::127.0.0.1` | /96, loopback | Private(PRIVATE) |
| `64:ff9b:1:abcd:0:5431:10.1.2.3` | RFC 8215's example prefix | Private(PRIVATE) |
| `64:ff9b:1:a01:2:300::` | 10.1.2.3, /48 | Private(PRIVATE) |
| `64:ff9b:1:a:1:203::` | 10.1.2.3, /56 | Private(PRIVATE) |
| `64:ff9b:1:0:a:102:300:0` | 10.1.2.3, /64 | Private(PRIVATE) |
| `64:ff9b:1:0:a:102:e600:0` | 10.1.2.230, /64 | Private(PRIVATE) |
| `64:ff9b:1::169.254.169.254` | /96 | Never(METADATA) |
| `64:ff9b:1:a9fe:a9:fe00::` | 169.254.169.254, /48 | Never(METADATA) |
| `64:ff9b:1:a9:fe:a9fe::` | the same, /56 | Never(METADATA) |
| `64:ff9b:1:0:a9:fea9:fe00:0` | the same, /64 | Never(METADATA) |
| `64:ff9b:1:a9fe:a9:fe00:101:101` | /48, a suffix | Never(METADATA) |
| `64:ff9b:1:0:64:6464:c800:0` | 100.100.100.200, /64 | Never(METADATA) |
| `64:ff9b:1:a9fe:ffa9:fe00::` | /48, byte 8 not zero | Never(METADATA) |
| `64:ff9b:1:2:3:4:169.254.0.1` | /96 | Never(LINK_LOCAL) |

Breaks to try: leave out each of the four places; add a byte 8 condition;
match every `Class::Never(_)`.

**Plan text (controller),** `2026-12-21-plan-6-audit-and-alerts.md`, Part A.

Old:

```
- **Private:** 192.0.0.0/24, 198.18.0.0/15, 240.0.0.0/4 but its last
  address (Google Cloud allows all three as private subnets), fec0::/10,
  and 64:ff9b:1::/48 unless its last 32 bits are an address that is Never.
```

New:

```
- **Private:** 192.0.0.0/24, 198.18.0.0/15, 240.0.0.0/4 but its last
  address (Google Cloud allows all three as private subnets), fec0::/10,
  and 64:ff9b:1::/48, unless a cloud metadata or link-local IPv4 address is
  at one of the places RFC 6052 has for a /48, /56, /64 or /96 prefix
  (bytes 6, 7, 9, 10; 7, 9-11; 9-12; 12-15), whatever byte 8 is: then
  Never. Changed by the code review (2026-12-28): the last 32 bits alone
  refused every host behind a /48 or /56 prefix and let the metadata
  address through behind a /64 one.
```

## J3. Three more metadata addresses (Minor, builder; plan: controller)

**Upheld, all three:** each is on a page of the vendor's own, read today, and
each is inside `fc00::/7`, so Private now and opened by the switch.

| Address | Source |
|---|---|
| `fd00:c1::a9fe:a9fe` | Oracle, [Getting instance metadata](https://docs.oracle.com/en-us/iaas/Content/Compute/Tasks/gettingmetadata.htm): for IPv6-only VNICs |
| `fd00:a9fe:a9fe::1` | Akamai, [Metadata service API](https://techdocs.akamai.com/cloud-computing/docs/metadata-service-api). It also lists `fe80::a9fe:a9fe`, link-local, so Never already |
| `fd00:42::42` | Scaleway's own docs repository, `scaleway/docs-content`, `pages/instances/how-to/use-cloud-init.mdx` (the page itself answers 403 here), and its CLI's documentation. Its IPv4 one, 169.254.42.42, is link-local |

**Not Alibaba's reported `fd00:100::100:200`:** I found it only in a cloud-init
issue and pull request, on no Alibaba page.

Not looser and not a regression, so Minor; but the docs promise "Cloud
metadata: Never", and it is three lines. Fix:

```rust
/// Instance metadata over IPv6: AWS, AWS EKS Pod Identity, Google Cloud,
/// Oracle Cloud, Akamai (Linode) and Scaleway.
const METADATA_V6: [Ipv6Addr; 6] = [
    Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254),
    Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x23),
    Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254),
    Ipv6Addr::new(0xfd00, 0xc1, 0, 0, 0, 0, 0xa9fe, 0xa9fe),
    Ipv6Addr::new(0xfd00, 0xa9fe, 0xa9fe, 0, 0, 0, 0, 1),
    Ipv6Addr::new(0xfd00, 0x42, 0, 0, 0, 0, 0, 0x42),
];
```

Rows: the three, Never(METADATA); one neighbour of each, Private(PRIVATE):
`fd00:c1::a9fe:a9ff`, `fd00:a9fe:a9fe::2`, `fd00:42::43`. The docs row is in
J1's text.

**Plan text (controller).** Old:

```
  ff00::/8, 255.255.255.255, Teredo 2001::/32, and as metadata
  `fd20:ce::254` (Google) and `fd00:ec2::23` (AWS EKS Pod Identity).
```

New:

```
  ff00::/8, 255.255.255.255, Teredo 2001::/32, and as metadata
  `fd20:ce::254` (Google), `fd00:ec2::23` (AWS EKS Pod Identity),
  `fd00:c1::a9fe:a9fe` (Oracle), `fd00:a9fe:a9fe::1` (Akamai) and
  `fd00:42::42` (Scaleway), each from the vendor's own page.
```

## J4. Placeholder addresses (Minor, builder)

**Upheld.** Istio's page on its DNS proxy names `240.240.0.0/16` for the
addresses it gives. A `github.com` source without the switch then stops, and an
admin wouldn't look for `github.com` in a list of private ranges. Refusing is
right. One sentence, in J1's text. I didn't check the Clash case at a primary
source, so the text says "some VPN clients" without a range or a name.
C's second sentence (that the switch opens the whole source) isn't needed: the
table's rule says where the switch is.

## J5. The gateway's own calls (Minor, builder)

**Upheld.** `refusal` refuses only loopback and unspecified hosts written in
the URL (`render/mcp.rs:95-129`), and a `sign_in: none` server is never asked
by `check_due`. So a "Never" address stays in the gateway's config. That is
plan 5's choice (its line 1176: "isn't checked on every call, and plan 8's
egress rules are the backstop"), so no code. But the section says "Never" and
names only the saved provider as an exception. The text is in J1's.

## J6. Metadata documents and GitHub's API (Minor, builder)

**Upheld.** `cimd.rs:126-129` passes `allow_local`, false outside tests, so no
setting helps such a document in a newly private range. `github.rs:138` passes
Git mode's own switch, and the section doesn't name GitHub's API. The text is in
J1's. Also in `docs/mcp.md`, "A client ID metadata document", replace "from a
public address" with:

```markdown
from a [public address](running.md#private-and-refused-addresses)
```

## J7. Two rows about the switch (Minor, builder)

**Upheld.** MCP servers do go by their source's switch (`probe.rs:190`).

- `docs/catalogs.md`, `allow_private_network`: "and the registries and agents
  its entries name" becomes "and the registries, MCP servers and agents its
  entries name".
- `docs/environments-and-keys.md`, Git mode's row:

```markdown
| `allow_private_network` | no | `true` lets the Git host and GitHub's API be on a [private or local address](running.md#private-and-refused-addresses) |
```

**Plan text (controller),** Part A's **Docs:** after `docs/mcp.md` add
`docs/environments-and-keys.md`.

## J8. The connection address (Minor, builder)

**Upheld by reading.** No test sends `::1`, `::a.b.c.d`, `2002:` or a mapped
address through `resolve_checked` and looks at the answer. `to_ipv4()` instead
of `to_ipv4_mapped()` would turn `::1` into 0.0.0.1 and refuse it for good,
unseen. Add to `resolving_answers_only_checked_addresses`:

```rust
for (asked, answered) in [
    ("::1", "[::1]:443"),
    ("::10.1.2.3", "[::10.1.2.3]:443"),
    ("2002:a01:203::", "[2002:a01:203::]:443"),
    ("64:ff9b:1:a01:2:300::", "[64:ff9b:1:a01:2:300::]:443"),
    ("::ffff:127.0.0.1", "127.0.0.1:443"),
] {
    let answered: SocketAddr = answered.parse().unwrap();
    assert_eq!(
        resolve_checked(&v6(asked), 443, true).await.unwrap(),
        [answered],
        "{asked}"
    );
}
```

## J9. `fc00::/7` (Minor, builder)

**Upheld.** This change edits that condition, and the only rows in the range
start with `fd`. Rows: `fbff:ffff:ffff:ffff:ffff:ffff:ffff:ffff` Public,
`fc00::` Private(PRIVATE), `fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff`
Private(PRIVATE), `fe00::` Public.

## J10. Several addresses (Minor, builder)

**Upheld.** The docs now promise it, and `judge` is only ever tested with one
address. In the same module:

```rust
#[test]
fn every_address_of_a_host_must_pass() {
    let ips = |all: &[&str]| all.iter().map(|a| a.parse().unwrap()).collect::<Vec<IpAddr>>();
    let private = ips(&["203.0.113.10", "10.1.2.3"]);
    assert!(judge(&private, false).unwrap_err().contains("10.1.2.3"));
    assert_eq!(judge(&private, true), Ok(()));
    let metadata = ips(&["203.0.113.10", "10.1.2.3", "169.254.169.254"]);
    assert!(judge(&metadata, true).unwrap_err().contains("169.254.169.254"));
}
```

## J11. The design's text (Minor, controller)

**Upheld.** By the design's words `64:ff9b:1::203.0.113.10` is public, and the
older passages have the older list. In
`2026-11-08-sekisho-release-1-design.md`:

1. Section 9.3. Old:

   ```
       `allow_private_network` setting is on; link-local, unspecified and cloud
       metadata addresses never are. The check runs only at save time, since
   ```

   New:

   ```
       `allow_private_network` setting is on; link-local, unspecified and cloud
       metadata addresses never are (the ranges: section 10, "Which addresses").
       The check runs only at save time, since
   ```

2. Section 10. Old:

   ```
   - Provider base URLs are checked for loopback, private, link-local and
     cloud metadata addresses when saved (section 9.3).
   ```

   New:

   ```
   - Provider base URLs are checked when saved (section 9.3), by the rule
     below.
   - **Which addresses (our call; ranges added 2026-12-28).** One rule for
     every destination Sekisho checks:
     - never: cloud metadata (AWS, EKS Pod Identity, Azure, Google, Alibaba,
       Oracle, Akamai, Scaleway), link-local, 0.0.0.0/8 and `::`, multicast,
       broadcast, Teredo;
     - only with `allow_private_network`: loopback, the private and
       carrier-grade NAT ranges, `fc00::/7`, and 192.0.0.0/24, 198.18.0.0/15,
       240.0.0.0/4, `fec0::/10` and `64:ff9b:1::/48`;
     - an IPv4 address inside a NAT64 (`64:ff9b::/96`), 6to4, IPv4-mapped or
       IPv4-compatible one is judged as itself. `64:ff9b:1::/48`, a network's
       own NAT64, is private whatever it carries, and never allowed when a
       metadata or link-local IPv4 address is at any of the places RFC 6052
       has for a /48, /56, /64 or /96 prefix. Obot reads the same places, but
       only when byte 8 is zero; Sekisho doesn't look at that byte, since
       Jool, a common translator, doesn't either;
     - the connection goes to the address the lookup gave, a NAT64 one too.
   ```

3. Section 10, alert webhooks. Old:

   ```
     content, and go only to URLs an admin entered. Like CIMD fetches, they
     refuse private and loopback addresses unless an admin allows that host,
     and link-local, metadata, multicast, broadcast and Teredo ones always; an
     IPv4 address inside a NAT64 or 6to4 one is judged as itself **(our call;
     ranges added 2026-12-28)**. The same check guards every destination.
   ```

   New (CIMD fetches have no switch, so they aren't quite alike):

   ```
     content, and go only to URLs an admin entered. They refuse private and
     loopback addresses unless an admin allows that host, by the rule above
     ("Which addresses"). CIMD fetches go by it too, with no switch.
   ```

No new decision number: it stays D362's "learns more ranges, for every
destination it guards". Run `audit.sh` after the edit.

## Rejected

- **Keep the `64:ff9b:1::/48` rule and add a docs sentence** (T-M1 and T's answer
  to the open question): J2.
- **Only loosen it** (the builder's suggestion): opens the metadata address
  behind /48 and /56 prefixes.
- **The byte 8 condition** (P, C, Obot): J2.
- **Fix the MCP delay in this part, or make servers due when a source's switch
  changes** (P1's and T-I1's "better" fix): outside this part's files, and F1 is
  smaller and also covers a failed lookup.
- **A docs sentence that the switch opens the whole source** (C3's second half):
  said already.

The "seen, not counted" items: I agree they stay as they are. `is_own_address`
doesn't look inside NAT64, but that needs the switch, a translator back to
Sekisho's own network, and TLS on listeners that speak plain HTTP.

## Checked besides

- `cargo test -p sekisho-store --lib address` on the working tree: 4 passed.
- J2's rule in a scratch crate, against the code as built: every row in the
  table, and the comparison above.
- RFC 6052 sections 2.2 and 2.3, RFC 8215 sections 3 to 5, IANA's IPv6
  special-purpose registry, Obot's `pkg/safehttp/ip.go` at `145ca3fe1` (the
  local clone, not fetched).

## Not verified

- F1 isn't run; J8's breaks are judged by reading. The new rows and tests of
  J3, J8, J9 and J10 passed in the scratch crate, J8's through `judge` and
  `as_ipv4_if_mapped` rather than `resolve_checked`.
- The one-day delay is read in the code. T saw it in a test of its own.
- No NAT64 network was used. Jool and TAYGA were read, not run; `main` of
  each, not a release.
- Scaleway's page through its docs repository only.
- The 39 breaks and the comparison over all of IPv4 weren't repeated.

## Owner questions

None. The ranges and the layouts are "our call". F1 is a small bug fix to
schedule; I'd do it next. Its commit needs the owner's yes like any other.

## Re-check of fix round 1 (2026-12-28)

The working tree against `6446af3`: `crates`, `docs`, `.private`.

**Verdict: approve once one docs sentence is corrected (R1, Minor).** The
code, the tests, the plan and the design need nothing more.

**J1 to J11 are done.**

- **Code (J2, J3):** the rule in `classify` is the one above: the four places,
  byte 8 skipped, only metadata and link-local count, else Private. The six
  addresses are right. Nothing else in the file's behaviour changed since the
  first round.
- **Tests (J2, J3, J8, J9, J10):** every row I gave is there with its class.
  `cargo test -p sekisho-store --lib address`: 5 passed. The builder's 18
  breaks are in his report; I didn't repeat them.
- **Docs (J1, J4 to J7):** in place, apart from R1.
- **Plan and design (J2, J3, J7, J11):** both say what the code does: ranges, the
  six metadata addresses, the four places with their bytes, byte 8, and the
  connection to the NAT64 address. Only cosmetic: one line in Part A's
  **Docs** list isn't wrapped.

**The builder's four departures:**

| Departure | Against the code |
|---|---|
| Authorization server and token refresh | **Right.** `token` sends the refresh through `post_form` with the source's switch (`connections.rs`). When that fails the old token serves until it expires, then the call is `Unavailable` |
| `auto` servers that have refused a call stay | **Right in the code, too wide in words:** R1 |
| "Two things go by other rules" | **Right**, better than mine: a provider does have the switch |
| Metadata documents at "a public address" | **Right.** `cimd.rs` passes false outside tests, so only Public passes, a public host's NAT64 address too |
| "Never allowed" for `64:ff9b:1::/48` | **Right.** It is `Class::Never`, which the switch doesn't open |

### R1 (Minor, builder): which MCP servers stay, and what they can't do

`docs/running.md`, "If you turn it on only afterwards", the MCP item. Two
statements are wider than the code:

- "One that has already refused a call for want of a sign-in stays." The
  `challenged` mark is set only when a server that Sekisho took for open or
  unknown refuses a person's call (`refusals.rs`, `open`). A server that
  answered Sekisho's own check with a 401, the usual OAuth server, has no mark
  and does leave, however many calls it refused later. Its admin would read
  that it stays.
- "nobody can connect an account to them" (my own text was wrong here): for a
  personal header Sekisho only shows a form and keeps the value, and contacts
  nobody (`connect.rs`, `load` and `form_page`). Only OAuth sign-in fails, at
  `discover`.

Replace the item with:

```markdown
- An MCP server whose sign-in Sekisho [finds out
  itself](mcp.md#how-sekisho-knows-a-server-signs-people-in) leaves its
  environments' tools at its next daily check, and comes back up to a day
  after you turn the setting on. Two kinds stay: a server whose entry settles
  the sign-in, and one that Sekisho took for open until it refused a person's
  call. But until you turn it on nobody can sign in to them with OAuth, and if
  their authorization server is at such an address too, a connected account
  stops working when its access token ends.
```

"Until then" in the item after it (`sekisho_ask_<agent>`) then becomes "until
you turn it on". No test or code changes, and I don't need to see it again.

**Not verified:** the upgrade itself, on an installed stack; the builder's 860
tests in four crates (his claim). F1 stays open as a follow-up.
