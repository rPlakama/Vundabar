package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenArtistCard
import dev.vundabar.mobile.core.network.dto.ListenAudioFileDto
import dev.vundabar.mobile.core.network.dto.ListenHistoryItemDto
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.ui.components.formatDuration
import dev.vundabar.mobile.ui.components.formatRelativeAge
import dev.vundabar.mobile.ui.components.formatRuntime

/** Page-size defaults mirrored from `server/crates/vundabar-types/src/listen.rs`. */
const val LISTEN_PAGE_LIMIT: Int = 48
const val LISTEN_LIST_LIMIT: Int = 50

private fun cursorParam(cursor: String?): String? = cursor?.trim()?.takeIf { it.isNotEmpty() }

/** One selectable sort key for a Listen library tab. */
data class ListenSortOption(val value: String, val label: String, val defaultOrder: String)

val LISTEN_ARTIST_SORTS = listOf(
    ListenSortOption("name", "Name", "asc"),
    ListenSortOption("albums", "Albums", "desc"),
    ListenSortOption("tracks", "Songs", "desc"),
)

val LISTEN_ALBUM_SORTS = listOf(
    ListenSortOption("title", "Name", "asc"),
    ListenSortOption("artist", "Artist", "asc"),
    ListenSortOption("year", "Year", "desc"),
    ListenSortOption("added", "Date added", "desc"),
)

val LISTEN_SONG_SORTS = listOf(
    ListenSortOption("title", "Name", "asc"),
    ListenSortOption("artist", "Artist", "asc"),
    ListenSortOption("album", "Album", "asc"),
    ListenSortOption("added", "Date added", "desc"),
    ListenSortOption("duration", "Duration", "asc"),
)

/** Query map for `GET /api/v1/listen/libraries/{id}/albums`. */
fun listenAlbumsQuery(
    cursor: String? = null,
    limit: Int = LISTEN_PAGE_LIMIT,
    sort: String? = null,
    order: String? = null,
    q: String? = null,
    year: String? = null,
    genre: String? = null,
): Map<String, String> = buildMap {
    put("limit", limit.toString())
    cursorParam(cursor)?.let { put("cursor", it) }
    sort?.trim()?.takeIf { it.isNotEmpty() }?.let { put("sort", it) }
    order?.trim()?.takeIf { it.isNotEmpty() }?.let { put("order", it) }
    q?.trim()?.takeIf { it.isNotEmpty() }?.let { put("q", it) }
    year?.trim()?.takeIf { it.isNotEmpty() }?.let { put("year", it) }
    genre?.trim()?.takeIf { it.isNotEmpty() }?.let { put("genre", it) }
}

/** Query map for `GET /api/v1/listen/libraries/{id}/tracks`. */
fun listenTracksQuery(
    cursor: String? = null,
    limit: Int = LISTEN_PAGE_LIMIT,
    sort: String? = null,
    order: String? = null,
    q: String? = null,
    year: String? = null,
    genre: String? = null,
    liked: Boolean? = null,
): Map<String, String> = buildMap {
    put("limit", limit.toString())
    cursorParam(cursor)?.let { put("cursor", it) }
    sort?.trim()?.takeIf { it.isNotEmpty() }?.let { put("sort", it) }
    order?.trim()?.takeIf { it.isNotEmpty() }?.let { put("order", it) }
    q?.trim()?.takeIf { it.isNotEmpty() }?.let { put("q", it) }
    year?.trim()?.takeIf { it.isNotEmpty() }?.let { put("year", it) }
    genre?.trim()?.takeIf { it.isNotEmpty() }?.let { put("genre", it) }
    if (liked == true) put("liked", "true")
}

/** Query map for `GET /api/v1/listen/libraries/{id}/artists`. */
fun listenArtistsQuery(
    cursor: String? = null,
    limit: Int = LISTEN_PAGE_LIMIT,
    sort: String? = null,
    order: String? = null,
    q: String? = null,
): Map<String, String> = buildMap {
    put("limit", limit.toString())
    cursorParam(cursor)?.let { put("cursor", it) }
    sort?.trim()?.takeIf { it.isNotEmpty() }?.let { put("sort", it) }
    order?.trim()?.takeIf { it.isNotEmpty() }?.let { put("order", it) }
    q?.trim()?.takeIf { it.isNotEmpty() }?.let { put("q", it) }
}

/** Query map for `GET /api/v1/listen/likes` and `GET /api/v1/listen/history`. */
fun listenListQuery(cursor: String? = null, limit: Int = LISTEN_LIST_LIMIT): Map<String, String> =
    buildMap {
        put("limit", limit.toString())
        cursorParam(cursor)?.let { put("cursor", it) }
    }

