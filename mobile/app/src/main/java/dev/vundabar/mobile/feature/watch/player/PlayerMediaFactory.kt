package dev.vundabar.mobile.feature.watch.player

import android.net.Uri
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MimeTypes
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.LoadControl
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.AuthHeaders
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto
import dev.vundabar.mobile.core.network.dto.WatchChapterDto
import dev.vundabar.mobile.core.network.dto.WatchSegmentDto
import dev.vundabar.mobile.core.rust.RustOpenMediaRequest
import dev.vundabar.mobile.core.rust.RustPlayerBridge
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.core.rust.RustQueueCommand
import dev.vundabar.mobile.core.rust.RustQueueItem
import java.io.File

/** Deterministic playback fallback ladder (native Direct Play first). */
enum class PlaybackFallbackRung(val label: String) {
    DirectPlayHw("Direct Play (HW)"),
    DirectPlaySw("Direct Play (SW)"),
    HlsRemux("HLS Remux"),
    HlsHwTranscode("HLS HW Transcode"),
    HlsSwTranscode("HLS SW Transcode"),
}

/** Manual quality cap for Watch playback. */
enum class PlayerQualityCap(val label: String, val maxHeight: Int?) {
    Original("Original", null),
    P1080("1080p", 1080),
    P720("720p", 720),
    P480("480p", 480),
}

/** Video scaling mode for the player viewport. */
enum class PlayerAspectMode(val label: String) {
    Fit("Fit"),
    Zoom("Zoom"),
    Fill("Fill"),
    ;

    fun next(): PlayerAspectMode = when (this) {
        Fit -> Zoom
        Zoom -> Fill
        Fill -> Fit
    }
}

/**
 * Pure helpers turning a `PlaybackInfo` plan (or offline downloaded file) into
 * Media3 `MediaItem`s, tuned `LoadControl`, native Rust player open requests,
 * HLS timeline math, and deterministic fallback transitions.
 */
object PlayerMediaFactory {
    val PLAYBACK_SPEEDS: List<Float> = listOf(0.5f, 0.75f, 1.0f, 1.25f, 1.5f, 1.75f, 2.0f)

    /** Sentinel matching the server's `subtitle_stream_index` for "subtitles off". */
    const val SUBTITLE_OFF_INDEX: Int = -1

    private const val SIDE_LOADED_SUBTITLE_ID_PREFIX = "vundabar-subtitle:"

    /** Stable `Format.id` for the side-loaded WebVTT source of a subtitle track. */
    fun sideLoadedSubtitleId(trackIndex: Int): String = "$SIDE_LOADED_SUBTITLE_ID_PREFIX$trackIndex"

    /**
     * Tuned `DefaultLoadControl` for smooth Direct Play & HLS streaming:
     * 20s min buffer, 60s max buffer, 2.5s initial playback runway, 5s rebuffer
     * threshold, time-prioritized over byte thresholds.
     */
    fun buildLoadControl(): LoadControl = DefaultLoadControl.Builder()
        .setBufferDurationsMs(
            /* minBufferMs = */ 20_000,
            /* maxBufferMs = */ 60_000,
            /* bufferForPlaybackMs = */ 2_500,
            /* bufferForPlaybackAfterRebufferMs = */ 5_000,
        )
        .setPrioritizeTimeOverSizeThresholds(true)
        .build()

    fun buildLocalMediaItem(file: File): MediaItem =
        MediaItem.Builder().setUri(Uri.fromFile(file)).build()

