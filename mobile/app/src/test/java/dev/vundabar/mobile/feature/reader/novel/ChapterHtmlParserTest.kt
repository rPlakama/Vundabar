package dev.vundabar.mobile.feature.reader.novel

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** JVM tests for sanitized chapter HTML → semantic blocks extraction. */
class ChapterHtmlParserTest {
    @Test
    fun extractsHeadingsParagraphsQuotesListsAndBreaks() {
        val html = """
            <h1>Chapter 1</h1>
            <p>Hello <em>world</em>, this is <strong>bold</strong> text.</p>
            <blockquote>A memorable quote.</blockquote>
            <ul><li>First</li><li>Second</li></ul>
            <ol><li>One</li><li>Two</li></ol>
            <hr>
            <pre>line one
            line two</pre>
        """.trimIndent()
        val blocks = ChapterHtmlParser.parse(html)
        val heading = blocks.filterIsInstance<NovelBlock.Heading>().first()
        assertEquals(1, heading.level)
        assertEquals("Chapter 1", heading.text)
        assertEquals(
            "Hello world, this is bold text.",
            blocks.filterIsInstance<NovelBlock.Paragraph>().first().text,
        )
        assertEquals("A memorable quote.", blocks.filterIsInstance<NovelBlock.Quote>().single().text)
        val bullets = blocks.filterIsInstance<NovelBlock.ListItem>().filter { !it.ordered }
        assertEquals(listOf("First", "Second"), bullets.map { it.text })
        val numbered = blocks.filterIsInstance<NovelBlock.ListItem>().filter { it.ordered }
        assertEquals(listOf(1, 2), numbered.map { it.number })
        assertEquals(listOf("One", "Two"), numbered.map { it.text })
        assertEquals(1, blocks.count { it is NovelBlock.Divider })
        val pre = blocks.filterIsInstance<NovelBlock.Preformatted>().single()
        assertTrue(pre.text.contains("line one"))
        assertTrue(pre.text.contains("line two"))
    }

    @Test
    fun stripsScriptsStylesAndIframes() {
        val html = """
            <p>Safe text.</p>
            <script>alert('xss')</script>
            <style>p { color: red }</style>
            <iframe src="https://evil.example/"></iframe>
            <noscript>hidden</noscript>
            <p>More safe text.</p>
        """.trimIndent()
        val blocks = ChapterHtmlParser.parse(html)
        val allText = blocks.joinToString(" ") { it.text }
        assertTrue(allText.contains("Safe text."))
        assertTrue(allText.contains("More safe text."))
        assertFalse(allText.contains("alert"))
        assertFalse(allText.contains("xss"))
        assertFalse(allText.contains("color: red"))
        assertFalse(allText.contains("evil.example"))
        assertFalse(allText.contains("hidden"))
    }

    @Test
    fun resolvesImagesAgainstResourcesBase() {
        val html = """
            <p>Before</p>
            <figure>
              <img src="images/cover.png" alt="Cover art">
              <figcaption>A cover</figcaption>
            </figure>
            <img src="/api/v1/read/works/3/resources/other.jpg">
            <img src="https://cdn.example/x.png" alt="External">
            <img src="data:image/png;base64,AAAA" alt="Inline data">
        """.trimIndent()
        val base = "/api/v1/read/works/3/resources"
        val blocks = ChapterHtmlParser.parse(html, resourcesBase = base)
        val images = blocks.filterIsInstance<NovelBlock.Image>()
        assertEquals(3, images.size)
        assertEquals("$base/images/cover.png", images[0].src)
        assertEquals("Cover art", images[0].alt)
        assertEquals("$base/api/v1/read/works/3/resources/other.jpg", images[1].src)
        assertEquals("https://cdn.example/x.png", images[2].src)
        // Data URLs are dropped (never rendered from inline payloads).
        assertFalse(images.any { it.src.startsWith("data:") })
        assertTrue(blocks.filterIsInstance<NovelBlock.Paragraph>().any { it.text == "A cover" })
    }

    @Test
    fun imageOnlyParagraphDoesNotLeakAltIntoATextBlock() {
        val base = "/api/v1/read/works/3/resources"
        val blocks = ChapterHtmlParser.parse(
            """<p><img src="images/plate.png" alt="Plate"></p>""",
            resourcesBase = base,
        )
        // The illustration owns its alt text; pagination must not emit a stray
        // "Plate" text page before the image page.
        assertEquals(1, blocks.size)
        val image = blocks.single() as NovelBlock.Image
        assertEquals("$base/images/plate.png", image.src)
        assertEquals("Plate", image.alt)
        assertTrue(blocks.none { it is NovelBlock.Paragraph })
    }

