package dev.vundabar.mobile.feature.reader.novel

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.network.dto.ReadChapterSummary
import dev.vundabar.mobile.ui.components.FocusableSurface

/** Page/scroll block rendering and TOC row for the reflowable novel reader. */

/**
 * TOC entry: the current chapter uses the paired `secondaryContainer` /
 * `onSecondaryContainer` roles; other rows sit on `surfaceContainerLow` with
 * `onSurface` titles, a `primary` index and `onSurfaceVariant` metadata.
 */
@Composable
internal fun TocRow(
    chapter: ReadChapterSummary,
    current: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val containerColor = if (current) {
        MaterialTheme.colorScheme.secondaryContainer
    } else {
        MaterialTheme.colorScheme.surfaceContainerLow
    }
    val contentColor = if (current) {
        MaterialTheme.colorScheme.onSecondaryContainer
    } else {
        MaterialTheme.colorScheme.onSurface
    }
    val accentColor = if (current) {
        MaterialTheme.colorScheme.onSecondaryContainer
    } else {
        MaterialTheme.colorScheme.primary
    }
    val metadataColor = if (current) {
        MaterialTheme.colorScheme.onSecondaryContainer.copy(alpha = 0.86f)
    } else {
        MaterialTheme.colorScheme.onSurfaceVariant
    }
    FocusableSurface(
        onClick = onClick,
        shape = RoundedCornerShape(12.dp),
        color = containerColor,
        contentColor = contentColor,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "${chapter.index + 1}",
                style = MaterialTheme.typography.labelLarge,
                color = accentColor,
                modifier = Modifier.width(32.dp),
            )
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = chapter.title.ifBlank { "Chapter ${chapter.index + 1}" },
                    style = MaterialTheme.typography.bodyMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = "${chapter.wordCount} words" + if (chapter.hasTranslation) " · translation cached" else "",
                    style = MaterialTheme.typography.labelSmall,
                    color = metadataColor,
                )
            }
            if (current) {
                Text(
                    text = "Reading",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSecondaryContainer,
                )
            }
        }
    }
}

/**
 * Render one paginated page.
 *
 * A page whose only slice is a whole [NovelBlock.Image] (`startChar=0`,
 * `endChar=1`) is a dedicated full-page illustration: the image fills the
 * content box left by `NovelLayout` insets, scales to fit (up/down, preserving
 * aspect ratio) and stays centered. Text pages keep the ordered block-slice
 * rendering with explicit M3 foreground roles.
 */
