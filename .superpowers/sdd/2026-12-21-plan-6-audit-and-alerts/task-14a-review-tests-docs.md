# Task 14 Part A, code review: tests and docs

BASE 6446af3, the uncommitted change in `crates/` and `docs/`. Read only.
Experiments ran in copies outside the checkout.

## Findings

### Important

**I1. The upgrade note leaves out what happens to MCP servers, and turning the
switch on after the upgrade doesn't bring one back for up to a day.**
`docs/running.md:57-63`.

- Case: a catalog MCP server with the default `sign_in: auto`, at a host in
  `198.18.0.0/15`, source switch off. It worked before. After the upgrade its
  next daily check records `unsupported` (`sekisho-mcp/src/probe.rs:203`). The
  gateway then leaves it out of every environment
  (`sekisho-gateway/src/render/mcp.rs:74`), so its tools are gone.
- The admin follows the note and sets `allow_private_network` on the source.
  Nothing happens. The next check is a day away
  (`sekisho-store/src/mcp/flows.rs:129`), and changing the source doesn't
  touch `next_check_at` (`catalog/sources.rs:251-256`). No route asks sooner.
- Seen in a scratch copy of the workspace, with a test on the mock server:

  ```
  before: None
  daily check, switch off: Unsupported("127.0.0.1 is a loopback address, which needs allow_private_network")
  switch on, checked: Unsupported("127.0.0.1 is a loopback address, which needs allow_private_network")
  asked again in 24.0 h
  a day later: None
  ```

  (The test turned the switch off to stand for the upgrade.)
- The note says "Sekisho doesn't connect to them until you turn it on", which
  reads as if turning it on were enough.
- The delay itself is older than this change. This change makes working
  servers meet it, and the note is where an admin looks.
- Fix, in the docs: say to turn the switch on **before** the upgrade, which the
  old version accepts; then nothing stops. Say what each kind does otherwise:
  - an MCP server whose sign-in Sekisho finds out itself leaves the
    environments' tools at its next daily check, and comes back up to a day
    after the switch is on;
  - a Git source's syncs fail, and entries whose registry or agent is there are
    refused. Environments keep what they had. The next sync, or one started by
    hand, puts it right;
  - `sekisho_ask_<agent>` fails until the switch is on;
  - a saved provider keeps working (already said).
- `docs/mcp.md:549-560` has the same gap: "anything else: unknown, and asked
  again after 1, 5 and then every 30 minutes" isn't true of a server at an
  address its source doesn't allow. That one waits a day.
- A code fix (ask again when the switch changes) would be better for admins,
  but is outside this part's files. The ranges are rare, so few installs meet
  this; it is Important because those that do lose working tools and the note's
  one instruction seems not to work.

### Minor

**M1. The docs don't say that only the /96 form of `64:ff9b:1::/48` works.**
`docs/running.md:51-56`. Case: a network whose NAT64 prefix is
`64:ff9b:1::/48`; 10.1.2.3 is `64:ff9b:1:a01:2:300::`. It is refused even with
the switch on, as "an unspecified address, which can't be used". An admin can
work that out from "refused when its last 32 bits are an IPv4 address in a
'Never' row" only by knowing RFC 6052. Add: "Use a /96 prefix inside it: with a
/48 or /56 one every host is refused, and with a /64 one some are."

**M2. One kind of destination has no switch, and the section says there is one
for all.** `docs/running.md:37-43`, `docs/mcp.md:77`. Sekisho also fetches
client ID metadata documents, with `allow_private` false outside tests
(`sekisho-auth/src/cimd.rs:126-129`). Case: a client whose document is at a
host in `192.0.0.0/24` signed in before; now its fetch is refused (503) and
no `allow_private_network` helps. The table says private addresses work "with
`allow_private_network` on the provider or the catalog source, or in Git mode's
settings", and the note says such hosts "need" it. "The outside hosts above"
also doesn't name these documents, or GitHub's API in Git mode. Fix: name them
in the section, say the documents need a public address, and link
`docs/mcp.md:77` ("from a public address") to the ranges.

**M3. The section doesn't say that the gateway's own calls aren't checked.**
`docs/running.md:37-49`. "At each connection it makes" is true of Sekisho, but
agentgateway makes the calls to MCP servers and to agents' routes, and the
renderer refuses only literal loopback and unspecified hosts
(`sekisho-gateway/src/render/mcp.rs:114-123`). Case: an MCP server with
`sign_in: none` at `198.18.0.5` or at `169.254.169.254`: Sekisho's own
questions are refused, but the server stays in the gateway's config, so "Never"
and "Sekisho doesn't connect to them until you turn it on" don't stop the
calls. One sentence would make the table honest.

**M4. Git mode's page has no link to the ranges.**
`docs/environments-and-keys.md:252`: "`true` lets the Git host and GitHub's API
be on a private or local address". It is one of the three switches the new table
names, and its Git host is refused after the upgrade like any other. The same
words in `docs/catalogs.md:42` got the link. A `PUT` there replaces all the
settings, tokens included, which the upgrade note could point at.

