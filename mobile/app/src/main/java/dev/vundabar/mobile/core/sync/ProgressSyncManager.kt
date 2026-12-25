package dev.vundabar.mobile.core.sync

import android.app.job.JobInfo
import android.app.job.JobScheduler
import android.content.ComponentName
import android.content.Context
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * Offline progress queue + reconnect reconciliation (W6-M5).
 *
 * - While offline (or when a POST fails with a network error), progress is
 *   stored in SQLite via [OfflineStore] keyed by (space, entryId), keeping the
 *   latest payload per item.
 * - On reconnect (or app start, or a JobScheduler network-constrained job),
 *   [flush] runs: for each queued entry it reads the current server
 *   `updated_at`, applies [ProgressReconciler.decide], and either POSTs the
 *   queued payload (newer/equal) or drops it (server genuinely newer). Entries
 *   whose POST succeeds are removed; network failures stop the pass and keep
 *   the remaining entries for the next reconnect — no data loss and no
 *   overwriting of newer server timestamps.
 */
@Singleton
class ProgressSyncManager @Inject constructor(
    @ApplicationContext private val context: Context,
    private val api: VundabarApi,
    private val store: OfflineStore,
    private val connectivity: ConnectivityMonitor,
) {
    private val mutex = Mutex()

    private val _pendingCount = MutableStateFlow(0)
    val pendingCount: StateFlow<Int> = _pendingCount.asStateFlow()

    private val _lastResult = MutableStateFlow<SyncFlushResult?>(null)
    val lastResult: StateFlow<SyncFlushResult?> = _lastResult.asStateFlow()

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
     * Report watch progress. Online: POST immediately; network failure (or a
     * known-offline state) queues the mutation for replay. Non-network API
     * errors are rethrown to the caller.
     */
    suspend fun reportWatchProgress(
        itemId: Long,
        positionMs: Long,
        durationMs: Long?,
        watched: Boolean? = null,
    ): Boolean {
        val update = WatchProgressUpdate(
            positionMs = positionMs,
            durationMs = durationMs,
            watched = watched,
            clientUpdatedAt = System.currentTimeMillis(),
        )
        if (!connectivity.online.value) {
            queueWatch(itemId, update)
            return false
        }
        return try {
            api.watchProgress(itemId, update)
            true
        } catch (e: ApiException) {
            if (e.isNetwork) {
                queueWatch(itemId, update)
                false
            } else {
                throw e
            }
        }
    }

    /** Report reading progress (content anchor + page index); same offline rules. */
    suspend fun reportReadProgress(workId: Long, update: ReadProgressUpdate): Boolean {
        if (!connectivity.online.value) {
            queueRead(workId, update)
            return false
        }
        return try {
            api.readProgress(workId, update)
            true
        } catch (e: ApiException) {
            if (e.isNetwork) {
                queueRead(workId, update)
                false
            } else {
                throw e
            }
        }
    }

    suspend fun queueWatch(itemId: Long, update: WatchProgressUpdate) {
        store.enqueueWatchProgress(itemId, update, System.currentTimeMillis())
        refreshPendingCount()
        scheduleBackgroundSync()
    }

    suspend fun queueRead(workId: Long, update: ReadProgressUpdate) {
        store.enqueueReadProgress(workId, update, System.currentTimeMillis())
        refreshPendingCount()
        scheduleBackgroundSync()
    }

    /**
     * Replay the offline queue with timestamp reconciliation. Safe to call
     * concurrently (serialized by a mutex) and repeatedly (idempotent).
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
            // 1. Read current server progress timestamp.
            val serverUpdatedAt: Long = try {
                when (entry.space) {
                    SyncSpace.Watch -> api.watchItem(entry.entryId).item.progress?.updatedAt ?: 0L
                    SyncSpace.Read -> api.readWork(entry.entryId).work.progress?.updatedAt ?: 0L
                }
            } catch (e: ApiException) {
                when {
                    e.isNetwork -> {
                        // Still offline: stop the pass, keep every remaining entry.
                        failed += 1
                        aborted = true
                        continue
                    }
                    e.isNotFound -> {
                        // Item no longer exists: drop the stale queue entry.
                        store.removePending(entry.space, entry.entryId)
                        droppedStale += 1
                        continue
                    }
                    else -> {
                        failed += 1
                        aborted = true
                        continue
                    }
                }
            }
            // 2. Reconcile with server timestamp.
            val decision = ProgressReconciler.decide(queuedAtMs = entry.queuedAt, serverUpdatedAtMs = serverUpdatedAt)
            if (decision == SyncDecision.DropStale) {
                store.removePending(entry.space, entry.entryId)
                droppedStale += 1
                continue
            }
            // 3. Post the queued payload; remove only after a confirmed success.
            try {
                when (entry.space) {
                    SyncSpace.Watch -> {
                        val payload = QueuedProgressCodec.decodeWatch(entry.payloadJson)
                        if (payload == null) {
                            store.removePending(entry.space, entry.entryId)
                            droppedStale += 1
                        } else {
                            api.watchProgress(entry.entryId, payload)
                            store.removePending(entry.space, entry.entryId)
                            replayed += 1
                        }
                    }
                    SyncSpace.Read -> {
                        val payload = QueuedProgressCodec.decodeRead(entry.payloadJson)
                        if (payload == null) {
                            store.removePending(entry.space, entry.entryId)
                            droppedStale += 1
                        } else {
                            api.readProgress(entry.entryId, payload)
                            store.removePending(entry.space, entry.entryId)
                            replayed += 1
                        }
                    }
                }
            } catch (e: ApiException) {
                when {
                    e.isNetwork -> {
                        failed += 1
                        aborted = true
                    }
                    e.isNotFound -> {
                        store.removePending(entry.space, entry.entryId)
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
        val result = SyncFlushResult(replayed = replayed, droppedStale = droppedStale, failed = failed, remaining = remaining)
        _lastResult.value = result
        if (remaining == 0 && result.didWork) {
            cancelBackgroundSync()
        }
        result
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
