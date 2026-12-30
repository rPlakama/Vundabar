package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class WatchItemKind(val wire: String) {
    @SerialName("film")
    Film("film"),

    @SerialName("episode")
    Episode("episode"),

    @SerialName("extra")
    Extra("extra"),
}

/** Playback position for one account/item pair. */
@Serializable
data class WatchProgressDto(
    @SerialName("position_ms")
    val positionMs: Long = 0,
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    val watched: Boolean = false,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
)

/** Body for `POST /api/v1/watch/items/{id}/progress`. */
@Serializable
data class WatchProgressUpdate(
    @SerialName("position_ms")
    val positionMs: Long,
    @SerialName("duration_ms")
    val durationMs: Long? = null,
    val watched: Boolean? = null,
    @SerialName("client_updated_at")
    val clientUpdatedAt: Long? = null,
    @SerialName("force_reset")
    val forceReset: Boolean? = null,
)

/** Compact item card used by shelves, grids, search and lists. */
@Serializable
data class WatchItemCard(
    val id: Long,
    @SerialName("library_id")
    val libraryId: Long = 0,
    @SerialName("series_id")
    val seriesId: Long? = null,
    val kind: WatchItemKind = WatchItemKind.Film,
    val title: String = "",
    val subtitle: String? = null,
    val year: Int? = null,
    @SerialName("season_number")
    val seasonNumber: Int? = null,
    @SerialName("episode_number")
    val episodeNumber: Int? = null,
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    val overview: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    @SerialName("poster_url")
    val posterUrl: String? = null,
    @SerialName("backdrop_url")
    val backdropUrl: String? = null,
    @SerialName("added_at")
    val addedAt: Long = 0,
    val progress: WatchProgressDto? = null,
    val favorite: Boolean = false,
    @SerialName("progress_pct")
    val progressPct: Double = 0.0,
) {
    /** `S01E02` style label for series episodes. */
    val episodeLabel: String?
        get() = if (kind == WatchItemKind.Episode && seasonNumber != null && episodeNumber != null) {
            "S%02dE%02d".format(seasonNumber, episodeNumber)
        } else {
            null
        }

    val isEpisode: Boolean get() = kind == WatchItemKind.Episode
}

@Serializable
data class WatchSeriesSummary(
    val id: Long,
    @SerialName("library_id")
    val libraryId: Long = 0,
    val title: String = "",
    @SerialName("sort_title")
    val sortTitle: String = "",
    val year: Int? = null,
    val overview: String? = null,
    val rating: Float? = null,
    @SerialName("poster_url")
    val posterUrl: String? = null,
    @SerialName("backdrop_url")
    val backdropUrl: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    @SerialName("season_count")
    val seasonCount: Long = 0,
    @SerialName("episode_count")
    val episodeCount: Long = 0,
    @SerialName("added_at")
    val addedAt: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
)

@Serializable
data class WatchSeasonSummary(
    val id: Long,
    @SerialName("series_id")
    val seriesId: Long = 0,
    @SerialName("season_number")
    val seasonNumber: Int = 1,
    val title: String = "",
    val overview: String? = null,
    @SerialName("poster_url")
    val posterUrl: String? = null,
)

@Serializable
data class PersonCredit(
    val name: String = "",
    val role: String = "",
    val character: String? = null,
    val ordering: Long = 0,
)

