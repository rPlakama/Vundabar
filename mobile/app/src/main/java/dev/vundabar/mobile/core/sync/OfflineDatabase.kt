package dev.vundabar.mobile.core.sync

import android.content.ContentValues
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import android.database.sqlite.SQLiteStatement
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.downloads.DownloadScope
import dev.vundabar.mobile.core.downloads.DownloadStatus
import dev.vundabar.mobile.core.downloads.DownloadStorageKind
import dev.vundabar.mobile.core.downloads.DownloadTaskRecord
import dev.vundabar.mobile.core.network.dto.VundabarJson
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.util.concurrent.atomic.AtomicLong
import javax.inject.Inject
import javax.inject.Singleton

/**
 * Local SQLite store for offline progress, cached reader payloads and
 * downloaded work files (W6-M5).
 *
 * Android's platform SQLite (`SQLiteOpenHelper`) is used instead of Room so
 * the client stays within the verified offline Gradle dependency set while
 * still giving real SQLite transactions/WAL; all calls are blocking and must
 * be invoked from a background dispatcher by [OfflineStore].
 */
@Singleton
class OfflineDatabase @Inject constructor(
    @ApplicationContext private val context: Context,
) {
    private val helper: Helper by lazy { Helper(context.applicationContext) }
    private val db: SQLiteDatabase get() = helper.writableDatabase
    private val writeEpoch = AtomicLong(0L)
    private val lastCheckpointEpoch = AtomicLong(0L)
    private val checkpointLock = Any()
    private val enqueueLock = Any()
    private var cachedEnqueueDb: SQLiteDatabase? = null
    private var cachedEnqueueStmt: SQLiteStatement? = null

    init {
        // Touching the helper on first use is enough; WAL keeps readers unblocked.
    }

    // ---- WAL checkpointing -------------------------------------------------

    fun bumpWriteEpoch() {
        writeEpoch.incrementAndGet()
    }

    fun checkpointIfDirty() {
        synchronized(checkpointLock) {
            val epoch = writeEpoch.get()
            if (epoch == lastCheckpointEpoch.get()) return
            if (runPassiveCheckpoint()) {
                lastCheckpointEpoch.set(epoch)
            }
        }
    }

    private fun runPassiveCheckpoint(): Boolean {
        val database = db
        if (database.isReadOnly) return false
        return runCatching {
            database.rawQuery("PRAGMA wal_checkpoint(PASSIVE)", null).use { cursor ->
                cursor.moveToFirst()
            }
            true
        }.getOrDefault(false)
    }

    // ---- Pending progress queue (fsync-backed TRACK_POOL) ------------------

    /**
     * Enqueue (or replace) the latest offline progress for (space, entryId).
     * Never allows an older `queued_at` to overwrite a newer pooled entry, so
     * concurrent async submissions cannot regress local durability.
     */
    fun enqueueProgress(space: SyncSpace, entryId: Long, payloadJson: String, queuedAt: Long) {
        val changed = synchronized(enqueueLock) {
            val database = db
            val stmt = if (cachedEnqueueDb === database && cachedEnqueueStmt != null) {
                cachedEnqueueStmt!!
            } else {
                runCatching { cachedEnqueueStmt?.close() }
                val sql = """
                    INSERT INTO $TABLE_PROGRESS (space, entry_id, payload_json, queued_at)
                    VALUES (?, ?, ?, ?)
                    ON CONFLICT(space, entry_id) DO UPDATE SET
                        payload_json = excluded.payload_json,
                        queued_at = excluded.queued_at
                    WHERE excluded.queued_at >= $TABLE_PROGRESS.queued_at
                """.trimIndent()
                database.compileStatement(sql).also {
                    cachedEnqueueDb = database
                    cachedEnqueueStmt = it
                }
            }
            try {
                stmt.clearBindings()
                stmt.bindString(1, space.wire)
                stmt.bindLong(2, entryId)
                stmt.bindString(3, payloadJson)
                stmt.bindLong(4, queuedAt)
                stmt.executeUpdateDelete()
            } catch (t: Throwable) {
                runCatching { stmt.close() }
                cachedEnqueueStmt = null
                cachedEnqueueDb = null
                throw t
            }
        }
        if (changed > 0) bumpWriteEpoch()
    }

    fun pendingProgress(): List<QueuedProgress> {
        val out = mutableListOf<QueuedProgress>()
        db.query(
            TABLE_PROGRESS,
            arrayOf("space", "entry_id", "payload_json", "queued_at"),
            null,
            null,
            null,
            null,
            "queued_at ASC, entry_id ASC",
        ).use { cursor ->
            while (cursor.moveToNext()) {
                val space = SyncSpace.fromWire(cursor.getString(0))
                out.add(QueuedProgress(space, cursor.getLong(1), cursor.getString(2), cursor.getLong(3)))
            }
        }
        return out
    }

    fun pendingCount(): Int =
        db.compileStatement("SELECT COUNT(*) FROM $TABLE_PROGRESS").use { stmt ->
            stmt.simpleQueryForLong().toInt()
        }

    fun latestPending(space: SyncSpace, entryId: Long): QueuedProgress? {
        db.query(
            TABLE_PROGRESS,
            arrayOf("space", "entry_id", "payload_json", "queued_at"),
            "space = ? AND entry_id = ?",
            arrayOf(space.wire, entryId.toString()),
            null,
            null,
            "queued_at DESC",
            "1",
        ).use { cursor ->
            if (!cursor.moveToFirst()) return null
            val resolvedSpace = SyncSpace.fromWire(cursor.getString(0))
            return QueuedProgress(resolvedSpace, cursor.getLong(1), cursor.getString(2), cursor.getLong(3))
        }
    }

    fun removePending(space: SyncSpace, entryId: Long): Int {
        val deleted = db.delete(TABLE_PROGRESS, "space = ? AND entry_id = ?", arrayOf(space.wire, entryId.toString()))
        if (deleted > 0) bumpWriteEpoch()
        return deleted
    }

    /**
     * Remove the pooled entry only if no newer write replaced it while a POST
     * was in flight (`queued_at <= maxQueuedAt`).
     */
    fun removePendingIfNotNewer(space: SyncSpace, entryId: Long, maxQueuedAt: Long): Int {
        val deleted = db.delete(
            TABLE_PROGRESS,
            "space = ? AND entry_id = ? AND queued_at <= ?",
            arrayOf(space.wire, entryId.toString(), maxQueuedAt.toString()),
        )
        if (deleted > 0) bumpWriteEpoch()
        return deleted
    }

    /** Key for batched conditional removal from `pending_progress`. */
    data class PendingKey(val space: SyncSpace, val entryId: Long, val maxQueuedAt: Long)

    /**
     * Remove multiple synced entries in a single SQLite transaction so a batch
     * sync pass incurs one WAL commit instead of N separate fsyncs.
     */
    fun removePendingBatch(entries: List<PendingKey>): Int {
        if (entries.isEmpty()) return 0
        var total = 0
        val database = db
        database.beginTransaction()
        try {
            for (entry in entries) {
                total += database.delete(
                    TABLE_PROGRESS,
                    "space = ? AND entry_id = ? AND queued_at <= ?",
                    arrayOf(entry.space.wire, entry.entryId.toString(), entry.maxQueuedAt.toString()),
                )
            }
            database.setTransactionSuccessful()
        } finally {
            database.endTransaction()
        }
        if (total > 0) bumpWriteEpoch()
        return total
    }

    /** Persist/read the last bidirectional sync ring cursor (Unix ms). */
    fun syncCursorMs(): Long? = getPayload(OfflineCacheKeys.SYNC_CURSOR)?.toLongOrNull()

    fun setSyncCursorMs(cursorMs: Long) {
        if (cursorMs > 0L) putPayload(OfflineCacheKeys.SYNC_CURSOR, cursorMs.toString(), cursorMs)
    }

    fun clearSyncCursor() {
        deletePayload(OfflineCacheKeys.SYNC_CURSOR)
    }

    fun clearPending() {
        val deleted = db.delete(TABLE_PROGRESS, null, null)
        if (deleted > 0) bumpWriteEpoch()
    }

    fun clearPendingAndCursor() {
        val database = db
        var deleted = 0
        database.beginTransaction()
        try {
            deleted = database.delete(TABLE_PROGRESS, null, null)
            database.delete(TABLE_PAYLOAD, "cache_key = ?", arrayOf(OfflineCacheKeys.SYNC_CURSOR))
            database.setTransactionSuccessful()
        } finally {
            database.endTransaction()
        }
        if (deleted > 0) bumpWriteEpoch()
    }

    // ---- Generic JSON payload cache (manifests, chapters, work cards) ----

    fun putPayload(key: String, payloadJson: String, cachedAt: Long = System.currentTimeMillis()) {
        val values = ContentValues().apply {
            put("cache_key", key)
            put("payload_json", payloadJson)
            put("cached_at", cachedAt)
        }
        db.insertWithOnConflict(TABLE_PAYLOAD, null, values, SQLiteDatabase.CONFLICT_REPLACE)
    }

    fun getPayload(key: String): String? {
        db.query(TABLE_PAYLOAD, arrayOf("payload_json"), "cache_key = ?", arrayOf(key), null, null, null).use { cursor ->
            return if (cursor.moveToFirst()) cursor.getString(0) else null
        }
    }

    fun deletePayload(key: String) {
        db.delete(TABLE_PAYLOAD, "cache_key = ?", arrayOf(key))
    }

    // ---- Offline downloads -------------------------------------------------

    fun markWorkDownloaded(meta: DownloadedWork) {
        val values = ContentValues().apply {
            put("work_id", meta.workId)
            put("title", meta.title)
            put("reader_kind", meta.readerKind)
            put("downloaded_at", meta.downloadedAt)
            put("page_count", meta.pageCount)
            put("chapter_count", meta.chapterCount)
        }
        db.insertWithOnConflict(TABLE_DOWNLOADS, null, values, SQLiteDatabase.CONFLICT_REPLACE)
    }

    fun downloadedWorks(): List<DownloadedWork> {
        val out = mutableListOf<DownloadedWork>()
        db.query(
            TABLE_DOWNLOADS,
            arrayOf("work_id", "title", "reader_kind", "downloaded_at", "page_count", "chapter_count"),
            null,
            null,
            null,
            null,
            "downloaded_at DESC",
        ).use { cursor ->
            while (cursor.moveToNext()) {
                out.add(
                    DownloadedWork(
                        workId = cursor.getLong(0),
                        title = cursor.getString(1),
                        readerKind = cursor.getString(2),
                        downloadedAt = cursor.getLong(3),
                        pageCount = cursor.getInt(4),
                        chapterCount = cursor.getInt(5),
                    ),
                )
            }
        }
        return out
    }

    fun isDownloaded(workId: Long): Boolean {
        db.query(TABLE_DOWNLOADS, arrayOf("work_id"), "work_id = ?", arrayOf(workId.toString()), null, null, null).use { cursor ->
            return cursor.moveToFirst()
        }
    }

    fun removeDownloadedWork(workId: Long) {
        db.beginTransaction()
        try {
            db.delete(TABLE_DOWNLOADS, "work_id = ?", arrayOf(workId.toString()))
            db.delete(
                TABLE_PAYLOAD,
                "cache_key IN (?, ?, ?) OR cache_key LIKE ?",
                arrayOf(
                    OfflineCacheKeys.work(workId),
                    OfflineCacheKeys.detail(workId),
                    OfflineCacheKeys.manifest(workId),
                    OfflineCacheKeys.chapterPrefix(workId),
                ),
            )
            db.delete(TABLE_PAGE_FILES, "work_id = ?", arrayOf(workId.toString()))
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
        File(context.filesDir, "offline/pages/$workId").deleteRecursively()
    }

    // ---- Offline page files ------------------------------------------------

    /** Persist a fetched page image for offline reading via temp file + atomic rename. */
    fun savePageFile(workId: Long, pageIndex: Long, bytes: ByteArray): String =
        savePageFile(workId, pageIndex, bytes.inputStream())

    /** Stream a page image into a temp file and atomically rename into place. */
    fun savePageFile(workId: Long, pageIndex: Long, input: InputStream): String {
        val dir = File(context.filesDir, "offline/pages/$workId").apply { mkdirs() }
        val target = File(dir, "$pageIndex.page")
        val tmp = File.createTempFile("page-$pageIndex-", ".tmp", dir)
        var renamed = false
        try {
            FileOutputStream(tmp).use { out ->
                input.copyTo(out, STREAM_BUFFER_BYTES)
                out.flush()
            }
            if (!tmp.renameTo(target)) {
                if (target.exists()) target.delete()
                if (!tmp.renameTo(target)) {
                    throw IOException("Failed to move downloaded page into place: ${target.name}")
                }
            }
            renamed = true
        } finally {
            if (!renamed) tmp.delete()
        }
        val values = ContentValues().apply {
            put("work_id", workId)
            put("page_index", pageIndex)
            put("file_path", target.absolutePath)
        }
        db.insertWithOnConflict(TABLE_PAGE_FILES, null, values, SQLiteDatabase.CONFLICT_REPLACE)
        return target.absolutePath
    }

    fun pageFile(workId: Long, pageIndex: Long): File? {
        db.query(
            TABLE_PAGE_FILES,
            arrayOf("file_path"),
            "work_id = ? AND page_index = ?",
            arrayOf(workId.toString(), pageIndex.toString()),
            null,
            null,
            null,
        ).use { cursor ->
            if (!cursor.moveToFirst()) return null
            val file = File(cursor.getString(0))
            return if (file.isFile && file.length() > 0) file else null
        }
    }

    fun pageFiles(workId: Long): List<File> {
        val out = mutableListOf<File>()
        db.query(
            TABLE_PAGE_FILES,
            arrayOf("file_path"),
            "work_id = ?",
            arrayOf(workId.toString()),
            null,
            null,
            "page_index ASC",
        ).use { cursor ->
            while (cursor.moveToNext()) {
                val file = File(cursor.getString(0))
                if (file.isFile) out.add(file)
            }
        }
        return out
    }

    // ---- Download Manager tasks (v2) ---------------------------------------

    fun upsertDownloadTask(task: DownloadTaskRecord) {
        val values = ContentValues().apply {
            put("id", task.id)
            put("scope", task.scope.wire)
            put("item_id", task.itemId)
            if (task.secondaryId != null) put("secondary_id", task.secondaryId) else putNull("secondary_id")
            if (task.parentTitle != null) put("parent_title", task.parentTitle) else putNull("parent_title")
            put("title", task.title)
            if (task.subtitle != null) put("subtitle", task.subtitle) else putNull("subtitle")
            put("url", task.url)
            put("file_name", task.fileName)
            if (task.mimeType != null) put("mime_type", task.mimeType) else putNull("mime_type")
            if (task.qualityLabel != null) put("quality_label", task.qualityLabel) else putNull("quality_label")
            put("status", task.status.wire)
            put("downloaded_bytes", task.downloadedBytes)
            put("total_bytes", task.totalBytes)
            if (task.etag != null) put("etag", task.etag) else putNull("etag")
            put("storage_kind", task.storageKind.wire)
            put("destination_uri", task.destinationUri)
            if (task.errorMessage != null) put("error_message", task.errorMessage) else putNull("error_message")
            put("retry_count", task.retryCount)
            put("created_at", task.createdAt)
            put("updated_at", task.updatedAt)
        }
        db.insertWithOnConflict(TABLE_DOWNLOAD_TASKS, null, values, SQLiteDatabase.CONFLICT_REPLACE)
        bumpWriteEpoch()
    }

    fun listDownloadTasks(): List<DownloadTaskRecord> {
        val out = mutableListOf<DownloadTaskRecord>()
        db.query(
            TABLE_DOWNLOAD_TASKS,
            arrayOf(
                "id", "scope", "item_id", "secondary_id", "parent_title", "title", "subtitle",
                "url", "file_name", "mime_type", "quality_label", "status",
                "downloaded_bytes", "total_bytes", "etag", "storage_kind", "destination_uri",
                "error_message", "retry_count", "created_at", "updated_at",
            ),
            null,
            null,
            null,
            null,
            "updated_at DESC, created_at DESC",
        ).use { c ->
            while (c.moveToNext()) {
                out.add(
                    DownloadTaskRecord(
                        id = c.getString(0),
                        scope = DownloadScope.fromWire(c.getString(1)),
                        itemId = c.getLong(2),
                        secondaryId = if (c.isNull(3)) null else c.getLong(3),
                        parentTitle = if (c.isNull(4)) null else c.getString(4),
                        title = c.getString(5),
                        subtitle = if (c.isNull(6)) null else c.getString(6),
                        url = c.getString(7),
                        fileName = c.getString(8),
                        mimeType = if (c.isNull(9)) null else c.getString(9),
                        qualityLabel = if (c.isNull(10)) null else c.getString(10),
                        status = DownloadStatus.fromWire(c.getString(11)),
                        downloadedBytes = c.getLong(12),
                        totalBytes = c.getLong(13),
                        etag = if (c.isNull(14)) null else c.getString(14),
                        storageKind = DownloadStorageKind.fromWire(c.getString(15)),
                        destinationUri = c.getString(16),
                        errorMessage = if (c.isNull(17)) null else c.getString(17),
                        retryCount = c.getInt(18),
                        createdAt = c.getLong(19),
                        updatedAt = c.getLong(20),
                    ),
                )
            }
        }
        return out
    }

    fun deleteDownloadTask(id: String) {
        val deleted = db.delete(TABLE_DOWNLOAD_TASKS, "id = ?", arrayOf(id))
        if (deleted > 0) bumpWriteEpoch()
    }

    fun resetInFlightDownloadsToPaused() {
        val values = ContentValues().apply {
            put("status", DownloadStatus.Paused.wire)
            put("updated_at", System.currentTimeMillis())
        }
        val updated = db.update(
            TABLE_DOWNLOAD_TASKS,
            values,
            "status IN (?, ?)",
            arrayOf(DownloadStatus.Downloading.wire, DownloadStatus.Queued.wire),
        )
        if (updated > 0) bumpWriteEpoch()
    }

    private class Helper(context: Context) : SQLiteOpenHelper(context, DB_NAME, null, DB_VERSION) {
        override fun onConfigure(db: SQLiteDatabase) {
            super.onConfigure(db)
            db.enableWriteAheadLogging()
        }

        override fun onOpen(db: SQLiteDatabase) {
            super.onOpen(db)
            if (!db.isReadOnly) {
                db.rawQuery("PRAGMA cache_size = -8192", null).use { it.moveToFirst() }
                db.rawQuery("PRAGMA synchronous = NORMAL", null).use { it.moveToFirst() }
                db.rawQuery("PRAGMA busy_timeout = 5000", null).use { it.moveToFirst() }
            }
        }

        override fun onCreate(db: SQLiteDatabase) {
            db.execSQL(
                """
                CREATE TABLE IF NOT EXISTS $TABLE_PROGRESS (
                    space TEXT NOT NULL,
                    entry_id INTEGER NOT NULL,
                    payload_json TEXT NOT NULL,
                    queued_at INTEGER NOT NULL,
                    PRIMARY KEY (space, entry_id)
                )
                """.trimIndent(),
            )
            db.execSQL(
                """
                CREATE TABLE IF NOT EXISTS $TABLE_PAYLOAD (
                    cache_key TEXT PRIMARY KEY NOT NULL,
                    payload_json TEXT NOT NULL,
                    cached_at INTEGER NOT NULL
                )
                """.trimIndent(),
            )
            db.execSQL(
                """
                CREATE TABLE IF NOT EXISTS $TABLE_DOWNLOADS (
                    work_id INTEGER PRIMARY KEY NOT NULL,
                    title TEXT NOT NULL,
                    reader_kind TEXT NOT NULL,
                    downloaded_at INTEGER NOT NULL,
                    page_count INTEGER NOT NULL DEFAULT 0,
                    chapter_count INTEGER NOT NULL DEFAULT 0
                )
                """.trimIndent(),
            )
            db.execSQL(
                """
                CREATE TABLE IF NOT EXISTS $TABLE_PAGE_FILES (
                    work_id INTEGER NOT NULL,
                    page_index INTEGER NOT NULL,
                    file_path TEXT NOT NULL,
                    PRIMARY KEY (work_id, page_index)
                )
                """.trimIndent(),
            )
            createDownloadTasksTable(db)
        }

        override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) {
            if (oldVersion < 1) onCreate(db)
            if (oldVersion < 2) createDownloadTasksTable(db)
        }

        private fun createDownloadTasksTable(db: SQLiteDatabase) {
            db.execSQL(
                """
                CREATE TABLE IF NOT EXISTS $TABLE_DOWNLOAD_TASKS (
                    id TEXT PRIMARY KEY NOT NULL,
                    scope TEXT NOT NULL,
                    item_id INTEGER NOT NULL,
                    secondary_id INTEGER,
                    parent_title TEXT,
                    title TEXT NOT NULL,
                    subtitle TEXT,
                    url TEXT NOT NULL,
                    file_name TEXT NOT NULL,
                    mime_type TEXT,
                    quality_label TEXT,
                    status TEXT NOT NULL,
                    downloaded_bytes INTEGER NOT NULL DEFAULT 0,
                    total_bytes INTEGER NOT NULL DEFAULT 0,
                    etag TEXT,
                    storage_kind TEXT NOT NULL,
                    destination_uri TEXT NOT NULL,
                    error_message TEXT,
                    retry_count INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL
                )
                """.trimIndent(),
            )
            db.execSQL(
                "CREATE INDEX IF NOT EXISTS idx_download_tasks_scope_status ON $TABLE_DOWNLOAD_TASKS(scope, status, updated_at DESC)",
            )
        }
    }

    private companion object {
        const val DB_NAME = "vundabar_offline.db"
        const val DB_VERSION = 2
        const val TABLE_PROGRESS = "pending_progress"
        const val TABLE_PAYLOAD = "payload_cache"
        const val TABLE_DOWNLOADS = "offline_downloads"
        const val TABLE_PAGE_FILES = "offline_page_files"
        const val TABLE_DOWNLOAD_TASKS = "download_tasks"
        const val STREAM_BUFFER_BYTES = 16 * 1024
    }
}

/** Single source of truth for `payload_cache` key formats. */
object OfflineCacheKeys {
    const val SYNC_CURSOR = "sync_cursor_v1"

    fun work(workId: Long): String = "work:$workId"
    fun detail(workId: Long): String = "detail:$workId"
    fun manifest(workId: Long): String = "manifest:$workId"
    fun chapterPrefix(workId: Long): String = "$workId:chapter:%"
    fun chapter(workId: Long, idx: Long, lang: String?, translated: Boolean): String =
        if (translated && !lang.isNullOrBlank()) "$workId:chapter:$idx:t:$lang" else "$workId:chapter:$idx:src"
}

/** Convenience extension to decode a cached JSON payload with kotlinx.serialization. */
inline fun <reified T> OfflineDatabase.getJson(key: String): T? {
    val raw = getPayload(key) ?: return null
    return runCatching { VundabarJson.decodeFromString<T>(raw) }.getOrNull()
}

/** Convenience extension to encode a JSON payload. */
inline fun <reified T> OfflineDatabase.putJson(key: String, value: T) {
    putPayload(key, VundabarJson.encodeToString(value))
}
