package dev.vundabar.mobile.feature.reader.shared

import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.Velocity
import androidx.compose.ui.unit.dp

/**
 * Compose-observable controller wrapping the pure [ChapterEdgePullState].
 * Only the lightweight overlay reads [snapshot], so drags invalidate the
 * overlay scope rather than the whole reader.
 */
@Stable
class ChapterEdgePullController(
    thresholdPx: Float,
    maxOffsetPx: Float,
    rtl: Boolean = false,
) {
    private val state = ChapterEdgePullState.withPx(thresholdPx, maxOffsetPx, rtl)

    var snapshot by mutableStateOf(state.snapshot)
        private set

    val rtl: Boolean get() = state.rtl
    val isActive: Boolean get() = snapshot.isActive
    val isArmed: Boolean get() = snapshot.isArmed

    /** Update reading direction; recomputes an in-flight target when it changes. */
    fun setRtl(value: Boolean) {
        if (state.rtl == value) return
        state.rtl = value
        snapshot = state.snapshot
    }

    /** Feed an outward/inward drag delta from the active edge. */
    fun drag(
        edge: PullEdge,
        deltaPx: Float,
        previousAvailable: Boolean,
        nextAvailable: Boolean,
        reducedMotion: Boolean,
    ): Boolean {
        val consumed = state.onDrag(
            edge = edge,
            deltaPx = deltaPx,
            rtl = state.rtl,
            previousAvailable = previousAvailable,
            nextAvailable = nextAvailable,
            reducedMotion = reducedMotion,
        )
        snapshot = state.snapshot
        return consumed
    }

    /** Resolve the gesture; returns the committed target when armed. */
    fun release(): PullTarget? {
        val target = state.onRelease()
        snapshot = state.snapshot
        return target
    }

    fun cancel() {
        state.onCancel()
        snapshot = state.snapshot
    }

    fun finishSettle() {
        state.finishSettle()
        snapshot = state.snapshot
    }

    fun reset() {
        state.reset()
        snapshot = state.snapshot
    }

    /** Current physical edge being pulled, if any. */
    val edge: PullEdge? get() = snapshot.edge
}

@Composable
fun rememberChapterEdgePullController(
    rtl: Boolean,
    threshold: Dp = 96.dp,
    maxOffset: Dp = 72.dp,
): ChapterEdgePullController {
    val density = LocalDensity.current
    val thresholdPx = with(density) { threshold.toPx() }
    val maxOffsetPx = with(density) { maxOffset.toPx() }
    val controller = remember(thresholdPx, maxOffsetPx) {
        ChapterEdgePullController(thresholdPx = thresholdPx, maxOffsetPx = maxOffsetPx, rtl = rtl)
    }
    controller.setRtl(rtl)
    return controller
}

/**
 * Nested-scroll bridge that turns unconsumed boundary drags into chapter pulls
 * and consumes the delta so the underlying pager/list never rubber-bands.
 *
 * Works for both axes: horizontal pagers pass [PullAxis.HORIZONTAL]; scroll
 * mode novel readers and webtoon manga viewers pass [PullAxis.VERTICAL].
 */
class ChapterEdgeNestedScroll(
    private val controller: ChapterEdgePullController,
    private val axis: PullAxis,
    private val previousAvailable: () -> Boolean,
    private val nextAvailable: () -> Boolean,
    private val reducedMotion: () -> Boolean,
    private val onCommit: (PullTarget) -> Unit,
) : NestedScrollConnection {

    override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
        val delta = axisDelta(available)
        if (delta == 0f) return Offset.Zero
        val snapshot = controller.snapshot
        if (!snapshot.isActive) return Offset.Zero
        // While a pull is in flight, the pager/list must not scroll.
        if (snapshot.isSettling || snapshot.phase == PullPhase.COMMITTING) {
            return axisOffset(delta)
        }
        val edge = snapshot.edge
        if (edge != null) {
            controller.drag(edge, delta, previousAvailable(), nextAvailable(), reducedMotion())
            return axisOffset(delta)
        }
        return Offset.Zero
    }

    override fun onPostScroll(consumed: Offset, available: Offset, source: NestedScrollSource): Offset {
        val delta = axisDelta(available)
        if (delta == 0f) return Offset.Zero
        val snapshot = controller.snapshot
        if (snapshot.isActive) {
            if (snapshot.isSettling) return axisOffset(delta)
            val edge = snapshot.edge ?: edgeForAvailableDelta(axis, available.x, available.y) ?: return Offset.Zero
            controller.drag(edge, delta, previousAvailable(), nextAvailable(), reducedMotion())
            return axisOffset(delta)
        }
        val edge = edgeForAvailableDelta(axis, available.x, available.y) ?: return Offset.Zero
        controller.drag(edge, delta, previousAvailable(), nextAvailable(), reducedMotion())
        return if (controller.isActive) axisOffset(delta) else Offset.Zero
    }

    override suspend fun onPreFling(available: Velocity): Velocity {
        if (!controller.isActive) return Velocity.Zero
        val target = controller.release()
        if (target != null) onCommit(target)
        return if (axis == PullAxis.HORIZONTAL) Velocity(available.x, 0f) else Velocity(0f, available.y)
    }

    override suspend fun onPostFling(consumed: Velocity, available: Velocity): Velocity {
        if (!controller.isActive) return Velocity.Zero
        return if (axis == PullAxis.HORIZONTAL) Velocity(available.x, 0f) else Velocity(0f, available.y)
    }

    private fun axisDelta(offset: Offset): Float = when (axis) {
        PullAxis.HORIZONTAL -> offset.x
        PullAxis.VERTICAL -> offset.y
    }

    private fun axisOffset(delta: Float): Offset = when (axis) {
        PullAxis.HORIZONTAL -> Offset(delta, 0f)
        PullAxis.VERTICAL -> Offset(0f, delta)
    }
}
