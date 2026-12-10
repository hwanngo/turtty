-- Shared by SQLite (direct hub) and D1 (Cloudflare hub). Times are Unix seconds.
CREATE TABLE users (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    is_admin   INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE TABLE passkeys (
    id           TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    credential   TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    last_used_at INTEGER
);
CREATE INDEX passkeys_user ON passkeys (user_id);

-- One WebAuthn ceremony in progress. The ID is the hash of a cookie held by one browser.
CREATE TABLE ceremonies (
    id         TEXT PRIMARY KEY,
    kind       TEXT NOT NULL,
    state      TEXT NOT NULL,
    expires_at INTEGER NOT NULL
);

CREATE TABLE sessions (
    id           TEXT PRIMARY KEY, -- hash of the cookie
    user_id      TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    passkey_id   TEXT NOT NULL REFERENCES passkeys (id) ON DELETE CASCADE,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL,
    verified_at  INTEGER NOT NULL
);
CREATE INDEX sessions_user ON sessions (user_id);

CREATE TABLE machines (
    id           TEXT PRIMARY KEY,
    owner_id     TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name         TEXT NOT NULL,
    hostname     TEXT NOT NULL,
    os_user      TEXT NOT NULL,
    public_key   TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    last_seen_at INTEGER
);
CREATE INDEX machines_owner ON machines (owner_id);

CREATE TABLE grants (
    machine_id TEXT NOT NULL REFERENCES machines (id) ON DELETE CASCADE,
    user_id    TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role       TEXT NOT NULL CHECK (role IN ('viewer', 'operator')),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (machine_id, user_id)
);
CREATE INDEX grants_user ON grants (user_id);

-- Single-use codes: setup, device (add a passkey), invite and pair.
CREATE TABLE codes (
    id          TEXT PRIMARY KEY, -- hash of the code
    kind        TEXT NOT NULL CHECK (kind IN ('setup', 'device', 'invite', 'pair')),
    user_id     TEXT REFERENCES users (id) ON DELETE CASCADE, -- who created it
    machine_id  TEXT REFERENCES machines (id) ON DELETE CASCADE,
    role        TEXT,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    consumed_at INTEGER
);

CREATE TABLE attempts (
    key          TEXT PRIMARY KEY,
    window_start INTEGER NOT NULL,
    count        INTEGER NOT NULL
);

CREATE TABLE audit (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    at         INTEGER NOT NULL,
    user_id    TEXT,
    machine_id TEXT,
    action     TEXT NOT NULL,
    detail     TEXT NOT NULL DEFAULT ''
);
CREATE INDEX audit_at ON audit (at);
