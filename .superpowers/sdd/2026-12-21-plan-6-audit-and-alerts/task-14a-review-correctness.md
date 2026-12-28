# Task 14 Part A, review: correctness and security

BASE `6446af3`, the uncommitted change in `crates/` and `docs/`.

**Counts: Critical 0, Important 0, Minor 3. Verdict: approve; fix 1 and 2
before the commit if the judge upholds them. Both are small.**

## Findings

### Minor 1. In 64:ff9b:1::/48, a legitimate host is refused for good, and a metadata address can pass

`crates/sekisho-store/src/address.rs:313-320`.

Only the last 32 bits are read, and any Never class there refuses the address.
RFC 6052 section 2.2 puts the IPv4 address elsewhere for a /48, /56 or /64
prefix. The rule is then wrong in both directions. I ran `classify` on these:

| Address | Meaning | Result | Should be |
|---|---|---|---|
| `64:ff9b:1:a01:2:300::` | 10.1.2.3, /48 | Never, "an unspecified address" | Private |
| `64:ff9b:1:0:a:102::` | 10.1.2.0, /64 | Never, "an unspecified address" | Private |
| `64:ff9b:1:0:a:102:e000:0` | 10.1.2.224, /64 | Never, "a multicast address" | Private |
| `64:ff9b:1:0:a9:fea9:fe00:0` | 169.254.169.254, /64 | **Private** | Never |
| `64:ff9b:1:0:64:6464:c800:0` | 100.100.100.200, /64 | **Private** | Never |
| `64:ff9b:1:a9fe:a9:fe00:102:304` | 169.254.169.254, /48, suffix not zero | **Private** | Never |

The /64 metadata rows are the normal spelling, with a zero suffix. The last row
works because RFC 6052 tells a translator to ignore a suffix that isn't zero.

- **Refusing too much:** every host behind a /48 or /56 prefix is refused, even
  with `allow_private_network`. The message calls it "an unspecified address",
  which it isn't.
- **Refusing too little:** it needs `allow_private_network`, a NAT64 of the
  operator's own with a /64 (or a suffix), and a translator that can reach the
  metadata service. Sekisho's own requests are `https://` only outside tests
  (`sekisho-outbound/src/lib.rs`, `start`), and metadata services speak plain
  HTTP. That leaves mainly a provider's `http://` base URL, which an admin
  sets. All of it was Public before this change. So Minor.

The fix is under "The open question".

### Minor 2. Oracle's, Akamai's and Scaleway's IPv6 metadata addresses are only Private

`address.rs:241-245`, and the "Cloud metadata ... Never" row in
`docs/running.md`.

`fd00:c1::a9fe:a9fe` is Private, so `allow_private_network` opens it. Oracle
documents it as the metadata address on IPv6-only VNICs
(https://docs.oracle.com/en-us/iaas/Content/Compute/Tasks/gettingmetadata.htm,
read 2026-12-28). It is the same case as `fd20:ce::254`, which this change
adds. It asks for `Authorization: Bearer Oracle`, which a provider with the API
key `Oracle` would send.

Two more of the kind, both Private today:

- `fd00:42::42`, Scaleway: listed on cloud-init's Scaleway page.
- `fd00:a9fe:a9fe::1`, Akamai/Linode: I saw it only in other projects' pull
  requests that cite Akamai's page. Confirm it there first.

The brief names only Google's and AWS's, so the task is met as written. None of
these is looser than before. But the docs give "cloud metadata: never" with a
list that lacks them. Fix: add them to `METADATA_V6`, the docs row and the test
rows. Oracle's DNS for IPv6 subnets can use that address too, but Sekisho
connects to it only when a URL's host resolves to it.

### Minor 3. The upgrade note doesn't say that a public host can resolve into the new private ranges

`docs/running.md`, "After an upgrade".

The note speaks of hosts "in" 198.18.0.0/15 and 240.0.0.0/4. Two common setups
answer a lookup of a public name with a placeholder there:

