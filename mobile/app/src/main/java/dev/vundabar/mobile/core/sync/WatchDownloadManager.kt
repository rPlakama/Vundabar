package dev.vundabar.mobile.core.sync

import android.content.Context
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.AuthHeaders
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.rust.RustBackendBridge
import dev.vundabar.mobile.core.rust.RustStartDownloadRequest
import dev.vundabar.mobile.core.rust.RustWatchDownloadRecord
import java.io.File
import java.io.FileOutputStream
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

/** Quality preset for offline Watch downloads. */
enum class WatchDownloadQuality(val label: String, val maxHeight: Int?) {
    Original("Original", null),
    FullHd("1080p MP4", 1080),
    Hd("720p MP4", 720),
    Sd("480p MP4", 480),
}

/**
 * Offline Watch download manager backed by the native Rust SQLite WAL +
 * resumable HTTP/2 Range downloader ([RustBackendBridge]) when loaded, with a
 * clean pure-Kotlin OkHttp + [OfflineStore] fallback for JVM tests / non-NDK builds.
 */
@Singleton
class WatchDownloadManager @Inject constructor(
    @ApplicationContext private val context: Context,
    private val credentials: ServerCredentialsStore,
    private val okHttp: OkHttpClient,
    private val offlineDb: OfflineDatabase,
) {
    private val _downloads = MutableStateFlow<List<RustWatchDownloadRecord>>(emptyList())
    val downloads: StateFlow<List<RustWatchDownloadRecord>> = _downloads.asStateFlow()

    private val watchDir: File
        get() = File(context.filesDir, "offline/watch").apply { mkdirs() }

    private fun ensureRustStore() {
        if (RustBackendBridge.isNativeLoaded) {
            val dbFile = File(context.filesDir, "vundabar_mobile_core.db")
            RustBackendBridge.initStoreSafe(dbFile.absolutePath)
        }
    }

    suspend fun refresh(): List<RustWatchDownloadRecord> = withContext(Dispatchers.IO) {
        ensureRustStore()
        val list = if (RustBackendBridge.isNativeLoaded) {
            RustBackendBridge.listWatchDownloadsSafe()
        } else {
            loadFallbackList()
        }
        _downloads.value = list
        list
    }

    suspend fun localPlayableFile(itemId: Long): File? = withContext(Dispatchers.IO) {
        val managed = offlineDb.listDownloadTasks().firstOrNull {
            it.scope == dev.vundabar.mobile.core.downloads.DownloadScope.Watch &&
                it.itemId == itemId &&
                it.status == dev.vundabar.mobile.core.downloads.DownloadStatus.Completed &&
                !it.destinationUri.startsWith("content://")
        }
        if (managed != null) {
            val mf = File(managed.destinationUri)
            if (mf.isFile && mf.length() > 0L) return@withContext mf
        }
        val list = _downloads.value.ifEmpty { refresh() }
        val rec = list.firstOrNull { it.itemId == itemId && it.status == "completed" } ?: return@withContext null
        val f = File(rec.filePath)
        if (f.isFile && f.length() > 0L) f else null
    }

    suspend fun download(
        itemId: Long,
        mediaFileId: Long,
        title: String,
        container: String,
        quality: WatchDownloadQuality,
    ): Result<RustWatchDownloadRecord> = withContext(Dispatchers.IO) {
        val creds = credentials.current()
            ?: return@withContext Result.failure(IllegalStateException("Not connected to a server"))
        val ext = if (quality.maxHeight != null) "mp4" else container.ifBlank { "mkv" }.lowercase().take(8)
        val destFile = File(watchDir, "item_${itemId}_${quality.maxHeight ?: "orig"}.$ext")
        val path = buildString {
            append("/api/v1/watch/download/$mediaFileId")
            quality.maxHeight?.let { append("?max_height=$it") }
        }
        val url = ServerOrigin.resolve(creds.activeBaseUrl, path)
        val authPair = AuthHeaders.authHeaderPair(creds)
        val authName = authPair?.first
        val authVal = authPair?.second

        ensureRustStore()
        if (RustBackendBridge.isNativeLoaded) {
            val req = RustStartDownloadRequest(
                itemId = itemId,
                mediaFileId = mediaFileId,
                title = title,
                url = url,
                qualityLabel = quality.label,
                destPath = destFile.absolutePath,
                authHeaderName = authName,
                authHeaderValue = authVal,
            )
            val completed = RustBackendBridge.startWatchDownloadSafe(req)
            refresh()
            return@withContext if (completed != null) {
                Result.success(completed)
            } else {
                Result.failure(IllegalStateException("Rust download failed"))
            }
        }

        // Pure-Kotlin resumable Range + ETag/If-Range fallback.
        runCatching {
            val prev = loadFallbackList().firstOrNull { it.itemId == itemId }
            var resumeOffset = if (destFile.isFile) destFile.length() else 0L
            val reqBuilder = Request.Builder().url(url)
            val prevEtag = prev?.etag
            if (resumeOffset > 0L && !prevEtag.isNullOrBlank()) {
                reqBuilder.header("Range", "bytes=$resumeOffset-")
                reqBuilder.header("If-Range", prevEtag)
            } else {
                resumeOffset = 0L
            }
            val resp = okHttp.newCall(reqBuilder.build()).execute()
            resp.use { r ->
                if (!r.isSuccessful) error("Download failed (HTTP ${r.code})")
                val partial = r.code == 206
                val body = r.body ?: error("Empty download response")
                val len = body.contentLength().coerceAtLeast(0L)
                val total = if (partial) resumeOffset + len else {
                    resumeOffset = 0L
                    len
                }
                val etag = r.header("ETag")
                var rec = RustWatchDownloadRecord(
                    itemId = itemId,
                    mediaFileId = mediaFileId,
                    title = title,
                    qualityLabel = quality.label,
                    filePath = destFile.absolutePath,
                    totalBytes = total,
                    downloadedBytes = resumeOffset,
                    etag = etag,
                    status = "downloading",
                    updatedAt = System.currentTimeMillis(),
                )
                saveFallbackRecord(rec)
                FileOutputStream(destFile, partial).use { out ->
                    val buf = ByteArray(64 * 1024)
                    var written = resumeOffset
                    var sinceFlush = 0L
                    body.byteStream().use { input ->
                        while (true) {
                            val n = input.read(buf)
                            if (n <= 0) break
                            out.write(buf, 0, n)
                            written += n
                            sinceFlush += n
                            if (sinceFlush >= 512 * 1024) {
                                sinceFlush = 0L
                                rec = rec.copy(downloadedBytes = written, updatedAt = System.currentTimeMillis())
                                saveFallbackRecord(rec)
                            }
                        }
                    }
                    rec = rec.copy(
                        downloadedBytes = written,
                        totalBytes = if (total > 0L) total else written,
                        status = "completed",
                        updatedAt = System.currentTimeMillis(),
                    )
                }
                saveFallbackRecord(rec)
                rec
            }
        }
    }

    suspend fun delete(itemId: Long) = withContext(Dispatchers.IO) {
        ensureRustStore()
        if (RustBackendBridge.isNativeLoaded) {
            RustBackendBridge.deleteWatchDownloadSafe(itemId)
        } else {
            val current = loadFallbackList()
            current.firstOrNull { it.itemId == itemId }?.let { File(it.filePath).delete() }
            saveFallbackList(current.filterNot { it.itemId == itemId })
        }
        refresh()
    }

    private fun loadFallbackList(): List<RustWatchDownloadRecord> {
        val raw = offlineDb.getPayload(FALLBACK_KEY) ?: return emptyList()
        return runCatching { VundabarJson.decodeFromString<List<RustWatchDownloadRecord>>(raw) }
            .getOrDefault(emptyList())
    }

    private fun saveFallbackRecord(record: RustWatchDownloadRecord) {
        val next = loadFallbackList().filterNot { it.itemId == record.itemId } + record
        saveFallbackList(next)
    }

    private fun saveFallbackList(list: List<RustWatchDownloadRecord>) {
        val raw = VundabarJson.encodeToString(
            kotlinx.serialization.builtins.ListSerializer(RustWatchDownloadRecord.serializer()),
            list,
        )
        offlineDb.putPayload(FALLBACK_KEY, raw)
        _downloads.value = list
    }

    private companion object {
        const val FALLBACK_KEY = "watch_downloads_v1"
    }
}
