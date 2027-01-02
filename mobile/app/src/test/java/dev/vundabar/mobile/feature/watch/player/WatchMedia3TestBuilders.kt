package dev.vundabar.mobile.feature.watch.player

import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.network.dto.WatchItemKind
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot

internal fun testWatchDetail(
    id: Long = 42L,
    title: String = "The Long Night",
    subtitle: String? = "Winterfall · S01E02",
    posterUrl: String? = "/api/v1/watch/items/42/poster",
    previousEpisodeId: Long? = null,
    nextEpisodeId: Long? = null,
): WatchItemDetail = WatchItemDetail(
    item = WatchItemCard(
        id = id,
        kind = WatchItemKind.Episode,
        title = title,
        subtitle = subtitle,
        posterUrl = posterUrl,
    ),
    previousEpisode = previousEpisodeId?.let { WatchItemCard(id = it, kind = WatchItemKind.Episode, title = "Previous") },
    nextEpisode = nextEpisodeId?.let { WatchItemCard(id = it, kind = WatchItemKind.Episode, title = "Next") },
)

internal fun testRustSnapshot(
    state: String = "playing",
    positionMs: Long = 12_000L,
    durationMs: Long = 600_000L,
    bufferedAheadMs: Long = 30_000L,
    videoWidth: Int = 1920,
    videoHeight: Int = 1080,
    surfaceAttached: Boolean = true,
    isAudioOnly: Boolean = false,
    error: String? = null,
    currentTitle: String = "",
    currentArtist: String = "",
    currentAlbum: String = "",
    currentCoverUrl: String? = null,
): RustPlayerSnapshot = RustPlayerSnapshot(
    state = state,
    positionMs = positionMs,
    durationMs = durationMs,
    bufferedAheadMs = bufferedAheadMs,
    videoWidth = videoWidth,
    videoHeight = videoHeight,
    surfaceAttached = surfaceAttached,
    isAudioOnly = isAudioOnly,
    error = error,
    currentTitle = currentTitle,
    currentArtist = currentArtist,
    currentAlbum = currentAlbum,
    currentCoverUrl = currentCoverUrl,
)

internal fun testWatchSnapshot(
    hasMedia: Boolean = true,
    itemId: Long = 42L,
    loadGeneration: Int = 0,
    title: String = "The Long Night",
    artist: String = "Winterfall · S01E02",
    album: String = "",
    artworkUrl: String? = null,
    durationMs: Long = 600_000L,
    positionMs: Long = 12_000L,
    bufferedAheadMs: Long = 30_000L,
    playbackSpeed: Float = 1f,
    phase: WatchEnginePhase = WatchEnginePhase.Ready,
    isPlaying: Boolean = true,
    errorMessage: String? = null,
    videoWidth: Int = 1920,
    videoHeight: Int = 1080,
    isAudioOnly: Boolean = false,
    surfaceAttached: Boolean = true,
    hasPreviousEpisode: Boolean = false,
    hasNextEpisode: Boolean = false,
): WatchMedia3Snapshot = WatchMedia3Snapshot(
    itemId = itemId,
    hasMedia = hasMedia,
    loadGeneration = loadGeneration,
    title = title,
    artist = artist,
    album = album,
    artworkUrl = artworkUrl,
    durationMs = durationMs,
    positionMs = positionMs,
    bufferedAheadMs = bufferedAheadMs,
    playbackSpeed = playbackSpeed,
    phase = phase,
    isPlaying = isPlaying,
    errorMessage = errorMessage,
    videoWidth = videoWidth,
    videoHeight = videoHeight,
    isAudioOnly = isAudioOnly,
    surfaceAttached = surfaceAttached,
    hasPreviousEpisode = hasPreviousEpisode,
    hasNextEpisode = hasNextEpisode,
)
