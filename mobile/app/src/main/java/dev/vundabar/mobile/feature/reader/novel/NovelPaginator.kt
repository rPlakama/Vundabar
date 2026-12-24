package dev.vundabar.mobile.feature.reader.novel

import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min

/**
 * Typography/layout inputs for [NovelPaginator]. All dimensions are in dp/sp
 * and independent of Android, so pagination is JVM-unit-testable.
 */
data class PageGeometry(
    val contentWidthDp: Float,
    val contentHeightDp: Float,
    val fontSizeSp: Float = 18f,
    val lineHeightMultiplier: Float = 1.55f,
    val averageCharWidthEm: Float = 0.52f,
    val paragraphSpacingDp: Float = 12f,
    val headingLineScale: Float = 1.45f,
    val imageHeightDp: Float = 220f,
) {
    val lineHeightDp: Float get() = fontSizeSp * lineHeightMultiplier
    val charsPerLine: Int get() = max(8, floor(contentWidthDp / (fontSizeSp * averageCharWidthEm)).toInt())
    val linesPerPage: Float get() = max(2f, contentHeightDp / lineHeightDp)
    val paragraphGapLines: Float get() = max(0f, paragraphSpacingDp / lineHeightDp)
    val imageLines: Float get() = ceil(imageHeightDp / lineHeightDp).coerceAtLeast(2f)
}

/** Result of paginating a chapter for one viewport/typography geometry. */
data class PaginationResult(
    val pages: List<NovelPage>,
    val geometry: PageGeometry,
) {
    val pageCount: Int get() = pages.size
}

/**
 * Pure, CSS-multi-column-like paginator for reflowable novel chapters.
 *
 * The paginator estimates line counts from [PageGeometry] (characters per
 * line, line height, paragraph spacing, image/heading weights), splits long
 * paragraphs at word boundaries into [PageSlice]s, and packs them greedily
 * into pages. It is deterministic: the same blocks + geometry always yield the
 * same pages, so page indices can be persisted as progress and restored.
 *
 * Guarantees (unit-tested):
 * - every character of every text block appears in exactly one slice in order;
 * - no page is empty when the chapter has renderable blocks;
 * - a block taller than a page is split into multiple slices across pages;
 * - shrinking the viewport never decreases the page count.
 */
