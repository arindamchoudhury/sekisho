#!/usr/bin/env bash
# Mechanical part of a Sekisho docs audit: decision presence, broken links,
# leftover old names, and Git hygiene. Run from anywhere inside the repo:
#   bash .claude/skills/auditing-sekisho-docs/audit.sh
# It cannot find contradictions; the SKILL.md reading pass does that.
# Exits 1 when decisions.tsv is malformed or the design can't be read, since
# decisions then went unchecked. A MISSING is for a person to judge.
set -uo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel 2>/dev/null || (cd "$here/../../.." && pwd))"
cd "$root" || exit 2

# Claude Code keeps a project's memory in ~/.claude/projects/<slug>/memory,
# where <slug> is the repo's absolute path with each character that isn't a
# letter or digit replaced by "-". Override with AUDIT_MEMORY_DIR.
abs="$(pwd -W 2>/dev/null || pwd)"
mem="${AUDIT_MEMORY_DIR:-$HOME/.claude/projects/$(printf '%s' "$abs" | sed 's/[^A-Za-z0-9]/-/g')/memory}"

# A safety net in .git/info/exclude: the superpowers skills save there by
# default. The private notes themselves are tracked since 2026-12-11.
rules=(/docs/superpowers/)
# Tracked private files: they may name home folders, never a secret.
private='^(\.private/|\.superpowers/|CLAUDE\.local\.md$)'

design=.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md
tsv="$here/decisions.tsv"
work="$(mktemp -d)" || exit 2
trap 'rm -rf "$work"' EXIT

# The design is checked in two parts: section 14, which lists every decision,
# and the body, which is everything else. A row's keys say where it must be:
#   design  in both, the default for a new decision
#   body    only in the body
#   sec14   only in section 14
declare -A F=(
  [README]=README.md
  [body]="$work/design-body.md"
  [sec14]="$work/design-sec14.md"
  [plan1]=.private/superpowers/plans/2026-11-08-plan-1-governed-gateway-core.md
  [plan1b]=.private/superpowers/plans/2026-11-10-plan-1b-bedrock-and-azure.md
  [plan1c]=.private/superpowers/plans/2026-11-11-plan-1c-spend-accuracy.md
  [plan2]=.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md
  [plan1d]=.private/superpowers/plans/2026-11-15-plan-1d-open-weight-hosts.md
  [plan3]=.private/superpowers/plans/2026-11-17-plan-3-catalogs.md
  [plan4]=.private/superpowers/plans/2026-11-19-plan-4-delivery-cli.md
  [plan5]=.private/superpowers/plans/2026-12-01-plan-5-mcp-and-a2a.md
  [plan5b]=.private/superpowers/plans/2026-12-14-plan-5b-agents-and-narrower-keys.md
  [plan6]=.private/superpowers/plans/2026-12-21-plan-6-audit-and-alerts.md
  [plans]=.private/superpowers/plans/README.md
  [comparison]=.private/comparison.md
  [inventory]=.private/research/feature-inventory.md
  [agw]=.private/research/building-on-agentgateway.md
  [spike]=.private/research/spike-agentgateway.md
  [claude]=.claude/CLAUDE.md
  [memory]="$mem/sekisho-project.md"
  [memdocs]="$mem/sekisho-internal-docs-not-in-git.md"
)

