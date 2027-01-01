-- Vundabar library.db — Listen domain schema (Phase 0).
-- Widens space/kind CHECK constraints on `libraries`, `collections` and `likes`
-- to include 'listen' / 'music', and creates core Listen catalog, taxonomy,
-- progress, history and FTS5 tables.
--
-- Note: SQLite ignores `PRAGMA foreign_keys = OFF;` inside an active
-- transaction. `db::run_migrations` detects that pragma and toggles it on the
-- acquired connection before `BEGIN IMMEDIATE`, then runs `PRAGMA
-- foreign_key_check` before `COMMIT`. The pragmas are also kept here so the
-- migration works standalone via the `sqlite3` CLI.

PRAGMA foreign_keys = OFF;
PRAGMA legacy_alter_table = ON;

-- 1. Rebuild `libraries` (preserving all columns, constraints, and index).
CREATE TABLE libraries_new (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    name         TEXT    NOT NULL UNIQUE COLLATE NOCASE,
    space        TEXT    NOT NULL CHECK (space IN ('watch', 'read', 'listen')),
    kind         TEXT    NOT NULL CHECK (kind IN ('films', 'series', 'anime', 'manga', 'novels', 'books', 'music')),
    root_path    TEXT    NOT NULL UNIQUE,
    options_json TEXT    NOT NULL DEFAULT '{}',
    declarative  INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL
);
INSERT INTO libraries_new (id, name, space, kind, root_path, options_json, declarative, created_at)
SELECT id, name, space, kind, root_path, options_json, declarative, created_at
FROM libraries;
DROP TABLE libraries;
ALTER TABLE libraries_new RENAME TO libraries;
CREATE INDEX IF NOT EXISTS idx_libraries_space ON libraries(space, kind);

-- 2. Rebuild `collections` (preserving all columns and UNIQUE constraint).
CREATE TABLE collections_new (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    space      TEXT    NOT NULL CHECK (space IN ('watch', 'read', 'listen')),
    name       TEXT    NOT NULL COLLATE NOCASE,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (account_id, space, name)
);
INSERT INTO collections_new (id, account_id, space, name, created_at, updated_at)
SELECT id, account_id, space, name, created_at, updated_at
FROM collections;
DROP TABLE collections;
ALTER TABLE collections_new RENAME TO collections;

-- 3. Rebuild `likes` (preserving all columns, PK, and index).
CREATE TABLE likes_new (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    space      TEXT    NOT NULL CHECK (space IN ('watch', 'read', 'listen')),
    entry_id   INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, space, entry_id)
);
INSERT INTO likes_new (account_id, space, entry_id, created_at)
SELECT account_id, space, entry_id, created_at
FROM likes;
DROP TABLE likes;
ALTER TABLE likes_new RENAME TO likes;
CREATE INDEX IF NOT EXISTS idx_likes_recent ON likes(account_id, space, created_at DESC);

PRAGMA legacy_alter_table = OFF;
PRAGMA foreign_keys = ON;

