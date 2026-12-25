package dev.vundabar.mobile.feature.reader.novel

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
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
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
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
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.rememberArtworkUrl
import kotlinx.coroutines.flow.distinctUntilChanged

/**
 * Reflowable novel/book/AO3 reader: CSS-like pagination via [NovelPaginator]
 * (page slices rendered with real Compose typography) or continuous scroll
 * mode, chapter chaining through the shared edge-pull, TOC/bookmarks sheets,
 * Original/Translated toggle and offline chapter cache fallback.
 */
@Composable
fun NovelReaderScreen(
    state: ReaderUiState,
    onBack: () -> Unit,
    onPageChanged: (Int, List<NovelPage>) -> Unit,
    onScrollBlock: (Int) -> Unit,
    onPrevEdge: () -> Unit,
    onNextEdge: () -> Unit,
    onAddBookmark: (NovelAnchor, Int, List<NovelPage>) -> Unit,
    onDeleteBookmark: (Long) -> Unit,
    onJumpBookmark: (BookmarkDto) -> Unit,
    onToggleTranslation: () -> Unit,
    onSelectChapter: (Long) -> Unit,
    onRetry: () -> Unit,
) {
    BackHandler(onBack = onBack)
    val blocks = state.blocks
    val chapters = state.chapters
    val bookmarks = state.bookmarks

    if (state.chapterLoading && blocks.isEmpty()) {
        LoadingState("Loading chapter…")
        return
    }
    if (state.chapterError != null && blocks.isEmpty()) {
        ErrorState(title = "Couldn't open this chapter", message = state.chapterError, onRetry = onRetry)
        return
    }
    if (blocks.isEmpty()) {
        Column(modifier = Modifier.fillMaxSize()) {
            ErrorState(
                title = "This chapter is empty",
                message = "The chapter has no readable text. Try another chapter from the table of contents.",
                onRetry = onRetry,
            )
        }
        return
    }

    var scrollMode by remember { mutableStateOf(false) }
    var showToc by remember { mutableStateOf(false) }
    var showBookmarks by remember { mutableStateOf(false) }
    val reducedMotion = rememberReducedMotion()
    val edgeController = rememberChapterEdgePullController(rtl = false)
    val listState = rememberLazyListState()

    val prevAvailable by androidx.compose.runtime.rememberUpdatedState(state.canPrev)
    val nextAvailable by androidx.compose.runtime.rememberUpdatedState(state.canNext)
    val prevAction by androidx.compose.runtime.rememberUpdatedState(onPrevEdge)
    val nextAction by androidx.compose.runtime.rememberUpdatedState(onNextEdge)
    val reduced by androidx.compose.runtime.rememberUpdatedState(reducedMotion)
    val nestedScroll = remember(edgeController) {
        ChapterEdgeNestedScroll(
            controller = edgeController,
            axis = if (false) PullAxis.VERTICAL else PullAxis.HORIZONTAL,
            previousAvailable = { prevAvailable },
            nextAvailable = { nextAvailable },
            reducedMotion = { reduced },
            onCommit = { target ->
                if (target == PullTarget.PREVIOUS) prevAction() else nextAction()
            },
        )
    }

    val labels = EdgePullLabels(
        previous = "Previous chapter",
        next = "Next chapter",
        previousBoundary = "Start of book",
        nextBoundary = "End of book",
    )

    BoxWithConstraints(modifier = Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
        val widthDp = maxWidth.value
        val heightDp = maxHeight.value
        val geometry = remember(widthDp, heightDp, blocks.size) {
            PageGeometry(
                contentWidthDp = (widthDp - 44f).coerceAtLeast(160f),
                contentHeightDp = (heightDp - 150f).coerceAtLeast(140f),
                fontSizeSp = 18f,
                lineHeightMultiplier = 1.6f,
                paragraphSpacingDp = 14f,
                imageHeightDp = 200f,
            )
        }
        val pages = remember(blocks, geometry) { NovelPaginator.paginate(blocks, geometry).pages }
        val pagerState = rememberPagerState(pageCount = { pages.size })

        // Chapter / resume / bookmark navigation.
        LaunchedEffect(state.navigationTick, pages.size, blocks) {
            if (pages.isEmpty()) return@LaunchedEffect
            if (scrollMode) {
                val targetBlock = when {
                    state.jumpToEnd -> blocks.lastIndex
                    state.pendingAnchor != null -> state.pendingAnchor!!.blockIdx.coerceIn(0, blocks.lastIndex)
                    else -> 0
                }
                listState.scrollToItem(targetBlock)
            } else {
                val target = when {
                    state.jumpToEnd -> pages.lastIndex
                    state.pendingAnchor != null -> NovelPaginator.pageForAnchor(pages, state.pendingAnchor!!.blockIdx, state.pendingAnchor!!.charOffset)
                    else -> 0
                }
                pagerState.scrollToPage(target.coerceIn(0, pages.lastIndex))
            }
        }
        // Keep position when toggling pager <-> scroll mode.
        LaunchedEffect(scrollMode) {
            if (blocks.isEmpty()) return@LaunchedEffect
            if (scrollMode) {
                val anchor = NovelPaginator.anchorForPage(pages, pagerState.currentPage)
                listState.scrollToItem(anchor.blockIdx.coerceIn(0, blocks.lastIndex))
            } else {
                val block = listState.firstVisibleItemIndex.coerceIn(0, blocks.lastIndex)
                pagerState.scrollToPage(NovelPaginator.pageForAnchor(pages, block, 0))
            }
        }
        // Progress reporting.
        LaunchedEffect(pages, scrollMode, pagerState) {
            if (scrollMode || pages.isEmpty()) return@LaunchedEffect
            snapshotFlow { pagerState.currentPage }.distinctUntilChanged().collect { page ->
                onPageChanged(page.coerceIn(0, pages.lastIndex), pages)
            }
        }
        LaunchedEffect(blocks, scrollMode, listState) {
            if (!scrollMode) return@LaunchedEffect
            snapshotFlow { listState.firstVisibleItemIndex }.distinctUntilChanged().collect { index ->
                onScrollBlock(index.coerceIn(0, blocks.lastIndex))
            }
        }

        val scrollableModifier = if (scrollMode) {
            Modifier.fillMaxSize().nestedScroll(nestedScroll)
        } else {
            Modifier.fillMaxSize().nestedScroll(nestedScroll)
        }

        if (scrollMode) {
            LazyColumn(
                state = listState,
                modifier = scrollableModifier,
                contentPadding = PaddingValues(start = 22.dp, end = 22.dp, top = 84.dp, bottom = 104.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                itemsIndexed(blocks, key = { index, _ -> "blk-$index" }) { _, block ->
                    NovelBlockView(block = block)
                }
            }
        } else {
            HorizontalPager(
                state = pagerState,
                modifier = scrollableModifier,
            ) { pageIndex ->
                NovelPageBody(page = pages[pageIndex], blocks = blocks)
            }
        }

        StretchyChapterEdgeOverlay(controller = edgeController, labels = labels, modifier = Modifier.fillMaxSize())

        // Top chrome: back + title/chapter pill.
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .statusBarsPadding()
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                IconButton(onClick = onBack) {
                    Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                }
            }
            Surface(
                shape = RoundedCornerShape(14.dp),
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                modifier = Modifier.weight(1f),
            ) {
                Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)) {
                    Text(
                        text = state.work?.title ?: "Reading",
                        style = MaterialTheme.typography.titleSmall,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    val chapterTitle = chapters.firstOrNull { it.index == state.chapterIdx }?.title
                        ?: state.chapterContent?.title
                        ?: "Chapter ${state.chapterIdx + 1}"
                    Text(
                        text = "Ch. ${state.chapterIdx + 1} · $chapterTitle",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }

        if (state.message != null) {
            Surface(
                shape = RoundedCornerShape(12.dp),
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                modifier = Modifier.align(Alignment.TopCenter).statusBarsPadding().padding(top = 68.dp, start = 16.dp, end = 16.dp),
            ) {
                Text(state.message, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(10.dp))
            }
        }

        // Bottom chrome: progress + mode/TOC/bookmark/translation.
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.Center,
            ) {
                Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                    Row(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = if (scrollMode) {
                                "${(listState.firstVisibleItemIndex + 1).coerceAtMost(blocks.size)} / ${blocks.size} blocks"
                            } else {
                                "${(pagerState.currentPage + 1)} / ${pages.size} pages"
                            },
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                        Spacer(Modifier.width(4.dp))
                        FilterChip(
                            selected = !scrollMode,
                            onClick = { scrollMode = false },
                            label = { Text("Paged") },
                        )
                        FilterChip(
                            selected = scrollMode,
                            onClick = { scrollMode = true },
                            label = { Text("Scroll") },
                        )
                        IconButton(onClick = { showToc = true }, modifier = Modifier.size(40.dp)) {
                            Icon(Icons.Rounded.List, contentDescription = "Table of contents")
                        }
                        IconButton(onClick = { showBookmarks = true }, modifier = Modifier.size(40.dp)) {
                            Icon(Icons.Rounded.Bookmark, contentDescription = "Bookmarks")
                        }
                        if (state.translationAvailable || state.showTranslated) {
                            IconButton(onClick = onToggleTranslation, modifier = Modifier.size(40.dp)) {
                                Icon(
                                    imageVector = Icons.Rounded.Translate,
                                    contentDescription = if (state.showTranslated) "Show original" else "Show translation",
                                    tint = if (state.showTranslated) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
                                )
                            }
                        }
                    }
                }
            }
            if (state.showTranslated) {
                Surface(shape = RoundedCornerShape(10.dp), color = MaterialTheme.colorScheme.primaryContainer, contentColor = MaterialTheme.colorScheme.onPrimaryContainer) {
                    Text(
                        text = "Translated${state.chapterContent?.translatedLang?.let { " · $it" } ?: ""}",
                        style = MaterialTheme.typography.labelSmall,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                    )
                }
            }
        }

        if (showToc) {
            val sheetState = rememberModalBottomSheetState()
            ModalBottomSheet(onDismissRequest = { showToc = false }, sheetState = sheetState) {
                Column(
                    modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 24.dp),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text("Table of contents", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        "${chapters.size} chapter${if (chapters.size == 1) "" else "s"} · ${state.work?.title.orEmpty()}",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Spacer(Modifier.height(4.dp))
                    if (chapters.isEmpty()) {
                        Text("This work has no chapter list.", style = MaterialTheme.typography.bodyMedium)
                    }
                    chapters.forEach { chapter ->
                        TocRow(
                            chapter = chapter,
                            current = chapter.index == state.chapterIdx,
                            onClick = {
                                showToc = false
                                if (chapter.index != state.chapterIdx) onSelectChapter(chapter.index)
                            },
                        )
                    }
                }
            }
        }

        if (showBookmarks) {
            val sheetState = rememberModalBottomSheetState()
            val currentAnchor: NovelAnchor
            val currentPageIdx: Int
            if (scrollMode) {
                currentAnchor = NovelAnchor(blockIdx = listState.firstVisibleItemIndex.coerceIn(0, blocks.lastIndex), charOffset = 0, pageIdx = 0)
                currentPageIdx = NovelPaginator.pageForAnchor(pages, currentAnchor.blockIdx, 0)
            } else {
                currentPageIdx = pagerState.currentPage.coerceIn(0, pages.lastIndex)
                currentAnchor = NovelPaginator.anchorForPage(pages, currentPageIdx)
            }
            ModalBottomSheet(onDismissRequest = { showBookmarks = false }, sheetState = sheetState) {
                Column(
                    modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 24.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text("Bookmarks", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(
                        "Bookmarks are anchored to chapter content so they survive font/viewport changes.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Surface(
                        shape = RoundedCornerShape(12.dp),
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            IconButton(
                                onClick = {
                                    onAddBookmark(currentAnchor, currentPageIdx, pages)
                                },
                                modifier = Modifier.size(36.dp),
                            ) {
                                Icon(Icons.Rounded.Add, contentDescription = null)
                            }
                            Text("Add bookmark at ${if (scrollMode) "this block" else "page ${currentPageIdx + 1}"}", style = MaterialTheme.typography.bodyMedium)
                        }
                    }
                    if (bookmarks.isEmpty()) {
                        Text(
                            "No bookmarks yet for this work.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    bookmarks.forEach { bookmark ->
                        Surface(
                            shape = RoundedCornerShape(12.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerLow,
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Row(modifier = Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
                                Column(
                                    modifier = Modifier.weight(1f),
                                ) {
                                    Text(
                                        text = bookmark.label.ifBlank { "Chapter ${bookmark.chapterIdx + 1}" },
                                        style = MaterialTheme.typography.bodyMedium,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = "Ch. ${bookmark.chapterIdx + 1} · block ${bookmark.blockIdx + 1} · ${(bookmark.pct * 100).toInt()}% of work",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                IconButton(onClick = {
                                    showBookmarks = false
                                    onJumpBookmark(bookmark)
                                }) { Icon(Icons.Rounded.Bookmark, contentDescription = "Jump to bookmark") }
                                IconButton(onClick = { onDeleteBookmark(bookmark.id) }) {
                                    Icon(Icons.Rounded.Delete, contentDescription = "Delete bookmark")
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun TocRow(chapter: ReadChapterSummary, current: Boolean, onClick: () -> Unit) {
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = if (current) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainerLow,
        contentColor = if (current) MaterialTheme.colorScheme.onSecondaryContainer else MaterialTheme.colorScheme.onSurface,
        modifier = Modifier.fillMaxWidth().clickable(onClick = onClick),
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
private fun NovelPageBody(page: NovelPage, blocks: List<NovelBlock>) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(start = 22.dp, end = 22.dp, top = 84.dp, bottom = 104.dp),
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
private fun NovelBlockView(block: NovelBlock) {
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
