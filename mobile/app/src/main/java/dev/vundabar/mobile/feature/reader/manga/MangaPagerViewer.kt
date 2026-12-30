package dev.vundabar.mobile.feature.reader.manga

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntSize
import coil3.SingletonImageLoader
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.dto.ReadPageEntry
import dev.vundabar.mobile.ui.components.rememberArtworkUrl
import java.io.File

/**
 * Fixed-page Manga/Comic pager supporting 1-page and tablet 2-page spreads,
 * LTR/RTL flow, focal double-tap & pinch zoom (`1×–4×`), clamped pan,
 * configurable tap zones, and adjacent-page Coil prefetch.
 */
@Composable
fun MangaPagerViewer(
    pages: List<ReadPageEntry>,
    slots: List<MangaSpreadSlot>,
    pageFiles: Map<Long, String>,
    baseUrl: String,
    pagerState: PagerState,
    rtl: Boolean,
    tapZoneScheme: MangaTapZoneScheme,
    nestedScroll: NestedScrollConnection,
    onTapPrev: () -> Unit,
    onTapNext: () -> Unit,
    onToggleChrome: () -> Unit,
    disableFocus: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    var activeZoomed by remember { mutableStateOf(false) }

    // Prefetch 2 slots ahead and 1 behind into Coil's memory/disk cache.
    LaunchedEffect(pagerState.currentPage, slots, baseUrl) {
        val loader = SingletonImageLoader.get(context)
        val targets = listOf(pagerState.currentPage + 1, pagerState.currentPage + 2, pagerState.currentPage - 1)
        for (slotIdx in targets) {
            val slot = slots.getOrNull(slotIdx) ?: continue
            for (pageIdx in slot.pageIndices) {
                val page = pages.getOrNull(pageIdx) ?: continue
                val data: Any = pageFiles[page.index]?.let(::File)
                    ?: ServerOrigin.resolve(baseUrl, page.url)
                loader.enqueue(ImageRequest.Builder(context).data(data).build())
            }
        }
    }

    HorizontalPager(
        state = pagerState,
        reverseLayout = rtl,
        userScrollEnabled = !activeZoomed,
        beyondViewportPageCount = 1,
        modifier = modifier
            .fillMaxSize()
            .then(if (disableFocus) Modifier.focusProperties { canFocus = false } else Modifier)
            .nestedScroll(nestedScroll),
        verticalAlignment = Alignment.CenterVertically,
    ) { slotIndex ->
        val slot = slots.getOrNull(slotIndex) ?: return@HorizontalPager
        val ordered = remember(slot, rtl) { MangaPageLayout.displayOrderForSlot(slot, rtl) }
        val isCurrent = pagerState.currentPage == slotIndex
        ZoomableSpreadSlot(
            pageIndices = ordered,
            pages = pages,
            pageFiles = pageFiles,
            rtl = rtl,
            tapZoneScheme = tapZoneScheme,
            isCurrentSlot = isCurrent,
            onZoomActiveChanged = { zoomed -> if (isCurrent) activeZoomed = zoomed },
            onTapPrev = onTapPrev,
            onTapNext = onTapNext,
            onToggleChrome = onToggleChrome,
        )
    }
}

