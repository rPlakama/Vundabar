package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.dto.ListenAlbumCard
import dev.vundabar.mobile.core.network.dto.ListenArtistCard
import dev.vundabar.mobile.core.network.dto.ListenHistoryItemDto
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.feature.listen.playback.ListenQueueTrack

/**
 * A playable queue built from server cards. [tracks] only contains tracks with
 * a non-blank server `stream_url`; the relative URL is passed through verbatim
 * and resolved (with auth headers) by `ListenPlaybackController`.
 */
data class ListenPlayRequest(
    val tracks: List<ListenQueueTrack>,
    val startIndex: Int = 0,
    val contextLabel: String? = null,
)

/**
 * Map a Listen wire card to the playback controller's queue contract.
 *
 * `url` is exactly the server-provided `stream_url` (`/api/v1/listen/stream/
 * direct/{audio_file_id}`); the controller resolves it against the active
 * server origin and attaches the account credentials. `coverUrl` may be a
 * relative artwork path and is resolved the same way.
 */
fun ListenTrackCard.toQueueTrack(): ListenQueueTrack = ListenQueueTrack(
    id = id,
    title = title,
    artist = artistName,
    album = albumTitle.orEmpty(),
    coverUrl = coverUrl,
    durationMs = durationMs,
    url = streamUrl.orEmpty(),
)

/** Deterministic 24-bit monogram tint for tracks with no server `palette_seed`. */
fun listenFallbackSeed(trackId: Long): Long = (trackId * 2_654_435_761L) and 0xFFFFFFL

/**
 * Build a playable queue from [tracks], selecting [startIndex] when playable
 * and otherwise the next playable track (wrapping to the first playable one).
 * Returns `null` when no track carries a `stream_url`.
 */
fun buildListenPlayRequest(
    tracks: List<ListenTrackCard>,
    startIndex: Int = 0,
    contextLabel: String? = null,
): ListenPlayRequest? {
    val playable = tracks.mapIndexedNotNull { index, track -> if (track.playable) index to track else null }
    if (playable.isEmpty()) return null
    val wantedIndex = startIndex.coerceAtLeast(0)
    val startSlot = playable.indexOfFirst { it.first >= wantedIndex }.let { if (it < 0) 0 else it }
    return ListenPlayRequest(
        tracks = playable.map { (_, track) -> track.toQueueTrack() },
        startIndex = startSlot,
        contextLabel = contextLabel?.trim()?.takeIf { it.isNotBlank() },
    )
}

/** Track cards backing a history page, in display order. */
fun listenHistoryTracks(items: List<ListenHistoryItemDto>): List<ListenTrackCard> = items.map { it.track }

/** Context label shown in Now Playing / the media notification for an album queue. */
fun listenAlbumContextLabel(album: ListenAlbumCard): String = "Album · ${album.title}"

/** Context label for an artist queue. */
fun listenArtistContextLabel(artist: ListenArtistCard): String = "Artist · ${artist.name}"

/**
 * Stable LazyColumn key for a queue item: track id plus its occurrence among
 * earlier items of the same id, so reordering keeps keys (and D-pad focus)
 * stable while duplicate tracks remain distinguishable.
 */
fun listenQueueItemKey(queue: List<ListenQueueTrack>, index: Int): String {
    val track = queue.getOrNull(index) ?: return "queue-missing-$index"
    val occurrence = queue.subList(0, index).count { it.id == track.id }
    return "queue-${track.id}-$occurrence"
}
