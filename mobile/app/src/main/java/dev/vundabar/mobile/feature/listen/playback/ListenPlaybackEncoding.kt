package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.AuthHeaders
import dev.vundabar.mobile.core.rust.RustQueueCommand
import dev.vundabar.mobile.core.rust.RustQueueItem
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/**
 * Pure encoding of the Listen queue mirror into the native Rust queue contract:
 * resolves relative stream/cover URLs against the active server origin,
 * attaches the account auth header + CSRF token (never for local files), and
 * builds the `set_queue` envelope.
 *
 * Kept separate from [ListenPlaybackController] so the controller stays within
 * the modularity budget and this mapping can be reused by every queue command.
 */
internal object ListenPlaybackEncoding {
    /** Build the `set_queue` command for the whole mirror (used to seed/reseed the engine). */
    fun setQueueCommand(
        mirror: ListenQueueMirror,
        credentials: ServerCredentials?,
        autoplay: Boolean,
    ): RustQueueCommand = RustQueueCommand.setQueue(
        items = mirror.queue.map { toRustItem(it, credentials) },
        startIndex = mirror.currentIndex.coerceAtLeast(0),
        shuffle = mirror.shuffle,
        repeat = mirror.repeat,
        autoplay = autoplay,
    )

    /** Resolve one mirrored track into the native queue item (URLs, auth, CSRF, hints). */
    fun toRustItem(track: ListenQueueTrack, credentials: ServerCredentials?): RustQueueItem {
        val baseUrl = credentials?.activeBaseUrl.orEmpty()
        val local = track.isLocalFile
        val resolvedUrl = if (local || track.url.isBlank()) {
            track.url
        } else {
            ServerOrigin.resolve(baseUrl, track.url)
        }
        val resolvedCover = track.coverUrl?.takeIf { it.isNotBlank() }?.let { cover ->
            if (cover.startsWith("http://") || cover.startsWith("https://")) {
                cover
            } else {
                ServerOrigin.resolve(baseUrl, cover)
            }
        }
        val parsedUrl = resolvedUrl.toHttpUrlOrNull()
        val isSameOrigin = !local && baseUrl.isNotBlank() && parsedUrl != null && ServerOrigin.isSameOriginPath(baseUrl, parsedUrl)
        val auth = if (isSameOrigin) AuthHeaders.authHeaderPair(credentials) else null
        val csrf = if (isSameOrigin) credentials?.csrfToken?.takeIf { it.isNotBlank() } else null
        return RustQueueItem(
            itemId = track.id,
            url = resolvedUrl,
            isHls = track.isHls,
            isLocalFile = local,
            title = track.title,
            artist = track.artist,
            album = track.album,
            coverUrl = resolvedCover,
            durationMs = track.durationMs.coerceAtLeast(0L),
            mimeType = track.mimeType,
            tier = track.tier,
            codecs = track.codecs,
            sessionId = track.sessionId,
            baseUrl = if (local) null else baseUrl.takeIf { it.isNotBlank() },
            authHeaderName = auth?.first,
            authHeaderValue = auth?.second,
            csrfToken = csrf,
            startPositionMs = track.startPositionMs.coerceAtLeast(0L),
            hlsStartMs = track.hlsStartMs.coerceAtLeast(0L),
            preferSoftwareDecode = track.preferSoftwareDecode,
        )
    }

    /** Clamp a seek target to the known duration (when positive), never below zero. */
    fun clampPosition(ms: Long, state: ListenPlaybackState): Long {
        val requested = ms.coerceAtLeast(0L)
        val knownDuration = state.durationMs.takeIf { it > 0L }
            ?: state.current?.durationMs?.takeIf { it > 0L }
            ?: 0L
        return if (knownDuration > 0L) requested.coerceAtMost(knownDuration) else requested
    }
}