@Serializable
data class WatchStreamDto(
    val index: Int = 0,
    val kind: String = "",
    val codec: String = "",
    val profile: String? = null,
    val language: String? = null,
    val title: String? = null,
    val width: Int? = null,
    val height: Int? = null,
    val channels: Int? = null,
    val bitrate: Long? = null,
    val level: Int? = null,
    @SerialName("is_default")
    val isDefault: Boolean = false,
    @SerialName("is_forced")
    val isForced: Boolean = false,
    @SerialName("is_external")
    val isExternal: Boolean = false,
    @SerialName("hdr_format")
    val hdrFormat: String? = null,
    @SerialName("hdr_kind")
    val hdrKind: String? = null,
    @SerialName("dv_profile")
    val dvProfile: Int? = null,
    @SerialName("dv_level")
    val dvLevel: Int? = null,
    @SerialName("dv_bl_compat_id")
    val dvBlCompatId: Int? = null,
    @SerialName("color_primaries")
    val colorPrimaries: String? = null,
    @SerialName("color_transfer")
    val colorTransfer: String? = null,
    @SerialName("color_space")
    val colorSpace: String? = null,
    @SerialName("bit_depth")
    val bitDepth: Int? = null,
    @SerialName("frame_rate")
    val frameRate: String? = null,
    @SerialName("channel_layout")
    val channelLayout: String? = null,
    @SerialName("sample_rate")
    val sampleRate: Int? = null,
    @SerialName("audio_profile")
    val audioProfile: String? = null,
    @SerialName("spatial_format")
    val spatialFormat: String? = null,
    @SerialName("is_lossless")
    val isLossless: Boolean? = null,
) {
    /** Human label for the track picker (`English · TrueHD Atmos · 7.1`). */
    val displayLabel: String
        get() = buildList {
            add(language?.takeIf { it.isNotBlank() } ?: "Undetermined")
            title?.takeIf { it.isNotBlank() }?.let(::add)
            val codecTag = when (audioProfile) {
                "truehd_atmos" -> "TrueHD Atmos"
                "dts_x" -> "DTS:X"
                "dts_hd_ma" -> "DTS-HD MA"
                "dts_hd_hra" -> "DTS-HD HRA"
                "eac3_joc" -> "DD+ Atmos"
                else -> codec.uppercase()
            }
            add(codecTag)
            if (kind == "audio") {
                val layout = channelLayout?.takeIf { it.isNotBlank() }
                    ?: when (channels) {
                        1 -> "Mono"
                        2 -> "Stereo"
                        6 -> "5.1"
                        8 -> "7.1"
                        else -> channels?.takeIf { it > 0 }?.let { "${it}ch" }
                    }
                if (layout != null) add(layout)
            }
            if (kind == "subtitle" && isForced) add("Forced")
            if (isDefault) add("Default")
        }.joinToString(" · ")
}

@Serializable
data class WatchChapterDto(
    @SerialName("start_ms")
    val startMs: Long = 0,
    @SerialName("end_ms")
    val endMs: Long? = null,
    val title: String? = null,
) {
    val label: String get() = title?.takeIf { it.isNotBlank() } ?: "Chapter"
}

@Serializable
data class WatchSegmentDto(
    val kind: String = "",
    @SerialName("start_ms")
    val startMs: Long = 0,
    @SerialName("end_ms")
    val endMs: Long = 0,
    val source: String = "",
)

@Serializable
data class WatchMediaFileDto(
    val id: Long,
    val container: String = "",
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    val width: Int? = null,
    val height: Int? = null,
    @SerialName("video_codec")
    val videoCodec: String? = null,
    @SerialName("audio_codec")
    val audioCodec: String? = null,
    @SerialName("size_bytes")
    val sizeBytes: Long = 0,
    val label: String? = null,
)

@Serializable
data class WatchItemDetail(
    val item: WatchItemCard,
    val overview: String? = null,
    val rating: Float? = null,
    val genres: List<String> = emptyList(),
    val tags: List<String> = emptyList(),
    val studios: List<String> = emptyList(),
    val people: List<PersonCredit> = emptyList(),
    val series: WatchSeriesSummary? = null,
    val season: WatchSeasonSummary? = null,
    @SerialName("media_file")
    val mediaFile: WatchMediaFileDto? = null,
    val streams: List<WatchStreamDto> = emptyList(),
    val chapters: List<WatchChapterDto> = emptyList(),
    val segments: List<WatchSegmentDto> = emptyList(),
    val palette: PaletteSchemeDto? = null,
    val collections: List<CollectionRef> = emptyList(),
    val playable: Boolean = false,
    @SerialName("previous_episode")
    val previousEpisode: WatchItemCard? = null,
    @SerialName("next_episode")
    val nextEpisode: WatchItemCard? = null,
)

@Serializable
data class WatchSeasonGroup(
    val season: WatchSeasonSummary,
    val episodes: List<WatchItemCard> = emptyList(),
)