**M5. Two breaks of the connection address pass every test.**
`crates/sekisho-store/src/address.rs:412-423`. The test covers the NAT64 form
only. With `as_ipv4_if_mapped` changed to `to_ipv4()` (which also turns
`::10.1.2.3` into 10.1.2.3 and `::1` into 0.0.0.1, so `[::1]` is refused for
good), or changed to unwrap `2002::/16`, all four tests pass. So does one that
no longer turns `::ffff:127.0.0.1` into IPv4 in `resolve_checked`'s answer.
Fix: with `allow_private`, assert that `::1`, `::10.1.2.3` and
`2002:a01:203::` are answered unchanged, and `::ffff:127.0.0.1` as 127.0.0.1.

**M6. `fc00::/7` has no edge rows, though its condition was edited.**
`address.rs:311`. Read as `fd00::/8`, `fc00::1` becomes public and every test
passes; read as `/6`, `fe00::1` becomes private and every test passes. Add
`fbff:…:ffff`, `fc00::`, `fdff:…:ffff` and `fe00::`. The rule itself is right.

**M7. "All of them must pass" isn't tested.** `docs/running.md:38-39` now
promises it. A `judge` that reads only the first address passes this module's
tests, and I found no other test with several addresses. The code is right and
older than this change. `judge` takes a slice, so one row (a public address,
then 10.1.2.3) proves it.

## What I checked and found right

**Tests.** I made 39 breaks, one at a time, in a copy of `address.rs`.

- 32 were caught, each by a row that names the address. Among them: every new
  range missing, too wide or too narrow; Google's metadata address; Teredo as /31;
  `64:ff9b:1::/48` as /47 or as /96 only, without its look inside, or with the
  inner class returned; `64:ff9b::/96`, `::/96` and `2002::/16` missing or too
  wide; `::1` read as 0.0.0.1.
- 7 passed. One (`fec0::/10` as /9) changes nothing, since `fe80::/10` is
  matched before it. The other six are M5, M6 and M7.
- First and last addresses and both neighbours are there for each new range,
  and for the embedded forms: public, private, loopback and metadata inside
  each of the three.
- `64:ff9b::cb00:710a` is answered unchanged, and the test fails if NAT64 is
  unwrapped (the builder's own break, which I read, not repeated).
- `cargo test -p sekisho-store --lib address` in the checkout: 4 passed.

**Docs.**

- Every range in the table matches `classify`, both ways: none is missing and
  none is extra. "Never" inside a private range is right (100.100.100.200,
  255.255.255.255, the three `fd..` addresses).
- The paragraph on IPv6 forms is right, `::ffff:` too.
- "A provider that is already saved keeps working, and is checked the next time
  you change it" is right: `update_provider` validates on every change, a new
  key alone included.
- The correction in `docs/catalogs.md` is right: metadata addresses were never
  allowed by the switch.
- All links and anchors resolve (`#private-and-refused-addresses`,
  `#checking-mcp-servers`, `catalogs.md#sources`).
- Nothing else in `docs/` or `README.md` is made wrong. No private note, plan or
  decision number is named. LF endings throughout.

## The open question: `64:ff9b:1::/48` and the last 32 bits

**Keep the rule for this part, and add M1's sentence. Don't take the looser
rule the builder suggests.** What `classify` answers today, from a run:

| Address | Carries | Today |
|---|---|---|
| `64:ff9b:1:a01:2:300::` | 10.1.2.3, /48 | Never |
| `64:ff9b:1:a9fe:a9:fe00::` | 169.254.169.254, /48 | Never |
| `64:ff9b:1:a:1:203::` | 10.1.2.3, /56 | Never |
| `64:ff9b:1:a9:fe:a9fe::` | 169.254.169.254, /56 | Never |
| `64:ff9b:1:0:a:102:300:0` | 10.1.2.3, /64 | Private |
| `64:ff9b:1:0:a:102:0:0` | 10.1.2.0, /64 | Never |
| `64:ff9b:1:0:a9:fea9:fe00:0` | 169.254.169.254, /64 | **Private** |

- The builder is right that legitimate hosts are refused for good. With a /48
  or /56 prefix it is every host, not only some.
- But those zeros are also all that stops the metadata address in those two
  layouts. If the rule refused only when the last 32 bits are metadata or
  link-local, `64:ff9b:1:a9fe:a9:fe00::` would become Private. With the switch
  on, a DNS name that answers it could reach the metadata service of the NAT64
  gateway's network, where that gateway forwards such addresses.
- So looser is safe only together with reading the other layouts: Never if the
  address at the /48, /56, /64 or /96 place is metadata or link-local, else
  Private. That would also close the /64 row, which is open today with the
  switch on. It costs about ten lines and seven test rows, and a few private
  hosts would still be refused by chance (a /48 address of 10.169.254.5 reads
  as 169.254.5.0 at /56).
- I wouldn't hold this part for it. The usual prefix is a /96, refusing is the
  safe side, a /96 inside the same range works, and the open /64 row needs an
  admin's switch and an unusual gateway. If someone reports such a network,
  read the layouts; don't only loosen.

## Counts and verdict

Critical 0, Important 1, Minor 7.

**Verdict: the code and its tests are good; approve after I1 is fixed in the
docs.** M1 to M4 are a sentence or a link each and belong in the same edit. M5
to M7 are a few test rows.