object NovelPaginator {
    fun paginate(blocks: List<NovelBlock>, geometry: PageGeometry): PaginationResult {
        if (blocks.isEmpty()) return PaginationResult(emptyList(), geometry)
        val linesPerPage = geometry.linesPerPage
        val charsPerLine = geometry.charsPerLine
        val gap = min(geometry.paragraphGapLines, linesPerPage * 0.25f)
        val pages = mutableListOf<NovelPage>()
        var current = mutableListOf<PageSlice>()
        var used = 0f

        fun flushPage() {
            if (current.isNotEmpty()) {
                pages.add(NovelPage(current.toList(), current.first().blockIndex, current.first().startChar))
                current = mutableListOf()
                used = 0f
            }
        }

        /**
         * Append [text] for [blockIndex] using [cpl] chars per line and
         * [lineWeight] line-units per visual line. Slices partition the text
         * exactly (every character appears once, in order).
         */
        fun appendText(text: String, blockIndex: Int, cpl: Int, lineWeight: Float) {
            if (text.isEmpty()) return
            val safeCpl = cpl.coerceAtLeast(4)
            val weight = lineWeight.coerceAtMost(linesPerPage)
            var cursor = 0
            var firstChunk = true
            while (cursor < text.length) {
                if (firstChunk) {
                    if (used > 0f && used + gap + weight > linesPerPage) {
                        flushPage()
                    } else if (used > 0f) {
                        used += gap
                    }
                    firstChunk = false
                }
                var remaining = linesPerPage - used
                if (remaining < weight) {
                    flushPage()
                    remaining = linesPerPage
                }
                val maxLines = floor(remaining / weight).toInt().coerceAtLeast(1)
                val maxChars = (maxLines * safeCpl).coerceAtLeast(1)
                var end = min(text.length, cursor + maxChars)
                if (end < text.length && maxChars > 4) {
                    // Prefer a word boundary inside the last quarter of the slice.
                    val searchStart = max(cursor + 1, cursor + (maxChars * 3) / 4)
                    var breakAt = -1
                    var i = end
                    while (i > searchStart) {
                        if (text[i - 1].isWhitespace()) {
                            breakAt = i - 1
                            break
                        }
                        i -= 1
                    }
                    if (breakAt > cursor + 1) end = breakAt
                }
                val sliceEnd = end.coerceAtLeast(cursor + 1)
                current.add(PageSlice(blockIndex, cursor, sliceEnd))
                val sliceChars = sliceEnd - cursor
                used += ceil(sliceChars.toFloat() / safeCpl.toFloat()) * weight
                cursor = sliceEnd
                if (used >= linesPerPage - 0.0001f && cursor < text.length) {
                    flushPage()
                }
            }
        }

        for ((blockIndex, block) in blocks.withIndex()) {
            when (block) {
                is NovelBlock.Divider -> {
                    val weight = 1.5f.coerceAtMost(linesPerPage)
                    if (used > 0f && used + weight > linesPerPage) flushPage()
                    used += weight
                }
                is NovelBlock.Image -> {
                    val weight = (geometry.imageLines + gap).coerceAtMost(linesPerPage)
                    if (used > 0f && used + weight > linesPerPage) flushPage()
                    current.add(PageSlice(blockIndex, 0, 1))
                    used += weight
                }
                is NovelBlock.Paragraph -> appendText(block.text, blockIndex, charsPerLine, 1f)
                is NovelBlock.Heading -> appendText(
                    block.text,
                    blockIndex,
                    max(8, floor(charsPerLine / geometry.headingLineScale).toInt()),
                    geometry.headingLineScale,
                )
                is NovelBlock.Quote -> appendText(block.text, blockIndex, max(8, floor(charsPerLine * 0.9f).toInt()), 1f)
                is NovelBlock.Preformatted -> appendText(
                    block.text,
                    blockIndex,
                    max(8, floor(charsPerLine * 0.78f).toInt()),
                    1f,
                )
                is NovelBlock.ListItem -> {
                    val prefix = if (block.ordered) "${block.number}. " else "• "
                    appendText(prefix + block.text, blockIndex, max(8, floor(charsPerLine * 0.94f).toInt()), 1f)
                }
            }
        }
        flushPage()
        if (pages.isEmpty()) {
            // Only empty/zero-weight blocks were present: still expose one page.
            pages.add(NovelPage(emptyList(), 0, 0))
        }
        return PaginationResult(pages, geometry)
    }

    /**
     * Compute the page that contains a content anchor (used to restore saved
     * progress and to map page turns back to block/char offsets).
     */
    fun pageForAnchor(pages: List<NovelPage>, blockIdx: Int, charOffset: Int): Int {
        if (pages.isEmpty()) return 0
        var fallback = 0
        var maxBlockSeen = -1
        for ((pageIndex, page) in pages.withIndex()) {
            for (slice in page.slices) {
                if (slice.blockIndex == blockIdx && charOffset >= slice.startChar && charOffset < slice.endChar) {
                    return pageIndex
                }
                if (slice.blockIndex == blockIdx && charOffset >= slice.endChar && slice.startChar < slice.endChar) {
                    fallback = pageIndex
                }
                if (slice.blockIndex > blockIdx) return pageIndex
                if (slice.blockIndex > maxBlockSeen) maxBlockSeen = slice.blockIndex
            }
        }
        // Anchor past every block (e.g. stale queued progress): clamp to the end.
        if (blockIdx > maxBlockSeen) return pages.lastIndex
        return fallback.coerceIn(0, pages.lastIndex)
    }

    /** Content anchor of the first slice of [pageIndex] (for progress/caching). */
    fun anchorForPage(pages: List<NovelPage>, pageIndex: Int): NovelAnchor {
        val safe = pageIndex.coerceIn(0, max(0, pages.lastIndex))
        val page = pages.getOrNull(safe) ?: return NovelAnchor()
        val slice = page.slices.firstOrNull() ?: return NovelAnchor(0, 0, safe)
        return NovelAnchor(blockIdx = slice.blockIndex, charOffset = slice.startChar, pageIdx = safe)
    }

    /** Chapter completion fraction at the start of [pageIndex] (`0f..1f`). */
    fun progressForPage(pages: List<NovelPage>, pageIndex: Int): Float {
        if (pages.isEmpty()) return 0f
        return (pageIndex.coerceIn(0, pages.lastIndex).toFloat() / pages.size.toFloat()).coerceIn(0f, 1f)
    }
}
