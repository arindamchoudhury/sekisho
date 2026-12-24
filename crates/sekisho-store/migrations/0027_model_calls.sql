-- Sekisho plan 6: model calls and daily spend (D351, D357, D364).
--
--   model_calls     Usage class (90 days): one row per model request, written
--                   in the transaction that charges the budgets. Partitioned
--                   by month and append-only, like the tables of 0026.
--   model_call_ids  What makes a request count once: its ID, taken before
--                   anything else is written. A table of its own, because a
--                   unique key on a partitioned table must hold the partition
--                   key, and a repeated report can carry another time.
--   spend_daily     Spend class (400 days): each day's totals, which outlive
--                   the rows they were added up from. Not partitioned, and
--                   not append-only: each call adds to its row.
--   replicas        The Sekishos running now, so one that keeps a report for
--                   another knows whether that one is still there to charge
--                   it. A few rows, renewed every few seconds.
--
-- No foreign keys, no client address, and no text of a prompt or an answer.
--
-- Money is integer micro-USD. `priced_by = 'unpriced'` is a call Sekisho has
-- no price for, or an error answer, which costs nothing: its costs are NULL,
-- so it is never taken for a priced call that cost 0.

-- Adds two amounts of which either may be unknown (NULL), and stops at the
-- largest bigint: a total that no longer fits must not make every later
-- charge to it fail.
CREATE FUNCTION sekisho_add(a bigint, b bigint) RETURNS bigint
LANGUAGE sql IMMUTABLE PARALLEL SAFE AS $$
    SELECT CASE
        WHEN a IS NULL THEN b
        WHEN b IS NULL THEN a
        ELSE least(a::numeric + b::numeric, 9223372036854775807)::bigint
    END
$$;

CREATE TABLE model_call_ids (
    request_id  text        PRIMARY KEY,
    -- The row's time in `model_calls`, for retention.
    occurred_at timestamptz NOT NULL
);

CREATE TABLE model_calls (
    id                 uuid        NOT NULL DEFAULT uuidv7(),
    -- When the request started, as Sekisho first heard of it, UTC. Decides
    -- the partition.
    occurred_at        timestamptz NOT NULL,
    recorded_at        timestamptz NOT NULL DEFAULT clock_timestamp(),
    schema_version     smallint    NOT NULL,
    request_id         text        NOT NULL,
    actor_kind         text        NOT NULL CHECK (actor_kind IN ('person', 'agent', 'anonymous', 'system')),
    actor_id           uuid,
    actor_name         text,
    -- The person in `act.sub`, or an agent key's creator.
    on_behalf_of_id    uuid,
    on_behalf_of_name  text,
    -- The environment key's public ID; NULL for a signed-in person.
    key_id             text,
    environment_id     uuid        NOT NULL,
    environment_name   text        NOT NULL,
    -- The environment's labels as they were at the time of the call.
    labels             jsonb       NOT NULL,
    provider           text        NOT NULL,
    model              text        NOT NULL,
    -- The prompt without its cache reads and writes. A cache count the
    -- provider didn't give is NULL, never 0.
    input_tokens       bigint      NOT NULL CHECK (input_tokens >= 0),
    output_tokens      bigint      NOT NULL CHECK (output_tokens >= 0),
    cache_read_tokens  bigint      CHECK (cache_read_tokens >= 0),
    cache_write_tokens bigint      CHECK (cache_write_tokens >= 0),
    -- What each part cost, NULL where it can't be known. Each is rounded on
    -- its own, so they need not add up to the total, which is what the
    -- budgets were charged.
    cost_input         bigint      CHECK (cost_input >= 0),
    cost_output        bigint      CHECK (cost_output >= 0),
    cost_cache_read    bigint      CHECK (cost_cache_read >= 0),
    cost_cache_write   bigint      CHECK (cost_cache_write >= 0),
    cost_total         bigint      CHECK (cost_total >= 0),
    -- The admin's prices, agentgateway's catalog, or neither.
    priced_by          text        NOT NULL CHECK (priced_by IN ('admin', 'catalog', 'unpriced')),
    -- The provider's counts never came, so Sekisho counted.
    estimated          boolean     NOT NULL,
    -- The answer's HTTP status; NULL when no provider answered.
    status             smallint,
    -- The coding tool, as in audit_events.
    tool_name          text        NOT NULL,
    tool_version       text,
    tool_session       text,
    user_agent         text        CHECK (length(user_agent) <= 256),
    trace_id           text,
    PRIMARY KEY (occurred_at, id),
    CHECK ((priced_by = 'unpriced') = (cost_total IS NULL))
) PARTITION BY RANGE (occurred_at);

CREATE INDEX model_calls_actor ON model_calls (actor_id, occurred_at, id);
CREATE INDEX model_calls_on_behalf_of ON model_calls (on_behalf_of_id, occurred_at, id);
CREATE INDEX model_calls_environment ON model_calls (environment_id, occurred_at, id);
CREATE INDEX model_calls_key ON model_calls (key_id, occurred_at, id);
CREATE INDEX model_calls_model ON model_calls (model, occurred_at, id);
CREATE INDEX model_calls_tool ON model_calls (tool_name, occurred_at, id);
CREATE INDEX model_calls_request ON model_calls (request_id);
CREATE INDEX model_calls_recorded ON model_calls (recorded_at, id);

CREATE TRIGGER model_calls_append_only
    BEFORE UPDATE OR DELETE ON model_calls
    FOR EACH ROW EXECUTE FUNCTION sekisho_audit_append_only();
CREATE TRIGGER model_calls_no_truncate
    BEFORE TRUNCATE ON model_calls
    FOR EACH STATEMENT EXECUTE FUNCTION sekisho_audit_append_only();

-- The key's parts are never NULL, which would make each row its own: no key
-- is '' and no known tool is 'unknown'.
CREATE TABLE spend_daily (
    -- The UTC day of the calls' `occurred_at`.
    day                date   NOT NULL,
    -- Whom the calls were charged to: a person or an agent.
    payer_id           uuid   NOT NULL,
    environment_id     uuid   NOT NULL,
    key_id             text   NOT NULL,
    model              text   NOT NULL,
    tool_name          text   NOT NULL,
    -- SHA-256 of `labels` as jsonb writes them, so equal labels are one row.
    labels_sha256      bytea  NOT NULL CHECK (length(labels_sha256) = 32),
    labels             jsonb  NOT NULL,
    -- Names as of the day's last call: these totals outlive what they name.
    payer_name         text,
    environment_name   text   NOT NULL,
    -- Every call, unpriced ones and errors too.
    calls              bigint NOT NULL,
    input_tokens       bigint NOT NULL,
    output_tokens      bigint NOT NULL,
    -- NULL until a call gives a figure.
    cache_read_tokens  bigint,
    cache_write_tokens bigint,
    cost_input         bigint,
    cost_output        bigint,
    cost_cache_read    bigint,
    cost_cache_write   bigint,
    -- NULL when none of the calls had a price.
    cost_total         bigint,
    PRIMARY KEY (day, payer_id, environment_id, key_id, model, tool_name, labels_sha256)
);

CREATE TABLE replicas (
    -- The first 8 hex digits of the replica's random ID, which every request
    -- ID it gives begins with.
    id      text        PRIMARY KEY CHECK (id ~ '^[0-9a-f]{8}$'),
    seen_at timestamptz NOT NULL
);
