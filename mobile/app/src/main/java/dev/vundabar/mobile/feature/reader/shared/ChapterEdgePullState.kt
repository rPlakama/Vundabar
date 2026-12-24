package dev.vundabar.mobile.feature.reader.shared

import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min

/**
 * Physical screen edge from which the stretchy chapter pull phases in.
 *
 * `START`/`END` are physical left/right edges (horizontal pull); `TOP`/`BOTTOM`
 * are the vertical edges used by scroll-mode novel and webtoon readers.
 */
enum class PullEdge(val axis: PullAxis) {
    START(PullAxis.HORIZONTAL),
    END(PullAxis.HORIZONTAL),
    TOP(PullAxis.VERTICAL),
    BOTTOM(PullAxis.VERTICAL),
}

enum class PullAxis { HORIZONTAL, VERTICAL }

/** Logical chapter destination encoded by an edge pull. */
enum class PullTarget { PREVIOUS, NEXT }

/** Pull gesture phases; the pure engine is the single source of truth. */
enum class PullPhase { IDLE, PULLING, ARMED, COMMITTING, CANCELLING }

/**
 * Tuning constants for the shared edge-pull feel. Values follow the Web
 * `reader_edge_pull.js` behavioural contract: 12% deadzone, rubber-band
 * translation, commit at full threshold (1.0), hysteresis 0.85 once armed,
 * and a muted, capped resistance on boundaries with no adjacent chapter.
 */
data class ChapterEdgePullConfig(
    val thresholdPx: Float = 96f,
    val maxOffsetPx: Float = 72f,
    val deadzone: Float = 0.12f,
    val armThreshold: Float = 1.0f,
    val disarmHysteresis: Float = 0.85f,
    val mutedMaxProgress: Float = 0.62f,
    val mutedResistance: Float = 2.4f,
    val maxProgress: Float = 1.35f,
    val mutedOffsetFactor: Float = 0.45f,
)

/**
 * Immutable snapshot of the edge-pull state machine.
 *
 * [progress] is `outwardPx / thresholdPx` clamped to the active cap. The
 * visual offset is rubber-banded (`maxOffset * (1 - e^(-raw / stiffness))`)
 * and suppressed entirely while reduced motion is requested.
 */
data class ChapterEdgePullSnapshot(
    val phase: PullPhase = PullPhase.IDLE,
    val edge: PullEdge? = null,
    val target: PullTarget? = null,
    /** True when the boundary has no adjacent chapter/work (muted pill, never arms). */
    val muted: Boolean = false,
    val rawPx: Float = 0f,
    val progress: Float = 0f,
    val offsetPx: Float = 0f,
    val reducedMotion: Boolean = false,
    val armedTickCount: Int = 0,
    val commitTickCount: Int = 0,
) {
    val isActive: Boolean
        get() = phase != PullPhase.IDLE && edge != null

    val isArmed: Boolean
        get() = phase == PullPhase.ARMED && target != null && !muted

    val isSettling: Boolean
        get() = phase == PullPhase.COMMITTING || phase == PullPhase.CANCELLING

    /** Normalized 0..1 reveal after the 12% deadzone (drives pill opacity/scale). */
    val visualProgress: Float
        get() {
            val span = (1f - DEADZONE) - DEADZONE
            if (span <= 0f) return progress.coerceIn(0f, 1f)
            return ((progress - DEADZONE) / span).coerceIn(0f, 1f)
        }

    /** Label reveal curve past ~48% pull so the pill begins icon-first. */
    val labelProgress: Float
        get() = ((progress - LABEL_REVEAL_START) / (LABEL_REVEAL_END - LABEL_REVEAL_START)).coerceIn(0f, 1f)

    /** Elastic stretch along the pull axis: elongates while charging, relaxes at the armed detent. */
    val stretchFactor: Float
        get() = when {
            muted -> 1f + min(progress, MUTED_CAP_FLOOR) * 0.14f
            isArmed -> 1.06f + ((progress - 1f).coerceAtLeast(0f) * 0.16f)
            else -> 1f + progress.coerceIn(0f, 1f) * 0.34f
        }

    companion object {
        const val DEADZONE: Float = 0.12f
        const val LABEL_REVEAL_START: Float = 0.48f
        const val LABEL_REVEAL_END: Float = 0.78f
        const val MUTED_CAP_FLOOR: Float = 1f
    }
}

