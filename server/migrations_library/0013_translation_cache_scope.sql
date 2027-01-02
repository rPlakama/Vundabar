-- Scope translation_cache by (work_id, chapter_idx, target_language, config_fingerprint, scope_account_id).
-- scope_account_id = 0 denotes shared server-default route translations;
-- non-zero values isolate custom per-account routes so users with different
-- providers/models/endpoints cannot thrash or poison each other's cache.

CREATE TABLE IF NOT EXISTS translation_cache_v2 (
    work_id            INTEGER NOT NULL REFERENCES read_works(id) ON DELETE CASCADE,
    chapter_idx        INTEGER NOT NULL,
    target_language    TEXT    NOT NULL,
    provider           TEXT    NOT NULL DEFAULT '',
    source_language    TEXT    NOT NULL DEFAULT '',
    model              TEXT    NOT NULL DEFAULT '',
    config_fingerprint TEXT    NOT NULL DEFAULT '',
    scope_account_id   INTEGER NOT NULL DEFAULT 0,
    content_hash       TEXT    NOT NULL,
    content_html       TEXT    NOT NULL,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL,
    PRIMARY KEY (work_id, chapter_idx, target_language, config_fingerprint, scope_account_id)
);

INSERT OR IGNORE INTO translation_cache_v2 (
    work_id, chapter_idx, target_language, provider, source_language, model,
    config_fingerprint, scope_account_id, content_hash, content_html, created_at, updated_at
)
SELECT
    work_id, chapter_idx, target_language, provider, source_language, model,
    config_fingerprint, 0, content_hash, content_html, created_at, updated_at
FROM translation_cache;

DROP TABLE translation_cache;
ALTER TABLE translation_cache_v2 RENAME TO translation_cache;

CREATE INDEX IF NOT EXISTS idx_translation_cache_lookup
    ON translation_cache(work_id, chapter_idx, target_language, scope_account_id, updated_at DESC);
