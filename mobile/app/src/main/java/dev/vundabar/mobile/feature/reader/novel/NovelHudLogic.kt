package dev.vundabar.mobile.feature.reader.novel

import dev.vundabar.mobile.feature.reader.shared.ReaderHudTokens

/**
 * Pure, JVM-testable navigation and disabled-state math for the novel floating
 * HUD. Paged mode steps one page and chains to the adjacent chapter/work at the
 * ends (`onPrevEdge`/`onNextEdge`); Scroll mode scrolls one step and chains at
 * the ends. [SCROLL_STEP_PX] is shared with the D-pad handler so remote keys
 * and the HUD move the scroll viewport by the same amount.
 */
object NovelHudLogic {
    /** Scroll delta (px) for one HUD / D-pad "screen" step in continuous scroll mode. */
    const val SCROLL_STEP_PX = 620f

    /** Previous page index, or null at the first page (chain to the previous edge). */
    fun pagedPrevTarget(currentPage: Int): Int? = (currentPage - 1).takeIf { it >= 0 }

    /** Next page index, or null at the last page (chain to the next edge). */
    fun pagedNextTarget(currentPage: Int, pageCount: Int): Int? = (currentPage + 1).takeIf { it < pageCount }

    /** Paged mode: a previous page exists, or the previous chapter/work can be chained. */
    fun pagedPrevEnabled(currentPage: Int, canPrev: Boolean): Boolean = currentPage > 0 || canPrev

    /** Paged mode: a next page exists, or the next chapter/work can be chained. */
    fun pagedNextEnabled(currentPage: Int, pageCount: Int, canNext: Boolean): Boolean =
        currentPage < pageCount - 1 || canNext

    /** Scroll mode: earlier content remains, or the previous chapter/work can be chained. */
    fun scrollPrevEnabled(canScrollBackward: Boolean, canPrev: Boolean): Boolean =
        canScrollBackward || canPrev

    /** Scroll mode: later content remains, or the next chapter/work can be chained. */
    fun scrollNextEnabled(canScrollForward: Boolean, canNext: Boolean): Boolean =
        canScrollForward || canNext

    /** HUD previous-button availability in the active reading mode. */
    fun prevEnabled(
        scrollMode: Boolean,
        currentPage: Int,
        canScrollBackward: Boolean,
        canPrev: Boolean,
    ): Boolean = if (scrollMode) {
        scrollPrevEnabled(canScrollBackward, canPrev)
    } else {
        pagedPrevEnabled(currentPage, canPrev)
    }

    /** HUD next-button availability in the active reading mode. */
    fun nextEnabled(
        scrollMode: Boolean,
        currentPage: Int,
        pageCount: Int,
        canScrollForward: Boolean,
        canNext: Boolean,
    ): Boolean = if (scrollMode) {
        scrollNextEnabled(canScrollForward, canNext)
    } else {
        pagedNextEnabled(currentPage, pageCount, canNext)
    }
}

/**
 * Width budget for the six-slot novel pill
 * `[prev] [mode] [TOC] [bookmarks] [translate?] [next]`.
 *
 * `Arrangement.SpaceEvenly` distributes whatever remains after the 48dp hit
 * targets and the 4dp pill padding. At 360dp (and even 320dp with Translate)
 * the gap budget stays non-negative, so the single row never overflows.
 */
object NovelHudMetrics {
    /** Cap keeps six icons from drifting apart on tablets (manga uses 480dp for its slider). */
    const val PILL_MAX_WIDTH_DP = 400
    const val PILL_HORIZONTAL_PADDING_DP = 4
    const val BUTTONS_WITHOUT_TRANSLATE = 5
    const val BUTTONS_WITH_TRANSLATE = 6

    /** Pill width for a viewport: 12dp side margins, capped at [PILL_MAX_WIDTH_DP]. */
    fun pillWidthDp(screenWidthDp: Int): Int =
        (screenWidthDp - 2 * ReaderHudTokens.SCREEN_MARGIN_DP).coerceAtLeast(0).coerceAtMost(PILL_MAX_WIDTH_DP)

    /** Width of [buttonCount] 48dp targets plus the pill's horizontal padding. */
    fun requiredWidthDp(buttonCount: Int): Int =
        buttonCount * ReaderHudTokens.TOUCH_TARGET_DP + 2 * PILL_HORIZONTAL_PADDING_DP

    /** Horizontal space `SpaceEvenly` has to distribute; negative would mean overflow. */
    fun gapBudgetDp(screenWidthDp: Int, buttonCount: Int): Int =
        pillWidthDp(screenWidthDp) - requiredWidthDp(buttonCount)
}
