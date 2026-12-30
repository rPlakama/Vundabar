-- Hot-path indexes for Watch direct play and media lookup.
-- Note: watch_streams(media_file_id, stream_index) is already covered by the
-- UNIQUE (media_file_id, stream_index) constraint index in 0002_watch_domain.sql.

CREATE INDEX IF NOT EXISTS idx_watch_files_item_id ON watch_media_files(item_id, id);
