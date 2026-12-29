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
import dev.vundabar.mobile.core.network.dto.WatchProgressDto
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import java.util.concurrent.atomic.AtomicLong
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * Fsync-backed local-first `TRACK_POOL` + atomic timestamp progress sync.
 *
 * - Every mutation is written ahead to SQLite (`PRAGMA synchronous = FULL`)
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
            store.checkpointIfDirty()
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
     * Replay the offline `TRACK_POOL` atomically in `queued_at ASC` order.
     * Safe to call concurrently (serialized by a mutex) and repeatedly.
     */
    suspend fun flush(): SyncFlushResult = mutex.withLock {
        val queued = store.pendingProgress()
        if (queued.isEmpty()) {
            _pendingCount.value = 0
            return@withLock SyncFlushResult()
        }
        var replayed = 0
        var droppedStale = 0
        var failed = 0
        var aborted = false
        for (entry in queued) {
            if (aborted) break
            if (entry.queuedAt <= 0L) {
                store.removePendingIfNotNewer(entry.space, entry.entryId, entry.queuedAt)
                droppedStale += 1
                continue
            }
            try {
                val overwritten: Boolean? = when (entry.space) {
                    SyncSpace.Watch -> {
                        val payload = QueuedProgressCodec.decodeWatch(entry.payloadJson)
                        if (payload == null) {
                            store.removePendingIfNotNewer(entry.space, entry.entryId, entry.queuedAt)
                            null
                        } else {
                            val sentAt = payload.clientUpdatedAt?.takeIf { it > 0L } ?: entry.queuedAt
                            val returned = sendWatchAtomic(entry.entryId, payload, sentAt, entry.queuedAt)
                            ProgressBatchPolicy.isServerOverwrite(sentAt, returned.updatedAt)
                        }
                    }
                    SyncSpace.Read -> {
                        val payload = QueuedProgressCodec.decodeRead(entry.payloadJson)
                        if (payload == null) {
                            store.removePendingIfNotNewer(entry.space, entry.entryId, entry.queuedAt)
                            null
                        } else {
                            val sentAt = payload.clientUpdatedAt?.takeIf { it > 0L } ?: entry.queuedAt
                            val returned = sendReadAtomic(entry.entryId, payload, sentAt, entry.queuedAt)
                            ProgressBatchPolicy.isServerOverwrite(sentAt, returned.updatedAt)
                        }
                    }
                }
                when (overwritten) {
                    null, true -> droppedStale += 1
                    false -> replayed += 1
                }
            } catch (e: ApiException) {
                when {
                    e.isNetwork || e.isUnauthorized -> {
                        failed += 1
                        aborted = true
                    }
                    e.isNotFound -> {
                        store.removePendingIfNotNewer(entry.space, entry.entryId, entry.queuedAt)
                        droppedStale += 1
                    }
                    else -> {
                        // 401/403/validation: keep the entry for a later attempt
                        // (e.g. after re-authentication) rather than lose progress.
                        failed += 1
                    }
                }
            }
        }
        val remaining = store.pendingCount()
        _pendingCount.value = remaining
        store.checkpointIfDirty()
        val result = SyncFlushResult(replayed = replayed, droppedStale = droppedStale, failed = failed, remaining = remaining)
        _lastResult.value = result
        if (remaining == 0 && result.didWork) {
            cancelBackgroundSync()
        }
        result
    }

    private suspend fun sendWatchAtomic(
        itemId: Long,
        payload: WatchProgressUpdate,
        sentAt: Long,
        poolQueuedAt: Long,
    ): WatchProgressDto {
        val stamped = if (payload.clientUpdatedAt == sentAt) payload else payload.copy(clientUpdatedAt = sentAt)
        val returned = api.watchProgress(itemId, stamped)
        if (ProgressBatchPolicy.isServerOverwrite(sentAt, returned.updatedAt)) {
            _resolutions.tryEmit(ProgressResolution.WatchServerOverwrote(itemId, returned))
        }
        store.removePendingIfNotNewer(SyncSpace.Watch, itemId, poolQueuedAt)
        return returned
    }

    private suspend fun sendReadAtomic(
        workId: Long,
        payload: ReadProgressUpdate,
        sentAt: Long,
        poolQueuedAt: Long,
    ): ReadProgressDto {
        val stamped = if (payload.clientUpdatedAt == sentAt) payload else payload.copy(clientUpdatedAt = sentAt)
        val returned = api.readProgress(workId, stamped)
        if (ProgressBatchPolicy.isServerOverwrite(sentAt, returned.updatedAt)) {
            store.updateCachedReadProgress(workId, returned)
            _resolutions.tryEmit(ProgressResolution.ReadServerOverwrote(workId, returned))
        }
        store.removePendingIfNotNewer(SyncSpace.Read, workId, poolQueuedAt)
        return returned
    }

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
    }
}