@Serializable
data class WatchSeriesDetail(
    val series: WatchSeriesSummary,
    val seasons: List<WatchSeasonGroup> = emptyList(),
    val palette: PaletteSchemeDto? = null,
    val favorite: Boolean = false,
    @SerialName("next_up")
    val nextUp: WatchItemCard? = null,
    val similar: List<WatchItemCard> = emptyList(),
    val collections: List<CollectionRef> = emptyList(),
)

/** One library's horizontal row on Watch home (Jellyfin-style). */
@Serializable
data class WatchLibraryShelf(
    val library: LibraryDto,
    val items: List<WatchItemCard> = emptyList(),
)

/** Isolated Watch Home shelves (`GET /api/v1/watch/home`). */
@Serializable
data class WatchHomeDto(
    val libraries: List<LibraryDto> = emptyList(),
    @SerialName("continue_watching")
    val continueWatching: List<WatchItemCard> = emptyList(),
    @SerialName("next_up")
    val nextUp: List<WatchItemCard> = emptyList(),
    @SerialName("recently_added")
    val recentlyAdded: List<WatchItemCard> = emptyList(),
    @SerialName("library_shelves")
    val libraryShelves: List<WatchLibraryShelf> = emptyList(),
)

@Serializable
data class WatchSeriesListItem(
    val id: Long,
    @SerialName("library_id")
    val libraryId: Long = 0,
    val title: String = "",
    @SerialName("sort_title")
    val sortTitle: String = "",
    val year: Int? = null,
    val overview: String? = null,
    val rating: Float? = null,
    @SerialName("poster_url")
    val posterUrl: String? = null,
    @SerialName("backdrop_url")
    val backdropUrl: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    @SerialName("season_count")
    val seasonCount: Long = 0,
    @SerialName("episode_count")
    val episodeCount: Long = 0,
    @SerialName("added_at")
    val addedAt: Long = 0,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
    @SerialName("watched_count")
    val watchedCount: Long = 0,
    @SerialName("progress_pct")
    val progressPct: Double = 0.0,
) {
    /** Web-parity count label: `"3 seasons · 60 episodes"`. */
    val countSubtitle: String
        get() = formatWatchSeriesMeta(seasonCount, episodeCount)
}

fun formatWatchSeriesMeta(seasonCount: Long, episodeCount: Long): String =
    "$seasonCount ${if (seasonCount == 1L) "season" else "seasons"} · " +
        "$episodeCount ${if (episodeCount == 1L) "episode" else "episodes"}"

@Serializable
data class WatchSeriesPage(
    val library: LibraryDto? = null,
    val items: List<WatchSeriesListItem> = emptyList(),
    val page: PageInfo = PageInfo(),
    @SerialName("next_cursor")
    val nextCursor: String? = null,
)

@Serializable
data class WatchItemsPage(
    val library: LibraryDto? = null,
    val items: List<WatchItemCard> = emptyList(),
    val page: PageInfo = PageInfo(),
    @SerialName("next_cursor")
    val nextCursor: String? = null,
)

@Serializable
data class WatchFacetsDto(
    val genres: List<String> = emptyList(),
    val years: List<Int> = emptyList(),
    val studios: List<String> = emptyList(),
    val people: List<String> = emptyList(),
    val tags: List<String> = emptyList(),
)

/** Query parameters for `GET /api/v1/watch/libraries/{id}/items`. */
data class WatchItemsQuery(
    val sort: String? = null,
    val order: String? = null,
    val unwatched: Boolean? = null,
    val genre: String? = null,
    val year: Int? = null,
    val studio: String? = null,
    val person: String? = null,
    val tag: String? = null,
    val q: String? = null,
    val limit: Int? = null,
    val cursor: String? = null,
) {
    fun toQueryMap(): Map<String, String> = buildMap {
        sort?.takeIf { it.isNotBlank() }?.let { put("sort", it) }
        order?.takeIf { it.isNotBlank() }?.let { put("order", it) }
        unwatched?.let { put("unwatched", it.toString()) }
        genre?.takeIf { it.isNotBlank() }?.let { put("genre", it) }
        year?.let { put("year", it.toString()) }
        studio?.takeIf { it.isNotBlank() }?.let { put("studio", it) }
        person?.takeIf { it.isNotBlank() }?.let { put("person", it) }
        tag?.takeIf { it.isNotBlank() }?.let { put("tag", it) }
        q?.takeIf { it.isNotBlank() }?.let { put("q", it) }
        limit?.let { put("limit", it.toString()) }
        cursor?.takeIf { it.isNotBlank() }?.let { put("cursor", it) }
    }
}

