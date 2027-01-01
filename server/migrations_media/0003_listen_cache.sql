-- Vundabar media.db — Listen mode rebuildable caches (Phase 0).
-- Widens `artwork_cache` and `palette_cache` CHECK constraints to allow
-- 'listen' space, 'listen_artist' / 'listen_album' / 'listen_track' entry
-- kinds, and 'artist' / 'banner' / 'discart' artwork kinds, and adds
-- `lyrics_cache` and `music_metadata_cache`.

-- 1. Rebuild `artwork_cache` (preserving all columns, constraints, and index).
CREATE TABLE artwork_cache_new (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    space        TEXT    NOT NULL CHECK (space IN ('watch', 'read', 'listen')),
    entry_kind   TEXT    NOT NULL CHECK (entry_kind IN ('watch_item', 'watch_series', 'read_work', 'read_series', 'listen_artist', 'listen_album', 'listen_track')),
    entry_id     INTEGER NOT NULL,
    kind         TEXT    NOT NULL CHECK (kind IN ('poster', 'backdrop', 'logo', 'thumb', 'cover', 'artist', 'banner', 'discart')),
    content_hash TEXT    NOT NULL,
    mime_type    TEXT    NOT NULL,
    width        INTEGER NOT NULL DEFAULT 0,
    height       INTEGER NOT NULL DEFAULT 0,
    palette_seed INTEGER,
    source_path  TEXT    NOT NULL DEFAULT '',
    cache_path   TEXT    NOT NULL DEFAULT '',
    updated_at   INTEGER NOT NULL,
    UNIQUE (space, entry_kind, entry_id, kind)
);
INSERT INTO artwork_cache_new (
    id, space, entry_kind, entry_id, kind, content_hash, mime_type,
    width, height, palette_seed, source_path, cache_path, updated_at
)
SELECT
    id, space, entry_kind, entry_id, kind, content_hash, mime_type,
    width, height, palette_seed, source_path, cache_path, updated_at
FROM artwork_cache;
DROP TABLE artwork_cache;
ALTER TABLE artwork_cache_new RENAME TO artwork_cache;
CREATE INDEX IF NOT EXISTS idx_artwork_entry ON artwork_cache(entry_kind, entry_id);

-- 2. Rebuild `palette_cache` (preserving all columns and PK).
CREATE TABLE palette_cache_new (
    space       TEXT    NOT NULL CHECK (space IN ('watch', 'read', 'listen')),
    entry_kind  TEXT    NOT NULL CHECK (entry_kind IN ('watch_item', 'watch_series', 'read_work', 'read_series', 'listen_artist', 'listen_album', 'listen_track')),
    entry_id    INTEGER NOT NULL,
    seed_argb   INTEGER NOT NULL,
    source_hex  TEXT    NOT NULL,
    source_hash TEXT    NOT NULL DEFAULT '',
    scheme_json TEXT    NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (space, entry_kind, entry_id)
);
INSERT INTO palette_cache_new (
    space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at
)
SELECT
    space, entry_kind, entry_id, seed_argb, source_hex, source_hash, scheme_json, updated_at
FROM palette_cache;
DROP TABLE palette_cache;
ALTER TABLE palette_cache_new RENAME TO palette_cache;

-- 3. Lyrics cache (rebuildable; keyed by track + source).
CREATE TABLE IF NOT EXISTS lyrics_cache (
    track_id   INTEGER NOT NULL,
    source     TEXT    NOT NULL,
    synced_lrc TEXT,
    plain_text TEXT,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (track_id, source)
);
CREATE INDEX IF NOT EXISTS idx_lyrics_cache_updated ON lyrics_cache(updated_at DESC);

-- 4. External music metadata response cache (short/long TTL JSON payloads).
CREATE TABLE IF NOT EXISTS music_metadata_cache (
    provider     TEXT    NOT NULL,
    lookup_key   TEXT    NOT NULL,
    payload_json TEXT    NOT NULL,
    status       TEXT    NOT NULL,
    fetched_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL,
    PRIMARY KEY (provider, lookup_key)
);
CREATE INDEX IF NOT EXISTS idx_music_metadata_cache_exp
    ON music_metadata_cache(expires_at);
