# Task 14, Part A: report

BASE `6446af3`. Status: DONE_WITH_CONCERNS. Nothing committed or staged.

## Files changed

- `crates/sekisho-store/src/address.rs`: `classify`, the metadata list, three
  new labels, comments, tests. `as_ipv4_if_mapped` does what it did; it only
  got a comment that says why NAT64 isn't unwrapped there.
- `docs/running.md`: new section "Private and refused addresses" with the
  ranges, the IPv6 forms and what an upgrade changes. The paragraph before it
  links there and now names MCP servers, which Sekisho reaches too.
- `docs/providers-and-models.md`, `docs/catalogs.md`, `docs/mcp.md`: links to
  that section. `docs/catalogs.md` said metadata addresses are refused "unless
  `allow_private_network` is set", which was never true: corrected.

## Failing first

The tests were written with only the three label constants added. Run:
`cargo test -p sekisho-store --lib address`: 2 passed, 2 failed:

```
addresses_are_classified: address.rs:467, left: Public, right: Private("a private network address")   (fec0::1)
resolving_answers_only_checked_addresses: address.rs:381,
  called `Result::unwrap_err()` on an `Ok` value: [[64:ff9b::a01:203]:443]
```

The first failure hides the others, so for one run the table's asserts were
prints (and put back after). Every wrong row before the implementation:

```
WRONG 0.0.0.1: Public, expected Never("a reserved address")
WRONG 0.255.255.255: Public, expected Never("a reserved address")
WRONG 192.0.0.0: Public, expected Private("a private network address")
WRONG 192.0.0.255: Public, expected Private("a private network address")
WRONG 198.18.0.0: Public, expected Private("a private network address")
WRONG 198.19.255.255: Public, expected Private("a private network address")
WRONG 224.0.0.0: Public, expected Never("a multicast address")
WRONG 239.255.255.255: Public, expected Never("a multicast address")
WRONG 240.0.0.0: Public, expected Private("a private network address")
WRONG 255.255.255.254: Public, expected Private("a private network address")
WRONG 255.255.255.255: Public, expected Never("a reserved address")
WRONG fd00:ec2::23: Private("a private network address"), expected Never("a cloud metadata address")
WRONG fd20:ce::254: Private("a private network address"), expected Never("a cloud metadata address")
WRONG fec0::: Public, expected Private("a private network address")
WRONG feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff: Public, expected Private("a private network address")
WRONG ff00::: Public, expected Never("a multicast address")
WRONG ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff: Public, expected Never("a multicast address")
WRONG 2001::: Public, expected Never("a Teredo tunnel address")
WRONG 2001:0:ffff:ffff:ffff:ffff:ffff:ffff: Public, expected Never("a Teredo tunnel address")
WRONG 64:ff9b:1::: Public, expected Never("an unspecified address")
WRONG 64:ff9b:1::1.0.0.0: Public, expected Private("a private network address")
WRONG 64:ff9b:1:ffff:ffff:ffff:255.255.255.254: Public, expected Private("a private network address")
WRONG 64:ff9b:1:ffff:ffff:ffff:ffff:ffff: Public, expected Never("a reserved address")
WRONG 64:ff9b:1::203.0.113.10: Public, expected Private("a private network address")
WRONG 64:ff9b:1::10.1.2.3: Public, expected Private("a private network address")
WRONG 64:ff9b:1::127.0.0.1: Public, expected Private("a private network address")
WRONG 64:ff9b:1::169.254.169.254: Public, expected Never("a cloud metadata address")
WRONG 64:ff9b:1:2:3:4:169.254.0.1: Public, expected Never("a link-local address")
WRONG 64:ff9b::0.0.0.2: Public, expected Never("a reserved address")
WRONG ::0.0.0.2: Public, expected Never("a reserved address")
WRONG 2002:0000:0002::: Public, expected Never("a reserved address")
WRONG 2002:0000:0002:ffff:ffff:ffff:ffff:ffff: Public, expected Never("a reserved address")
WRONG 64:ff9b::10.1.2.3: Public, expected Private("a private network address")
WRONG ::10.1.2.3: Public, expected Private("a private network address")
WRONG 2002:0a01:0203::: Public, expected Private("a private network address")
WRONG 2002:0a01:0203:ffff:ffff:ffff:ffff:ffff: Public, expected Private("a private network address")
WRONG 64:ff9b::127.0.0.1: Public, expected Private("a loopback address")
WRONG ::127.0.0.1: Public, expected Private("a loopback address")
WRONG 2002:7f00:0001::: Public, expected Private("a loopback address")
WRONG 2002:7f00:0001:ffff:ffff:ffff:ffff:ffff: Public, expected Private("a loopback address")
WRONG 64:ff9b::169.254.169.254: Public, expected Never("a cloud metadata address")
WRONG ::169.254.169.254: Public, expected Never("a cloud metadata address")
WRONG 2002:a9fe:a9fe::: Public, expected Never("a cloud metadata address")
WRONG 2002:a9fe:a9fe:ffff:ffff:ffff:ffff:ffff: Public, expected Never("a cloud metadata address")
WRONG 64:ff9b::168.63.129.16: Public, expected Never("a cloud metadata address")
WRONG ::168.63.129.16: Public, expected Never("a cloud metadata address")
WRONG 2002:a83f:8110::: Public, expected Never("a cloud metadata address")
WRONG 2002:a83f:8110:ffff:ffff:ffff:ffff:ffff: Public, expected Never("a cloud metadata address")
WRONG 64:ff9b::255.255.255.255: Public, expected Never("a reserved address")
WRONG ::255.255.255.255: Public, expected Never("a reserved address")
WRONG 2002:ffff:ffff::: Public, expected Never("a reserved address")
WRONG 2002:ffff:ffff:ffff:ffff:ffff:ffff:ffff: Public, expected Never("a reserved address")
WRONG 64:ff9b::: Public, expected Never("an unspecified address")
WRONG 2002::: Public, expected Never("an unspecified address")
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 8 filtered out; finished in 0.00s
```

