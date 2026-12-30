package dev.vundabar.mobile.feature.reader.shared

import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.focusable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.tv.ReaderFocusTier
import dev.vundabar.mobile.ui.tv.ReaderScrubberAction
import dev.vundabar.mobile.ui.tv.ReaderSurfaceAction
import dev.vundabar.mobile.ui.tv.RemoteKey
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey
import kotlinx.coroutines.delay

/**
 * Shared floating-HUD tokens for the mobile readers (M3 floating toolbar):
 * 64dp tall full pill (`surfaceContainerHigh`, restrained level-2 tonal + shadow
 * elevation), 48dp touch targets, 12dp viewport/bottom margins and a 480dp cap.
 * Both the manga and novel readers build their bottom HUD from these values so
 * the two transports stay visually and ergonomically identical.
 */
object ReaderHudTokens {
    const val TOUCH_TARGET_DP = 48
    const val PILL_VERTICAL_PADDING_DP = 8

    /** 48dp targets + 8dp top/bottom padding = M3 floating toolbar 64dp height. */
    const val PILL_HEIGHT_DP = TOUCH_TARGET_DP + 2 * PILL_VERTICAL_PADDING_DP

    const val SCREEN_MARGIN_DP = 12
    const val BOTTOM_MARGIN_DP = 12
    const val PILL_MAX_WIDTH_DP = 480
    const val SLOT_SPACING_DP = 2

    /** M3 corner-full: a true pill at any height. */
    val PillShape: Shape = RoundedCornerShape(percent = 50)

    /** M3 elevation level 2 (3dp), restrained: tonal tint + soft shadow so the
     *  pill separates from arbitrary page art without glass/glow effects. */
    val PillElevation: Dp = 3.dp

    val TouchTarget: Dp = TOUCH_TARGET_DP.dp
    val PillMaxWidth: Dp = PILL_MAX_WIDTH_DP.dp
    val ScreenMargin: Dp = SCREEN_MARGIN_DP.dp
    val BottomMargin: Dp = BOTTOM_MARGIN_DP.dp
    val PillVerticalPadding: Dp = PILL_VERTICAL_PADDING_DP.dp
    val SlotSpacing: Dp = SLOT_SPACING_DP.dp
}

/**
 * Centered floating pill container: `surfaceContainerHigh` on `onSurface`, full
 * pill radius, restrained M3 level-2 elevation. Callers size it (e.g.
 * `widthIn(max = 480.dp).fillMaxWidth()`) and lay out the row inside.
 */
@Composable
fun ReaderHudPill(
    modifier: Modifier = Modifier,
    content: @Composable () -> Unit,
) {
    Surface(
        shape = ReaderHudTokens.PillShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
        tonalElevation = ReaderHudTokens.PillElevation,
        shadowElevation = ReaderHudTokens.PillElevation,
        modifier = modifier,
    ) {
        content()
    }
}

/**
 * 48dp HUD icon button. `enabled = false` uses the M3 disabled content alpha
 * (38% of `onSurface`); an optional [tint] overrides the default `onSurface`
 * content color for an active toggle (e.g. translated text shown). On
 * television a 2dp primary ring marks D-pad focus, matching the app's
 * `FocusableSurface` ring.
 */
@Composable
fun ReaderHudIconButton(
    icon: ImageVector,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    tint: Color? = null,
) {
    IconButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier
            .size(ReaderHudTokens.TouchTarget)
            .focusHighlight(CircleShape),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tint ?: LocalContentColor.current,
        )
    }
}

/**
 * Bottom-anchored floating HUD column: safe-area (`navigationBarsPadding()`) +
 * 12dp side/bottom margins, centered children with [spacing]. Used for the
 * manga pill (+ optional offline notice) and the novel pill.
 */
@Composable
fun ReaderHudBottomBar(
    modifier: Modifier = Modifier,
    spacing: Dp = 8.dp,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .padding(horizontal = ReaderHudTokens.ScreenMargin)
            .padding(bottom = ReaderHudTokens.BottomMargin),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(spacing),
        content = content,
    )
}

/** Deterministic D-pad focus targets spanning every vertical tier of the reader HUD. */
class ReaderFocusRefs {
    val topBack = FocusRequester()
    val scrubber = FocusRequester()
    val bottomDefault = FocusRequester()

    fun requesterFor(tier: ReaderFocusTier): FocusRequester = when (tier) {
        ReaderFocusTier.TOP_BAR -> topBack
        ReaderFocusTier.SCRUBBER -> scrubber
        ReaderFocusTier.BOTTOM_ACTIONS -> bottomDefault
    }
}

