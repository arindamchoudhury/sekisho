# Review brief: issue #73 (uncommitted, on main at 6b016cb)

Diff: `review-package.diff` beside this file; the working tree has the same code. Read the files around it.

What the user asked for:
1. Confirm the gap with a failing test first (done: title-only change kept the grant).
2. The fingerprint in `ToolDef::from_json` covers every field a client can show or use.
   The owner then decided: all of `_meta` but `traceparent`, `tracestate`, `baggage`; `icons` covered.
3. `sekisho grants approve` always sends the digest of the definition it showed; a tool changed since is refused.
4. Work out what happens to existing grants on upgrade; say it in the upgrade notes.
Done when: a grant goes stale if only the title changes, an approval of a changed tool is refused,
unchanged tools keep their grants after the upgrade.

Design (D396): digest = SHA-256 of a format prefix + canonical JSON of the whole object. `digest_before` is the
old formula. In `record_probe`, a stored tool digest equal to `digest_before` is moved to the new digest, and so
are approvals holding that same old digest. No migration. Stale grants now show in `pending_grants`.

Rules: read only. Change no file but your own report. Run no cargo, build, test or Docker command (a test run is
in progress). Post nothing anywhere. Plain English. For each finding: severity (Critical, Important, Minor),
file:line, a concrete failure scenario, and a suggested fix. Say what you checked and found right.
