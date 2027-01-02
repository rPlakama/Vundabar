-- Vundabar library.db — per-account album favorites for Listen.
-- Track favorites live in `likes` (space = 'listen', entry_id = track_id).
-- Keeping album favorites in their own table prevents album_id / track_id
-- primary-key collisions inside `likes`.

CREATE TABLE IF NOT EXISTS listen_album_likes (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    album_id   INTEGER NOT NULL REFERENCES listen_albums(id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, album_id)
);
CREATE INDEX IF NOT EXISTS idx_listen_album_likes_recent
    ON listen_album_likes(account_id, created_at DESC);
