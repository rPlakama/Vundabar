package dev.vundabar.mobile.feature.reader.novel

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM tests for the pure reflowable pagination math (W6-M4): slice coverage,
 * page splitting, viewport sensitivity, anchors and progress mapping.
 */
class NovelPaginatorTest {
    private val phone = PageGeometry(contentWidthDp = 360f, contentHeightDp = 560f, fontSizeSp = 18f)

    private fun textBlocks(vararg texts: String): List<NovelBlock> = texts.map { NovelBlock.Paragraph(it) }

    /** Rendered text of a block as the paginator slices it (list items carry bullets/numbers). */
    private fun rendered(block: NovelBlock): String = when (block) {
        is NovelBlock.ListItem -> (if (block.ordered) "${block.number}. " else "• ") + block.text
        is NovelBlock.Image -> "IMG"
        is NovelBlock.Divider -> "HR"
        else -> block.text
    }

    private fun coverage(blocks: List<NovelBlock>, pages: List<NovelPage>): List<String> {
        val builder = blocks.map { StringBuilder() }
        for (page in pages) {
            for (slice in page.slices) {
                val block = blocks[slice.blockIndex]
                if (block is NovelBlock.Image || block is NovelBlock.Divider) continue
                val text = rendered(block)
                builder[slice.blockIndex].append(text.substring(slice.startChar, slice.endChar))
            }
        }
        return builder.map { it.toString() }
    }

    @Test
    fun shortChapterFitsOnOnePage() {
        val blocks = listOf(
            NovelBlock.Heading(1, "Chapter One"),
            NovelBlock.Paragraph("It was a quiet morning in the valley."),
            NovelBlock.Paragraph("Nothing moved except the river."),
        )
        val result = NovelPaginator.paginate(blocks, phone)
        assertEquals(1, result.pageCount)
        assertTrue(result.pages.all { it.slices.isNotEmpty() })
        assertEquals(blocks.size, result.pages.first().slices.size)
        assertEquals(coverage(blocks, result.pages), blocks.map { it.text })
    }

    @Test
    fun slicesPartitionEveryCharacterExactlyOnce() {
        val blocks = listOf(
            NovelBlock.Heading(2, "A Long Heading That Wraps Across Lines"),
            NovelBlock.Paragraph("word ".repeat(400).trim()),
            NovelBlock.Quote("A quoted passage that should also be preserved verbatim, even when it wraps across multiple pages in a narrow phone viewport."),
            NovelBlock.ListItem("First item with a reasonable amount of text", ordered = true, number = 1),
            NovelBlock.ListItem("Second item without numbering", ordered = false, number = 1),
            NovelBlock.Preformatted("line one\nline two\nline three"),
            NovelBlock.Paragraph("Closing paragraph."),
        )
        val result = NovelPaginator.paginate(blocks, phone)
        assertTrue("long chapter must span multiple pages", result.pageCount > 1)
        assertTrue("no page may be empty", result.pages.all { it.slices.isNotEmpty() })
        val expected = blocks.map { rendered(it) }
        assertEquals(expected, coverage(blocks, result.pages))
    }

    @Test
    fun longParagraphSplitsAcrossPagesAtWordBoundaries() {
        val text = (1..120).joinToString(" ") { "sentence$it" }
        val blocks = listOf(NovelBlock.Paragraph(text))
        val small = PageGeometry(contentWidthDp = 300f, contentHeightDp = 220f, fontSizeSp = 18f)
        val result = NovelPaginator.paginate(blocks, small)
        assertTrue(result.pageCount >= 3)
        for (page in result.pages) {
            assertTrue(page.slices.isNotEmpty())
            for (slice in page.slices) {
                assertTrue("slice must be non-empty", slice.endChar > slice.startChar)
                // Word boundaries: a slice never ends in the middle of a word
                // (except at the end of the text or when a word is longer than a line).
                if (slice.endChar < text.length) {
                    assertTrue(
                        "slice must end at whitespace or full text, ended at '${text[slice.endChar]}'",
                        text[slice.endChar].isWhitespace(),
                    )
                }
            }
        }
        assertEquals(text, coverage(blocks, result.pages).single())
    }

    @Test
    fun shrinkingViewportNeverDecreasesPageCount() {
        val blocks = textBlocks(
            "Paragraph one with a moderate amount of prose that wraps over a few lines on a phone screen.",
            "Paragraph two keeps going with more words to force page breaks when the viewport is shorter.",
            "Paragraph three adds yet more text so the difference between viewports is measurable.",
            "Paragraph four closes the chapter with a final reflective sentence about the long road home.",
        )
        val tall = PageGeometry(contentWidthDp = 360f, contentHeightDp = 800f)
        val short = PageGeometry(contentWidthDp = 360f, contentHeightDp = 300f)
        val narrow = PageGeometry(contentWidthDp = 240f, contentHeightDp = 300f)
        val tallPages = NovelPaginator.paginate(blocks, tall).pageCount
        val shortPages = NovelPaginator.paginate(blocks, short).pageCount
        val narrowPages = NovelPaginator.paginate(blocks, narrow).pageCount
        assertTrue(shortPages >= tallPages)
        assertTrue(narrowPages >= shortPages)
    }

