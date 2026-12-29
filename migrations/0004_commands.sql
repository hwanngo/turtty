-- Commands a person keeps to type them with one press, on every device they sign in with.
CREATE TABLE commands (
    id       TEXT PRIMARY KEY,
    user_id  TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name     TEXT NOT NULL,
    text     TEXT NOT NULL,
    enter    INTEGER NOT NULL, -- whether to press Enter after it
    saved_at INTEGER NOT NULL
);
CREATE INDEX commands_user ON commands (user_id);
