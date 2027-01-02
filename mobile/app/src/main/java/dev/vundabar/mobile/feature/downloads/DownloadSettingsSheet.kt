package dev.vundabar.mobile.feature.downloads

import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.PrimaryTabRow
import androidx.compose.material3.RadioButton
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.downloads.DownloadConfig
import dev.vundabar.mobile.core.downloads.DownloadScope
import dev.vundabar.mobile.core.downloads.DownloadSpeedPreset
import dev.vundabar.mobile.core.downloads.DownloadStorageKind
import dev.vundabar.mobile.core.downloads.StorageVolumeInfo
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatBytes

/**
 * M3 ModalBottomSheet configuring global Download Manager defaults (concurrency,
 * speed cap, Wi-Fi only, auto-retry) and per-scope rules (save path, nested
 * concurrency override, nested speed cap override).
 */
@Composable
fun DownloadSettingsSheet(
    config: DownloadConfig,
    volumes: List<StorageVolumeInfo>,
    destinationLabel: (DownloadScope) -> String,
    hasValidSafPermission: (String?) -> Boolean,
    onSetGlobalMaxConcurrent: (Int) -> Unit,
    onSetGlobalSpeedLimit: (Long) -> Unit,
    onSetWifiOnly: (Boolean) -> Unit,
    onSetAutoRetryCount: (Int) -> Unit,
    onSetScopeMaxConcurrent: (DownloadScope, Int?) -> Unit,
    onSetScopeSpeedLimit: (DownloadScope, Long?) -> Unit,
    onSelectScopeVolume: (DownloadScope, DownloadStorageKind, Int) -> Unit,
    onSafFolderPicked: (DownloadScope, Uri) -> Unit,
    onDismiss: () -> Unit,
) {
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var scopeTabIndex by remember { mutableIntStateOf(0) }
    val selectedScope = DownloadScope.entries[scopeTabIndex]
    val scopeCfg = config.forScope(selectedScope)

    val safLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenDocumentTree(),
    ) { uri ->
        if (uri != null) onSafFolderPicked(selectedScope, uri)
    }

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .imePadding()
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text("Download settings", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)

            // ---- Global limits ---------------------------------------------
            Text("Global defaults", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)

            Text("Simultaneous downloads", style = MaterialTheme.typography.labelLarge)
            SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                val options = (1..6).toList()
                options.forEachIndexed { idx, value ->
                    SegmentedButton(
                        selected = config.globalMaxConcurrent == value,
                        onClick = { onSetGlobalMaxConcurrent(value) },
                        shape = SegmentedButtonDefaults.itemShape(index = idx, count = options.size),
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) { Text(value.toString()) }
                }
            }

            SpeedCapPicker(
                label = "Global speed limit",
                currentBytesPerSec = config.globalSpeedLimitBytesPerSec,
                allowInherit = false,
                onSelect = { onSetGlobalSpeedLimit(it ?: 0L) },
            )

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .focusHighlight(RoundedCornerShape(10.dp))
                    .toggleable(
                        value = config.wifiOnly,
                        role = Role.Switch,
                        onValueChange = onSetWifiOnly,
                    )
                    .padding(horizontal = 4.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("Wi-Fi only", style = MaterialTheme.typography.bodyLarge)
                    Text(
                        "Pause downloads on metered mobile networks.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Switch(checked = config.wifiOnly, onCheckedChange = null)
            }

            Text("Auto-retry failed downloads", style = MaterialTheme.typography.labelLarge)
            SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                val retries = listOf(0, 1, 2, 3)
                retries.forEachIndexed { idx, count ->
                    SegmentedButton(
                        selected = config.autoRetryCount == count,
                        onClick = { onSetAutoRetryCount(count) },
                        shape = SegmentedButtonDefaults.itemShape(index = idx, count = retries.size),
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) { Text(if (count == 0) "Off" else "${count}×") }
                }
            }

            HorizontalDivider()

            // ---- Per-scope overrides ---------------------------------------
            Text("Per-scope rules", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            Text(
                "Scope limits are nested inside the global cap above.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            PrimaryTabRow(selectedTabIndex = scopeTabIndex) {
                DownloadScope.entries.forEachIndexed { idx, scope ->
                    Tab(
                        selected = scopeTabIndex == idx,
                        onClick = { scopeTabIndex = idx },
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                        text = { Text(scope.label) },
                    )
                }
            }

            Text("Save location", style = MaterialTheme.typography.labelLarge)
            Text(
                text = "Current: ${destinationLabel(selectedScope)}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (scopeCfg.storageKind == DownloadStorageKind.SafTree && !hasValidSafPermission(scopeCfg.customTreeUri)) {
                ErrorBanner(message = "Folder permission was revoked. Re-select a folder or fall back to internal storage.")
            }

            if (selectedScope == DownloadScope.Read) {
                Text(
                    "Read offline pages and chapters are stored inside internal app storage for fast reader access.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                volumes.forEach { vol ->
                    val selected = scopeCfg.storageKind == vol.kind && scopeCfg.externalVolumeIndex == vol.volumeIndex
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .focusHighlight(RoundedCornerShape(10.dp))
                            .selectable(
                                selected = selected,
                                role = Role.RadioButton,
                                onClick = { onSelectScopeVolume(selectedScope, vol.kind, vol.volumeIndex) },
                            )
                            .padding(horizontal = 4.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        RadioButton(selected = selected, onClick = null)
                        Spacer(Modifier.width(4.dp))
                        Column(modifier = Modifier.weight(1f)) {
                            Text(vol.label, style = MaterialTheme.typography.bodyMedium)
                            Text(
                                "${formatBytes(vol.freeBytes)} free of ${formatBytes(vol.totalBytes)}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
                OutlinedButton(
                    onClick = { safLauncher.launch(null) },
                    modifier = Modifier.fillMaxWidth().focusHighlight(CircleShape),
                ) {
                    Icon(Icons.Rounded.FolderOpen, contentDescription = null)
                    Spacer(Modifier.width(8.dp))
                    Text("Choose custom folder…")
                }
            }

            Text("${selectedScope.label} max concurrent", style = MaterialTheme.typography.labelLarge)
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                FilterChip(
                    selected = scopeCfg.maxConcurrentOverride == null,
                    onClick = { onSetScopeMaxConcurrent(selectedScope, null) },
                    label = { Text("Use global (${config.globalMaxConcurrent})") },
                    modifier = Modifier.focusHighlight(CircleShape),
                )
                (1..config.globalMaxConcurrent).forEach { count ->
                    FilterChip(
                        selected = scopeCfg.maxConcurrentOverride == count,
                        onClick = { onSetScopeMaxConcurrent(selectedScope, count) },
                        label = { Text(count.toString()) },
                        modifier = Modifier.focusHighlight(CircleShape),
                    )
                }
            }

            SpeedCapPicker(
                label = "${selectedScope.label} speed limit",
                currentBytesPerSec = scopeCfg.speedLimitBytesPerSecOverride,
                allowInherit = true,
                onSelect = { onSetScopeSpeedLimit(selectedScope, it) },
            )

            Spacer(Modifier.height(4.dp))
            Button(
                onClick = onDismiss,
                modifier = Modifier.fillMaxWidth().focusHighlight(CircleShape),
            ) { Text("Done") }
        }
    }
}

@Composable
private fun SpeedCapPicker(
    label: String,
    currentBytesPerSec: Long?,
    allowInherit: Boolean,
    onSelect: (Long?) -> Unit,
) {
    var customText by remember(label, currentBytesPerSec) {
        val kb = if (currentBytesPerSec != null && currentBytesPerSec > 0L) (currentBytesPerSec / 1024L).toString() else ""
        mutableStateOf(kb)
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, style = MaterialTheme.typography.labelLarge)
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (allowInherit) {
                FilterChip(
                    selected = currentBytesPerSec == null,
                    onClick = { onSelect(null) },
                    label = { Text("Use global") },
                    modifier = Modifier.focusHighlight(CircleShape),
                )
            }
            DownloadSpeedPreset.entries.forEach { preset ->
                FilterChip(
                    selected = currentBytesPerSec == preset.bytesPerSecond,
                    onClick = { onSelect(preset.bytesPerSecond) },
                    label = { Text(preset.label) },
                    modifier = Modifier.focusHighlight(CircleShape),
                )
            }
        }
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            OutlinedTextField(
                value = customText,
                onValueChange = { raw -> customText = raw.filter { it.isDigit() }.take(7) },
                label = { Text("Custom (KB/s)") },
                placeholder = { Text("e.g. 1536") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                modifier = Modifier.weight(1f),
            )
            OutlinedButton(
                onClick = {
                    val kb = customText.toLongOrNull() ?: 0L
                    onSelect(kb * 1024L)
                },
                modifier = Modifier.focusHighlight(CircleShape),
            ) { Text("Apply") }
        }
    }
}
