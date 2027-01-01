package dev.vundabar.mobile.feature.translations

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.Edit
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.dto.TranslationProvider
import dev.vundabar.mobile.core.network.dto.TranslationRouteDto
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight

/** Editable client-side draft for one per-language routing rule (API key is write-only). */
data class TranslationRouteDraft(
    val localId: Long,
    val sourceLanguage: String = "*",
    val targetLanguage: String = "",
    val provider: TranslationProvider = TranslationProvider.LibreTranslate,
    val endpoint: String = "",
    val model: String = "",
    val enabled: Boolean = true,
    val apiKeyConfigured: Boolean = false,
    val apiKeyInput: String = "",
    val clearApiKey: Boolean = false,
) {
    fun toUpdateDto(): TranslationRouteDto = TranslationRouteDto(
        sourceLanguage = sourceLanguage.trim().ifBlank { "*" },
        targetLanguage = targetLanguage.trim(),
        provider = provider,
        endpoint = endpoint.trim(),
        model = model.trim(),
        enabled = enabled,
        apiKeyConfigured = apiKeyConfigured,
        apiKey = if (clearApiKey) null else apiKeyInput.takeIf { it.isNotBlank() },
        clearApiKey = if (clearApiKey) true else null,
    )
}

fun TranslationRouteDto.toDraft(localId: Long): TranslationRouteDraft = TranslationRouteDraft(
    localId = localId,
    sourceLanguage = sourceLanguage.ifBlank { "*" },
    targetLanguage = targetLanguage,
    provider = provider,
    endpoint = endpoint,
    model = model,
    enabled = enabled,
    apiKeyConfigured = apiKeyConfigured,
)

/**
 * Per-language translation routing rules card (M3 tonal hierarchy, D-pad focus
 * highlights, write-only API key with explicit clear toggle).
 */
@Composable
fun TranslationRoutesCard(
    routes: List<TranslationRouteDraft>,
    editingRouteId: Long?,
    saving: Boolean,
    onAdd: () -> Unit,
    onEdit: (Long) -> Unit,
    onCollapseEditor: () -> Unit,
    onToggleEnabled: (Long) -> Unit,
    onUpdate: (Long, (TranslationRouteDraft) -> TranslationRouteDraft) -> Unit,
    onDelete: (Long) -> Unit,
    onSaveRoutes: () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(
                "Route specific source → target language pairs to dedicated providers and endpoints. " +
                    "Use * or auto as the source wildcard. When starting a job without an explicit override, " +
                    "the server picks the most specific enabled rule before falling back to defaults.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )

            if (routes.isEmpty()) {
                Text(
                    "No language routing rules configured yet.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    routes.forEach { route ->
                        RouteRuleRow(
                            route = route,
                            expanded = editingRouteId == route.localId,
                            saving = saving,
                            onEdit = { onEdit(route.localId) },
                            onCollapse = onCollapseEditor,
                            onToggleEnabled = { onToggleEnabled(route.localId) },
                            onUpdate = { transform -> onUpdate(route.localId, transform) },
                            onDelete = { onDelete(route.localId) },
                        )
                    }
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                FilledTonalButton(
                    onClick = onAdd,
                    enabled = !saving,
                    modifier = Modifier.weight(1f).focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Add rule")
                }
                Button(
                    onClick = onSaveRoutes,
                    enabled = !saving,
                    modifier = Modifier.weight(1f).focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Text(if (saving) "Saving…" else "Save rules")
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RouteRuleRow(
    route: TranslationRouteDraft,
    expanded: Boolean,
    saving: Boolean,
    onEdit: () -> Unit,
    onCollapse: () -> Unit,
    onToggleEnabled: () -> Unit,
    onUpdate: ((TranslationRouteDraft) -> TranslationRouteDraft) -> Unit,
    onDelete: () -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainer,
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        val srcLabel = route.sourceLanguage.trim().ifBlank { "*" }
                        val dstLabel = route.targetLanguage.trim().ifBlank { "…" }
                        Text(
                            text = "$srcLabel → $dstLabel",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        StatusChip(text = route.provider.label)
                        if (route.apiKeyConfigured) {
                            StatusChip(text = "Key stored")
                        }
                    }
                    Text(
                        text = buildString {
                            append(route.endpoint.trim().ifBlank { "Endpoint required" })
                            if (route.model.isNotBlank()) append(" · ").append(route.model.trim())
                        },
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Switch(
                    checked = route.enabled,
                    onCheckedChange = { onToggleEnabled() },
                    enabled = !saving,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                )
                IconButton(
                    onClick = if (expanded) onCollapse else onEdit,
                    enabled = !saving,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(
                        imageVector = if (expanded) Icons.Rounded.Check else Icons.Rounded.Edit,
                        contentDescription = if (expanded) "Done editing rule" else "Edit rule",
                    )
                }
                IconButton(
                    onClick = onDelete,
                    enabled = !saving,
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.Delete,
                        contentDescription = "Delete rule",
                        tint = MaterialTheme.colorScheme.error,
                    )
                }
            }

            if (expanded) {
                HorizontalDivider()
                Text(
                    "Provider",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    TranslationProvider.all.forEach { provider ->
                        FilterChip(
                            selected = route.provider == provider,
                            onClick = { onUpdate { it.copy(provider = provider) } },
                            label = { Text(provider.label) },
                            modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                        )
                    }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        value = route.sourceLanguage,
                        onValueChange = { value -> onUpdate { it.copy(sourceLanguage = value) } },
                        label = { Text("Source (* = any)") },
                        placeholder = { Text("ja, en, *") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                    OutlinedTextField(
                        value = route.targetLanguage,
                        onValueChange = { value -> onUpdate { it.copy(targetLanguage = value) } },
                        label = { Text("Target language") },
                        placeholder = { Text("zh-cn, en") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                }
                OutlinedTextField(
                    value = route.endpoint,
                    onValueChange = { value -> onUpdate { it.copy(endpoint = value) } },
                    label = { Text("Endpoint URL") },
                    placeholder = { Text("https://api.openai.com/v1 or http://127.0.0.1:5000") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = route.model,
                    onValueChange = { value -> onUpdate { it.copy(model = value) } },
                    label = { Text("Model (optional)") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = route.apiKeyInput,
                    onValueChange = { value -> onUpdate { it.copy(apiKeyInput = value, clearApiKey = false) } },
                    label = { Text("API key (write-only)") },
                    placeholder = {
                        Text(
                            if (route.apiKeyConfigured) "Stored — leave blank to keep" else "Optional provider key",
                        )
                    },
                    singleLine = true,
                    enabled = !route.clearApiKey,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    FilterChip(
                        selected = route.clearApiKey,
                        onClick = {
                            onUpdate {
                                val nextClear = !it.clearApiKey
                                it.copy(
                                    clearApiKey = nextClear,
                                    apiKeyInput = if (nextClear) "" else it.apiKeyInput,
                                )
                            }
                        },
                        label = { Text("Clear stored API key") },
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                    )
                    Spacer(Modifier.weight(1f))
                    StatusChip(text = if (route.apiKeyConfigured) "Key stored" else "No key stored")
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = onDelete,
                        enabled = !saving,
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) {
                        Text("Remove")
                    }
                    Spacer(Modifier.weight(1f))
                    FilledTonalButton(
                        onClick = onCollapse,
                        enabled = !saving,
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) {
                        Text("Done")
                    }
                }
            }
        }
    }
}
