package dev.vundabar.mobile.feature.settings

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shadow
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.vundabar.mobile.feature.watch.player.SubtitleBackground
import dev.vundabar.mobile.feature.watch.player.SubtitleEdgeStyle
import dev.vundabar.mobile.feature.watch.player.SubtitleFontFamily
import dev.vundabar.mobile.feature.watch.player.SubtitlePrefs
import dev.vundabar.mobile.feature.watch.player.SubtitleSelectionMode
import dev.vundabar.mobile.feature.watch.player.SubtitleStyleMode
import dev.vundabar.mobile.feature.watch.player.SubtitleTextColor
import dev.vundabar.mobile.feature.watch.player.SubtitleTextSize

private val LANGUAGE_OPTIONS = listOf(
    "" to "Auto",
    "en" to "English",
    "pt" to "Portuguese",
    "ja" to "Japanese",
    "es" to "Spanish",
    "fr" to "French",
    "de" to "German",
)

/**
 * Settings -> Playback -> Subtitles section (1:1 parity with Vundabar Web):
 * live preview box, 5-mode auto-selection, preferred language, and custom
 * caption styling (size, font, color, edge/shadow, background).
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SubtitleSettingsSection(
    prefs: SubtitlePrefs,
    onUpdate: ((SubtitlePrefs) -> SubtitlePrefs) -> Unit,
    onReset: () -> Unit,
) {
    Column(
        modifier = Modifier.padding(horizontal = 16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        SubtitlePreviewBox(prefs)

        SubtitleChipGroup(
            label = "Subtitle selection mode",
            options = SubtitleSelectionMode.entries.map { it to it.label },
            selected = prefs.selectionMode,
            onSelect = { mode -> onUpdate { it.copy(selectionMode = mode) } },
        )

        SubtitleChipGroup(
            label = "Preferred subtitle language",
            options = LANGUAGE_OPTIONS,
            selected = prefs.preferredLanguage,
            onSelect = { lang -> onUpdate { it.copy(preferredLanguage = lang) } },
        )

        SubtitleChipGroup(
            label = "Appearance mode",
            options = SubtitleStyleMode.entries.map { it to it.label },
            selected = prefs.styleMode,
            onSelect = { mode -> onUpdate { it.copy(styleMode = mode) } },
        )

        if (prefs.styleMode == SubtitleStyleMode.Custom) {
            SubtitleChipGroup(
                label = "Text size",
                options = SubtitleTextSize.entries.map { it to it.label },
                selected = prefs.textSize,
                onSelect = { size -> onUpdate { it.copy(textSize = size) } },
            )
            SubtitleChipGroup(
                label = "Font family",
                options = SubtitleFontFamily.entries.map { it to it.label },
                selected = prefs.fontFamily,
                onSelect = { font -> onUpdate { it.copy(fontFamily = font) } },
            )
            SubtitleChipGroup(
                label = "Text color",
                options = SubtitleTextColor.entries.map { it to it.label },
                selected = prefs.textColor,
                onSelect = { color -> onUpdate { it.copy(textColor = color) } },
            )
            SubtitleChipGroup(
                label = "Edge / drop shadow",
                options = SubtitleEdgeStyle.entries.map { it to it.label },
                selected = prefs.edgeStyle,
                onSelect = { edge -> onUpdate { it.copy(edgeStyle = edge) } },
            )
            SubtitleChipGroup(
                label = "Background",
                options = SubtitleBackground.entries.map { it to it.label },
                selected = prefs.background,
                onSelect = { bg -> onUpdate { it.copy(background = bg) } },
            )
        }

        OutlinedButton(onClick = onReset) {
            Text("Reset subtitle defaults")
        }
    }
}

@Composable
private fun SubtitlePreviewBox(prefs: SubtitlePrefs) {
    val fontFamily = when (prefs.fontFamily) {
        SubtitleFontFamily.Sans -> FontFamily.SansSerif
        SubtitleFontFamily.Serif -> FontFamily.Serif
        SubtitleFontFamily.Mono -> FontFamily.Monospace
    }
    val fg = if (prefs.styleMode == SubtitleStyleMode.Custom) Color(prefs.textColor.argb) else Color.White
    val cueBg = if (prefs.styleMode == SubtitleStyleMode.Custom) Color(prefs.background.argb) else Color(0x99000000)
    val fontSize = if (prefs.styleMode == SubtitleStyleMode.Custom) prefs.textSize.previewSp.sp else 16.sp
    val shadow = if (prefs.styleMode == SubtitleStyleMode.Custom && prefs.edgeStyle != SubtitleEdgeStyle.None) {
        Shadow(color = Color.Black, offset = Offset(1.5f, 1.5f), blurRadius = if (prefs.edgeStyle == SubtitleEdgeStyle.DropShadow) 4f else 1f)
    } else {
        null
    }

    Box(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(Color(0xFF141820))
            .padding(horizontal = 16.dp, vertical = 22.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = "The quick brown fox jumps over the lazy dog.\nSubtitle appearance preview",
            color = fg,
            fontSize = fontSize,
            lineHeight = (fontSize.value * 1.35f).sp,
            fontFamily = fontFamily,
            textAlign = TextAlign.Center,
            style = MaterialTheme.typography.bodyMedium.copy(shadow = shadow),
            modifier = Modifier
                .clip(RoundedCornerShape(6.dp))
                .background(cueBg)
                .padding(horizontal = 10.dp, vertical = 4.dp),
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun <T> SubtitleChipGroup(
    label: String,
    options: List<Pair<T, String>>,
    selected: T,
    onSelect: (T) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            options.forEach { (value, text) ->
                val isSelected = value == selected
                FilterChip(
                    selected = isSelected,
                    onClick = { onSelect(value) },
                    label = { Text(text) },
                    leadingIcon = if (isSelected) {
                        { Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp)) }
                    } else {
                        null
                    },
                )
            }
        }
    }
}
