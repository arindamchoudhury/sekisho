-- Reading the audit (plan 6, Task 13): the records about one person or thing,
-- and a key's whole history. On the partitioned table, so on every partition,
-- the ones made later included.

create index audit_events_target on audit_events (target_id, occurred_at, id)
  where target_id is not null;

-- The key a change is about. `credential_id` is the key a call was made with.
create index audit_events_changed_key on audit_events ((details->>'key_id'), occurred_at, id)
  where details->>'key_id' is not null;
