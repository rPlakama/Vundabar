package dev.vundabar.mobile.feature.reader.manga

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM tests for the pure manga floating-HUD math: paged slot targets, RTL
 * transport placement, edge-chain availability, Webtoon scroll/end-reserve and
 * the 360dp/320dp single-row pill width budget.
 */
class MangaHudLogicTest {
    @Test
    fun ltrKeepsPreviousOnTheLeftAndRtlAdvancesLeftwards() {
        assertFalse(MangaHudLogic.leftButtonIsNext(rtl = false))
        assertTrue(MangaHudLogic.leftButtonIsNext(rtl = true))
    }

    @Test
    fun webtoonTransportIsAlwaysLtrEvenWhenPagedRtlIsRemembered() {
        // Paged RTL keeps left=Next; toggling to Webtoon must drop the RTL
        // transport (vertical scroll: previous left, next right, scrubber LTR).
        assertTrue(MangaHudLogic.transportRtl(pagedRtl = true, webtoon = false))
        assertFalse(MangaHudLogic.transportRtl(pagedRtl = true, webtoon = true))
        assertFalse(MangaHudLogic.transportRtl(pagedRtl = false, webtoon = false))
        assertFalse(MangaHudLogic.transportRtl(pagedRtl = false, webtoon = true))
    }

    @Test
    fun pagedTargetsStepThroughSlotsAndChainAtTheEdges() {
        assertEquals(MangaHudTarget.Slot(0), MangaHudLogic.pagedPrevTarget(1))
        assertEquals(MangaHudTarget.Slot(2), MangaHudLogic.pagedPrevTarget(3))
        assertEquals(MangaHudTarget.Edge, MangaHudLogic.pagedPrevTarget(0))

        assertEquals(MangaHudTarget.Slot(1), MangaHudLogic.pagedNextTarget(0, slotCount = 3))
        assertEquals(MangaHudTarget.Slot(3), MangaHudLogic.pagedNextTarget(2, slotCount = 4))
        assertEquals(MangaHudTarget.Edge, MangaHudLogic.pagedNextTarget(2, slotCount = 3))
    }

    @Test
    fun singleSlotPageOnlyChainsThroughEdges() {
        assertEquals(MangaHudTarget.Edge, MangaHudLogic.pagedPrevTarget(0))
        assertEquals(MangaHudTarget.Edge, MangaHudLogic.pagedNextTarget(0, slotCount = 1))
        assertTrue(MangaHudLogic.prevEnabled(0, canPrev = true))
        assertFalse(MangaHudLogic.prevEnabled(0, canPrev = false))
        assertTrue(MangaHudLogic.nextEnabled(0, slotCount = 1, canNext = true))
        assertFalse(MangaHudLogic.nextEnabled(0, slotCount = 1, canNext = false))
    }

    @Test
    fun pagedEnabledFlagsAgreeWithTargetsAndEdgeChainAvailability() {
        for (slot in 0..3) {
            for (canEdge in listOf(false, true)) {
                val prevTarget = MangaHudLogic.pagedPrevTarget(slot)
                val nextTarget = MangaHudLogic.pagedNextTarget(slot, slotCount = 4)
                assertEquals(
                    prevTarget is MangaHudTarget.Slot || canEdge,
                    MangaHudLogic.prevEnabled(slot, canPrev = canEdge),
                )
                assertEquals(
                    nextTarget is MangaHudTarget.Slot || canEdge,
                    MangaHudLogic.nextEnabled(slot, slotCount = 4, canNext = canEdge),
                )
            }
        }
        // Middle slots stay enabled even when no adjacent volume exists.
        assertTrue(MangaHudLogic.prevEnabled(1, canPrev = false))
        assertTrue(MangaHudLogic.nextEnabled(2, slotCount = 4, canNext = false))
        // First / last slot fall back to the volume chain flags.
        assertFalse(MangaHudLogic.prevEnabled(0, canPrev = false))
        assertTrue(MangaHudLogic.prevEnabled(0, canPrev = true))
        assertFalse(MangaHudLogic.nextEnabled(3, slotCount = 4, canNext = false))
        assertTrue(MangaHudLogic.nextEnabled(3, slotCount = 4, canNext = true))
    }

