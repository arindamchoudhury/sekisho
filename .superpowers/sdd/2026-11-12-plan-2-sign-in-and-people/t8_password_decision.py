"""The user's password decision (2026-11-14): at least 15 characters, at most
72 bytes, refused when easy to guess (NIST SP 800-63B-4); zxcvbn judges it
(our call). Into design 9.1, section 14, decisions.tsv and plan 2."""

DESIGN = '.private/superpowers/specs/2026-11-08-sekisho-release-1-design.md'
TSV = '.claude/skills/auditing-sekisho-docs/decisions.tsv'
PLAN = '.private/superpowers/plans/2026-11-12-plan-2-sign-in-and-people.md'


def edit(path, pairs):
    s = open(path, encoding='utf-8').read()
    for old, new in pairs:
        assert s.count(old) == 1, (path, old)
        s = s.replace(old, new)
    open(path, 'w', encoding='utf-8', newline='\n').write(s)


edit(DESIGN, [
    ("""    Passwords have at least 12 characters and at most 72 bytes (bcrypt's
    limit); Sekisho hashes them with bcrypt at cost 12 and passes only the
    hash to Dex. Resetting a password removes the old one at once and ends
    the person's sessions.""",
     """    **Passwords (decided, 2026-11-14, following NIST SP 800-63B-4 for a
    password that is the only factor; MFA for local accounts comes with
    plan 8):** at least 15 characters and at most 72 bytes (bcrypt's limit,
    which Dex imposes), and refused when easy to guess: a common or breached
    password, a keyboard pattern, a repetition or sequence, or one built
    from the account's email or name or from Sekisho's name. There are no
    composition rules. Sekisho judges a password with zxcvbn, which must
    score it at least 3 of 4 with those words as context **(our call)**.
    Sekisho hashes passwords with bcrypt at cost 12 and passes only the
    hash to Dex. Resetting a password removes the old one at once and ends
    the person's sessions."""),
    ("""    days; passwords of 12 characters to 72 bytes, hashed with bcrypt at
    cost 12 for Dex; a reset ends the person's sessions;""",
     """    days; passwords judged by zxcvbn (a score of at least 3) and hashed
    with bcrypt at cost 12 for Dex; a reset ends the person's sessions;"""),
    ("""  a Dex release returns `invalid_grant` for an upstream refusal
  (dexidp/dex#5132).
""",
     """  a Dex release returns `invalid_grant` for an upstream refusal
  (dexidp/dex#5132).
- Local account passwords (2026-11-14; 9.1, following NIST SP 800-63B-4):
  at least 15 characters and at most 72 bytes, refused when easy to guess
  (common or breached, a pattern, or built from the account's own email or
  name, or from Sekisho's name), with no composition rules.
"""),
])

edit(TSV, [
    ("D93\tSetup links work once for 7 days; passwords of 12 characters to 72 bytes, bcrypt at cost 12 for Dex; a reset ends the person's sessions (our call)\tbcrypt at cost 12\tdesign\n",
     "D93\tSetup links work once for 7 days; bcrypt at cost 12 for Dex; a reset ends the person's sessions (our call)\tbcrypt at cost 12\tdesign\n"),
])
s = open(TSV, encoding='utf-8').read()
assert '\nD121\t' not in s
s = s.rstrip('\n') + '\n' + '\n'.join([
    "D121\tLocal account passwords: at least 15 characters and at most 72 bytes, refused when easy to guess, no composition rules (decided 2026-11-14, NIST SP 800-63B-4)\tat least 15 characters|15 characters to 72 bytes\tdesign plan2",
    "D122\tzxcvbn judges local account passwords: a score of at least 3, with the account's email and name and Sekisho's name as context (our call)\tzxcvbn\tdesign plan2",
]) + '\n'
open(TSV, 'w', encoding='utf-8', newline='\n').write(s)

edit(PLAN, [
    ("  | Password | 12 characters to 72 bytes |",
     "  | Password | 15 characters to 72 bytes (D121, decided 2026-11-14: the plan said 12); refused when zxcvbn scores it below 3 with the account's email and name and `sekisho` as context (D122) |"),
])
print('recorded')
