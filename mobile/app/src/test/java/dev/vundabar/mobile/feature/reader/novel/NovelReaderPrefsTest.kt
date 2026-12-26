package dev.vundabar.mobile.feature.reader.novel

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class NovelReaderPrefsTest {
    @Test
    fun clampedBoundsFontSizeAndLineHeight() {
        val low = NovelReaderPrefs(fontSizeSp = 4f, lineHeightMultiplier = 0.5f).clamped()
        assertEquals(NovelReaderPrefs.MIN_FONT_SIZE_SP, low.fontSizeSp, 0.001f)
        assertEquals(NovelReaderPrefs.MIN_LINE_HEIGHT, low.lineHeightMultiplier, 0.001f)

        val high = NovelReaderPrefs(fontSizeSp = 99f, lineHeightMultiplier = 5.0f).clamped()
        assertEquals(NovelReaderPrefs.MAX_FONT_SIZE_SP, high.fontSizeSp, 0.001f)
        assertEquals(NovelReaderPrefs.MAX_LINE_HEIGHT, high.lineHeightMultiplier, 0.001f)
    }

    @Test
    fun wireRoundTripsPresetsFontsAndMargins() {
        ReadingPreset.entries.forEach { preset ->
            assertEquals(preset, ReadingPreset.fromWire(preset.wire))
            if (preset == ReadingPreset.Default) {
                assertNull(preset.backgroundArgb)
            } else {
                assertNotNull(preset.backgroundArgb)
                assertNotNull(preset.foregroundArgb)
            }
        }
        ReadingFont.entries.forEach { font ->
            assertEquals(font, ReadingFont.fromWire(font.wire))
        }
        ReadingMargin.entries.forEach { margin ->
            assertEquals(margin, ReadingMargin.fromWire(margin.wire))
        }
        assertEquals(ReadingPreset.Default, ReadingPreset.fromWire("unknown"))
        assertEquals(ReadingFont.Serif, ReadingFont.fromWire("unknown"))
        assertEquals(ReadingMargin.Medium, ReadingMargin.fromWire("unknown"))
    }

    @Test
    fun layoutUsesPrefsTypographyAndMargins() {
        val prefs = NovelReaderPrefs(
            font = ReadingFont.Dyslexic,
            fontSizeSp = 22f,
            lineHeightMultiplier = 1.8f,
            margin = ReadingMargin.Narrow,
        )
        val geom = NovelLayout.pageGeometry(400f, 800f, prefs)
        assertEquals(400f - ReadingMargin.Narrow.horizontalDp * 2f, geom.contentWidthDp, 0.001f)
        assertEquals(22f, geom.fontSizeSp, 0.001f)
        assertEquals(1.8f, geom.lineHeightMultiplier, 0.001f)
    }
}