/** Playback negotiation tier. */
@Serializable
enum class PlaybackTier(val wire: String) {
    @SerialName("direct_play")
    DirectPlay("direct_play"),

    @SerialName("remux")
    Remux("remux"),

    @SerialName("audio_transcode")
    AudioTranscode("audio_transcode"),

    @SerialName("hw_transcode")
    HwTranscode("hw_transcode"),

    @SerialName("sw_transcode")
    SwTranscode("sw_transcode"),
    ;

    val label: String
        get() = when (this) {
            DirectPlay -> "Direct Play"
            Remux -> "Remux (HLS)"
            AudioTranscode -> "Audio Transcode (HLS)"
            HwTranscode -> "Hardware Transcode (HLS)"
            SwTranscode -> "Software Transcode (HLS)"
        }
}

/** How the playback planner auto-selects a subtitle track. */
@Serializable
enum class SubtitleMode(val wire: String) {
    @SerialName("auto")
    Auto("auto"),

    @SerialName("smart")
    Smart("smart"),

    @SerialName("always")
    Always("always"),

    @SerialName("forced")
    Forced("forced"),

    @SerialName("off")
    Off("off"),
}

@Serializable
data class PlaybackInfoRequest(
    @SerialName("audio_stream_index")
    val audioStreamIndex: Int? = null,
    @SerialName("subtitle_stream_index")
    val subtitleStreamIndex: Int? = null,
    @SerialName("start_position_ms")
    val startPositionMs: Long? = null,
    @SerialName("max_height")
    val maxHeight: Int? = null,
    @SerialName("supported_video_codecs")
    val supportedVideoCodecs: List<String>? = null,
    @SerialName("supported_audio_codecs")
    val supportedAudioCodecs: List<String>? = null,
    @SerialName("preferred_audio_language")
    val preferredAudioLanguage: String? = null,
    @SerialName("preferred_subtitle_language")
    val preferredSubtitleLanguage: String? = null,
    @SerialName("subtitle_mode")
    val subtitleMode: SubtitleMode? = null,
    @SerialName("supported_containers")
    val supportedContainers: List<String>? = null,
    @SerialName("supports_multi_audio_direct")
    val supportsMultiAudioDirect: Boolean? = null,
    @SerialName("supported_hdr_formats")
    val supportedHdrFormats: List<String>? = null,
    @SerialName("supported_dv_profiles")
    val supportedDvProfiles: List<Int>? = null,
    @SerialName("supported_audio_profiles")
    val supportedAudioProfiles: List<String>? = null,
    @SerialName("audio_passthrough_codecs")
    val audioPassthroughCodecs: List<String>? = null,
    @SerialName("max_audio_channels")
    val maxAudioChannels: Int? = null,
    @SerialName("supports_dv_hdr10_fallback")
    val supportsDvHdr10Fallback: Boolean? = null,
    @SerialName("supports_hdr_tonemapping")
    val supportsHdrTonemapping: Boolean? = null,
    @SerialName("device_class")
    val deviceClass: String? = null,
    @SerialName("audio_decode_preference")
    val audioDecodePreference: String? = null,
    @SerialName("audio_night_mode")
    val audioNightMode: Boolean? = null,
    @SerialName("max_bitrate_bps")
    val maxBitrateBps: Long? = null,
    @SerialName("force_transcode")
    val forceTranscode: Boolean? = null,
    @SerialName("force_software_transcode")
    val forceSoftwareTranscode: Boolean? = null,
)

