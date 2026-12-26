package dev.vundabar.mobile.feature.reader.novel

import dev.vundabar.mobile.feature.reader.shared.ReaderHudTokens
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM tests for the novel floating-HUD math: page targets, boundary chaining,
 * paged/scroll disabled states, the 360dp/320dp six-icon width budget and the
 * sync between the HUD height and `NovelLayout.CONTENT_BOTTOM_DP`.
 */
class NovelHudLogicTest {
    @Test
    fun pagedTargetsStepOnePageAndChainAtEdges() {
        assertNull(NovelHudLogic.pagedPrevTarget(0))
        assertEquals(0, NovelHudLogic.pagedPrevTarget(1))
        assertEquals(2, NovelHudLogic.pagedPrevTarget(3))

        assertNull(NovelHudLogic.pagedNextTarget(2, pageCount = 3))
        assertNull(NovelHudLogic.pagedNextTarget(0, pageCount = 1))
        assertNull(NovelHudLogic.pagedNextTarget(0, pageCount = 0))

        assertEquals(1, NovelHudLogic.pagedNextTarget(0, pageCount = 3))
        assertEquals(3, NovelHudLogic.pagedNextTarget(2, pageCount = 4))
    }

    @Test
    fun pagedEnabledFlagsAgreeWithTargetsAndEdgeChainAvailability() {
        val pageCount = 4
        for (page in 0 until pageCount) {
            for (canEdge in listOf(false, true)) {
                val prevTarget = NovelHudLogic.pagedPrevTarget(page)
                val nextTarget = NovelHudLogic.pagedNextTarget(page, pageCount)
                assertEquals(
                    prevTarget != null || canEdge,
                    NovelHudLogic.pagedPrevEnabled(page, canPrev = canEdge),
                )
                assertEquals(
                    nextTarget != null || canEdge,
                    NovelHudLogic.pagedNextEnabled(page, pageCount, canNext = canEdge),
                )
            }
        }
        // Middle pages stay enabled with no adjacent chapter/work.
        assertTrue(NovelHudLogic.pagedPrevEnabled(1, canPrev = false))
        assertTrue(NovelHudLogic.pagedNextEnabled(2, pageCount = 4, canNext = false))
        // First / last page fall back to the chapter/work chain flags.
        assertFalse(NovelHudLogic.pagedPrevEnabled(0, canPrev = false))
        assertTrue(NovelHudLogic.pagedPrevEnabled(0, canPrev = true))
        assertFalse(NovelHudLogic.pagedNextEnabled(3, pageCount = 4, canNext = false))
        assertTrue(NovelHudLogic.pagedNextEnabled(3, pageCount = 4, canNext = true))
    }

    @Test
    fun scrollEnabledFlagsCombineScrollRoomWithChapterChain() {
        assertFalse(NovelHudLogic.scrollPrevEnabled(canScrollBackward = false, canPrev = false))
        assertTrue(NovelHudLogic.scrollPrevEnabled(canScrollBackward = false, canPrev = true))
        assertTrue(NovelHudLogic.scrollPrevEnabled(canScrollBackward = true, canPrev = false))

        assertFalse(NovelHudLogic.scrollNextEnabled(canScrollForward = false, canNext = false))
        assertTrue(NovelHudLogic.scrollNextEnabled(canScrollForward = false, canNext = true))
        assertTrue(NovelHudLogic.scrollNextEnabled(canScrollForward = true, canNext = false))
    }

    @Test
    fun modeAwareEnabledUsesTheActiveModesRuleOnly() {
        // Scroll room does not enable paged transport and page room does not enable scroll transport.
        assertFalse(
            NovelHudLogic.prevEnabled(
                scrollMode = false,
                currentPage = 0,
                canScrollBackward = true,
                canPrev = false,
            ),
        )
        assertTrue(
            NovelHudLogic.prevEnabled(
                scrollMode = true,
                currentPage = 0,
                canScrollBackward = true,
                canPrev = false,
            ),
        )
        assertTrue(
            NovelHudLogic.nextEnabled(
                scrollMode = false,
                currentPage = 0,
                pageCount = 3,
                canScrollForward = false,
                canNext = false,
            ),
        )
        assertFalse(
            NovelHudLogic.nextEnabled(
                scrollMode = true,
                currentPage = 0,
                pageCount = 3,
                canScrollForward = false,
                canNext = false,
            ),
        )
        // Boundary + edge chain enables both modes.
        assertTrue(
            NovelHudLogic.prevEnabled(
                scrollMode = true,
                currentPage = 0,
                canScrollBackward = false,
                canPrev = true,
            ),
        )
        assertTrue(
            NovelHudLogic.nextEnabled(
                scrollMode = false,
                currentPage = 2,
                pageCount = 3,
                canScrollForward = false,
                canNext = true,
            ),
        )
    }

