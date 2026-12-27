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
# and pass. Good rows go to $work/rows.
: > "$work/rows"
total=0
if [ ! -f "$tsv" ]; then
  malformed "decisions.tsv: not found"
else
  [ -n "$(tail -c 1 "$tsv")" ] && malformed "decisions.tsv: no newline at the end"
  [ "$(tr -cd '\r' < "$tsv" | wc -c)" -eq 0 ] || malformed "decisions.tsv: has CR line endings"
  # grep judges the regexes, all in one call; one by one only if that fails.
  bad=""
  tail -n +2 "$tsv" | cut -f 3 > "$work/regexes"
  printf '' | grep -E -f "$work/regexes" > /dev/null 2>&1
  if [ $? -gt 1 ]; then
    n=1
    while IFS= read -r rx; do
      n=$((n+1))
      printf '' | grep -E -- "$rx" > /dev/null 2>&1
      [ $? -le 1 ] || bad="$bad $n"
    done < "$work/regexes"
  fi
  perl -CSDA - "$tsv" "$work/rows" "$bad" "design ${!F[*]}" > "$work/malformed" <<'PERL'
    my ($tsv, $rows, $bad, $keys) = @ARGV;
    my %bad = map { $_ => 1 } split ' ', $bad;
    my %keys = map { $_ => 1 } split ' ', $keys;
    open my $in, '<', $tsv or die; open my $out, '>', $rows or die;
    while (my $line = <$in>) {
      chomp $line;
      if ($. == 1) {
        print "line 1: not the expected header\n" if $line ne "id\tdecision\tregex\tmust_appear_in";
        next;
      }
      my @f = split /\t/, $line, -1;
      my $count = @f;  # before the slice below, which makes missing fields
      my ($id, $name, $rx, $where) = map { $_ // '' } @f[0 .. 3];
      my @why;
      push @why, "$count fields, not 4" if $count != 4;
      push @why, 'an empty field' if grep { $_ eq '' } $id, $name, $rx, $where;
      push @why, 'a space at the end of a field' if $line =~ /(^|\t) | (\t|$)/;
      my $want = sprintf 'D%02d', $. - 1;
      push @why, "ID '$id', not $want" if $id ne $want;
      push @why, 'not a valid regex' if $bad{$.} || !defined eval { qr/$rx/i };
      push @why, "unknown key $_" for grep { !$keys{$_} } split ' ', $where;
      if (@why) { print "line $.: " . join('; ', @why) . "\n" }
      else { print $out join("\t", $id, $name, $rx, $where) . "\n" }
    }
PERL
  [ $? -eq 0 ] || malformed "decisions.tsv: couldn't be checked"
  while IFS= read -r why; do malformed "$why"; done < "$work/malformed"
  total=$(($(grep -c '' "$tsv") - 1))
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
    # One process for all rows: a grep for each row and document took minutes
    # on Windows. A regex is tried on the whole text first, then line by line,
    # since a class such as [^x] could otherwise match across lines.
    for key in "${!F[@]}"; do printf '%s\t%s\n' "$key" "${F[$key]}"; done > "$work/files"
    perl -CSDA - "$work/files" "$work/rows" "$total" <<'PERL' || status=1
      my ($files, $rows, $total) = @ARGV;
      my (%text, $present);
      open my $in, '<', $files or die;
      while (<$in>) {
        chomp;
        my ($key, $path) = split /\t/, $_, -1;
        next if $path eq '';
        open my $doc, '<', $path or die "$path: $!";
        local $/;
        $text{$key} = <$doc> // '';
      }
      sub has {
        my ($rx, $key) = @_;
        return 0 if $text{$key} !~ /$rx/im;
        for (split /\n/, $text{$key}) { return 1 if /$rx/i }
        return 0;
      }
      open $in, '<', $rows or die;
      while (<$in>) {
        chomp;
        my ($id, $name, $rx, $where) = split /\t/;
        my ($miss, $unseen) = ('', '');
        for my $key (split ' ', $where) {
          if ($key eq 'design') {
            $miss .= ' design(body)' if !has($rx, 'body');
            $miss .= ' design(section 14)' if !has($rx, 'sec14');
          } elsif (!defined $text{$key}) { $unseen .= " $key" }
          elsif (!has($rx, $key)) { $miss .= " $key" }
        }
        print "  MISSING $id $name ->$miss\n" if $miss;
        print "  NOT FULLY CHECKED $id:$unseen not found\n" if $unseen;
        $present++ if !"$miss$unseen";
      }
      printf "  %d of %d decisions present everywhere expected\n", $present // 0, $total;
PERL
  fi
fi

echo "== 2. Broken relative links (superseded notes may point at removed files)"
{ echo README.md; find .private .claude docs -path .claude/worktrees -prune -o -name '*.md' -print 2>/dev/null; } |
  perl -ne '
    chomp(my $f = $_);
    my $dir = $f =~ m{^(.*)/} ? $1 : ".";
    open my $in, "<", $f or next;
    while (my $line = <$in>) {
      while ($line =~ /\]\(([^)\n]+)\)/g) {
        my $link = $1;
        next if $link =~ /^(https?|mailto):/;
        (my $p = $link) =~ s/#.*//;
        print "  $f -> $link\n" if $p ne "" && !-e "$dir/$p";
      }
    }'

echo "== 3. Leftover old names (Mooring, mk_), except the recorded rename"
grep -r -n -i -E --exclude-dir=auditing-sekisho-docs --exclude-dir=worktrees 'mooring|\bmk_' README.md .private .claude docs 2>/dev/null |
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
  printf '%s\n' "$visible" | grep -v -E "$private" | tr '\n' '\0' |
    xargs -0 grep -n -I -H -s -E -- "$pat" | sed 's/^/  PERSONAL DETAIL: /'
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