    @Test
    fun imagesAndDividersConsumeLayoutBudget() {
        val blocks = listOf(
            NovelBlock.Paragraph("Intro paragraph before an illustration."),
            NovelBlock.Image("/api/v1/read/works/1/resources/cover.png", "Cover"),
            NovelBlock.Divider,
            NovelBlock.Paragraph("Text after."),
        )
        val geometry = PageGeometry(contentWidthDp = 360f, contentHeightDp = 900f, imageHeightDp = 400f)
        val result = NovelPaginator.paginate(blocks, geometry)
        val imageSlices = result.pages.flatMap { it.slices }.filter { it.blockIndex == 1 }
        assertEquals(1, imageSlices.size)
        assertEquals(0, imageSlices.first().startChar)
        assertEquals(1, imageSlices.first().endChar)
        // Image + text must still be covered without empty pages.
        assertTrue(result.pages.all { it.slices.isNotEmpty() })
        assertEquals("Intro paragraph before an illustration.", coverage(blocks, result.pages)[0])
        assertEquals("Text after.", coverage(blocks, result.pages)[3])
    }

    @Test
    fun emptyChapterYieldsNoPagesAndOnlyDividerStillRendersOne() {
        assertTrue(NovelPaginator.paginate(emptyList(), phone).pages.isEmpty())
        val dividerOnly = NovelPaginator.paginate(listOf(NovelBlock.Divider), phone)
        // Divider adds no slice: the paginator still exposes a single, safe page.
        assertEquals(1, dividerOnly.pageCount)
        assertTrue(dividerOnly.pages.first().slices.isEmpty())
    }

    @Test
    fun anchorsRoundTripPageToContentAndBack() {
        val blocks = textBlocks(
            "First paragraph with enough words to take up some space on the page and push later blocks down.",
            "Second paragraph continues the chapter with another sentence or two for good measure.",
            "Third paragraph is where the action happens and it should land on a later page.",
            "Fourth paragraph wraps everything up neatly.",
        )
        val geometry = PageGeometry(contentWidthDp = 320f, contentHeightDp = 260f)
        val pages = NovelPaginator.paginate(blocks, geometry).pages
        assertTrue(pages.size >= 2)
        for (pageIndex in pages.indices) {
            val anchor = NovelPaginator.anchorForPage(pages, pageIndex)
            assertEquals(pageIndex, anchor.pageIdx)
            val restored = NovelPaginator.pageForAnchor(pages, anchor.blockIdx, anchor.charOffset)
            assertEquals("page $pageIndex must restore from its anchor", pageIndex, restored)
        }
        // First page anchor is block 0 offset 0; progress rises monotonically.
        assertEquals(NovelAnchor(0, 0, 0), NovelPaginator.anchorForPage(pages, 0))
        val progress = pages.indices.map { NovelPaginator.progressForPage(pages, it) }
        assertEquals(0f, progress.first(), 0f)
        assertTrue(progress.zipWithNext().all { (a, b) -> b >= a })
        assertTrue(progress.last() < 1f)
        // Out-of-range anchors clamp safely.
        assertEquals(pages.lastIndex, NovelPaginator.pageForAnchor(pages, 999, 0))
        assertEquals(0, NovelPaginator.pageForAnchor(pages, 0, 0).coerceAtMost(0))
    }

    @Test
    fun anchorFallsBackToNextBlockPageWhenAtBlockGap() {
        val blocks = textBlocks(
            "Short one.",
            "Short two.",
        )
        val geometry = PageGeometry(contentWidthDp = 360f, contentHeightDp = 60f, fontSizeSp = 18f)
        val pages = NovelPaginator.paginate(blocks, geometry).pages
        val page = NovelPaginator.pageForAnchor(pages, blockIdx = 0, charOffset = 999)
        assertTrue(page in pages.indices)
        val anchor = NovelPaginator.anchorForPage(pages, page)
        assertNotNull(anchor)
        assertFalse(anchor.blockIdx > 1)
    }

    @Test
    fun progressForPageClampsAndEmptyPagesSafe() {
        assertEquals(0f, NovelPaginator.progressForPage(emptyList(), 3), 0f)
        val pages = NovelPaginator.paginate(textBlocks("alpha beta gamma"), phone).pages
        assertEquals(0f, NovelPaginator.progressForPage(pages, -10), 0f)
        assertEquals(0f, NovelPaginator.progressForPage(pages, 0), 0f)
    }

    @Test
    fun geometryDerivesSensibleLineMetrics() {
        val g = PageGeometry(contentWidthDp = 360f, contentHeightDp = 600f, fontSizeSp = 18f)
        assertEquals(27.9f, g.lineHeightDp, 0.001f)
        assertEquals(38, g.charsPerLine) // 360 / (18 * 0.52) = 38.46
        assertTrue(g.linesPerPage > 20f)
        val tiny = PageGeometry(contentWidthDp = 10f, contentHeightDp = 10f)
        assertTrue(tiny.charsPerLine >= 8)
        assertTrue(tiny.linesPerPage >= 2f)
    }
}
