-- Sekisho plan 6, Task 11: sessions end at an absolute limit (D353, D366).

-- A session's one end, set at sign-in and never moved, in whole seconds so
-- that an access token's `exp` can be exactly it. Sessions already open get 7
-- days from their sign-in; those older than that are ended, and recorded, by
-- the first look for sessions whose time is up. No default: an insert that
-- forgets the end must fail.
alter table sessions add column absolute_expires_at timestamptz;
update sessions set absolute_expires_at =
  date_trunc('second', created_at + interval '7 days');
alter table sessions alter column absolute_expires_at set not null,
  drop column idle_expires_at;
create index sessions_open_end on sessions (absolute_expires_at)
  where ended_at is null;