    fun buildMediaItem(
        playback: PlaybackInfo,
        subtitles: List<SubtitleTrackDto>,
        baseUrl: String,
    ): MediaItem? {
        val rawUrl = playback.streamUrl ?: return null
        val absolute = ServerOrigin.resolve(baseUrl, rawUrl)
        val builder = MediaItem.Builder().setUri(Uri.parse(absolute))
        if (playback.isHls) {
            builder.setMimeType(MimeTypes.APPLICATION_M3U8)
        }
        // Side-load every WebVTT-convertible track with a stable ID. The
        // player selects the user's track with an explicit Media3 override,
        // so embedded container subtitles (including flagged defaults) cannot
        // win over the chosen track.
        val configurations = subtitles
            .filterNot { it.requiresBurnIn }
            .map { track ->
                val subUrl = ServerOrigin.resolve(baseUrl, track.url)
                MediaItem.SubtitleConfiguration.Builder(Uri.parse(subUrl))
                    .setMimeType(MimeTypes.TEXT_VTT)
                    .setLanguage(track.language?.takeIf { it.isNotBlank() } ?: "und")
                    .setLabel(track.displayLabel)
                    .setId(sideLoadedSubtitleId(track.index))
                    .setSelectionFlags(if (track.isDefault) C.SELECTION_FLAG_DEFAULT else 0)
                    .build()
            }
        if (configurations.isNotEmpty()) {
            builder.setSubtitleConfigurations(configurations)
        }
        return builder.build()
    }

    /**
     * Build a Media3 [MediaItem] mounting only [selectedSubtitle] when non-null
     * and non-burn-in (or zero side-loaded subtitles when `null`), avoiding eager
     * parallel fetches of every text track on playback start.
     *
     * Callers adopting this helper must reload or dynamically merge the
     * selected subtitle source when switching between non-burn-in tracks.
     */
    fun buildMediaItemForSubtitle(
        playback: PlaybackInfo,
        selectedSubtitle: SubtitleTrackDto?,
        baseUrl: String,
    ): MediaItem? {
        val active = selectedSubtitle?.takeUnless { it.requiresBurnIn }
        return buildMediaItem(
            playback = playback,
            subtitles = listOfNotNull(active),
            baseUrl = baseUrl,
        )
    }

    /** Build an open request for the in-house native Rust player ([RustPlayerBridge]). */
    fun buildRustOpenRequest(
        itemId: Long,
        playback: PlaybackInfo?,
        localFilePath: String?,
        credentials: ServerCredentials?,
        startPositionMs: Long,
        preferSoftwareDecode: Boolean,
    ): RustOpenMediaRequest? {
        if (!localFilePath.isNullOrBlank()) {
            return RustOpenMediaRequest(
                itemId = itemId,
                url = localFilePath,
                isHls = false,
                isLocalFile = true,
                tier = "offline_direct_play",
                startPositionMs = startPositionMs,
                hlsStartMs = 0L,
                durationMs = playback?.durationMs ?: 0L,
                preferSoftwareDecode = preferSoftwareDecode,
            )
        }
        val plan = playback ?: return null
        val rawUrl = plan.streamUrl ?: return null
        val baseUrl = credentials?.activeBaseUrl.orEmpty()
        val absolute = ServerOrigin.resolve(baseUrl, rawUrl)
        val (authName, authVal) = authHeaderPair(credentials)
        return RustOpenMediaRequest(
            itemId = itemId,
            url = absolute,
            isHls = plan.isHls,
            isLocalFile = false,
            tier = plan.tier.wire,
            codecs = plan.hls?.codecs,
            sessionId = plan.sessionId ?: plan.hls?.sessionId,
            baseUrl = baseUrl.takeIf { it.isNotBlank() },
            authHeaderName = authName,
            authHeaderValue = authVal,
            startPositionMs = startPositionMs,
            hlsStartMs = plan.hlsStartMs ?: 0L,
            durationMs = plan.durationMs,
            preferSoftwareDecode = preferSoftwareDecode,
        )
    }

