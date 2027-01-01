-- Vundabar library.db — per-language translation routing rules, job snapshots
-- and cache fingerprints.

CREATE TABLE IF NOT EXISTS translation_language_routes (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id         INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
    source_language    TEXT    NOT NULL DEFAULT '*',
    target_language    TEXT    NOT NULL,
    provider           TEXT    NOT NULL,
    endpoint           TEXT    NOT NULL DEFAULT '',
    model              TEXT    NOT NULL DEFAULT '',
    api_key_ciphertext BLOB,
    api_key_nonce      BLOB,
    key_version        INTEGER NOT NULL DEFAULT 2,
    enabled            INTEGER NOT NULL DEFAULT 1,
    updated_at         INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_translation_routes_server
    ON translation_language_routes(source_language, target_language)
    WHERE account_id IS NULL;

CREATE UNIQUE INDEX IF NOT EXISTS idx_translation_routes_account
    ON translation_language_routes(account_id, source_language, target_language)
    WHERE account_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_translation_routes_lookup
    ON translation_language_routes(account_id, target_language, enabled);

ALTER TABLE translation_jobs ADD COLUMN endpoint TEXT NOT NULL DEFAULT '';
ALTER TABLE translation_jobs ADD COLUMN config_fingerprint TEXT NOT NULL DEFAULT '';
ALTER TABLE translation_jobs ADD COLUMN route_source TEXT NOT NULL DEFAULT 'default';

ALTER TABLE translation_cache ADD COLUMN source_language TEXT NOT NULL DEFAULT '';
ALTER TABLE translation_cache ADD COLUMN model TEXT NOT NULL DEFAULT '';
ALTER TABLE translation_cache ADD COLUMN config_fingerprint TEXT NOT NULL DEFAULT '';
