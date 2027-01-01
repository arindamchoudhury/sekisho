-- When a key was last used (D407), and since when it has had no access
-- (D408, D409).

-- The last UTC day Sekisho accepted the key; NULL when none was recorded,
-- which for a key from before this version doesn't mean it was never used.
-- Not indexed, so that saving it stays cheap.
ALTER TABLE env_keys ADD COLUMN last_used_on date;

-- When the hourly check first found the key without access: its owner, or for
-- an agent's key its maker, may not use it. NULL while it has access. After 7
-- days the check revokes the key.
ALTER TABLE env_keys ADD COLUMN invalid_since timestamptz;