The rows not listed passed already: neighbours and unchanged addresses. The
NAT64 connection address (`64:ff9b::cb00:710a` answered unchanged) also passed
before, as it should; the last break below shows that the test guards it.

## Final commands (Windows)

| Command | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --no-fail-fast -p sekisho-store -p sekisho-outbound -p sekisho-mcp -p sekisho-server` | 859 passed, 0 failed, 0 ignored |

The last one ran with `SEKISHO_TEST_POSTGRES_URL` set to the shared
PostgreSQL, once, after the final code change. `sekisho-mcp`'s two probe tests
that are known to fail on Windows passed this time.

## Deliberate breaks

Each was made alone in `address.rs`, tested with `cargo test -p sekisho-store
--lib address`, and restored. All 12 were caught:

```
## 240/4's last address is Private
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (21212) panicked at crates\sekisho-store\src\address.rs:588:13:
assertion `left == right` failed: 255.255.255.255
  left: Private("a private network address")
 right: Never("a reserved address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## 240/4 stops at 254/8
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (20484) panicked at crates\sekisho-store\src\address.rs:588:13:
assertion `left == right` failed: 255.255.255.254
  left: Public
 right: Private("a private network address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 1.16s
error: test failed, to rerun pass `-p sekisho-store --lib`
## 198.18/15 read as /16
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (4452) panicked at crates\sekisho-store\src\address.rs:588:13:
assertion `left == right` failed: 198.19.255.255
  left: Public
 right: Private("a private network address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## 0/8 only 0.0.0.0
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (2684) panicked at crates\sekisho-store\src\address.rs:588:13:
assertion `left == right` failed: 0.0.0.1
  left: Public
 right: Never("a reserved address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## NAT64 always Public
test address::tests::addresses_are_classified ... FAILED
test address::tests::resolving_answers_only_checked_addresses ... FAILED
thread 'address::tests::addresses_are_classified' (15012) panicked at crates\sekisho-store\src\address.rs:609:17:
assertion `left == right` failed: 64:ff9b::0.0.0.2
  left: Public
 right: Never("a reserved address")
thread 'address::tests::resolving_answers_only_checked_addresses' (11892) panicked at crates\sekisho-store\src\address.rs:426:14:
test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## local NAT64 ignores the embedded address
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (21136) panicked at crates\sekisho-store\src\address.rs:588:13:
assertion `left == right` failed: 64:ff9b:1::
  left: Private("a private network address")
 right: Never("an unspecified address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.04s
error: test failed, to rerun pass `-p sekisho-store --lib`
## 6to4 read one segment late
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (6096) panicked at crates\sekisho-store\src\address.rs:609:17:
assertion `left == right` failed: 2002:0a01:0203::
  left: Public
 right: Private("a private network address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## ::/96 not read
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (22048) panicked at crates\sekisho-store\src\address.rs:609:17:
assertion `left == right` failed: ::0.0.0.2
  left: Public
 right: Never("a reserved address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## Teredo widened to 2001::/16
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (14232) panicked at crates\sekisho-store\src\address.rs:513:9:
assertion `left == right` failed
  left: Never("a Teredo tunnel address")
 right: Public
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.28s
error: test failed, to rerun pass `-p sekisho-store --lib`
## fec0::/10 read as /16
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (15036) panicked at crates\sekisho-store\src\address.rs:588:13:
assertion `left == right` failed: feff:ffff:ffff:ffff:ffff:ffff:ffff:ffff
  left: Public
 right: Private("a private network address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## EKS Pod Identity missing
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (20500) panicked at crates\sekisho-store\src\address.rs:588:13:
assertion `left == right` failed: fd00:ec2::23
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## connection path unwraps NAT64
test address::tests::resolving_answers_only_checked_addresses ... FAILED
thread 'address::tests::resolving_answers_only_checked_addresses' (12532) panicked at crates\sekisho-store\src\address.rs:422:9:
assertion `left == right` failed
  left: [203.0.113.10:443]
 right: [[64:ff9b::cb00:710a]:443]
test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
```

## Choices the brief left open

- Labels: 0.0.0.0/8 but 0.0.0.0, and 255.255.255.255, are "a reserved
  address"; also "a multicast address" and "a Teredo tunnel address". 0.0.0.0
  stays "an unspecified address". The new private ranges keep "a private
  network address".
- `64:ff9b:1::/48`: taken literally, so its own first and last addresses are
  Never (they end in 0.0.0.0 and 255.255.255.255). A loopback address inside is
  Private.

## Concerns

1. **`64:ff9b:1::/48` used with a /48 or /56 NAT64 prefix can't be reached at
   all.** RFC 6052 puts the IPv4 address higher up in those layouts and ends in
   zeros: 10.1.2.3 is `64:ff9b:1:a01:2:300::`. The last 32 bits then read as
   0.0.0.0, which is Never, so `allow_private_network` doesn't help. With a /64
   prefix, IPv4 addresses whose last byte is 0 or 224 to 239 are refused the
   same way. The usual /96 prefix works. I kept the brief's rule, since it is
   the one that refuses more. If those networks matter, the rule could refuse
   only when the last 32 bits are a metadata or link-local address. That is
   from reading the RFC's layouts, not from a test on such a network.
2. **The "after an upgrade" text** covers the connections Sekisho makes. A
   model call to a provider already saved isn't checked again; only a change to
   the provider is. The docs say so.

# Fix round 1 (2026-12-28)

From `task-14a-review-judge.md`, J1 to J10, the builder's parts. Status: DONE.
Concern 1 above is settled by J2, and "Choices" on `64:ff9b:1::/48` no longer
holds: its first and last addresses are Private now.

## What changed

| Point | Done |
|---|---|
| J1 | `docs/running.md`: the section replaced. `docs/mcp.md`: the list of what an MCP server's answer means. One correction, below |
| J2 | `address.rs`: the four RFC 6052 places are read, byte 8 skipped, only metadata and link-local count. The rows from the review |
| J3 | `address.rs`: Oracle, Akamai and Scaleway, each with a neighbour's row; the docs table |
| J4 | In J1's text |
| J5 | In J1's text |
| J6 | In J1's text; `docs/mcp.md` links "public address" |
| J7 | `docs/catalogs.md` names MCP servers; `docs/environments-and-keys.md` links the section |
| J8 | Five rows in `resolving_answers_only_checked_addresses` |
| J9 | Four rows |
| J10 | `every_address_of_a_host_must_pass` |

`docs/environments-and-keys.md` is a new file in the change. J11 and F1 weren't
touched, nor `.private/`.

## Where I left the proposed text

- **"Other MCP servers stay, but until then nobody can connect an account to
  them"** leaves out two things the code does. A refresh goes to the token
  endpoint through the same check (`connections.rs`, `token` and `post_form`),
  so where the authorization server is in such a range too, a connected
  account stops working when its access token ends. And an `auto` server that
  has once challenged a call stays (`record_check`, `challenged`). Both are in
  the docs now.
- **"Two things have no `allow_private_network`"**: a provider does have it,
  and agentgateway calls it. Now "Two things go by other rules".
- **A metadata document "in the last row"**: a public host's NAT64 address
  passes too, so the text says "a public address".
- The local NAT64 sentence says "never allowed", not "refused", since the
  switch doesn't help there.

## Failing first (J2, J3)

The new tests on the code of the first round:

```
test address::tests::every_address_of_a_host_must_pass ... ok
test address::tests::addresses_are_classified ... FAILED
test address::tests::resolving_answers_only_checked_addresses ... FAILED
test address::tests::base_urls_are_read_as_agentgateway_reads_them ... ok
test address::tests::an_unresolvable_host_is_explained_in_one_sentence ... ok
thread 'address::tests::addresses_are_classified' (16796) panicked at crates\sekisho-store\src\address.rs:645:13:
assertion `left == right` failed: fd00:c1::a9fe:a9fe
  left: Private("a private network address")
 right: Never("a cloud metadata address")
thread 'address::tests::resolving_answers_only_checked_addresses' (12420) panicked at crates\sekisho-store\src\address.rs:442:13:
assertion `left == right` failed: 64:ff9b:1:a01:2:300::
  left: Err("64:ff9b:1:a01:2:300:: is an unspecified address, which can't be used")
 right: Ok([[64:ff9b:1:a01:2:300::]:443])
test result: FAILED. 3 passed; 2 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
```

Every wrong row, with the table's asserts as prints for one run:

```
WRONG fd00:c1::a9fe:a9fe: Private("a private network address"), expected Never("a cloud metadata address")
WRONG fd00:a9fe:a9fe::1: Private("a private network address"), expected Never("a cloud metadata address")
WRONG fd00:42::42: Private("a private network address"), expected Never("a cloud metadata address")
WRONG 64:ff9b:1::: Never("an unspecified address"), expected Private("a private network address")
WRONG 64:ff9b:1:ffff:ffff:ffff:ffff:ffff: Never("a reserved address"), expected Private("a private network address")
WRONG 64:ff9b:1:a01:2:300::: Never("an unspecified address"), expected Private("a private network address")
WRONG 64:ff9b:1:a:1:203::: Never("an unspecified address"), expected Private("a private network address")
WRONG 64:ff9b:1:0:a:102:e600:0: Never("a multicast address"), expected Private("a private network address")
WRONG 64:ff9b:1:a9fe:a9:fe00::: Never("an unspecified address"), expected Never("a cloud metadata address")
WRONG 64:ff9b:1:a9:fe:a9fe::: Never("an unspecified address"), expected Never("a cloud metadata address")
WRONG 64:ff9b:1:0:a9:fea9:fe00:0: Private("a private network address"), expected Never("a cloud metadata address")
WRONG 64:ff9b:1:a9fe:a9:fe00:101:101: Private("a private network address"), expected Never("a cloud metadata address")
WRONG 64:ff9b:1:a9fe:ffa9:fe00::: Never("an unspecified address"), expected Never("a cloud metadata address")
WRONG 64:ff9b:1:0:64:6464:c800:0: Private("a private network address"), expected Never("a cloud metadata address")
```

J8's row for `64:ff9b:1:a01:2:300::` failed with J2; its other rows, J9's and
J10's passed at once, since they guard what was right already. The breaks show
that they bite.

## Deliberate breaks

18, each alone, with `cargo test -p sekisho-store --lib address`; all caught,
and the file compared equal after:

```
## J2: no /96 place
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (20428) panicked at crates\sekisho-store\src\address.rs:659:13:
assertion `left == right` failed: 64:ff9b:1::169.254.169.254
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J2: no /48 place
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (23172) panicked at crates\sekisho-store\src\address.rs:659:13:
assertion `left == right` failed: 64:ff9b:1:a9fe:a9:fe00::
  left: Never("a link-local address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J2: no /56 place
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (23236) panicked at crates\sekisho-store\src\address.rs:659:13:
assertion `left == right` failed: 64:ff9b:1:a9:fe:a9fe::
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J2: no /64 place
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (21204) panicked at crates\sekisho-store\src\address.rs:659:13:
assertion `left == right` failed: 64:ff9b:1:0:a9:fea9:fe00:0
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.06s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J2: byte 8 must be zero
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (20528) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: 64:ff9b:1:a9fe:ffa9:fe00::
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J2: every Never counts
test address::tests::addresses_are_classified ... FAILED
test address::tests::resolving_answers_only_checked_addresses ... FAILED
thread 'address::tests::addresses_are_classified' (11040) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: 64:ff9b:1::
  left: Never("an unspecified address")
 right: Private("a private network address")
thread 'address::tests::resolving_answers_only_checked_addresses' (5504) panicked at crates\sekisho-store\src\address.rs:457:13:
assertion `left == right` failed: 64:ff9b:1:a01:2:300::
  left: Err("64:ff9b:1:a01:2:300:: is an unspecified address, which can't be used")
 right: Ok([[64:ff9b:1:a01:2:300::]:443])
test result: FAILED. 3 passed; 2 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J2: link-local doesn't count
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (2860) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: 64:ff9b:1:2:3:4:169.254.0.1
  left: Private("a private network address")
 right: Never("a link-local address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J3: Oracle's missing
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (8168) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: fd00:c1::a9fe:a9fe
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J3: Akamai's missing
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (21808) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: fd00:a9fe:a9fe::1
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J3: Scaleway's missing
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (6368) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: fd00:42::42
  left: Private("a private network address")
 right: Never("a cloud metadata address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J8: to_ipv4 instead of to_ipv4_mapped
test address::tests::resolving_answers_only_checked_addresses ... FAILED
thread 'address::tests::resolving_answers_only_checked_addresses' (14916) panicked at crates\sekisho-store\src\address.rs:457:13:
assertion `left == right` failed: ::1
  left: Err("0.0.0.1 is a reserved address, which can't be used")
 right: Ok([[::1]:443])
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J8: 6to4 unwrapped for the connection
test address::tests::resolving_answers_only_checked_addresses ... FAILED
thread 'address::tests::resolving_answers_only_checked_addresses' (19644) panicked at crates\sekisho-store\src\address.rs:461:13:
assertion `left == right` failed: 2002:a01:203::
  left: Ok([10.1.2.3:443])
 right: Ok([[2002:a01:203::]:443])
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J8: mapped not unwrapped
test address::tests::addresses_are_classified ... FAILED
test address::tests::resolving_answers_only_checked_addresses ... FAILED
thread 'address::tests::addresses_are_classified' (12440) panicked at crates\sekisho-store\src\address.rs:561:9:
assertion `left == right` failed
  left: Public
 right: Private("a loopback address")
thread 'address::tests::resolving_answers_only_checked_addresses' (5688) panicked at crates\sekisho-store\src\address.rs:431:9:
assertion failed: resolve_checked(&mapped, 80, true).await.is_err()
test result: FAILED. 3 passed; 2 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J9: fc00::/7 read as fd00::/8
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (21324) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: fc00::
  left: Public
 right: Private("a private network address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J9: fc00::/7 read as fc00::/6
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (20624) panicked at crates\sekisho-store\src\address.rs:660:13:
assertion `left == right` failed: fe00::
  left: Private("a private network address")
 right: Public
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J9: fc00::/7 read as /8
test address::tests::addresses_are_classified ... FAILED
thread 'address::tests::addresses_are_classified' (9328) panicked at crates\sekisho-store\src\address.rs:554:9:
assertion `left == right` failed
  left: Public
 right: Private("a private network address")
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.02s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J10: only the first address is judged
test address::tests::every_address_of_a_host_must_pass ... FAILED
thread 'address::tests::every_address_of_a_host_must_pass' (7416) panicked at crates\sekisho-store\src\address.rs:476:46:
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 1.06s
error: test failed, to rerun pass `-p sekisho-store --lib`
## J10: Never only when it is the first
test address::tests::every_address_of_a_host_must_pass ... FAILED
thread 'address::tests::every_address_of_a_host_must_pass' (20616) panicked at crates\sekisho-store\src\address.rs:480:46:
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 5 filtered out; finished in 0.01s
error: test failed, to rerun pass `-p sekisho-store --lib`
```

After the breaks only two comments in `address.rs` changed.

## Final commands (Windows, on the final code)

| Command | Result |
|---|---|
| `cargo fmt --all --check` | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | clean |
| `cargo test --no-fail-fast -p sekisho-store -p sekisho-outbound -p sekisho-mcp -p sekisho-server`, shared PostgreSQL | 860 passed, 0 failed, 0 ignored |

A script checked every link between the pages in `docs/` (638): each page and
anchor exists. One docs sentence was reworded while the tests ran.

## Concerns

- What the docs say of an upgrade is read from the code, not tried on an
  upgraded install.
- The sentence on Istio's DNS proxy and VPN clients, and the three vendors'
  addresses, are the judge's findings; I didn't look them up again.