@Serializable
data class PlaybackPipelineHintsDto(
    @SerialName("effective_hdr_format")
    val effectiveHdrFormat: String? = null,
    @SerialName("source_hdr_format")
    val sourceHdrFormat: String? = null,
    @SerialName("dv_profile")
    val dvProfile: Int? = null,
    @SerialName("dv_bl_compat_id")
    val dvBlCompatId: Int? = null,
    @SerialName("dv_fallback_format")
    val dvFallbackFormat: String? = null,
    @SerialName("requires_tone_mapping")
    val requiresToneMapping: Boolean = false,
    @SerialName("video_delivery")
    val videoDelivery: String? = null,
    @SerialName("audio_delivery")
    val audioDelivery: String? = null,
    @SerialName("audio_output_channels")
    val audioOutputChannels: Int? = null,
    @SerialName("recommended_audio_index")
    val recommendedAudioIndex: Int? = null,
    @SerialName("preferred_decoder")
    val preferredDecoder: String? = null,
    val badges: List<String> = emptyList(),
    @SerialName("decision_codes")
    val decisionCodes: List<String> = emptyList(),
    @SerialName("compat_actions")
    val compatActions: List<String> = emptyList(),
    val warning: String? = null,
)

@Serializable
data class FallbackStepDto(
    val step: String = "",
    val reason: String = "",
)

@Serializable
data class SubtitleTrackDto(
    val index: Int = 0,
    val language: String? = null,
    val title: String? = null,
    val codec: String = "",
    val format: String = "vtt",
    @SerialName("is_default")
    val isDefault: Boolean = false,
    @SerialName("is_forced")
    val isForced: Boolean = false,
    @SerialName("requires_burn_in")
    val requiresBurnIn: Boolean = false,
    val url: String = "",
    @SerialName("raw_url")
    val rawUrl: String? = null,
) {
    val displayLabel: String
        get() = buildList {
            add(language?.takeIf { it.isNotBlank() } ?: "Undetermined")
            title?.takeIf { it.isNotBlank() }?.let(::add)
            if (isForced) add("Forced")
            if (isDefault) add("Default")
        }.joinToString(" · ")
}

@Serializable
data class FontAttachmentDto(
    val index: Int = 0,
    @SerialName("file_name")
    val fileName: String = "",
    @SerialName("mime_type")
    val mimeType: String = "",
    val url: String = "",
)

@Serializable
data class HlsInfoDto(
    @SerialName("session_id")
    val sessionId: String = "",
    @SerialName("master_url")
    val masterUrl: String = "",
    @SerialName("playlist_url")
    val playlistUrl: String = "",
    @SerialName("segment_format")
    val segmentFormat: String = "fmp4",
    val codecs: String? = null,
    @SerialName("expires_at")
    val expiresAt: Long = 0,
)

@Serializable
data class PlaybackInfo(
    @SerialName("item_id")
    val itemId: Long = 0,
    @SerialName("media_file_id")
    val mediaFileId: Long = 0,
    val tier: PlaybackTier = PlaybackTier.DirectPlay,
    val reason: String = "",
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    @SerialName("direct_url")
    val directUrl: String? = null,
    @SerialName("hls_url")
    val hlsUrl: String? = null,
    val hls: HlsInfoDto? = null,
    @SerialName("video_streams")
    val videoStreams: List<WatchStreamDto> = emptyList(),
    @SerialName("audio_streams")
    val audioStreams: List<WatchStreamDto> = emptyList(),
    @SerialName("subtitle_streams")
    val subtitleStreams: List<WatchStreamDto> = emptyList(),
    @SerialName("selected_audio_index")
    val selectedAudioIndex: Int? = null,
    @SerialName("selected_subtitle_index")
    val selectedSubtitleIndex: Int? = null,
    @SerialName("subtitle_tracks")
    val subtitleTracks: List<SubtitleTrackDto> = emptyList(),
    val fonts: List<FontAttachmentDto> = emptyList(),
    val chapters: List<WatchChapterDto> = emptyList(),
    val segments: List<WatchSegmentDto> = emptyList(),
    @SerialName("session_id")
    val sessionId: String? = null,
    @SerialName("hls_start_ms")
    val hlsStartMs: Long? = null,
    val container: String? = null,
    @SerialName("size_bytes")
    val sizeBytes: Long? = null,
    @SerialName("overall_bitrate_bps")
    val overallBitrateBps: Long? = null,
    val pipeline: PlaybackPipelineHintsDto? = null,
    @SerialName("fallback_ladder")
    val fallbackLadder: List<FallbackStepDto> = emptyList(),
) {
    /** Resolvable media URL for the player: direct HTTP range URL or HLS playback URL. */
    val streamUrl: String?
        get() = directUrl ?: hls?.playlistUrl ?: hls?.masterUrl ?: hlsUrl

    /** Non-direct tiers are served as HLS (fMP4 / MPEG-TS); direct play uses HTTP Range. */
    val isHls: Boolean
        get() = tier != PlaybackTier.DirectPlay && streamUrl != null

    /** True when the HLS plan lacks an MSE-compatible codec string (show an actionable message). */
    val missingMseCodecs: Boolean
        get() = isHls && hls?.codecs.isNullOrBlank()

    /** First intro-like segment usable for the Skip Intro pill. */
    val introSegment: WatchSegmentDto?
        get() = segments.firstOrNull { it.kind.equals("intro", ignoreCase = true) || it.kind.equals("recap", ignoreCase = true) }
}

