package dev.vundabar.mobile.core.rust

import android.view.Surface
import dev.vundabar.mobile.core.network.dto.VundabarJson
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/**
 * JNI bridge to the in-house native Rust backend (`libvundabar_mobile_core.so`):
 * SQLite WAL Watch download store + resumable HTTP/2 Range downloader.
 *
 * Loads the native library lazily and exposes [isNativeLoaded] so JVM tests and
 * fallback environments degrade gracefully without `UnsatisfiedLinkError`.
 */
object RustBackendBridge {
    val isNativeLoaded: Boolean = runCatching {
        System.loadLibrary("vundabar_mobile_core")
        true
    }.getOrDefault(false)

    @JvmStatic
    external fun nativeInitStore(dbPath: String): Boolean

    @JvmStatic
    external fun nativeListWatchDownloads(): String

    @JvmStatic
    external fun nativeStartWatchDownload(requestJson: String): String

    @JvmStatic
    external fun nativeDeleteWatchDownload(itemId: Long): Boolean

    fun initStoreSafe(dbPath: String): Boolean =
        if (isNativeLoaded) runCatching { nativeInitStore(dbPath) }.getOrDefault(false) else false

    fun listWatchDownloadsSafe(): List<RustWatchDownloadRecord> {
        if (!isNativeLoaded) return emptyList()
        return runCatching {
            VundabarJson.decodeFromString<List<RustWatchDownloadRecord>>(nativeListWatchDownloads())
        }.getOrDefault(emptyList())
    }

    fun startWatchDownloadSafe(req: RustStartDownloadRequest): RustWatchDownloadRecord? {
        if (!isNativeLoaded) return null
        val json = VundabarJson.encodeToString(RustStartDownloadRequest.serializer(), req)
        return runCatching {
            val raw = nativeStartWatchDownload(json)
            if (raw.contains("\"error\"")) null
            else VundabarJson.decodeFromString<RustWatchDownloadRecord>(raw)
        }.getOrNull()
    }

    fun deleteWatchDownloadSafe(itemId: Long): Boolean =
        if (isNativeLoaded) runCatching { nativeDeleteWatchDownload(itemId) }.getOrDefault(false) else false
}

/**
 * JNI bridge to the in-house native Rust player (`RustPlayerEngine`):
 * pure-Rust MKV/MP4/HLS demuxer + Android NDK `AMediaCodec` / `ANativeWindow` /
 * `AAudio` pipeline + subtitle cue engine.
 */
object RustPlayerBridge {
    val isNativeLoaded: Boolean get() = RustBackendBridge.isNativeLoaded

    @JvmStatic
    external fun nativeCreate(): Long

    @JvmStatic
    external fun nativeSetSurface(handle: Long, surface: Surface?)

    @JvmStatic
    external fun nativeOpen(handle: Long, requestJson: String): Boolean

    @JvmStatic
    external fun nativePlay(handle: Long)

    @JvmStatic
    external fun nativePause(handle: Long)

    @JvmStatic
    external fun nativeSeek(handle: Long, positionMs: Long)

    @JvmStatic
    external fun nativeSetRate(handle: Long, rate: Float)

    @JvmStatic
    external fun nativeSetVolume(handle: Long, volume: Float)

    @JvmStatic
    external fun nativeSelectAudioTrack(handle: Long, trackNumber: Int): Boolean

    @JvmStatic
    external fun nativeLoadSubtitles(handle: Long, trackNumber: Int, rawText: String?)

    @JvmStatic
    external fun nativeSnapshot(handle: Long): String

    @JvmStatic
    external fun nativeDestroy(handle: Long)

    fun createSafe(): Long = if (isNativeLoaded) runCatching { nativeCreate() }.getOrDefault(0L) else 0L

    fun openSafe(handle: Long, request: RustOpenMediaRequest): Boolean {
        if (!isNativeLoaded || handle <= 0L) return false
        val json = VundabarJson.encodeToString(RustOpenMediaRequest.serializer(), request)
        return runCatching { nativeOpen(handle, json) }.getOrDefault(false)
    }

