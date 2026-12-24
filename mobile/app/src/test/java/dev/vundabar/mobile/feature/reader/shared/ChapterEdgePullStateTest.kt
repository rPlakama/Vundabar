package dev.vundabar.mobile.feature.reader.shared

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM acceptance tests for the shared stretchy chapter edge-pull state machine
 * (W6-M4): threshold arming, hysteresis disarm, muted boundary cap, RTL
 * inversion, reduced-motion fallback and reset/settle behavior.
 */
class ChapterEdgePullStateTest {
    private fun state() = ChapterEdgePullState(
        ChapterEdgePullConfig(thresholdPx = 96f, maxOffsetPx = 72f),
    )

    @Test
    fun initialStateIsIdle() {
        val s = state()
        assertEquals(PullPhase.IDLE, s.snapshot.phase)
        assertFalse(s.isActive)
        assertFalse(s.isArmed)
        assertNull(s.snapshot.edge)
        assertNull(s.snapshot.target)
        assertEquals(0f, s.snapshot.offsetPx, 0f)
        assertNull(s.onRelease())
    }

    @Test
    fun pullBelowThresholdStaysPullingAndDoesNotCommit() {
        val s = state()
        val consumed = s.onDrag(PullEdge.START, 60f, rtl = false, previousAvailable = true, nextAvailable = true)
        assertTrue(consumed)
        assertEquals(PullPhase.PULLING, s.snapshot.phase)
        assertEquals(PullTarget.PREVIOUS, s.snapshot.target)
        assertEquals(60f / 96f, s.snapshot.progress, 0.0001f)
        assertFalse(s.snapshot.muted)
        assertFalse(s.isArmed)
        assertNull(s.onRelease())
        assertEquals(PullPhase.CANCELLING, s.snapshot.phase)
        s.finishSettle()
        assertEquals(PullPhase.IDLE, s.snapshot.phase)
        assertFalse(s.isActive)
    }

    @Test
    fun armsAtFullThresholdAndCommitsOnRelease() {
        val s = state()
        s.onDrag(PullEdge.START, 95.9f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.PULLING, s.snapshot.phase)
        assertFalse(s.isArmed)

        s.onDrag(PullEdge.START, 0.2f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)
        assertTrue(s.isArmed)
        assertEquals(1, s.snapshot.armedTickCount)

        val committed = s.onRelease()
        assertEquals(PullTarget.PREVIOUS, committed)
        assertEquals(PullPhase.COMMITTING, s.snapshot.phase)
        assertEquals(1, s.snapshot.commitTickCount)
        // Further drags while committing are consumed and ignored.
        s.onDrag(PullEdge.START, 100f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.COMMITTING, s.snapshot.phase)
        assertEquals(1, s.snapshot.commitTickCount)
        s.finishSettle()
        assertEquals(PullPhase.IDLE, s.snapshot.phase)
    }

