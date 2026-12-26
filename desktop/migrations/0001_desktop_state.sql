-- Vundabar Desktop Linux local-first SQLite schema (WAL mode).
-- Stores server connection profile, cached Watch/Read home snapshots for
-- offline startup/resilience, and a two-tier local artifact ledger
-- (`permanent` explicit downloads vs. purgeable `cache` tier).

CREATE TABLE IF NOT EXISTS server_profile (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    server_url TEXT NOT NULL,
    auth_mode TEXT NOT NULL DEFAULT 'none',
    credential TEXT NOT NULL DEFAULT '',
    username TEXT NOT NULL DEFAULT '',
    active_space TEXT NOT NULL DEFAULT 'watch',
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS snapshot_cache (
    cache_key TEXT PRIMARY KEY,
    payload_json TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS offline_artifacts (
    artifact_key TEXT PRIMARY KEY,
    space TEXT NOT NULL CHECK (space IN ('watch', 'read')),
    tier TEXT NOT NULL CHECK (tier IN ('permanent', 'cache')),
    local_path TEXT NOT NULL,
    byte_size INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_offline_artifacts_tier_updated
    ON offline_artifacts (tier, updated_at);
