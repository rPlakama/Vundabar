package dev.vundabar.mobile.ui.components

import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Visual palette for [MediaScrubber]. */
data class MediaScrubberColors(
    val active: Color,
    val inactive: Color,
    val buffered: Color = Color.White.copy(alpha = 0.48f),
    val tick: Color = Color.Black.copy(alpha = 0.65f),
)

/**
 * Single-node Canvas scrubber shared by the video player and reader HUDs so
 * touch drag/tap, TV D-pad focus, RTL mirroring, buffered tracks, and chapter
 * ticks all follow one implementation without inner Slider focus traps.
 */
@Composable
fun MediaScrubber(
    fraction: Float,
    contentDescription: String,
    focusRequester: FocusRequester,
    upTarget: FocusRequester,
    downTarget: FocusRequester,
    colors: MediaScrubberColors,
    onRemoteKey: (KeyEvent) -> Boolean,
    onScrubFraction: (Float) -> Unit,
    modifier: Modifier = Modifier,
    bufferedFraction: Float = 0f,
    chapterTicks: List<Float> = emptyList(),
    rtl: Boolean = false,
    height: Dp = 48.dp,
    horizontalPadding: Dp = 8.dp,
    focusShape: Shape = RoundedCornerShape(12.dp),
    range: ClosedFloatingPointRange<Float> = 0f..1f,
    semanticValue: Float = fraction.coerceIn(0f, 1f),
    onScrubFinish: () -> Unit = {},
) {
    var dragging by remember { mutableStateOf(false) }
    var focused by remember { mutableStateOf(false) }
    val active = dragging || focused
    val trackHeight by animateDpAsState(targetValue = if (active) 6.dp else 4.dp, label = "mediaScrubberTrack")
    val thumbRadius by animateDpAsState(targetValue = if (active) 9.dp else 7.dp, label = "mediaScrubberThumb")
    val clamped = fraction.coerceIn(0f, 1f)
    val clampedBuf = bufferedFraction.coerceIn(clamped, 1f)
    val latestOnScrub by rememberUpdatedState(onScrubFraction)
    val latestOnFinish by rememberUpdatedState(onScrubFinish)

    fun logicalFractionFromX(x: Float, width: Float): Float {
        val raw = (x / width.coerceAtLeast(1f)).coerceIn(0f, 1f)
        return if (rtl) 1f - raw else raw
    }

    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(height)
            .focusRequester(focusRequester)
            .focusProperties {
                up = upTarget
                down = downTarget
            }
            .onPreviewKeyEvent(onRemoteKey)
            .onFocusChanged { focused = it.isFocused }
            .focusHighlight(shape = focusShape, matchDescendants = false)
            .focusable()
            .semantics {
                this.contentDescription = contentDescription
                progressBarRangeInfo = ProgressBarRangeInfo(semanticValue, range)
            }
            .pointerInput(rtl) {
                detectTapGestures { offset ->
                    latestOnScrub(logicalFractionFromX(offset.x, size.width.toFloat()))
                    latestOnFinish()
                }
            }
            .pointerInput(rtl) {
                detectHorizontalDragGestures(
                    onDragStart = { offset ->
                        dragging = true
                        latestOnScrub(logicalFractionFromX(offset.x, size.width.toFloat()))
                    },
                    onDragEnd = {
                        dragging = false
                        latestOnFinish()
                    },
                    onDragCancel = {
                        dragging = false
                        latestOnFinish()
                    },
                    onHorizontalDrag = { change, _ ->
                        change.consume()
                        latestOnScrub(logicalFractionFromX(change.position.x, size.width.toFloat()))
                    },
                )
            }
            .padding(horizontal = horizontalPadding),
        contentAlignment = Alignment.Center,
    ) {
        Canvas(modifier = Modifier.fillMaxWidth().height(20.dp)) {
            val hPx = trackHeight.toPx()
            val y = (size.height - hPx) / 2f
            val corner = CornerRadius(hPx / 2f, hPx / 2f)

            drawRoundRect(
                color = colors.inactive,
                topLeft = Offset(0f, y),
                size = Size(size.width, hPx),
                cornerRadius = corner,
            )
            if (bufferedFraction > 0f && clampedBuf > 0f) {
                val bufW = size.width * clampedBuf
                drawRoundRect(
                    color = colors.buffered,
                    topLeft = Offset(if (rtl) size.width - bufW else 0f, y),
                    size = Size(bufW, hPx),
                    cornerRadius = corner,
                )
            }
            val fillW = size.width * clamped
            if (fillW > 0f) {
                drawRoundRect(
                    color = colors.active,
                    topLeft = Offset(if (rtl) size.width - fillW else 0f, y),
                    size = Size(fillW, hPx),
                    cornerRadius = corner,
                )
            }
            chapterTicks.forEach { tick ->
                val x = size.width * (if (rtl) 1f - tick else tick)
                drawRect(
                    color = colors.tick,
                    topLeft = Offset(x - 1.dp.toPx(), y),
                    size = Size(2.dp.toPx(), hPx),
                )
            }
            val rawThumbX = if (rtl) size.width - fillW else fillW
            val r = thumbRadius.toPx()
            val thumbX = rawThumbX.coerceIn(r, (size.width - r).coerceAtLeast(r))
            drawCircle(
                color = colors.active,
                radius = r,
                center = Offset(thumbX, size.height / 2f),
            )
        }
    }
}
