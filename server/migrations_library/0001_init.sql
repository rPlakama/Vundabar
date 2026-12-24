-- Vundabar library.db — core accounts, sessions, ACLs, libraries, user state,
-- scheduled tasks, activity log and settings (W0-S2 / W0-S5).
-- Timestamps are Unix milliseconds (INTEGER).

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);

INSERT OR IGNORE INTO meta (key, value) VALUES ('library_rev', '0');
INSERT OR IGNORE INTO meta (key, value) VALUES ('write_epoch', '0');

CREATE TABLE IF NOT EXISTS accounts (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    username      TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    password_hash TEXT    NOT NULL,
    role          TEXT    NOT NULL CHECK (role IN ('admin', 'member')),
    disabled      INTEGER NOT NULL DEFAULT 0,
    created_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    token_hash   TEXT    NOT NULL UNIQUE,
    csrf_token   TEXT    NOT NULL,
    created_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    user_agent   TEXT,
    last_seen_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_sessions_account ON sessions(account_id);
CREATE INDEX IF NOT EXISTS idx_sessions_expires ON sessions(expires_at);

CREATE TABLE IF NOT EXISTS api_keys (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name       TEXT    NOT NULL,
    prefix     TEXT    NOT NULL,
    token_hash TEXT    NOT NULL UNIQUE,
    scopes     TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    last_used  INTEGER
);
CREATE INDEX IF NOT EXISTS idx_api_keys_account ON api_keys(account_id);

CREATE TABLE IF NOT EXISTS libraries (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    space        TEXT    NOT NULL CHECK (space IN ('watch', 'read')),
    kind         TEXT    NOT NULL CHECK (kind IN ('films', 'series', 'anime', 'manga', 'novels', 'books')),
    root_path    TEXT    NOT NULL UNIQUE,
    options_json TEXT    NOT NULL DEFAULT '{}',
    declarative  INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_libraries_space ON libraries(space, kind);

CREATE TABLE IF NOT EXISTS account_library_access (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    library_id INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (account_id, library_id)
);
CREATE INDEX IF NOT EXISTS idx_access_library ON account_library_access(library_id);

CREATE TABLE IF NOT EXISTS collections (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    space      TEXT    NOT NULL CHECK (space IN ('watch', 'read')),
    name       TEXT    NOT NULL COLLATE NOCASE,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (account_id, space, name)
);

CREATE TABLE IF NOT EXISTS collection_items (
    collection_id INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    entry_id      INTEGER NOT NULL,
    added_at      INTEGER NOT NULL,
    PRIMARY KEY (collection_id, entry_id)
);

CREATE TABLE IF NOT EXISTS likes (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    space      TEXT    NOT NULL CHECK (space IN ('watch', 'read')),
    entry_id   INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, space, entry_id)
);
CREATE INDEX IF NOT EXISTS idx_likes_recent ON likes(account_id, space, created_at DESC);

CREATE TABLE IF NOT EXISTS scheduled_tasks (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT    NOT NULL UNIQUE,
    kind          TEXT    NOT NULL,
    interval_secs INTEGER NOT NULL,
    enabled       INTEGER NOT NULL DEFAULT 0,
    last_run_at   INTEGER,
    next_run_at   INTEGER,
    last_status   TEXT,
    last_message  TEXT,
    updated_at    INTEGER NOT NULL
);

INSERT OR IGNORE INTO scheduled_tasks
    (name, kind, interval_secs, enabled, next_run_at, last_status, updated_at)
VALUES
    ('Library scan', 'library_scan', 21600, 0, NULL, 'idle', 0),
    ('Trickplay generation', 'trickplay', 86400, 0, NULL, 'idle', 0),
    ('Cache cleanup', 'cache_cleanup', 86400, 0, NULL, 'idle', 0);

CREATE TABLE IF NOT EXISTS task_runs (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id      INTEGER REFERENCES scheduled_tasks(id) ON DELETE SET NULL,
    task_name    TEXT    NOT NULL,
    kind         TEXT    NOT NULL,
    status       TEXT    NOT NULL CHECK (status IN ('queued', 'running', 'completed', 'failed', 'cancelled')),
    message      TEXT,
    started_at   INTEGER NOT NULL,
    finished_at  INTEGER,
    triggered_by TEXT
);
CREATE INDEX IF NOT EXISTS idx_task_runs_started ON task_runs(started_at DESC);

CREATE TABLE IF NOT EXISTS activity_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    kind       TEXT    NOT NULL,
    level      TEXT    NOT NULL DEFAULT 'info',
    message    TEXT    NOT NULL,
    account_id INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    library_id INTEGER REFERENCES libraries(id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_activity_created ON activity_log(created_at DESC);
CREATE INDEX IF NOT EXISTS idx_activity_kind ON activity_log(kind, created_at DESC);

CREATE TABLE IF NOT EXISTS server_settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Per-account key/value preferences (reader typography, translation prefs are
-- kept in dedicated structured tables below; generic prefs stay here).
CREATE TABLE IF NOT EXISTS account_settings (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    key        TEXT    NOT NULL,
    value      TEXT    NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, key)
);
