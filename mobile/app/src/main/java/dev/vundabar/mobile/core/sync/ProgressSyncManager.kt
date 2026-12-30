package dev.vundabar.mobile.core.sync

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.ReadProgressDto
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.SyncEntryStatus
import dev.vundabar.mobile.core.network.dto.SyncProgressRequest
import dev.vundabar.mobile.core.network.dto.SyncProgressResponse
import dev.vundabar.mobile.core.network.dto.SyncReadEntry
import dev.vundabar.mobile.core.network.dto.SyncStats
import dev.vundabar.mobile.core.network.dto.SyncWatchEntry
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.network.dto.WatchProgressDto
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.RequestBody.Companion.toRequestBody
import java.util.concurrent.atomic.AtomicLong
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * Fsync-backed local-first `TRACK_POOL` + atomic timestamp progress sync.
 *
 * - Every mutation is written ahead to SQLite (`PRAGMA synchronous = NORMAL`)
 *   before any network call so progress survives crashes, exit, and offline
 *   sessions.
 * - Online mutations and [flush] replay POST atomically with
 *   `client_updated_at` (no pre-POST `GET`). When the server returns a strictly
 *   newer `updated_at`, [resolutions] emits the authoritative server state
 *   (and cached Read detail is refreshed).
 * - Pool entries are deleted only when `queued_at <= sentQueuedAt`, so a newer
 *   write made while a POST is in flight is never discarded.
 */
