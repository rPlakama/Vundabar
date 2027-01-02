package dev.vundabar.mobile.core.downloads

import android.content.Context
import android.content.Intent
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.AuthHeaders
import dev.vundabar.mobile.core.network.dto.ListenTrackCard
import dev.vundabar.mobile.core.sync.OfflineDatabase
import dev.vundabar.mobile.core.sync.OfflineStore
import dev.vundabar.mobile.core.sync.WatchDownloadManager
import dev.vundabar.mobile.core.sync.WatchDownloadQuality
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import javax.inject.Inject
import javax.inject.Singleton
import kotlin.coroutines.coroutineContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

/**
 * Unified Android Download Manager coordinator across Watch, Read, and Listen.
 *
 * Enforces global + nested per-scope concurrency limits, live token-bucket
 * bandwidth caps, Wi-Fi-only gating, POSIX resumable HTTP Range transfers,
 * SAF `OpenDocumentTree` destinations, and background survival through
 * [DownloadForegroundService] (`dataSync`).
 */
@Singleton
class DownloadCoordinator @Inject constructor(
    @ApplicationContext private val context: Context,
    private val appScope: CoroutineScope,
    private val okHttp: OkHttpClient,
    private val credentials: ServerCredentialsStore,
    private val offlineDb: OfflineDatabase,
    private val offlineStore: OfflineStore,
    private val watchDownloads: WatchDownloadManager,
    val configStore: DownloadConfigStore,
) {
    private val stateMutex = Mutex()
    private val activeJobs = ConcurrentHashMap<String, Job>()
    private val globalLimiter = TokenBucketRateLimiter(configStore.config.value.globalSpeedLimitBytesPerSec)
    private val scopeLimiters = DownloadScope.entries.associateWith { scope ->
        TokenBucketRateLimiter(configStore.config.value.effectiveSpeedLimit(scope))
    }

    private val _tasks = MutableStateFlow<List<DownloadTaskRecord>>(emptyList())
    val tasks: StateFlow<List<DownloadTaskRecord>> = _tasks.asStateFlow()

    private val _liveProgress = MutableStateFlow<Map<String, DownloadProgressSnapshot>>(emptyMap())
    val liveProgress: StateFlow<Map<String, DownloadProgressSnapshot>> = _liveProgress.asStateFlow()

    private val _pausedAll = MutableStateFlow(false)
    val pausedAll: StateFlow<Boolean> = _pausedAll.asStateFlow()

    val config: StateFlow<DownloadConfig> get() = configStore.config

    @Volatile
    private var initialized = false

    init {
        appScope.launch {
            ensureInitialized()
            configStore.config.collect { cfg ->
                applyRateLimits(cfg)
                if (!_pausedAll.value) dispatchLocked()
            }
        }
    }

    private suspend fun ensureInitialized() {
        if (initialized) return
        stateMutex.withLock {
            if (initialized) return
            withContext(Dispatchers.IO) {
                offlineDb.resetInFlightDownloadsToPaused()
                val stored = offlineDb.listDownloadTasks().toMutableList()
                val knownIds = stored.map { it.id }.toMutableSet()

                // Surface existing completed Watch downloads in the unified list.
                val legacyWatch = runCatching { watchDownloads.refresh() }.getOrDefault(emptyList())
                for (w in legacyWatch) {
                    val id = DownloadQueuePolicy.taskIdForWatch(w.itemId)
                    if (knownIds.add(id)) {
                        val rec = DownloadTaskRecord(
                            id = id,
                            scope = DownloadScope.Watch,
                            itemId = w.itemId,
                            secondaryId = w.mediaFileId,
                            title = w.title,
                            qualityLabel = w.qualityLabel,
                            status = DownloadStatus.fromWire(w.status),
                            downloadedBytes = w.downloadedBytes,
                            totalBytes = w.totalBytes,
                            etag = w.etag,
                            storageKind = DownloadStorageKind.InternalApp,
                            destinationUri = w.filePath,
                            createdAt = w.updatedAt,
                            updatedAt = w.updatedAt,
                        )
                        offlineDb.upsertDownloadTask(rec)
                        stored.add(rec)
                    }
                }

                // Surface existing completed Read downloads in the unified list.
                val legacyRead = runCatching { offlineDb.downloadedWorks() }.getOrDefault(emptyList())
                for (r in legacyRead) {
                    val id = DownloadQueuePolicy.taskIdForRead(r.workId)
                    if (knownIds.add(id)) {
                        val rec = DownloadTaskRecord(
                            id = id,
                            scope = DownloadScope.Read,
                            itemId = r.workId,
                            title = r.title,
                            subtitle = if (r.chapterCount > 0) "${r.chapterCount} chapters" else "${r.pageCount} pages",
                            qualityLabel = r.readerKind,
                            status = DownloadStatus.Completed,
                            storageKind = DownloadStorageKind.InternalApp,
                            destinationUri = File(context.filesDir, "offline/pages/${r.workId}").absolutePath,
                            createdAt = r.downloadedAt,
                            updatedAt = r.downloadedAt,
                        )
                        offlineDb.upsertDownloadTask(rec)
                        stored.add(rec)
                    }
                }
                _tasks.value = stored.sortedWith(compareByDescending<DownloadTaskRecord> { it.updatedAt }.thenByDescending { it.createdAt })
            }
            applyRateLimits(configStore.config.value)
            initialized = true
        }
    }

    private fun applyRateLimits(cfg: DownloadConfig) {
        globalLimiter.updateLimit(cfg.globalSpeedLimitBytesPerSec)
        for (scope in DownloadScope.entries) {
            scopeLimiters[scope]?.updateLimit(cfg.effectiveSpeedLimit(scope))
        }
    }

    // ---- Public enqueue APIs -----------------------------------------------

    fun enqueueWatch(
        itemId: Long,
        mediaFileId: Long,
        title: String,
        container: String,
        quality: WatchDownloadQuality,
    ) {
        val ext = if (quality.maxHeight != null) "mp4" else container.ifBlank { "mkv" }.lowercase().take(8)
        val fileName = DownloadQueuePolicy.sanitizeFileName("${title}_${quality.maxHeight ?: "orig"}.$ext", "item_$itemId.$ext")
        val path = buildString {
            append("/api/v1/watch/download/$mediaFileId")
            quality.maxHeight?.let { append("?max_height=$it") }
        }
        val scopeCfg = configStore.config.value.forScope(DownloadScope.Watch)
        val now = System.currentTimeMillis()
        enqueueRecord(
            DownloadTaskRecord(
                id = DownloadQueuePolicy.taskIdForWatch(itemId),
                scope = DownloadScope.Watch,
                itemId = itemId,
                secondaryId = mediaFileId,
                title = title,
                qualityLabel = quality.label,
                url = path,
                fileName = fileName,
                mimeType = if (ext == "mp4") "video/mp4" else "video/x-matroska",
                status = DownloadStatus.Queued,
                storageKind = scopeCfg.storageKind,
                destinationUri = scopeCfg.customTreeUri ?: File(configStore.resolveBaseDir(DownloadScope.Watch), fileName).absolutePath,
                createdAt = now,
                updatedAt = now,
            ),
        )
    }

    fun enqueueRead(workId: Long, title: String, readerKind: String) {
        val now = System.currentTimeMillis()
        enqueueRecord(
            DownloadTaskRecord(
                id = DownloadQueuePolicy.taskIdForRead(workId),
                scope = DownloadScope.Read,
                itemId = workId,
                title = title,
                qualityLabel = readerKind,
                url = "/api/v1/read/works/$workId",
                fileName = "work_$workId",
                status = DownloadStatus.Queued,
                storageKind = DownloadStorageKind.InternalApp,
                destinationUri = File(context.filesDir, "offline/pages/$workId").absolutePath,
                createdAt = now,
                updatedAt = now,
            ),
        )
    }

    fun enqueueListenTrack(track: ListenTrackCard, albumTitle: String? = null) {
        val audioId = track.audioFileId ?: return
        val streamPath = track.streamUrl?.takeIf { it.isNotBlank() } ?: "/api/v1/listen/stream/direct/$audioId"
        val downloadPath = if (streamPath.contains('?')) "$streamPath&download=1" else "$streamPath?download=1"
        val scopeCfg = configStore.config.value.forScope(DownloadScope.Listen)
        val fileName = DownloadQueuePolicy.sanitizeFileName("${track.artistName} - ${track.title}.audio", "track_${track.id}.audio")
        val now = System.currentTimeMillis()
        enqueueRecord(
            DownloadTaskRecord(
                id = DownloadQueuePolicy.taskIdForListen(track.id),
                scope = DownloadScope.Listen,
                itemId = track.id,
                secondaryId = audioId,
                parentTitle = albumTitle ?: track.albumTitle,
                title = track.title.ifBlank { "Track ${track.id}" },
                subtitle = track.artistName.ifBlank { "Unknown Artist" },
                url = downloadPath,
                fileName = fileName,
                mimeType = "audio/*",
                status = DownloadStatus.Queued,
                storageKind = scopeCfg.storageKind,
                destinationUri = scopeCfg.customTreeUri ?: File(configStore.resolveBaseDir(DownloadScope.Listen), fileName).absolutePath,
                createdAt = now,
                updatedAt = now,
            ),
        )
    }

    fun enqueueListenAlbum(albumTitle: String, tracks: List<ListenTrackCard>) {
        tracks.filter { it.audioFileId != null || !it.streamUrl.isNullOrBlank() }.forEach { track ->
            enqueueListenTrack(track, albumTitle = albumTitle)
        }
    }

    private fun enqueueRecord(record: DownloadTaskRecord) {
        appScope.launch {
            ensureInitialized()
            _pausedAll.value = false
            persistTask(record)
            dispatchLocked()
        }
    }

    // ---- Local offline lookup ----------------------------------------------

    /** Returns a playable local URI (`file://` or `content://`) for a completed Listen track, if present. */
    fun localAudioUri(trackId: Long): String? {
        val id = DownloadQueuePolicy.taskIdForListen(trackId)
        val rec = _tasks.value.firstOrNull { it.id == id && it.status == DownloadStatus.Completed } ?: return null
        val dest = rec.destinationUri
        if (dest.startsWith("content://")) {
            return if (configStore.hasPersistedSafPermission(configStore.config.value.forScope(DownloadScope.Listen).customTreeUri)) {
                dest
            } else {
                null
            }
        }
        val file = File(dest)
        return if (file.isFile && file.length() > 0L) file.toURI().toString() else null
    }

    // ---- Queue controls ----------------------------------------------------

    fun pause(taskId: String) {
        activeJobs.remove(taskId)?.cancel()
        appScope.launch {
            ensureInitialized()
            updateTaskById(taskId) {
                if (it.status.isActiveOrPending) it.copy(status = DownloadStatus.Paused, updatedAt = System.currentTimeMillis()) else it
            }
            _liveProgress.update { it - taskId }
            dispatchLocked()
        }
    }

    fun resume(taskId: String) {
        appScope.launch {
            ensureInitialized()
            _pausedAll.value = false
            updateTaskById(taskId) {
                if (it.status == DownloadStatus.Paused || it.status == DownloadStatus.Failed) {
                    it.copy(status = DownloadStatus.Queued, errorMessage = null, updatedAt = System.currentTimeMillis())
                } else {
                    it
                }
            }
            dispatchLocked()
        }
    }

    fun retry(taskId: String) = resume(taskId)

    fun cancelAndDelete(taskId: String) {
        activeJobs.remove(taskId)?.cancel()
        appScope.launch {
            ensureInitialized()
            val target = _tasks.value.firstOrNull { it.id == taskId }
            withContext(Dispatchers.IO) {
                if (target != null) {
                    deleteArtifact(target)
                }
                offlineDb.deleteDownloadTask(taskId)
            }
            _tasks.update { list -> list.filterNot { it.id == taskId } }
            _liveProgress.update { it - taskId }
            dispatchLocked()
        }
    }

    fun pauseAll() {
        _pausedAll.value = true
        val running = activeJobs.keys.toList()
        for (id in running) activeJobs.remove(id)?.cancel()
        appScope.launch {
            ensureInitialized()
            val now = System.currentTimeMillis()
            val changed = _tasks.value.map {
                if (it.status.isActiveOrPending) it.copy(status = DownloadStatus.Paused, updatedAt = now) else it
            }
            withContext(Dispatchers.IO) {
                changed.filter { it.status == DownloadStatus.Paused && it.updatedAt == now }
                    .forEach { offlineDb.upsertDownloadTask(it) }
            }
            _tasks.value = changed
            _liveProgress.value = emptyMap()
            stopForegroundService()
        }
    }

    fun resumeAll() {
        _pausedAll.value = false
        appScope.launch {
            ensureInitialized()
            val now = System.currentTimeMillis()
            val changed = _tasks.value.map {
                if (it.status == DownloadStatus.Paused || it.status == DownloadStatus.Failed) {
                    it.copy(status = DownloadStatus.Queued, errorMessage = null, updatedAt = now)
                } else {
                    it
                }
            }
            withContext(Dispatchers.IO) {
                changed.filter { it.status == DownloadStatus.Queued && it.updatedAt == now }
                    .forEach { offlineDb.upsertDownloadTask(it) }
            }
            _tasks.value = changed
            dispatchLocked()
        }
    }

    fun retryFailed() {
        appScope.launch {
            ensureInitialized()
            _pausedAll.value = false
            val now = System.currentTimeMillis()
            val changed = _tasks.value.map {
                if (it.status == DownloadStatus.Failed) {
                    it.copy(status = DownloadStatus.Queued, errorMessage = null, retryCount = 0, updatedAt = now)
                } else {
                    it
                }
            }
            withContext(Dispatchers.IO) {
                changed.filter { it.status == DownloadStatus.Queued && it.updatedAt == now }
                    .forEach { offlineDb.upsertDownloadTask(it) }
            }
            _tasks.value = changed
            dispatchLocked()
        }
    }

    fun clearCompleted() {
        appScope.launch {
            ensureInitialized()
            val toRemove = _tasks.value.filter { it.status == DownloadStatus.Completed || it.status == DownloadStatus.Cancelled }
            withContext(Dispatchers.IO) {
                toRemove.forEach { offlineDb.deleteDownloadTask(it.id) }
            }
            val removedIds = toRemove.map { it.id }.toSet()
            _tasks.update { list -> list.filterNot { it.id in removedIds } }
        }
    }

    // ---- Scheduler ---------------------------------------------------------

    private suspend fun dispatchLocked() {
        stateMutex.withLock {
            if (_pausedAll.value) {
                if (activeJobs.isEmpty()) stopForegroundService()
                return
            }
            val cfg = configStore.config.value
            if (cfg.wifiOnly && !isUnmeteredNetwork()) {
                val hasQueued = _tasks.value.any { it.status == DownloadStatus.Queued }
                if (hasQueued && activeJobs.isEmpty()) stopForegroundService()
                return
            }
            val toStart = DownloadQueuePolicy.selectNextToStart(_tasks.value, cfg)
            for (task in toStart) {
                if (activeJobs.containsKey(task.id)) continue
                val started = task.copy(status = DownloadStatus.Downloading, errorMessage = null, updatedAt = System.currentTimeMillis())
                persistTaskInternal(started)
                val job = appScope.launch(Dispatchers.IO) {
                    executeTask(started)
                }
                activeJobs[task.id] = job
            }
            val hasRunning = activeJobs.isNotEmpty()
            if (hasRunning) startForegroundService() else stopForegroundService()
        }
    }

    private suspend fun executeTask(initial: DownloadTaskRecord) {
        var task = initial
        try {
            if (task.scope == DownloadScope.Read) {
                executeReadTask(task)
            } else {
                executeStreamTask(task)
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (t: Throwable) {
            val maxRetries = configStore.config.value.autoRetryCount
            val nextRetry = task.retryCount + 1
            if (nextRetry <= maxRetries && !_pausedAll.value) {
                task = task.copy(
                    status = DownloadStatus.Queued,
                    retryCount = nextRetry,
                    errorMessage = t.message ?: "Retrying…",
                    updatedAt = System.currentTimeMillis(),
                )
                persistTask(task)
                delay(DownloadQueuePolicy.retryBackoffMs(nextRetry))
            } else {
                task = task.copy(
                    status = DownloadStatus.Failed,
                    errorMessage = t.message ?: "Download failed",
                    updatedAt = System.currentTimeMillis(),
                )
                persistTask(task)
            }
        } finally {
            val currentJob = coroutineContext[Job]
            if (currentJob != null) {
                activeJobs.remove(initial.id, currentJob)
            } else {
                activeJobs.remove(initial.id)
            }
            _liveProgress.update { it - initial.id }
            dispatchLocked()
        }
    }

    private suspend fun executeReadTask(initial: DownloadTaskRecord) {
        var task = initial
        val result = offlineStore.downloadWork(task.itemId) { pct ->
            val scaled = (pct.coerceIn(0f, 1f) * 100f).toLong()
            task = task.copy(downloadedBytes = scaled, totalBytes = 100L, updatedAt = System.currentTimeMillis())
            updateTaskInMemory(task)
        }
        val meta = result.getOrThrow()
        persistTask(
            task.copy(
                status = DownloadStatus.Completed,
                downloadedBytes = 100L,
                totalBytes = 100L,
                subtitle = if (meta.chapterCount > 0) "${meta.chapterCount} chapters" else "${meta.pageCount} pages",
                errorMessage = null,
                updatedAt = System.currentTimeMillis(),
            ),
        )
    }

    private suspend fun executeStreamTask(initial: DownloadTaskRecord) {
        val creds = credentials.current() ?: error("Not connected to a server")
        val resolvedUrl = if (initial.url.startsWith("http://") || initial.url.startsWith("https://")) {
            initial.url
        } else {
            ServerOrigin.resolve(creds.activeBaseUrl, initial.url)
        }
        val sink = buildSinkForTask(initial)
        var resumeOffset = if (sink.supportsAppendResume) sink.existingPartialBytes() else 0L
        val reqBuilder = Request.Builder().url(resolvedUrl)
        AuthHeaders.authHeaderPair(creds)?.let { (k, v) -> reqBuilder.header(k, v) }
        val prevEtag = initial.etag
        if (resumeOffset > 0L && !prevEtag.isNullOrBlank()) {
            reqBuilder.header("Range", "bytes=$resumeOffset-")
            reqBuilder.header("If-Range", prevEtag)
        } else {
            resumeOffset = 0L
        }

        val scopeLimiter = scopeLimiters[initial.scope] ?: TokenBucketRateLimiter(0L)
        val limiter = DualRateLimiter(globalLimiter, scopeLimiter)

        okHttp.newCall(reqBuilder.build()).execute().use { resp ->
            if (!resp.isSuccessful) error("Download failed (HTTP ${resp.code})")
            val partial = resp.code == 206 && sink.supportsAppendResume
            val body = resp.body ?: error("Empty download response")
            val contentLen = body.contentLength().coerceAtLeast(0L)
            val totalBytes = if (partial) resumeOffset + contentLen else {
                resumeOffset = 0L
                contentLen
            }
            val etag = resp.header("ETag") ?: prevEtag
            var task = initial.copy(
                downloadedBytes = resumeOffset,
                totalBytes = totalBytes,
                etag = etag,
                storageKind = sink.storageKind,
                destinationUri = sink.destinationUri,
                updatedAt = System.currentTimeMillis(),
            )
            persistTask(task)

            val buf = ByteArray(64 * 1024)
            var written = resumeOffset
            var bytesSinceFlush = 0L
            var lastFlushMs = System.currentTimeMillis()
            var sampleBytes = 0L
            var lastSampleMs = lastFlushMs

            sink.openOutput(append = partial).use { out ->
                body.byteStream().use { input ->
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        limiter.acquire(n)
                        out.write(buf, 0, n)
                        written += n
                        bytesSinceFlush += n
                        sampleBytes += n
                        val now = System.currentTimeMillis()
                        val sampleElapsed = now - lastSampleMs
                        if (sampleElapsed >= 400L) {
                            val speed = (sampleBytes * 1000L) / sampleElapsed.coerceAtLeast(1L)
                            val eta = if (speed > 0L && totalBytes > written) (totalBytes - written) / speed else null
                            _liveProgress.update { map -> map + (task.id to DownloadProgressSnapshot(task.id, speed, eta)) }
                            sampleBytes = 0L
                            lastSampleMs = now
                        }
                        if (bytesSinceFlush >= 512L * 1024L || now - lastFlushMs >= 1_000L) {
                            bytesSinceFlush = 0L
                            lastFlushMs = now
                            task = task.copy(downloadedBytes = written, totalBytes = totalBytes, updatedAt = now)
                            persistTask(task)
                        }
                    }
                }
                out.flush()
            }
            val finalUri = sink.finalizeTransfer()
            val finalTotal = if (totalBytes > 0L) totalBytes else written
            persistTask(
                task.copy(
                    status = DownloadStatus.Completed,
                    downloadedBytes = written,
                    totalBytes = finalTotal,
                    destinationUri = finalUri,
                    errorMessage = null,
                    updatedAt = System.currentTimeMillis(),
                ),
            )
        }
    }

    private fun buildSinkForTask(task: DownloadTaskRecord): DownloadStorageSink {
        val scopeCfg = configStore.config.value.forScope(task.scope)
        if (scopeCfg.storageKind == DownloadStorageKind.SafTree) {
            val treeStr = scopeCfg.customTreeUri
            if (!treeStr.isNullOrBlank() && configStore.hasPersistedSafPermission(treeStr)) {
                val treeUri = Uri.parse(treeStr)
                val existingDoc = task.destinationUri
                    .takeIf { it.startsWith("content://") && it != treeStr }
                    ?.let(Uri::parse)
                return SafTreeSink(
                    context = context,
                    treeUri = treeUri,
                    scopeSubdir = task.scope.subdir,
                    fileName = task.fileName.ifBlank { "${task.scope.subdir}_${task.itemId}" },
                    mimeType = task.mimeType ?: "application/octet-stream",
                    existingDocumentUri = existingDoc,
                )
            }
        }
        val baseDir = configStore.resolveBaseDir(task.scope)
        val file = File(baseDir, task.fileName.ifBlank { "${task.scope.subdir}_${task.itemId}" })
        return PosixFileSink(file)
    }

    private suspend fun deleteArtifact(task: DownloadTaskRecord) {
        when (task.scope) {
            DownloadScope.Watch -> runCatching { watchDownloads.delete(task.itemId) }
            DownloadScope.Read -> runCatching { offlineStore.deleteDownload(task.itemId) }
            DownloadScope.Listen -> Unit
        }
        val dest = task.destinationUri
        if (dest.startsWith("content://")) {
            runCatching {
                android.provider.DocumentsContract.deleteDocument(context.contentResolver, Uri.parse(dest))
            }
        } else if (dest.isNotBlank()) {
            runCatching {
                val f = File(dest)
                f.delete()
                File(f.parentFile, "${f.name}.part").delete()
            }
        }
    }

    private suspend fun persistTask(task: DownloadTaskRecord) {
        withContext(Dispatchers.IO) { offlineDb.upsertDownloadTask(task) }
        updateTaskInMemory(task)
    }

    private fun persistTaskInternal(task: DownloadTaskRecord) {
        offlineDb.upsertDownloadTask(task)
        updateTaskInMemory(task)
    }

    private fun updateTaskInMemory(task: DownloadTaskRecord) {
        _tasks.update { list ->
            (list.filterNot { it.id == task.id } + task)
                .sortedWith(compareByDescending<DownloadTaskRecord> { it.updatedAt }.thenByDescending { it.createdAt })
        }
    }

    private suspend fun updateTaskById(taskId: String, transform: (DownloadTaskRecord) -> DownloadTaskRecord) {
        val existing = _tasks.value.firstOrNull { it.id == taskId } ?: return
        val next = transform(existing)
        if (next != existing) persistTask(next)
    }

    private fun isUnmeteredNetwork(): Boolean {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return true
        val network = cm.activeNetwork ?: return false
        val caps = cm.getNetworkCapabilities(network) ?: return false
        return caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
    }

    private fun startForegroundService() {
        val intent = Intent(context, DownloadForegroundService::class.java).apply {
            action = DownloadForegroundService.ACTION_START
        }
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }
    }

    private fun stopForegroundService() {
        val intent = Intent(context, DownloadForegroundService::class.java).apply {
            action = DownloadForegroundService.ACTION_STOP
        }
        runCatching { context.stopService(intent) }
    }
}
