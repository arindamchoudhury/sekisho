# Issue draft (posted 2027-01-01 as arindamchoudhury/sekisho#87)

**Title:** A sign-in that Dex accepted but Sekisho didn't store can still end a person's other sessions

Label: bug

Dex replaces a person's refresh token before it answers a sign-in. Since D398 a refusal waits for sign-ins in progress,
which leaves rarer cases where Sekisho keeps a token that Dex no longer takes. The person's next refresh, or the daily
check, then ends their sessions, makes their keys invalid and removes their connected accounts:

- The sign-in fails after Dex replaced the token: the answer is lost or takes over 10 s, the database fails, or the
  replica stops.
- Two sign-ins of one person at once are stored in the other order than Dex made them.
- A password reset just after the daily check has claimed the person.

Also, recording the person and storing their Dex token are two transactions (`sign_in` and `save_dex_token`); one would
be simpler. Possible way: ask Dex's `ListRefresh` which token is the live one before believing a refusal.
