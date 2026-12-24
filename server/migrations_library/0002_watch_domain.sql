-- Vundabar library.db — Watch domain schema (W2-S1).
-- Series/Seasons/Items, media files, streams, chapters, attachments, segmented
-- markers, progress, people/genres/studios/tags and FTS5 triggers.

CREATE TABLE IF NOT EXISTS watch_series (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id   INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    title        TEXT    NOT NULL,
    sort_title   TEXT    NOT NULL,
    year         INTEGER,
    overview     TEXT,
    rating       REAL,
    palette_seed INTEGER,
    added_at     INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    UNIQUE (library_id, sort_title)
);
CREATE INDEX IF NOT EXISTS idx_watch_series_library ON watch_series(library_id, sort_title);

CREATE TABLE IF NOT EXISTS watch_seasons (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    series_id     INTEGER NOT NULL REFERENCES watch_series(id) ON DELETE CASCADE,
    season_number INTEGER NOT NULL,
    title         TEXT    NOT NULL,
    overview      TEXT,
    UNIQUE (series_id, season_number)
);

CREATE TABLE IF NOT EXISTS watch_items (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id     INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    series_id      INTEGER REFERENCES watch_series(id) ON DELETE CASCADE,
    season_id      INTEGER REFERENCES watch_seasons(id) ON DELETE SET NULL,
    kind           TEXT    NOT NULL CHECK (kind IN ('film', 'episode', 'extra')),
    title          TEXT    NOT NULL,
    sort_title     TEXT    NOT NULL,
    year           INTEGER,
    season_number  INTEGER,
    episode_number INTEGER,
    overview       TEXT,
    duration_ms    INTEGER NOT NULL DEFAULT 0,
    rating         REAL,
    palette_seed   INTEGER,
    added_at       INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_watch_items_library ON watch_items(library_id, kind, sort_title);
CREATE INDEX IF NOT EXISTS idx_watch_items_series ON watch_items(series_id, season_number, episode_number);
CREATE INDEX IF NOT EXISTS idx_watch_items_library_year ON watch_items(library_id, year);
CREATE INDEX IF NOT EXISTS idx_watch_items_added ON watch_items(library_id, added_at DESC);
CREATE INDEX IF NOT EXISTS idx_watch_items_duration ON watch_items(library_id, duration_ms);

CREATE TABLE IF NOT EXISTS watch_media_files (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id     INTEGER NOT NULL REFERENCES watch_items(id) ON DELETE CASCADE,
    library_id  INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    fs_path     TEXT    NOT NULL UNIQUE,
    fs_inode    INTEGER NOT NULL DEFAULT 0,
    fs_size     INTEGER NOT NULL,
    fs_mtime_ns INTEGER NOT NULL,
    label       TEXT,
    container   TEXT    NOT NULL,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    width       INTEGER,
    height      INTEGER,
    video_codec TEXT,
    audio_codec TEXT,
    probed_at   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_watch_files_item ON watch_media_files(item_id);
CREATE INDEX IF NOT EXISTS idx_watch_files_library ON watch_media_files(library_id);

CREATE TABLE IF NOT EXISTS watch_streams (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    media_file_id INTEGER NOT NULL REFERENCES watch_media_files(id) ON DELETE CASCADE,
    stream_index  INTEGER NOT NULL,
    kind          TEXT    NOT NULL CHECK (kind IN ('video', 'audio', 'subtitle', 'attachment')),
    codec         TEXT    NOT NULL,
    profile       TEXT,
    language      TEXT,
    title         TEXT,
    width         INTEGER,
    height        INTEGER,
    channels      INTEGER,
    bitrate       INTEGER,
    level         INTEGER,
    is_default    INTEGER NOT NULL DEFAULT 0,
    is_forced     INTEGER NOT NULL DEFAULT 0,
    is_external   INTEGER NOT NULL DEFAULT 0,
    hdr_format    TEXT,
    ext_path      TEXT,
    UNIQUE (media_file_id, stream_index)
);
CREATE INDEX IF NOT EXISTS idx_watch_streams_file ON watch_streams(media_file_id, kind);

CREATE TABLE IF NOT EXISTS watch_chapters (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    media_file_id INTEGER NOT NULL REFERENCES watch_media_files(id) ON DELETE CASCADE,
    start_ms      INTEGER NOT NULL,
    end_ms        INTEGER,
    title         TEXT
);
CREATE INDEX IF NOT EXISTS idx_watch_chapters_file ON watch_chapters(media_file_id, start_ms);

CREATE TABLE IF NOT EXISTS watch_attachments (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    media_file_id    INTEGER NOT NULL REFERENCES watch_media_files(id) ON DELETE CASCADE,
    attachment_index INTEGER NOT NULL,
    stream_index     INTEGER NOT NULL,
    file_name        TEXT    NOT NULL,
    mime_type        TEXT    NOT NULL,
    UNIQUE (media_file_id, attachment_index)
);

CREATE TABLE IF NOT EXISTS watch_segments (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    media_file_id INTEGER NOT NULL REFERENCES watch_media_files(id) ON DELETE CASCADE,
    kind          TEXT    NOT NULL CHECK (kind IN ('intro', 'outro', 'recap', 'preview')),
    start_ms      INTEGER NOT NULL,
    end_ms        INTEGER NOT NULL,
    source        TEXT    NOT NULL DEFAULT 'auto',
    UNIQUE (media_file_id, kind, start_ms)
);
CREATE INDEX IF NOT EXISTS idx_watch_segments_file ON watch_segments(media_file_id, start_ms);

CREATE TABLE IF NOT EXISTS watch_progress (
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    item_id     INTEGER NOT NULL REFERENCES watch_items(id) ON DELETE CASCADE,
    position_ms INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    watched     INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (account_id, item_id)
);
CREATE INDEX IF NOT EXISTS idx_watch_progress_recent ON watch_progress(account_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS watch_genres (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS watch_item_genres (
    item_id  INTEGER NOT NULL REFERENCES watch_items(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES watch_genres(id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, genre_id)
);
CREATE INDEX IF NOT EXISTS idx_watch_item_genres_genre ON watch_item_genres(genre_id, item_id);

CREATE TABLE IF NOT EXISTS watch_tags (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS watch_item_tags (
    item_id INTEGER NOT NULL REFERENCES watch_items(id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES watch_tags(id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_watch_item_tags_tag ON watch_item_tags(tag_id, item_id);

CREATE TABLE IF NOT EXISTS watch_studios (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS watch_item_studios (
    item_id   INTEGER NOT NULL REFERENCES watch_items(id) ON DELETE CASCADE,
    studio_id INTEGER NOT NULL REFERENCES watch_studios(id) ON DELETE CASCADE,
    PRIMARY KEY (item_id, studio_id)
);
CREATE INDEX IF NOT EXISTS idx_watch_item_studios_studio ON watch_item_studios(studio_id, item_id);

CREATE TABLE IF NOT EXISTS watch_people (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS watch_item_people (
    id        INTEGER PRIMARY KEY AUTOINCREMENT,
    item_id   INTEGER NOT NULL REFERENCES watch_items(id) ON DELETE CASCADE,
    person_id INTEGER NOT NULL REFERENCES watch_people(id) ON DELETE CASCADE,
    role      TEXT    NOT NULL,
    character TEXT    NOT NULL DEFAULT '',
    ordering  INTEGER NOT NULL DEFAULT 0,
    UNIQUE (item_id, person_id, role, character)
);
CREATE INDEX IF NOT EXISTS idx_watch_item_people_person ON watch_item_people(person_id, item_id);
CREATE INDEX IF NOT EXISTS idx_watch_item_people_item ON watch_item_people(item_id, role, ordering);

-- FTS5 external-content index maintained by triggers (W2-S1 / W1-S3 fallback).
CREATE VIRTUAL TABLE IF NOT EXISTS watch_items_fts USING fts5(
    title,
    sort_title,
    overview,
    content='watch_items',
    content_rowid='id',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS watch_items_ai AFTER INSERT ON watch_items BEGIN
    INSERT INTO watch_items_fts(rowid, title, sort_title, overview)
    VALUES (new.id, new.title, new.sort_title, coalesce(new.overview, ''));
END;
CREATE TRIGGER IF NOT EXISTS watch_items_ad AFTER DELETE ON watch_items BEGIN
    INSERT INTO watch_items_fts(watch_items_fts, rowid, title, sort_title, overview)
    VALUES ('delete', old.id, old.title, old.sort_title, coalesce(old.overview, ''));
END;
CREATE TRIGGER IF NOT EXISTS watch_items_au AFTER UPDATE ON watch_items BEGIN
    INSERT INTO watch_items_fts(watch_items_fts, rowid, title, sort_title, overview)
    VALUES ('delete', old.id, old.title, old.sort_title, coalesce(old.overview, ''));
    INSERT INTO watch_items_fts(rowid, title, sort_title, overview)
    VALUES (new.id, new.title, new.sort_title, coalesce(new.overview, ''));
END;
