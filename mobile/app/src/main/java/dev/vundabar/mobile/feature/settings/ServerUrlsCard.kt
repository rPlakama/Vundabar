package dev.vundabar.mobile.feature.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Clear
import androidx.compose.material.icons.rounded.Sync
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
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.auth.ActiveServerSlot
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.auth.ServerUrlPreference
import dev.vundabar.mobile.core.network.EndpointProbeResult
import dev.vundabar.mobile.ui.components.StatusChip

/**
 * M3 Account card for configuring Main & Secondary URLs pointing to the exact
 * same Vundabar instance, plus failover preference (`Main first` / `Secondary first`).
 */
@Composable
fun ServerUrlsCard(
    state: SettingsUiState,
    viewModel: SettingsViewModel,
) {
    val health = state.endpointHealth
    val mainUsesCleartext = ServerOrigin.isCleartext(state.mainUrlInput)
    val secUsesCleartext = state.secondaryUrlInput.isNotBlank() && ServerOrigin.isCleartext(state.secondaryUrlInput)

    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = MaterialTheme.shapes.large,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("Main URL", style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
                EndpointStatusChip(
                    probe = health.main,
                    isActive = health.activeSlot == ActiveServerSlot.Main,
                    unverified = false,
                    mismatch = false,
                )
            }
            OutlinedTextField(
                value = state.mainUrlInput,
                onValueChange = viewModel::onMainUrlChange,
                placeholder = { Text("http://192.168.1.10:8097") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                modifier = Modifier.fillMaxWidth(),
            )

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(
                    "Secondary URL (optional)",
                    style = MaterialTheme.typography.labelLarge,
                    modifier = Modifier.weight(1f),
                )
                if (state.credentials?.hasSecondary == true || health.secondary != null) {
                    health.secondary?.let { secProbe ->
                        EndpointStatusChip(
                            probe = secProbe,
                            isActive = health.activeSlot == ActiveServerSlot.Secondary,
                            unverified = health.secondaryUnverified,
                            mismatch = health.instanceMismatch,
                        )
                    }
                }
            }
            OutlinedTextField(
                value = state.secondaryUrlInput,
                onValueChange = viewModel::onSecondaryUrlChange,
                placeholder = { Text("https://media.example.com") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                trailingIcon = if (state.secondaryUrlInput.isNotEmpty()) {
                    {
                        IconButton(onClick = viewModel::clearSecondaryUrl) {
                            Icon(Icons.Rounded.Clear, contentDescription = "Clear secondary URL")
                        }
                    }
                } else {
                    null
                },
                modifier = Modifier.fillMaxWidth(),
            )

            Text(
                text = "Must point to the same server instance using the same account/API key.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("Preferred URL", style = MaterialTheme.typography.labelLarge)
                SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                    val options = listOf(
                        ServerUrlPreference.PreferMain to "Main first",
                        ServerUrlPreference.PreferSecondary to "Secondary first",
                    )
                    options.forEachIndexed { index, (pref, label) ->
                        SegmentedButton(
                            shape = SegmentedButtonDefaults.itemShape(index = index, count = options.size),
                            selected = state.urlPreference == pref,
                            onClick = { viewModel.onUrlPreferenceChange(pref) },
                        ) {
                            Text(label)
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
                    color = MaterialTheme.colorScheme.tertiary,
                )
            }

            state.urlsError?.let { err ->
                Text(
                    text = err,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.error,
                )
            }

            state.urlsMessage?.let { msg ->
                Text(
                    text = msg,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.primary,
                )
            }

            FilledTonalButton(
                onClick = viewModel::saveAndTestUrls,
                enabled = !state.urlsBusy && state.mainUrlInput.isNotBlank(),
                modifier = Modifier.align(Alignment.End),
            ) {
                Icon(Icons.Rounded.Sync, contentDescription = null, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(6.dp))
                Text(if (state.urlsBusy) "Testing…" else "Save & test")
            }
        }
    }
}

@Composable
private fun EndpointStatusChip(
    probe: EndpointProbeResult,
    isActive: Boolean,
    unverified: Boolean,
    mismatch: Boolean,
) {
    val label = when {
        mismatch -> "Different server"
        probe.reachable && isActive -> probe.latencyMs?.let { "Active · ${it} ms" } ?: "Active"
        probe.reachable -> probe.latencyMs?.let { "Reachable · ${it} ms" } ?: "Reachable"
        unverified -> "Unreachable · unverified"
        probe.url.isNotBlank() -> "Unreachable"
        else -> return
    }
    StatusChip(text = label)
}
