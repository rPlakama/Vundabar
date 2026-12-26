package dev.vundabar.mobile.feature.reader.novel

import org.jsoup.Jsoup
import org.jsoup.nodes.Element
import org.jsoup.nodes.Node
import org.jsoup.nodes.TextNode

/**
 * Tolerant HTML → [NovelBlock] extractor for reflowable chapters.
 *
 * The server serves sanitized HTML (`chapter_cache`); this parser never
 * executes or trusts markup: it strips scripts/styles, flattens inline markup
 * to text, keeps headings/paragraphs/quotes/lists/images/dividers, and
 * resolves image `src` against the chapter's `resourcesBase` (EPUB resources
 * are proxied by the server under `/api/v1/read/works/{id}/resources/...`).
 *
 * Pure JVM (Jsoup) so the block extraction is unit-testable without Android.
 */
object ChapterHtmlParser {
    private val BLOCK_TAGS = setOf(
        "h1", "h2", "h3", "h4", "h5", "h6", "p", "div", "blockquote", "pre",
        "ul", "ol", "li", "hr", "img", "figure", "figcaption", "table", "tr", "td", "th",
        "section", "article", "header", "footer", "aside", "main",
    )

    fun parse(html: String, resourcesBase: String? = null): List<NovelBlock> {
        if (html.isBlank()) return emptyList()
        val document = Jsoup.parseBodyFragment(html)
        document.select("script, style, noscript, iframe, object, embed").remove()
        val blocks = mutableListOf<NovelBlock>()
        val body = document.body()
        for (child in body.children()) {
            collectElement(child, blocks, resourcesBase, orderedList = false, listIndex = 0)
        }
        if (blocks.isEmpty()) {
            val text = flattenText(body)
            if (text.isNotBlank()) blocks.add(NovelBlock.Paragraph(collapseWhitespace(text)))
        }
        return blocks
    }

    private fun collectElement(
        element: Element,
        out: MutableList<NovelBlock>,
        resourcesBase: String?,
        orderedList: Boolean,
        listIndex: Int,
    ) {
        when (element.tagName().lowercase()) {
            "h1", "h2", "h3", "h4", "h5", "h6" -> {
                val text = collapseWhitespace(flattenText(element))
                if (text.isNotBlank()) {
                    out.add(NovelBlock.Heading(level = element.tagName().substring(1).toIntOrNull() ?: 2, text = text))
                }
            }
            "p" -> {
                // A paragraph may contain images (e.g. illustrated EPUBs).
                val images = element.select("img")
                if (images.isNotEmpty()) {
                    // Alt text belongs to the extracted Image block (accessibility
                    // and failure fallback), not to a sibling paragraph: an
                    // image-only <p><img alt="Cover"/></p> must not paginate as a
                    // stray "Cover" text page next to the illustration.
                    val text = collapseWhitespace(flattenText(element, includeImageAlt = false))
                    if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
                    for (img in images) addImage(img, out, resourcesBase)
                    return
                }
                val text = collapseWhitespace(flattenText(element))
                if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
            }
            "blockquote" -> {
                val text = collapseWhitespace(flattenText(element))
                if (text.isNotBlank()) out.add(NovelBlock.Quote(text))
            }
            "pre" -> {
                val text = element.wholeText().trimEnd()
                if (text.isNotBlank()) out.add(NovelBlock.Preformatted(text))
            }
            "hr" -> out.add(NovelBlock.Divider)
            "img" -> addImage(element, out, resourcesBase)
            "figure" -> {
                val images = element.select("img")
                if (images.isEmpty()) {
                    val text = collapseWhitespace(flattenText(element))
                    if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
                } else {
                    for (img in images) addImage(img, out, resourcesBase)
                    for (caption in element.select("figcaption")) {
                        val text = collapseWhitespace(flattenText(caption))
                        if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
                    }
                }
            }
            "figcaption" -> {
                val text = collapseWhitespace(flattenText(element))
                if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
            }
            "ul", "ol" -> {
                val ordered = element.tagName().equals("ol", ignoreCase = true)
                var index = 0
                for (child in element.children()) {
                    if (child.tagName().equals("li", ignoreCase = true)) {
                        index += 1
                        val text = collapseWhitespace(flattenText(child))
                        if (text.isNotBlank()) out.add(NovelBlock.ListItem(text, ordered, index))
                        // Nested lists (rare in chapters) are flattened after the item.
                        for (nested in child.children()) {
                            if (nested.tagName().equals("ul", true) || nested.tagName().equals("ol", true)) {
                                collectElement(nested, out, resourcesBase, orderedList = false, listIndex = 0)
                            }
                        }
                    } else {
                        collectElement(child, out, resourcesBase, ordered, index)
                    }
                }
            }
            "li" -> {
                val text = collapseWhitespace(flattenText(element))
                if (text.isNotBlank()) {
                    out.add(NovelBlock.ListItem(text, ordered = orderedList, number = listIndex.coerceAtLeast(1)))
                }
            }
            "table" -> {
                for (row in element.select("tr")) {
                    val cells = row.select("td, th").map { collapseWhitespace(flattenText(it)) }.filter { it.isNotEmpty() }
                    if (cells.isNotEmpty()) out.add(NovelBlock.Paragraph(cells.joinToString(" | ")))
                }
            }
            "div", "section", "article", "header", "footer", "aside", "main", "body" -> {
                // Container: descend when it holds block-level children, otherwise
                // treat bare text in a div as a paragraph.
                val hasBlockChild = element.children().any { it.tagName().lowercase() in BLOCK_TAGS }
                if (hasBlockChild) {
                    for (child in element.children()) {
                        collectElement(child, out, resourcesBase, orderedList = false, listIndex = 0)
                    }
                    // Loose text nodes directly inside a container are preserved.
                    for (node in element.childNodes()) {
                        if (node is TextNode) {
                            val text = collapseWhitespace(node.text())
                            if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
                        }
                    }
                } else {
                    val text = collapseWhitespace(flattenText(element))
                    if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
                }
            }
            else -> {
                // Unknown inline/block element: flatten to text (if it has any).
                val children = element.children()
                if (children.isNotEmpty() && children.all { it.tagName().lowercase() in BLOCK_TAGS }) {
                    for (child in children) collectElement(child, out, resourcesBase, false, 0)
                } else {
                    val text = collapseWhitespace(flattenText(element))
                    if (text.isNotBlank()) out.add(NovelBlock.Paragraph(text))
                }
            }
        }
    }

