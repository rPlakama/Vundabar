package dev.vundabar.mobile.feature.reader.manga

import dev.vundabar.mobile.core.network.dto.ReadPageEntry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MangaPageLayoutTest {
    private fun portrait(idx: Int) = ReadPageEntry(index = idx.toLong(), url = "/p/$idx", width = 1000, height = 1450)
    private fun landscape(idx: Int) = ReadPageEntry(index = idx.toLong(), url = "/p/$idx", width = 2000, height = 1400)

    @Test
    fun singlePageModeCreatesOneSlotPerPage() {
        val pages = listOf(portrait(0), portrait(1), portrait(2))
        val slots = MangaPageLayout.buildSlots(pages, twoPageSpread = false, coverSingle = true)
        assertEquals(listOf(listOf(0), listOf(1), listOf(2)), slots.map { it.pageIndices })
    }

    @Test
    fun twoPageSpreadWithCoverSingleAndLandscapeSpread() {
        val pages = listOf(
            portrait(0), // cover
            portrait(1),
            portrait(2),
            landscape(3), // wide double-page art spread
            portrait(4),
            portrait(5),
        )
        val slots = MangaPageLayout.buildSlots(pages, twoPageSpread = true, coverSingle = true)
        assertEquals(
            listOf(listOf(0), listOf(1, 2), listOf(3), listOf(4, 5)),
            slots.map { it.pageIndices },
        )
        assertEquals(1, MangaPageLayout.slotIndexForPage(slots, 2))
        assertEquals(2, MangaPageLayout.slotIndexForPage(slots, 3))
        assertEquals(3, MangaPageLayout.slotIndexForPage(slots, 5))
    }

    @Test
    fun twoPageSpreadWithoutCoverSinglePairsFromZero() {
        val pages = listOf(portrait(0), portrait(1), portrait(2))
        val slots = MangaPageLayout.buildSlots(pages, twoPageSpread = true, coverSingle = false)
        assertEquals(listOf(listOf(0, 1), listOf(2)), slots.map { it.pageIndices })
    }

    @Test
    fun rtlSpreadReversesVisualOrder() {
        val slot = MangaSpreadSlot(listOf(1, 2))
        assertEquals(listOf(1, 2), MangaPageLayout.displayOrderForSlot(slot, rtl = false))
        assertEquals(listOf(2, 1), MangaPageLayout.displayOrderForSlot(slot, rtl = true))
    }

    @Test
    fun tapZonesRespectSchemeAndRtl() {
        assertEquals(MangaTapAction.PREV, MangaPageLayout.resolveTapAction(0.1f, 0.5f, MangaTapZoneScheme.Standard, rtl = false))
        assertEquals(MangaTapAction.NEXT, MangaPageLayout.resolveTapAction(0.9f, 0.5f, MangaTapZoneScheme.Standard, rtl = false))
        assertEquals(MangaTapAction.NEXT, MangaPageLayout.resolveTapAction(0.1f, 0.5f, MangaTapZoneScheme.Standard, rtl = true))
        assertEquals(MangaTapAction.PREV, MangaPageLayout.resolveTapAction(0.9f, 0.5f, MangaTapZoneScheme.Standard, rtl = true))
        assertEquals(MangaTapAction.TOGGLE_CHROME, MangaPageLayout.resolveTapAction(0.5f, 0.5f, MangaTapZoneScheme.Standard, rtl = true))
        assertEquals(MangaTapAction.TOGGLE_CHROME, MangaPageLayout.resolveTapAction(0.1f, 0.5f, MangaTapZoneScheme.Disabled, rtl = false))
    }

    @Test
    fun clampPanOffsetBoundsZoomedImage() {
        assertEquals(0f to 0f, MangaPageLayout.clampPanOffset(200f, -150f, 1.0f, 1000f, 1500f))
        val (x, y) = MangaPageLayout.clampPanOffset(9999f, -9999f, 2.0f, 1000f, 1500f)
        assertEquals(500f, x, 0.01f)
        assertEquals(-750f, y, 0.01f)
        assertTrue(MangaPageLayout.isLandscapePage(landscape(0)))
        assertFalse(MangaPageLayout.isLandscapePage(portrait(0)))
    }
}
