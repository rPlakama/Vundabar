-- Listen domain fixes from P0 deep-sweep:
-- 1. Narrow `listen_tracks_au` FTS trigger so playback stat updates never rebuild FTS5.
-- 2. Replace `idx_listen_albums_identity` unique index with non-unique index so
--    `album_artist_id REFERENCES listen_artists(id) ON DELETE SET NULL` cannot
--    fail with UNIQUE constraint errors when deleting an artist.
-- 3. Add per-account play history indexes for `frequent` / `play_count` / retention.

DROP TRIGGER IF EXISTS listen_tracks_au;
CREATE TRIGGER IF NOT EXISTS listen_tracks_au
AFTER UPDATE OF title, sort_title, artist_name, album_title, overview ON listen_tracks
BEGIN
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

DROP INDEX IF EXISTS idx_listen_albums_identity;
CREATE INDEX IF NOT EXISTS idx_listen_albums_identity
    ON listen_albums(library_id, sort_title, coalesce(album_artist_id, 0));

CREATE INDEX IF NOT EXISTS idx_listen_play_history_account_completed
    ON listen_play_history(account_id, track_id, completed, played_at DESC);
CREATE INDEX IF NOT EXISTS idx_listen_play_history_played_at
    ON listen_play_history(played_at);
