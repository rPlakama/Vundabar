package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/**
 * Listen Space wire DTOs mirroring `server/crates/vundabar-types/src/listen.rs`.
 *
 * Cards keep the stable snake_case fields emitted by the server; nullable
 * fields (`cover_url`, `artist_id`, `album_id`, `stream_url`, `palette`,
 * `progress`, ...) decode to `null` so callers fall back to the shared
 * artwork placeholder or hide optional metadata.
 */

/** Compact track card used by shelves, album/artist detail, likes, history and the queue. */
@Serializable
data class ListenTrackCard(
    val id: Long,
    val title: String = "",
    @SerialName("artist_id")
    val artistId: Long? = null,
    @SerialName("artist_name")
    val artistName: String = "",
    @SerialName("album_id")
    val albumId: Long? = null,
    @SerialName("album_title")
    val albumTitle: String? = null,
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    @SerialName("track_no")
    val trackNo: Int? = null,
    @SerialName("disc_no")
    val discNo: Int = 1,
    @SerialName("library_id")
    val libraryId: Long = 0,
    @SerialName("cover_url")
    val coverUrl: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    val liked: Boolean = false,
    @SerialName("audio_file_id")
    val audioFileId: Long? = null,
    @SerialName("stream_url")
    val streamUrl: String? = null,
    @SerialName("added_at")
    val addedAt: Long = 0,
) {
    /** `true` when the server provided a direct stream URL for playback. */
    val playable: Boolean get() = !streamUrl.isNullOrBlank()
}

/** Compact album card used by home shelves, library listings and artist detail. */
@Serializable
data class ListenAlbumCard(
    val id: Long,
    val title: String = "",
    @SerialName("artist_id")
    val artistId: Long? = null,
    @SerialName("artist_name")
    val artistName: String = "",
    val year: Int? = null,
    @SerialName("track_count")
    val trackCount: Long = 0,
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    @SerialName("library_id")
    val libraryId: Long = 0,
    @SerialName("cover_url")
    val coverUrl: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
    @SerialName("added_at")
    val addedAt: Long = 0,
)

/** Artist summary (`GET /api/v1/listen/artists/{id}` and search payloads). */
@Serializable
data class ListenArtistCard(
    val id: Long,
    val name: String = "",
    @SerialName("library_id")
    val libraryId: Long = 0,
    @SerialName("album_count")
    val albumCount: Long = 0,
    @SerialName("track_count")
    val trackCount: Long = 0,
    @SerialName("cover_url")
    val coverUrl: String? = null,
    @SerialName("palette_seed")
    val paletteSeed: Long? = null,
)

/** Lossless technical details of one `listen_audio_files` row. */
@Serializable
data class ListenAudioFileDto(
    val id: Long,
    @SerialName("track_id")
    val trackId: Long = 0,
    @SerialName("library_id")
    val libraryId: Long = 0,
    val container: String = "",
    val codec: String = "",
    @SerialName("sample_rate")
    val sampleRate: Int? = null,
    val channels: Int? = null,
    @SerialName("bits_per_sample")
    val bitsPerSample: Int? = null,
    @SerialName("bit_rate")
    val bitRate: Long? = null,
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    @SerialName("is_lossless")
    val isLossless: Boolean = false,
    @SerialName("fs_size")
    val fsSize: Long = 0,
    @SerialName("has_embedded_cover")
    val hasEmbeddedCover: Boolean = false,
    @SerialName("stream_url")
    val streamUrl: String = "",
)

/** Per-account playback progress for one track. */
@Serializable
data class ListenProgressDto(
    @SerialName("position_ms")
    val positionMs: Long = 0,
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    val completed: Boolean = false,
    @SerialName("updated_at")
    val updatedAt: Long = 0,
)

/** Body for `POST /api/v1/listen/tracks/{id}/progress` (omitted duration uses the probed duration). */
@Serializable
data class ListenProgressUpdateRequest(
    @SerialName("position_ms")
    val positionMs: Long,
    @SerialName("duration_ms")
    val durationMs: Long? = null,
    val completed: Boolean = false,
)

/** Response for `POST /api/v1/listen/tracks/{id}/progress`. */
@Serializable
data class ListenProgressUpdateResponse(
    val progress: ListenProgressDto = ListenProgressDto(),
    @SerialName("history_recorded")
    val historyRecorded: Boolean = false,
    @SerialName("play_count")
    val playCount: Long = 0,
)

/** Body for `POST /api/v1/listen/tracks/{id}/like`. */
@Serializable
data class ListenLikeRequest(
    val liked: Boolean,
)

/** Track detail (`GET /api/v1/listen/tracks/{id}`). */
@Serializable
data class ListenTrackDetailDto(
    val track: ListenTrackCard,
    val audio: ListenAudioFileDto? = null,
    val genres: List<String> = emptyList(),
    val progress: ListenProgressDto? = null,
    @SerialName("play_count")
    val playCount: Long = 0,
    @SerialName("last_played_at")
    val lastPlayedAt: Long? = null,
    val overview: String? = null,
    @SerialName("album_artist_name")
    val albumArtistName: String? = null,
    val palette: PaletteSchemeDto? = null,
)

