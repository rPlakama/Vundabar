package dev.vundabar.mobile.feature.reader.novel

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM tests for the shared reader geometry + illustration aspect-ratio math
 * (Task 2: full-page / full-width illustrations).
 */
class NovelLayoutTest {
    @Test
    fun pageGeometryMatchesContentInsets() {
        val phone = NovelLayout.pageGeometry(viewportWidthDp = 360f, viewportHeightDp = 780f)
        // 22dp horizontal inset on both sides, 88dp top + 124dp bottom chrome insets.
        assertEquals(316f, phone.contentWidthDp, 0.001f)
        assertEquals(568f, phone.contentHeightDp, 0.001f)
        assertEquals(44f, NovelLayout.CONTENT_WIDTH_INSET_DP, 0.001f)
        assertEquals(212f, NovelLayout.CONTENT_HEIGHT_INSET_DP, 0.001f)
        assertEquals(360f - NovelLayout.CONTENT_WIDTH_INSET_DP, phone.contentWidthDp, 0.001f)
        assertEquals(780f - NovelLayout.CONTENT_HEIGHT_INSET_DP, phone.contentHeightDp, 0.001f)
        assertEquals(18f, phone.fontSizeSp, 0.001f)
        assertEquals(1.6f, phone.lineHeightMultiplier, 0.001f)
        assertEquals(14f, phone.paragraphSpacingDp, 0.001f)
    }

    @Test
    fun tinyViewportClampsContentBox() {
        assertEquals(NovelLayout.MIN_CONTENT_WIDTH_DP, NovelLayout.contentWidthDp(40f), 0f)
        assertEquals(NovelLayout.MIN_CONTENT_HEIGHT_DP, NovelLayout.contentHeightDp(80f), 0f)
    }

    @Test
    fun imageAspectRatioUsesDecodedDimensions() {
        assertEquals(1.5f, NovelImageLayout.aspectRatio(1200, 800)!!, 0.0001f)
        assertEquals(0.6667f, NovelImageLayout.aspectRatio(800, 1200)!!, 0.0001f)
        assertNull(NovelImageLayout.aspectRatio(0, 800))
        assertNull(NovelImageLayout.aspectRatio(800, 0))
        assertNull(NovelImageLayout.aspectRatio(-1, 800))
    }

    @Test
    fun extremeAspectRatiosStayWithinSafeLayoutBounds() {
        assertEquals(NovelImageLayout.MIN_ASPECT_RATIO, NovelImageLayout.aspectRatio(1, 10_000)!!, 0.0001f)
        assertEquals(NovelImageLayout.MAX_ASPECT_RATIO, NovelImageLayout.aspectRatio(10_000, 1)!!, 0.0001f)
    }

    @Test
    fun scrollIllustrationHeightFollowsRealRatioWithoutLegacyCap() {
        val contentWidthDp = NovelLayout.contentWidthDp(360f) // 316dp
        val portraitHeightDp = contentWidthDp / NovelImageLayout.aspectRatio(800, 1200)!!
        assertEquals(474f, portraitHeightDp, 0.01f)
        assertTrue("full-width portrait illustration must exceed the old 320dp cap", portraitHeightDp > 320f)
        // Landscape illustrations take their real ratio instead of a forced min height.
        val landscapeHeightDp = contentWidthDp / NovelImageLayout.aspectRatio(1600, 900)!!
        assertEquals(177.75f, landscapeHeightDp, 0.01f)
    }

    @Test
    fun decodeWidthClampsForMemoryAndTinyConstraints() {
        assertEquals(936, NovelImageLayout.decodeWidthPx(936))
        assertEquals(NovelImageLayout.MAX_DECODE_WIDTH_PX, NovelImageLayout.decodeWidthPx(4096))
        assertEquals(64, NovelImageLayout.decodeWidthPx(0))
        assertEquals(1024, NovelImageLayout.decodeWidthPx(2048, maxDecodeWidthPx = 1024))
        assertEquals(500, NovelImageLayout.decodeWidthPx(500, maxDecodeWidthPx = 1024))
    }
}
