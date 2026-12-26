package dev.vundabar.mobile.feature.reader.shared

import androidx.compose.material3.ColorScheme
import androidx.compose.ui.graphics.Color
import dev.vundabar.mobile.ui.theme.VundabarDarkScheme
import dev.vundabar.mobile.ui.theme.VundabarLightScheme
import kotlin.math.pow
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * WCAG 2.2 AA contrast checks for the M3 color-role pairings used by the
 * mobile readers (Task 4: theme-adaptive reader foregrounds).
 *
 * Reads the app's existing [VundabarLightScheme]/[VundabarDarkScheme] rather
 * than defining a parallel palette, so a theme token change that breaks reader
 * legibility fails here. Dynamic-accent/cover palettes are generated from the
 * same M3 role pairs (`on*` containers, `onSurface`/`onSurfaceVariant` on
 * `surface*`), so the paired roles stay contrast-safe there too.
 */
class ReaderPaletteContrastTest {
    private val schemes: List<Pair<String, ColorScheme>> = listOf(
        "light" to VundabarLightScheme,
        "dark" to VundabarDarkScheme,
    )

    @Test
    fun bodyAndTitleRolesMeetAaOnReaderSurfaces() {
        requireContrast("body/title on reader surface", { it.onSurface }, { it.surface })
        requireContrast("body/title on surfaceContainerLow", { it.onSurface }, { it.surfaceContainerLow })
        requireContrast("body/title on surfaceContainerHigh", { it.onSurface }, { it.surfaceContainerHigh })
        requireContrast("body/title on manga surfaceContainerLowest", { it.onSurface }, { it.surfaceContainerLowest })
        // Manga "No pages available" empty state: error icon on the lowest container.
        requireContrast("error icon on manga surfaceContainerLowest", { it.error }, { it.surfaceContainerLowest })
    }

    @Test
    fun secondaryQuoteAndMetadataRolesMeetAa() {
        requireContrast("quote/metadata on reader surface", { it.onSurfaceVariant }, { it.surface })
        requireContrast("metadata on surfaceContainerLow", { it.onSurfaceVariant }, { it.surfaceContainerLow })
        requireContrast("metadata on surfaceContainerHigh", { it.onSurfaceVariant }, { it.surfaceContainerHigh })
        requireContrast("metadata on surfaceContainerLowest", { it.onSurfaceVariant }, { it.surfaceContainerLowest })
    }

    @Test
    fun containerRolePairsMeetAa() {
        requireContrast("TOC current/secondary onSecondaryContainer", { it.onSecondaryContainer }, { it.secondaryContainer })
        requireContrast("translation badge onPrimaryContainer", { it.onPrimaryContainer }, { it.primaryContainer })
        requireContrast("error icon on surface", { it.error }, { it.surface })
        requireContrast("error text on errorContainer", { it.onErrorContainer }, { it.errorContainer })
        // TOC current-row metadata uses onSecondaryContainer at 86% over secondaryContainer.
        forEachScheme { name, scheme ->
            val blended = blend(scheme.onSecondaryContainer, scheme.secondaryContainer, 0.86f)
            assertAa("$name: TOC metadata (onSecondaryContainer@86%) on secondaryContainer", blended, scheme.secondaryContainer)
        }
    }

    @Test
    fun primaryAccentRolesMeetAaOnReaderChrome() {
        requireContrast("TOC non-current index (primary) on surfaceContainerLow", { it.primary }, { it.surfaceContainerLow })
        requireContrast("translate icon (primary) on surfaceContainerHigh", { it.primary }, { it.surfaceContainerHigh })
        requireContrast("quote bar / emphasis (primary) on surface", { it.primary }, { it.surface })
    }

    private fun requireContrast(
        label: String,
        foreground: (ColorScheme) -> Color,
        background: (ColorScheme) -> Color,
    ) {
        forEachScheme { name, scheme ->
            assertAa("$name: $label", foreground(scheme), background(scheme))
        }
    }

    private fun forEachScheme(block: (String, ColorScheme) -> Unit) {
        for ((name, scheme) in schemes) block(name, scheme)
    }

    private fun assertAa(label: String, foreground: Color, background: Color) {
        val ratio = contrastRatio(foreground, background)
        val formatted = "%.2f".format(java.util.Locale.ROOT, ratio)
        assertTrue("$label must reach 4.5:1, was $formatted:1", ratio >= 4.5)
    }

    private fun contrastRatio(a: Color, b: Color): Double {
        val la = relativeLuminance(a)
        val lb = relativeLuminance(b)
        val lighter = maxOf(la, lb)
        val darker = minOf(la, lb)
        return (lighter + 0.05) / (darker + 0.05)
    }

    private fun relativeLuminance(color: Color): Double {
        fun linear(channel: Float): Double = if (channel <= 0.04045f) {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).pow(2.4)
        }
        return 0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)
    }

    private fun blend(foreground: Color, background: Color, alpha: Float): Color = Color(
        red = foreground.red * alpha + background.red * (1f - alpha),
        green = foreground.green * alpha + background.green * (1f - alpha),
        blue = foreground.blue * alpha + background.blue * (1f - alpha),
        alpha = 1f,
    )
}
