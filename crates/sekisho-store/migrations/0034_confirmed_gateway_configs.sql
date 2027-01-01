-- How often the newest gateway config was found to be right as it is (D400).

-- A replica that builds the config the newest version already holds saves no
-- new one, and counts it here instead. A replica that read the store before
-- that sees the count move, as it sees a new version, and doesn't save what it
-- built from older state.
ALTER TABLE gateway_config
    ADD COLUMN confirmed bigint NOT NULL DEFAULT 0;
