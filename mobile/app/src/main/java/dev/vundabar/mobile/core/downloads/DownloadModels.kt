package dev.vundabar.mobile.core.downloads

import kotlinx.serialization.Serializable

/** Media space scope owned by the Download Manager. */
@Serializable
enum class DownloadScope(val wire: String, val label: String, val subdir: String) {
    Watch("watch", "Watch", "watch"),
    Read("read", "Read", "read"),
    Listen("listen", "Listen", "listen");

    companion object {
        fun fromWire(raw: String?): DownloadScope =
            entries.firstOrNull { it.wire == raw } ?: Listen
    }
}

/** Lifecycle status of one persisted download task. */
@Serializable
enum class DownloadStatus(val wire: String, val label: String) {
    Queued("queued", "Queued"),
    Downloading("downloading", "Downloading"),
    Paused("paused", "Paused"),
    Completed("completed", "Completed"),
    Failed("failed", "Failed"),
    Cancelled("cancelled", "Cancelled");

    val isTerminal: Boolean
        get() = this == Completed || this == Cancelled

    val isActiveOrPending: Boolean
        get() = this == Queued || this == Downloading

    companion object {
        fun fromWire(raw: String?): DownloadStatus =
            entries.firstOrNull { it.wire == raw } ?: Paused
    }
}

/** Storage backend chosen for a scope. */
@Serializable
enum class DownloadStorageKind(val wire: String, val label: String) {
    InternalApp("internal", "Internal app storage"),
    ExternalApp("external", "App external / SD"),
    SafTree("saf", "Custom folder");

    companion object {
        fun fromWire(raw: String?): DownloadStorageKind =
            entries.firstOrNull { it.wire == raw } ?: InternalApp
    }
}

/** Speed-cap presets exposed as M3 FilterChips. `0L` means unlimited. */
enum class DownloadSpeedPreset(val label: String, val bytesPerSecond: Long) {
    Unlimited("Unlimited", 0L),
    Kbps512("512 KB/s", 512L * 1024L),
    Mbps1("1 MB/s", 1L * 1024L * 1024L),
    Mbps2("2 MB/s", 2L * 1024L * 1024L),
    Mbps5("5 MB/s", 5L * 1024L * 1024L),
    Mbps10("10 MB/s", 10L * 1024L * 1024L),
    Mbps25("25 MB/s", 25L * 1024L * 1024L),
}

/** Per-scope storage, concurrency, and speed overrides (nested inside global limits). */
@Serializable
data class ScopeDownloadConfig(
    val storageKind: DownloadStorageKind = DownloadStorageKind.InternalApp,
    val externalVolumeIndex: Int = 0,
    val customTreeUri: String? = null,
    val customDisplayName: String? = null,
    val maxConcurrentOverride: Int? = null,
    val speedLimitBytesPerSecOverride: Long? = null,
)

/** Global + per-scope Download Manager configuration. */
@Serializable
data class DownloadConfig(
    val globalMaxConcurrent: Int = 2,
    val globalSpeedLimitBytesPerSec: Long = 0L,
    val wifiOnly: Boolean = false,
    val autoRetryCount: Int = 2,
    val scopes: Map<String, ScopeDownloadConfig> = defaultScopes(),
) {
    fun forScope(scope: DownloadScope): ScopeDownloadConfig =
        scopes[scope.wire] ?: ScopeDownloadConfig()

    fun effectiveMaxConcurrent(scope: DownloadScope): Int {
        val global = globalMaxConcurrent.coerceIn(MIN_CONCURRENT, MAX_CONCURRENT)
        val override = forScope(scope).maxConcurrentOverride
        return if (override != null) override.coerceIn(MIN_CONCURRENT, global) else global
    }

    fun effectiveSpeedLimit(scope: DownloadScope): Long {
        val global = globalSpeedLimitBytesPerSec.coerceAtLeast(0L)
        val override = forScope(scope).speedLimitBytesPerSecOverride?.coerceAtLeast(0L)
        return when {
            override == null -> global
            global == 0L -> override
            override == 0L -> global
            else -> minOf(global, override)
        }
    }

    companion object {
        const val MIN_CONCURRENT = 1
        const val MAX_CONCURRENT = 6

        fun defaultScopes(): Map<String, ScopeDownloadConfig> =
            DownloadScope.entries.associate { it.wire to ScopeDownloadConfig() }
    }
}

