package dev.vundabar.mobile.core.network.dto

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** One Watch progress mutation in a batched `POST /api/v1/sync/progress` request. */
@Serializable
data class SyncWatchEntry(
    @SerialName("item_id")
    val itemId: Long,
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

/** One Read progress mutation in a batched `POST /api/v1/sync/progress` request. */
@Serializable
data class SyncReadEntry(
    @SerialName("work_id")
    val workId: Long,
    @SerialName("chapter_idx")
    val chapterIdx: Long? = null,
    @SerialName("block_idx")
    val blockIdx: Long? = null,
    @SerialName("char_offset")
    val charOffset: Long? = null,
    val pct: Double? = null,
    @SerialName("page_idx")
    val pageIdx: Long? = null,
    @SerialName("client_updated_at")
    val clientUpdatedAt: Long? = null,
    @SerialName("force_reset")
    val forceReset: Boolean? = null,
)

/** Request body for `POST /api/v1/sync/progress`. */
@Serializable
data class SyncProgressRequest(
    val watch: List<SyncWatchEntry> = emptyList(),
    val read: List<SyncReadEntry> = emptyList(),
    @SerialName("pull_since_ms")
    val pullSinceMs: Long? = null,
    @SerialName("pull_limit")
    val pullLimit: Int? = null,
)

/** Per-entry outcome returned by `POST /api/v1/sync/progress`. */
@Serializable
enum class SyncEntryStatus {
    @SerialName("accepted")
    Accepted,

    @SerialName("kept_server")
    KeptServer,

    @SerialName("not_found")
    NotFound,

    @SerialName("forbidden")
    Forbidden,

    @SerialName("invalid")
    Invalid,
}

@Serializable
data class SyncWatchOutcome(
    @SerialName("item_id")
    val itemId: Long,
    val status: SyncEntryStatus,
    val progress: WatchProgressDto? = null,
)

@Serializable
data class SyncReadOutcome(
    @SerialName("work_id")
    val workId: Long,
    val status: SyncEntryStatus,
    val progress: ReadProgressDto? = null,
)

@Serializable
data class SyncWatchItem(
    @SerialName("item_id")
    val itemId: Long,
    val progress: WatchProgressDto,
)

@Serializable
data class SyncReadItem(
    @SerialName("work_id")
    val workId: Long,
    val progress: ReadProgressDto,
)

/** Response body for `POST /api/v1/sync/progress`. */
@Serializable
data class SyncProgressResponse(
    @SerialName("server_time_ms")
    val serverTimeMs: Long = 0,
    val watch: List<SyncWatchOutcome> = emptyList(),
    val read: List<SyncReadOutcome> = emptyList(),
    @SerialName("pulled_watch")
    val pulledWatch: List<SyncWatchItem> = emptyList(),
    @SerialName("pulled_read")
    val pulledRead: List<SyncReadItem> = emptyList(),
)

/** Compact telemetry snapshot for the most recent sync pass. */
data class SyncStats(
    val compressedBytes: Int = 0,
    val rawBytes: Int = 0,
    val durationMs: Long = 0,
    val usedLz4Ring: Boolean = false,
)
