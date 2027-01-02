package dev.vundabar.mobile.feature.downloads

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.downloads.DownloadConfig
import dev.vundabar.mobile.core.downloads.DownloadConfigStore
import dev.vundabar.mobile.core.downloads.DownloadCoordinator
import dev.vundabar.mobile.core.downloads.DownloadProgressSnapshot
import dev.vundabar.mobile.core.downloads.DownloadScope
import dev.vundabar.mobile.core.downloads.DownloadStatus
import dev.vundabar.mobile.core.downloads.DownloadStorageKind
import dev.vundabar.mobile.core.downloads.DownloadTaskRecord
import dev.vundabar.mobile.core.downloads.SafTreeSink
import dev.vundabar.mobile.core.downloads.StorageVolumeInfo
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

enum class DownloadFilterTab(val label: String, val scope: DownloadScope?) {
    All("All", null),
    Watch("Watch", DownloadScope.Watch),
    Read("Read", DownloadScope.Read),
    Listen("Listen", DownloadScope.Listen),
}

data class DownloadsUiState(
    val selectedTab: DownloadFilterTab = DownloadFilterTab.All,
    val allTasks: List<DownloadTaskRecord> = emptyList(),
    val liveProgress: Map<String, DownloadProgressSnapshot> = emptyMap(),
    val config: DownloadConfig = DownloadConfig(),
    val pausedAll: Boolean = false,
    val storageVolumes: List<StorageVolumeInfo> = emptyList(),
    val settingsSheetOpen: Boolean = false,
    val pendingDeleteTask: DownloadTaskRecord? = null,
    val notice: String? = null,
) {
    val visibleTasks: List<DownloadTaskRecord>
        get() = selectedTab.scope?.let { scope -> allTasks.filter { it.scope == scope } } ?: allTasks

    val activeCount: Int
        get() = allTasks.count { it.status == DownloadStatus.Downloading }

    val queuedCount: Int
        get() = allTasks.count { it.status == DownloadStatus.Queued }

    val aggregateSpeedBytesPerSec: Long
        get() = liveProgress.values.sumOf { it.speedBytesPerSec }

    val totalCompletedBytes: Long
        get() = allTasks
            .filter { it.status == DownloadStatus.Completed && it.scope != DownloadScope.Read }
            .sumOf { it.downloadedBytes.coerceAtLeast(it.totalBytes) }

    fun countFor(tab: DownloadFilterTab): Int =
        tab.scope?.let { scope -> allTasks.count { it.scope == scope } } ?: allTasks.size
}

@HiltViewModel
class DownloadsViewModel @Inject constructor(
    @ApplicationContext private val context: Context,
    private val coordinator: DownloadCoordinator,
    private val configStore: DownloadConfigStore,
) : ViewModel() {

    private val _state = MutableStateFlow(
        DownloadsUiState(
            config = configStore.config.value,
            storageVolumes = configStore.availableStorageVolumes(),
        ),
    )
    val state: StateFlow<DownloadsUiState> = _state.asStateFlow()

    init {
        viewModelScope.launch {
            combine(
                coordinator.tasks,
                coordinator.liveProgress,
                coordinator.config,
                coordinator.pausedAll,
            ) { tasks, progress, cfg, paused ->
                Triple(tasks, progress, cfg) to paused
            }.collect { (triple, paused) ->
                _state.update {
                    it.copy(
                        allTasks = triple.first,
                        liveProgress = triple.second,
                        config = triple.third,
                        pausedAll = paused,
                    )
                }
            }
        }
    }

    fun selectTab(tab: DownloadFilterTab) {
        _state.update { it.copy(selectedTab = tab) }
    }

    fun openSettingsSheet() {
        _state.update {
            it.copy(
                settingsSheetOpen = true,
                storageVolumes = configStore.availableStorageVolumes(),
            )
        }
    }

    fun dismissSettingsSheet() {
        _state.update { it.copy(settingsSheetOpen = false) }
    }

    fun clearNotice() {
        _state.update { it.copy(notice = null) }
    }

    fun pause(taskId: String) = coordinator.pause(taskId)
    fun resume(taskId: String) = coordinator.resume(taskId)
    fun retry(taskId: String) = coordinator.retry(taskId)
    fun pauseAll() = coordinator.pauseAll()
    fun resumeAll() = coordinator.resumeAll()
    fun retryFailed() = coordinator.retryFailed()
    fun clearCompleted() = coordinator.clearCompleted()

    fun requestDelete(task: DownloadTaskRecord) {
        _state.update { it.copy(pendingDeleteTask = task) }
    }

    fun dismissDelete() {
        _state.update { it.copy(pendingDeleteTask = null) }
    }

    fun confirmDelete() {
        val task = _state.value.pendingDeleteTask ?: return
        _state.update { it.copy(pendingDeleteTask = null) }
        coordinator.cancelAndDelete(task.id)
    }

    // ---- Global settings ---------------------------------------------------

    fun setGlobalMaxConcurrent(count: Int) {
        configStore.updateGlobal { it.copy(globalMaxConcurrent = count) }
    }

    fun setGlobalSpeedLimit(bytesPerSecond: Long) {
        configStore.updateGlobal { it.copy(globalSpeedLimitBytesPerSec = bytesPerSecond) }
    }

    fun setWifiOnly(enabled: Boolean) {
        configStore.updateGlobal { it.copy(wifiOnly = enabled) }
    }

    fun setAutoRetryCount(count: Int) {
        configStore.updateGlobal { it.copy(autoRetryCount = count) }
    }

    // ---- Per-scope settings ------------------------------------------------

    fun setScopeMaxConcurrent(scope: DownloadScope, override: Int?) {
        configStore.updateScope(scope) { it.copy(maxConcurrentOverride = override) }
    }

    fun setScopeSpeedLimit(scope: DownloadScope, overrideBytesPerSec: Long?) {
        configStore.updateScope(scope) { it.copy(speedLimitBytesPerSecOverride = overrideBytesPerSec) }
    }

    fun selectScopeVolume(scope: DownloadScope, kind: DownloadStorageKind, volumeIndex: Int) {
        configStore.updateScope(scope) {
            it.copy(
                storageKind = kind,
                externalVolumeIndex = volumeIndex,
                customTreeUri = null,
                customDisplayName = null,
            )
        }
    }

    fun onSafFolderPicked(scope: DownloadScope, uri: Uri) {
        val takeFlags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        val persisted = runCatching {
            context.contentResolver.takePersistableUriPermission(uri, takeFlags)
            true
        }.getOrDefault(false)
        if (!persisted) {
            _state.update { it.copy(notice = "Could not keep permission for that folder. Please try another location.") }
            return
        }
        val displayName = SafTreeSink.displayNameForTree(uri)
        configStore.updateScope(scope) {
            it.copy(
                storageKind = DownloadStorageKind.SafTree,
                customTreeUri = uri.toString(),
                customDisplayName = displayName,
            )
        }
        _state.update { it.copy(notice = "${scope.label} downloads will be saved to “$displayName”.") }
    }

    fun destinationLabel(scope: DownloadScope): String = configStore.destinationLabel(scope)

    fun hasValidSafPermission(treeUri: String?): Boolean = configStore.hasPersistedSafPermission(treeUri)
}
