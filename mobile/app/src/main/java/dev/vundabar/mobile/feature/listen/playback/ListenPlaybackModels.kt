package dev.vundabar.mobile.feature.listen.playback

/**
 * Listen native audio playback contract models.
 *
 * Everything in this file is plain Kotlin (no Android imports) so queue math,
 * snapshot mapping and the controller state machine stay JVM-unit-testable.
 */

/** Repeat modes supported by the native queue contract (`off -> all -> one`). */
object ListenRepeat {
    const val OFF: String = "off"
    const val ALL: String = "all"
    const val ONE: String = "one"

    /** Canonical cycle order used by `cycle_repeat`. */
    val MODES: List<String> = listOf(OFF, ALL, ONE)

    /** Tolerant parse of a native snapshot/queue string; unknown values fall back to [OFF]. */
    fun normalize(raw: String?): String = when (raw?.trim()?.lowercase()) {
        ALL -> ALL
        ONE -> ONE
        else -> OFF
    }

    /** Next mode in `off -> all -> one -> off`. */
    fun cycle(current: String?): String {
        val index = MODES.indexOf(normalize(current))
        return MODES[(index + 1) % MODES.size]
    }
}

/** User-visible error labels surfaced through [ListenPlaybackState.error]. */
object ListenPlaybackErrors {
    const val NATIVE_UNAVAILABLE: String = "Native audio playback is unavailable on this build"
    const val ENGINE_START_FAILED: String = "Could not start the native audio engine"
    const val NATIVE_COMMAND_FAILED: String = "Native playback command failed"
    const val PLAYBACK_ERROR: String = "Playback error"
    const val SEEK_FAILED: String = "Could not seek playback"
    const val VOLUME_FAILED: String = "Could not change playback volume"
}

/**
 * One track in the Listen queue, as handed to [ListenPlaybackController].
 *
 * The first nine fields are the stable UI contract; the remaining optional
 * fields carry native-engine hints (HLS/tier/session/resume) for future
 * sources and are forwarded verbatim to the Rust queue item.
 */
data class ListenQueueTrack(
    val id: Long = 0L,
    val title: String = "",
    val artist: String = "",
    val album: String = "",
    val coverUrl: String? = null,
    val durationMs: Long = 0L,
    val url: String = "",
    val isLocalFile: Boolean = false,
    val isHls: Boolean = false,
    val mimeType: String? = null,
    val tier: String? = null,
    val codecs: String? = null,
    val sessionId: String? = null,
    val startPositionMs: Long = 0L,
    val hlsStartMs: Long = 0L,
    val preferSoftwareDecode: Boolean = false,
) {
    /** Cover URL as absolute URL when provided; relative URLs are resolved by the controller. */
    val hasCover: Boolean get() = !coverUrl.isNullOrBlank()
}

/**
 * Stable UI state for Listen playback.
 *
 * [queue] keeps the original item order (shuffle never reorders this list);
 * [currentIndex] is the index into [queue], mirrored from the native
 * `queue_index`. [isNative] is `false` when the native library is unavailable
 * or failed to initialise, in which case [error] explains the degradation.
 */
data class ListenPlaybackState(
    val queue: List<ListenQueueTrack> = emptyList(),
    val currentIndex: Int = -1,
    val current: ListenQueueTrack? = null,
    val isPlaying: Boolean = false,
    val isBuffering: Boolean = false,
    val positionMs: Long = 0L,
    val durationMs: Long = 0L,
    val shuffle: Boolean = false,
    val repeat: String = ListenRepeat.OFF,
    val error: String? = null,
    val isNative: Boolean = false,
    /** Optional human label for the queue source (album, playlist, search…). */
    val contextLabel: String? = null,
    /** `true` once the engine reported the queue finished without looping. */
    val isEnded: Boolean = false,
    /** `true` while the native engine reports an audio-only stream. */
    val isAudioOnly: Boolean = false,
)
