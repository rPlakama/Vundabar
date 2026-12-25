package dev.vundabar.mobile.feature.reader.novel

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Bookmark
import androidx.compose.material.icons.rounded.Delete
import androidx.compose.material.icons.rounded.List
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade
import dev.vundabar.mobile.core.network.dto.BookmarkDto
import dev.vundabar.mobile.core.network.dto.ReadChapterSummary
import dev.vundabar.mobile.feature.reader.ReaderUiState
import dev.vundabar.mobile.feature.reader.shared.ChapterEdgeNestedScroll
import dev.vundabar.mobile.feature.reader.shared.EdgePullLabels
import dev.vundabar.mobile.feature.reader.shared.PullAxis
import dev.vundabar.mobile.feature.reader.shared.PullTarget
import dev.vundabar.mobile.feature.reader.shared.StretchyChapterEdgeOverlay
import dev.vundabar.mobile.feature.reader.shared.rememberChapterEdgePullController
import dev.vundabar.mobile.feature.reader.shared.rememberReducedMotion
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.rememberArtworkUrl
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.ReaderRemoteAction
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

/** Page/scroll block rendering and TOC row for the reflowable novel reader. */
@Composable
internal fun TocRow(
    chapter: ReadChapterSummary,
    current: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    FocusableSurface(
        onClick = onClick,
        shape = RoundedCornerShape(12.dp),
        color = if (current) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainerLow,
        contentColor = if (current) MaterialTheme.colorScheme.onSecondaryContainer else MaterialTheme.colorScheme.onSurface,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "${chapter.index + 1}",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.primary,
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
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (current) {
                Text("Reading", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.primary)
            }
        }
    }
}

