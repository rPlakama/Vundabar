package dev.vundabar.mobile.feature.reader.manga

import dev.vundabar.mobile.feature.reader.shared.ReaderHudTokens

/** Destination resolved from a manga transport press (HUD buttons, tap zones, remote keys). */
sealed interface MangaHudTarget {
    /** Animate the pager to this spread/slot index. */
    data class Slot(val index: Int) : MangaHudTarget

    /** Chain to the previous/next volume through the ViewModel edge handler. */
    data object Edge : MangaHudTarget
}

/**
 * Pure, JVM-testable navigation, disabled-state and sizing math for the manga
 * floating HUD. Paged mode works in logical slot indices (RTL only reverses the
 * pager and the physical sides of the transport pair); Webtoon mode scrolls one
 * viewport and chains to the adjacent volume at the ends.
 */
object MangaHudLogic {
    /** Fraction of the Webtoon viewport scrolled per "previous/next screen" press. */
    const val WEBTOON_SCROLL_FRACTION = 0.85f

    /** Fallback Webtoon scroll delta (px) when the viewport has not been measured yet. */
    const val WEBTOON_FALLBACK_SCROLL_PX = 560f

    /**
     * True when the physical left transport button advances to the next page.
     * Paged RTL manga advances leftwards: left tap = next and the pager is
     * reversed, so the left HUD button must advance too; LTR (and Webtoon, which
     * passes `rtl = false`) keeps previous on the left.
     */
    fun leftButtonIsNext(rtl: Boolean): Boolean = rtl

    /**
     * Reading direction that applies to the HUD transport and scrubber.
     * The horizontal pager honours RTL; Webtoon scrolls vertically, so its
     * transport stays LTR (previous left, next right, progress left-to-right).
     */
    fun transportRtl(pagedRtl: Boolean, webtoon: Boolean): Boolean = pagedRtl && !webtoon

    /** Previous slot in paged mode, or the previous-volume edge at the first slot. */
    fun pagedPrevTarget(currentSlot: Int): MangaHudTarget =
        if (currentSlot > 0) MangaHudTarget.Slot(currentSlot - 1) else MangaHudTarget.Edge

    /** Next slot in paged mode, or the next-volume edge at the last slot. */
    fun pagedNextTarget(currentSlot: Int, slotCount: Int): MangaHudTarget =
        if (currentSlot < slotCount - 1) MangaHudTarget.Slot(currentSlot + 1) else MangaHudTarget.Edge

    /** Paged mode: a previous slot exists, or the previous volume can be chained. */
    fun prevEnabled(currentSlot: Int, canPrev: Boolean): Boolean = currentSlot > 0 || canPrev

    /** Paged mode: a next slot exists, or the next volume can be chained. */
    fun nextEnabled(currentSlot: Int, slotCount: Int, canNext: Boolean): Boolean =
        currentSlot < slotCount - 1 || canNext

    /** Webtoon mode: earlier content remains in the list, or the previous volume can be chained. */
    fun webtoonPrevEnabled(canScrollBackward: Boolean, canPrev: Boolean): Boolean =
        canScrollBackward || canPrev

    /** Webtoon mode: later content remains in the list, or the next volume can be chained. */
    fun webtoonNextEnabled(canScrollForward: Boolean, canNext: Boolean): Boolean =
        canScrollForward || canNext

    /** Scroll delta in px for one Webtoon screen; falls back when the viewport is unknown. */
    fun webtoonScrollDeltaPx(viewportHeightPx: Int): Float =
        if (viewportHeightPx > 0) viewportHeightPx * WEBTOON_SCROLL_FRACTION else WEBTOON_FALLBACK_SCROLL_PX
}

/**
 * Layout budget for the single-row floating manga pill
 * `[prev 48] [scrubber] [page x / y] [next 48] [layout 48]`.
 * Kept as plain numbers so the 360dp/320dp no-overflow claim is unit-testable.
 */
object MangaHudMetrics {
    // Shared floating-pill tokens (64dp height, 48dp targets, 12dp margins,
    // 480dp cap, level-2 elevation, corner-full pill) live in ReaderHudTokens;
    // the manga-specific additions below are the scrubber/counter layout budget.
    const val SCREEN_MARGIN_DP = ReaderHudTokens.SCREEN_MARGIN_DP
    const val PILL_MAX_WIDTH_DP = ReaderHudTokens.PILL_MAX_WIDTH_DP
    const val TOUCH_TARGET_DP = ReaderHudTokens.TOUCH_TARGET_DP
    const val SLOT_SPACING_DP = ReaderHudTokens.SLOT_SPACING_DP
    const val BOTTOM_MARGIN_DP = ReaderHudTokens.BOTTOM_MARGIN_DP
    const val PILL_HEIGHT_DP = ReaderHudTokens.PILL_HEIGHT_DP

    const val PILL_HORIZONTAL_PADDING_DP = 6
    const val COUNTER_MIN_WIDTH_DP = 44
    const val COUNTER_HORIZONTAL_PADDING_DP = 2
    const val SLIDER_HORIZONTAL_PADDING_DP = 4
    const val OFFLINE_NOTICE_HEIGHT_DP = 28
    const val NOTICE_GAP_DP = 8

    /** Width of the pill for a viewport: 12dp side margins, capped at 480dp. */
    fun pillWidthDp(screenWidthDp: Int): Int =
        (screenWidthDp - 2 * SCREEN_MARGIN_DP).coerceAtLeast(0).coerceAtMost(PILL_MAX_WIDTH_DP)

    /**
     * Scrubber width in the single-row pill after the three 48dp icon buttons,
     * the page counter and the gaps/padding are accounted for.
     */
    fun sliderWidthDp(screenWidthDp: Int, counterWidthDp: Int = COUNTER_MIN_WIDTH_DP): Int {
        val content = pillWidthDp(screenWidthDp) - 2 * PILL_HORIZONTAL_PADDING_DP
        val fixed = 3 * TOUCH_TARGET_DP + counterWidthDp + 4 * SLOT_SPACING_DP
        return (content - fixed - 2 * SLIDER_HORIZONTAL_PADDING_DP).coerceAtLeast(0)
    }

    /**
     * Bottom content inset for Webtoon mode so the last strip can scroll above
     * the floating HUD (and the offline notice when shown) at the end of the
     * work, including the system navigation-bar inset.
     */
    fun webtoonEndReserveDp(navigationBarBottomDp: Float, offline: Boolean): Float =
        BOTTOM_MARGIN_DP + PILL_HEIGHT_DP + 4f + navigationBarBottomDp +
            if (offline) (OFFLINE_NOTICE_HEIGHT_DP + NOTICE_GAP_DP).toFloat() else 0f
}