- Istio's DNS proxy with automatic allocation gives external ServiceEntry hosts
  an address in `240.240.0.0/16`
  (https://istio.io/latest/docs/ops/configuration/traffic-management/dns-proxy/).
- Clash/mihomo in fake-IP mode gives every public name an address in
  `198.18.0.0/16`. Other tools with the same check have open bugs about it, for
  example https://github.com/pingdotgg/t3code/issues/30236.

Case: Sekisho in such a mesh, a catalog source on `github.com` without the
switch. It synced before; now it fails with "240.240.0.1 is a private network
address, which needs allow_private_network". Refusing is right: Sekisho can't
tell a placeholder from an internal host. An admin whose host is plainly public
won't find himself in the note, though. One sentence fixes it. It should also
say that the switch opens private addresses for that whole source.

## The open question

**Neither keep the rule nor only loosen it: read the other layouts, and refuse
less in each.** For an address in 64:ff9b:1::/48:

- read the last 32 bits, and, when byte 8 is zero (RFC 6052 says it must be),
  also the /48, /56 and /64 places: bytes 6,7,9,10; 7,9,10,11; 9,10,11,12;
- **Never** if any of the four is a metadata or link-local address;
- otherwise **Private**, also when a reading is 0.0.0.0/8, multicast or
  broadcast.

What a looser rule could reach:

- *Reserved, multicast, broadcast:* nothing new worth refusing. TCP doesn't
  connect to multicast or broadcast. 0.0.0.0 at worst means the translator
  itself, and 127.0.0.1 inside this range is already only Private.
- *Metadata:* this is the trap. If the rule only stopped refusing zeros and
  still read the last 32 bits alone (the builder's suggestion),
  `64:ff9b:1:a9fe:a9:fe00::` would become allowed. Today the zeros refuse it by
  accident. So don't loosen without reading the other layouts.
- Refusing on *every* Never class in every layout isn't an option either: the
  /64 reading of the usual `64:ff9b:1::10.1.2.3` is 0.0.0.10, so the usual
  form would be refused.

Cost: a few false refusals, when a reading that isn't the network's own happens
to be 169.254.x.x. With a /48 prefix those are 10.169.254.0/24 and
10.x.169.254. That is far fewer than all of /48 and /56 today.

Obot reads the same four places with the same byte 8 condition
(`pkg/safehttp/ip.go`, `nat64LocalUseIPv4`, local clone at `145ca3fe1`, not
fetched for this review). The text review's judge judged one layout enough,
since an admin has allowed private addresses by then. But "Never" is the promise
that holds after that switch, and the /64 rows above break it. If the judge
keeps one layout, keep the rule exactly as built.

## Checked and right

**Ranges and bits.** I extracted the old and new `classify` to a scratch
program and compared them with a second model written from the brief's table.

- All 2^32 IPv4 addresses: 0 differences from the model.
- 72 million IPv6 addresses built around every range's edges, with IPv4
  addresses placed at the end and after the first 16 bits: 0 differences.
- **Nothing refused before is allowed now:** no address became looser, on all
  of IPv4 and on the same IPv6 sample. By reading: the new IPv6 branches come
  after the old ones or are disjoint from them.
- IPv4 changes: 268,566,783 addresses Public to Private (192.0.0.0/24,
  198.18.0.0/15, 240.0.0.0/4 but one), 285,212,672 Public to Never
  (0.0.0.0/8 but 0.0.0.0, 224.0.0.0/4, 255.255.255.255). Exactly the brief's.

**Order.** Metadata comes first, so `fd00:ec2::23` and `fd20:ce::254` win over
fc00::/7, and 168.63.129.16 over Public. `::` and `::1` come before ::/96.
255.255.255.255 comes before 240.0.0.0/4. Teredo is only 2001::/32.

**Addresses inside others.** The inner address is always IPv4, so there is no
second level to miss. The mapped form is unwrapped in `judge`, the only caller
of `classify` outside the tests. 6to4 reads bits 16 to 47, as RFC 3056 has it.

**The connection goes to the checked address.** `as_ipv4_if_mapped` is
unchanged, so a NAT64 address is answered as it was. `Outbound` pins its
resolver to that list. Git gets it as `http.curloptResolve`, IPv6 in brackets.

**Every caller.**

- `resolve_checked`: `sekisho-outbound` `start`; `catalog/sync.rs`;
  `sekisho-mcp` `check.rs` `may_connect`, `flow.rs` (authorization endpoint)
  and `probe.rs` `reachable`. All pass the source's own switch and refuse on an
  error.
- `check_destination`: only `providers.rs`, on create and update. The docs'
  sentence that a saved provider keeps working until it is changed is true.

**IANA's registries, read 2026-12-28.** Every IPv4 block that isn't globally
reachable is now refused or Private, but the documentation ranges and the
retired 192.88.99.0/24, which the brief leaves. 192.0.0.9 and .10 are globally
reachable and now Private; they are anycast for PCP and TURN, so no destination
here. RFC 6052 section 3.1 has translators drop non-global IPv4 under
64:ff9b::/96, so judging by the inner address costs nothing.

**Common public hosts.** Public IPv4 inside 64:ff9b::/96 stays Public, so
DNS64 on an IPv6-only network works. Minor 3 is the one exception I found.

**Messages.** They name an address and never the host. The class named is the
inner address's while the address shown is the outer one, in hex
(`64:ff9b::a9fe:a9fe is a cloud metadata address`). The docs explain it. Only
Minor 1's messages are wrong.

**Tests run.** `cargo test -p sekisho-store --lib address`: 4 passed.

## Seen, not counted

- `is_own_address` doesn't look inside NAT64: `[64:ff9b::a00:5]:9082` isn't
  matched to an internal target at 10.0.0.5:9082. It is older than this change,
  the address now needs the switch, and Sekisho connects over `https://` only
  while its internal listeners speak plain HTTP. By reading, not tested.
- IPv6 blocks that IANA lists as not globally reachable stay Public, as the
  brief says: 2001:2::/48 (IPv6's 198.18.0.0/15), 5f00::/16, 100::/64.
