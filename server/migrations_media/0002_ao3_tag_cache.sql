-- Persistent local AO3 tag cache (`media.db`, rebuildable cache).
-- Stores ONLY public AO3 tags (never sessions, credentials, or user data) and
-- short-TTL upstream query responses so autocomplete, live tag search, and
-- repeated tag-works browsing avoid redundant AO3 requests.

CREATE TABLE IF NOT EXISTS ao3_known_tags (
    id             INTEGER PRIMARY KEY,
    kind           TEXT    NOT NULL,
    name_lower     TEXT    NOT NULL,
    name           TEXT    NOT NULL,
    canonical      INTEGER NOT NULL DEFAULT 0,
    canonical_name TEXT,
    work_count     INTEGER,
    use_count      INTEGER NOT NULL DEFAULT 1,
    source         TEXT    NOT NULL DEFAULT 'observed',
    first_seen_at  INTEGER NOT NULL,
    last_seen_at   INTEGER NOT NULL,
    UNIQUE (kind, name_lower)
);

CREATE INDEX IF NOT EXISTS idx_ao3_known_tags_rank
    ON ao3_known_tags(kind, canonical DESC, work_count DESC, use_count DESC, name_lower ASC);

CREATE INDEX IF NOT EXISTS idx_ao3_known_tags_lower
    ON ao3_known_tags(name_lower);

CREATE VIRTUAL TABLE IF NOT EXISTS ao3_known_tags_fts USING fts5(
    name,
    content='ao3_known_tags',
    content_rowid='id',
    tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS ao3_known_tags_ai AFTER INSERT ON ao3_known_tags BEGIN
    INSERT INTO ao3_known_tags_fts(rowid, name) VALUES (new.id, new.name);
END;

CREATE TRIGGER IF NOT EXISTS ao3_known_tags_ad AFTER DELETE ON ao3_known_tags BEGIN
    INSERT INTO ao3_known_tags_fts(ao3_known_tags_fts, rowid, name)
    VALUES ('delete', old.id, old.name);
END;

CREATE TRIGGER IF NOT EXISTS ao3_known_tags_au AFTER UPDATE OF name ON ao3_known_tags
WHEN old.name IS NOT new.name BEGIN
    INSERT INTO ao3_known_tags_fts(ao3_known_tags_fts, rowid, name)
    VALUES ('delete', old.id, old.name);
    INSERT INTO ao3_known_tags_fts(rowid, name) VALUES (new.id, new.name);
END;

CREATE TABLE IF NOT EXISTS ao3_tag_query_cache (
    cache_key    TEXT    PRIMARY KEY,
    payload_json TEXT    NOT NULL,
    fetched_at   INTEGER NOT NULL,
    expires_at   INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_ao3_tag_query_cache_exp
    ON ao3_tag_query_cache(expires_at);