/** Album detail (`GET /api/v1/listen/albums/{id}`): card + metadata + ordered tracks + palette. */
@Serializable
data class ListenAlbumDetailDto(
    val album: ListenAlbumCard,
    val tracks: List<ListenTrackCard> = emptyList(),
    val palette: PaletteSchemeDto? = null,
    val overview: String? = null,
    @SerialName("release_date")
    val releaseDate: String? = null,
    @SerialName("release_type")
    val releaseType: String? = null,
    val label: String? = null,
    @SerialName("catalog_number")
    val catalogNumber: String? = null,
    @SerialName("mb_release_id")
    val mbReleaseId: String? = null,
    val genres: List<String> = emptyList(),
    val liked: Boolean = false,
)

/** Artist detail (`GET /api/v1/listen/artists/{id}`): artist + metadata + albums + tracks + palette. */
@Serializable
data class ListenArtistDetailDto(
    val artist: ListenArtistCard,
    val albums: List<ListenAlbumCard> = emptyList(),
    val tracks: List<ListenTrackCard> = emptyList(),
    val palette: PaletteSchemeDto? = null,
    val bio: String? = null,
    val disambiguation: String? = null,
    @SerialName("mb_artist_id")
    val mbArtistId: String? = null,
    val genres: List<String> = emptyList(),
)

/** Response for `GET /api/v1/listen/home`. */
@Serializable
data class ListenHomeDto(
    val libraries: List<LibraryDto> = emptyList(),
    @SerialName("recent_tracks")
    val recentTracks: List<ListenTrackCard> = emptyList(),
    @SerialName("recent_albums")
    val recentAlbums: List<ListenAlbumCard> = emptyList(),
    @SerialName("continue_tracks")
    val continueTracks: List<ListenTrackCard> = emptyList(),
)

/** Library album listing (`GET /api/v1/listen/libraries/{id}/albums`). */
@Serializable
data class ListenAlbumsPage(
    val library: LibraryDto,
    val items: List<ListenAlbumCard> = emptyList(),
    val page: PageInfo = PageInfo(),
    @SerialName("next_cursor")
    val nextCursor: String? = null,
)

/** Library track listing (`GET /api/v1/listen/libraries/{id}/tracks`). */
@Serializable
data class ListenTracksPage(
    val library: LibraryDto,
    val items: List<ListenTrackCard> = emptyList(),
    val page: PageInfo = PageInfo(),
    @SerialName("next_cursor")
    val nextCursor: String? = null,
)

/** Library artist listing (`GET /api/v1/listen/libraries/{id}/artists`). */
@Serializable
data class ListenArtistsPage(
    val library: LibraryDto,
    val items: List<ListenArtistCard> = emptyList(),
    val page: PageInfo = PageInfo(),
    @SerialName("next_cursor")
    val nextCursor: String? = null,
)

/** One browse facet entry (`genres` / `years`) in a Listen library. */
@Serializable
data class ListenFacetItem(
    val value: String = "",
    val label: String = "",
    @SerialName("album_count")
    val albumCount: Long = 0,
    @SerialName("track_count")
    val trackCount: Long = 0,
)

/** Response for `GET /api/v1/listen/libraries/{id}/{genres,years}`. */
@Serializable
data class ListenFacetsDto(
    val items: List<ListenFacetItem> = emptyList(),
)

/** Liked tracks (`GET /api/v1/listen/likes`), newest like first. */
@Serializable
data class ListenTrackListDto(
    val items: List<ListenTrackCard> = emptyList(),
    val page: PageInfo = PageInfo(),
)

/** One play-history entry (`GET /api/v1/listen/history`). */
@Serializable
data class ListenHistoryItemDto(
    val track: ListenTrackCard,
    @SerialName("played_at")
    val playedAt: Long = 0,
    @SerialName("position_ms")
    val positionMs: Long = 0,
    @SerialName("duration_ms")
    val durationMs: Long = 0,
    val completed: Boolean = false,
)

/** Play history (`GET /api/v1/listen/history`), newest play first. */
@Serializable
data class ListenHistoryListDto(
    val items: List<ListenHistoryItemDto> = emptyList(),
    val page: PageInfo = PageInfo(),
)

/** Lyrics response (`GET /api/v1/listen/tracks/{id}/lyrics`: local `.lrc` first, LRCLIB fallback). */
@Serializable
data class ListenLyricsDto(
    @SerialName("track_id")
    val trackId: Long = 0,
    val provider: String? = null,
    val source: String? = null,
    val instrumental: Boolean = false,
    @SerialName("plain_lyrics")
    val plainLyrics: String? = null,
    @SerialName("synced_lyrics")
    val syncedLyrics: String? = null,
) {
    /** Readable badge label for the resolved lyrics source. */
    val sourceLabel: String
        get() = when {
            source.equals("local", ignoreCase = true) -> "Local .lrc"
            source.equals("lrclib", ignoreCase = true) || provider.equals("lrclib", ignoreCase = true) -> "LRCLIB"
            !source.isNullOrBlank() -> source
            !provider.isNullOrBlank() -> provider
            else -> "Lyrics"
        }

    /** Display text preferring stripped plain lyrics, falling back to raw synced text. */
    val displayText: String?
        get() = plainLyrics?.takeIf { it.isNotBlank() } ?: syncedLyrics?.takeIf { it.isNotBlank() }
}
