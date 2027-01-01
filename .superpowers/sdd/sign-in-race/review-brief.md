# Review brief: a sign-in during a refresh ended the person's access (uncommitted, on main at 3f6db30)

Diff: `review-package.diff` beside this file; the working tree has the same code. Read the files around it.

The bug: GitHub run 53128671640 failed `a_sign_in_during_a_refresh_ends_no_session` (400, not 200). Dex v2.46.1 deletes a
person's old refresh token during the code exchange, before it answers, and refuses a replaced token exactly as it does a
revoked one. A refresh or the daily check that met the refusal before Sekisho stored the new token ended every session,
made the keys invalid and removed connected accounts. Reproduced with a forced timing.

The fix, D398 (design section 9.1):
1. `finish_sign_in` writes a `dex_exchanges` row before asking Dex, and deletes it after the token is stored or the sign-in
   fails. Rows older than 15 s (PostgreSQL's clock) don't count.
2. On a refusal `ask_dex` lets the token row go, takes the rows pending then, waits for those to go, and reads the token
   again. Same token: refused. Another: replay it, only within 20 s of the start, as a refresh holds its session's row
   (idle transactions end after 60 s).
3. `mark_idp_refused` takes what was stored when the refused token was shown (sealed token, last sign-in) and changes
   nothing if either differs. `conclude` drops the held session first and asks Dex once more when it was out of date.

Known and left out: two sign-ins of one person at once, stored in the other order than Dex made them; a sign-in whose
store takes over 15 s; old replicas during a rolling upgrade write no rows.

Evidence so far: two new tests failed on the old code and pass now; sekisho-store and -auth: 665 passed; fmt and clippy
of both clean; decision audit 398/398.

Rules: read only. Change no file but your own report. Run no cargo, build, test or Docker command, and start no
subagents. Post nothing anywhere. Plain English. For each finding: severity (Critical, Important, Minor), file:line, a
concrete failure scenario, and a suggested fix. Say what you checked and found right.