    @Test
    fun mixedParagraphKeepsSurroundingTextAndExtractsImage() {
        val base = "/api/v1/read/works/3/resources"
        val blocks = ChapterHtmlParser.parse(
            """<p>Before <img src="images/diagram.png" alt="Diagram"> after</p>""",
            resourcesBase = base,
        )
        val paragraph = blocks.filterIsInstance<NovelBlock.Paragraph>().single()
        assertEquals("Before after", paragraph.text)
        val image = blocks.filterIsInstance<NovelBlock.Image>().single()
        assertEquals("$base/images/diagram.png", image.src)
        assertEquals("Diagram", image.alt)
        assertTrue("image block follows its paragraph", blocks.indexOf(image) > blocks.indexOf(paragraph))
    }

    @Test
    fun relativeResourceResolutionWithoutBase() {
        assertEquals("images/a.png", ChapterHtmlParser.resolveResource("images/a.png", null))
        assertEquals("https://x/y.png", ChapterHtmlParser.resolveResource("https://x/y.png", "/res"))
        assertEquals("/res/a.png", ChapterHtmlParser.resolveResource("/a.png", "/res/"))
        assertEquals("", ChapterHtmlParser.resolveResource("data:image/gif;base64,xx", "/res"))
    }

    @Test
    fun plainDivsAndLooseTextBecomeParagraphs() {
        val html = """
            <div>First bare div</div>
            <div><p>Nested paragraph one.</p><p>Nested paragraph two.</p></div>
            <div>Mixed <span>inline</span> content</div>
        """.trimIndent()
        val blocks = ChapterHtmlParser.parse(html)
        val paragraphs = blocks.filterIsInstance<NovelBlock.Paragraph>().map { it.text }
        assertEquals(
            listOf("First bare div", "Nested paragraph one.", "Nested paragraph two.", "Mixed inline content"),
            paragraphs,
        )
    }

    @Test
    fun tablesFlattenToRows() {
        val html = "<table><tr><th>Name</th><th>Role</th></tr><tr><td>Ana</td><td>Pilot</td></tr></table>"
        val blocks = ChapterHtmlParser.parse(html)
        val paragraphs = blocks.filterIsInstance<NovelBlock.Paragraph>().map { it.text }
        assertEquals(listOf("Name | Role", "Ana | Pilot"), paragraphs)
    }

    @Test
    fun emptyAndWhitespaceMarkupYieldNoBlocks() {
        assertTrue(ChapterHtmlParser.parse("").isEmpty())
        assertTrue(ChapterHtmlParser.parse("   \n  ").isEmpty())
        assertTrue(ChapterHtmlParser.parse("<div>  </div><p></p>").isEmpty())
        assertTrue(ChapterHtmlParser.parse("<script>only script</script>").isEmpty())
    }

    @Test
    fun bareTextWithoutTagsBecomesParagraph() {
        val blocks = ChapterHtmlParser.parse("Just some loose text\nwith a newline.")
        assertEquals(1, blocks.size)
        assertEquals("Just some loose text with a newline.", (blocks.first() as NovelBlock.Paragraph).text)
    }

    @Test
    fun inlineWordBoundariesArePreserved() {
        val blocks = ChapterHtmlParser.parse("<p>one<em>two</em>three <b>four</b> five</p>")
        assertEquals("onetwothree four five", (blocks.first() as NovelBlock.Paragraph).text)
    }

    @Test
    fun headingLevelsAreKept() {
        val blocks = ChapterHtmlParser.parse("<h1>A</h1><h2>B</h2><h3>C</h3><h6>D</h6>")
        val headings = blocks.filterIsInstance<NovelBlock.Heading>()
        assertEquals(listOf(1, 2, 3, 6), headings.map { it.level })
        assertEquals(listOf("A", "B", "C", "D"), headings.map { it.text })
    }

    @Test
    fun collapseWhitespaceNormalizesRuns() {
        assertEquals("a b c", ChapterHtmlParser.collapseWhitespace("  a \n\t b   c  "))
    }
}
