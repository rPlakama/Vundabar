package dev.vundabar.mobile.feature.downloads

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.MenuBook
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Movie
import androidx.compose.material.icons.rounded.MusicNote
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.downloads.DownloadProgressSnapshot
import dev.vundabar.mobile.core.downloads.DownloadScope
import dev.vundabar.mobile.core.downloads.DownloadStatus
import dev.vundabar.mobile.core.downloads.DownloadTaskRecord
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.MessageBanner
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatBytes
import dev.vundabar.mobile.ui.theme.LocalIsTelevision

private val RowShape = RoundedCornerShape(14.dp)

/**
 * Material 3 Download Manager across Watch, Read, and Listen with per-scope
 * tabs, live speed/ETA summary, deterministic progress indicators, queue
 * controls, and a modal settings sheet for storage paths, concurrency, and
 * bandwidth limits.
 */
@Composable
fun DownloadsScreen(
    onBack: () -> Unit,
    viewModel: DownloadsViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    var menuExpanded by remember { mutableStateOf(false) }
    val tv = LocalIsTelevision.current
    val activeTabFocus = remember { FocusRequester() }

    LaunchedEffect(tv) {
        if (tv) runCatching { activeTabFocus.requestFocus() }
    }

    state.pendingDeleteTask?.let { task ->
        AlertDialog(
            onDismissRequest = viewModel::dismissDelete,
            title = { Text("Remove download?") },
            text = { Text("Delete “${task.title}” and its downloaded file from this device?") },
            confirmButton = {
                TextButton(
                    onClick = viewModel::confirmDelete,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) { Text("Delete") }
            },
            dismissButton = {
                TextButton(
                    onClick = viewModel::dismissDelete,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) { Text("Cancel") }
            },
        )
    }

    if (state.settingsSheetOpen) {
        DownloadSettingsSheet(
            config = state.config,
            volumes = state.storageVolumes,
            destinationLabel = viewModel::destinationLabel,
            hasValidSafPermission = viewModel::hasValidSafPermission,
            onSetGlobalMaxConcurrent = viewModel::setGlobalMaxConcurrent,
            onSetGlobalSpeedLimit = viewModel::setGlobalSpeedLimit,
            onSetWifiOnly = viewModel::setWifiOnly,
            onSetAutoRetryCount = viewModel::setAutoRetryCount,
            onSetScopeMaxConcurrent = viewModel::setScopeMaxConcurrent,
            onSetScopeSpeedLimit = viewModel::setScopeSpeedLimit,
            onSelectScopeVolume = viewModel::selectScopeVolume,
            onSafFolderPicked = viewModel::onSafFolderPicked,
            onDismiss = viewModel::dismissSettingsSheet,
        )
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("Downloads") },
                navigationIcon = {
                    IconButton(onClick = onBack, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                },
                actions = {
                    IconButton(
                        onClick = viewModel::openSettingsSheet,
                        modifier = Modifier.focusHighlight(CircleShape),
                    ) {
                        Icon(Icons.Rounded.Tune, contentDescription = "Download settings")
                    }
                    Box {
                        IconButton(
                            onClick = { menuExpanded = true },
                            modifier = Modifier.focusHighlight(CircleShape),
                        ) {
                            Icon(Icons.Rounded.MoreVert, contentDescription = "More actions")
                        }
                        DropdownMenu(expanded = menuExpanded, onDismissRequest = { menuExpanded = false }) {
                            DropdownMenuItem(
                                text = { Text("Pause all") },
                                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                onClick = {
                                    menuExpanded = false
                                    viewModel.pauseAll()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("Resume all") },
                                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                onClick = {
                                    menuExpanded = false
                                    viewModel.resumeAll()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("Retry failed") },
                                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                onClick = {
                                    menuExpanded = false
                                    viewModel.retryFailed()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("Clear completed") },
                                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                onClick = {
                                    menuExpanded = false
                                    viewModel.clearCompleted()
                                },
                            )
                        }
                    }
                },
            )
        },
    ) { innerPadding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding),
        ) {
            PrimaryTabRow(selectedTabIndex = state.selectedTab.ordinal) {
                DownloadFilterTab.entries.forEach { tab ->
                    val count = state.countFor(tab)
                    val label = if (count > 0) "${tab.label} ($count)" else tab.label
                    val tabMod = if (tab == state.selectedTab) {
                        Modifier.focusRequester(activeTabFocus).focusHighlight(FocusHighlightDefaults.ButtonShape)
                    } else {
                        Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape)
                    }
                    Tab(
                        selected = state.selectedTab == tab,
                        onClick = { viewModel.selectTab(tab) },
                        modifier = tabMod,
                        text = { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    )
                }
            }

            WideContent(maxWidth = 840.dp) {
                Column(modifier = Modifier.fillMaxSize()) {
                    SummaryStrip(
                        state = state,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
                    )
                    state.notice?.let { msg ->
                        MessageBanner(
                            message = msg,
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                        )
                    }
                    val visible = state.visibleTasks
                    if (visible.isEmpty()) {
                        EmptyState(
                            title = if (state.selectedTab == DownloadFilterTab.All) {
                                "No downloads yet"
                            } else {
                                "No ${state.selectedTab.label} downloads"
                            },
                            message = "Tap Download on any Watch item, Read work, or Listen album/track to keep it offline.",
                            icon = Icons.Rounded.Download,
                        )
                    } else {
                        LazyColumn(
                            modifier = Modifier.fillMaxSize(),
                            contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 28.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(visible, key = { it.id }) { task ->
                                DownloadTaskRow(
                                    task = task,
                                    live = state.liveProgress[task.id],
                                    onPause = { viewModel.pause(task.id) },
                                    onResume = { viewModel.resume(task.id) },
                                    onRetry = { viewModel.retry(task.id) },
                                    onDelete = { viewModel.requestDelete(task) },
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SummaryStrip(state: DownloadsUiState, modifier: Modifier = Modifier) {
    val speedLabel = if (state.aggregateSpeedBytesPerSec > 0L) {
        "${formatBytes(state.aggregateSpeedBytesPerSec)}/s"
    } else if (state.pausedAll) {
        "Paused"
    } else {
        "Idle"
    }
    val capLabel = if (state.config.globalSpeedLimitBytesPerSec > 0L) {
        "${formatBytes(state.config.globalSpeedLimitBytesPerSec)}/s cap"
    } else {
        "Unlimited"
    }
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RowShape,
        modifier = modifier
            .fillMaxWidth()
            .border(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f), RowShape),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                StatusChip(text = "${state.activeCount} active")
                if (state.queuedCount > 0) StatusChip(text = "${state.queuedCount} queued")
                StatusChip(text = speedLabel)
                StatusChip(text = "${state.config.globalMaxConcurrent} max · $capLabel")
                if (state.config.wifiOnly) StatusChip(text = "Wi-Fi only")
            }
            if (state.totalCompletedBytes > 0L) {
                Text(
                    text = "Saved media: ${formatBytes(state.totalCompletedBytes)}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun DownloadTaskRow(
    task: DownloadTaskRecord,
    live: DownloadProgressSnapshot?,
    onPause: () -> Unit,
    onResume: () -> Unit,
    onRetry: () -> Unit,
    onDelete: () -> Unit,
) {
    val icon = when (task.scope) {
        DownloadScope.Watch -> Icons.Rounded.Movie
        DownloadScope.Read -> Icons.AutoMirrored.Rounded.MenuBook
        DownloadScope.Listen -> Icons.Rounded.MusicNote
    }
    val subtitle = buildList {
        add(task.scope.label)
        task.parentTitle?.takeIf { it.isNotBlank() }?.let { add(it) }
        task.subtitle?.takeIf { it.isNotBlank() }?.let { add(it) }
        task.qualityLabel?.takeIf { it.isNotBlank() }?.let { add(it) }
    }.joinToString(" · ")

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceContainerLow, RowShape)
            .border(1.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f), RowShape)
            .padding(start = 12.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(
                imageVector = icon,
                contentDescription = task.scope.label,
                tint = MaterialTheme.colorScheme.primary,
                modifier = Modifier.size(24.dp),
            )
            Spacer(Modifier.width(10.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = task.title,
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = subtitle,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            when (task.status) {
                DownloadStatus.Downloading, DownloadStatus.Queued -> {
                    IconButton(onClick = onPause, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.Pause, contentDescription = "Pause ${task.title}")
                    }
                }
                DownloadStatus.Paused -> {
                    IconButton(onClick = onResume, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.PlayArrow, contentDescription = "Resume ${task.title}")
                    }
                }
                DownloadStatus.Failed -> {
                    IconButton(onClick = onRetry, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.Rounded.Refresh, contentDescription = "Retry ${task.title}")
                    }
                }
                DownloadStatus.Completed, DownloadStatus.Cancelled -> Unit
            }
            IconButton(onClick = onDelete, modifier = Modifier.focusHighlight(CircleShape)) {
                Icon(Icons.Rounded.Delete, contentDescription = "Delete ${task.title}")
            }
        }

        if (task.status == DownloadStatus.Downloading || task.status == DownloadStatus.Paused) {
            val modifier = Modifier.fillMaxWidth().padding(end = 10.dp)
            if (task.totalBytes > 0L) {
                LinearProgressIndicator(
                    progress = { task.progressFraction },
                    modifier = modifier,
                )
            } else if (task.status == DownloadStatus.Downloading) {
                LinearProgressIndicator(modifier = modifier)
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth().padding(end = 10.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val meta = buildString {
                append(task.status.label)
                if (task.scope != DownloadScope.Read && (task.totalBytes > 0L || task.downloadedBytes > 0L)) {
                    append(" · ")
                    append(formatBytes(task.downloadedBytes))
                    if (task.totalBytes > 0L) append(" / ${formatBytes(task.totalBytes)}")
                } else if (task.scope == DownloadScope.Read && task.status == DownloadStatus.Downloading && task.totalBytes > 0L) {
                    append(" · ${task.downloadedBytes}%")
                }
                if (live != null && live.speedBytesPerSec > 0L) {
                    append(" · ${formatBytes(live.speedBytesPerSec)}/s")
                    live.etaSeconds?.let { eta -> append(" · ${formatEta(eta)}") }
                }
            }
            Text(
                text = meta,
                style = MaterialTheme.typography.labelSmall,
                color = if (task.status == DownloadStatus.Failed) {
                    MaterialTheme.colorScheme.error
                } else {
                    MaterialTheme.colorScheme.onSurfaceVariant
                },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        task.errorMessage?.takeIf { it.isNotBlank() && task.status != DownloadStatus.Completed }?.let { err ->
            Text(
                text = err,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(end = 10.dp),
            )
        }
        Spacer(Modifier.height(0.dp))
    }
}

private fun formatEta(seconds: Long): String = when {
    seconds < 60L -> "${seconds}s left"
    seconds < 3600L -> "${seconds / 60L}m ${seconds % 60L}s left"
    else -> "${seconds / 3600L}h ${(seconds % 3600L) / 60L}m left"
}