    @Test
    fun endEdgePullsNextInLtr() {
        val s = state()
        // Dragging left at the physical right edge is the outward direction.
        assertFalse(s.isOutward(PullEdge.END, 12f))
        assertTrue(s.isOutward(PullEdge.END, -12f))
        s.onDrag(PullEdge.END, -96f, rtl = false, previousAvailable = true, nextAvailable = true)
        assertEquals(PullTarget.NEXT, s.snapshot.target)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)
        assertEquals(PullTarget.NEXT, s.onRelease())
    }

    @Test
    fun hysteresisKeepsArmedUntilBelowDisarmThreshold() {
        val s = state()
        s.onDrag(PullEdge.START, 96f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)

        // 96 - 8 = 88 → progress 0.9167, still above 0.85 → armed stays armed.
        s.onDrag(PullEdge.START, -8f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)
        assertEquals(0.9167f, s.snapshot.progress, 0.001f)

        // 88 - 12 = 76 → progress 0.7917 < 0.85 → disarmed.
        s.onDrag(PullEdge.START, -12f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.PULLING, s.snapshot.phase)
        assertFalse(s.isArmed)
        assertNull(s.onRelease())

        // Must climb back to >= 1.0 (not 0.85) to re-arm.
        val s2 = state()
        s2.onDrag(PullEdge.START, 96f, previousAvailable = true, nextAvailable = true)
        s2.onDrag(PullEdge.START, -20f, previousAvailable = true, nextAvailable = true) // progress 0.79 → disarmed
        assertEquals(PullPhase.PULLING, s2.snapshot.phase)
        s2.onDrag(PullEdge.START, 15f, previousAvailable = true, nextAvailable = true) // 91 → 0.948
        assertEquals(PullPhase.PULLING, s2.snapshot.phase)
        s2.onDrag(PullEdge.START, 6f, previousAvailable = true, nextAvailable = true) // 97 → >= 1.0
        assertEquals(PullPhase.ARMED, s2.snapshot.phase)
        assertEquals(2, s2.snapshot.armedTickCount)
    }

    @Test
    fun mutedBoundaryCapsProgressAndNeverArms() {
        val s = state()
        // No previous work: START edge is muted.
        s.onDrag(PullEdge.START, 10_000f, previousAvailable = false, nextAvailable = true)
        assertTrue(s.snapshot.muted)
        assertEquals(PullPhase.PULLING, s.snapshot.phase)
        assertEquals(0.62f, s.snapshot.progress, 0.0001f)
        assertEquals(0.62f, s.snapshot.progress, 0f)
        assertFalse(s.isArmed)
        assertNull(s.onRelease())
        assertEquals(PullPhase.CANCELLING, s.snapshot.phase)

        // Pull-offset cap is reduced for muted boundaries.
        val mutedOffset = s.snapshot.offsetPx
        assertTrue("muted offset must stay within the reduced cap", mutedOffset <= 72f * 0.45f + 0.001f)
        assertTrue(mutedOffset > 0f)

        // Muted resistance: reaching the cap needs > threshold * mutedResistance.
        val s2 = state()
        s2.onDrag(PullEdge.START, 95f, previousAvailable = false, nextAvailable = true)
        // 95 / 2.4 / 96 = 0.412 < 0.62 cap and muted.
        assertEquals(95f / 2.4f / 96f, s2.snapshot.progress, 0.001f)
        assertTrue(s2.snapshot.muted)
    }

    @Test
    fun mutedBoundaryNeverCommitsEvenWhenArmedThresholdWouldBeMet() {
        val s = state()
        s.onDrag(PullEdge.END, -5_000f, previousAvailable = true, nextAvailable = false)
        assertTrue(s.snapshot.muted)
        assertFalse(s.isArmed)
        assertEquals(PullPhase.PULLING, s.snapshot.phase)
        assertNull(s.onRelease())
    }

    @Test
    fun rtlInvertsStartAndEndTargets() {
        assertEquals(PullTarget.NEXT, targetForEdge(PullEdge.START, rtl = true))
        assertEquals(PullTarget.PREVIOUS, targetForEdge(PullEdge.END, rtl = true))
        assertEquals(PullTarget.PREVIOUS, targetForEdge(PullEdge.START, rtl = false))
        assertEquals(PullTarget.NEXT, targetForEdge(PullEdge.END, rtl = false))
        // Vertical edges are reading-direction independent.
        assertEquals(PullTarget.PREVIOUS, targetForEdge(PullEdge.TOP, rtl = true))
        assertEquals(PullTarget.NEXT, targetForEdge(PullEdge.BOTTOM, rtl = true))

        val s = ChapterEdgePullState()
        s.rtl = true
        s.onDrag(PullEdge.START, 96f, rtl = true, previousAvailable = true, nextAvailable = true)
        assertEquals(PullTarget.NEXT, s.snapshot.target)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)
        assertEquals(PullTarget.NEXT, s.onRelease())
    }

    @Test
    fun rtlChangeMidGestureRecomputesTarget() {
        val s = state()
        s.onDrag(PullEdge.START, 96f, rtl = false, previousAvailable = true, nextAvailable = true)
        assertEquals(PullTarget.PREVIOUS, s.snapshot.target)
        s.rtl = true
        assertEquals(PullTarget.NEXT, s.snapshot.target)
        assertTrue(s.snapshot.isArmed)
        assertEquals(PullTarget.NEXT, s.onRelease())
    }

    @Test
    fun reducedMotionSuppressesOffsetButKeepsArmingAndCommit() {
        val s = state()
        s.onDrag(PullEdge.START, 70f, previousAvailable = true, nextAvailable = true, reducedMotion = true)
        assertEquals(0f, s.snapshot.offsetPx, 0f)
        assertTrue(s.snapshot.reducedMotion)
        assertEquals(70f / 96f, s.snapshot.progress, 0.0001f)
        assertFalse(s.isArmed)

        s.onDrag(PullEdge.START, 40f, previousAvailable = true, nextAvailable = true, reducedMotion = true)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)
        assertEquals(0f, s.snapshot.offsetPx, 0f)
        assertEquals(PullTarget.PREVIOUS, s.onRelease())
    }

    @Test
    fun deadzoneProducesNoVisualOffsetAndRubberBandStaysUnderMax() {
        val s = state()
        // 8px < 96 * 0.12 = 11.52px deadzone.
        s.onDrag(PullEdge.START, 8f, previousAvailable = true, nextAvailable = true)
        assertTrue(s.snapshot.isActive)
        assertEquals(0f, s.snapshot.offsetPx, 0f)

        val s2 = state()
        s2.onDrag(PullEdge.START, 50f, previousAvailable = true, nextAvailable = true)
        val first = s2.snapshot.offsetPx
        assertTrue(first > 0f && first < 72f)
        s2.onDrag(PullEdge.START, 30f, previousAvailable = true, nextAvailable = true)
        val second = s2.snapshot.offsetPx
        assertTrue("offset must grow with pull", second > first)
        assertTrue("offset must stay under the max", second <= 72f)
    }

    @Test
    fun cancellingInwardPullReturnsToIdle() {
        val s = state()
        s.onDrag(PullEdge.START, 40f, previousAvailable = true, nextAvailable = true)
        assertTrue(s.isActive)
        // Scroll back inward: raw returns to zero → CANCELLING, then settles.
        s.onDrag(PullEdge.START, -60f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.CANCELLING, s.snapshot.phase)
        s.finishSettle()
        assertEquals(PullPhase.IDLE, s.snapshot.phase)
        assertFalse(s.isActive)
    }

    @Test
    fun oppositeEdgeIsIgnoredWhilePullInFlight() {
        val s = state()
        s.onDrag(PullEdge.START, 50f, previousAvailable = true, nextAvailable = true)
        val before = s.snapshot
        val consumed = s.onDrag(PullEdge.END, 80f, previousAvailable = true, nextAvailable = true)
        assertTrue("gesture stays consumed while another edge is active", consumed)
        assertEquals(before.edge, s.snapshot.edge)
        assertEquals(before.progress, s.snapshot.progress, 0f)
    }

    @Test
    fun onCancelGoesThroughCancellingAndFinishSettleResets() {
        val s = state()
        s.onDrag(PullEdge.END, -96f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)
        s.onCancel()
        assertEquals(PullPhase.CANCELLING, s.snapshot.phase)
        // A cancelled gesture never commits.
        assertNull(s.onRelease())
        s.finishSettle()
        assertEquals(PullPhase.IDLE, s.snapshot.phase)
        assertNull(s.snapshot.edge)
        assertEquals(1, s.snapshot.armedTickCount)
    }

    @Test
    fun resetClearsActivePullAndPreservesCounters() {
        val s = state()
        s.onDrag(PullEdge.START, 96f, previousAvailable = true, nextAvailable = true)
        assertEquals(1, s.snapshot.armedTickCount)
        s.reset()
        assertEquals(PullPhase.IDLE, s.snapshot.phase)
        assertFalse(s.isActive)
        assertEquals(1, s.snapshot.armedTickCount)
        assertNull(s.onRelease())
    }

    @Test
    fun verticalEdgesMapToPreviousAndNext() {
        assertEquals(PullTarget.PREVIOUS, targetForEdge(PullEdge.TOP, rtl = false))
        assertEquals(PullTarget.NEXT, targetForEdge(PullEdge.BOTTOM, rtl = false))
        assertTrue(outwardDelta(PullEdge.TOP, 10f) > 0f)
        assertTrue(outwardDelta(PullEdge.BOTTOM, -10f) > 0f)
        assertTrue(outwardDelta(PullEdge.BOTTOM, 10f) < 0f)

        val s = state()
        s.onDrag(PullEdge.BOTTOM, -96f, previousAvailable = true, nextAvailable = true)
        assertEquals(PullTarget.NEXT, s.snapshot.target)
        assertEquals(PullPhase.ARMED, s.snapshot.phase)
        assertEquals(PullTarget.NEXT, s.onRelease())
    }

    @Test
    fun edgeForAvailableDeltaMapsScrollLeftovers() {
        assertEquals(PullEdge.START, edgeForAvailableDelta(PullAxis.HORIZONTAL, 12f, 0f))
        assertEquals(PullEdge.END, edgeForAvailableDelta(PullAxis.HORIZONTAL, -12f, 0f))
        assertNull(edgeForAvailableDelta(PullAxis.HORIZONTAL, 0f, 50f))
        assertEquals(PullEdge.TOP, edgeForAvailableDelta(PullAxis.VERTICAL, 0f, 12f))
        assertEquals(PullEdge.BOTTOM, edgeForAvailableDelta(PullAxis.VERTICAL, 0f, -12f))
        assertNull(edgeForAvailableDelta(PullAxis.VERTICAL, 12f, 0f))
        assertNull(edgeForAvailableDelta(PullAxis.HORIZONTAL, 0f, 0f))
    }

    @Test
    fun edgeAvailabilityHelpers() {
        assertTrue(edgeAvailable(PullTarget.PREVIOUS, hasPrevious = true, hasNext = false))
        assertFalse(edgeAvailable(PullTarget.PREVIOUS, hasPrevious = false, hasNext = true))
        assertTrue(edgeAvailable(PullTarget.NEXT, hasPrevious = false, hasNext = true))
        assertFalse(edgeAvailable(PullTarget.NEXT, hasPrevious = true, hasNext = false))
    }

    @Test
    fun armAndDisarmDistancesMatchConfig() {
        val s = ChapterEdgePullState(ChapterEdgePullConfig(thresholdPx = 100f, maxOffsetPx = 60f))
        assertEquals(100f, s.armDistancePx(), 0f)
        assertEquals(85f, s.disarmDistancePx(), 0f)
        assertEquals(60f, s.maxOffsetFor(muted = false), 0f)
        assertEquals(27f, s.maxOffsetFor(muted = true), 0.001f)
        // A boundary pull arms at exactly the configured threshold.
        s.onDrag(PullEdge.START, 100f, previousAvailable = true, nextAvailable = true)
        assertTrue(s.snapshot.isArmed)
        assertEquals(100, chapterEdgeProgressPercent(s.snapshot))
    }

    @Test
    fun visualProgressAndLabelProgressFollowDeadzoneCurves() {
        val s = state()
        val snap = ChapterEdgePullSnapshot(progress = 0.12f)
        assertEquals(0f, snap.visualProgress, 0.0001f)
        val half = ChapterEdgePullSnapshot(progress = 0.5f)
        assertTrue(half.visualProgress > 0f && half.visualProgress < 1f)
        assertTrue(half.labelProgress > 0f)
        val armed = ChapterEdgePullSnapshot(phase = PullPhase.ARMED, target = PullTarget.NEXT, progress = 1f)
        assertEquals(1f, armed.visualProgress, 0f)
        assertEquals(1f, armed.labelProgress, 0f)
        assertNotNull(armed.target)
    }
}