/** Move D-pad focus into the requested reader HUD tier after it enters composition. */
suspend fun requestReaderHudFocus(
    focusRefs: ReaderFocusRefs,
    tier: ReaderFocusTier,
    rootFocus: FocusRequester,
) {
    delay(80)
    val candidates = listOf(
        focusRefs.requesterFor(tier),
        focusRefs.scrubber,
        focusRefs.bottomDefault,
        focusRefs.topBack,
        rootFocus,
    )
    for (target in candidates) {
        if (runCatching { target.requestFocus() }.isSuccess) return
    }
}

/**
 * Shared root-level D-pad handler for both Manga and Novel readers:
 * - Retracted HUD: CENTER extends menus; directional keys turn pages or scroll.
 * - Extended HUD with root focus: CENTER retracts menus; directional keys enter HUD.
 * - Extended HUD with a control focused: keys fall through to the control.
 * - BACK always falls through to `BackHandler` (sheet → dismiss HUD → exit).
 */
fun handleReaderRemoteKey(
    event: KeyEvent,
    tv: Boolean,
    sheetOpen: Boolean,
    hudVisible: Boolean,
    rootFocused: Boolean,
    scrollMode: Boolean,
    rtl: Boolean,
    defaultHudTier: ReaderFocusTier,
    onRevealHud: (ReaderFocusTier) -> Unit,
    onDismissHud: () -> Unit,
    onFocusTier: (ReaderFocusTier) -> Unit,
    onPrev: () -> Unit,
    onNext: () -> Unit,
): Boolean {
    if (!tv || sheetOpen || event.type != KeyEventType.KeyDown) return false
    val remote = event.key.toRemoteKey() ?: return false
    if (remote == RemoteKey.BACK) return false
    if (!hudVisible) {
        return when (TvKeyMapper.readerSurfaceAction(remote, hudVisible = false, scrollMode = scrollMode, rtl = rtl)) {
            ReaderSurfaceAction.TOGGLE_HUD -> { onRevealHud(defaultHudTier); true }
            ReaderSurfaceAction.PAGE_PREVIOUS, ReaderSurfaceAction.SCROLL_UP -> { onPrev(); true }
            ReaderSurfaceAction.PAGE_NEXT, ReaderSurfaceAction.SCROLL_DOWN -> { onNext(); true }
            ReaderSurfaceAction.DISMISS_HUD, null -> false
        }
    }
    if (!rootFocused) return false
    return when (remote) {
        RemoteKey.CENTER -> { onDismissHud(); true }
        RemoteKey.UP -> { onFocusTier(ReaderFocusTier.TOP_BAR); true }
        RemoteKey.DOWN, RemoteKey.LEFT, RemoteKey.RIGHT -> { onFocusTier(defaultHudTier); true }
        RemoteKey.BACK -> false
    }
}

/** Retract the reader HUD when pressing DOWN from the lowest action tier. */
fun Modifier.dismissReaderHudOnDown(onDismissHud: () -> Unit): Modifier = onPreviewKeyEvent { event ->
    if (
        event.type == KeyEventType.KeyDown &&
        TvKeyMapper.shouldDismissReaderHudOnKey(ReaderFocusTier.BOTTOM_ACTIONS, event.key.toRemoteKey())
    ) {
        onDismissHud()
        true
    } else {
        false
    }
}

/**
 * Shared top-bar Back button with a deterministic TV focus target and focus ring.
 * UP/LEFT/RIGHT stay pinned on Back; DOWN jumps straight to [downTarget].
 */
@Composable
fun ReaderTopBackButton(
    onBack: () -> Unit,
    focusRequester: FocusRequester,
    downTarget: FocusRequester,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = CircleShape,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
        modifier = modifier,
    ) {
        IconButton(
            onClick = onBack,
            modifier = Modifier
                .size(ReaderHudTokens.TouchTarget)
                .focusRequester(focusRequester)
                .focusProperties {
                    up = FocusRequester.Cancel
                    left = FocusRequester.Cancel
                    right = FocusRequester.Cancel
                    down = downTarget
                }
                .focusHighlight(CircleShape),
        ) {
            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
        }
    }
}

/**
 * Dedicated TV scrubber pill placed directly above the reader action pill so
 * LEFT/RIGHT step one page/block (mirroring RTL manga) without ever trapping
 * horizontal navigation between buttons. CENTER retracts the HUD back to
 * reading controls. Matches `PlayerTimelineScrubber`'s single-node Canvas
 * focus model so no inner Slider child steals focus.
 */
