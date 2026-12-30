package dev.vundabar.mobile.core.sync

import dev.vundabar.mobile.core.network.dto.ReadProgressDto
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.ReaderKind
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.network.dto.WatchProgressDto
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerialName

/** Space discriminator for queued offline progress. */
@Serializable
enum class SyncSpace(val wire: String) {
    @SerialName("watch")
    Watch("watch"),

    @SerialName("read")
    Read("read");

    companion object {
        fun fromWire(raw: String?): SyncSpace =
            entries.firstOrNull { it.wire == raw } ?: Read
    }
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
 * Timestamps are Unix milliseconds compared strictly: when the server's
 * `updated_at` is strictly greater than the local queue timestamp
 * (`local_ts < server_updated_at`), the server state wins and the queued
 * mutation is dropped. Equal or newer local timestamps are posted atomically.
 */
object ProgressReconciler {
    fun effectiveClientTimestamp(clientUpdatedAt: Long?, queuedAt: Long): Long =
        clientUpdatedAt?.takeIf { it > 0L } ?: queuedAt

    fun shouldRemovePending(existingQueuedAt: Long, maxQueuedAt: Long): Boolean =
        existingQueuedAt <= maxQueuedAt

    fun decide(queuedAtMs: Long, serverUpdatedAtMs: Long): SyncDecision {
        if (queuedAtMs <= 0L) return SyncDecision.DropStale
        if (serverUpdatedAtMs <= 0L) return SyncDecision.PostQueued
        return if (serverUpdatedAtMs > queuedAtMs) {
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

/** Event emitted when an atomic progress POST finds a strictly newer server state. */
sealed interface ProgressResolution {
    val entryId: Long

    data class WatchServerOverwrote(
        override val entryId: Long,
        val progress: WatchProgressDto,
    ) : ProgressResolution

    data class ReadServerOverwrote(
        override val entryId: Long,
        val progress: ReadProgressDto,
    ) : ProgressResolution
}

/** Pure batching and conflict-detection policy shared by readers, player, and sync. */
object ProgressBatchPolicy {
    const val READ_PAGE_BATCH_SIZE = 3
    const val MEDIA_INTERVAL_MS = 15_000L
    const val SCROLL_BLOCK_BATCH_SIZE = 3

    fun shouldFlushRead(
        turnsSinceFlush: Int,
        nowMs: Long,
        lastFlushAtMs: Long,
        scrollMode: Boolean,
        force: Boolean,
    ): Boolean {
        if (force) return true
        val threshold = if (scrollMode) SCROLL_BLOCK_BATCH_SIZE else READ_PAGE_BATCH_SIZE
        if (turnsSinceFlush >= threshold) return true
        return scrollMode && nowMs - lastFlushAtMs >= MEDIA_INTERVAL_MS
    }

    fun shouldFlushWatch(
        nowMs: Long,
        lastFlushAtMs: Long,
        force: Boolean,
    ): Boolean = force || lastFlushAtMs <= 0L || nowMs - lastFlushAtMs >= MEDIA_INTERVAL_MS

    fun isServerOverwrite(
        sentClientUpdatedAtMs: Long,
        returnedUpdatedAtMs: Long,
    ): Boolean = sentClientUpdatedAtMs > 0L && returnedUpdatedAtMs > sentClientUpdatedAtMs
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

    /** User-facing summary of this replay pass, with optional trailing telemetry suffix. */
    fun toUserMessage(suffix: String = ""): String = when {
        remaining == 0 && replayed + droppedStale == 0 -> "All caught up$suffix."
        else -> "Synced $replayed change(s)" +
            (if (droppedStale > 0) ", kept $droppedStale newer server value(s)" else "") +
            (if (remaining > 0) ", $remaining still queued" else "") +
            "$suffix."
    }
}

/** Snapshot of what is available offline (used by Settings/Reader badges). */
@Serializable
data class DownloadedWork(
    @SerialName("work_id")
    val workId: Long,
    val title: String = "",
    @SerialName("reader_kind")
    val readerKind: String = ReaderKind.FixedPage.wire,
    @SerialName("downloaded_at")
    val downloadedAt: Long = 0,
    @SerialName("page_count")
    val pageCount: Int = 0,
    @SerialName("chapter_count")
    val chapterCount: Int = 0,
)