/** Render one paginated page: ordered block slices with typography styles. */
@Composable
internal fun NovelPageBody(page: NovelPage, blocks: List<NovelBlock>) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(start = 22.dp, end = 22.dp, top = 88.dp, bottom = 124.dp),
        verticalArrangement = Arrangement.Top,
    ) {
        if (page.slices.isEmpty()) {
            Text(
                "This page is blank.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        page.slices.forEachIndexed { sliceIndex, slice ->
            val block = blocks.getOrNull(slice.blockIndex) ?: return@forEachIndexed
            if (sliceIndex > 0 && slice.startChar == 0) {
                Spacer(Modifier.height(12.dp))
            }
            when (block) {
                is NovelBlock.Image -> {
                    val model = rememberArtworkUrl(block.src)
                    if (model != null) {
                        val context = LocalContext.current
                        AsyncImage(
                            model = ImageRequest.Builder(context).data(model).crossfade(true).build(),
                            contentDescription = block.alt.ifBlank { "Illustration" },
                            contentScale = ContentScale.Fit,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 120.dp, max = 260.dp)
                                .padding(vertical = 8.dp),
                        )
                    }
                }
                is NovelBlock.Divider -> {
                    HorizontalDivider(modifier = Modifier.padding(vertical = 12.dp))
                }
                is NovelBlock.Heading -> {
                    val style = when (block.level) {
                        1 -> MaterialTheme.typography.headlineSmall
                        2 -> MaterialTheme.typography.titleLarge
                        else -> MaterialTheme.typography.titleMedium
                    }
                    Text(
                        text = block.text.substring(slice.startChar.coerceIn(0, block.text.length), slice.endChar.coerceIn(0, block.text.length)),
                        style = style,
                        fontWeight = FontWeight.Bold,
                    )
                }
                is NovelBlock.Quote -> {
                    Row(modifier = Modifier.fillMaxWidth()) {
                        Box(modifier = Modifier.width(3.dp).heightIn(min = 24.dp).background(MaterialTheme.colorScheme.primary))
                        Spacer(Modifier.width(10.dp))
                        Text(
                            text = block.text.substring(slice.startChar.coerceIn(0, block.text.length), slice.endChar.coerceIn(0, block.text.length)),
                            style = MaterialTheme.typography.bodyLarge.copy(
                                fontSize = 18.sp,
                                lineHeight = 29.sp,
                                fontStyle = FontStyle.Italic,
                            ),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                is NovelBlock.Preformatted -> {
                    Text(
                        text = block.text.substring(slice.startChar.coerceIn(0, block.text.length), slice.endChar.coerceIn(0, block.text.length)),
                        style = MaterialTheme.typography.bodyMedium.copy(
                            fontFamily = FontFamily.Monospace,
                            fontSize = 14.sp,
                            lineHeight = 22.sp,
                        ),
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(MaterialTheme.colorScheme.surfaceContainerLow, RoundedCornerShape(8.dp))
                            .padding(10.dp),
                    )
                }
                is NovelBlock.ListItem -> {
                    val rendered = (if (block.ordered) "${block.number}. " else "• ") + block.text
                    val start = slice.startChar.coerceIn(0, rendered.length)
                    val end = slice.endChar.coerceIn(start, rendered.length)
                    Text(
                        text = rendered.substring(start, end),
                        style = MaterialTheme.typography.bodyLarge.copy(fontSize = 18.sp, lineHeight = 29.sp),
                    )
                }
                is NovelBlock.Paragraph -> {
                    val start = slice.startChar.coerceIn(0, block.text.length)
                    val end = slice.endChar.coerceIn(start, block.text.length)
                    Text(
                        text = block.text.substring(start, end),
                        style = MaterialTheme.typography.bodyLarge.copy(fontSize = 18.sp, lineHeight = 29.sp),
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                }
            }
        }
    }
}

/** Render one whole block for continuous scroll mode. */
@Composable
internal fun NovelBlockView(block: NovelBlock) {
    when (block) {
        is NovelBlock.Heading -> {
            val style = when (block.level) {
                1 -> MaterialTheme.typography.headlineSmall
                2 -> MaterialTheme.typography.titleLarge
                else -> MaterialTheme.typography.titleMedium
            }
            Text(block.text, style = style, fontWeight = FontWeight.Bold)
        }
        is NovelBlock.Paragraph -> Text(
            text = block.text,
            style = MaterialTheme.typography.bodyLarge.copy(fontSize = 18.sp, lineHeight = 29.sp),
            color = MaterialTheme.colorScheme.onSurface,
        )
        is NovelBlock.Quote -> Row(modifier = Modifier.fillMaxWidth()) {
            Box(modifier = Modifier.width(3.dp).heightIn(min = 24.dp).background(MaterialTheme.colorScheme.primary))
            Spacer(Modifier.width(10.dp))
            Text(
                text = block.text,
                style = MaterialTheme.typography.bodyLarge.copy(
                    fontSize = 18.sp,
                    lineHeight = 29.sp,
                    fontStyle = FontStyle.Italic,
                ),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        is NovelBlock.Preformatted -> Text(
            text = block.text,
            style = MaterialTheme.typography.bodyMedium.copy(
                fontFamily = FontFamily.Monospace,
                fontSize = 14.sp,
                lineHeight = 22.sp,
            ),
            modifier = Modifier
                .fillMaxWidth()
                .background(MaterialTheme.colorScheme.surfaceContainerLow, RoundedCornerShape(8.dp))
                .padding(10.dp),
        )
        is NovelBlock.ListItem -> Text(
            text = (if (block.ordered) "${block.number}. " else "• ") + block.text,
            style = MaterialTheme.typography.bodyLarge.copy(fontSize = 18.sp, lineHeight = 29.sp),
        )
        is NovelBlock.Image -> {
            val model = rememberArtworkUrl(block.src)
            if (model != null) {
                val context = LocalContext.current
                AsyncImage(
                    model = ImageRequest.Builder(context).data(model).crossfade(true).build(),
                    contentDescription = block.alt.ifBlank { "Illustration" },
                    contentScale = ContentScale.Fit,
                    modifier = Modifier.fillMaxWidth().heightIn(min = 140.dp, max = 320.dp),
                )
            }
        }
        is NovelBlock.Divider -> HorizontalDivider(modifier = Modifier.padding(vertical = 8.dp))
    }
}

@Suppress("unused")
@Composable
private fun EmptyChapterHint() {
    EmptyState(title = "Empty chapter")
}

@Suppress("unused")
@Composable
private fun UnusedColorReference(): Color = Color.Transparent