    /**
     * Build the single-item native queue entry for the Watch player (new
     * unified queue engine). Mirrors [buildRustOpenRequest] but emits the
     * queue-item contract, so the viewer's selected episode/video is loaded as
     * queue index 0 with title/artwork metadata for the native session.
     */
    fun buildRustQueueItem(
        itemId: Long,
        playback: PlaybackInfo?,
        localFilePath: String?,
        credentials: ServerCredentials?,
        startPositionMs: Long,
        preferSoftwareDecode: Boolean,
        title: String = "",
        artist: String = "",
        album: String = "",
        coverUrl: String? = null,
    ): RustQueueItem? {
        val baseUrl = credentials?.activeBaseUrl.orEmpty()
        val resolvedCover = coverUrl?.takeIf { it.isNotBlank() }?.let { cover ->
            if (cover.startsWith("http://") || cover.startsWith("https://")) {
                cover
            } else {
                ServerOrigin.resolve(baseUrl, cover)
            }
        }
        if (!localFilePath.isNullOrBlank()) {
            return RustQueueItem(
                itemId = itemId,
                url = localFilePath,
                isHls = false,
                isLocalFile = true,
                title = title,
                artist = artist,
                album = album,
                coverUrl = resolvedCover,
                durationMs = playback?.durationMs ?: 0L,
                tier = "offline_direct_play",
                startPositionMs = startPositionMs.coerceAtLeast(0L),
                hlsStartMs = 0L,
                preferSoftwareDecode = preferSoftwareDecode,
            )
        }
        val plan = playback ?: return null
        val rawUrl = plan.streamUrl ?: return null
        val absolute = ServerOrigin.resolve(baseUrl, rawUrl)
        val (authName, authVal) = authHeaderPair(credentials)
        return RustQueueItem(
            itemId = itemId,
            url = absolute,
            isHls = plan.isHls,
            isLocalFile = false,
            title = title,
            artist = artist,
            album = album,
            coverUrl = resolvedCover,
            durationMs = plan.durationMs,
            tier = plan.tier.wire,
            codecs = plan.hls?.codecs,
            sessionId = plan.sessionId ?: plan.hls?.sessionId,
            baseUrl = baseUrl.takeIf { it.isNotBlank() },
            authHeaderName = authName,
            authHeaderValue = authVal,
            csrfToken = credentials?.csrfToken?.takeIf { it.isNotBlank() },
            startPositionMs = startPositionMs.coerceAtLeast(0L),
            hlsStartMs = plan.hlsStartMs ?: 0L,
            preferSoftwareDecode = preferSoftwareDecode,
        )
    }

    /** Single-item `set_queue` command with autoplay (Watch native open + episode switch). */
    fun buildRustWatchQueueCommand(
        itemId: Long,
        playback: PlaybackInfo?,
        localFilePath: String?,
        credentials: ServerCredentials?,
        startPositionMs: Long,
        preferSoftwareDecode: Boolean,
        title: String = "",
        artist: String = "",
        album: String = "",
        coverUrl: String? = null,
    ): RustQueueCommand? {
        val item = buildRustQueueItem(
            itemId = itemId,
            playback = playback,
            localFilePath = localFilePath,
            credentials = credentials,
            startPositionMs = startPositionMs,
            preferSoftwareDecode = preferSoftwareDecode,
            title = title,
            artist = artist,
            album = album,
            coverUrl = coverUrl,
        ) ?: return null
        return RustQueueCommand.setQueue(items = listOf(item), startIndex = 0, autoplay = true)
    }

    /**
     * Open one Watch item on the native engine: prefer the unified queue API
     * (`set_queue` with the selected item at index 0 + autoplay, which also
     * switches the single-item queue when the episode changes) and fall back
     * to legacy `nativeOpen` only when the queue command is rejected (older
     * `.so` during migration). Applies the playback rate and starts playback.
     */
    fun openNativeWatch(
        handle: Long,
        itemId: Long,
        playback: PlaybackInfo?,
        localFilePath: String?,
        credentials: ServerCredentials?,
        startPositionMs: Long,
        preferSoftwareDecode: Boolean,
        rate: Float,
        title: String = "",
        artist: String = "",
        album: String = "",
        coverUrl: String? = null,
    ): Boolean {
        if (handle <= 0L) return false
        val queued = buildRustWatchQueueCommand(
            itemId = itemId,
            playback = playback,
            localFilePath = localFilePath,
            credentials = credentials,
            startPositionMs = startPositionMs,
            preferSoftwareDecode = preferSoftwareDecode,
            title = title,
            artist = artist,
            album = album,
            coverUrl = coverUrl,
        )?.let { RustPlayerBridge.queueCommandSafe(handle, it) } == true
        if (!queued) {
            val legacy = buildRustOpenRequest(
                itemId = itemId,
                playback = playback,
                localFilePath = localFilePath,
                credentials = credentials,
                startPositionMs = startPositionMs,
                preferSoftwareDecode = preferSoftwareDecode,
            ) ?: return false
            if (!RustPlayerBridge.openSafe(handle, legacy)) return false
        }
        RustPlayerBridge.setRateSafe(handle, rate)
        RustPlayerBridge.playSafe(handle)
        return true
    }

