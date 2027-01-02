package dev.vundabar.mobile.feature.settings

import android.content.ClipData
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Key
import androidx.compose.material.icons.rounded.Movie
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.SwapHoriz
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.ClipEntry
import androidx.compose.ui.platform.LocalClipboard
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.BuildConfig
import dev.vundabar.mobile.core.auth.AuthMode
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.network.dto.ApiKeyDto
import dev.vundabar.mobile.core.network.dto.ApiKeyScope
import dev.vundabar.mobile.core.network.dto.ReaderKind
import dev.vundabar.mobile.core.network.dto.SessionDto
import dev.vundabar.mobile.core.rust.RustWatchDownloadRecord
import dev.vundabar.mobile.core.sync.DownloadedWork
import dev.vundabar.mobile.ui.components.BusyBar
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.MessageBanner
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatBytes
import androidx.compose.ui.res.stringResource
import dev.vundabar.mobile.R
import dev.vundabar.mobile.ui.theme.AppLanguage
import dev.vundabar.mobile.ui.theme.AppThemeMode
import dev.vundabar.mobile.ui.theme.AudioDecodePreference
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import dev.vundabar.mobile.ui.theme.VundabarAccentPresets
import dev.vundabar.mobile.ui.theme.parseHexColor
import kotlinx.coroutines.launch

private enum class SettingsTab(val label: String) {
    Appearance("Appearance"),
    Playback("Playback"),
    Account("Account"),
}

/**
 * Shared Settings / Account screen broken into Appearance, Playback, and
 * Account tabs (offline downloads, active sessions, scoped API keys with
 * one-time token copy dialog, password change, and sign-out / switch-server).
 */
