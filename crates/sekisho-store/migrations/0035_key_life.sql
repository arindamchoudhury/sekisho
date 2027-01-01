-- How long a person's key may last (D405, D406).

-- From this version on a person's key ends within 365 days, unless an admin
-- sets another limit. A key that has no end, or a later one, gets one 365
-- days from the upgrade, so nothing stops working at once. An agent's keys
-- already end within 90 days.
UPDATE env_keys k
    SET expires_at = now() + interval '365 days'
    FROM users u
    WHERE u.id = k.owner_id
        AND u.kind <> 'agent'
        AND k.revoked_at IS NULL
        AND (k.expires_at IS NULL OR k.expires_at > now() + interval '365 days');