@Composable
fun ReaderTvScrubber(
    currentIndex: Int,
    itemCount: Int,
    rtl: Boolean,
    contentDescription: String,
    focusRequester: FocusRequester,
    upTarget: FocusRequester,
    downTarget: FocusRequester,
    onScrub: (Int) -> Unit,
    onDismissHud: () -> Unit,
    modifier: Modifier = Modifier,
    maxWidth: Dp = ReaderHudTokens.PillMaxWidth,
) {
    if (itemCount <= 1) return
    val maxIndex = itemCount - 1
    var focused by remember { mutableStateOf(false) }
    var dragging by remember { mutableStateOf(false) }
    val active = focused || dragging
    val trackHeight by animateDpAsState(targetValue = if (active) 6.dp else 4.dp, label = "readerScrubberTrack")
    val thumbRadius by animateDpAsState(targetValue = if (active) 9.dp else 7.dp, label = "readerScrubberThumb")
    val activeColor = MaterialTheme.colorScheme.primary
    val inactiveColor = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.35f)
    val clamped = currentIndex.coerceIn(0, maxIndex)
    val fraction = clamped.toFloat() / maxIndex.toFloat()

    fun indexFromX(x: Float, width: Float): Int {
        val raw = (x / width.coerceAtLeast(1f)).coerceIn(0f, 1f)
        val logical = if (rtl) 1f - raw else raw
        return (logical * maxIndex).toInt().coerceIn(0, maxIndex)
    }

    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        contentColor = MaterialTheme.colorScheme.onSurface,
        tonalElevation = ReaderHudTokens.PillElevation,
        shadowElevation = ReaderHudTokens.PillElevation,
        modifier = modifier
            .widthIn(max = maxWidth)
            .fillMaxWidth()
            .focusRequester(focusRequester)
            .focusProperties {
                up = upTarget
                down = downTarget
            }
            .onPreviewKeyEvent { event ->
                if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                val action = TvKeyMapper.readerScrubberAction(event.key.toRemoteKey(), rtl = rtl)
                    ?: return@onPreviewKeyEvent false
                when (action) {
                    ReaderScrubberAction.STEP_PREV, ReaderScrubberAction.STEP_NEXT -> {
                        val next = TvKeyMapper.readerScrubTarget(clamped, itemCount, action)
                        if (next != clamped) onScrub(next)
                        true
                    }
                    ReaderScrubberAction.DISMISS_HUD -> {
                        onDismissHud()
                        true
                    }
                }
            }
            .onFocusChanged { focused = it.isFocused }
            .focusHighlight(shape = RoundedCornerShape(16.dp), matchDescendants = false)
            .focusable()
            .semantics {
                this.contentDescription = contentDescription
                progressBarRangeInfo = ProgressBarRangeInfo(clamped.toFloat(), 0f..maxIndex.toFloat())
            },
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(36.dp)
                .pointerInput(rtl, maxIndex) {
                    detectTapGestures { offset ->
                        onScrub(indexFromX(offset.x, size.width.toFloat()))
                    }
                }
                .pointerInput(rtl, maxIndex) {
                    detectHorizontalDragGestures(
                        onDragStart = { offset ->
                            dragging = true
                            onScrub(indexFromX(offset.x, size.width.toFloat()))
                        },
                        onDragEnd = { dragging = false },
                        onDragCancel = { dragging = false },
                        onHorizontalDrag = { change, _ ->
                            change.consume()
                            onScrub(indexFromX(change.position.x, size.width.toFloat()))
                        },
                    )
                }
                .padding(horizontal = 16.dp),
            contentAlignment = Alignment.Center,
        ) {
            Canvas(modifier = Modifier.fillMaxWidth().height(20.dp)) {
                val hPx = trackHeight.toPx()
                val y = (size.height - hPx) / 2f
                val corner = CornerRadius(hPx / 2f, hPx / 2f)
                drawRoundRect(
                    color = inactiveColor,
                    topLeft = Offset(0f, y),
                    size = Size(size.width, hPx),
                    cornerRadius = corner,
                )
                val fillW = size.width * fraction
                if (fillW > 0f) {
                    drawRoundRect(
                        color = activeColor,
                        topLeft = Offset(if (rtl) size.width - fillW else 0f, y),
                        size = Size(fillW, hPx),
                        cornerRadius = corner,
                    )
                }
                val rawThumbX = if (rtl) size.width - fillW else fillW
                val r = thumbRadius.toPx()
                val thumbX = rawThumbX.coerceIn(r, (size.width - r).coerceAtLeast(r))
                drawCircle(
                    color = activeColor,
                    radius = r,
                    center = Offset(thumbX, size.height / 2f),
                )
            }
        }
    }
}
