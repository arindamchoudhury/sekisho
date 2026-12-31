# Review brief: an MCP server ruled out comes back once its sign_in is set

Uncommitted in the working tree on `710bc16`; diff in `f1b-review-package.diff`.

**The fault.** Sekisho checks remote MCP servers with `sign_in: auto`
(`check_due`, `crates/sekisho-mcp/src/probe.rs`). One whose host doesn't
resolve, or whose address isn't allowed or is Sekisho's own, is stored as
`Unsupported` and left out of the tools. If the entry was then given
`sign_in: oauth` or `none` (or `oauth_scopes`, or a required client), it was
never checked again, while `headers_and_sign_in`
(`crates/sekisho-store/src/mcp/servers.rs`) still read the stored refusal
first. It stayed out for good.

**The owner's request (2026-12-31):** "make the sign_in fix", with test, docs
and full review; no commit or push without asking.

**The fix, from `f1-review-judge.md` ("The older fault"):** a settled entry
with a stored refusal has its address checked (not its sign-in) at the usual
retry times (1, 5, then every 30 minutes); once it passes the state becomes
`Unknown`, and the entry's own setting counts. A warning is logged at each
check that ends in a refusal. It must not let in a server refused for its
address just because its entry was edited.

**Known and out of scope** (the ledger's "Open after F1"): (b) overlapping
replicas, (c) one check after another, (d) settled entries that never had a
refusal aren't checked for Sekisho's own address, (e) no admin view of why.
Say so if this change makes one of them worse.

**Evidence:** the new test failed without the fix and passes with it;
`sekisho-store` and `sekisho-mcp` 618 passed, 0 failed (nextest, Windows); fmt
and clippy clean. The full workspace and e2e haven't run.

**Rules.** Read-only: change nothing in the checkout but your own report file,
touch no Git state, start no other agents, no WSL2. Reviewers run no cargo.
Public docs never name plans, tasks or decision numbers. No secret in any
report. Grade Critical / Important / Minor; each finding gives file:line, what
goes wrong and for whom, and an exact fix. Don't pad: no findings is a fine
answer.