    /** Replay the current single-item Watch queue from the start after the engine reported `ended`. */
    fun replayNativeWatch(handle: Long): Boolean =
        RustPlayerBridge.queueCommandSafe(handle, RustQueueCommand.playIndex(0))

    /** Watch-native poll-loop view of a Rust snapshot (new queue fields + `loading`/`error` states). */
    data class NativeWatchSnapshot(
        val positionMs: Long,
        val durationMs: Long,
        val bufferedAheadMs: Long,
        val isPlaying: Boolean,
        val isBuffering: Boolean,
        val isEnded: Boolean,
        val error: String?,
        val queueIndex: Int,
        val queueLen: Int,
    )

    /**
     * Pure snapshot mapping for the Watch native branch: treats `loading` as
     * buffering (new engine state), maps `error` state/`error` text to a
     * user-visible error string and keeps the plan duration as a fallback when
     * the snapshot reports 0 during startup. `queueIndex`/`queueLen` expose the
     * single-item queue selection for callers that switch episodes.
     */
    fun nativeWatchSnapshot(snapshot: RustPlayerSnapshot, fallbackDurationMs: Long = 0L): NativeWatchSnapshot {
        val state = snapshot.state.trim().lowercase()
        val snapshotError = snapshot.error?.takeIf { it.isNotBlank() }
        return NativeWatchSnapshot(
            positionMs = snapshot.positionMs.coerceAtLeast(0L),
            durationMs = snapshot.durationMs.takeIf { it > 0L }
                ?: fallbackDurationMs.takeIf { it > 0L }
                ?: 0L,
            bufferedAheadMs = snapshot.bufferedAheadMs.coerceAtLeast(0L),
            isPlaying = state == "playing",
            isBuffering = state == "buffering" || state == "opening" || state == "loading",
            isEnded = state == "ended",
            error = snapshotError ?: if (state == "error") "Playback error" else null,
            queueIndex = snapshot.queueIndex,
            queueLen = snapshot.queueLen,
        )
    }

    /** Next rung on the deterministic recovery ladder, or null when exhausted. */
    fun nextFallbackRung(current: PlaybackFallbackRung, isLocalFile: Boolean): PlaybackFallbackRung? {
        if (isLocalFile) {
            return if (current == PlaybackFallbackRung.DirectPlayHw) PlaybackFallbackRung.DirectPlaySw else null
        }
        return when (current) {
            PlaybackFallbackRung.DirectPlayHw -> PlaybackFallbackRung.DirectPlaySw
            PlaybackFallbackRung.DirectPlaySw -> PlaybackFallbackRung.HlsRemux
            PlaybackFallbackRung.HlsRemux -> PlaybackFallbackRung.HlsHwTranscode
            PlaybackFallbackRung.HlsHwTranscode -> PlaybackFallbackRung.HlsSwTranscode
            PlaybackFallbackRung.HlsSwTranscode -> null
        }
    }

    /**
     * Compute true media timeline position: Direct Play uses `playerPositionMs`,
     * whereas mid-file HLS sessions start their playlist at 0s relative to
     * `hlsStartMs`.
     */
    fun computeAbsolutePositionMs(
        isHls: Boolean,
        hlsStartMs: Long,
        playerPositionMs: Long,
        durationMs: Long,
    ): Long {
        val raw = if (isHls && hlsStartMs > 0L) hlsStartMs + playerPositionMs.coerceAtLeast(0L) else playerPositionMs.coerceAtLeast(0L)
        return if (durationMs > 0L) raw.coerceIn(0L, durationMs) else raw
    }