    fun snapshotSafe(handle: Long): RustPlayerSnapshot? {
        if (!isNativeLoaded || handle <= 0L) return null
        return runCatching {
            VundabarJson.decodeFromString<RustPlayerSnapshot>(nativeSnapshot(handle))
        }.getOrNull()
    }
}

@Serializable
data class RustWatchDownloadRecord(
    @SerialName("item_id") val itemId: Long = 0,
    @SerialName("media_file_id") val mediaFileId: Long = 0,
    val title: String = "",
    @SerialName("quality_label") val qualityLabel: String = "Original",
    @SerialName("file_path") val filePath: String = "",
    @SerialName("total_bytes") val totalBytes: Long = 0,
    @SerialName("downloaded_bytes") val downloadedBytes: Long = 0,
    val etag: String? = null,
    val status: String = "queued",
    @SerialName("updated_at") val updatedAt: Long = 0,
) {
    val progressPct: Float
        get() = if (totalBytes > 0) (downloadedBytes.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f) else 0f
}

@Serializable
data class RustStartDownloadRequest(
    @SerialName("item_id") val itemId: Long,
    @SerialName("media_file_id") val mediaFileId: Long,
    val title: String,
    val url: String,
    @SerialName("quality_label") val qualityLabel: String,
    @SerialName("dest_path") val destPath: String,
    @SerialName("auth_header_name") val authHeaderName: String? = null,
    @SerialName("auth_header_value") val authHeaderValue: String? = null,
)

@Serializable
data class RustOpenMediaRequest(
    @SerialName("item_id") val itemId: Long,
    val url: String,
    @SerialName("is_hls") val isHls: Boolean,
    @SerialName("is_local_file") val isLocalFile: Boolean,
    val tier: String? = null,
    val codecs: String? = null,
    @SerialName("session_id") val sessionId: String? = null,
    @SerialName("base_url") val baseUrl: String? = null,
    @SerialName("auth_header_name") val authHeaderName: String? = null,
    @SerialName("auth_header_value") val authHeaderValue: String? = null,
    @SerialName("csrf_token") val csrfToken: String? = null,
    @SerialName("start_position_ms") val startPositionMs: Long = 0,
    @SerialName("hls_start_ms") val hlsStartMs: Long = 0,
    @SerialName("duration_ms") val durationMs: Long = 0,
    @SerialName("prefer_software_decode") val preferSoftwareDecode: Boolean = false,
)

@Serializable
data class RustActiveSubtitleCue(
    @SerialName("start_ms") val startMs: Long = 0,
    @SerialName("end_ms") val endMs: Long = 0,
    val text: String = "",
)

@Serializable
data class RustPlayerSnapshot(
    val state: String = "idle",
    @SerialName("position_ms") val positionMs: Long = 0,
    @SerialName("duration_ms") val durationMs: Long = 0,
    @SerialName("buffered_ms") val bufferedMs: Long = 0,
    @SerialName("buffered_ahead_ms") val bufferedAheadMs: Long = 0,
    val rate: Float = 1f,
    val volume: Float = 1f,
    val muted: Boolean = false,
    @SerialName("video_width") val videoWidth: Int = 0,
    @SerialName("video_height") val videoHeight: Int = 0,
    @SerialName("video_codec") val videoCodec: String = "",
    @SerialName("audio_codec") val audioCodec: String = "",
    val tier: String = "",
    @SerialName("fallback_rung") val fallbackRung: String = "direct_play_hw",
    @SerialName("hls_session_id") val hlsSessionId: String? = null,
    @SerialName("dropped_frames") val droppedFrames: Long = 0,
    @SerialName("active_subtitles") val activeSubtitles: List<RustActiveSubtitleCue> = emptyList(),
    val error: String? = null,
    @SerialName("surface_attached") val surfaceAttached: Boolean = false,
    @SerialName("using_native_ndk") val usingNativeNdk: Boolean = false,
)
