package dev.vundabar.mobile.core.sync

import android.content.Context
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.image.ImagePipeline
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.PageManifestDto
import dev.vundabar.mobile.core.network.dto.ReadChapterContent
import dev.vundabar.mobile.core.network.dto.ReadProgressDto
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.ReadWorkDetail
import dev.vundabar.mobile.core.network.dto.ReaderKind
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import java.io.File
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

/**
 * Offline cache + download manager for the Read/Watch spaces (W6-M5).
 *
 * - Progress mutations are queued in SQLite (latest per entry) and replayed by
 *   [ProgressSyncManager] on reconnect.
 * - Reader payloads (work cards, page manifests, chapter HTML) are cached in
 *   SQLite; fixed-page images are stored as files under `filesDir/offline` so
 *   the reader can open downloaded works with no network.
 * - Writes are always performed on [Dispatchers.IO]; the UI never touches
 *   SQLite or the filesystem on the main thread.
 */
@Singleton
class OfflineStore @Inject constructor(
    @ApplicationContext private val context: Context,
    private val db: OfflineDatabase,
    private val api: VundabarApi,
    private val okHttpClient: OkHttpClient,
    private val imagePipeline: ImagePipeline,
) {
    // ---- Progress queue ----------------------------------------------------

    suspend fun enqueueWatchProgress(itemId: Long, update: WatchProgressUpdate, queuedAt: Long = System.currentTimeMillis()) =
        withContext(Dispatchers.IO) {
            db.enqueueProgress(SyncSpace.Watch, itemId, QueuedProgressCodec.encodeWatch(update), queuedAt)
        }

    suspend fun enqueueReadProgress(workId: Long, update: ReadProgressUpdate, queuedAt: Long = System.currentTimeMillis()) =
        withContext(Dispatchers.IO) {
            db.enqueueProgress(SyncSpace.Read, workId, QueuedProgressCodec.encodeRead(update), queuedAt)
        }

    suspend fun pendingProgress(): List<QueuedProgress> = withContext(Dispatchers.IO) { db.pendingProgress() }

    suspend fun pendingCount(): Int = withContext(Dispatchers.IO) { db.pendingCount() }

    suspend fun removePending(space: SyncSpace, entryId: Long) = withContext(Dispatchers.IO) {
        db.removePending(space, entryId)
        Unit
    }

    suspend fun removePendingIfNotNewer(space: SyncSpace, entryId: Long, maxQueuedAt: Long): Int =
        withContext(Dispatchers.IO) {
            db.removePendingIfNotNewer(space, entryId, maxQueuedAt)
        }

    suspend fun removePendingBatch(entries: List<OfflineDatabase.PendingKey>): Int =
        withContext(Dispatchers.IO) {
            db.removePendingBatch(entries)
        }

    suspend fun syncCursorMs(): Long? = withContext(Dispatchers.IO) { db.syncCursorMs() }

    suspend fun setSyncCursorMs(cursorMs: Long) = withContext(Dispatchers.IO) { db.setSyncCursorMs(cursorMs) }

    suspend fun clearSyncCursor() = withContext(Dispatchers.IO) { db.clearSyncCursor() }

    suspend fun clearPendingAndCursor() = withContext(Dispatchers.IO) { db.clearPendingAndCursor() }

    suspend fun applyReadProgressUpdatesBatch(updates: List<Pair<Long, ReadProgressDto>>) =
        withContext(Dispatchers.IO) {
            for ((workId, progress) in updates) {
                val pending = db.latestPending(SyncSpace.Read, workId)
                if (pending != null) {
                    val pendingPayload = QueuedProgressCodec.decodeRead(pending.payloadJson)
                    val localTs = ProgressReconciler.effectiveClientTimestamp(pendingPayload?.clientUpdatedAt, pending.queuedAt)
                    if (localTs >= progress.updatedAt) continue
                }
                val detail = db.getJson<ReadWorkDetail>(OfflineCacheKeys.detail(workId)) ?: continue
                val existingAt = detail.work.progress?.updatedAt ?: 0L
                if (progress.updatedAt < existingAt) continue
                val updatedWork = applyReadProgressToCard(detail.work, progress)
                db.putJson(OfflineCacheKeys.detail(workId), detail.copy(work = updatedWork))
            }
        }

    suspend fun checkpointIfDirty() = withContext(Dispatchers.IO) {
        db.checkpointIfDirty()
    }

    suspend fun latestQueuedWatch(itemId: Long): WatchProgressUpdate? = withContext(Dispatchers.IO) {
        db.latestPending(SyncSpace.Watch, itemId)
            ?.let { QueuedProgressCodec.decodeWatch(it.payloadJson) }
    }

    suspend fun latestQueuedRead(workId: Long): ReadProgressUpdate? = withContext(Dispatchers.IO) {
        db.latestPending(SyncSpace.Read, workId)
            ?.let { QueuedProgressCodec.decodeRead(it.payloadJson) }
    }

    suspend fun latestQueuedWatchEntry(itemId: Long): QueuedProgress? = withContext(Dispatchers.IO) {
        db.latestPending(SyncSpace.Watch, itemId)
    }

    suspend fun latestQueuedReadEntry(workId: Long): QueuedProgress? = withContext(Dispatchers.IO) {
        db.latestPending(SyncSpace.Read, workId)
    }

    // ---- Reader payload cache ---------------------------------------------

    suspend fun saveWorkCard(work: ReadWorkCard) = withContext(Dispatchers.IO) {
        db.putJson(OfflineCacheKeys.work(work.id), work)
    }

    suspend fun cachedWorkCard(workId: Long): ReadWorkCard? = withContext(Dispatchers.IO) {
        db.getJson<ReadWorkCard>(OfflineCacheKeys.work(workId))
    }

    suspend fun saveWorkDetail(detail: ReadWorkDetail) = withContext(Dispatchers.IO) {
        db.putJson(OfflineCacheKeys.detail(detail.work.id), detail)
    }

    suspend fun cachedWorkDetail(workId: Long): ReadWorkDetail? = withContext(Dispatchers.IO) {
        db.getJson<ReadWorkDetail>(OfflineCacheKeys.detail(workId))
    }

    suspend fun updateCachedReadProgress(workId: Long, progress: ReadProgressDto) = withContext(Dispatchers.IO) {
        val detail = db.getJson<ReadWorkDetail>(OfflineCacheKeys.detail(workId)) ?: return@withContext
        val updatedWork = applyReadProgressToCard(detail.work, progress)
        db.putJson(OfflineCacheKeys.detail(workId), detail.copy(work = updatedWork))
    }

    suspend fun saveManifest(manifest: PageManifestDto) = withContext(Dispatchers.IO) {
        db.putJson(OfflineCacheKeys.manifest(manifest.workId), manifest)
    }

    suspend fun cachedManifest(workId: Long): PageManifestDto? = withContext(Dispatchers.IO) {
        db.getJson<PageManifestDto>(OfflineCacheKeys.manifest(workId))
    }

    suspend fun saveChapter(workId: Long, chapterIdx: Long, content: ReadChapterContent, translated: Boolean = false) =
        withContext(Dispatchers.IO) {
            val key = OfflineCacheKeys.chapter(workId, chapterIdx, content.translatedLang, translated)
            db.putJson(key, content)
        }

    suspend fun cachedChapter(workId: Long, chapterIdx: Long, lang: String? = null): ReadChapterContent? = withContext(Dispatchers.IO) {
        val translatedKey = if (!lang.isNullOrBlank()) OfflineCacheKeys.chapter(workId, chapterIdx, lang, translated = true) else null
        val candidates = listOfNotNull(translatedKey, OfflineCacheKeys.chapter(workId, chapterIdx, null, false))
        candidates.firstNotNullOfOrNull { db.getJson<ReadChapterContent>(it) }
    }

    /** Offline page image file for fixed-page readers, or null when not downloaded. */
    suspend fun pageFile(workId: Long, pageIndex: Long): File? = withContext(Dispatchers.IO) { db.pageFile(workId, pageIndex) }

    /** All downloaded page files for a fixed-page work, keyed by page index. */
    suspend fun pageFileMap(workId: Long): Map<Long, String> = withContext(Dispatchers.IO) {
        db.pageFiles(workId).mapNotNull { file ->
            file.nameWithoutExtension.toLongOrNull()?.let { index -> index to file.absolutePath }
        }.toMap()
    }

    suspend fun isDownloaded(workId: Long): Boolean = withContext(Dispatchers.IO) { db.isDownloaded(workId) }

    suspend fun downloadedWorks(): List<DownloadedWork> = withContext(Dispatchers.IO) { db.downloadedWorks() }

    suspend fun deleteDownload(workId: Long) = withContext(Dispatchers.IO) { db.removeDownloadedWork(workId) }

    // ---- Download orchestration -------------------------------------------

    /**
     * Download a Read work for offline reading: metadata + manifest + every
     * page image (fixed-page) or every chapter payload (reflowable). Safe to
     * re-run (idempotent overwrite). [onProgress] receives 0f..1f on the IO
     * dispatcher; callers marshal to the main thread if updating UI state.
     */
    suspend fun downloadWork(workId: Long, onProgress: (Float) -> Unit = {}): Result<DownloadedWork> = runCatching {
        withContext(Dispatchers.IO) {
            val detail = api.readWork(workId)
            val work = detail.work
            saveWorkDetail(detail)
            saveWorkCard(work)
            val manifest = api.pageManifest(workId)
            saveManifest(manifest)
            val readerKind = manifest.readerKind.wire
            if (readerKind == ReaderKind.Reflowable.wire) {
                val chapters = manifest.chapters
                val total = chapters.size.coerceAtLeast(1)
                chapters.forEachIndexed { index, chapter ->
                    val content = api.chapterContent(workId, chapter.index, lang = null, original = null)
                    saveChapter(workId, chapter.index, content, translated = false)
                    onProgress((index + 1).toFloat() / total.toFloat())
                }
                val meta = DownloadedWork(
                    workId = workId,
                    title = work.title,
                    readerKind = readerKind,
                    downloadedAt = System.currentTimeMillis(),
                    chapterCount = chapters.size,
                )
                db.markWorkDownloaded(meta)
                meta
            } else {
                val pages = manifest.pages
                val total = pages.size.coerceAtLeast(1)
                pages.forEachIndexed { index, page ->
                    val absolute = imagePipeline.resolveUrl(page.url)
                    downloadPageToFile(workId, page.index, absolute)
                    if (index == 0 || index == pages.lastIndex || index % 4 == 0) {
                        onProgress((index + 1).toFloat() / total.toFloat())
                    }
                }
                onProgress(1f)
                val meta = DownloadedWork(
                    workId = workId,
                    title = work.title,
                    readerKind = readerKind,
                    downloadedAt = System.currentTimeMillis(),
                    pageCount = pages.size,
                )
                db.markWorkDownloaded(meta)
                meta
            }
        }
    }

    /** Stream raw page bytes for an absolute same-origin URL directly to disk through OkHttp. */
    private fun downloadPageToFile(workId: Long, pageIndex: Long, absoluteUrl: String) {
        val request = Request.Builder().url(absoluteUrl).build()
        okHttpClient.newCall(request).execute().use { response ->
            if (!response.isSuccessful) {
                throw ApiException(
                    code = "download_failed",
                    message = "Download failed (${response.code}).",
                    status = response.code,
                )
            }
            val body = response.body ?: throw ApiException(
                code = "download_failed",
                message = "Download returned an empty body.",
            )
            body.byteStream().use { stream ->
                db.savePageFile(workId, pageIndex, stream)
            }
        }
    }

    /** Build an avatar/page URL for a stored relative path (used by image callers). */
    fun resolve(path: String): String = imagePipeline.resolveUrl(path)

    /** Absolute origin for diagnostics-free display of server host. */
    fun originHost(baseUrl: String): String = ServerOrigin.normalize(baseUrl) ?: baseUrl

    companion object {
        /** Apply server `ReadProgressDto` (0..1 `pct`) to a `ReadWorkCard` (0..100 `progressPct`). */
        fun applyReadProgressToCard(card: ReadWorkCard, progress: ReadProgressDto): ReadWorkCard =
            card.copy(progress = progress, progressPct = (progress.pct * 100.0).coerceIn(0.0, 100.0))
    }
}