@Serializable
data class PlaybackSessionDto(
    val id: String = "",
    @SerialName("item_id")
    val itemId: Long = 0,
    @SerialName("media_file_id")
    val mediaFileId: Long = 0,
    val tier: PlaybackTier = PlaybackTier.DirectPlay,
    @SerialName("created_at")
    val createdAt: Long = 0,
    @SerialName("last_seen_at")
    val lastSeenAt: Long = 0,
    @SerialName("expires_at")
    val expiresAt: Long = 0,
    val running: Boolean = false,
)

@Serializable
data class TrickplayTileDto(
    val index: Long = 0,
    @SerialName("start_ms")
    val startMs: Long = 0,
    val url: String = "",
)

@Serializable
data class TrickplayManifestDto(
    @SerialName("item_id")
    val itemId: Long = 0,
    @SerialName("media_file_id")
    val mediaFileId: Long = 0,
    val available: Boolean = false,
    val generated: Boolean = false,
    @SerialName("interval_secs")
    val intervalSecs: Long = 10,
    @SerialName("tile_width")
    val tileWidth: Int = 320,
    @SerialName("tile_height")
    val tileHeight: Int = 180,
    val cols: Int = 5,
    val rows: Int = 5,
    val count: Long = 0,
    val tiles: List<TrickplayTileDto> = emptyList(),
) {
    /** Tile + crop offsets for a timeline position (ms), or null when unavailable. */
    fun previewFor(positionMs: Long): TrickplayPreview? {
        if (!available || tiles.isEmpty()) return null
        val groupMs = intervalSecs * 1000L * cols * rows
        if (groupMs <= 0) return null
        val tileIndex = (positionMs.coerceAtLeast(0) / groupMs).toInt().coerceIn(0, tiles.lastIndex)
        val tile = tiles.getOrNull(tileIndex) ?: return null
        val remainder = positionMs.coerceAtLeast(0) - tile.startMs
        val intervalMs = intervalSecs * 1000
        val frame = if (intervalMs > 0) (remainder / intervalMs).toInt() else 0
        val col = frame % cols.coerceAtLeast(1)
        val row = (frame / cols.coerceAtLeast(1)) % rows.coerceAtLeast(1)
        return TrickplayPreview(
            url = tile.url,
            offsetX = col * tileWidth,
            offsetY = row * tileHeight,
            tileWidth = tileWidth,
            tileHeight = tileHeight,
        )
    }
}

/** Crop window into a trickplay sprite sheet for timeline hover previews. */
data class TrickplayPreview(
    val url: String,
    val offsetX: Int,
    val offsetY: Int,
    val tileWidth: Int,
    val tileHeight: Int,
)

@Serializable
data class PlayedRequest(
    val watched: Boolean,
)

@Serializable
data class FavoriteRequest(
    val favorite: Boolean,
)

@Serializable
data class WatchCollectionToggleRequest(
    @SerialName("collection_id")
    val collectionId: Long,
    val add: Boolean,
)

@Serializable
data class WatchListDto(
    val items: List<WatchItemCard> = emptyList(),
    val page: PageInfo = PageInfo(),
)

@Serializable
data class WatchCollectionToggleResult(
    val ok: Boolean = true,
    @SerialName("in_collection")
    val inCollection: Boolean? = null,
)