/** Pure mapping helpers shared by the engine and the Compose overlay. */

/**
 * Which logical chapter [targetForEdge] an outward pull on [edge] requests.
 *
 * LTR: pulling right at the left (START) edge goes to the previous chapter;
 * pulling left at the right (END) edge goes to the next chapter.
 * RTL inverts START/END (the start side is on the right in right-to-left
 * reading); vertical TOP/BOTTOM edges are direction-independent.
 */
fun targetForEdge(edge: PullEdge, rtl: Boolean): PullTarget = when (edge) {
    PullEdge.START -> if (rtl) PullTarget.NEXT else PullTarget.PREVIOUS
    PullEdge.END -> if (rtl) PullTarget.PREVIOUS else PullTarget.NEXT
    PullEdge.TOP -> PullTarget.PREVIOUS
    PullEdge.BOTTOM -> PullTarget.NEXT
}

/**
 * Normalize a raw drag delta to an outward-pull magnitude for [edge].
 * Positive when the user pulls away from the edge; negative when pushing in.
 */
fun outwardDelta(edge: PullEdge, deltaPx: Float): Float = when (edge) {
    PullEdge.START, PullEdge.TOP -> deltaPx
    PullEdge.END, PullEdge.BOTTOM -> -deltaPx
}

/**
 * Physical edge implied by an unconsumed nested-scroll delta, or `null` when
 * the delta is not an outward pull. `available` is the delta the scrollable
 * could not consume: positive X means the content is at its start (user
 * dragging right), negative X means at its end; positive Y means the content
 * is at the top, negative Y at the bottom.
 */
fun edgeForAvailableDelta(axis: PullAxis, availableX: Float, availableY: Float): PullEdge? = when (axis) {
    PullAxis.HORIZONTAL -> when {
        availableX > 0.01f -> PullEdge.START
        availableX < -0.01f -> PullEdge.END
        else -> null
    }
    PullAxis.VERTICAL -> when {
        availableY > 0.01f -> PullEdge.TOP
        availableY < -0.01f -> PullEdge.BOTTOM
        else -> null
    }
}

/**
 * Pure-Kotlin shared edge-pull state machine (IDLE / PULLING / ARMED /
 * COMMITTING / CANCELLING) used by both the manga and novel readers and
 * unit-tested on the JVM without Android dependencies.
 *
 * Semantics:
 * - Dragging outward accumulates `rawPx = max(0, previous + effectiveDelta)`.
 * - A muted boundary (no next/previous chapter) divides the delta by
 *   [ChapterEdgePullConfig.mutedResistance], caps progress at
 *   [ChapterEdgePullConfig.mutedMaxProgress] and never arms.
 * - Arming happens at `progress >= armThreshold`; once ARMED the state stays
 *   armed until `progress < disarmHysteresis` (hysteresis).
 * - [onRelease] commits only when ARMED (returns the target and moves to
 *   COMMITTING); otherwise the state moves to CANCELLING and returns null.
 * - [finishSettle] resolves COMMITTING/CANCELLING back to IDLE; [reset]
 *   force-clears any state.
 */
