package dev.vundabar.mobile.feature.reader.manga

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.animateScrollBy
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade
import dev.vundabar.mobile.feature.reader.ReaderUiState
import dev.vundabar.mobile.feature.reader.shared.ChapterEdgeNestedScroll
import dev.vundabar.mobile.feature.reader.shared.EdgePullLabels
import dev.vundabar.mobile.feature.reader.shared.PullAxis
import dev.vundabar.mobile.feature.reader.shared.PullTarget
import dev.vundabar.mobile.feature.reader.shared.StretchyChapterEdgeOverlay
import dev.vundabar.mobile.feature.reader.shared.rememberChapterEdgePullController
import dev.vundabar.mobile.feature.reader.shared.rememberReducedMotion
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.rememberArtworkUrl
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.ReaderRemoteAction
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey
import java.io.File
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.launch

/**
 * Fixed-page manga/comic viewer: horizontal pager (LTR or RTL) or continuous
 * Webtoon scroll, zoom/pan (double-tap toggles 2×, pinch/drag when zoomed),
 * offline page files when downloaded, and the shared stretchy chapter-edge
 * pull (axis flips to vertical in Webtoon mode).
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

    var webtoon by rememberSaveable { mutableStateOf(false) }
    var rtl by rememberSaveable { mutableStateOf(false) }
    val reducedMotion = rememberReducedMotion()
    val edgeController = rememberChapterEdgePullController(rtl = if (webtoon) false else rtl)
    val pagerState = rememberPagerState(pageCount = { pages.size })
    val listState = rememberLazyListState()
    var currentPage by remember { mutableIntStateOf(0) }

    val tv = LocalIsTelevision.current
    val rootFocus = remember { FocusRequester() }
    var rootFocused by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    val prevAvailable by rememberUpdatedState(state.canPrev)
    val nextAvailable by rememberUpdatedState(state.canNext)
    val prevAction by rememberUpdatedState(onPrevEdge)
    val nextAction by rememberUpdatedState(onNextEdge)
    val reduced by rememberUpdatedState(reducedMotion)

    LaunchedEffect(tv, pages.size) {
        if (tv) {
            delay(150)
            runCatching { rootFocus.requestFocus() }
        }
    }

    // Remote/keyboard paging: in paged mode LEFT/RIGHT turn pages (RTL inverts),
    // at either end the pull chains to the previous/next chapter or work; in
    // Webtoon mode UP/DOWN scroll a viewport. When a control has focus
    // (`rootFocused == false`) keys pass through so D-pad can activate it.
    val onRemoteKey: (KeyEvent) -> Boolean = { event ->
        if (!tv || !rootFocused || event.type != KeyEventType.KeyDown) {
            false
        } else {
            when (TvKeyMapper.readerAction(event.key.toRemoteKey(), scrollMode = webtoon, rtl = rtl)) {
                ReaderRemoteAction.PAGE_NEXT -> {
                    if (currentPage < pages.lastIndex) {
                        scope.launch { pagerState.animateScrollToPage(currentPage + 1) }
                    } else {
                        nextAction()
                    }
                    true
                }
                ReaderRemoteAction.PAGE_PREVIOUS -> {
                    if (currentPage > 0) {
                        scope.launch { pagerState.animateScrollToPage(currentPage - 1) }
                    } else {
                        prevAction()
                    }
                    true
                }
                ReaderRemoteAction.SCROLL_DOWN -> {
                    if (listState.canScrollForward) {
                        scope.launch { listState.animateScrollBy(560f) }
                    } else {
                        nextAction()
                    }
                    true
                }
                ReaderRemoteAction.SCROLL_UP -> {
                    if (listState.canScrollBackward) {
                        scope.launch { listState.animateScrollBy(-560f) }
                    } else {
                        prevAction()
                    }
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
            onCommit = { target ->
                if (target == PullTarget.PREVIOUS) prevAction() else nextAction()
            },
        )
    }

    // Jump when the view model asks (initial resume, chapter/volume change, end-of-work landing).
    LaunchedEffect(state.navigationTick, webtoon) {
        if (pages.isEmpty()) return@LaunchedEffect
        val target = when {
            state.jumpToEnd -> pages.lastIndex
            state.jumpPage != null -> state.jumpPage!!.coerceIn(0, pages.lastIndex)
            else -> 0
        }
        if (webtoon) listState.scrollToItem(target) else pagerState.scrollToPage(target)
        currentPage = target
    }
    LaunchedEffect(webtoon) {
        // Keep the current page when toggling between pager and webtoon.
        if (webtoon) listState.scrollToItem(currentPage.coerceIn(0, pages.lastIndex))
        else pagerState.scrollToPage(currentPage.coerceIn(0, pages.lastIndex))
    }
    LaunchedEffect(webtoon) {
        if (webtoon) {
            snapshotFlow { listState.firstVisibleItemIndex }.distinctUntilChanged().collect { index ->
                currentPage = index
                onPageChanged(index)
            }
        } else {
            snapshotFlow { pagerState.currentPage }.distinctUntilChanged().collect { index ->
                currentPage = index
                onPageChanged(index)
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
            LazyColumn(
                state = listState,
                modifier = Modifier.fillMaxSize().nestedScroll(nestedScroll),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(top = 64.dp, bottom = 88.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                items(pages.size) { index ->
                    val page = pages[index]
                    val filePath = state.pageFiles[page.index]
                    val model: Any? = if (filePath != null) File(filePath) else rememberArtworkUrl(page.url)
                    val ratio = if (page.width != null && page.height != null && page.width > 0 && page.height > 0) {
                        page.width.toFloat() / page.height.toFloat()
                    } else {
                        0.7f
                    }
                    AsyncImage(
                        model = ImageRequest.Builder(androidx.compose.ui.platform.LocalContext.current).data(model).crossfade(false).build(),
                        contentDescription = "Page ${index + 1}",
                        contentScale = ContentScale.FillWidth,
                        modifier = Modifier.fillMaxWidth().aspectRatio(ratio.coerceIn(0.35f, 2.5f)),
                    )
                }
            }
        } else {
            HorizontalPager(
                state = pagerState,
                reverseLayout = rtl,
                modifier = Modifier.fillMaxSize().nestedScroll(nestedScroll),
                verticalAlignment = Alignment.CenterVertically,
            ) { index ->
                val page = pages[index]
                val filePath = state.pageFiles[page.index]
                val model: Any? = if (filePath != null) File(filePath) else rememberArtworkUrl(page.url)
                ZoomablePage(model = model, contentDescription = "Page ${index + 1}")
            }
        }

        StretchyChapterEdgeOverlay(
            controller = edgeController,
            labels = labels,
            modifier = Modifier.fillMaxSize(),
        )

        // Top chrome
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

        // Bottom chrome: reader mode toggles + offline hint.
        Column(
            modifier = Modifier
                .align(Alignment.BottomCenter)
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
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                Surface(shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                    Row(modifier = Modifier.padding(4.dp), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        FilterChip(
                            selected = !webtoon,
                            onClick = { webtoon = false },
                            label = { Text("Paged") },
                        )
                        FilterChip(
                            selected = webtoon,
                            onClick = { webtoon = true },
                            label = { Text("Webtoon") },
                        )
                        FilterChip(
                            selected = rtl,
                            onClick = { rtl = !rtl },
                            enabled = !webtoon,
                            label = { Text("RTL") },
                        )
                    }
                }
            }
        }
    }
}

/**
 * Single fixed page with double-tap zoom toggle and pan/pinch once zoomed.
 * When at 1× the pager keeps horizontal swipes, so page turning never fights
 * the zoom gesture.
 */
