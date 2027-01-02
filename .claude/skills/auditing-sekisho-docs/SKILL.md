---
name: auditing-sekisho-docs
description: Use when asked whether Sekisho's documents reflect all decisions, after any decision, rename or design change, or before handing a design or plan to the user for review
---

# Auditing Sekisho docs

## Overview

An audit has three passes:
1. **Presence**, scripted: is every decision in every document that should
   carry it?
2. **Contradictions**, by reading: does any document say something a decision
   rules out?
3. **Hygiene**, scripted: links, old names, Git.

The script cannot see contradictions. In the 2026-11-08 audit, all three real
problems were found by reading, not by the script.

## Steps

1. **New decisions first.** If the conversation produced decisions since the
   last audit, add a row to `decisions.tsv`: the next `id`, the `decision` with
   whose it is ("decided" or "the owner" for the owner's, "our call" for
   Claude's), a case-insensitive `regex`, and the files that must carry it:
   - `design` means **both** the design's body and its section 14. Use `body`
     or `sec14` alone only when the decision belongs in just one of them.
   - The other keys are `README`, `plan1`, `plan1b`, `plan1c`, `plan1d`,
     `plan2`, `plan3`, `plan4`, `plan5`, `plan5b`, `plan6`, `plans` (the
     index), `comparison`, `inventory`, `agw`, `spike`, `claude`, `memory`
     and `memdocs`. Include
     the plan that builds it, the index row where there is one, and the
     README when people will see the change. Add a key in `audit.sh` when a
     new plan exists.
   - The regex must match only the text that states the decision, so it
     fails when that text is deleted. Wrapped lines are joined first, so use
     a phrase, and join different wordings with `|`. Check with
     `grep -n -i -E` that it doesn't match other decisions, tests,
     citations or library names. A bare ID also matches citations.
   - When a decision changes an older one, correct the older row's text too,
     and name the new ID there.
2. **Run** `bash .claude/skills/auditing-sekisho-docs/audit.sh`. It takes
   a few seconds. It exits 1 on a `MALFORMED` line or `NOT CHECKED`: fix
   that first, because those decisions weren't checked.
3. **Judge every `MISSING` by hand**: is it a narrow regex or a real gap?
   Fix the document, or make the regex match its wording without matching
   anything else. `NOT FULLY CHECKED` means a file wasn't found, so that
   row isn't counted as present.
4. **Read for contradictions.** Read the whole design, and the Global
   Constraints and scope notes of each plan. Check these trouble spots:
   - which provider types each plan builds, against the design's provider list;
   - the routes per environment;
   - the budget path: refusal in `extAuthz`, while the rate-limit service only
     records spend;
   - client credentials are stripped, not refused;
   - design section 14's three lists: owner-decided, our call, and decided
     while planning;
   - agentgateway: the same fork image and fixes (D310) in the design,
     `.claude/CLAUDE.md`, the `working-with-agentgateway` skill and
     `e2e/docker-compose.yml`;
   - every design requirement has an owning plan in the plans index.
5. **Fix it in all places at once:** the design section, design section 14,
   the plans index, `.claude/CLAUDE.md` and the project memory, as relevant.
6. **Re-run the script**, then report: what you checked, what you found and
   fixed, and what is knowingly left.

## Known, accepted output

- Broken links in `.private/environment-spec.md`, which point at the removed
  `examples/`; it is superseded.
- The broken link `audit.md#how-long-records-are-kept` in plan 6, which quotes
  text for `docs/`.
- "Mooring" in the design's note recording the rename.
- `PERSONAL DETAIL` for `/home/node`, the tools container's home, in
  `crates/sekisho-e2e` (`src/tools.rs`, `src/walk.rs`, `tests/tool_mcp.rs`),
  and the example home folder in `docs/cli.md`.

## Common mistakes

- Reporting "all good" from the script alone. It proves only that some text
  matched: not that the text is right, or that the row is.
- Fixing a decision in its section but not in section 14, or the other way
  round.
- Linking a private note from `README.md` or `docs/`.
- A secret in any tracked file, private notes included.
- Putting personal or machine-specific details in `.claude/`, which is public.
  They belong in `CLAUDE.local.md`.

## Without the private notes

A fresh clone has no `.private/superpowers/`, `.private/research/` or project memory.
The script then says so, checks only `decisions.tsv`'s format, and runs the
hygiene checks.
