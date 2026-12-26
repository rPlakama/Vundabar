package dev.vundabar.mobile.feature.reader.novel

/** Semantic block types extracted from a sanitized chapter HTML document. */
sealed interface NovelBlock {
    /** Stable index of the block inside the chapter (used for progress/annotations). */
    val text: String

    data class Heading(val level: Int, override val text: String) : NovelBlock

    data class Paragraph(override val text: String) : NovelBlock

    data class Quote(override val text: String) : NovelBlock

    data class Preformatted(override val text: String) : NovelBlock

    data class Image(val src: String, val alt: String = "") : NovelBlock {
        override val text: String get() = alt
    }

    data object Divider : NovelBlock {
        override val text: String get() = ""
    }

    data class ListItem(override val text: String, val ordered: Boolean, val number: Int) : NovelBlock
}

/** Progress anchor inside a chapter, aligned with the Read Space wire contract. */
data class NovelAnchor(
    val blockIdx: Int = 0,
    val charOffset: Int = 0,
    val pageIdx: Int = 0,
)

/**
 * A horizontal slice of one block rendered on a single page.
 *
 * Text blocks use character offsets into their rendered text. An illustration
 * ([NovelBlock.Image]) is always the only slice of its page and uses the
 * whole-image sentinel `startChar = 0, endChar = 1`.
 */
data class PageSlice(
    val blockIndex: Int,
    val startChar: Int,
    val endChar: Int,
) {
    val length: Int get() = (endChar - startChar).coerceAtLeast(0)
    val isPartial: Boolean get() = startChar > 0 || endChar < Int.MAX_VALUE
}

/**
 * One composed reader page: ordered text slices from one or more blocks, or a
 * single whole-image slice for a full-page illustration (see [PageSlice]).
 */
data class NovelPage(
    val slices: List<PageSlice>,
    /** Index of the block/char where the page begins (for progress reporting). */
    val startBlock: Int,
    val startChar: Int,
) {
    val isEmpty: Boolean get() = slices.isEmpty()
}