/**
 * Keyset-pagination state transitions shared by the Listen library, likes and
 * history lists. A reset clears the previous page; a load-more appends the next
 * page. Errors keep existing items so a failed refresh never blanks content.
 */
fun <T> PagedUiState<T>.startListenPage(reset: Boolean): PagedUiState<T> = if (reset) {
    PagedUiState(loading = true)
} else {
    copy(loading = false, loadingMore = true, error = null)
}

fun <T> PagedUiState<T>.applyListenPage(items: List<T>, nextCursor: String?): PagedUiState<T> {
    val cursor = cursorParam(nextCursor)
    return copy(
        loading = false,
        loadingMore = false,
        items = this.items + items,
        nextCursor = cursor,
        error = null,
        endReached = cursor == null,
    )
}

fun <T> PagedUiState<T>.failListenPage(message: String): PagedUiState<T> = copy(
    loading = false,
    loadingMore = false,
    error = message,
    endReached = false,
)

/** `Artist · Album` subtitle for compact track rows. */
fun listenTrackSubtitle(track: ListenTrackCard): String {
    val artist = track.artistName.trim().ifBlank { "Unknown Artist" }
    val album = track.albumTitle?.trim().orEmpty()
    return if (album.isNotBlank() && album != artist) "$artist · $album" else artist
}

/** `2024 · 10 tracks · 1h 4m` metadata line for an album. */
fun listenAlbumMeta(album: ListenAlbumCard): String = buildList {
    album.year?.let { add(it.toString()) }
    add("${album.trackCount} track${if (album.trackCount == 1L) "" else "s"}")
    if (album.durationMs > 0L) add(formatRuntime(album.durationMs))
}.joinToString(" · ")

/** `3 albums · 24 tracks` metadata line for an artist. */
fun listenArtistMeta(artist: ListenArtistCard): String =
    "${artist.albumCount} album${if (artist.albumCount == 1L) "" else "s"} · " +
        "${artist.trackCount} track${if (artist.trackCount == 1L) "" else "s"}"

/** `Music · 42 tracks` subtitle for a Listen library heading. */
fun listenLibrarySubtitle(library: LibraryDto?): String? = library?.let { lib ->
    buildList {
        add(lib.kind.label)
        lib.entryCount?.let { add("$it track${if (it == 1L) "" else "s"}") }
    }.joinToString(" · ")
}

/**
 * History row subtitle: completion state, relative play time and artist, e.g.
 * `Played · 2h ago · Ada` or `Paused at 1:23 · just now · Ada`.
 */
fun listenHistorySubtitle(
    item: ListenHistoryItemDto,
    nowMs: Long = System.currentTimeMillis(),
): String = buildList {
    add(
        when {
            item.completed -> "Played"
            item.positionMs > 0L -> "Paused at ${formatDuration(item.positionMs)}"
            else -> "Started"
        },
    )
    add(formatRelativeAge(item.playedAt, nowMs = nowMs))
    item.track.artistName.trim().takeIf { it.isNotBlank() }?.let { add(it) }
}.joinToString(" · ")

/** Compact technical summary for a track's primary audio file, e.g. `FLAC · 44.1 kHz · 16-bit · Lossless`. */
fun listenAudioSummary(audio: ListenAudioFileDto?): String? {
    audio ?: return null
    val container = audio.container.trim().uppercase()
    val codec = audio.codec.trim().uppercase()
    return buildList {
        if (container.isNotBlank()) add(container)
        if (codec.isNotBlank() && codec != container) add(codec)
        audio.sampleRate?.takeIf { it > 0 }?.let { add("%.1f kHz".format(it / 1000.0)) }
        audio.bitsPerSample?.takeIf { it > 0 }?.let { add("$it-bit") }
        audio.bitRate?.takeIf { it > 0 }?.let { add("${it / 1000} kbps") }
        if (audio.isLossless) add("Lossless")
    }.joinToString(" · ").takeIf { it.isNotBlank() }
}

/** Optimistically apply a like result to a list of track cards (album/artist/library/likes). */
fun List<ListenTrackCard>.withTrackLiked(trackId: Long, liked: Boolean): List<ListenTrackCard> =
    map { if (it.id == trackId) it.copy(liked = liked) else it }

/** Optimistically apply a like result to history items. */
fun List<ListenHistoryItemDto>.withHistoryLiked(trackId: Long, liked: Boolean): List<ListenHistoryItemDto> =
    map { if (it.track.id == trackId) it.copy(track = it.track.copy(liked = liked)) else it }

/**
 * Target index for moving a queue row by [delta] (`-1` up, `+1` down), or
 * `null` when the move would leave the queue or is a no-op.
 */
fun nextQueueMoveIndex(index: Int, delta: Int, size: Int): Int? {
    if (index !in 0 until size) return null
    val target = index + delta
    return target.takeIf { it in 0 until size && it != index }
}
