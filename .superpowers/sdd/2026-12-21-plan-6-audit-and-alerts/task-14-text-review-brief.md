# Task 14: review of its text (before building)

What is reviewed: the section "### Task 14: Webhooks (D362, D363)" of
`.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md`, at
`fa87375`. It is a plan, not code: nothing of it is built. An Opus implementer
who sees only this section, the plan's Global Constraints and Review Focus,
and the design file must be able to build it correctly. The section was written
on 2026-12-21, before Tasks 3 to 13b were built, so check each claim about the
code against the code as it is now.

Read: `.claude/CLAUDE.md`, `CLAUDE.local.md`, the plan's Global Constraints,
Review Focus and decision table, Task 14, Task 15 (its consumer; only what the
two share is in scope), the release 1 design
(`.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md`) where it
speaks of webhooks and alerts and names D362 or D363, the research
`.private/research/plan-6-{standards,audit-ach-obot,agentgateway-and-codebase}.md`
on webhooks, and the code the task touches.

Rules:
- Read only. Edit no file but your own report; run no build, test, server or
  Docker command; no Git command that changes anything. Don't start agents.
- ACH and Obot are cloned at `C:/Users/arind/Projects/ach` and
  `C:/Users/arind/Projects/obot`, fetched 2026-12-28: read, never run.
  They are evidence, not a template. Name the commit you read.
- Don't read another reviewer's `task-14-text-review-*.md`.
- Each finding: a grade by effect (Critical, Important, Minor), the words of
  the task it is about, evidence (file and line in the code or a document, a
  URL for a standard, or a concrete failing case), and the replacement text
  you propose. No finding without evidence. Try to disprove each one before
  you write it. Say so where you could not check something.
- What the design marks (decided) is the owner's: don't reopen it; do say if
  the task contradicts it. A finding only the owner can settle is marked as a
  question for the owner.
- A missing decision that would let two implementers build different things is
  a finding. Style isn't.
- The report ends with the counts per grade and what you checked and found
  right.
