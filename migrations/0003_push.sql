-- Browsers that want to be told when a session rings. A row outlives the sign-in it was made with,
-- which ends after some hours without use, but not a sign-out or the removal of the passkey.
CREATE TABLE push_subscriptions (
    id         TEXT PRIMARY KEY, -- hash of the endpoint
    user_id    TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    passkey_id TEXT NOT NULL REFERENCES passkeys (id) ON DELETE CASCADE,
    session_id TEXT NOT NULL,
    endpoint   TEXT NOT NULL,
    public_key TEXT NOT NULL,
    auth       TEXT NOT NULL,
    seen_at    INTEGER NOT NULL
);
CREATE INDEX push_subscriptions_user ON push_subscriptions (user_id);

-- Whether a person wants notifications from a machine. Without a row, only its owner does.
CREATE TABLE machine_alerts (
    machine_id TEXT NOT NULL REFERENCES machines (id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    enabled    INTEGER NOT NULL,
    PRIMARY KEY (machine_id, user_id)
);

-- How many bells of a machine were passed on in the current hour.
CREATE TABLE bells (
    machine_id   TEXT PRIMARY KEY REFERENCES machines (id) ON DELETE CASCADE,
    window_start INTEGER NOT NULL,
    count        INTEGER NOT NULL
);

-- Keys the hub made for itself.
CREATE TABLE hub_keys (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