    /** Guard against overwriting real resume progress with 0ms after a decoder error. */
    fun shouldReportProgress(
        positionMs: Long,
        durationMs: Long,
        hadPlaybackError: Boolean,
        lastKnownGoodPositionMs: Long,
    ): Boolean {
        if (positionMs < 0L || durationMs <= 0L) return false
        if (hadPlaybackError && positionMs < 3_000L && lastKnownGoodPositionMs >= 5_000L) return false
        return true
    }

    /** HTTP headers for ExoPlayer's data source: auth pinned to the origin. */
    fun authHeaders(credentials: ServerCredentials?): Map<String, String> {
        val (name, value) = authHeaderPair(credentials)
        return if (name != null && value != null) mapOf(name to value) else emptyMap()
    }

    fun authHeaderPair(credentials: ServerCredentials?): Pair<String?, String?> =
        AuthHeaders.authHeaderPair(credentials) ?: (null to null)

    /** The default subtitle chosen when playback starts, honoring user selection mode & preferred language. */
    fun defaultSubtitle(
        playback: PlaybackInfo,
        prefs: SubtitlePrefs = SubtitlePrefs(),
    ): SubtitleTrackDto? = defaultSubtitle(playback, prefs.selectionMode, prefs.preferredLanguage)

    /** Pure-JVM overload used by the planner tests and preference callers. */
    fun defaultSubtitle(
        playback: PlaybackInfo,
        selectionMode: SubtitleSelectionMode,
        preferredLanguage: String,
    ): SubtitleTrackDto? {
        // Image-based tracks need a server burn-in transcode and are only
        // selected explicitly, matching the planner's auto-selection rules.
        val tracks = playback.subtitleTracks.filterNot { it.requiresBurnIn }
        if (tracks.isEmpty()) return null
        fun matchesLang(t: SubtitleTrackDto): Boolean =
            LanguageTags.matches(t.language, preferredLanguage)
        return when (selectionMode) {
            SubtitleSelectionMode.None -> null
            SubtitleSelectionMode.ForcedOnly ->
                tracks.firstOrNull { it.isForced && matchesLang(it) }
                    ?: tracks.firstOrNull { it.isForced }
            SubtitleSelectionMode.Always ->
                tracks.firstOrNull { matchesLang(it) }
                    ?: tracks.firstOrNull { it.isDefault }
                    ?: tracks.firstOrNull()
            SubtitleSelectionMode.Smart, SubtitleSelectionMode.Default ->
                tracks.firstOrNull { matchesLang(it) && it.isDefault }
                    ?: tracks.firstOrNull { matchesLang(it) }
                    ?: tracks.firstOrNull { it.isDefault }
                    ?: tracks.firstOrNull { it.isForced }
        }
    }

    /**
     * Whether changing between [current] and [next] requires a new server
     * plan: image-based subtitles can only be shown via burn-in transcode, and
     * leaving one must renegotiate back to a non-burn-in stream.
     */
    fun requiresBurnInPlanChange(current: SubtitleTrackDto?, next: SubtitleTrackDto?): Boolean =
        current?.requiresBurnIn == true || next?.requiresBurnIn == true

    /** Find the current intro/recap segment for the Skip Intro pill, if the playhead is inside it. */
    fun activeIntroSegment(playback: PlaybackInfo, positionMs: Long): WatchSegmentDto? {
        val segment = playback.introSegment ?: return null
        val end = segment.endMs
        return if (positionMs >= segment.startMs && positionMs < end - 1_000L) segment else null
    }

    /** Current chapter for the player HUD (last chapter whose start <= position). */
    fun currentChapter(playback: PlaybackInfo, positionMs: Long): WatchChapterDto? {
        return playback.chapters.lastOrNull { it.startMs <= positionMs } ?: playback.chapters.firstOrNull()
    }

    /** Next chapter start after the current position (for the "Next chapter" control). */
    fun nextChapterStart(playback: PlaybackInfo, positionMs: Long): Long? {
        return playback.chapters.firstOrNull { it.startMs > positionMs + 500L }?.startMs
    }
}
