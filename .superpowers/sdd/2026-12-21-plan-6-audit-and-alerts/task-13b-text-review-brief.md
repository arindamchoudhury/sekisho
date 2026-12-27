# Task 13b: review of its text (before building)

What is reviewed: the section "### Task 13b" of
`.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`, as it
stands in the working tree on `268885d`. It is a plan, not code: nothing of it
is built. An Opus implementer who sees only this section, the plan's Global
Constraints and Review Focus, and the design file must be able to build it
correctly.

Read: `.claude/CLAUDE.md`, `CLAUDE.local.md`, the plan's Global Constraints,
Review Focus and decision table (D357-D361, D375-D378, D381-D383), Task 13,
`.private/superpowers/specs/2026-12-27-auditor-role-and-audit-keys-design.md`
(approved by the owner), the release 1 design's sections 9.1, 9.5, 9.11, 9.12
and 14 where they name D382 or D383, and the code the task touches.

Rules:
- Read only. Edit no file but your own report; run no build, test, server or
  Docker command; no Git command that changes anything. Don't start agents.
- The working tree also has someone's uncommitted agentgateway `1.8.1-3` pin
  bump: not part of this.
- Don't read another reviewer's `task-13b-text-review-*.md`.
- Each finding: a grade by effect (Critical, Important, Minor), the words of
  the task it is about, evidence (file and line in the code or a document, or
  a concrete failing case), and the replacement text you propose. No finding
  without evidence. Try to disprove each one before you write it.
- The owner decided: the role and the keys exist, the design as written (90
  days by default, 365 at most; keys outlive their maker, listed at
  offboarding), and keys made by admins only. Don't reopen these; do say if
  the task contradicts them.
- A missing decision that would let two implementers build different things is
  a finding. Style isn't.
- The report ends with the counts per grade and what you checked and found
  right.
