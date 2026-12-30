package dev.vundabar.mobile.feature.reader.manga

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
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
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import coil3.SingletonImageLoader
import coil3.compose.AsyncImage
import coil3.request.ImageRequest
import coil3.request.crossfade
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.dto.ReadPageEntry
import dev.vundabar.mobile.ui.components.rememberArtworkUrl
import java.io.File

/**
 * Zero-gap continuous vertical Webtoon strip with multi-page ahead Coil
 * prefetch, double-tap/pinch zoom (`1×–3×`), and stretchy chapter-edge pull.
 * [contentBottomPadding] reserves the floating-HUD band at the end of the list
 * so the final strip can scroll clear of the pill instead of sitting under it.
 */
@Composable
fun MangaWebtoonViewer(
    pages: List<ReadPageEntry>,
    pageFiles: Map<Long, String>,
    baseUrl: String,
    listState: LazyListState,
    nestedScroll: NestedScrollConnection,
    onToggleChrome: () -> Unit,
    contentBottomPadding: Dp = 24.dp,
    disableFocus: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    var scale by remember { mutableFloatStateOf(1f) }
    var offset by remember { mutableStateOf(Offset.Zero) }
    var viewport by remember { mutableStateOf(IntSize.Zero) }

    // Prefetch 3 upcoming strips into Coil cache for seamless continuous scrolling.
    LaunchedEffect(listState.firstVisibleItemIndex, pages.size, baseUrl) {
        val loader = SingletonImageLoader.get(context)
        val start = listState.firstVisibleItemIndex + 1
        for (idx in start..(start + 3)) {
            val page = pages.getOrNull(idx) ?: continue
            val data: Any = pageFiles[page.index]?.let(::File)
                ?: ServerOrigin.resolve(baseUrl, page.url)
            loader.enqueue(ImageRequest.Builder(context).data(data).build())
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .clipToBounds()
            .onSizeChanged { viewport = it }
            .pointerInput(viewport) {
                detectTapGestures(
                    onTap = { onToggleChrome() },
                    onDoubleTap = {
                        if (scale > 1.05f) {
                            scale = 1f
                            offset = Offset.Zero
                        } else {
                            scale = 2.0f
                            offset = Offset.Zero
                        }
                    },
                )
            }
            .pointerInput(scale > 1.02f, viewport) {
                if (scale > 1.02f) {
                    detectTransformGestures { _, pan, zoom, _ ->
                        val nextScale = (scale * zoom).coerceIn(1f, 3f)
                        val (cx, cy) = MangaPageLayout.clampPanOffset(
                            offset.x + pan.x,
                            offset.y + pan.y,
                            nextScale,
                            viewport.width.toFloat(),
                            viewport.height.toFloat(),
                        )
                        scale = nextScale
                        offset = Offset(cx, cy)
                    }
                }
            },
    ) {
        LazyColumn(
            state = listState,
            userScrollEnabled = scale <= 1.02f,
            modifier = Modifier
                .fillMaxSize()
                .then(if (disableFocus) Modifier.focusProperties { canFocus = false } else Modifier)
                .nestedScroll(nestedScroll)
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                    translationX = offset.x
                    translationY = offset.y
                },
            contentPadding = PaddingValues(top = 0.dp, bottom = contentBottomPadding),
            verticalArrangement = Arrangement.spacedBy(0.dp),
        ) {
            items(pages.size, key = { idx -> pages[idx].index }) { index ->
                val page = pages[index]
                val model: Any? = pageFiles[page.index]?.let(::File) ?: rememberArtworkUrl(page.url)
                val ratio = if (page.width != null && page.height != null && page.width > 0 && page.height > 0) {
                    page.width.toFloat() / page.height.toFloat()
                } else {
                    0.7f
                }
                AsyncImage(
                    model = ImageRequest.Builder(context).data(model).crossfade(false).build(),
                    contentDescription = "Page ${index + 1}",
                    contentScale = ContentScale.FillWidth,
                    modifier = Modifier.fillMaxWidth().aspectRatio(ratio.coerceIn(0.25f, 2.8f)),
                )
            }
        }
    }
}