    @Test
    fun scrollStepReusesTheDpadDistance() {
        assertEquals(620f, NovelHudLogic.SCROLL_STEP_PX, 0.001f)
    }

    @Test
    fun novelPillFits360dpAnd320dpEvenWithTranslate() {
        assertEquals(48, ReaderHudTokens.TOUCH_TARGET_DP)
        assertEquals(64, ReaderHudTokens.PILL_HEIGHT_DP)
        assertEquals(336, NovelHudMetrics.pillWidthDp(360))
        assertEquals(296, NovelHudMetrics.pillWidthDp(320))
        assertEquals(400, NovelHudMetrics.pillWidthDp(1280)) // capped on tablets

        // Five buttons (no translation) vs six buttons (translation available):
        // 5 * 48 + 8 = 248dp; 6 * 48 + 8 = 296dp.
        assertEquals(248, NovelHudMetrics.requiredWidthDp(NovelHudMetrics.BUTTONS_WITHOUT_TRANSLATE))
        assertEquals(296, NovelHudMetrics.requiredWidthDp(NovelHudMetrics.BUTTONS_WITH_TRANSLATE))

        // 360dp: 336 - 296 = 40dp of SpaceEvenly gaps with Translate, 88dp without.
        assertEquals(40, NovelHudMetrics.gapBudgetDp(360, NovelHudMetrics.BUTTONS_WITH_TRANSLATE))
        assertEquals(88, NovelHudMetrics.gapBudgetDp(360, NovelHudMetrics.BUTTONS_WITHOUT_TRANSLATE))
        // 320dp: six 48dp targets + 8dp padding fit the 296dp pill exactly.
        assertEquals(0, NovelHudMetrics.gapBudgetDp(320, NovelHudMetrics.BUTTONS_WITH_TRANSLATE))
        assertEquals(48, NovelHudMetrics.gapBudgetDp(320, NovelHudMetrics.BUTTONS_WITHOUT_TRANSLATE))
        // Tablet cap: 400dp pill leaves 104dp of gap budget for six buttons.
        assertEquals(104, NovelHudMetrics.gapBudgetDp(1280, NovelHudMetrics.BUTTONS_WITH_TRANSLATE))
    }

    @Test
    fun pillWidthBudgetAddsUpExactly() {
        for (screen in listOf(320, 360, 412, 600, 1280)) {
            val pill = NovelHudMetrics.pillWidthDp(screen)
            for (buttons in listOf(NovelHudMetrics.BUTTONS_WITHOUT_TRANSLATE, NovelHudMetrics.BUTTONS_WITH_TRANSLATE)) {
                val padding = 2 * NovelHudMetrics.PILL_HORIZONTAL_PADDING_DP
                val fixed = buttons * ReaderHudTokens.TOUCH_TARGET_DP
                assertEquals(
                    pill - padding - fixed,
                    NovelHudMetrics.gapBudgetDp(screen, buttons),
                )
                assertTrue(
                    "pill must not overflow on a $screen dp screen with $buttons buttons",
                    NovelHudMetrics.gapBudgetDp(screen, buttons) >= 0,
                )
            }
        }
    }

    @Test
    fun bottomContentInsetMatchesPillPlusMarginPlusNavigationBar() {
        // Bottom chrome changed from a 56dp pill with 8dp margin to the shared
        // 64dp pill with a 12dp margin; 12 + 64 + 48 (3-button nav) = 124dp, which
        // equals NovelLayout.CONTENT_BOTTOM_DP, so the paginator/scroll padding
        // still clears the HUD exactly. If the pill or margin changes, this fails
        // and CONTENT_BOTTOM_DP (and NovelLayoutTest) must be updated together.
        val expectedBottomInset = ReaderHudTokens.BOTTOM_MARGIN_DP + ReaderHudTokens.PILL_HEIGHT_DP + 48f
        assertEquals(124f, expectedBottomInset, 0.001f)
        assertEquals(expectedBottomInset, NovelLayout.CONTENT_BOTTOM_DP, 0.001f)
        assertEquals(NovelLayout.CONTENT_TOP_DP + NovelLayout.CONTENT_BOTTOM_DP, NovelLayout.CONTENT_HEIGHT_INSET_DP, 0.001f)
    }
}