class ChapterEdgePullState(
    val config: ChapterEdgePullConfig = ChapterEdgePullConfig(),
) {
    var rtl: Boolean = false
        set(value) {
            val changed = field != value
            field = value
            if (changed && snapshot.isActive) {
                // Reading direction changed mid-gesture: recompute the target
                // for the active edge so a pinned direction never goes stale.
                val edge = snapshot.edge
                if (edge != null) {
                    snapshot = snapshot.copy(target = targetForEdge(edge, value))
                }
            }
        }

    var snapshot: ChapterEdgePullSnapshot = ChapterEdgePullSnapshot()
        private set

    val isActive: Boolean get() = snapshot.isActive
    val isArmed: Boolean get() = snapshot.isArmed

    /**
     * Feed a drag delta. Returns true when the gesture is consumed by the
     * edge pull (caller should not scroll / turn the page).
     *
     * @param edge physical edge the gesture originates from
     * @param deltaPx drag delta along the edge's axis (positive right/down)
     * @param rtl right-to-left reading direction (inverts START/END targets)
     * @param previousAvailable whether a previous chapter/work exists
     * @param nextAvailable whether a next chapter/work exists
     * @param reducedMotion suppress visual offset/elastic translation
     */
    fun onDrag(
        edge: PullEdge,
        deltaPx: Float,
        rtl: Boolean = this.rtl,
        previousAvailable: Boolean = true,
        nextAvailable: Boolean = true,
        reducedMotion: Boolean = false,
    ): Boolean {
        val current = snapshot
        if (current.phase == PullPhase.COMMITTING) return true
        // Only one physical edge may drive a gesture at a time; ignore a second
        // axis until the first settles (prevents diagonal corner fights).
        if (current.isActive && current.edge != edge && current.phase != PullPhase.CANCELLING) {
            return true
        }
        if (edge.axis != current.edge?.axis && current.isActive) return true

        val target = targetForEdge(edge, rtl)
        val available = if (target == PullTarget.PREVIOUS) previousAvailable else nextAvailable
        val muted = !available

        val continuing = current.edge == edge && current.phase != PullPhase.CANCELLING
        val baseRaw = if (continuing) current.rawPx else 0f
        val outward = outwardDelta(edge, deltaPx)
        val effective = if (muted) outward / config.mutedResistance else outward
        val raw = max(0f, baseRaw + effective)

        if (raw <= 0.001f) {
            if (continuing && current.isActive) {
                // Pulled all the way back in: cancel rather than leave a ghost state.
                snapshot = ChapterEdgePullSnapshot(
                    phase = if (current.phase == PullPhase.IDLE) PullPhase.IDLE else PullPhase.CANCELLING,
                    edge = edge,
                    target = target,
                    muted = muted,
                    armedTickCount = current.armedTickCount,
                    commitTickCount = current.commitTickCount,
                    reducedMotion = reducedMotion,
                )
                return true
            }
            return false
        }

        val threshold = max(1f, config.thresholdPx)
        val cap = if (muted) config.mutedMaxProgress else config.maxProgress
        val progress = min(cap, raw / threshold)

        val stiffness = threshold * 1.15f
        val offsetCap = if (muted) config.maxOffsetPx * config.mutedOffsetFactor else config.maxOffsetPx
        val rubberBand = offsetCap * (1f - exp((-raw / stiffness).toDouble()).toFloat())
        // Deadzone: no visual translation until the micro-drag threshold is passed.
        val deadzonePx = threshold * config.deadzone
        val visualOffset = if (reducedMotion || raw <= deadzonePx) {
            0f
        } else {
            // Re-evaluate the rubber band past the deadzone so the pill starts at 0.
            val past = raw - deadzonePx
            val span = 1f - config.deadzone
            val normalized = (past / (threshold * span)).coerceIn(0f, cap)
            offsetCap * (1f - exp((-normalized / 1.15f).toDouble()).toFloat())
        }

        val wasArmed = current.phase == PullPhase.ARMED && current.edge == edge
        val shouldArm = !muted && if (wasArmed) progress >= config.disarmHysteresis else progress >= config.armThreshold
        val nextPhase = when {
            shouldArm -> PullPhase.ARMED
            else -> PullPhase.PULLING
        }
        val nextTicks = if (shouldArm && !wasArmed) current.armedTickCount + 1 else current.armedTickCount
        snapshot = ChapterEdgePullSnapshot(
            phase = nextPhase,
            edge = edge,
            target = target,
            muted = muted,
            rawPx = raw,
            progress = progress,
            offsetPx = visualOffset,
            reducedMotion = reducedMotion,
            armedTickCount = nextTicks,
            commitTickCount = current.commitTickCount,
        )
        return true
    }

    /**
     * Resolve the gesture on pointer-up / fling: returns the committed target
     * when the pull was armed on an available boundary, otherwise null.
     */
    fun onRelease(): PullTarget? {
        val current = snapshot
        if (!current.isActive) return null
        if (current.phase == PullPhase.COMMITTING) return current.target
        return if (current.isArmed && current.target != null) {
            snapshot = current.copy(
                phase = PullPhase.COMMITTING,
                commitTickCount = current.commitTickCount + 1,
            )
            current.target
        } else {
            snapshot = current.copy(phase = PullPhase.CANCELLING)
            null
        }
    }

    /** Cancel an in-flight pull (pointer cancel / gesture stolen by system). */
    fun onCancel() {
        val current = snapshot
        if (!current.isActive || current.phase == PullPhase.COMMITTING) return
        snapshot = current.copy(phase = PullPhase.CANCELLING)
    }

    /** Finish the settle animation for COMMITTING/CANCELLING → IDLE. */
    fun finishSettle() {
        val current = snapshot
        if (current.phase == PullPhase.COMMITTING || current.phase == PullPhase.CANCELLING) {
            snapshot = ChapterEdgePullSnapshot(
                armedTickCount = current.armedTickCount,
                commitTickCount = current.commitTickCount,
                reducedMotion = current.reducedMotion,
            )
        }
    }

    /** Force-reset to IDLE (e.g. on chapter change or dispose). */
    fun reset() {
        snapshot = ChapterEdgePullSnapshot(
            armedTickCount = snapshot.armedTickCount,
            commitTickCount = snapshot.commitTickCount,
        )
    }

    /** Test/diagnostic helper: whether the pull currently targets an available boundary. */
    fun isMutedBoundary(): Boolean = snapshot.muted

    /** Whether a raw drag delta would be treated as outward for [edge]. */
    fun isOutward(edge: PullEdge, deltaPx: Float): Boolean = outwardDelta(edge, deltaPx) > 0f

    /** Absolute outward distance needed to arm from rest. */
    fun armDistancePx(): Float = max(1f, config.thresholdPx) * config.armThreshold

    /** Pull distance at which an armed pull disarms (hysteresis). */
    fun disarmDistancePx(): Float = max(1f, config.thresholdPx) * config.disarmHysteresis

    /** Maximum rubber-band offset for the current boundary state. */
    fun maxOffsetFor(muted: Boolean): Float = if (muted) config.maxOffsetPx * config.mutedOffsetFactor else config.maxOffsetPx

    companion object {
        /** Build a state configured for the current density: threshold/max offset in px. */
        fun withPx(thresholdPx: Float, maxOffsetPx: Float, rtl: Boolean = false): ChapterEdgePullState =
            ChapterEdgePullState(
                ChapterEdgePullConfig(
                    thresholdPx = thresholdPx,
                    maxOffsetPx = maxOffsetPx,
                ),
            ).also { it.rtl = rtl }
    }
}

/** Utility for tests and UI: max absolute delta observed since last reset. */
fun chapterEdgeProgressPercent(snapshot: ChapterEdgePullSnapshot): Int = (snapshot.progress.coerceIn(0f, 1f) * 100f).toInt()

/** Helper used by readers to decide whether an edge has a destination. */
fun edgeAvailable(
    target: PullTarget,
    hasPrevious: Boolean,
    hasNext: Boolean,
): Boolean = if (target == PullTarget.PREVIOUS) hasPrevious else hasNext