    @Test
    fun webtoonEnabledFlagsCombineScrollRoomWithVolumeChain() {
        assertFalse(MangaHudLogic.webtoonPrevEnabled(canScrollBackward = false, canPrev = false))
        assertTrue(MangaHudLogic.webtoonPrevEnabled(canScrollBackward = false, canPrev = true))
        assertTrue(MangaHudLogic.webtoonPrevEnabled(canScrollBackward = true, canPrev = false))

        assertFalse(MangaHudLogic.webtoonNextEnabled(canScrollForward = false, canNext = false))
        assertTrue(MangaHudLogic.webtoonNextEnabled(canScrollForward = false, canNext = true))
        assertTrue(MangaHudLogic.webtoonNextEnabled(canScrollForward = true, canNext = false))
    }

    @Test
    fun webtoonScrollDeltaIsMostlyOneViewportWithMeasuredFallback() {
        assertEquals(2000f * 0.85f, MangaHudLogic.webtoonScrollDeltaPx(2000), 0.001f)
        assertEquals(1000f * 0.85f, MangaHudLogic.webtoonScrollDeltaPx(1000), 0.001f)
        assertEquals(MangaHudLogic.WEBTOON_FALLBACK_SCROLL_PX, MangaHudLogic.webtoonScrollDeltaPx(0), 0.001f)
        assertEquals(MangaHudLogic.WEBTOON_FALLBACK_SCROLL_PX, MangaHudLogic.webtoonScrollDeltaPx(-10), 0.001f)
    }

    @Test
    fun pillFitsA360dpPhoneWithAUsableScrubber() {
        assertEquals(48, MangaHudMetrics.TOUCH_TARGET_DP)
        assertEquals(64, MangaHudMetrics.PILL_HEIGHT_DP) // M3 floating toolbar minimum height
        assertEquals(336, MangaHudMetrics.pillWidthDp(360))
        assertEquals(296, MangaHudMetrics.pillWidthDp(320))
        assertEquals(480, MangaHudMetrics.pillWidthDp(1280)) // capped on tablets

        // 336 - 12 padding - (3 * 48 buttons + 44 counter + 4 * 2 gaps) - 8 slider padding
        assertEquals(120, MangaHudMetrics.sliderWidthDp(360))
        // Still never negative on a 320dp phone, and keeps 80dp for the scrubber.
        assertEquals(80, MangaHudMetrics.sliderWidthDp(320))
        // A 4-digit page counter ("1234 / 5678") shrinks the scrubber but does not overflow.
        assertEquals(92, MangaHudMetrics.sliderWidthDp(360, counterWidthDp = 72))
        assertEquals(0, MangaHudMetrics.sliderWidthDp(240))
    }

    @Test
    fun pillWidthBudgetAddsUpExactly() {
        for (screen in listOf(320, 360, 412, 600, 1280)) {
            val pill = MangaHudMetrics.pillWidthDp(screen)
            val slider = MangaHudMetrics.sliderWidthDp(screen)
            val content = pill - 2 * MangaHudMetrics.PILL_HORIZONTAL_PADDING_DP
            val fixed = 3 * MangaHudMetrics.TOUCH_TARGET_DP +
                MangaHudMetrics.COUNTER_MIN_WIDTH_DP +
                4 * MangaHudMetrics.SLOT_SPACING_DP
            assertEquals(content, fixed + slider + 2 * MangaHudMetrics.SLIDER_HORIZONTAL_PADDING_DP)
            assertTrue("scrubber must never collapse on a $screen dp screen", slider >= 80)
        }
    }

    @Test
    fun webtoonEndReserveClearsPillAndOptionalOfflineNotice() {
        // 12 bottom margin + 64 pill + 4 shadow clearance + 24 gesture-nav inset.
        assertEquals(104f, MangaHudMetrics.webtoonEndReserveDp(24f, offline = false), 0.001f)
        // 3-button navigation (48dp) clears the pill top at 124dp.
        assertEquals(128f, MangaHudMetrics.webtoonEndReserveDp(48f, offline = false), 0.001f)
        // Offline notice (28dp) + 8dp gap stack above the pill.
        assertEquals(140f, MangaHudMetrics.webtoonEndReserveDp(24f, offline = true), 0.001f)
        assertEquals(164f, MangaHudMetrics.webtoonEndReserveDp(48f, offline = true), 0.001f)
    }
}