@Composable
private fun ZoomablePage(model: Any?, contentDescription: String) {
    val context = androidx.compose.ui.platform.LocalContext.current
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    Box(
        modifier = Modifier
            .fillMaxSize()
            .clip(RoundedCornerShape(0.dp))
            .pointerInput(Unit) {
                detectTapGestures(
                    onDoubleTap = {
                        scale = if (scale > 1f) 1f else 2f
                        offset = Offset.Zero
                    },
                )
            }
            .pointerInput(scale) {
                if (scale > 1f) {
                    detectTransformGestures { _, pan, zoom, _ ->
                        scale = (scale * zoom).coerceIn(1f, 4f)
                        offset = if (scale > 1f) offset + pan else Offset.Zero
                        if (scale <= 1.01f) offset = Offset.Zero
                    }
                }
            }
            .semantics { this.contentDescription = contentDescription },
        contentAlignment = Alignment.Center,
    ) {
        AsyncImage(
            model = ImageRequest.Builder(context).data(model).crossfade(false).build(),
            contentDescription = null,
            contentScale = ContentScale.Fit,
            modifier = Modifier
                .fillMaxSize()
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                    translationX = offset.x
                    translationY = offset.y
                },
        )
    }
}

@Suppress("unused")
@Composable
private fun MangaHint(text: String) {
    Text(text = text, style = MaterialTheme.typography.labelSmall)
}

@Suppress("unused")
@Composable
private fun MangaLoading() {
    LoadingState("Loading pages…")
}