@Composable
internal fun NovelPageBody(
    page: NovelPage,
    blocks: List<NovelBlock>,
    prefs: NovelReaderPrefs = NovelReaderPrefs(),
) {
    val contentInsets = Modifier.padding(
        start = prefs.margin.horizontalDp.dp,
        end = prefs.margin.horizontalDp.dp,
        top = NovelLayout.CONTENT_TOP_DP.dp,
        bottom = NovelLayout.CONTENT_BOTTOM_DP.dp,
    )
    val fgColor = prefs.preset.foregroundArgb?.let(::Color) ?: MaterialTheme.colorScheme.onSurface
    val mutedColor = prefs.preset.mutedArgb?.let(::Color) ?: MaterialTheme.colorScheme.onSurfaceVariant
    val fullPageImage = page.slices.singleOrNull()?.let { slice ->
        (blocks.getOrNull(slice.blockIndex) as? NovelBlock.Image)
            ?.takeIf { slice.startChar == 0 && slice.endChar == 1 }
    }
    if (fullPageImage != null) {
        Box(
            modifier = Modifier.fillMaxSize().then(contentInsets),
            contentAlignment = Alignment.Center,
        ) {
            NovelImageView(
                image = fullPageImage,
                placement = NovelImagePlacement.FullPage,
                modifier = Modifier.fillMaxSize(),
            )
        }
        return
    }
    Column(
        modifier = Modifier.fillMaxSize().then(contentInsets),
        verticalArrangement = Arrangement.Top,
    ) {
        if (page.slices.isEmpty()) {
            Text(
                "This page is blank.",
                style = MaterialTheme.typography.bodyMedium,
                color = mutedColor,
            )
        }
        page.slices.forEachIndexed { sliceIndex, slice ->
            val block = blocks.getOrNull(slice.blockIndex) ?: return@forEachIndexed
            if (sliceIndex > 0 && slice.startChar == 0) {
                Spacer(Modifier.height(12.dp))
            }
            when (block) {
                is NovelBlock.Image -> {
                    // The paginator guarantees images are image-only pages; if a
                    // caller ever builds a mixed page, keep the illustration
                    // visible at full content width instead of dropping it.
                    NovelImageView(
                        image = block,
                        placement = NovelImagePlacement.Inline,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                is NovelBlock.Divider -> {
                    HorizontalDivider(modifier = Modifier.padding(vertical = 12.dp))
                }
                is NovelBlock.Heading -> {
                    Text(
                        text = slice.sliceOf(block.text),
                        style = headingStyle(block.level, prefs),
                        fontWeight = FontWeight.Bold,
                        color = fgColor,
                    )
                }
                is NovelBlock.Quote -> {
                    Row(modifier = Modifier.fillMaxWidth()) {
                        Box(modifier = Modifier.width(3.dp).heightIn(min = 24.dp).background(MaterialTheme.colorScheme.primary))
                        Spacer(Modifier.width(10.dp))
                        Text(
                            text = slice.sliceOf(block.text),
                            style = quoteStyle(prefs),
                            color = mutedColor,
                        )
                    }
                }
                is NovelBlock.Preformatted -> {
                    Text(
                        text = slice.sliceOf(block.text),
                        style = monospaceStyle(),
                        color = fgColor,
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(MaterialTheme.colorScheme.surfaceContainerLow, RoundedCornerShape(8.dp))
                            .padding(10.dp),
                    )
                }
                is NovelBlock.ListItem -> {
                    val rendered = listItemText(block)
                    Text(
                        text = slice.sliceOf(rendered),
                        style = bodyStyle(prefs),
                        color = fgColor,
                    )
                }
                is NovelBlock.Paragraph -> {
                    Text(
                        text = slice.sliceOf(block.text),
                        style = bodyStyle(prefs),
                        color = fgColor,
                    )
                }
            }
        }
    }
}

/** Render one whole block for continuous scroll mode. */
@Composable
internal fun NovelBlockView(
    block: NovelBlock,
    prefs: NovelReaderPrefs = NovelReaderPrefs(),
) {
    val fgColor = prefs.preset.foregroundArgb?.let(::Color) ?: MaterialTheme.colorScheme.onSurface
    val mutedColor = prefs.preset.mutedArgb?.let(::Color) ?: MaterialTheme.colorScheme.onSurfaceVariant
    when (block) {
        is NovelBlock.Heading -> Text(
            text = block.text,
            style = headingStyle(block.level, prefs),
            fontWeight = FontWeight.Bold,
            color = fgColor,
        )
        is NovelBlock.Paragraph -> Text(
            text = block.text,
            style = bodyStyle(prefs),
            color = fgColor,
        )
        is NovelBlock.Quote -> Row(modifier = Modifier.fillMaxWidth()) {
            Box(modifier = Modifier.width(3.dp).heightIn(min = 24.dp).background(MaterialTheme.colorScheme.primary))
            Spacer(Modifier.width(10.dp))
            Text(
                text = block.text,
                style = quoteStyle(prefs),
                color = mutedColor,
            )
        }
        is NovelBlock.Preformatted -> Text(
            text = block.text,
            style = monospaceStyle(),
            color = fgColor,
            modifier = Modifier
                .fillMaxWidth()
                .background(MaterialTheme.colorScheme.surfaceContainerLow, RoundedCornerShape(8.dp))
                .padding(10.dp),
        )
        is NovelBlock.ListItem -> Text(
            text = listItemText(block),
            style = bodyStyle(prefs),
            color = fgColor,
        )
        is NovelBlock.Image -> NovelImageView(
            image = block,
            placement = NovelImagePlacement.Inline,
            modifier = Modifier.fillMaxWidth(),
        )
        is NovelBlock.Divider -> HorizontalDivider(modifier = Modifier.padding(vertical = 8.dp))
    }
}

/** Safe slice of [text] for a paginated [PageSlice] (out-of-range slices clamp to empty). */
private fun PageSlice.sliceOf(text: String): String {
    val start = startChar.coerceIn(0, text.length)
    val end = endChar.coerceIn(start, text.length)
    return text.substring(start, end)
}

private fun listItemText(block: NovelBlock.ListItem): String =
    (if (block.ordered) "${block.number}. " else "• ") + block.text

private val SerifFontFamily = FontFamily(
    Font(R.font.reader_serif_regular, FontWeight.Normal),
    Font(R.font.reader_serif_bold, FontWeight.Bold),
    Font(R.font.reader_serif_italic, FontWeight.Normal, FontStyle.Italic),
)

private val SansFontFamily = FontFamily(
    Font(R.font.reader_sans_regular, FontWeight.Normal),
    Font(R.font.reader_sans_bold, FontWeight.Bold),
)

private val HumanistFontFamily = FontFamily(
    Font(R.font.reader_humanist_regular, FontWeight.Normal),
    Font(R.font.reader_humanist_bold, FontWeight.Bold),
    Font(R.font.reader_humanist_italic, FontWeight.Normal, FontStyle.Italic),
)

private val LiteraryFontFamily = FontFamily(
    Font(R.font.reader_literary_regular, FontWeight.Normal),
    Font(R.font.reader_literary_bold, FontWeight.Bold),
    Font(R.font.reader_literary_italic, FontWeight.Normal, FontStyle.Italic),
)

private val MonoFontFamily = FontFamily(
    Font(R.font.reader_mono_regular, FontWeight.Normal),
    Font(R.font.reader_mono_bold, FontWeight.Bold),
    Font(R.font.reader_mono_italic, FontWeight.Normal, FontStyle.Italic),
)

private val DyslexicFontFamily = FontFamily(
    Font(R.font.reader_dyslexic_regular, FontWeight.Normal),
    Font(R.font.reader_dyslexic_bold, FontWeight.Bold),
    Font(R.font.reader_dyslexic_italic, FontWeight.Normal, FontStyle.Italic),
)

internal fun fontFamilyFor(font: ReadingFont): FontFamily = when (font) {
    ReadingFont.Serif -> SerifFontFamily
    ReadingFont.Sans -> SansFontFamily
    ReadingFont.Humanist -> HumanistFontFamily
    ReadingFont.Slab -> LiteraryFontFamily
    ReadingFont.Mono -> MonoFontFamily
    ReadingFont.Dyslexic -> DyslexicFontFamily
}

@Composable
private fun headingStyle(level: Int, prefs: NovelReaderPrefs): TextStyle {
    val base = when (level) {
        1 -> MaterialTheme.typography.headlineSmall
        2 -> MaterialTheme.typography.titleLarge
        else -> MaterialTheme.typography.titleMedium
    }
    return base.copy(
        fontFamily = fontFamilyFor(prefs.font),
        letterSpacing = prefs.font.letterSpacingSp.sp,
    )
}

@Composable
private fun bodyStyle(prefs: NovelReaderPrefs): TextStyle {
    val clean = prefs.clamped()
    return MaterialTheme.typography.bodyLarge.copy(
        fontFamily = fontFamilyFor(clean.font),
        fontSize = clean.fontSizeSp.sp,
        lineHeight = (clean.fontSizeSp * clean.lineHeightMultiplier).sp,
        letterSpacing = clean.font.letterSpacingSp.sp,
    )
}

@Composable
private fun quoteStyle(prefs: NovelReaderPrefs): TextStyle = bodyStyle(prefs).copy(fontStyle = FontStyle.Italic)

@Composable
private fun monospaceStyle(): TextStyle = MaterialTheme.typography.bodyMedium.copy(
    fontFamily = FontFamily.Monospace,
    fontSize = 14.sp,
    lineHeight = 22.sp,
)
