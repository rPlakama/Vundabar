-- Watch media technical metadata for TrueHD/DTS + HDR10/HDR10+/Dolby Vision
-- Direct Play & Direct Stream capability negotiation, plus probe_version for
-- automatic incremental backfill of existing libraries.

ALTER TABLE watch_media_files ADD COLUMN probe_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE watch_media_files ADD COLUMN bit_rate INTEGER;

ALTER TABLE watch_streams ADD COLUMN color_primaries TEXT;
ALTER TABLE watch_streams ADD COLUMN color_transfer TEXT;
ALTER TABLE watch_streams ADD COLUMN color_space TEXT;
ALTER TABLE watch_streams ADD COLUMN color_range TEXT;
ALTER TABLE watch_streams ADD COLUMN pix_fmt TEXT;
ALTER TABLE watch_streams ADD COLUMN bit_depth INTEGER;
ALTER TABLE watch_streams ADD COLUMN dv_profile INTEGER;
ALTER TABLE watch_streams ADD COLUMN dv_level INTEGER;
ALTER TABLE watch_streams ADD COLUMN dv_bl_compat_id INTEGER;
ALTER TABLE watch_streams ADD COLUMN dv_rpu_present INTEGER;
ALTER TABLE watch_streams ADD COLUMN dv_el_present INTEGER;
ALTER TABLE watch_streams ADD COLUMN dv_bl_present INTEGER;
ALTER TABLE watch_streams ADD COLUMN hdr_max_cll INTEGER;
ALTER TABLE watch_streams ADD COLUMN hdr_max_fall INTEGER;
ALTER TABLE watch_streams ADD COLUMN frame_rate TEXT;
ALTER TABLE watch_streams ADD COLUMN channel_layout TEXT;
ALTER TABLE watch_streams ADD COLUMN sample_rate INTEGER;
ALTER TABLE watch_streams ADD COLUMN audio_bit_depth INTEGER;
ALTER TABLE watch_streams ADD COLUMN audio_profile TEXT;
ALTER TABLE watch_streams ADD COLUMN spatial_format TEXT;
ALTER TABLE watch_streams ADD COLUMN is_lossless INTEGER;
