-- Vundabar library.db — Read domain schema (W3-S1).
-- Series/Works/Authors/Tags, content-anchored progress, bookmarks,
-- annotations, encrypted AO3 sessions, translation jobs/cache/audit and
-- manual metadata review queue. Chapter *content* lives in media.db
-- (chapter_cache); read_chapters keeps the lightweight index for listing.

CREATE TABLE IF NOT EXISTS read_series (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id   INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    title        TEXT    NOT NULL,
    sort_title   TEXT    NOT NULL,
    year         INTEGER,
    overview     TEXT,
    palette_seed INTEGER,
    added_at     INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    UNIQUE (library_id, sort_title)
);
CREATE INDEX IF NOT EXISTS idx_read_series_library ON read_series(library_id, sort_title);

CREATE TABLE IF NOT EXISTS read_works (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id    INTEGER REFERENCES libraries(id) ON DELETE CASCADE,
    series_id     INTEGER REFERENCES read_series(id) ON DELETE SET NULL,
    kind          TEXT    NOT NULL CHECK (kind IN ('manga', 'comic', 'novel', 'book', 'ao3')),
    format        TEXT    NOT NULL CHECK (format IN ('cbz', 'cbr', 'cb7', 'pdf', 'djvu', 'epub', 'fb2', 'mobi', 'html', 'txt', 'docx', 'rtf', 'ao3')),
    title         TEXT    NOT NULL,
    sort_title    TEXT    NOT NULL,
    author        TEXT,
    year          INTEGER,
    overview      TEXT,
    language      TEXT,
    page_count    INTEGER NOT NULL DEFAULT 0,
    chapter_count INTEGER NOT NULL DEFAULT 0,
    word_count    INTEGER NOT NULL DEFAULT 0,
    palette_seed  INTEGER,
    cover_rel     TEXT,
    fs_path       TEXT,
    fs_size       INTEGER NOT NULL DEFAULT 0,
    fs_mtime_ns   INTEGER NOT NULL DEFAULT 0,
    source        TEXT    NOT NULL DEFAULT 'local' CHECK (source IN ('local', 'ao3')),
    external_id   TEXT,
    metadata_json TEXT,
    added_at      INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_read_works_fs
    ON read_works(library_id, fs_path) WHERE fs_path IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_read_works_library ON read_works(library_id, sort_title);
CREATE INDEX IF NOT EXISTS idx_read_works_series ON read_works(series_id, sort_title);
CREATE INDEX IF NOT EXISTS idx_read_works_added ON read_works(library_id, added_at DESC);
CREATE INDEX IF NOT EXISTS idx_read_works_source ON read_works(source, updated_at DESC);
CREATE INDEX IF NOT EXISTS idx_read_works_external ON read_works(external_id) WHERE external_id IS NOT NULL;

CREATE TABLE IF NOT EXISTS read_chapters (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    work_id    INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    chapter_idx INTEGER NOT NULL,
    title      TEXT    NOT NULL,
    word_count INTEGER NOT NULL DEFAULT 0,
    UNIQUE (work_id, chapter_idx)
);

CREATE TABLE IF NOT EXISTS read_authors (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS read_work_authors (
    work_id   INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    author_id INTEGER NOT NULL REFERENCES read_authors(id) ON DELETE CASCADE,
    role      TEXT    NOT NULL DEFAULT 'author',
    PRIMARY KEY (work_id, author_id, role)
);
CREATE INDEX IF NOT EXISTS idx_read_work_authors_author ON read_work_authors(author_id, work_id);

CREATE TABLE IF NOT EXISTS read_tags (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS read_work_tags (
    work_id INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    tag_id  INTEGER NOT NULL REFERENCES read_tags(id) ON DELETE CASCADE,
    PRIMARY KEY (work_id, tag_id)
);
CREATE INDEX IF NOT EXISTS idx_read_work_tags_tag ON read_work_tags(tag_id, work_id);

CREATE TABLE IF NOT EXISTS read_progress (
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    work_id     INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    chapter_idx INTEGER NOT NULL DEFAULT 0,
    block_idx   INTEGER NOT NULL DEFAULT 0,
    char_offset INTEGER NOT NULL DEFAULT 0,
    pct         REAL    NOT NULL DEFAULT 0,
    page_idx    INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (account_id, work_id)
);
CREATE INDEX IF NOT EXISTS idx_read_progress_recent ON read_progress(account_id, updated_at DESC);

CREATE TABLE IF NOT EXISTS read_bookmarks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    work_id     INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    chapter_idx INTEGER NOT NULL DEFAULT 0,
    block_idx   INTEGER NOT NULL DEFAULT 0,
    char_offset INTEGER NOT NULL DEFAULT 0,
    pct         REAL    NOT NULL DEFAULT 0,
    label       TEXT    NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_read_bookmarks_work ON read_bookmarks(account_id, work_id, created_at DESC);

CREATE TABLE IF NOT EXISTS read_annotations (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    work_id     INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    chapter_idx INTEGER NOT NULL DEFAULT 0,
    start_block INTEGER NOT NULL DEFAULT 0,
    start_char  INTEGER NOT NULL DEFAULT 0,
    end_block   INTEGER NOT NULL DEFAULT 0,
    end_char    INTEGER NOT NULL DEFAULT 0,
    quote       TEXT    NOT NULL DEFAULT '',
    note        TEXT    NOT NULL DEFAULT '',
    color       TEXT    NOT NULL DEFAULT 'primary',
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_read_annotations_work ON read_annotations(account_id, work_id, chapter_idx, start_block);

-- Encrypted AO3 session store: AES-256-GCM ciphertext + nonce; key material
-- lives in the data dir (0600, never in the DB).
CREATE TABLE IF NOT EXISTS ao3_sessions (
    account_id    INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    ciphertext    BLOB    NOT NULL,
    nonce         BLOB    NOT NULL,
    key_version   INTEGER NOT NULL DEFAULT 1,
    username      TEXT,
    authenticated INTEGER NOT NULL DEFAULT 0,
    updated_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS translation_jobs (
    id              TEXT    PRIMARY KEY NOT NULL,
    account_id      INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    work_id         INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    chapter_idx     INTEGER,
    source_language TEXT    NOT NULL,
    target_language TEXT    NOT NULL,
    provider        TEXT    NOT NULL,
    model           TEXT    NOT NULL DEFAULT '',
    status          TEXT    NOT NULL CHECK (status IN ('queued', 'running', 'completed', 'failed', 'cancelled')),
    progress        INTEGER NOT NULL DEFAULT 0,
    total           INTEGER NOT NULL DEFAULT 0,
    error           TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_translation_jobs_account ON translation_jobs(account_id, created_at DESC);

CREATE TABLE IF NOT EXISTS translation_cache (
    work_id         INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    chapter_idx     INTEGER NOT NULL,
    target_language TEXT    NOT NULL,
    provider        TEXT    NOT NULL DEFAULT '',
    content_hash    TEXT    NOT NULL,
    content_html    TEXT    NOT NULL,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    PRIMARY KEY (work_id, chapter_idx, target_language)
);

CREATE TABLE IF NOT EXISTS translation_audit (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id      INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    work_id         INTEGER REFERENCES read_works(id) ON DELETE SET NULL,
    chapter_idx     INTEGER,
    provider        TEXT    NOT NULL,
    target_language TEXT    NOT NULL,
    chars           INTEGER NOT NULL DEFAULT 0,
    cached          INTEGER NOT NULL DEFAULT 0,
    status          TEXT    NOT NULL DEFAULT 'ok',
    created_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_translation_audit_created ON translation_audit(created_at DESC);

CREATE TABLE IF NOT EXISTS translation_prefs (
    account_id       INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    provider         TEXT    NOT NULL DEFAULT 'libre_translate',
    source_language  TEXT    NOT NULL DEFAULT 'auto',
    target_language  TEXT    NOT NULL DEFAULT 'en',
    model            TEXT    NOT NULL DEFAULT '',
    endpoint         TEXT    NOT NULL DEFAULT '',
    api_key_ciphertext BLOB,
    api_key_nonce    BLOB,
    updated_at       INTEGER NOT NULL
);

-- Manual Identify / auto-match review queue (W3-S6).
CREATE TABLE IF NOT EXISTS metadata_review_queue (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    work_id      INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    provider     TEXT    NOT NULL,
    provider_id  TEXT    NOT NULL,
    candidate_json TEXT  NOT NULL,
    status       TEXT    NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'approved', 'rejected')),
    created_at   INTEGER NOT NULL,
    reviewed_at  INTEGER
);
CREATE INDEX IF NOT EXISTS idx_metadata_review_status ON metadata_review_queue(status, created_at DESC);

-- FTS5 external-content index maintained by triggers (W1-S3 fallback).
CREATE VIRTUAL TABLE IF NOT EXISTS read_works_fts USING fts5(
    title,
    sort_title,
    author,
    overview,
    content='read_works',
    content_rowid='id',
    tokenize='unicode61 remove_diacritics 2'
);

CREATE TRIGGER IF NOT EXISTS read_works_ai AFTER INSERT ON read_works BEGIN
    INSERT INTO read_works_fts(rowid, title, sort_title, author, overview)
    VALUES (new.id, new.title, new.sort_title, coalesce(new.author, ''), coalesce(new.overview, ''));
END;
CREATE TRIGGER IF NOT EXISTS read_works_ad AFTER DELETE ON read_works BEGIN
    INSERT INTO read_works_fts(read_works_fts, rowid, title, sort_title, author, overview)
    VALUES ('delete', old.id, old.title, old.sort_title, coalesce(old.author, ''), coalesce(old.overview, ''));
END;
CREATE TRIGGER IF NOT EXISTS read_works_au AFTER UPDATE ON read_works BEGIN
    INSERT INTO read_works_fts(read_works_fts, rowid, title, sort_title, author, overview)
    VALUES ('delete', old.id, old.title, old.sort_title, coalesce(old.author, ''), coalesce(old.overview, ''));
    INSERT INTO read_works_fts(rowid, title, sort_title, author, overview)
    VALUES (new.id, new.title, new.sort_title, coalesce(new.author, ''), coalesce(new.overview, ''));
END;