    private fun addImage(element: Element, out: MutableList<NovelBlock>, resourcesBase: String?) {
        val rawSrc = element.attr("src").trim().ifEmpty { element.attr("data-src").trim() }
        if (rawSrc.isEmpty()) return
        val resolved = resolveResource(rawSrc, resourcesBase)
        if (resolved.isEmpty()) return
        val alt = element.attr("alt").trim()
        out.add(NovelBlock.Image(src = resolved, alt = alt))
    }

    /** Resolve an image reference against the chapter resources base (safe, no data URLs). */
    fun resolveResource(src: String, resourcesBase: String?): String {
        val trimmed = src.trim()
        if (trimmed.isEmpty()) return ""
        if (trimmed.startsWith("data:", ignoreCase = true)) return ""
        if (trimmed.startsWith("http://") || trimmed.startsWith("https://")) return trimmed
        val base = resourcesBase?.trimEnd('/').orEmpty()
        if (base.isEmpty()) return trimmed
        return when {
            trimmed.startsWith("/") -> "$base$trimmed"
            else -> "$base/${trimmed.removePrefix("./")}"
        }
    }

    /**
     * Flatten inline markup to readable text, preserving word boundaries.
     * [includeImageAlt] keeps `alt` text for callers that do not extract the
     * images into their own [NovelBlock.Image] blocks.
     */
    private fun flattenText(element: Element, includeImageAlt: Boolean = true): String {
        val builder = StringBuilder()
        appendNode(element, builder, includeImageAlt)
        return builder.toString()
    }

    private fun appendNode(node: Node, builder: StringBuilder, includeImageAlt: Boolean) {
        when (node) {
            is TextNode -> builder.append(node.text())
            is Element -> {
                val tag = node.tagName().lowercase()
                if (tag == "br") {
                    builder.append('\n')
                } else if (tag == "img") {
                    if (includeImageAlt) {
                        val alt = node.attr("alt").trim()
                        if (alt.isNotEmpty()) {
                            if (builder.isNotEmpty() && !builder.endsWith(" ")) builder.append(' ')
                            builder.append(alt)
                        }
                    }
                } else {
                    val isBlock = tag in BLOCK_TAGS || tag == "br"
                    if (isBlock && builder.isNotEmpty() && !builder.endsWith("\n")) builder.append(' ')
                    for (child in node.childNodes()) appendNode(child, builder, includeImageAlt)
                    if (isBlock && builder.isNotEmpty() && !builder.endsWith("\n")) builder.append(' ')
                }
            }
            else -> Unit
        }
    }

    /** Collapse runs of whitespace/newlines into single spaces (paragraphs are reflowed). */
    fun collapseWhitespace(text: String): String = text.replace(Regex("\\s+"), " ").trim()
}