@Composable
private fun ZoomableSpreadSlot(
    pageIndices: List<Int>,
    pages: List<ReadPageEntry>,
    pageFiles: Map<Long, String>,
    rtl: Boolean,
    tapZoneScheme: MangaTapZoneScheme,
    isCurrentSlot: Boolean,
    onZoomActiveChanged: (Boolean) -> Unit,
    onTapPrev: () -> Unit,
    onTapNext: () -> Unit,
    onToggleChrome: () -> Unit,
) {
    val context = LocalContext.current
    var scale by remember(pageIndices) { mutableFloatStateOf(1f) }
    var offset by remember(pageIndices) { mutableStateOf(Offset.Zero) }
    var viewport by remember { mutableStateOf(IntSize.Zero) }

    LaunchedEffect(isCurrentSlot) {
        if (!isCurrentSlot && scale != 1f) {
            scale = 1f
            offset = Offset.Zero
        }
        if (isCurrentSlot) {
            onZoomActiveChanged(scale > 1.02f)
        }
    }

    LaunchedEffect(scale) {
        if (isCurrentSlot) {
            onZoomActiveChanged(scale > 1.02f)
        }
    }

    val description = if (pageIndices.size > 1) {
        "Pages ${pageIndices.min() + 1}–${pageIndices.max() + 1}"
    } else {
        "Page ${(pageIndices.firstOrNull() ?: 0) + 1}"
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .clipToBounds()
            .onSizeChanged { viewport = it }
            .pointerInput(pageIndices, tapZoneScheme, rtl, viewport) {
                detectTapGestures(
                    onTap = { tapOffset ->
                        if (scale > 1.05f) {
                            onToggleChrome()
                            return@detectTapGestures
                        }
                        val w = viewport.width.coerceAtLeast(1).toFloat()
                        val h = viewport.height.coerceAtLeast(1).toFloat()
                        when (MangaPageLayout.resolveTapAction(tapOffset.x / w, tapOffset.y / h, tapZoneScheme, rtl)) {
                            MangaTapAction.PREV -> onTapPrev()
                            MangaTapAction.NEXT -> onTapNext()
                            MangaTapAction.TOGGLE_CHROME -> onToggleChrome()
                        }
                    },
                    onDoubleTap = { tapOffset ->
                        if (scale > 1.05f) {
                            scale = 1f
                            offset = Offset.Zero
                        } else {
                            val nextScale = 2.25f
                            val cx = viewport.width / 2f
                            val cy = viewport.height / 2f
                            val rawX = (cx - tapOffset.x) * (nextScale - 1f)
                            val rawY = (cy - tapOffset.y) * (nextScale - 1f)
                            val (clampedX, clampedY) = MangaPageLayout.clampPanOffset(
                                rawX,
                                rawY,
                                nextScale,
                                viewport.width.toFloat(),
                                viewport.height.toFloat(),
                            )
                            scale = nextScale
                            offset = Offset(clampedX, clampedY)
                        }
                    },
                )
            }
            .pointerInput(pageIndices, scale > 1.02f, viewport) {
                if (scale > 1.02f) {
                    detectTransformGestures { _, pan, zoom, _ ->
                        val nextScale = (scale * zoom).coerceIn(1f, 4f)
                        val (clampedX, clampedY) = MangaPageLayout.clampPanOffset(
                            offset.x + pan.x,
                            offset.y + pan.y,
                            nextScale,
                            viewport.width.toFloat(),
                            viewport.height.toFloat(),
                        )
                        scale = nextScale
                        offset = Offset(clampedX, clampedY)
                    }
                }
            }
            .semantics { contentDescription = description },
        contentAlignment = Alignment.Center,
    ) {
        val graphicsMod = Modifier
            .fillMaxSize()
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
                translationX = offset.x
                translationY = offset.y
            }

        if (pageIndices.size == 1) {
            val page = pages[pageIndices[0]]
            val model: Any? = pageFiles[page.index]?.let(::File) ?: rememberArtworkUrl(page.url)
            AsyncImage(
                model = ImageRequest.Builder(context).data(model).crossfade(false).build(),
                contentDescription = null,
                contentScale = ContentScale.Fit,
                modifier = graphicsMod,
            )
        } else {
            Row(modifier = graphicsMod, verticalAlignment = Alignment.CenterVertically) {
                pageIndices.forEachIndexed { idx, pageIdx ->
                    val page = pages[pageIdx]
                    val model: Any? = pageFiles[page.index]?.let(::File) ?: rememberArtworkUrl(page.url)
                    val align = if (idx == 0) Alignment.CenterEnd else Alignment.CenterStart
                    AsyncImage(
                        model = ImageRequest.Builder(context).data(model).crossfade(false).build(),
                        contentDescription = null,
                        contentScale = ContentScale.Fit,
                        alignment = align,
                        modifier = Modifier.weight(1f).fillMaxHeight(),
                    )
                }
            }
        }
    }
}
