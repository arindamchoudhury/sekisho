-- Sekisho plan 6, Task 14: signed webhooks (D362, D363).

-- Where alerts go. The URL and the secrets are sealed with
-- SEKISHO_ENCRYPTION_KEY, as provider keys are: a chat tool's URL is itself a
-- secret. `url_host` is what people see of it, with the port when it names one.
CREATE TABLE webhook_endpoints (
    id                     uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    name                   text NOT NULL,
    url_sealed             bytea NOT NULL,
    url_host               text NOT NULL,
    secret_sealed          bytea NOT NULL,
    -- The secret before the last rotation, which signs too until then.
    previous_secret_sealed bytea,
    previous_secret_until  timestamptz,
    format                 text NOT NULL DEFAULT 'standard'
        CHECK (format IN ('standard', 'chat', 'teams')),
    -- The types it gets; empty is every type.
    events                 text[] NOT NULL DEFAULT '{}',
    -- Null is the whole install. So an environment's endpoint goes with it:
    -- set null would widen what it gets to every environment.
    environment_id         uuid REFERENCES environments (id) ON DELETE CASCADE,
    include_person_names   boolean NOT NULL DEFAULT false,
    allow_private_network  boolean NOT NULL DEFAULT false,
    disabled_at            timestamptz,
    -- By an admin, or because the receiver answered 410.
    disabled_reason        text CHECK (disabled_reason IN ('admin', 'gone')),
    -- One replica sends to it at a time.
    claimed_until          timestamptz,
    created_at             timestamptz NOT NULL DEFAULT now(),
    -- Users are disabled, never deleted.
    created_by             uuid NOT NULL REFERENCES users (id),
    CONSTRAINT webhook_endpoints_disabled_with_reason
        CHECK ((disabled_at IS NULL) = (disabled_reason IS NULL)),
    CONSTRAINT webhook_endpoints_previous_secret_ends
        CHECK ((previous_secret_sealed IS NULL) = (previous_secret_until IS NULL))
);

CREATE INDEX webhook_endpoints_environment ON webhook_endpoints (environment_id);

-- What happened, written with it in one transaction. Its ID is the
-- `webhook-id` receivers see. A person's name is only in its own column.
CREATE TABLE webhook_outbox (
    id          uuid PRIMARY KEY,
    event_type  text NOT NULL,
    data        jsonb NOT NULL,
    person_name text,
    occurred_at timestamptz NOT NULL
);

-- The queue: one row for each endpoint that gets it.
CREATE TABLE webhook_deliveries (
    id              uuid PRIMARY KEY,
    endpoint_id     uuid NOT NULL REFERENCES webhook_endpoints (id) ON DELETE CASCADE,
    outbox_id       uuid NOT NULL REFERENCES webhook_outbox (id) ON DELETE CASCADE,
    state           text NOT NULL DEFAULT 'pending'
        CHECK (state IN ('pending', 'delivered', 'failed', 'cancelled')),
    attempts        smallint NOT NULL DEFAULT 0,
    next_attempt_at timestamptz,
    created_at      timestamptz NOT NULL DEFAULT now(),
    finished_at     timestamptz,
    UNIQUE (endpoint_id, outbox_id),
    CONSTRAINT webhook_deliveries_pending_has_a_time
        CHECK ((state = 'pending') = (next_attempt_at IS NOT NULL))
);

CREATE INDEX webhook_deliveries_due ON webhook_deliveries (endpoint_id, next_attempt_at)
    WHERE state = 'pending';
CREATE INDEX webhook_deliveries_newest ON webhook_deliveries (endpoint_id, id DESC);
CREATE INDEX webhook_deliveries_outbox ON webhook_deliveries (outbox_id);

-- The delivery log. It never has a body, neither the one sent nor the answer's.
CREATE TABLE webhook_attempts (
    id          uuid PRIMARY KEY,
    delivery_id uuid NOT NULL REFERENCES webhook_deliveries (id) ON DELETE CASCADE,
    started_at  timestamptz NOT NULL,
    status      smallint,
    error       text,
    duration_ms bigint NOT NULL
);

CREATE INDEX webhook_attempts_delivery ON webhook_attempts (delivery_id);

-- At which shares of its limit a budget alerts, in percent.
ALTER TABLE budgets
    ADD COLUMN thresholds smallint[] NOT NULL DEFAULT '{50,80,100}',
    ADD CONSTRAINT budgets_thresholds_are_percentages CHECK (
        array_position(thresholds, NULL) IS NULL
        AND 1 <= ALL (thresholds)
        AND 100 >= ALL (thresholds)
    );

-- Which alerts a budget has had, so each goes once in a window however many
-- replicas see it. Kept as long as `spend` is.
CREATE TABLE alerts_sent (
    budget_id    uuid NOT NULL REFERENCES budgets (id) ON DELETE CASCADE,
    window_start timestamptz NOT NULL,
    threshold    smallint NOT NULL,
    sent_at      timestamptz NOT NULL,
    PRIMARY KEY (budget_id, window_start, threshold)
);
