package dev.vundabar.mobile.feature.reader.manga

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.feature.reader.ReaderUiState
import dev.vundabar.mobile.feature.reader.shared.ChapterEdgeNestedScroll
import dev.vundabar.mobile.feature.reader.shared.EdgePullLabels
import dev.vundabar.mobile.feature.reader.shared.PullAxis
import dev.vundabar.mobile.feature.reader.shared.PullTarget
import dev.vundabar.mobile.feature.reader.shared.StretchyChapterEdgeOverlay
import dev.vundabar.mobile.feature.reader.shared.rememberChapterEdgePullController
import dev.vundabar.mobile.feature.reader.shared.rememberReducedMotion
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LocalServerBaseUrl
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.ReaderRemoteAction
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

/**
 * Fixed-page manga/comic reader:
 * - Paged mode (`LTR` / `RTL`), Tablet 2-page spread (`>= 600dp`) with cover-page
 *   offset toggle & landscape spread awareness, or zero-gap Webtoon strip.
 * - Focal pinch/double-tap zoom (`1×–4×`), clamped pan, configurable tap zones,
 *   toggleable HUD with quick page scrubber, offline page playback, and the
 *   shared stretchy chapter-edge pull.
 */
@Composable
fun MangaReaderScreen(
    state: ReaderUiState,
    onBack: () -> Unit,
    onPageChanged: (Int) -> Unit,
    onPrevEdge: () -> Unit,
    onNextEdge: () -> Unit,
    onRetry: () -> Unit,
) {
    BackHandler(onBack = onBack)
    val pages = state.manifest?.pages.orEmpty()
    if (pages.isEmpty()) {
        Column(modifier = Modifier.fillMaxSize()) {
            ErrorState(
                title = "No pages available",
                message = "This work has no page manifest yet. It may still be scanning — retry in a moment.",
                onRetry = onRetry,
            )
        }
        return
    }

    val config = LocalConfiguration.current
    val wideScreen = config.screenWidthDp >= 600
    var webtoon by rememberSaveable { mutableStateOf(false) }
    var rtl by rememberSaveable { mutableStateOf(true) }
    var spreadOverride by rememberSaveable { mutableStateOf<Boolean?>(null) }
    var coverSingle by rememberSaveable { mutableStateOf(true) }
    var tapScheme by rememberSaveable { mutableStateOf(MangaTapZoneScheme.Standard) }
    var chromeVisible by remember { mutableStateOf(true) }

    val twoPageSpread = !webtoon && (spreadOverride ?: wideScreen)
    val slots = remember(pages, twoPageSpread, coverSingle) {
        MangaPageLayout.buildSlots(pages, twoPageSpread = twoPageSpread, coverSingle = coverSingle)
    }

    val reducedMotion = rememberReducedMotion()
    val edgeController = rememberChapterEdgePullController(rtl = if (webtoon) false else rtl)
    val pagerState = rememberPagerState(pageCount = { slots.size.coerceAtLeast(1) })
    val listState = rememberLazyListState()
    var currentPage by remember { mutableIntStateOf(0) }
    val baseUrl = LocalServerBaseUrl.current

    val tv = LocalIsTelevision.current
    val rootFocus = remember { FocusRequester() }
    var rootFocused by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    val prevAvailable by rememberUpdatedState(state.canPrev)
    val nextAvailable by rememberUpdatedState(state.canNext)
    val prevAction by rememberUpdatedState(onPrevEdge)
    val nextAction by rememberUpdatedState(onNextEdge)
    val reduced by rememberUpdatedState(reducedMotion)

    fun goToPrevSlot() {
        val cur = pagerState.currentPage
        if (cur > 0) scope.launch { pagerState.animateScrollToPage(cur - 1) } else prevAction()
    }

    fun goToNextSlot() {
        val cur = pagerState.currentPage
        if (cur < slots.lastIndex) scope.launch { pagerState.animateScrollToPage(cur + 1) } else nextAction()
    }

    LaunchedEffect(tv, pages.size) {
        if (tv) {
            delay(150)
            runCatching { rootFocus.requestFocus() }
        }
    }

    val onRemoteKey: (KeyEvent) -> Boolean = { event ->
        if (!tv || !rootFocused || event.type != KeyEventType.KeyDown) {
            false
        } else {
            when (TvKeyMapper.readerAction(event.key.toRemoteKey(), scrollMode = webtoon, rtl = rtl)) {
                ReaderRemoteAction.PAGE_NEXT -> { goToNextSlot(); true }
                ReaderRemoteAction.PAGE_PREVIOUS -> { goToPrevSlot(); true }
                ReaderRemoteAction.SCROLL_DOWN -> {
                    if (listState.canScrollForward) scope.launch { listState.animateScrollBy(560f) } else nextAction()
                    true
                }
                ReaderRemoteAction.SCROLL_UP -> {
                    if (listState.canScrollBackward) scope.launch { listState.animateScrollBy(-560f) } else prevAction()
                    true
                }
                null -> false
            }
        }
    }

    val nestedScroll = remember(edgeController, webtoon, rtl) {
        ChapterEdgeNestedScroll(
            controller = edgeController,
            axis = if (webtoon) PullAxis.VERTICAL else PullAxis.HORIZONTAL,
            previousAvailable = { prevAvailable },
            nextAvailable = { nextAvailable },
            reducedMotion = { reduced },
            onCommit = { target -> if (target == PullTarget.PREVIOUS) prevAction() else nextAction() },
        )
    }

    // Jump when the view model requests initial resume or volume transition.
    LaunchedEffect(state.navigationTick, webtoon, slots.size) {
        val targetPage = when {
            state.jumpToEnd -> pages.lastIndex
            state.jumpPage != null -> state.jumpPage.coerceIn(0, pages.lastIndex)
            else -> 0
        }
        if (webtoon) {
            listState.scrollToItem(targetPage)
        } else {
            pagerState.scrollToPage(MangaPageLayout.slotIndexForPage(slots, targetPage))
        }
        currentPage = targetPage
    }

    // Preserve reading position across mode / spread toggles.
    LaunchedEffect(webtoon, twoPageSpread, coverSingle) {
        val clamped = currentPage.coerceIn(0, pages.lastIndex)
        if (webtoon) listState.scrollToItem(clamped)
        else pagerState.scrollToPage(MangaPageLayout.slotIndexForPage(slots, clamped))
    }

    // Emit page progress changes.
    LaunchedEffect(webtoon, slots) {
        if (webtoon) {
            snapshotFlow { listState.firstVisibleItemIndex }.distinctUntilChanged().collect { index ->
                currentPage = index.coerceIn(0, pages.lastIndex)
                onPageChanged(currentPage)
            }
        } else {
            snapshotFlow { pagerState.currentPage }.distinctUntilChanged().collect { slotIdx ->
                val pageIdx = slots.getOrNull(slotIdx)?.primaryPageIndex ?: 0
                currentPage = pageIdx.coerceIn(0, pages.lastIndex)
                onPageChanged(currentPage)
            }
        }
    }

    val labels = EdgePullLabels(
        previous = "Previous volume",
        next = "Next volume",
        previousBoundary = "Start of series",
        nextBoundary = "End of series",
    )

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(MaterialTheme.colorScheme.surfaceContainerLowest)
            .onPreviewKeyEvent(onRemoteKey)
            .onFocusChanged { rootFocused = it.isFocused }
            .focusRequester(rootFocus)
            .focusable(),
    ) {
        if (webtoon) {
            MangaWebtoonViewer(
                pages = pages,
                pageFiles = state.pageFiles,
                baseUrl = baseUrl,
                listState = listState,
                nestedScroll = nestedScroll,
                onToggleChrome = { chromeVisible = !chromeVisible },
            )
        } else {
            MangaPagerViewer(
                pages = pages,
                slots = slots,
                pageFiles = state.pageFiles,
                baseUrl = baseUrl,
                pagerState = pagerState,
                rtl = rtl,
                tapZoneScheme = tapScheme,
                nestedScroll = nestedScroll,
                onTapPrev = ::goToPrevSlot,
                onTapNext = ::goToNextSlot,
                onToggleChrome = { chromeVisible = !chromeVisible },
            )
        }

        StretchyChapterEdgeOverlay(
            controller = edgeController,
            labels = labels,
            modifier = Modifier.fillMaxSize(),
        )

        // Top chrome
        AnimatedVisibility(
            visible = chromeVisible || tv,
            enter = fadeIn(),
            exit = fadeOut(),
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
                    Row(modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = state.work?.title ?: "Reading",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = "${currentPage + 1} / ${pages.size}",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
            }
        }

        // Bottom chrome: scrubber + reading mode + 2-page spread + cover offset + tap zones.
        AnimatedVisibility(
            visible = chromeVisible || tv,
            enter = fadeIn(),
            exit = fadeOut(),
            modifier = Modifier.align(Alignment.BottomCenter),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                if (state.offline) {
                    Surface(shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                        Text(
                            text = if (state.downloaded) "Offline — reading downloaded pages" else "Offline — showing cached pages where available",
                            style = MaterialTheme.typography.labelSmall,
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                        )
                    }
                }
                Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                    Column(modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp)) {
                        if (pages.size > 1) {
                            Slider(
                                value = currentPage.toFloat(),
                                valueRange = 0f..pages.lastIndex.toFloat(),
                                onValueChange = { raw ->
                                    val target = raw.toInt().coerceIn(0, pages.lastIndex)
                                    currentPage = target
                                    scope.launch {
                                        if (webtoon) listState.scrollToItem(target)
                                        else pagerState.scrollToPage(MangaPageLayout.slotIndexForPage(slots, target))
                                    }
                                },
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            FilterChip(selected = !webtoon, onClick = { webtoon = false }, label = { Text("Paged") })
                            FilterChip(selected = webtoon, onClick = { webtoon = true }, label = { Text("Webtoon") })
                            if (!webtoon) {
                                FilterChip(selected = rtl, onClick = { rtl = !rtl }, label = { Text(if (rtl) "RTL" else "LTR") })
                                FilterChip(
                                    selected = twoPageSpread,
                                    onClick = { spreadOverride = !twoPageSpread },
                                    label = { Text("2-Page") },
                                )
                                if (twoPageSpread) {
                                    FilterChip(
                                        selected = coverSingle,
                                        onClick = { coverSingle = !coverSingle },
                                        label = { Text("Cover 1p") },
                                    )
                                }
                                FilterChip(
                                    selected = tapScheme != MangaTapZoneScheme.Disabled,
                                    onClick = { tapScheme = tapScheme.next() },
                                    label = { Text("Taps: ${tapScheme.label}") },
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
