package dev.vundabar.mobile.feature.reader.manga

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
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
import dev.vundabar.mobile.ui.components.LocalServerBaseUrl
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.ReaderFocusTier
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

/**
 * Fixed-page manga/comic reader:
 * - Paged mode (`LTR` / `RTL`), Tablet 2-page spread (`>= 600dp`) with cover-page
 *   offset toggle & landscape spread awareness, or zero-gap Webtoon strip.
 * - Focal pinch/double-tap zoom (`1×–4×`), clamped pan, configurable tap zones,
 *   toggleable chrome with a centered floating HUD pill (prev/next page,
 *   scrubber, page counter, "Reading layout" sheet for mode/direction/spread/taps),
 *   offline page playback, and the shared stretchy chapter-edge pull.
 * - RTL manga advances leftwards: tap zones, the physical HUD transport pair and
 *   the mirrored scrubber all agree on that direction.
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
    val pages = state.manifest?.pages.orEmpty()
    if (pages.isEmpty()) {
        BackHandler(onBack = onBack)
        Surface(
            modifier = Modifier.fillMaxSize(),
            color = MaterialTheme.colorScheme.surfaceContainerLowest,
            contentColor = MaterialTheme.colorScheme.onSurface,
        ) {
            Column(modifier = Modifier.fillMaxSize().statusBarsPadding()) {
                ErrorState(
                    title = "No pages available",
                    message = "This work has no page manifest yet. It may still be scanning — retry in a moment.",
                    onRetry = onRetry,
                )
            }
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
    val tv = LocalIsTelevision.current
    var chromeVisible by remember(tv) { mutableStateOf(!tv) }
    var showLayout by remember { mutableStateOf(false) }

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

    val rootFocus = remember { FocusRequester() }
    val focusRefs = remember { ReaderFocusRefs() }
    var rootFocused by remember { mutableStateOf(false) }
    var pendingHudFocus by remember { mutableStateOf<ReaderFocusTier?>(null) }
    var wasLayoutOpen by remember { mutableStateOf(false) }
    val hasScrubber = tv && pages.size > 1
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
            showLayout -> showLayout = false
            tv && chromeVisible -> dismissHud()
            else -> onBack()
        }
    }

    val prevAvailable by rememberUpdatedState(state.canPrev)
    val nextAvailable by rememberUpdatedState(state.canNext)
    val prevAction by rememberUpdatedState(onPrevEdge)
    val nextAction by rememberUpdatedState(onNextEdge)
    val reduced by rememberUpdatedState(reducedMotion)

    // Paged: previous/next slot, chaining to the adjacent volume at the ends.
    // Webtoon: scroll one viewport, chaining to the adjacent volume at the ends.
    // Reduced motion drops the animation but keeps the same navigation targets.
    fun goToPrev() {
        if (webtoon) {
            if (listState.canScrollBackward) {
                val delta = MangaHudLogic.webtoonScrollDeltaPx(listState.layoutInfo.viewportSize.height)
                scope.launch {
                    if (reduced) listState.scrollBy(-delta) else listState.animateScrollBy(-delta)
                }
            } else {
                prevAction()
            }
            return
        }
        when (val target = MangaHudLogic.pagedPrevTarget(pagerState.currentPage)) {
            is MangaHudTarget.Slot -> scope.launch {
                if (reduced) pagerState.scrollToPage(target.index) else pagerState.animateScrollToPage(target.index)
            }
            MangaHudTarget.Edge -> prevAction()
        }
    }

    fun goToNext() {
        if (webtoon) {
            if (listState.canScrollForward) {
                val delta = MangaHudLogic.webtoonScrollDeltaPx(listState.layoutInfo.viewportSize.height)
                scope.launch {
                    if (reduced) listState.scrollBy(delta) else listState.animateScrollBy(delta)
                }
            } else {
                nextAction()
            }
            return
        }
        when (val target = MangaHudLogic.pagedNextTarget(pagerState.currentPage, slots.size)) {
            is MangaHudTarget.Slot -> scope.launch {
                if (reduced) pagerState.scrollToPage(target.index) else pagerState.animateScrollToPage(target.index)
            }
            MangaHudTarget.Edge -> nextAction()
        }
    }

    // Shared TV D-pad state machine: retracted HUD pages/scrolls and CENTER
    // extends menus; extended HUD moves focus through menus and CENTER on the
    // viewport or scrubber retracts back to reading controls.
    val onRemoteKey: (KeyEvent) -> Boolean = { event ->
        handleReaderRemoteKey(
            event = event,
            tv = tv,
            sheetOpen = showLayout,
            hudVisible = chromeVisible,
            rootFocused = rootFocused,
            scrollMode = webtoon,
            rtl = rtl,
            defaultHudTier = defaultHudTier,
            onRevealHud = ::revealHud,
            onDismissHud = ::dismissHud,
            onFocusTier = { tier -> scope.launch { requestReaderHudFocus(focusRefs, tier, rootFocus) } },
            onPrev = ::goToPrev,
            onNext = ::goToNext,
        )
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

    val currentLayoutKey = Triple(webtoon, twoPageSpread, coverSingle)
    var appliedLayoutKey by remember { mutableStateOf(currentLayoutKey) }

    // Jump only when the view model requests initial resume or volume transition.
    LaunchedEffect(state.navigationTick) {
        val targetPage = when {
            state.jumpToEnd -> pages.lastIndex
            state.jumpPage != null -> state.jumpPage.coerceIn(0, pages.lastIndex)
            else -> 0
        }
        currentPage = targetPage
        if (webtoon) {
            listState.scrollToItem(targetPage)
        } else {
            pagerState.scrollToPage(MangaPageLayout.slotIndexForPage(slots, targetPage))
        }
    }

    // Preserve reading position across mode / spread toggles without racing initial resume.
    LaunchedEffect(currentLayoutKey) {
        if (currentLayoutKey == appliedLayoutKey) return@LaunchedEffect
        val clamped = currentPage.coerceIn(0, pages.lastIndex)
        if (webtoon) listState.scrollToItem(clamped)
        else pagerState.scrollToPage(MangaPageLayout.slotIndexForPage(slots, clamped))
        appliedLayoutKey = currentLayoutKey
    }

    // Emit page progress changes once the active layout matches the restored position.
    LaunchedEffect(webtoon, slots, appliedLayoutKey) {
        if (appliedLayoutKey != currentLayoutKey) return@LaunchedEffect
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

    // On TV, move focus between the reader viewport and the extended HUD tiers.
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

    // Restore focus to the layout trigger (or viewport) when the layout sheet closes.
    LaunchedEffect(tv, showLayout) {
        if (!tv) return@LaunchedEffect
        if (showLayout) {
            wasLayoutOpen = true
        } else if (wasLayoutOpen) {
            wasLayoutOpen = false
            delay(120)
            if (chromeVisible) {
                requestReaderHudFocus(focusRefs, ReaderFocusTier.BOTTOM_ACTIONS, rootFocus)
            } else {
                runCatching { rootFocus.requestFocus() }
            }
        }
    }

    val labels = EdgePullLabels(
        previous = "Previous volume",
        next = "Next volume",
        previousBoundary = "Start of series",
        nextBoundary = "End of series",
    )

    val pagerSlot = pagerState.currentPage
    val hudPrevEnabled = if (webtoon) {
        MangaHudLogic.webtoonPrevEnabled(listState.canScrollBackward, state.canPrev)
    } else {
        MangaHudLogic.prevEnabled(pagerSlot, state.canPrev)
    }
    val hudNextEnabled = if (webtoon) {
        MangaHudLogic.webtoonNextEnabled(listState.canScrollForward, state.canNext)
    } else {
        MangaHudLogic.nextEnabled(pagerSlot, slots.size, state.canNext)
    }

    // Reserve the HUD band at the end of the Webtoon strip so the final page can
    // scroll completely above the floating pill (and offline notice when shown).
    val navigationBarBottomDp = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding().value
    val webtoonEndReserve = MangaHudMetrics.webtoonEndReserveDp(navigationBarBottomDp, state.offline).dp

    Surface(
        modifier = Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.surfaceContainerLowest,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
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
                    contentBottomPadding = webtoonEndReserve,
                    disableFocus = tv,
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
                    onTapPrev = ::goToPrev,
                    onTapNext = ::goToNext,
                    onToggleChrome = { chromeVisible = !chromeVisible },
                    disableFocus = tv,
                )
            }

            StretchyChapterEdgeOverlay(
                controller = edgeController,
                labels = labels,
                modifier = Modifier.fillMaxSize(),
            )

            // Top chrome: back + title pill. The page counter lives in the HUD
            // pill below so the same number is never shown twice on screen.
            val topBackDownTarget = if (hasScrubber) focusRefs.scrubber else focusRefs.bottomDefault
            AnimatedVisibility(
                visible = chromeVisible,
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
                        Text(
                            text = state.work?.title ?: "Reading",
                            style = MaterialTheme.typography.titleSmall,
                            fontWeight = FontWeight.SemiBold,
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        )
                    }
                }
            }

            // Bottom chrome: centered floating pill with transport, scrubber,
            // page counter and the "Reading layout" sheet trigger. The offline
            // notice stacks directly above it, inside the same visibility.
            AnimatedVisibility(
                visible = chromeVisible,
                enter = fadeIn(),
                exit = fadeOut(),
                modifier = Modifier.align(Alignment.BottomCenter),
            ) {
                val scrubTo: (Int) -> Unit = { target ->
                    currentPage = target
                    scope.launch {
                        if (webtoon) listState.scrollToItem(target)
                        else pagerState.scrollToPage(MangaPageLayout.slotIndexForPage(slots, target))
                    }
                }
                ReaderHudBottomBar(spacing = MangaHudMetrics.NOTICE_GAP_DP.dp) {
                    MangaOfflineNotice(offline = state.offline, downloaded = state.downloaded)
                    if (hasScrubber) {
                        ReaderTvScrubber(
                            currentIndex = currentPage,
                            itemCount = pages.size,
                            rtl = MangaHudLogic.transportRtl(rtl, webtoon),
                            contentDescription = "Page progress",
                            focusRequester = focusRefs.scrubber,
                            upTarget = focusRefs.topBack,
                            downTarget = focusRefs.bottomDefault,
                            onScrub = scrubTo,
                            onDismissHud = ::dismissHud,
                            maxWidth = MangaHudMetrics.PILL_MAX_WIDTH_DP.dp,
                        )
                    }
                    MangaHudPill(
                        currentPage = currentPage,
                        pageCount = pages.size,
                        rtl = MangaHudLogic.transportRtl(rtl, webtoon),
                        scrollMode = webtoon,
                        prevEnabled = hudPrevEnabled,
                        nextEnabled = hudNextEnabled,
                        onPrev = ::goToPrev,
                        onNext = ::goToNext,
                        onScrub = scrubTo,
                        onOpenLayout = { showLayout = true },
                        tvMode = tv,
                        hasScrubber = hasScrubber,
                        focusRefs = focusRefs,
                        onDismissHud = ::dismissHud,
                    )
                }
            }

            if (showLayout) {
                MangaLayoutSheet(
                    webtoon = webtoon,
                    rtl = rtl,
                    twoPageSpread = twoPageSpread,
                    coverSingle = coverSingle,
                    tapScheme = tapScheme,
                    onWebtoonChange = { webtoon = it },
                    onRtlChange = { rtl = it },
                    onTwoPageSpreadChange = { spreadOverride = it },
                    onCoverSingleChange = { coverSingle = it },
                    onTapSchemeChange = { tapScheme = it },
                    onDismiss = { showLayout = false },
                )
            }
        }
    }
}
