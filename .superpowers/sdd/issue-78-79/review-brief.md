# Review brief: issues #78 and #79 (uncommitted, on main at 1218057)

Diff: `review-package.diff` beside this file; the working tree has the same code. Read the files around it, and sqlx
0.9.1's source under `~/.cargo/registry/src/*/sqlx-core-0.9.1` and `sqlx-postgres-0.9.1`.

What the issues ask:
- #78: the PostgreSQL connection that listens for changes is never checked; one dropped without being closed leaves the
  replica waiting for ever. Check it every 10 to 15 s with a short limit; on failure reconnect and reload everything.
  Test: a proxy that stops forwarding without closing; every kind of change is reported once the check fails.
- #79: a failed reload of the auth cache waits for the next change or the 30 s reload, and neither reload nor publishing the
  gateway config has a limit. Both get a limit of a few seconds; a failed reload is tried again after about a second.
  Tests: a reload that fails once is retried well before 30 s; one that hangs is given up and retried.
The user also asked (2027-01-01) for a rule to always research the industry standard and best approach: `.claude/CLAUDE.md` rule 7.

Design: D397 in the design, section 9.5. Research: `.private/research/silent-database-connections.md`.
Left out on purpose, as separate work: limits on the startup load, TCP keepalive, a check that notifications really
arrive, whether a stale replica should refuse requests (the owner's choice), issue #29 (publisher backoff), issue #61.

Evidence so far: the new tests failed on the old code and pass now; sekisho-store, -hooks, -server, -testkit, -auth and -mcp:
1592 passed; fmt and clippy (workspace) clean; decision audit 397/397.

Rules: read only. Change no file but your own report. Run no cargo, build, test or Docker command, and start no
subagents. Post nothing anywhere. Plain English. For each finding: severity (Critical, Important, Minor), file:line, a
concrete failure scenario, and a suggested fix. Say what you checked and found right.
