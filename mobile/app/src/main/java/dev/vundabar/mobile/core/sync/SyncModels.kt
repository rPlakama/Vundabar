package dev.vundabar.mobile.core.sync

import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerialName

/** Space discriminator for queued offline progress. */
@Serializable
enum class SyncSpace(val wire: String) {
    @SerialName("watch")
    Watch("watch"),

    @SerialName("read")
    Read("read"),
}

/**
 * One pending offline progress mutation (latest state per space+entry; the
 * queue dedupes by overwriting the previous payload for the same entry).
 */
@Serializable
data class QueuedProgress(
    val space: SyncSpace,
    @SerialName("entry_id")
    val entryId: Long,
    @SerialName("payload_json")
    val payloadJson: String,
    @SerialName("queued_at")
    val queuedAt: Long,
)

/** Decision for one queued mutation once connectivity returns. */
enum class SyncDecision {
    /** Queued mutation is newer than (or equal to) the server state: POST it. */
    PostQueued,

    /** Server already has newer progress: drop the queue entry, keep the server state. */
    DropStale,
}

/** A planned reconciliation step: the queue entry and what to do with it. */
data class SyncPlanEntry(
    val queued: QueuedProgress,
    val decision: SyncDecision,
    /** Server `updated_at` observed during reconciliation (0 when none). */
    val serverUpdatedAt: Long = 0,
)

/**
 * Pure reconciliation rules for offline progress (W6-M5).
 *
 * Timestamps are Unix milliseconds. Client and server clocks may drift a
 * little, so a server timestamp only wins when it is ahead of the local queue
 * timestamp by more than [CLOCK_SKEW_TOLERANCE_MS]. Otherwise the user's
 * offline action is considered the latest intent and is posted. This prevents
 * offline reading/watching from overwriting genuinely newer progress recorded
 * on another device, while a slightly fast server clock never discards the
 * user's offline progress.
 */
object ProgressReconciler {
    const val CLOCK_SKEW_TOLERANCE_MS: Long = 2_000L

    fun decide(queuedAtMs: Long, serverUpdatedAtMs: Long): SyncDecision {
        if (queuedAtMs <= 0L) return SyncDecision.DropStale
        if (serverUpdatedAtMs <= 0L) return SyncDecision.PostQueued
        return if (serverUpdatedAtMs > queuedAtMs + CLOCK_SKEW_TOLERANCE_MS) {
            SyncDecision.DropStale
        } else {
            SyncDecision.PostQueued
        }
    }

    /**
     * Build a deterministic plan: entries ordered by `queued_at` ascending
     * (oldest first), each with its decision based on the server timestamp
     * observed for that entry (or 0 when the item has no server progress).
     */
    fun plan(
        queued: List<QueuedProgress>,
        serverUpdatedAt: (QueuedProgress) -> Long,
    ): List<SyncPlanEntry> = queued
        .sortedWith(compareBy({ it.queuedAt }, { it.space.ordinal }, { it.entryId }))
        .map { entry ->
            val server = serverUpdatedAt(entry)
            SyncPlanEntry(entry, decide(entry.queuedAt, server), server)
        }

    /** Collapse duplicate queue entries, keeping the newest `queuedAt` per (space, entryId). */
    fun dedupe(entries: List<QueuedProgress>): List<QueuedProgress> {
        val latest = LinkedHashMap<Pair<SyncSpace, Long>, QueuedProgress>()
        for (entry in entries) {
            val key = entry.space to entry.entryId
            val existing = latest[key]
            if (existing == null || entry.queuedAt >= existing.queuedAt) {
                latest[key] = entry
            }
        }
        return latest.values.sortedWith(compareBy({ it.queuedAt }, { it.space.ordinal }, { it.entryId }))
    }
}

/** JSON codec for queued progress payloads (spaces differ in wire shape). */
object QueuedProgressCodec {
    fun encodeWatch(update: WatchProgressUpdate): String =
        VundabarJson.encodeToString(WatchProgressUpdate.serializer(), update)

    fun decodeWatch(payloadJson: String): WatchProgressUpdate? = runCatching {
        VundabarJson.decodeFromString(WatchProgressUpdate.serializer(), payloadJson)
    }.getOrNull()

    fun encodeRead(update: ReadProgressUpdate): String =
        VundabarJson.encodeToString(ReadProgressUpdate.serializer(), update)

    fun decodeRead(payloadJson: String): ReadProgressUpdate? = runCatching {
        VundabarJson.decodeFromString(ReadProgressUpdate.serializer(), payloadJson)
    }.getOrNull()
}

/** Summary of one offline replay pass. */
data class SyncFlushResult(
    val replayed: Int = 0,
    val droppedStale: Int = 0,
    val failed: Int = 0,
    val remaining: Int = 0,
) {
    val didWork: Boolean get() = replayed > 0 || droppedStale > 0 || failed > 0
}

/** Snapshot of what is available offline (used by Settings/Reader badges). */
@Serializable
data class DownloadedWork(
    @SerialName("work_id")
    val workId: Long,
    val title: String = "",
    @SerialName("reader_kind")
    val readerKind: String = "fixed_page",
    @SerialName("downloaded_at")
    val downloadedAt: Long = 0,
    @SerialName("page_count")
    val pageCount: Int = 0,
    @SerialName("chapter_count")
    val chapterCount: Int = 0,
)
