-- Sign-ins waiting for Dex's answer (D398).

-- Dex replaces a person's refresh token before it answers a sign-in, so for a
-- moment Sekisho holds a token Dex refuses. A row is written before Dex is
-- asked and deleted once the new token is stored; a refusal is believed only
-- after the rows there at that moment are gone. Who signs in isn't known yet.
-- One left by a replica that stopped is ignored after 15 seconds. Both times
-- are PostgreSQL's, so the replicas' clocks don't matter.
CREATE TABLE dex_exchanges (
    id         uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    started_at timestamptz NOT NULL DEFAULT now()
);