@Composable
fun SettingsScreen(
    onBack: () -> Unit,
    onSignOut: () -> Unit,
    onSwitchServer: () -> Unit,
    onOpenDownloads: () -> Unit = {},
    viewModel: SettingsViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val clipboard = LocalClipboard.current
    val scope = rememberCoroutineScope()
    var selectedTabIndex by rememberSaveable { mutableIntStateOf(0) }
    val selectedTab = SettingsTab.entries[selectedTabIndex.coerceIn(0, SettingsTab.entries.lastIndex)]

    state.createdKeyToken?.let { token ->
        AlertDialog(
            onDismissRequest = viewModel::dismissCreatedKey,
            title = { Text("API key created") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        "Copy this token now. It is shown once and cannot be recovered later.",
                        style = MaterialTheme.typography.bodyMedium,
                    )
                    Surface(
                        color = MaterialTheme.colorScheme.surfaceContainerHighest,
                        shape = MaterialTheme.shapes.medium,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(
                            text = token,
                            style = MaterialTheme.typography.bodyMedium,
                            modifier = Modifier.padding(12.dp),
                        )
                    }
                    Text("Key: ${state.createdKeyName}", style = MaterialTheme.typography.labelMedium)
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    scope.launch {
                        clipboard.setClipEntry(ClipEntry(ClipData.newPlainText("Vundabar API key", token)))
                    }
                    viewModel.dismissCreatedKey()
                }) {
                    Icon(Icons.Rounded.ContentCopy, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Copy & close")
                }
            },
            dismissButton = {
                TextButton(onClick = viewModel::dismissCreatedKey) { Text("Close") }
            },
        )
    }

    if (state.qrApprove.open) {
        QrScanLoginDialog(
            state = state,
            viewModel = viewModel,
            onDismiss = viewModel::dismissQrApprove,
        )
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.settings_title)) },
                navigationIcon = {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = stringResource(R.string.common_back))
                    }
                },
            )
        },
    ) { padding ->
        WideContent(modifier = Modifier.padding(padding), maxWidth = 840.dp) {
            Column(modifier = Modifier.fillMaxSize()) {
                PrimaryTabRow(selectedTabIndex = selectedTabIndex) {
                    SettingsTab.entries.forEachIndexed { index, tab ->
                        val tabTitle = when (tab) {
                            SettingsTab.Appearance -> stringResource(R.string.settings_tab_appearance)
                            SettingsTab.Playback -> stringResource(R.string.settings_tab_playback)
                            SettingsTab.Account -> stringResource(R.string.settings_tab_account)
                        }
                        Tab(
                            selected = selectedTabIndex == index,
                            onClick = { selectedTabIndex = index },
                            text = { Text(tabTitle, maxLines = 1) },
                        )
                    }
                }
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 32.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    item { BusyBar(visible = state.busy) }
                    if (state.error != null) {
                        item { ErrorBanner(message = state.error.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
                    }
                    if (state.message != null) {
                        item { MessageBanner(message = state.message.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
                    }

                    when (selectedTab) {
                        SettingsTab.Appearance -> {
                            item { SettingsSectionTitle(stringResource(R.string.settings_appearance_heading)) }
                            item {
                                Column(modifier = Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Text(stringResource(R.string.settings_theme_label), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        AppThemeMode.entries.forEach { mode ->
                                            FilterChip(
                                                selected = state.appearance.themeMode == mode,
                                                onClick = { viewModel.setThemeMode(mode) },
                                                label = { Text(mode.label) },
                                                leadingIcon = if (state.appearance.themeMode == mode) {
                                                    { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                                                } else {
                                                    null
                                                },
                                            )
                                        }
                                    }
                                    Text(stringResource(R.string.settings_language_label), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                        AppLanguage.entries.forEach { lang ->
                                            val label = if (lang == AppLanguage.SYSTEM) stringResource(R.string.settings_language_system) else lang.label
                                            FilterChip(
                                                selected = state.appearance.language == lang,
                                                onClick = { viewModel.setLanguage(lang) },
                                                label = { Text(label) },
                                                leadingIcon = if (state.appearance.language == lang) {
                                                    { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                                                } else {
                                                    null
                                                },
                                            )
                                        }
                                    }
                                    Text(
                                        stringResource(R.string.settings_language_hint),
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    Text(stringResource(R.string.settings_player_orientation_label), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                        PlayerOrientationMode.entries.forEach { mode ->
                                            val label = when (mode) {
                                                PlayerOrientationMode.Landscape -> stringResource(R.string.settings_player_orientation_landscape)
                                                PlayerOrientationMode.Auto -> stringResource(R.string.settings_player_orientation_auto)
                                            }
                                            FilterChip(
                                                selected = state.appearance.playerOrientationMode == mode,
                                                onClick = { viewModel.setPlayerOrientationMode(mode) },
                                                label = { Text(label) },
                                                leadingIcon = if (state.appearance.playerOrientationMode == mode) {
                                                    { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                                                } else {
                                                    null
                                                },
                                            )
                                        }
                                    }
                                    SwitchRow(
                                        title = "Dynamic cover palette",
                                        subtitle = "Tint detail, reader and player accents from cover artwork (HCT).",
                                        checked = state.appearance.dynamicCoverPalette,
                                        onCheckedChange = viewModel::setDynamicCoverPalette,
                                    )
                                    SwitchRow(
                                        title = "AMOLED black",
                                        subtitle = "Use true black surfaces in dark mode.",
                                        checked = state.appearance.amoledDark,
                                        onCheckedChange = viewModel::setAmoledDark,
                                    )
                                    Text("Accent color (HCT)", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                        VundabarAccentPresets.forEach { preset ->
                                            val selected = state.appearance.userAccentHex.equals(preset.hex, ignoreCase = true) ||
                                                (preset.hex == null && state.appearance.userAccentHex.isNullOrBlank())
                                            FilterChip(
                                                selected = selected,
                                                onClick = { viewModel.setUserAccentHex(preset.hex) },
                                                label = { Text(preset.label) },
                                                leadingIcon = {
                                                    if (preset.hex != null) {
                                                        Box(
                                                            modifier = Modifier
                                                                .size(14.dp)
                                                                .clip(CircleShape)
                                                                .background(parseHexColor(preset.hex)),
                                                        )
                                                    } else if (selected) {
                                                        Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp))
                                                    }
                                                },
                                            )
                                        }
                                    }
                                }
                            }
                            item { SettingsSectionTitle("About") }
                            item {
                                Column(modifier = Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text("Vundabar Mobile ${BuildConfig.VERSION_NAME}", style = MaterialTheme.typography.bodyMedium)
                                    Text(
                                        "Native Jetpack Compose / Material 3 client — near 1:1 parity with the Web Shell.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }

                        SettingsTab.Playback -> {
                            item { SettingsSectionTitle("Audio & decoding") }
                            item {
                                Column(
                                    modifier = Modifier.padding(horizontal = 16.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Text(
                                        "Audio decode preference",
                                        style = MaterialTheme.typography.bodyMedium,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                    FlowRow(
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        verticalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        AudioDecodePreference.entries.forEach { pref ->
                                            FilterChip(
                                                selected = state.appearance.audioDecodePreference == pref,
                                                onClick = { viewModel.setAudioDecodePreference(pref) },
                                                label = { Text(pref.label) },
                                                leadingIcon = if (state.appearance.audioDecodePreference == pref) {
                                                    { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                                                } else {
                                                    null
                                                },
                                            )
                                        }
                                    }
                                    SwitchRow(
                                        title = "Night mode (DRC)",
                                        subtitle = "Compress dynamic range when server transcodes audio for quieter late-night listening.",
                                        checked = state.appearance.audioNightMode,
                                        onCheckedChange = viewModel::setAudioNightMode,
                                    )
                                }
                            }
                            item { SettingsSectionTitle("Subtitles") }
                            item {
                                SubtitleSettingsSection(
                                    prefs = state.subtitles,
                                    onUpdate = viewModel::updateSubtitlePrefs,
                                    onReset = viewModel::resetSubtitlePrefs,
                                )
                            }
                            item { SettingsSectionTitle("Offline downloads") }
                            item {
                                FilledTonalButton(
                                    onClick = onOpenDownloads,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = 16.dp, vertical = 4.dp)
                                        .focusHighlight(CircleShape),
                                ) {
                                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                                    Spacer(Modifier.width(8.dp))
                                    Text("Open Download Manager")
                                }
                            }
                            if (state.downloads.isEmpty() && state.watchDownloads.isEmpty()) {
                                item {
                                    Text(
                                        "No offline downloads yet. Open any Watch item or Read work and tap Download to keep it on this device.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.padding(horizontal = 16.dp),
                                    )
                                }
                            } else {
                                items(state.watchDownloads, key = { "wdl-${it.itemId}" }) { dl ->
                                    WatchDownloadRow(dl, onDelete = { viewModel.deleteWatchDownload(dl.itemId) })
                                }
                                items(state.downloads, key = { "dl-${it.workId}" }) { download ->
                                    DownloadRow(download, onDelete = { viewModel.deleteDownload(download.workId) })
                                }
                            }
                        }

                        SettingsTab.Account -> {
                            item { SettingsSectionTitle("Server & account") }
                            item { ServerAccountCard(state.credentials, state.pendingCount, state.busy, viewModel, onSignOut, onSwitchServer) }

                            item { SettingsSectionTitle("Server URLs") }
                            item { ServerUrlsCard(state, viewModel) }

                            item { SettingsSectionTitle("Change password") }
                            item { ChangePasswordCard(state, viewModel) }

                            item { SettingsSectionTitle("Active sessions") }
                            if (state.sessions.isEmpty()) {
                                item {
                                    Text(
                                        "No session information available.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.padding(horizontal = 16.dp),
                                    )
                                }
                            } else {
                                items(state.sessions, key = { "sess-${it.id}" }) { session ->
                                    SessionRow(session, onRevoke = { viewModel.revokeSession(session.id) })
                                }
                                item {
                                    OutlinedButton(
                                        onClick = viewModel::signOutAll,
                                        modifier = Modifier.padding(horizontal = 16.dp),
                                        enabled = !state.busy,
                                    ) { Text("Sign out all other sessions") }
                                }
                            }

                            item { SettingsSectionTitle("API keys") }
                            if (state.credentials?.authMode == AuthMode.ApiKey) {
                                item {
                                    Text(
                                        "API key management requires signing in with a password session.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        modifier = Modifier.padding(horizontal = 16.dp),
                                    )
                                }
                            } else {
                                items(state.apiKeys, key = { "key-${it.id}" }) { key ->
                                    ApiKeyRow(key, onRevoke = { viewModel.revokeApiKey(key.id) })
                                }
                                item { CreateApiKeyCard(state, viewModel) }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SettingsSectionTitle(title: String) {
    Text(
        text = title,
        style = MaterialTheme.typography.titleMedium,
        fontWeight = FontWeight.SemiBold,
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 2.dp),
    )
}

@Composable
private fun SwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge)
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Composable
private fun ServerAccountCard(
    credentials: ServerCredentials?,
    pendingCount: Int,
    busy: Boolean,
    viewModel: SettingsViewModel,
    onSignOut: () -> Unit,
    onSwitchServer: () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.large,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (credentials == null) {
                Text("Not connected.", style = MaterialTheme.typography.bodyMedium)
                return@Column
            }
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = credentials.username ?: "Unknown account",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                )
                credentials.role?.let { StatusChip(text = it.replaceFirstChar { c -> c.uppercase() }) }
                StatusChip(text = if (credentials.authMode == AuthMode.ApiKey) "API key" else "Session")
            }
            Text(
                credentials.activeBaseUrl,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (credentials.scopes.isNotEmpty()) {
                Text(
                    "Scopes: ${credentials.scopes.joinToString(", ")}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            HorizontalDivider()
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("Offline progress queue", style = MaterialTheme.typography.bodyMedium)
                    Text(
                        if (pendingCount == 0) "All caught up." else "$pendingCount change(s) waiting to sync.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                FilledTonalButton(
                    onClick = viewModel::syncNow,
                    enabled = !busy,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Sync now")
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(
                    onClick = onSwitchServer,
                    modifier = Modifier
                        .weight(1f)
                        .focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(Icons.Rounded.SwapHoriz, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Switch server")
                }
                Button(
                    onClick = onSignOut,
                    modifier = Modifier
                        .weight(1f)
                        .focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) { Text("Sign out") }
            }
            if (credentials.hasCredential && credentials.authMode == AuthMode.Cookie) {
                FilledTonalButton(
                    onClick = viewModel::openQrApprove,
                    enabled = !busy,
                    modifier = Modifier
                        .fillMaxWidth()
                        .focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(8.dp))
                    Text("Scan QR code to log in")
                }
            }
        }
    }
}

@Composable
private fun SettingsListRow(
    leadingIcon: ImageVector? = null,
    deleteContentDescription: String? = null,
    onDelete: (() -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.medium,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Row(modifier = Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
            if (leadingIcon != null) {
                Icon(leadingIcon, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.width(10.dp))
            }
            Column(modifier = Modifier.weight(1f)) {
                content()
            }
            if (onDelete != null && deleteContentDescription != null) {
                IconButton(onClick = onDelete) {
                    Icon(Icons.Rounded.Delete, contentDescription = deleteContentDescription)
                }
            }
        }
    }
}

@Composable
private fun WatchDownloadRow(download: RustWatchDownloadRecord, onDelete: () -> Unit) {
    SettingsListRow(
        leadingIcon = Icons.Rounded.Movie,
        deleteContentDescription = "Remove offline video",
        onDelete = onDelete,
    ) {
        Text(download.title.ifBlank { "Video #${download.itemId}" }, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
        Text(
            "${download.qualityLabel} · ${download.status} · ${formatBytes(download.downloadedBytes)}",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun DownloadRow(download: DownloadedWork, onDelete: () -> Unit) {
    SettingsListRow(
        leadingIcon = Icons.Rounded.Download,
        deleteContentDescription = "Remove offline download",
        onDelete = onDelete,
    ) {
        Text(download.title.ifBlank { "Work #${download.workId}" }, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
        val detail = if (download.readerKind == ReaderKind.FixedPage.wire) {
            "${download.pageCount} pages offline"
        } else {
            "${download.chapterCount} chapters offline"
        }
        Text(detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun ApiKeyRow(key: ApiKeyDto, onRevoke: () -> Unit) {
    SettingsListRow(
        leadingIcon = Icons.Rounded.Key,
        deleteContentDescription = "Revoke ${key.name}",
        onDelete = onRevoke,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(key.name, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            if (key.allowExternal) StatusChip(text = "External")
        }
        Text(
            "vnd_…${key.prefix} · ${key.scopes.joinToString(", ") { it.wire }}",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Text(
            key.lastUsed?.let { "Last used ${formatEpoch(it)}" } ?: "Never used",
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun CreateApiKeyCard(state: SettingsUiState, viewModel: SettingsViewModel) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.large,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Create an API key", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            OutlinedTextField(
                value = state.newKeyName,
                onValueChange = viewModel::onNewKeyNameChange,
                label = { Text("Key name") },
                placeholder = { Text("Android TV / automation") },
                singleLine = true,
                enabled = !state.busy,
                modifier = Modifier.fillMaxWidth(),
            )
            Text("Scopes", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            ApiKeyScopesRow(state, viewModel)
            SwitchRow(
                title = "Allow external bridge access",
                subtitle = "Permit this key on the isolated external API bridge. Admin scope still requires admin bridge access enabled on the server.",
                checked = state.newKeyAllowExternal,
                onCheckedChange = viewModel::setNewKeyAllowExternal,
            )
            Button(onClick = viewModel::createApiKey, enabled = !state.busy) {
                Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text("Create key")
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ApiKeyScopesRow(state: SettingsUiState, viewModel: SettingsViewModel) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        ApiKeyScope.all.forEach { scope ->
            FilterChip(
                selected = scope in state.newKeyScopes,
                onClick = { viewModel.toggleNewKeyScope(scope) },
                label = { Text(scope.wire) },
                leadingIcon = if (scope in state.newKeyScopes) {
                    { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                } else {
                    null
                },
            )
        }
    }
}

@Composable
private fun SessionRow(session: SessionDto, onRevoke: () -> Unit) {
    SettingsListRow(
        deleteContentDescription = if (!session.current) "Revoke session" else null,
        onDelete = if (!session.current) onRevoke else null,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(session.username.ifBlank { "Session" }, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            if (session.current) StatusChip(text = "This device")
        }
        Text(
            session.userAgent?.takeIf { it.isNotBlank() } ?: "Unknown client",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
        )
        Text(
            "Last seen ${formatEpoch(session.lastSeenAt ?: session.createdAt)}",
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun ChangePasswordCard(state: SettingsUiState, viewModel: SettingsViewModel) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.large,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(
                value = state.currentPassword,
                onValueChange = viewModel::onCurrentPasswordChange,
                label = { Text("Current password") },
                singleLine = true,
                enabled = !state.busy,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = state.newPassword,
                onValueChange = viewModel::onNewPasswordChange,
                label = { Text("New password") },
                singleLine = true,
                enabled = !state.busy,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                supportingText = { Text("At least 8 characters.") },
                modifier = Modifier.fillMaxWidth(),
            )
            FilledTonalButton(onClick = viewModel::changePassword, enabled = !state.busy) { Text("Change password") }
        }
    }
}

/** Render a Unix-ms timestamp as a short elapsed-time label relative to now. */
internal fun formatEpoch(ms: Long): String = dev.vundabar.mobile.ui.components.formatRelativeAge(ms)
