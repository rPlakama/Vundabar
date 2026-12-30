package dev.vundabar.mobile.feature.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Clear
import androidx.compose.material.icons.rounded.Sync
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.auth.ActiveServerSlot
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.auth.ServerUrlPreference
import dev.vundabar.mobile.core.network.EndpointProbeResult
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.MessageBanner
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight

/**
 * M3 Account card for configuring Main & Secondary URLs pointing to the exact
 * same Vundabar instance, plus failover preference (`Main` / `Secondary`).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ServerUrlsCard(
    state: SettingsUiState,
    viewModel: SettingsViewModel,
) {
    val health = state.endpointHealth
    val mainUsesCleartext = ServerOrigin.isCleartext(state.mainUrlInput)
    val secUsesCleartext = state.secondaryUrlInput.isNotBlank() && ServerOrigin.isCleartext(state.secondaryUrlInput)
    val showSecondaryChip = state.credentials?.hasSecondary == true || health.secondary != null
    val hasMainChip = health.main.reachable || health.main.url.isNotBlank()
    val hasSecondaryChip = showSecondaryChip && health.secondary?.let {
        health.instanceMismatch || it.reachable || health.secondaryUnverified || it.url.isNotBlank()
    } == true

    val urlsError = state.urlsError
    val mainHasError = urlsError != null && (
        urlsError.startsWith("Enter a valid Main", ignoreCase = true) ||
            urlsError.startsWith("Main URL points", ignoreCase = true)
        )
    val secondaryHasError = urlsError != null && (
        urlsError.startsWith("Enter a valid Secondary", ignoreCase = true) ||
            urlsError.startsWith("Secondary URL must", ignoreCase = true) ||
            health.instanceMismatch
        )

    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.large,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (hasMainChip || hasSecondaryChip) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    if (hasMainChip) {
                        EndpointStatusChip(
                            slotLabel = "Main",
                            probe = health.main,
                            isActive = health.activeSlot == ActiveServerSlot.Main,
                            unverified = false,
                            mismatch = false,
                        )
                    }
                    if (showSecondaryChip) {
                        health.secondary?.let { secProbe ->
                            EndpointStatusChip(
                                slotLabel = "Secondary",
                                probe = secProbe,
                                isActive = health.activeSlot == ActiveServerSlot.Secondary,
                                unverified = health.secondaryUnverified,
                                mismatch = health.instanceMismatch,
                            )
                        }
                    }
                }
            }

            OutlinedTextField(
                value = state.mainUrlInput,
                onValueChange = viewModel::onMainUrlChange,
                label = { Text("Main URL") },
                placeholder = { Text("http://192.168.1.10:8097") },
                singleLine = true,
                enabled = !state.urlsBusy,
                isError = mainHasError,
                supportingText = {
                    Text(
                        if (mainHasError) {
                            "Check the main server URL."
                        } else {
                            "Primary address for this server instance."
                        },
                    )
                },
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Uri,
                    imeAction = ImeAction.Next,
                ),
                modifier = Modifier.fillMaxWidth(),
            )

            OutlinedTextField(
                value = state.secondaryUrlInput,
                onValueChange = viewModel::onSecondaryUrlChange,
                label = { Text("Secondary URL (optional)") },
                placeholder = { Text("https://media.example.com") },
                singleLine = true,
                enabled = !state.urlsBusy,
                isError = secondaryHasError,
                supportingText = {
                    Text(
                        if (secondaryHasError) {
                            "Must differ from Main and point to the same instance."
                        } else {
                            "Must point to the same server instance using the same account/API key."
                        },
                    )
                },
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Uri,
                    imeAction = ImeAction.Done,
                ),
                keyboardActions = KeyboardActions(
                    onDone = {
                        if (!state.urlsBusy && state.mainUrlInput.isNotBlank()) {
                            viewModel.saveAndTestUrls()
                        }
                    },
                ),
                trailingIcon = if (state.secondaryUrlInput.isNotEmpty()) {
                    {
                        IconButton(
                            onClick = viewModel::clearSecondaryUrl,
                            enabled = !state.urlsBusy,
                            modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                        ) {
                            Icon(Icons.Rounded.Clear, contentDescription = "Clear secondary URL")
                        }
                    }
                } else {
                    null
                },
                modifier = Modifier.fillMaxWidth(),
            )

            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("Preferred URL", style = MaterialTheme.typography.labelLarge)
                SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                    val options = listOf(
                        ServerUrlPreference.PreferMain to "Main",
                        ServerUrlPreference.PreferSecondary to "Secondary",
                    )
                    options.forEachIndexed { index, (pref, label) ->
                        SegmentedButton(
                            shape = SegmentedButtonDefaults.itemShape(index = index, count = options.size),
                            selected = state.urlPreference == pref,
                            enabled = !state.urlsBusy,
                            onClick = { viewModel.onUrlPreferenceChange(pref) },
                        ) {
                            Text(label, maxLines = 1)
                        }
                    }
                }
                Text(
                    text = if (state.urlPreference == ServerUrlPreference.PreferMain) {
                        "If Main pings, use it; otherwise fall back to Secondary."
                    } else {
                        "If Secondary pings, use it; otherwise fall back to Main."
                    },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            if (mainUsesCleartext || secUsesCleartext) {
                Text(
                    text = "Caution: http:// sends session traffic without TLS encryption.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }

            urlsError?.let { err ->
                ErrorBanner(message = err)
            }

            state.urlsMessage?.let { msg ->
                MessageBanner(message = msg)
            }

            FilledTonalButton(
                onClick = viewModel::saveAndTestUrls,
                enabled = !state.urlsBusy && state.mainUrlInput.isNotBlank(),
                modifier = Modifier
                    .align(Alignment.End)
                    .focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                if (state.urlsBusy) {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                    )
                } else {
                    Icon(Icons.Rounded.Sync, contentDescription = null, modifier = Modifier.size(16.dp))
                }
                Spacer(Modifier.width(6.dp))
                Text(if (state.urlsBusy) "Testing…" else "Save & test")
            }
        }
    }
}

@Composable
private fun EndpointStatusChip(
    slotLabel: String,
    probe: EndpointProbeResult,
    isActive: Boolean,
    unverified: Boolean,
    mismatch: Boolean,
) {
    val label = when {
        mismatch -> "$slotLabel · Different server"
        probe.reachable && isActive -> probe.latencyMs?.let { "$slotLabel · Active · ${it} ms" } ?: "$slotLabel · Active"
        probe.reachable -> probe.latencyMs?.let { "$slotLabel · Reachable · ${it} ms" } ?: "$slotLabel · Reachable"
        unverified -> "$slotLabel · Unreachable · unverified"
        probe.url.isNotBlank() -> "$slotLabel · Unreachable"
        else -> return
    }
    val (container, content) = when {
        mismatch -> MaterialTheme.colorScheme.errorContainer to MaterialTheme.colorScheme.onErrorContainer
        probe.reachable && isActive -> MaterialTheme.colorScheme.primaryContainer to MaterialTheme.colorScheme.onPrimaryContainer
        probe.reachable -> MaterialTheme.colorScheme.secondaryContainer to MaterialTheme.colorScheme.onSecondaryContainer
        unverified -> MaterialTheme.colorScheme.surfaceContainerHighest to MaterialTheme.colorScheme.onSurfaceVariant
        else -> MaterialTheme.colorScheme.errorContainer to MaterialTheme.colorScheme.onErrorContainer
    }
    StatusChip(text = label, container = container, content = content)
}
