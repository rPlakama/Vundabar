package dev.vundabar.mobile.feature.reader.manga

import dev.vundabar.mobile.core.network.dto.ReadPageEntry

/** Tap-zone preset for fixed-page manga navigation. */
enum class MangaTapZoneScheme(val label: String) {
    Standard("Standard"),
    LShape("L-Shaped"),
    Disabled("Off"),
    ;

    fun next(): MangaTapZoneScheme = when (this) {
        Standard -> LShape
        LShape -> Disabled
        Disabled -> Standard
    }
}

enum class MangaTapAction {
    PREV,
    NEXT,
    TOGGLE_CHROME,
}

/** One pager slot: either a single page or a 2-page spread on tablets/wide screens. */
data class MangaSpreadSlot(
    val pageIndices: List<Int>,
) {
    val primaryPageIndex: Int get() = pageIndices.firstOrNull() ?: 0
}

/**
 * Pure, JVM-testable layout, spread pairing, tap-zone, and clamped-pan math
 * for the fixed-page Manga/Comic reader.
 */
object MangaPageLayout {
    /** True when a page's probed dimensions indicate a wide/landscape double-page spread. */
    fun isLandscapePage(page: ReadPageEntry): Boolean {
        val w = page.width ?: return false
        val h = page.height ?: return false
        return w > 0 && h > 0 && w.toFloat() / h.toFloat() >= 1.15f
    }

    /**
     * Partition pages into 1-page or 2-page pager slots.
     * - When [twoPageSpread] is false, every page gets its own slot.
     * - When [twoPageSpread] is true:
     *   - If [coverSingle] is true, page 0 stays alone as the cover.
     *   - Landscape pages (`width / height >= 1.15`) are never paired so art
     *     spreads stay centered and full-width.
     *   - Consecutive portrait pages pair into `[i, i + 1]`.
     */
    fun buildSlots(
        pages: List<ReadPageEntry>,
        twoPageSpread: Boolean,
        coverSingle: Boolean,
    ): List<MangaSpreadSlot> {
        if (pages.isEmpty()) return emptyList()
        if (!twoPageSpread) {
            return pages.indices.map { MangaSpreadSlot(listOf(it)) }
        }
        val slots = mutableListOf<MangaSpreadSlot>()
        var i = 0
        if (coverSingle) {
            slots.add(MangaSpreadSlot(listOf(0)))
            i = 1
        }
        while (i < pages.size) {
            val current = pages[i]
            if (isLandscapePage(current) || i + 1 >= pages.size) {
                slots.add(MangaSpreadSlot(listOf(i)))
                i += 1
            } else {
                val next = pages[i + 1]
                if (isLandscapePage(next)) {
                    slots.add(MangaSpreadSlot(listOf(i)))
                    i += 1
                } else {
                    slots.add(MangaSpreadSlot(listOf(i, i + 1)))
                    i += 2
                }
            }
        }
        return slots
    }

    /** Visual left-to-right order of page indices inside a spread slot. */
    fun displayOrderForSlot(slot: MangaSpreadSlot, rtl: Boolean): List<Int> =
        if (rtl && slot.pageIndices.size > 1) slot.pageIndices.reversed() else slot.pageIndices

    /** Locate the slot containing [pageIndex], clamped to valid bounds. */
    fun slotIndexForPage(slots: List<MangaSpreadSlot>, pageIndex: Int): Int {
        if (slots.isEmpty()) return 0
        val found = slots.indexOfFirst { pageIndex in it.pageIndices }
        return if (found >= 0) found else slots.lastIndex
    }

    /** Map normalized tap coordinates `(0..1, 0..1)` to a navigation or chrome action. */
    fun resolveTapAction(
        xFraction: Float,
        yFraction: Float,
        scheme: MangaTapZoneScheme,
        rtl: Boolean,
    ): MangaTapAction {
        if (scheme == MangaTapZoneScheme.Disabled) return MangaTapAction.TOGGLE_CHROME
        return when (scheme) {
            MangaTapZoneScheme.Standard -> when {
                xFraction < 0.30f -> if (rtl) MangaTapAction.NEXT else MangaTapAction.PREV
                xFraction > 0.70f -> if (rtl) MangaTapAction.PREV else MangaTapAction.NEXT
                else -> MangaTapAction.TOGGLE_CHROME
            }
            MangaTapZoneScheme.LShape -> when {
                xFraction in 0.30f..0.70f && yFraction in 0.30f..0.70f -> MangaTapAction.TOGGLE_CHROME
                yFraction < 0.30f && xFraction < 0.70f -> MangaTapAction.PREV
                xFraction < 0.30f && yFraction < 0.70f -> MangaTapAction.PREV
                else -> MangaTapAction.NEXT
            }
            MangaTapZoneScheme.Disabled -> MangaTapAction.TOGGLE_CHROME
        }
    }

    /** Clamp pan translation so zoomed pages never drift off-screen. */
    fun clampPanOffset(
        offsetX: Float,
        offsetY: Float,
        scale: Float,
        viewportWidth: Float,
        viewportHeight: Float,
    ): Pair<Float, Float> {
        if (scale <= 1.01f || viewportWidth <= 0f || viewportHeight <= 0f) {
            return 0f to 0f
        }
        val maxX = ((scale - 1f) * viewportWidth) / 2f
        val maxY = ((scale - 1f) * viewportHeight) / 2f
        return offsetX.coerceIn(-maxX, maxX) to offsetY.coerceIn(-maxY, maxY)
    }
}
