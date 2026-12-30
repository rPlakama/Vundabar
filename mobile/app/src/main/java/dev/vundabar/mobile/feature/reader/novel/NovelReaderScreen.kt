package dev.vundabar.mobile.feature.reader.novel

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.scrollBy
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Bookmark
import androidx.compose.material.icons.rounded.Delete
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
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.core.network.dto.BookmarkDto
import dev.vundabar.mobile.feature.reader.ReaderUiState
import dev.vundabar.mobile.feature.reader.shared.ChapterEdgeNestedScroll
import dev.vundabar.mobile.feature.reader.shared.EdgePullLabels
import dev.vundabar.mobile.feature.reader.shared.PullAxis
import dev.vundabar.mobile.feature.reader.shared.PullTarget
import dev.vundabar.mobile.feature.reader.shared.ReaderFocusRefs
import dev.vundabar.mobile.feature.reader.shared.ReaderHudBottomBar
import dev.vundabar.mobile.feature.reader.shared.ReaderTopBackButton
import dev.vundabar.mobile.feature.reader.shared.ReaderTvScrubber
import dev.vundabar.mobile.feature.reader.shared.StretchyChapterEdgeOverlay
import dev.vundabar.mobile.feature.reader.shared.handleReaderRemoteKey
import dev.vundabar.mobile.feature.reader.shared.rememberChapterEdgePullController
import dev.vundabar.mobile.feature.reader.shared.rememberReducedMotion
import dev.vundabar.mobile.feature.reader.shared.requestReaderHudFocus
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.ReaderFocusTier
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Reflowable novel/book/AO3 reader: CSS-like pagination via [NovelPaginator]
 * (page slices rendered with real Compose typography) or continuous scroll
 * mode, chapter chaining through the shared edge-pull, a centered floating
 * bottom HUD pill (prev/next page or screen, paged/scroll toggle, TOC,
 * bookmarks, Original/Translated toggle), TOC/bookmarks sheets and offline
 * chapter cache fallback. The page/block counter lives only in the top bar;
 * the translated state is shown once as a prefix of the chapter subtitle.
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
    val context = LocalContext.current
    var readerPrefs by remember { mutableStateOf(NovelReaderPrefsStore.load(context)) }
    fun updateReaderPrefs(next: NovelReaderPrefs) {
        val clean = next.clamped()
        readerPrefs = clean
        NovelReaderPrefsStore.save(context, clean)
    }
    val surfaceBg = readerPrefs.preset.backgroundArgb?.let(::Color) ?: MaterialTheme.colorScheme.surface
    val surfaceFg = readerPrefs.preset.foregroundArgb?.let(::Color) ?: MaterialTheme.colorScheme.onSurface
    // Root M3 Surface: provides `onSurface` (or active reading preset foreground)
    // as LocalContentColor so every text/icon follows the active theme or preset.
    Surface(
        modifier = Modifier.fillMaxSize(),
        color = surfaceBg,
        contentColor = surfaceFg,
    ) {
        val blocks = state.blocks
        val chapters = state.chapters
        val bookmarks = state.bookmarks

        if (state.chapterLoading && blocks.isEmpty()) {
            BackHandler(onBack = onBack)
            LoadingState("Loading chapter…")
            return@Surface
        }
        if (state.chapterError != null && blocks.isEmpty()) {
            BackHandler(onBack = onBack)
            ErrorState(title = "Couldn't open this chapter", message = state.chapterError, onRetry = onRetry)
            return@Surface
        }
        if (blocks.isEmpty()) {
            BackHandler(onBack = onBack)
            Column(modifier = Modifier.fillMaxSize()) {
                ErrorState(
                    title = "This chapter is empty",
                    message = "The chapter has no readable text. Try another chapter from the table of contents.",
                    onRetry = onRetry,
                )
            }
            return@Surface
        }

        val scrollMode = readerPrefs.scrollMode
        var showToc by remember { mutableStateOf(false) }
        var showBookmarks by remember { mutableStateOf(false) }
        var showSettings by remember { mutableStateOf(false) }
        val reducedMotion = rememberReducedMotion()
        val edgeController = rememberChapterEdgePullController(rtl = false)
        val listState = rememberLazyListState()
        val sheetFocus = remember { FocusRequester() }

        val prevAvailable by androidx.compose.runtime.rememberUpdatedState(state.canPrev)
        val nextAvailable by androidx.compose.runtime.rememberUpdatedState(state.canNext)
        val prevAction by androidx.compose.runtime.rememberUpdatedState(onPrevEdge)
        val nextAction by androidx.compose.runtime.rememberUpdatedState(onNextEdge)
        val reduced by androidx.compose.runtime.rememberUpdatedState(reducedMotion)
        val nestedScroll = remember(edgeController, scrollMode) {
            ChapterEdgeNestedScroll(
                controller = edgeController,
                axis = if (scrollMode) PullAxis.VERTICAL else PullAxis.HORIZONTAL,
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

        BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
            val widthDp = maxWidth.value
            val heightDp = maxHeight.value
            // Geometry derives from the same 22/88/124dp insets the paged renderer
            // applies (NovelLayout), so text slices and full-page illustrations are
            // measured against the exact content box they are drawn into.
            val geometry = remember(widthDp, heightDp, readerPrefs) {
                NovelLayout.pageGeometry(widthDp, heightDp, readerPrefs)
            }
            var pages by remember { mutableStateOf<List<NovelPage>>(emptyList()) }
            var paginatedBlocks by remember { mutableStateOf<List<NovelBlock>>(emptyList()) }
            LaunchedEffect(blocks, geometry) {
                val computed = withContext(Dispatchers.Default) {
                    NovelPaginator.paginate(blocks, geometry).pages
                }
                pages = computed
                paginatedBlocks = blocks
            }
            val activePages = if (paginatedBlocks === blocks) pages else emptyList()
            val pagerState = rememberPagerState(pageCount = { activePages.size })

            val tv = LocalIsTelevision.current
            var chromeVisible by remember(tv) { mutableStateOf(!tv) }
            val rootFocus = remember { FocusRequester() }
            val focusRefs = remember { ReaderFocusRefs() }
            val bookmarksFocus = remember { FocusRequester() }
            val settingsFocus = remember { FocusRequester() }
            var rootFocused by remember { mutableStateOf(false) }
            var pendingHudFocus by remember { mutableStateOf<ReaderFocusTier?>(null) }
            var lastSheetTarget by remember { mutableStateOf<FocusRequester?>(null) }
            val totalScrubCount = if (scrollMode) blocks.size else activePages.size
            val currentScrubIndex = if (scrollMode) listState.firstVisibleItemIndex else pagerState.currentPage
            val hasScrubber = tv && totalScrubCount > 1
            val defaultHudTier = if (hasScrubber) ReaderFocusTier.SCRUBBER else ReaderFocusTier.BOTTOM_ACTIONS
            val scope = rememberCoroutineScope()

            fun dismissHud() {
                pendingHudFocus = null
                chromeVisible = false
                runCatching { rootFocus.requestFocus() }
            }

            fun revealHud(tier: ReaderFocusTier = defaultHudTier) {
                pendingHudFocus = tier
                chromeVisible = true
            }

            BackHandler {
                when {
                    showToc -> showToc = false
                    showBookmarks -> showBookmarks = false
                    showSettings -> showSettings = false
                    tv && chromeVisible -> dismissHud()
                    else -> onBack()
                }
            }

            // Paged: previous/next page, chaining to the adjacent chapter/work at
            // the ends. Scroll: scroll one step, chaining at the ends. Reduced
            // motion keeps the same targets without the animation.
            fun goToPrev() {
                if (scrollMode) {
                    if (listState.canScrollBackward) {
                        scope.launch {
                            if (reduced) {
                                listState.scrollBy(-NovelHudLogic.SCROLL_STEP_PX)
                            } else {
                                listState.animateScrollBy(-NovelHudLogic.SCROLL_STEP_PX)
                            }
                        }
                    } else {
                        prevAction()
                    }
                    return
                }
                if (activePages.isEmpty()) return
                val target = NovelHudLogic.pagedPrevTarget(pagerState.currentPage)
                if (target != null) {
                    scope.launch {
                        if (reduced) pagerState.scrollToPage(target) else pagerState.animateScrollToPage(target)
                    }
                } else {
                    prevAction()
                }
            }

            fun goToNext() {
                if (scrollMode) {
                    if (listState.canScrollForward) {
                        scope.launch {
                            if (reduced) {
                                listState.scrollBy(NovelHudLogic.SCROLL_STEP_PX)
                            } else {
                                listState.animateScrollBy(NovelHudLogic.SCROLL_STEP_PX)
                            }
                        }
                    } else {
                        nextAction()
                    }
                    return
                }
                if (activePages.isEmpty()) return
                val target = NovelHudLogic.pagedNextTarget(pagerState.currentPage, activePages.size)
                if (target != null) {
                    scope.launch {
                        if (reduced) pagerState.scrollToPage(target) else pagerState.animateScrollToPage(target)
                    }
                } else {
                    nextAction()
                }
            }

            // Shared TV D-pad state machine: retracted HUD pages/scrolls and
            // CENTER extends menus; extended HUD moves focus through menus and
            // CENTER on the viewport or scrubber retracts back to reading.
            val onRemoteKey: (KeyEvent) -> Boolean = { event ->
                handleReaderRemoteKey(
                    event = event,
                    tv = tv,
                    sheetOpen = showToc || showBookmarks || showSettings,
                    hudVisible = chromeVisible,
                    rootFocused = rootFocused,
                    scrollMode = scrollMode,
                    rtl = false,
                    defaultHudTier = defaultHudTier,
                    onRevealHud = ::revealHud,
                    onDismissHud = ::dismissHud,
                    onFocusTier = { tier -> scope.launch { requestReaderHudFocus(focusRefs, tier, rootFocus) } },
                    onPrev = ::goToPrev,
                    onNext = ::goToNext,
                )
            }

            LaunchedEffect(tv, chromeVisible, pendingHudFocus) {
                if (!tv) return@LaunchedEffect
                if (!chromeVisible) {
                    delay(80)
                    runCatching { rootFocus.requestFocus() }
                } else {
                    val tier = pendingHudFocus ?: return@LaunchedEffect
                    requestReaderHudFocus(focusRefs, tier, rootFocus)
                    pendingHudFocus = null
                }
            }

            LaunchedEffect(tv, showToc, showBookmarks, showSettings) {
                if (!tv) return@LaunchedEffect
                if (showToc || showBookmarks) {
                    delay(200)
                    runCatching { sheetFocus.requestFocus() }
                } else if (!showSettings && lastSheetTarget != null) {
                    val returnTarget = lastSheetTarget
                    lastSheetTarget = null
                    delay(120)
                    if (chromeVisible) {
                        if (runCatching { returnTarget?.requestFocus() }.isFailure) {
                            requestReaderHudFocus(focusRefs, ReaderFocusTier.BOTTOM_ACTIONS, rootFocus)
                        }
                    } else {
                        runCatching { rootFocus.requestFocus() }
                    }
                }
            }

            // Chapter / resume / bookmark navigation.
            LaunchedEffect(state.navigationTick, blocks, scrollMode) {
                if (!scrollMode) return@LaunchedEffect
                val anchor = state.pendingAnchor
                val targetBlock = when {
                    state.jumpToEnd -> blocks.lastIndex
                    anchor != null -> anchor.blockIdx.coerceIn(0, blocks.lastIndex)
                    else -> 0
                }
                listState.scrollToItem(targetBlock)
            }
            LaunchedEffect(state.navigationTick, activePages, scrollMode) {
                if (scrollMode || activePages.isEmpty()) return@LaunchedEffect
                val anchor = state.pendingAnchor
                val target = when {
                    state.jumpToEnd -> activePages.lastIndex
                    anchor != null -> NovelPaginator.pageForAnchor(activePages, anchor.blockIdx, anchor.charOffset)
                    else -> 0
                }
                pagerState.scrollToPage(target.coerceIn(0, activePages.lastIndex))
            }
            // Keep position when toggling pager <-> scroll mode.
            LaunchedEffect(scrollMode) {
                if (blocks.isEmpty()) return@LaunchedEffect
                if (scrollMode) {
                    val anchor = if (activePages.isNotEmpty()) {
                        NovelPaginator.anchorForPage(activePages, pagerState.currentPage)
                    } else {
                        NovelAnchor(blockIdx = 0, charOffset = 0, pageIdx = 0)
                    }
                    listState.scrollToItem(anchor.blockIdx.coerceIn(0, blocks.lastIndex))
                } else if (activePages.isNotEmpty()) {
                    val block = listState.firstVisibleItemIndex.coerceIn(0, blocks.lastIndex)
                    pagerState.scrollToPage(NovelPaginator.pageForAnchor(activePages, block, 0).coerceIn(0, activePages.lastIndex))
                }
            }
            // Progress reporting.
            LaunchedEffect(activePages, scrollMode, pagerState) {
                if (scrollMode || activePages.isEmpty()) return@LaunchedEffect
                snapshotFlow { pagerState.currentPage }.distinctUntilChanged().collect { page ->
                    onPageChanged(page.coerceIn(0, activePages.lastIndex), activePages)
                }
            }
            LaunchedEffect(blocks, scrollMode, listState) {
                if (!scrollMode) return@LaunchedEffect
                snapshotFlow { listState.firstVisibleItemIndex }.distinctUntilChanged().collect { index ->
                    onScrollBlock(index.coerceIn(0, blocks.lastIndex))
                }
            }

            // HUD transport availability: page/scroll room or a chainable edge.
            val hudPrevEnabled = NovelHudLogic.prevEnabled(
                scrollMode = scrollMode,
                currentPage = pagerState.currentPage,
                canScrollBackward = listState.canScrollBackward,
                canPrev = state.canPrev,
            )
            val hudNextEnabled = NovelHudLogic.nextEnabled(
                scrollMode = scrollMode,
                currentPage = pagerState.currentPage,
                pageCount = activePages.size,
                canScrollForward = listState.canScrollForward,
                canNext = state.canNext,
            )

            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .onPreviewKeyEvent(onRemoteKey)
                    .onFocusChanged { rootFocused = it.isFocused }
                    .focusRequester(rootFocus)
                    .focusable(),
            ) {
            val scrollableModifier = Modifier
                .fillMaxSize()
                .then(if (tv) Modifier.focusProperties { canFocus = false } else Modifier)
                .nestedScroll(nestedScroll)
                .pointerInput(scrollMode) {
                    detectTapGestures(
                        onTap = { offset ->
                            if (size.width <= 0) return@detectTapGestures
                            val relX = offset.x / size.width.toFloat()
                            if (relX in 0.25f..0.75f) {
                                chromeVisible = !chromeVisible
                            }
                        },
                    )
                }

            if (scrollMode) {
                LazyColumn(
                    state = listState,
                    modifier = scrollableModifier,
                    contentPadding = PaddingValues(
                        start = readerPrefs.margin.horizontalDp.dp,
                        end = readerPrefs.margin.horizontalDp.dp,
                        top = NovelLayout.CONTENT_TOP_DP.dp,
                        bottom = NovelLayout.CONTENT_BOTTOM_DP.dp,
                    ),
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    itemsIndexed(blocks, key = { index, _ -> "blk-$index" }) { _, block ->
                        NovelBlockView(block = block, prefs = readerPrefs)
                    }
                }
            } else if (activePages.isEmpty()) {
                LoadingState("Paginating chapter…")
            } else {
                HorizontalPager(
                    state = pagerState,
                    modifier = scrollableModifier,
                ) { pageIndex ->
                    if (pageIndex !in activePages.indices) return@HorizontalPager
                    NovelPageBody(page = activePages[pageIndex], blocks = blocks, prefs = readerPrefs)
                }
            }

            StretchyChapterEdgeOverlay(controller = edgeController, labels = labels, modifier = Modifier.fillMaxSize())

            // Top chrome: back + title/chapter pill (retracts on center tap).
            val topBackDownTarget = if (hasScrubber) focusRefs.scrubber else focusRefs.bottomDefault
            AnimatedVisibility(
                visible = chromeVisible,
                enter = fadeIn() + slideInVertically { -it },
                exit = fadeOut() + slideOutVertically { -it },
                modifier = Modifier.align(Alignment.TopCenter),
            ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .statusBarsPadding()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ReaderTopBackButton(
                    onBack = onBack,
                    focusRequester = focusRefs.topBack,
                    downTarget = topBackDownTarget,
                )
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    contentColor = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.weight(1f),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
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
                            // Translated state lives once in the always-visible top
                            // bar (prefix, so long chapter titles ellipsize after it)
                            // instead of adding a badge under the floating pill.
                            val translatedPrefix = if (state.showTranslated) {
                                buildString {
                                    append("Translated")
                                    state.chapterContent?.translatedLang?.takeIf { it.isNotBlank() }?.let { append(" · $it") }
                                    append(" · ")
                                }
                            } else {
                                ""
                            }
                            Text(
                                text = "${translatedPrefix}Ch. ${state.chapterIdx + 1} · $chapterTitle",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = if (scrollMode) {
                                "${(listState.firstVisibleItemIndex + 1).coerceAtMost(blocks.size)} / ${blocks.size}"
                            } else if (activePages.isEmpty()) {
                                "— / —"
                            } else {
                                "${(pagerState.currentPage + 1).coerceAtMost(activePages.size)} / ${activePages.size}"
                            },
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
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

            // Bottom chrome: centered floating pill
            // [prev] [paged/scroll] [TOC] [bookmarks] [translate?] [next].
            // The page counter is only in the top bar and translated state is
            // in the top subtitle, so the bottom band is exactly the 64dp pill:
            // 12dp margin + 64dp pill + 48dp nav bar = NovelLayout.CONTENT_BOTTOM_DP.
            AnimatedVisibility(
                visible = chromeVisible,
                enter = fadeIn() + slideInVertically { it },
                exit = fadeOut() + slideOutVertically { it },
                modifier = Modifier.align(Alignment.BottomCenter),
            ) {
            ReaderHudBottomBar {
                if (hasScrubber) {
                    ReaderTvScrubber(
                        currentIndex = currentScrubIndex,
                        itemCount = totalScrubCount,
                        rtl = false,
                        contentDescription = if (scrollMode) "Block progress" else "Page progress",
                        focusRequester = focusRefs.scrubber,
                        upTarget = focusRefs.topBack,
                        downTarget = focusRefs.bottomDefault,
                        onScrub = { target ->
                            scope.launch {
                                if (scrollMode) {
                                    if (blocks.isNotEmpty()) listState.scrollToItem(target.coerceIn(0, blocks.lastIndex))
                                } else if (activePages.isNotEmpty()) {
                                    pagerState.scrollToPage(target.coerceIn(0, activePages.lastIndex))
                                }
                            }
                        },
                        onDismissHud = ::dismissHud,
                        maxWidth = NovelHudMetrics.PILL_MAX_WIDTH_DP.dp,
                    )
                }
                NovelHudPill(
                    scrollMode = scrollMode,
                    prevEnabled = hudPrevEnabled,
                    nextEnabled = hudNextEnabled,
                    showTranslate = state.translationAvailable || state.showTranslated,
                    translationActive = state.showTranslated,
                    onPrev = ::goToPrev,
                    onNext = ::goToNext,
                    onToggleMode = { updateReaderPrefs(readerPrefs.copy(scrollMode = !scrollMode)) },
                    onOpenToc = { lastSheetTarget = focusRefs.bottomDefault; showToc = true },
                    onOpenBookmarks = { lastSheetTarget = bookmarksFocus; showBookmarks = true },
                    onOpenSettings = { lastSheetTarget = settingsFocus; showSettings = true },
                    onToggleTranslation = onToggleTranslation,
                    tvMode = tv,
                    hasScrubber = hasScrubber,
                    focusRefs = focusRefs,
                    tocFocusRequester = focusRefs.bottomDefault,
                    bookmarksFocusRequester = bookmarksFocus,
                    settingsFocusRequester = settingsFocus,
                    onDismissHud = ::dismissHud,
                )
            }
            }

            if (showToc) {
                val sheetState = rememberModalBottomSheetState()
                ModalBottomSheet(onDismissRequest = { showToc = false }, sheetState = sheetState) {
                    LazyColumn(
                        modifier = Modifier.fillMaxWidth(),
                        contentPadding = PaddingValues(start = 20.dp, end = 20.dp, bottom = 24.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        item(key = "toc-header") {
                            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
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
                            }
                        }
                        itemsIndexed(chapters, key = { index, chapter -> "${chapter.index}-$index" }) { index, chapter ->
                            TocRow(
                                chapter = chapter,
                                current = chapter.index == state.chapterIdx,
                                onClick = {
                                    showToc = false
                                    if (chapter.index != state.chapterIdx) onSelectChapter(chapter.index)
                                },
                                modifier = (if (index == 0) Modifier.focusRequester(sheetFocus) else Modifier)
                                    .focusHighlight(RoundedCornerShape(12.dp)),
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
                    currentPageIdx = NovelPaginator.pageForAnchor(activePages, currentAnchor.blockIdx, 0)
                } else {
                    currentPageIdx = if (activePages.isEmpty()) 0 else pagerState.currentPage.coerceIn(0, activePages.lastIndex)
                    currentAnchor = NovelPaginator.anchorForPage(activePages, currentPageIdx)
                }
                ModalBottomSheet(onDismissRequest = { showBookmarks = false }, sheetState = sheetState) {
                    LazyColumn(
                        modifier = Modifier.fillMaxWidth(),
                        contentPadding = PaddingValues(start = 20.dp, end = 20.dp, bottom = 24.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        item(key = "bookmarks-header") {
                            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                Text("Bookmarks", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                                Text(
                                    "Bookmarks are anchored to chapter content so they survive font/viewport changes.",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                                Surface(
                                    onClick = { onAddBookmark(currentAnchor, currentPageIdx, activePages) },
                                    shape = RoundedCornerShape(12.dp),
                                    color = MaterialTheme.colorScheme.secondaryContainer,
                                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(vertical = 4.dp)
                                        .focusRequester(sheetFocus)
                                        .focusHighlight(RoundedCornerShape(12.dp)),
                                ) {
                                    Row(
                                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                                    ) {
                                        Icon(Icons.Rounded.Add, contentDescription = null)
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
                            }
                        }
                        items(bookmarks, key = { it.id }) { bookmark ->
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
                                    IconButton(
                                        onClick = {
                                            showBookmarks = false
                                            onJumpBookmark(bookmark)
                                        },
                                        modifier = Modifier.focusHighlight(CircleShape),
                                    ) { Icon(Icons.Rounded.Bookmark, contentDescription = "Jump to bookmark") }
                                    IconButton(
                                        onClick = { onDeleteBookmark(bookmark.id) },
                                        modifier = Modifier.focusHighlight(CircleShape),
                                    ) {
                                        Icon(Icons.Rounded.Delete, contentDescription = "Delete bookmark")
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if (showSettings) {
                NovelSettingsSheet(
                    prefs = readerPrefs,
                    onChange = ::updateReaderPrefs,
                    onDismiss = { showSettings = false },
                )
            }
            }
        }
    }
}
