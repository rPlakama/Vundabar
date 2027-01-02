package dev.vundabar.mobile.core.downloads

import android.content.Context
import android.net.Uri
import android.os.Environment
import android.os.StatFs
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.network.dto.VundabarJson
import java.io.File
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Persistent store for global and per-scope Download Manager settings.
 * Uses private SharedPreferences + kotlinx.serialization JSON (no new deps).
 */
@Singleton
class DownloadConfigStore @Inject constructor(
    @ApplicationContext private val context: Context,
) {
    private val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
    private val _config = MutableStateFlow(loadInitial())
    val config: StateFlow<DownloadConfig> = _config.asStateFlow()

    private fun loadInitial(): DownloadConfig {
        val raw = prefs.getString(KEY_CONFIG, null) ?: return DownloadConfig()
        return runCatching { VundabarJson.decodeFromString(DownloadConfig.serializer(), raw) }
            .getOrDefault(DownloadConfig())
    }

    private fun commit(next: DownloadConfig) {
        val normalized = next.copy(
            globalMaxConcurrent = next.globalMaxConcurrent.coerceIn(
                DownloadConfig.MIN_CONCURRENT,
                DownloadConfig.MAX_CONCURRENT,
            ),
            globalSpeedLimitBytesPerSec = next.globalSpeedLimitBytesPerSec.coerceAtLeast(0L),
            autoRetryCount = next.autoRetryCount.coerceIn(0, 5),
        )
        val encoded = VundabarJson.encodeToString(DownloadConfig.serializer(), normalized)
        prefs.edit().putString(KEY_CONFIG, encoded).apply()
        _config.value = normalized
    }

    fun updateGlobal(transform: (DownloadConfig) -> DownloadConfig) {
        commit(transform(_config.value))
    }

    fun updateScope(scope: DownloadScope, transform: (ScopeDownloadConfig) -> ScopeDownloadConfig) {
        val current = _config.value
        val updatedScope = transform(current.forScope(scope))
        val scopes = current.scopes.toMutableMap().apply { put(scope.wire, updatedScope) }
        commit(current.copy(scopes = scopes))
    }

    fun resetScopePath(scope: DownloadScope) {
        updateScope(scope) {
            it.copy(
                storageKind = DownloadStorageKind.InternalApp,
                externalVolumeIndex = 0,
                customTreeUri = null,
                customDisplayName = null,
            )
        }
    }

    /** Returns true when a configured SAF folder still holds read+write persisted permission. */
    fun hasPersistedSafPermission(treeUriString: String?): Boolean {
        if (treeUriString.isNullOrBlank()) return false
        val target = runCatching { Uri.parse(treeUriString) }.getOrNull() ?: return false
        return context.contentResolver.persistedUriPermissions.any { perm ->
            perm.uri == target && perm.isReadPermission && perm.isWritePermission
        }
    }

    /** Lists selectable app-managed volumes with live StatFs free/total space. */
    fun availableStorageVolumes(): List<StorageVolumeInfo> {
        val volumes = mutableListOf<StorageVolumeInfo>()
        volumes.add(volumeInfo(DownloadStorageKind.InternalApp, 0, "Internal app storage", context.filesDir, false))
        val externalDirs = context.getExternalFilesDirs(null).orEmpty()
        externalDirs.forEachIndexed { index, dir ->
            if (dir == null) return@forEachIndexed
            val removable = runCatching { Environment.isExternalStorageRemovable(dir) }.getOrDefault(index > 0)
            val label = if (removable) "SD card / Removable" else "App external storage"
            volumes.add(volumeInfo(DownloadStorageKind.ExternalApp, index, label, dir, removable))
        }
        return volumes
    }

    /** Resolves the base POSIX directory for InternalApp / ExternalApp scopes. */
    fun resolveBaseDir(scope: DownloadScope): File {
        val scopeCfg = _config.value.forScope(scope)
        val root = when (scopeCfg.storageKind) {
            DownloadStorageKind.ExternalApp -> {
                val dirs = context.getExternalFilesDirs(null).orEmpty().filterNotNull()
                dirs.getOrNull(scopeCfg.externalVolumeIndex) ?: dirs.firstOrNull() ?: context.filesDir
            }
            DownloadStorageKind.InternalApp, DownloadStorageKind.SafTree -> context.filesDir
        }
        return File(root, "offline/${scope.subdir}").apply { mkdirs() }
    }

    /** Human-readable destination label for UI display. */
    fun destinationLabel(scope: DownloadScope): String {
        val cfg = _config.value.forScope(scope)
        return when (cfg.storageKind) {
            DownloadStorageKind.InternalApp -> "Internal · offline/${scope.subdir}"
            DownloadStorageKind.ExternalApp -> {
                val vol = availableStorageVolumes().firstOrNull {
                    it.kind == DownloadStorageKind.ExternalApp && it.volumeIndex == cfg.externalVolumeIndex
                }
                "${vol?.label ?: "App external"} · offline/${scope.subdir}"
            }
            DownloadStorageKind.SafTree -> {
                val name = cfg.customDisplayName?.takeIf { it.isNotBlank() } ?: "Custom folder"
                val ok = hasPersistedSafPermission(cfg.customTreeUri)
                if (ok) "$name (${scope.subdir})" else "$name (permission needed)"
            }
        }
    }

    private fun volumeInfo(
        kind: DownloadStorageKind,
        index: Int,
        label: String,
        dir: File,
        removable: Boolean,
    ): StorageVolumeInfo {
        val stats = runCatching { StatFs(dir.absolutePath) }.getOrNull()
        return StorageVolumeInfo(
            kind = kind,
            volumeIndex = index,
            label = label,
            path = dir.absolutePath,
            freeBytes = stats?.availableBytes ?: 0L,
            totalBytes = stats?.totalBytes ?: 0L,
            removable = removable,
        )
    }

    companion object {
        private const val PREFS_NAME = "vundabar_downloads_prefs"
        private const val KEY_CONFIG = "download_config_v1"
    }
}
