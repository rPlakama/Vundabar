-- Vundabar media.db — rebuildable caches (W0-S2): artwork, HCT palettes,
-- archive entry manifests, sanitized chapter cache, EPUB resources, trickplay
-- sprites, subtitle cache, rendered fixed-page cache. Content never holds
-- authoritative user state; it may be dropped and regenerated.

PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS artwork_cache (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    space        TEXT    NOT NULL CHECK (space IN ('watch', 'read')),
    entry_kind   TEXT    NOT NULL CHECK (entry_kind IN ('watch_item', 'watch_series', 'read_work', 'read_series')),
    entry_id     INTEGER NOT NULL,
    kind         TEXT    NOT NULL CHECK (kind IN ('poster', 'backdrop', 'logo', 'thumb', 'cover')),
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
CREATE INDEX IF NOT EXISTS idx_artwork_entry ON artwork_cache(entry_kind, entry_id);

CREATE TABLE IF NOT EXISTS palette_cache (
    space       TEXT    NOT NULL CHECK (space IN ('watch', 'read')),
    entry_kind  TEXT    NOT NULL CHECK (entry_kind IN ('watch_item', 'watch_series', 'read_work', 'read_series')),
    entry_id    INTEGER NOT NULL,
    seed_argb   INTEGER NOT NULL,
    source_hex  TEXT    NOT NULL,
    source_hash TEXT    NOT NULL DEFAULT '',
    scheme_json TEXT    NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (space, entry_kind, entry_id)
);

CREATE TABLE IF NOT EXISTS archive_entries (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    work_id         INTEGER NOT NULL,
    entry_name      TEXT    NOT NULL,
    entry_index     INTEGER NOT NULL,
    order_idx       INTEGER NOT NULL,
    size            INTEGER NOT NULL DEFAULT 0,
    compressed_size INTEGER,
    crc             INTEGER,
    is_dir          INTEGER NOT NULL DEFAULT 0,
    UNIQUE (work_id, entry_name)
);
CREATE INDEX IF NOT EXISTS idx_archive_entries_order ON archive_entries(work_id, order_idx);

CREATE TABLE IF NOT EXISTS chapter_cache (
    work_id      INTEGER NOT NULL,
    chapter_idx  INTEGER NOT NULL,
    title        TEXT    NOT NULL,
    content_html TEXT    NOT NULL,
    content_hash TEXT    NOT NULL,
    word_count   INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (work_id, chapter_idx)
);

CREATE TABLE IF NOT EXISTS epub_resources (
    work_id    INTEGER NOT NULL,
    href       TEXT    NOT NULL,
    mime_type  TEXT    NOT NULL,
    content    BLOB    NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (work_id, href)
);

CREATE TABLE IF NOT EXISTS trickplay_cache (
    media_file_id INTEGER PRIMARY KEY,
    interval_secs INTEGER NOT NULL,
    tile_width    INTEGER NOT NULL,
    tile_height   INTEGER NOT NULL,
    cols          INTEGER NOT NULL,
    rows          INTEGER NOT NULL,
    count         INTEGER NOT NULL,
    duration_ms   INTEGER NOT NULL,
    sprite_dir    TEXT    NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS subtitle_cache (
    media_file_id INTEGER NOT NULL,
    stream_index  INTEGER NOT NULL,
    codec         TEXT    NOT NULL,
    cache_path    TEXT    NOT NULL,
    format        TEXT    NOT NULL DEFAULT 'vtt',
    updated_at    INTEGER NOT NULL,
    PRIMARY KEY (media_file_id, stream_index)
);

CREATE TABLE IF NOT EXISTS page_cache (
    work_id    INTEGER NOT NULL,
    page_idx   INTEGER NOT NULL,
    cache_path TEXT    NOT NULL,
    mime_type  TEXT    NOT NULL,
    width      INTEGER,
    height     INTEGER,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (work_id, page_idx)
);