@Singleton
class ProgressSyncManager @Inject constructor(
    @ApplicationContext private val context: Context,
    private val api: VundabarApi,
    private val store: OfflineStore,
    private val connectivity: ConnectivityMonitor,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mutex = Mutex()
    private val lastRecordedAt = AtomicLong(0L)

    private fun nextRecordedAt(preferred: Long? = null): Long {
        if (preferred != null && preferred > 0L) {
            lastRecordedAt.accumulateAndGet(preferred) { prev, next -> maxOf(prev, next) }
            return preferred
        }
        val now = System.currentTimeMillis()
        return lastRecordedAt.updateAndGet { prev -> if (now > prev) now else prev + 1L }
    }

    private val _pendingCount = MutableStateFlow(0)
    val pendingCount: StateFlow<Int> = _pendingCount.asStateFlow()

    private val _lastResult = MutableStateFlow<SyncFlushResult?>(null)
    val lastResult: StateFlow<SyncFlushResult?> = _lastResult.asStateFlow()

    private val _lastStats = MutableStateFlow<SyncStats?>(null)
    val lastStats: StateFlow<SyncStats?> = _lastStats.asStateFlow()

    private val _resolutions = MutableSharedFlow<ProgressResolution>(extraBufferCapacity = 32)
    val resolutions: SharedFlow<ProgressResolution> = _resolutions.asSharedFlow()

    init {
        // Initial count is refreshed lazily by the shell; no blocking DB read here.
    }

    /** Refresh the observable pending count from SQLite. */
    suspend fun refreshPendingCount(): Int {
        val count = store.pendingCount()
        _pendingCount.value = count
        return count
    }

    /**
     * Resolve any queued offline progress for `(space, entryId)` when opening
     * a reader/player. Prefers `clientUpdatedAt` over `queuedAt` (matching
     * [flush]), drops stale entries strictly older than [serverUpdatedAtMs],
     * and returns the winning pending payload (or `null`).
     */
    suspend fun <T : Any> resolvePendingOnOpen(
        space: SyncSpace,
        entryId: Long,
        serverUpdatedAtMs: Long,
        decode: (String) -> T?,
        clientTimestamp: (T) -> Long?,
    ): T? {
        val entry = when (space) {
            SyncSpace.Watch -> store.latestQueuedWatchEntry(entryId)
            SyncSpace.Read -> store.latestQueuedReadEntry(entryId)
        } ?: return null
        val payload = decode(entry.payloadJson) ?: return null
        val localTs = ProgressReconciler.effectiveClientTimestamp(clientTimestamp(payload), entry.queuedAt)
        val decision = ProgressReconciler.decide(queuedAtMs = localTs, serverUpdatedAtMs = serverUpdatedAtMs)
        if (decision == SyncDecision.PostQueued) return payload
        store.removePendingIfNotNewer(space, entryId, entry.queuedAt)
        refreshPendingCount()
        return null
    }

    /**
     * Local-first write-ahead watch progress report. Writes to the fsync
     * `TRACK_POOL` unconditionally, then attempts an atomic POST if online.
     * Returns `true` when accepted by the server, `false` when queued offline
     * or removed after 404. Other non-network API errors keep the pooled entry
     * and are rethrown to the caller.
     */
    suspend fun reportWatchProgress(
        itemId: Long,
        positionMs: Long,
        durationMs: Long?,
        watched: Boolean? = null,
        forceReset: Boolean? = null,
        clientUpdatedAt: Long? = null,
    ): Boolean {
        val recordedAt = nextRecordedAt(clientUpdatedAt)
        val update = WatchProgressUpdate(
            positionMs = positionMs,
            durationMs = durationMs,
            watched = watched,
            clientUpdatedAt = recordedAt,
            forceReset = forceReset,
        )
        return writeAheadAndSend(
            space = SyncSpace.Watch,
            entryId = itemId,
            recordedAt = recordedAt,
            enqueue = { store.enqueueWatchProgress(itemId, update, recordedAt) },
            send = { sendWatchAtomic(itemId, update, sentAt = recordedAt, poolQueuedAt = recordedAt) },
        )
    }

    /**
     * Local-first write-ahead read progress report (content anchor + page index).
     * Preserves caller-supplied positive `clientUpdatedAt`, otherwise stamps now.
     */
    suspend fun reportReadProgress(workId: Long, update: ReadProgressUpdate): Boolean {
        val recordedAt = nextRecordedAt(update.clientUpdatedAt)
        val stamped = if (update.clientUpdatedAt == recordedAt) update else update.copy(clientUpdatedAt = recordedAt)
        return writeAheadAndSend(
            space = SyncSpace.Read,
            entryId = workId,
            recordedAt = recordedAt,
            enqueue = { store.enqueueReadProgress(workId, stamped, recordedAt) },
            send = { sendReadAtomic(workId, stamped, sentAt = recordedAt, poolQueuedAt = recordedAt) },
        )
    }

    private suspend fun writeAheadAndSend(
        space: SyncSpace,
        entryId: Long,
        recordedAt: Long,
        enqueue: suspend () -> Unit,
        send: suspend () -> Unit,
    ): Boolean {
        enqueue()
        refreshPendingCount()
        if (!connectivity.online.value) {
            scheduleBackgroundSync()
            return false
        }
        return try {
            send()
            refreshPendingCount()
            true
        } catch (e: ApiException) {
            handleReportError(space, entryId, recordedAt, e)
        }
    }

    /**
     * Fire-and-forget watch progress submit running on the manager's
     * non-cancellable scope so ViewModel teardown never cancels a flush.
     * Captures the monotonic timestamp synchronously at the call site.
     */
    fun submitWatchProgressAsync(
        itemId: Long,
        positionMs: Long,
        durationMs: Long?,
        watched: Boolean? = null,
        forceReset: Boolean? = null,
    ) {
        val recordedAt = nextRecordedAt()
        scope.launch {
            try {
                reportWatchProgress(
                    itemId = itemId,
                    positionMs = positionMs,
                    durationMs = durationMs,
                    watched = watched,
                    forceReset = forceReset,
                    clientUpdatedAt = recordedAt,
                )
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Durable write-ahead entry remains in TRACK_POOL for retry.
            }
        }
    }

    /**
     * Fire-and-forget read progress submit running on the manager's
     * non-cancellable scope so ViewModel teardown never cancels a flush.
     * Captures the monotonic timestamp synchronously at the call site.
     */
    fun submitReadProgressAsync(workId: Long, update: ReadProgressUpdate) {
        val recordedAt = nextRecordedAt(update.clientUpdatedAt)
        val stamped = if (update.clientUpdatedAt == recordedAt) update else update.copy(clientUpdatedAt = recordedAt)
        scope.launch {
            try {
                reportReadProgress(workId, stamped)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Durable write-ahead entry remains in TRACK_POOL for retry.
            }
        }
    }

    private suspend fun handleReportError(
        space: SyncSpace,
        entryId: Long,
        recordedAt: Long,
        error: ApiException,
    ): Boolean = when {
        error.isNetwork -> {
            scheduleBackgroundSync()
            false
        }
        error.isNotFound -> {
            store.removePendingIfNotNewer(space, entryId, recordedAt)
            refreshPendingCount()
            store.checkpointIfDirty()
            false
        }
        else -> {
            // Keep the pooled entry intact and schedule retry so 401/5xx never drops progress.
            store.checkpointIfDirty()
            scheduleBackgroundSync()
            throw error
        }
    }

    suspend fun queueWatch(itemId: Long, update: WatchProgressUpdate) {
        val recordedAt = nextRecordedAt(update.clientUpdatedAt)
        val stamped = if (update.clientUpdatedAt == recordedAt) update else update.copy(clientUpdatedAt = recordedAt)
        enqueueAndSchedule { store.enqueueWatchProgress(itemId, stamped, recordedAt) }
    }

    suspend fun queueRead(workId: Long, update: ReadProgressUpdate) {
        val recordedAt = nextRecordedAt(update.clientUpdatedAt)
        val stamped = if (update.clientUpdatedAt == recordedAt) update else update.copy(clientUpdatedAt = recordedAt)
        enqueueAndSchedule { store.enqueueReadProgress(workId, stamped, recordedAt) }
    }

    private suspend fun enqueueAndSchedule(enqueue: suspend () -> Unit) {
        enqueue()
        refreshPendingCount()
        scheduleBackgroundSync()
    }

    /**
     * Cancel background sync and wipe pending queue + sync cursor when
     * switching servers so another server's IDs never collide.
     */
    suspend fun clearForAccountSwitch() {
        cancelBackgroundSync()
        scope.coroutineContext.cancelChildren()
        withContext(Dispatchers.IO) {
            mutex.withLock {
                store.clearPendingAndCursor()
                _pendingCount.value = 0
                _lastResult.value = null
                _lastStats.value = null
            }
        }
    }

    /**
     * Cancel background sync and clear the sync cursor on sign-out so the next
     * signed-in account performs a full initial pull.
     */
    suspend fun clearCursorOnSignOut() {
        cancelBackgroundSync()
        withContext(Dispatchers.IO) {
            mutex.withLock {
                store.clearSyncCursor()
                _lastResult.value = null
                _lastStats.value = null
            }
        }
    }

    /**
     * Synchronize the offline `TRACK_POOL` with the server in a single
     * LZ4-compressed bidirectional round-trip (`POST /api/v1/sync/progress`).
     * Falls back cleanly to serial atomic POSTs if the server returns 404/405.
     */
    suspend fun flush(pull: Boolean = true): SyncFlushResult = withContext(Dispatchers.IO) {
        mutex.withLock {
            val queued = store.pendingProgress()
            val pullSince = if (pull) store.syncCursorMs() ?: 0L else null
            if (queued.isEmpty() && pullSince == null) {
                _pendingCount.value = 0
                return@withLock SyncFlushResult()
            }
            val ringResult = try {
                syncViaRing(queued, pullSince)
            } catch (e: ApiException) {
                if (e.status == 404 || e.status == 405) {
                    if (queued.isEmpty()) SyncFlushResult() else flushSerialFallback(queued)
                } else {
                    val remaining = store.pendingCount()
                    _pendingCount.value = remaining
                    val res = SyncFlushResult(failed = queued.size.coerceAtLeast(1), remaining = remaining)
                    _lastResult.value = res
                    throw e
                }
            }
            _lastResult.value = ringResult
            if (ringResult.remaining == 0 && ringResult.didWork) {
                cancelBackgroundSync()
            }
            ringResult
        }
    }

    private suspend fun syncViaRing(
        queued: List<QueuedProgress>,
        pullSinceMs: Long?,
    ): SyncFlushResult {
        val startNs = System.nanoTime()
        val invalidToDelete = mutableListOf<OfflineDatabase.PendingKey>()
        val watchEntries = mutableListOf<SyncWatchEntry>()
        val watchMeta = mutableMapOf<Long, Pair<Long, Long>>() // itemId -> (queuedAt, sentAt)
        val readEntries = mutableListOf<SyncReadEntry>()
        val readMeta = mutableMapOf<Long, Pair<Long, Long>>() // workId -> (queuedAt, sentAt)
        var droppedStale = 0
        var replayed = 0
        var failed = 0

        for (entry in queued) {
            if (entry.queuedAt <= 0L) {
                invalidToDelete += OfflineDatabase.PendingKey(entry.space, entry.entryId, entry.queuedAt)
                droppedStale += 1
                continue
            }
            when (entry.space) {
                SyncSpace.Watch -> {
                    val payload = QueuedProgressCodec.decodeWatch(entry.payloadJson)
                    if (payload == null) {
                        invalidToDelete += OfflineDatabase.PendingKey(entry.space, entry.entryId, entry.queuedAt)
                        droppedStale += 1
                    } else {
                        val sentAt = ProgressReconciler.effectiveClientTimestamp(payload.clientUpdatedAt, entry.queuedAt)
                        watchEntries += SyncWatchEntry(
                            itemId = entry.entryId,
                            positionMs = payload.positionMs,
                            durationMs = payload.durationMs,
                            watched = payload.watched,
                            clientUpdatedAt = sentAt,
                            forceReset = payload.forceReset,
                        )
                        watchMeta[entry.entryId] = entry.queuedAt to sentAt
                    }
                }
                SyncSpace.Read -> {
                    val payload = QueuedProgressCodec.decodeRead(entry.payloadJson)
                    if (payload == null) {
                        invalidToDelete += OfflineDatabase.PendingKey(entry.space, entry.entryId, entry.queuedAt)
                        droppedStale += 1
                    } else {
                        val sentAt = ProgressReconciler.effectiveClientTimestamp(payload.clientUpdatedAt, entry.queuedAt)
                        readEntries += SyncReadEntry(
                            workId = entry.entryId,
                            chapterIdx = payload.chapterIdx,
                            blockIdx = payload.blockIdx,
                            charOffset = payload.charOffset,
                            pct = payload.pct,
                            pageIdx = payload.pageIdx,
                            clientUpdatedAt = sentAt,
                            forceReset = payload.forceReset,
                        )
                        readMeta[entry.entryId] = entry.queuedAt to sentAt
                    }
                }
            }
        }

        if (invalidToDelete.isNotEmpty()) {
            store.removePendingBatch(invalidToDelete)
        }

        val watchChunks = watchEntries.chunked(MAX_SYNC_ENTRIES_PER_SPACE)
        val readChunks = readEntries.chunked(MAX_SYNC_ENTRIES_PER_SPACE)
        val chunkCount = maxOf(watchChunks.size, readChunks.size, if (pullSinceMs != null) 1 else 0)

        val queuedWatchIds = watchMeta.keys
        val queuedReadIds = readMeta.keys
        var totalRawBytes = 0
        var totalCompressedBytes = 0
        var lastServerTimeMs = 0L
        var pullComplete = false

        for (chunkIdx in 0 until chunkCount) {
            val isLastChunk = chunkIdx == chunkCount - 1
            val chunkPullSince = if (isLastChunk) pullSinceMs else null
            val chunkPullLimit = if (chunkPullSince != null) DEFAULT_PULL_LIMIT else null
            val requestDto = SyncProgressRequest(
                watch = watchChunks.getOrElse(chunkIdx) { emptyList() },
                read = readChunks.getOrElse(chunkIdx) { emptyList() },
                pullSinceMs = chunkPullSince,
                pullLimit = chunkPullLimit,
            )
            val rawReqBytes = VundabarJson.encodeToString(SyncProgressRequest.serializer(), requestDto)
                .toByteArray(Charsets.UTF_8)
            val compressedReq = Lz4BlockCodec.compressPrependSize(rawReqBytes)
            if (compressedReq.size > MAX_COMPRESSED_REQUEST_BYTES) {
                throw ApiException(
                    code = "payload_too_large",
                    message = "Sync payload exceeds ${MAX_COMPRESSED_REQUEST_BYTES / (1024 * 1024)} MiB limit.",
                    status = 413,
                )
            }
            val body = compressedReq.toRequestBody(Lz4BlockCodec.CONTENT_TYPE.toMediaType())

            val compressedResp = api.syncProgressRaw(body = body).use { it.bytes() }
            val rawRespBytes = Lz4BlockCodec.decompressSizePrepended(compressedResp)
            val response = VundabarJson.decodeFromString(
                SyncProgressResponse.serializer(),
                String(rawRespBytes, Charsets.UTF_8),
            )
            totalRawBytes += rawReqBytes.size + rawRespBytes.size
            totalCompressedBytes += compressedReq.size + compressedResp.size

            // Re-read current pending entries once per chunk so newer in-flight
            // writes are never clobbered by _resolutions or read cache updates.
            val currentPending = store.pendingProgress()
            val latestQueuedAt = HashMap<Pair<SyncSpace, Long>, Long>(currentPending.size)
            val latestLocalTs = HashMap<Pair<SyncSpace, Long>, Long>(currentPending.size)
            for (p in currentPending) {
                val key = p.space to p.entryId
                latestQueuedAt[key] = p.queuedAt
                val clientTs = when (p.space) {
                    SyncSpace.Watch -> QueuedProgressCodec.decodeWatch(p.payloadJson)?.clientUpdatedAt
                    SyncSpace.Read -> QueuedProgressCodec.decodeRead(p.payloadJson)?.clientUpdatedAt
                }
                latestLocalTs[key] = ProgressReconciler.effectiveClientTimestamp(clientTs, p.queuedAt)
            }

            val chunkToDelete = mutableListOf<OfflineDatabase.PendingKey>()
            val readCacheUpdates = mutableListOf<Pair<Long, ReadProgressDto>>()

            val watchCounts = applySyncOutcomes(
                space = SyncSpace.Watch,
                outcomes = response.watch,
                meta = watchMeta,
                latestQueuedAt = latestQueuedAt,
                chunkToDelete = chunkToDelete,
                entryIdOf = { it.itemId },
                statusOf = { it.status },
                onKeptServer = { itemId, outcome ->
                    outcome.progress?.let {
                        _resolutions.tryEmit(ProgressResolution.WatchServerOverwrote(itemId, it))
                    }
                },
            )
            replayed += watchCounts.replayed
            droppedStale += watchCounts.droppedStale
            failed += watchCounts.failed

            val readCounts = applySyncOutcomes(
                space = SyncSpace.Read,
                outcomes = response.read,
                meta = readMeta,
                latestQueuedAt = latestQueuedAt,
                chunkToDelete = chunkToDelete,
                entryIdOf = { it.workId },
                statusOf = { it.status },
                onKeptServer = { workId, outcome ->
                    outcome.progress?.let {
                        readCacheUpdates += workId to it
                        _resolutions.tryEmit(ProgressResolution.ReadServerOverwrote(workId, it))
                    }
                },
            )
            replayed += readCounts.replayed
            droppedStale += readCounts.droppedStale
            failed += readCounts.failed

            for (item in response.pulledWatch) {
                if (item.itemId in queuedWatchIds) continue
                val localTs = latestLocalTs[SyncSpace.Watch to item.itemId]
                if (localTs != null && localTs >= item.progress.updatedAt) continue
                _resolutions.tryEmit(ProgressResolution.WatchServerOverwrote(item.itemId, item.progress))
            }
            for (item in response.pulledRead) {
                if (item.workId in queuedReadIds) continue
                val localTs = latestLocalTs[SyncSpace.Read to item.workId]
                if (localTs != null && localTs >= item.progress.updatedAt) continue
                readCacheUpdates += item.workId to item.progress
                _resolutions.tryEmit(ProgressResolution.ReadServerOverwrote(item.workId, item.progress))
            }

            if (readCacheUpdates.isNotEmpty()) {
                store.applyReadProgressUpdatesBatch(readCacheUpdates)
            }
            if (chunkToDelete.isNotEmpty()) {
                store.removePendingBatch(chunkToDelete)
            }
            if (chunkPullSince != null) {
                lastServerTimeMs = response.serverTimeMs
                pullComplete = response.pulledWatch.size < DEFAULT_PULL_LIMIT &&
                    response.pulledRead.size < DEFAULT_PULL_LIMIT
            }
        }

        if (failed == 0 && pullComplete && lastServerTimeMs > 0L) {
            store.setSyncCursorMs(lastServerTimeMs)
        }
        val remaining = store.pendingCount()
        _pendingCount.value = remaining
        store.checkpointIfDirty()
        val elapsedMs = (System.nanoTime() - startNs) / 1_000_000L
        _lastStats.value = SyncStats(
            compressedBytes = totalCompressedBytes,
            rawBytes = totalRawBytes,
            durationMs = elapsedMs,
            usedLz4Ring = true,
        )
        return SyncFlushResult(
            replayed = replayed,
            droppedStale = droppedStale,
            failed = failed,
            remaining = remaining,
        )
    }

    private suspend fun flushSerialFallback(queued: List<QueuedProgress>): SyncFlushResult {
        val startNs = System.nanoTime()
        val toDelete = mutableListOf<OfflineDatabase.PendingKey>()
        var replayed = 0
        var droppedStale = 0
        var failed = 0
        for (entry in queued) {
            if (entry.queuedAt <= 0L) {
                toDelete += OfflineDatabase.PendingKey(entry.space, entry.entryId, entry.queuedAt)
                droppedStale += 1
                continue
            }
            try {
                val overwritten: Boolean? = when (entry.space) {
                    SyncSpace.Watch -> {
                        val payload = QueuedProgressCodec.decodeWatch(entry.payloadJson)
                        if (payload == null) {
                            null
                        } else {
                            val sentAt = ProgressReconciler.effectiveClientTimestamp(payload.clientUpdatedAt, entry.queuedAt)
                            sendWatchAtomic(entry.entryId, payload, sentAt = sentAt, poolQueuedAt = null)
                        }
                    }
                    SyncSpace.Read -> {
                        val payload = QueuedProgressCodec.decodeRead(entry.payloadJson)
                        if (payload == null) {
                            null
                        } else {
                            val sentAt = ProgressReconciler.effectiveClientTimestamp(payload.clientUpdatedAt, entry.queuedAt)
                            sendReadAtomic(entry.entryId, payload, sentAt = sentAt, poolQueuedAt = null)
                        }
                    }
                }
                toDelete += OfflineDatabase.PendingKey(entry.space, entry.entryId, entry.queuedAt)
                when (overwritten) {
                    null, true -> droppedStale += 1
                    false -> replayed += 1
                }
            } catch (e: ApiException) {
                when {
                    e.isNetwork || e.isUnauthorized || e.status >= 500 -> {
                        failed += 1
                        break
                    }
                    e.isNotFound -> {
                        toDelete += OfflineDatabase.PendingKey(entry.space, entry.entryId, entry.queuedAt)
                        droppedStale += 1
                    }
                    else -> failed += 1
                }
            }
        }
        if (toDelete.isNotEmpty()) store.removePendingBatch(toDelete)
        val remaining = store.pendingCount()
        _pendingCount.value = remaining
        store.checkpointIfDirty()
        _lastStats.value = SyncStats(durationMs = (System.nanoTime() - startNs) / 1_000_000L, usedLz4Ring = false)
        return SyncFlushResult(replayed = replayed, droppedStale = droppedStale, failed = failed, remaining = remaining)
    }

    private data class OutcomeCounts(
        val replayed: Int = 0,
        val droppedStale: Int = 0,
        val failed: Int = 0,
    )

    private fun <O> applySyncOutcomes(
        space: SyncSpace,
        outcomes: List<O>,
        meta: Map<Long, Pair<Long, Long>>,
        latestQueuedAt: Map<Pair<SyncSpace, Long>, Long>,
        chunkToDelete: MutableList<OfflineDatabase.PendingKey>,
        entryIdOf: (O) -> Long,
        statusOf: (O) -> SyncEntryStatus,
        onKeptServer: (Long, O) -> Unit,
    ): OutcomeCounts {
        var replayed = 0
        var droppedStale = 0
        var failed = 0
        for (outcome in outcomes) {
            val entryId = entryIdOf(outcome)
            val (queuedAt, _) = meta[entryId] ?: continue
            val currentQueued = latestQueuedAt[space to entryId]
            val hasNewerInFlight = currentQueued != null && currentQueued > queuedAt
            when (statusOf(outcome)) {
                SyncEntryStatus.Accepted -> {
                    chunkToDelete += OfflineDatabase.PendingKey(space, entryId, queuedAt)
                    replayed += 1
                }
                SyncEntryStatus.KeptServer -> {
                    chunkToDelete += OfflineDatabase.PendingKey(space, entryId, queuedAt)
                    if (!hasNewerInFlight) {
                        onKeptServer(entryId, outcome)
                    }
                    droppedStale += 1
                }
                SyncEntryStatus.NotFound -> {
                    chunkToDelete += OfflineDatabase.PendingKey(space, entryId, queuedAt)
                    droppedStale += 1
                }
                SyncEntryStatus.Forbidden, SyncEntryStatus.Invalid -> failed += 1
            }
        }
        return OutcomeCounts(replayed = replayed, droppedStale = droppedStale, failed = failed)
    }

    private suspend fun <P, R> sendAtomic(
        space: SyncSpace,
        entryId: Long,
        payload: P,
        sentAt: Long,
        poolQueuedAt: Long?,
        stamp: (P, Long) -> P,
        post: suspend (Long, P) -> R,
        updatedAtOf: (R) -> Long,
        onServerOverwrite: suspend (Long, R) -> Unit,
    ): Boolean {
        val returned = post(entryId, stamp(payload, sentAt))
        val serverNewer = ProgressBatchPolicy.isServerOverwrite(sentAt, updatedAtOf(returned))
        if (serverNewer) {
            onServerOverwrite(entryId, returned)
        }
        if (poolQueuedAt != null) {
            store.removePendingIfNotNewer(space, entryId, poolQueuedAt)
        }
        return serverNewer
    }

    private suspend fun sendWatchAtomic(
        itemId: Long,
        payload: WatchProgressUpdate,
        sentAt: Long,
        poolQueuedAt: Long?,
    ): Boolean = sendAtomic(
        space = SyncSpace.Watch,
        entryId = itemId,
        payload = payload,
        sentAt = sentAt,
        poolQueuedAt = poolQueuedAt,
        stamp = { p, ts -> if (p.clientUpdatedAt == ts) p else p.copy(clientUpdatedAt = ts) },
        post = api::watchProgress,
        updatedAtOf = WatchProgressDto::updatedAt,
        onServerOverwrite = { id, dto ->
            _resolutions.tryEmit(ProgressResolution.WatchServerOverwrote(id, dto))
        },
    )

    private suspend fun sendReadAtomic(
        workId: Long,
        payload: ReadProgressUpdate,
        sentAt: Long,
        poolQueuedAt: Long?,
    ): Boolean = sendAtomic(
        space = SyncSpace.Read,
        entryId = workId,
        payload = payload,
        sentAt = sentAt,
        poolQueuedAt = poolQueuedAt,
        stamp = { p, ts -> if (p.clientUpdatedAt == ts) p else p.copy(clientUpdatedAt = ts) },
        post = api::readProgress,
        updatedAtOf = ReadProgressDto::updatedAt,
        onServerOverwrite = { id, dto ->
            store.updateCachedReadProgress(id, dto)
            _resolutions.tryEmit(ProgressResolution.ReadServerOverwrote(id, dto))
        },
    )

    /**
     * Schedule a network-constrained JobScheduler pass so queued progress is
     * replayed even if the app is backgrounded when connectivity returns.
     * (Platform JobScheduler is used instead of WorkManager to stay inside the
     * verified offline dependency set; behaviour is equivalent for this job.)
     */
    fun scheduleBackgroundSync() {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as? JobScheduler ?: return
        val component = ComponentName(context, ProgressSyncJobService::class.java)
        val job = JobInfo.Builder(JOB_ID, component)
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            .setMinimumLatency(1_500L)
            .setOverrideDeadline(60_000L)
            .setPersisted(false)
            .build()
        runCatching { scheduler.schedule(job) }
    }

    fun cancelBackgroundSync() {
        val scheduler = context.getSystemService(Context.JOB_SCHEDULER_SERVICE) as? JobScheduler ?: return
        runCatching { scheduler.cancel(JOB_ID) }
    }

    companion object {
        const val JOB_ID = 4201
        const val MAX_SYNC_ENTRIES_PER_SPACE = 500
        const val DEFAULT_PULL_LIMIT = 500
        const val MAX_COMPRESSED_REQUEST_BYTES = 2 * 1024 * 1024
    }
}