-- 4. Listen catalog tables.
CREATE TABLE IF NOT EXISTS listen_artists (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id     INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    name           TEXT    NOT NULL,
    sort_name      TEXT    NOT NULL,
    mb_artist_id   TEXT,
    disambiguation TEXT,
    bio            TEXT,
    palette_seed   INTEGER,
    added_at       INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    UNIQUE (library_id, sort_name)
);
CREATE INDEX IF NOT EXISTS idx_listen_artists_library ON listen_artists(library_id, sort_name);
CREATE INDEX IF NOT EXISTS idx_listen_artists_mb
    ON listen_artists(mb_artist_id) WHERE mb_artist_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS listen_albums (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id          INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    album_artist_id     INTEGER REFERENCES listen_artists(id) ON DELETE SET NULL,
    title               TEXT    NOT NULL,
    sort_title          TEXT    NOT NULL,
    year                INTEGER,
    release_date        TEXT,
    release_type        TEXT,
    disc_count          INTEGER NOT NULL DEFAULT 1,
    track_count         INTEGER NOT NULL DEFAULT 0,
    duration_ms         INTEGER NOT NULL DEFAULT 0,
    mb_release_id       TEXT,
    mb_release_group_id TEXT,
    label               TEXT,
    catalog_number      TEXT,
    overview            TEXT,
    palette_seed        INTEGER,
    added_at            INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_listen_albums_identity
    ON listen_albums(library_id, sort_title, coalesce(album_artist_id, 0));
CREATE INDEX IF NOT EXISTS idx_listen_albums_library ON listen_albums(library_id, sort_title);
CREATE INDEX IF NOT EXISTS idx_listen_albums_artist ON listen_albums(album_artist_id, year, sort_title);
CREATE INDEX IF NOT EXISTS idx_listen_albums_added ON listen_albums(library_id, added_at DESC);
CREATE INDEX IF NOT EXISTS idx_listen_albums_mb
    ON listen_albums(mb_release_id) WHERE mb_release_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS listen_tracks (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id        INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    album_id          INTEGER REFERENCES listen_albums(id) ON DELETE SET NULL,
    artist_id         INTEGER REFERENCES listen_artists(id) ON DELETE SET NULL,
    title             TEXT    NOT NULL,
    sort_title        TEXT    NOT NULL,
    artist_name       TEXT,
    album_artist_name TEXT,
    album_title       TEXT,
    disc_no           INTEGER NOT NULL DEFAULT 1,
    track_no          INTEGER,
    year              INTEGER,
    duration_ms       INTEGER NOT NULL DEFAULT 0,
    isrc              TEXT,
    mb_recording_id   TEXT,
    mb_release_id     TEXT,
    overview          TEXT,
    play_count        INTEGER NOT NULL DEFAULT 0,
    last_played_at    INTEGER,
    palette_seed      INTEGER,
    added_at          INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_listen_tracks_library ON listen_tracks(library_id, sort_title);
CREATE INDEX IF NOT EXISTS idx_listen_tracks_album ON listen_tracks(album_id, disc_no, track_no);
CREATE INDEX IF NOT EXISTS idx_listen_tracks_artist ON listen_tracks(artist_id, sort_title);
CREATE INDEX IF NOT EXISTS idx_listen_tracks_added ON listen_tracks(library_id, added_at DESC);
CREATE INDEX IF NOT EXISTS idx_listen_tracks_mb
    ON listen_tracks(mb_recording_id) WHERE mb_recording_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_listen_tracks_isrc
    ON listen_tracks(isrc) WHERE isrc IS NOT NULL;

CREATE TABLE IF NOT EXISTS listen_audio_files (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    track_id            INTEGER NOT NULL REFERENCES listen_tracks(id) ON DELETE CASCADE,
    library_id          INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    fs_path             TEXT    NOT NULL UNIQUE,
    fs_inode            INTEGER NOT NULL DEFAULT 0,
    fs_size             INTEGER NOT NULL,
    fs_mtime_ns         INTEGER NOT NULL,
    container           TEXT    NOT NULL,
    codec               TEXT    NOT NULL,
    sample_rate         INTEGER,
    channels            INTEGER,
    bits_per_sample     INTEGER,
    bit_rate            INTEGER,
    duration_ms         INTEGER NOT NULL DEFAULT 0,
    is_lossless         INTEGER NOT NULL DEFAULT 0,
    replaygain_track_db REAL,
    replaygain_album_db REAL,
    has_embedded_cover  INTEGER NOT NULL DEFAULT 0,
    cover_offset        INTEGER,
    cover_len           INTEGER,
    probe_version       INTEGER NOT NULL DEFAULT 0,
    probed_at           INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_listen_files_track ON listen_audio_files(track_id);
CREATE INDEX IF NOT EXISTS idx_listen_files_library ON listen_audio_files(library_id);

-- 5. Listen taxonomy tables.
CREATE TABLE IF NOT EXISTS listen_genres (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS listen_track_genres (
    track_id INTEGER NOT NULL REFERENCES listen_tracks(id) ON DELETE CASCADE,
    genre_id INTEGER NOT NULL REFERENCES listen_genres(id) ON DELETE CASCADE,
    PRIMARY KEY (track_id, genre_id)
);
CREATE INDEX IF NOT EXISTS idx_listen_track_genres_genre ON listen_track_genres(genre_id, track_id);

CREATE TABLE IF NOT EXISTS listen_tags (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS listen_track_tags (
    track_id INTEGER NOT NULL REFERENCES listen_tracks(id) ON DELETE CASCADE,
    tag_id   INTEGER NOT NULL REFERENCES listen_tags(id) ON DELETE CASCADE,
    PRIMARY KEY (track_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_listen_track_tags_tag ON listen_track_tags(tag_id, track_id);

-- 6. Listen user state (progress + play history).
CREATE TABLE IF NOT EXISTS listen_progress (
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    track_id    INTEGER NOT NULL REFERENCES listen_tracks(id) ON DELETE CASCADE,
    position_ms INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    completed   INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (account_id, track_id)
);
CREATE INDEX IF NOT EXISTS idx_listen_progress_recent ON listen_progress(account_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS listen_play_history (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    track_id    INTEGER NOT NULL REFERENCES listen_tracks(id) ON DELETE CASCADE,
    played_at   INTEGER NOT NULL,
    position_ms INTEGER NOT NULL DEFAULT 0,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    completed   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_listen_history_account ON listen_play_history(account_id, played_at DESC);
CREATE INDEX IF NOT EXISTS idx_listen_history_track ON listen_play_history(track_id, played_at DESC);

-- 7. FTS5 external-content index maintained by triggers.
CREATE VIRTUAL TABLE IF NOT EXISTS listen_tracks_fts USING fts5(
    title,
    sort_title,
    artist_name,
    album_title,
    overview,
    content='listen_tracks',
    content_rowid='id',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS listen_tracks_ai AFTER INSERT ON listen_tracks BEGIN
    INSERT INTO listen_tracks_fts(rowid, title, sort_title, artist_name, album_title, overview)
    VALUES (
        new.id,
        new.title,
        new.sort_title,
        coalesce(new.artist_name, ''),
        coalesce(new.album_title, ''),
        coalesce(new.overview, '')
    );
END;
CREATE TRIGGER IF NOT EXISTS listen_tracks_ad AFTER DELETE ON listen_tracks BEGIN
    INSERT INTO listen_tracks_fts(listen_tracks_fts, rowid, title, sort_title, artist_name, album_title, overview)
    VALUES (
        'delete',
        old.id,
        old.title,
        old.sort_title,
        coalesce(old.artist_name, ''),
        coalesce(old.album_title, ''),
        coalesce(old.overview, '')
    );
END;
CREATE TRIGGER IF NOT EXISTS listen_tracks_au AFTER UPDATE ON listen_tracks BEGIN
    INSERT INTO listen_tracks_fts(listen_tracks_fts, rowid, title, sort_title, artist_name, album_title, overview)
    VALUES (
        'delete',
        old.id,
        old.title,
        old.sort_title,
        coalesce(old.artist_name, ''),
        coalesce(old.album_title, ''),
        coalesce(old.overview, '')
    );
    INSERT INTO listen_tracks_fts(rowid, title, sort_title, artist_name, album_title, overview)
    VALUES (
        new.id,
        new.title,
        new.sort_title,
        coalesce(new.artist_name, ''),
        coalesce(new.album_title, ''),
        coalesce(new.overview, '')
    );
END;
