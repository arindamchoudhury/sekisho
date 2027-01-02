---
name: writing-sekisho-plans
description: Use when writing or revising a Sekisho release-1 implementation plan (6b, 7 and 8 are still to write), or when choosing or bumping dependency versions for one
---

# Writing Sekisho plans

## Overview

Plans implement the approved release 1 design, one plan at a time, each
written just before it starts. A plan is only as good as the facts it pins:
check upstream schemas, APIs and versions live, never from memory.

**REQUIRED SUB-SKILL:** use `superpowers:writing-plans` for the format: header,
Global Constraints, Review Focus, test-first tasks and self-review.

## Before writing

1. Read:
   - the design sections that the plans index (`.private/superpowers/plans/README.md`)
     lists for this plan;
   - the newest plan's header and Global Constraints, which carry the current
     rules, and plan 1's Interfaces blocks;
   - the open GitHub issues that touch this plan (`gh issue list`): what
     earlier plans left open is there, not in their ledgers;
   - the related research in `.private/research/`;
   - the pages in `docs/` that this plan's features touch, so each task
     can say what it adds or changes there.
2. Check upstream facts live:
   - **agentgateway:** config shapes, protos and CEL fields at the pinned tag.
     **REQUIRED SUB-SKILL:** `working-with-agentgateway`.
   - **Dex:** the gRPC API and feature flags at the pinned version. Only
     `api_connectors_crud` is on; `sessions_enabled` and
     `api_sessions_identities_crud` stay off (design 9.1).
   - **Crate versions:** run
     `bash .claude/skills/writing-sekisho-plans/pin-versions.sh <crate>...`.
     Use the "use" column, which is at least 14 days old.
   - **Indirect versions:** the 14-day rule covers every crate in
     `Cargo.lock`, and Cargo resolves indirect dependencies to their newest
     versions, which can be hours old. Any task that changes `Cargo.lock`
     runs `pin-versions.sh --lock --since HEAD` before its commit and applies
     the `cargo update --precise` pins it prints. Say so in Global
     Constraints.
   - **ACH and Obot:** for each feature the plan builds, read how both
     [ACH](https://github.com/ackstorm/ach) and
     [Obot](https://github.com/obot-platform/obot) do it, as `.claude/CLAUDE.md`
     rule 7 says (fetch first). Then design it on its merits: the standards
     that apply, security, simplicity. Say in the plan what each does, where
     Sekisho does better or differently, and why. Those two projects are
     inspiration, not a template.
   - **Industry standards (always, as its own research pass):** besides
     ACH and Obot, research what the standards and best-practice documents
     that apply to the plan's features require: the RFCs, NIST, OWASP
     (ASVS, API Security, Non-Human Identities, LLM and Agentic lists),
     OpenTelemetry, FOCUS, ISO and the like. Read the current text, note
     the version and clause ids, and say in the plan where Sekisho follows,
     differs from, or goes beyond each. Start it together with the ACH and
     Obot read, as an Opus agent at high effort (the owner's rule), and
     write the notes to `.private/research/`.
3. Reuse plan 1's names rather than inventing parallel ones:
   - crates `sekisho-*`, binary `sekisho`, `SEKISHO_*` variables, `sek_`
     tokens;
   - `Store`, `StoreError`, `ChangeKind`, `AuthCache`, `HooksState`,
     `RenderOptions`, `GatewaySnapshot`.

## The plan

- Save it to `.private/superpowers/plans/YYYY-MM-DD-plan-<n>-<slug>.md`. It is
  a working note: never link it from the README or `docs/`.
- Copy into Global Constraints the design values that apply: fail closed,
  micro-USD, the pins, and "a Sekisho token never reaches a provider".
- **Docs in every task.** `docs/` documents what works today, and each
  change updates it in the same commit (`.claude/CLAUDE.md` rule 2). So:
  - a task that changes what people, admins, operators or clients can do
    or see (API routes and fields, gateway answers, settings, commands,
    limits) lists the `docs/` pages in its **Files**, has a step before
    its commit that says what to add or change on each, and puts them in
    its commit's paths;
  - the step writes from the code as built, not from the plan, and
    corrects anything the change made wrong elsewhere in `docs/`;
  - a task that changes nothing anyone sees says "Docs: none" and why;
  - a new page is linked from `docs/README.md`, and a new API route from
    `docs/api.md`'s routes table;
  - Global Constraints' bookkeeping list includes "update `docs/` in the
    same task".
- **An independent review when the plan is done.** Global Constraints say
  that three reviewers and a judge (below), on the most capable model, review
  the plan's whole commit range before it is pushed: the code, and also
  `docs/` and the README against the code as built. For the docs it checks
  that every claim the range touched is true (statuses, error codes, fields,
  limits, settings, defaults, examples); that everything the range changed
  that anyone can see is documented, and nothing is still described the old
  way; that the "not yet proven end to end" list is honest; and that links
  and anchors resolve. Wrong docs are findings like wrong code, graded by
  their effect: docs that would lead to an insecure setup, a broken install
  or a wrong spend figure are Important.
- **Every review uses a judge** (the owner's rule, 2026-12-26): of a task's
  text, a built task and the whole plan. Three reviewers who don't see each
  other's findings (plan and decisions; correctness; tests and docs), then a
  judge with a fresh context who tries to disprove each finding in the code,
  merges duplicates, grades by effect and lists what it rejected and why. A
  finding needs a file and line or a failing case. The builder fixes what
  was upheld and the judge checks the fixes. Put this in the plan's header.
- End with an acceptance task that proves the design sections this plan owns,
  against a real agentgateway where traffic is involved. It also updates
  `docs/README.md`'s list of what isn't yet proven end to end, and the
  README's status paragraph.
- **Runs of e2e suites.** A task runs the suites it changes once, on a
  fresh stack, and expects PASS. A failure is investigated, not rerun until
  it passes; after a fix, the suite that failed runs again. Only the
  acceptance task runs every suite, once. Don't write "run twice": the cost
  is half an hour of stack time, and a second green run proves little a
  first one didn't. A test whose timing is in doubt is repeated alone
  (a handful of times), not with the whole set.
- **Where the tests run** (D386): quick tests on the builder's machine, the
  full run on GitHub Actions. So a task's order is: quick tests, docs,
  review, commit at the owner's yes, the owner's push, the push's run, then
  `gh workflow run ci.yml -f suites="..."` for the suites the task changes.
  One run at a time.
- **Work left for later** becomes a GitHub issue at the owner's yes; the
  ledger keeps rulings and review history only.
- Give commit steps explicit paths. The plan, its ledger and the design are
  tracked since 2026-12-11; commit them in their own commits, apart from
  the code.

## After writing

1. Update this plan's row in the plans index (status, coverage) and the project
   memory.
2. Run the `auditing-sekisho-docs` skill.
3. Hand over: ask the user to review it. Tasks then run subagent-driven, each
   done by an Opus agent at high effort (the owner's rule, 2026-12-25); the
   plan's header says so.

## Common mistakes

- Writing agentgateway config from memory instead of validating it.
- Checking only one of ACH and Obot, or a checkout that wasn't fetched
  first.
- Taking ACH's or Obot's way because they do it, without asking whether it
  is the best one (the standards, the security, Sekisho's own constraints).
- Picking a crate version less than 14 days old.
- Checking only direct dependencies: plan 1's first lockfile took `syn` and
  `itoa` versions published that day.
- A design requirement left with no owning plan: compare every plan's scope
  note with the index.
- Changing a decision inside a plan without also updating the design and
  section 14.
- Leaving docs to the plan's last task, or to the README alone: plan 1d's
  Task 5 changed every refusal clients see and shipped with no docs.
