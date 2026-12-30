package dev.vundabar.mobile.feature.reader.novel

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.RemoteKey
import dev.vundabar.mobile.ui.tv.toRemoteKey
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

/**
 * Reader settings bottom sheet: background preset, typeface (including
 * dyslexia-friendly), font size, line height, margins and paged/scroll mode.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun NovelSettingsSheet(
    prefs: NovelReaderPrefs,
    onChange: (NovelReaderPrefs) -> Unit,
    onDismiss: () -> Unit,
) {
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val tv = LocalIsTelevision.current
    val firstFocus = remember { FocusRequester() }
    val chipShape = FilterChipDefaults.shape
    LaunchedEffect(tv) {
        if (!tv) return@LaunchedEffect
        delay(200)
        runCatching { firstFocus.requestFocus() }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(
                text = "Reader settings",
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
            )

            Text(
                text = "Background",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                ReadingPreset.entries.forEachIndexed { index, preset ->
                    val selected = prefs.preset == preset
                    FilterChip(
                        selected = selected,
                        onClick = { onChange(prefs.copy(preset = preset)) },
                        label = { Text(preset.label) },
                        shape = chipShape,
                        modifier = (if (index == 0) Modifier.focusRequester(firstFocus) else Modifier)
                            .focusHighlight(chipShape),
                        leadingIcon = {
                            if (preset.backgroundArgb != null) {
                                Box(
                                    modifier = Modifier
                                        .size(14.dp)
                                        .clip(CircleShape)
                                        .background(Color(preset.backgroundArgb))
                                        .border(1.dp, MaterialTheme.colorScheme.outline, CircleShape),
                                )
                            } else if (selected) {
                                Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp))
                            }
                        },
                    )
                }
            }

            Text(
                text = "Typeface",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                ReadingFont.entries.forEach { font ->
                    val selected = prefs.font == font
                    FilterChip(
                        selected = selected,
                        onClick = { onChange(prefs.copy(font = font)) },
                        label = { Text(font.label, fontFamily = fontFamilyFor(font)) },
                        shape = chipShape,
                        modifier = Modifier.focusHighlight(chipShape),
                        leadingIcon = if (selected) {
                            { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                        } else {
                            null
                        },
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Font size",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    text = "${prefs.fontSizeSp.roundToInt()} sp",
                    style = MaterialTheme.typography.labelMedium,
                )
            }
            Slider(
                value = prefs.fontSizeSp,
                onValueChange = { onChange(prefs.copy(fontSizeSp = it.roundToInt().toFloat())) },
                valueRange = NovelReaderPrefs.MIN_FONT_SIZE_SP..NovelReaderPrefs.MAX_FONT_SIZE_SP,
                steps = (NovelReaderPrefs.MAX_FONT_SIZE_SP - NovelReaderPrefs.MIN_FONT_SIZE_SP).toInt() - 1,
                modifier = Modifier
                    .stepSliderKeys(
                        onStepBackward = {
                            val next = (prefs.fontSizeSp - 1f)
                                .coerceIn(NovelReaderPrefs.MIN_FONT_SIZE_SP, NovelReaderPrefs.MAX_FONT_SIZE_SP)
                            onChange(prefs.copy(fontSizeSp = next))
                        },
                        onStepForward = {
                            val next = (prefs.fontSizeSp + 1f)
                                .coerceIn(NovelReaderPrefs.MIN_FONT_SIZE_SP, NovelReaderPrefs.MAX_FONT_SIZE_SP)
                            onChange(prefs.copy(fontSizeSp = next))
                        },
                    )
                    .focusHighlight(RoundedCornerShape(12.dp), matchDescendants = true),
            )

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = "Line height",
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(
                    text = String.format(java.util.Locale.US, "%.2f", prefs.lineHeightMultiplier),
                    style = MaterialTheme.typography.labelMedium,
                )
            }
            Slider(
                value = prefs.lineHeightMultiplier,
                onValueChange = {
                    val stepped = (it * 20f).roundToInt() / 20f
                    onChange(prefs.copy(lineHeightMultiplier = stepped))
                },
                valueRange = NovelReaderPrefs.MIN_LINE_HEIGHT..NovelReaderPrefs.MAX_LINE_HEIGHT,
                steps = 12,
                modifier = Modifier
                    .stepSliderKeys(
                        onStepBackward = {
                            val stepped = ((prefs.lineHeightMultiplier - 0.05f) * 20f).roundToInt() / 20f
                            onChange(
                                prefs.copy(
                                    lineHeightMultiplier = stepped.coerceIn(
                                        NovelReaderPrefs.MIN_LINE_HEIGHT,
                                        NovelReaderPrefs.MAX_LINE_HEIGHT,
                                    ),
                                ),
                            )
                        },
                        onStepForward = {
                            val stepped = ((prefs.lineHeightMultiplier + 0.05f) * 20f).roundToInt() / 20f
                            onChange(
                                prefs.copy(
                                    lineHeightMultiplier = stepped.coerceIn(
                                        NovelReaderPrefs.MIN_LINE_HEIGHT,
                                        NovelReaderPrefs.MAX_LINE_HEIGHT,
                                    ),
                                ),
                            )
                        },
                    )
                    .focusHighlight(RoundedCornerShape(12.dp), matchDescendants = true),
            )

            Text(
                text = "Margins",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ReadingMargin.entries.forEach { margin ->
                    val selected = prefs.margin == margin
                    FilterChip(
                        selected = selected,
                        onClick = { onChange(prefs.copy(margin = margin)) },
                        label = { Text(margin.label) },
                        shape = chipShape,
                        modifier = Modifier.focusHighlight(chipShape),
                        leadingIcon = if (selected) {
                            { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                        } else {
                            null
                        },
                    )
                }
            }

            Text(
                text = "Reading mode",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = !prefs.scrollMode,
                    onClick = { onChange(prefs.copy(scrollMode = false)) },
                    label = { Text("Paged") },
                    shape = chipShape,
                    modifier = Modifier.focusHighlight(chipShape),
                    leadingIcon = if (!prefs.scrollMode) {
                        { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                    } else {
                        null
                    },
                )
                FilterChip(
                    selected = prefs.scrollMode,
                    onClick = { onChange(prefs.copy(scrollMode = true)) },
                    label = { Text("Continuous scroll") },
                    shape = chipShape,
                    modifier = Modifier.focusHighlight(chipShape),
                    leadingIcon = if (prefs.scrollMode) {
                        { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                    } else {
                        null
                    },
                )
            }

            Spacer(Modifier.height(4.dp))
            OutlinedButton(
                onClick = { onChange(NovelReaderPrefs()) },
                modifier = Modifier
                    .fillMaxWidth()
                    .focusHighlight(FocusHighlightDefaults.ButtonShape),
            ) {
                Text("Reset to defaults")
            }
        }
    }
}

private fun Modifier.stepSliderKeys(
    onStepBackward: () -> Unit,
    onStepForward: () -> Unit,
): Modifier = onPreviewKeyEvent { event ->
    if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
    when (event.key.toRemoteKey()) {
        RemoteKey.LEFT -> { onStepBackward(); true }
        RemoteKey.RIGHT -> { onStepForward(); true }
        else -> false
    }
}
