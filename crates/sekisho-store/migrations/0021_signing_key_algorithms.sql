-- Sekisho plan 5b: each signing key records its algorithm (D327, D343).
--
-- Keys made before this migration are Ed25519 ('EdDSA'). New keys are ES384
-- (ECDSA over P-384 with SHA-384, RFC 7518 section 3.4): the switch is a
-- rotation, made when the server starts, and the last Ed25519 key stays
-- published until the tokens it signed have expired.
--
-- public_x holds the public key: 32 bytes for EdDSA; for ES384 the 97-byte
-- uncompressed SEC1 point (0x04, then x and y at 48 bytes each).
-- seed_ciphertext is the sealed private part: the 32-byte Ed25519 seed or
-- the 48-byte P-384 scalar. Its length is checked when it is opened.
--
-- A replica running the version before this one can't read an ES384 key:
-- upgrade every replica before the first new server starts (docs/running.md).

ALTER TABLE signing_keys
    ADD COLUMN alg text NOT NULL DEFAULT 'EdDSA'
    CONSTRAINT signing_keys_alg_check CHECK (alg IN ('EdDSA', 'ES384'));
-- Inserts must name the algorithm.
ALTER TABLE signing_keys ALTER COLUMN alg DROP DEFAULT;

ALTER TABLE signing_keys DROP CONSTRAINT signing_keys_public_x_check;
ALTER TABLE signing_keys
    ADD CONSTRAINT signing_keys_public_key_length CHECK (
        (alg = 'EdDSA' AND length(public_x) = 32)
        OR (alg = 'ES384' AND length(public_x) = 97 AND get_byte(public_x, 0) = 4)
    );