/** Persisted Download Manager task record (`download_tasks` table). */
@Serializable
data class DownloadTaskRecord(
    val id: String,
    val scope: DownloadScope,
    val itemId: Long,
    val secondaryId: Long? = null,
    val parentTitle: String? = null,
    val title: String,
    val subtitle: String? = null,
    val url: String = "",
    val fileName: String = "",
    val mimeType: String? = null,
    val qualityLabel: String? = null,
    val status: DownloadStatus = DownloadStatus.Queued,
    val downloadedBytes: Long = 0L,
    val totalBytes: Long = 0L,
    val etag: String? = null,
    val storageKind: DownloadStorageKind = DownloadStorageKind.InternalApp,
    val destinationUri: String = "",
    val errorMessage: String? = null,
    val retryCount: Int = 0,
    val createdAt: Long = 0L,
    val updatedAt: Long = 0L,
) {
    val progressFraction: Float
        get() = if (totalBytes > 0L) (downloadedBytes.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f) else 0f
}

/** Ephemeral live throughput snapshot (never written to SQLite per chunk). */
data class DownloadProgressSnapshot(
    val taskId: String,
    val speedBytesPerSec: Long = 0L,
    val etaSeconds: Long? = null,
)

/** Info about one selectable app-managed storage volume. */
data class StorageVolumeInfo(
    val kind: DownloadStorageKind,
    val volumeIndex: Int,
    val label: String,
    val path: String,
    val freeBytes: Long,
    val totalBytes: Long,
    val removable: Boolean = false,
)

/** Pure scheduling helper selecting which queued tasks may start given global + nested scope caps. */
object DownloadQueuePolicy {
    fun selectNextToStart(
        tasks: List<DownloadTaskRecord>,
        config: DownloadConfig,
    ): List<DownloadTaskRecord> {
        val globalMax = config.globalMaxConcurrent.coerceIn(
            DownloadConfig.MIN_CONCURRENT,
            DownloadConfig.MAX_CONCURRENT,
        )
        var activeGlobal = tasks.count { it.status == DownloadStatus.Downloading }
        if (activeGlobal >= globalMax) return emptyList()

        val activeByScope = tasks
            .filter { it.status == DownloadStatus.Downloading }
            .groupingBy { it.scope }
            .eachCount()
            .toMutableMap()

        val queued = tasks
            .filter { it.status == DownloadStatus.Queued }
            .sortedWith(compareBy({ it.createdAt }, { it.id }))

        val selected = mutableListOf<DownloadTaskRecord>()
        for (candidate in queued) {
            if (activeGlobal >= globalMax) break
            val scopeCap = config.effectiveMaxConcurrent(candidate.scope)
            val activeInScope = activeByScope[candidate.scope] ?: 0
            if (activeInScope >= scopeCap) continue
            selected.add(candidate)
            activeGlobal += 1
            activeByScope[candidate.scope] = activeInScope + 1
        }
        return selected
    }

    fun retryBackoffMs(retryAttempt: Int): Long {
        val clamped = retryAttempt.coerceIn(1, 5)
        return 1_500L shl (clamped - 1)
    }

    fun taskIdForWatch(itemId: Long): String = "watch:$itemId"
    fun taskIdForRead(workId: Long): String = "read:$workId"
    fun taskIdForListen(trackId: Long): String = "listen:$trackId"

    fun sanitizeFileName(raw: String, fallback: String): String {
        val cleaned = raw
            .replace(Regex("""[\\/:*?"<>|\u0000-\u001F]"""), "_")
            .trim()
            .trim('.')
            .take(120)
        return cleaned.ifBlank { fallback }
    }
}