# Joins wrapped lines, so a regex can match a phrase that wraps. Headings,
# table rows, code blocks and list items each start a line of their own.
unwrap() {
  awk '
    function flush() { if (buf != "") print buf; buf = "" }
    /^[[:space:]]*```/ { flush(); print; code = !code; next }
    code || /^[[:space:]]*$/ || /^#/ || /^[[:space:]]*\|/ { flush(); print; next }
    /^[[:space:]]*([-*+]|[0-9]+\.)[[:space:]]/ { flush(); buf = $0; next }
    { sub(/^[[:space:]]+/, ""); buf = (buf == "" ? $0 : buf " " $0) }
    END { flush() }
  ' "$1"
}

status=0
malformed() { echo "  MALFORMED $1"; status=1; }

echo "== 1. Decision presence (review every MISSING by hand: search miss or real gap?)"

# Check the file first. A row that loses a tab would otherwise check nothing
# and pass. Good rows go to $work/rows, separated by \037: unlike a tab, read
# never treats two of them as one.
: > "$work/rows"
total=0
if [ ! -f "$tsv" ]; then
  malformed "decisions.tsv: not found"
else
  [ -n "$(tail -c 1 "$tsv")" ] && malformed "decisions.tsv: no newline at the end"
  [ "$(tr -cd '\r' < "$tsv" | wc -c)" -eq 0 ] || malformed "decisions.tsv: has CR line endings"
  n=0
  while IFS= read -r line || [ -n "$line" ]; do
    n=$((n+1))
    if [ "$n" -eq 1 ]; then
      [ "$line" = $'id\tdecision\tregex\tmust_appear_in' ] || malformed "line 1: not the expected header"
      continue
    fi
    total=$((total+1))
    IFS=$'\037' read -r id name rx where extra <<< "${line//$'\t'/$'\037'}"
    tabs="${line//[!$'\t']/}"
    why=""
    [ "${#tabs}" -eq 3 ] || why="$why; $((${#tabs}+1)) fields, not 4"
    if [ -z "$id" ] || [ -z "$name" ] || [ -z "$rx" ] || [ -z "$where" ]; then why="$why; an empty field"; fi
    printf '%s\n' "$line" | grep -q -E $'(^|\t) | (\t|$)' && why="$why; a space at the end of a field"
    printf -v want 'D%02d' "$total"
    [ "$id" = "$want" ] || why="$why; ID '$id', not $want"
    printf '' | grep -E -- "$rx" > /dev/null 2>&1
    [ $? -le 1 ] || why="$why; not a valid regex"
    for key in $where; do
      [ "$key" = design ] || [ -n "${F[$key]:-}" ] || why="$why; unknown key $key"
    done
    if [ -n "$why" ]; then
      malformed "line $n: ${why#; }"
    else
      printf '%s\037%s\037%s\037%s\n' "$id" "$name" "$rx" "$where" >> "$work/rows"
    fi
  done < "$tsv"
  [ "$total" -gt 0 ] || malformed "decisions.tsv: no decisions"
fi

if [ ! -d .private/superpowers ]; then
  echo "  documents skipped: the private notes aren't here (a fresh clone?)"
elif [ ! -f "$design" ]; then
  echo "  NOT CHECKED: no design at $design"
  status=1
else
  awk -v body="$work/body" -v sec14="$work/sec14" '
    /^## / { in14 = /^## 14\. Decisions[[:space:]]*$/ }
    { print > (in14 ? sec14 : body) }
  ' "$design"
  if [ ! -s "$work/sec14" ]; then
    echo "  NOT CHECKED: no section 14 (## 14. Decisions) in $design"
    status=1
  else
    unwrap "$work/body" > "${F[body]}"
    unwrap "$work/sec14" > "${F[sec14]}"
    absent=""
    for key in "${!F[@]}"; do
      case "$key" in body|sec14) continue ;; esac
      if [ -f "${F[$key]}" ]; then
        unwrap "${F[$key]}" > "$work/$key.txt"
        F[$key]="$work/$key.txt"
      else
        absent="$absent $key"
        F[$key]=""
      fi
    done
    [ -n "$absent" ] && echo "  NOT FOUND, so not checked:$absent"
    present=0
    while IFS=$'\037' read -r id name rx where; do
      miss=""
      unseen=""
      for key in $where; do
        case "$key" in
          design)
            grep -q -i -E -- "$rx" "${F[body]}" || miss="$miss design(body)"
            grep -q -i -E -- "$rx" "${F[sec14]}" || miss="$miss design(section 14)" ;;
          *)
            if [ -z "${F[$key]}" ]; then
              unseen="$unseen $key"
            else
              grep -q -i -E -- "$rx" "${F[$key]}" || miss="$miss $key"
            fi ;;
        esac
      done
      [ -n "$miss" ] && echo "  MISSING $id $name ->$miss"
      [ -n "$unseen" ] && echo "  NOT FULLY CHECKED $id:$unseen not found"
      [ -z "$miss$unseen" ] && present=$((present+1))
    done < "$work/rows"
    echo "  $present of $total decisions present everywhere expected"
  fi
fi

echo "== 2. Broken relative links (superseded notes may point at removed files)"
for f in README.md $(find .private .claude docs -name '*.md' 2>/dev/null); do
  grep -o -E '\]\([^)]+\)' "$f" | sed -E 's/^\]\(//; s/\)$//' | grep -v -E '^(https?|mailto):' |
  while read -r link; do
    p="${link%%#*}"; [ -z "$p" ] && continue
    [ -e "$(dirname "$f")/$p" ] || echo "  $f -> $link"
  done
done

echo "== 3. Leftover old names (Mooring, mk_), except the recorded rename"
grep -r -n -i -E --exclude-dir=auditing-sekisho-docs 'mooring|\bmk_' README.md .private .claude docs 2>/dev/null |
  grep -v -i -E 'renamed from mooring|not mooring|formerly mooring|old name|mooring\.git|arindamchoudhury/mooring|projects.mooring|mooring, which' || echo "  none"

echo "== 4. Git hygiene"
if git rev-parse --git-dir >/dev/null 2>&1; then
  exc="$(git rev-parse --git-dir)/info/exclude"
  for rule in "${rules[@]}"; do
    grep -qx -- "$rule" "$exc" || echo "  EXCLUDE RULE MISSING: $rule"
  done
  stray="$(find docs/superpowers -type f 2>/dev/null)"
  [ -n "$stray" ] && echo "  STRAY PRIVATE NOTE, move it into .private/superpowers/: $(echo $stray)"
  # Everything Git tracks, plus everything `git add -A` would pick up.
  visible="$( { git ls-files; git ls-files --others --exclude-standard; } | sort -u)"
  for rule in "${rules[@]}"; do
    p="${rule#/}"; p="${p%/}"
    hit="$(printf '%s\n' "$visible" | grep -E "^${p//./\\.}(/|$)")"
    [ -n "$hit" ] && echo "  PRIVATE NOTE VISIBLE TO GIT: $(echo $hit)"
  done
  # Public files must not carry home folders or the committer's email.
  pat='[A-Za-z]:[\\/]Users[\\/]|C-{2}Users-|/home/[A-Za-z0-9_.-]+/|/Users/[A-Za-z0-9_.-]+/'
  email="$(git config user.email 2>/dev/null)"
  [ -n "$email" ] && pat="$pat|$(printf '%s' "$email" | sed 's/[][\.*^$+?(){}|]/\\&/g')"
  printf '%s\n' "$visible" | grep -v -E "$private" | while read -r f; do
    [ -f "$f" ] && grep -n -I -H -E "$pat" "$f" | sed 's/^/  PERSONAL DETAIL: /'
  done
  echo "  tracked: $(git ls-files | grep -v -E "$private" | tr '\n' ' ')"
  echo "  tracked private files: $(git ls-files | grep -c -E "$private")"
  echo "  git add -A would add: $(git ls-files --others --exclude-standard | grep -v -E "$private" | tr '\n' ' ')"
  # The public docs: the README and docs/ (never docs/superpowers/).
  public_docs="README.md $(find docs -name '*.md' -not -path 'docs/superpowers/*' 2>/dev/null | sort | tr '\n' ' ')"
  links="$(cat $public_docs | grep -c -E '\]\((\./|\.\./)*(\.private/|CLAUDE\.local|docs/superpowers/|superpowers/)')"
  echo "  public docs linking private files: $links (README.md and docs/)"
else
  echo "  not a Git repository"
fi
exit "$status"
