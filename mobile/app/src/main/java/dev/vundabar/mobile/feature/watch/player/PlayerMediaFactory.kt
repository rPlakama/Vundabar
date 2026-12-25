package dev.vundabar.mobile.feature.watch.player

import android.net.Uri
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import dev.vundabar.mobile.core.auth.AuthMode
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.AuthHeaders
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto

/**
 * Pure helpers that turn a `PlaybackInfo` plan into Media3 `MediaItem`s and
 * authenticated HTTP data-source headers for ExoPlayer.
 *
 * - `direct_play` → the direct HTTP Range URL.
 * - `remux` / `*_transcode` → the HLS playlist URL (Media3 picks HlsMediaSource
 *   from the `.m3u8` MIME type; no Web MSE codec string needed natively).
 * - Selected subtitle track → a side-loaded WebVTT `SubtitleConfiguration`
 *   served by the server's `/api/v1/watch/subtitles/...` endpoint.
 * - Credential headers are attached exactly like the JSON client (session
 *   cookie or Bearer API key) and only ever target the configured origin.
 */
object PlayerMediaFactory {
    fun buildMediaItem(
        playback: PlaybackInfo,
        subtitle: SubtitleTrackDto?,
        baseUrl: String,
    ): MediaItem? {
        val rawUrl = playback.streamUrl ?: return null
        val absolute = ServerOrigin.resolve(baseUrl, rawUrl)
        val builder = MediaItem.Builder().setUri(Uri.parse(absolute))
        if (playback.isHls) {
            builder.setMimeType(MimeTypes.APPLICATION_M3U8)
        }
        val subtitles = subtitle?.let { track ->
            val subUrl = ServerOrigin.resolve(baseUrl, track.url)
            MediaItem.SubtitleConfiguration.Builder(Uri.parse(subUrl))
                .setMimeType(MimeTypes.TEXT_VTT)
                .setLanguage(track.language?.takeIf { it.isNotBlank() } ?: "und")
                .setLabel(track.displayLabel)
                .setSelectionFlags(if (track.isDefault) C.SELECTION_FLAG_DEFAULT else 0)
                .build()
        }
        if (subtitles != null) {
            builder.setSubtitleConfigurations(listOf(subtitles))
        }
        return builder.build()
    }

    /** HTTP headers for ExoPlayer's data source: user agent + auth pinned to the origin. */
    fun authHeaders(credentials: ServerCredentials?): Map<String, String> {
        if (credentials == null || !credentials.isConfigured) return emptyMap()
        val headers = mutableMapOf<String, String>()
        when (credentials.authMode) {
            AuthMode.ApiKey -> credentials.apiKey?.takeIf { it.isNotBlank() }?.let { headers["Authorization"] = "Bearer $it" }
            AuthMode.Cookie -> credentials.sessionToken?.takeIf { it.isNotBlank() }?.let { headers["Cookie"] = "${AuthHeaders.COOKIE_SESSION}=$it" }
        }
        return headers
    }

    /** The default subtitle chosen when playback starts (first default/forced track, else none). */
    fun defaultSubtitle(playback: PlaybackInfo): SubtitleTrackDto? {
        val tracks = playback.subtitleTracks
        return tracks.firstOrNull { it.isDefault } ?: tracks.firstOrNull { it.isForced }
    }

    /** Find the current intro/recap segment for the Skip Intro pill, if the playhead is inside it. */
    fun activeIntroSegment(playback: PlaybackInfo, positionMs: Long): dev.vundabar.mobile.core.network.dto.WatchSegmentDto? {
        val segment = playback.introSegment ?: return null
        val end = segment.endMs
        return if (positionMs >= segment.startMs && positionMs < end - 1_000L) segment else null
    }

    /** Current chapter for the player HUD (last chapter whose start <= position). */
    fun currentChapter(playback: PlaybackInfo, positionMs: Long): dev.vundabar.mobile.core.network.dto.WatchChapterDto? {
        return playback.chapters.lastOrNull { it.startMs <= positionMs } ?: playback.chapters.firstOrNull()
    }

    /** Next chapter start after the current position (for the "Next chapter" control). */
    fun nextChapterStart(playback: PlaybackInfo, positionMs: Long): Long? {
        return playback.chapters.firstOrNull { it.startMs > positionMs + 500L }?.startMs
    }
}
