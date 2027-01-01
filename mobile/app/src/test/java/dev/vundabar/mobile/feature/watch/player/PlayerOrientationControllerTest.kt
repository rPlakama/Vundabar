package dev.vundabar.mobile.feature.watch.player

import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerOrientationControllerTest {
    private companion object {
        const val UNSPECIFIED = -1
        const val PORTRAIT = 1
        const val SENSOR_LANDSCAPE = 6
    }

    private class FakeOrientationHost(initial: Int) {
        var current: Int = initial
        var readCount: Int = 0
        val writes: MutableList<Int> = mutableListOf()

        val controller = PlayerOrientationController(
            readOrientation = {
                readCount += 1
                current
            },
            writeOrientation = { value ->
                writes.add(value)
                current = value
            },
        )
    }

    @Test
    fun singleEpisodeRestoresUnspecified() {
        val host = FakeOrientationHost(initial = UNSPECIFIED)
        val ep1 = Any()

        host.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        assertEquals(1, host.controller.activeCount)
        assertEquals(1, host.readCount)
        assertEquals(SENSOR_LANDSCAPE, host.current)
        assertEquals(listOf(SENSOR_LANDSCAPE), host.writes)

        host.controller.release(ep1)
        assertEquals(0, host.controller.activeCount)
        assertEquals(UNSPECIFIED, host.current)
        assertEquals(listOf(SENSOR_LANDSCAPE, UNSPECIFIED), host.writes)
    }

    @Test
    fun singleEpisodeRestoresPortrait() {
        val host = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()

        host.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        assertEquals(SENSOR_LANDSCAPE, host.current)

        host.controller.release(ep1)
        assertEquals(PORTRAIT, host.current)
        assertEquals(listOf(SENSOR_LANDSCAPE, PORTRAIT), host.writes)
    }

    @Test
    fun overlappingEpisodeSwitchRestoresOriginalOrientation() {
        val host = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()
        val ep2 = Any()

        host.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        assertEquals(SENSOR_LANDSCAPE, host.current)
        assertEquals(1, host.readCount)

        // ep2 enters while ep1 still holds the activity in SENSOR_LANDSCAPE.
        host.controller.acquireOrUpdate(ep2, SENSOR_LANDSCAPE)
        assertEquals(2, host.controller.activeCount)
        assertEquals(1, host.readCount)
        assertEquals(listOf(SENSOR_LANDSCAPE, SENSOR_LANDSCAPE), host.writes)

        // Disposing ep1 must neither restore PORTRAIT nor rewrite orientation.
        host.controller.release(ep1)
        assertEquals(1, host.controller.activeCount)
        assertEquals(SENSOR_LANDSCAPE, host.current)
        assertEquals(listOf(SENSOR_LANDSCAPE, SENSOR_LANDSCAPE), host.writes)

        // Only when ep2 leaves does the original PORTRAIT orientation return.
        host.controller.release(ep2)
        assertEquals(0, host.controller.activeCount)
        assertEquals(PORTRAIT, host.current)
        assertEquals(listOf(SENSOR_LANDSCAPE, SENSOR_LANDSCAPE, PORTRAIT), host.writes)
    }

    @Test
    fun threeEpisodesInterleavedReleaseAppliesNewTopAndRestoresSaved() {
        val host = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()
        val ep2 = Any()
        val ep3 = Any()

        host.controller.acquireOrUpdate(ep1, UNSPECIFIED)
        host.controller.acquireOrUpdate(ep2, SENSOR_LANDSCAPE)
        host.controller.acquireOrUpdate(ep3, SENSOR_LANDSCAPE)
        assertEquals(3, host.controller.activeCount)
        assertEquals(1, host.readCount)
        assertEquals(listOf(UNSPECIFIED, SENSOR_LANDSCAPE, SENSOR_LANDSCAPE), host.writes)

        // Updating a non-top owner records its target without clobbering the top.
        host.controller.acquireOrUpdate(ep2, UNSPECIFIED)
        assertEquals(listOf(UNSPECIFIED, SENSOR_LANDSCAPE, SENSOR_LANDSCAPE), host.writes)

        // Removing ep3 exposes ep2, whose updated target is UNSPECIFIED.
        host.controller.release(ep3)
        assertEquals(2, host.controller.activeCount)
        assertEquals(UNSPECIFIED, host.current)
        assertEquals(
            listOf(UNSPECIFIED, SENSOR_LANDSCAPE, SENSOR_LANDSCAPE, UNSPECIFIED),
            host.writes,
        )

        // Removing ep1 (not top) must not write.
        host.controller.release(ep1)
        assertEquals(1, host.controller.activeCount)
        assertEquals(
            listOf(UNSPECIFIED, SENSOR_LANDSCAPE, SENSOR_LANDSCAPE, UNSPECIFIED),
            host.writes,
        )

        // Removing the last active owner restores the initial PORTRAIT.
        host.controller.release(ep2)
        assertEquals(0, host.controller.activeCount)
        assertEquals(PORTRAIT, host.current)
        assertEquals(
            listOf(UNSPECIFIED, SENSOR_LANDSCAPE, SENSOR_LANDSCAPE, UNSPECIFIED, PORTRAIT),
            host.writes,
        )
    }

    @Test
    fun threeEpisodesMiddleReleaseDoesNotWrite() {
        val host = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()
        val ep2 = Any()
        val ep3 = Any()

        host.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        host.controller.acquireOrUpdate(ep2, UNSPECIFIED)
        host.controller.acquireOrUpdate(ep3, SENSOR_LANDSCAPE)
        val writesBefore = host.writes.size

        host.controller.release(ep2)
        assertEquals(writesBefore, host.writes.size)
        assertEquals(2, host.controller.activeCount)

        host.controller.release(ep3)
        assertEquals(SENSOR_LANDSCAPE, host.current)
        assertEquals(writesBefore + 1, host.writes.size)

        host.controller.release(ep1)
        assertEquals(PORTRAIT, host.current)
        assertEquals(writesBefore + 2, host.writes.size)
    }

    @Test
    fun landscapeToAutoTogglePreservesSavedOrientation() {
        val host = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()

        host.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        host.controller.acquireOrUpdate(ep1, UNSPECIFIED)
        host.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        assertEquals(1, host.controller.activeCount)
        assertEquals(1, host.readCount)
        assertEquals(listOf(SENSOR_LANDSCAPE, UNSPECIFIED, SENSOR_LANDSCAPE), host.writes)

        host.controller.release(ep1)
        assertEquals(PORTRAIT, host.current)
        assertEquals(
            listOf(SENSOR_LANDSCAPE, UNSPECIFIED, SENSOR_LANDSCAPE, PORTRAIT),
            host.writes,
        )
    }

    @Test
    fun inPipModeSkipsWritesAndRestoresOnlyIfPreviouslyWritten() {
        val pipOnlyHost = FakeOrientationHost(initial = PORTRAIT)
        val pipOnlyOwner = Any()
        val pipTarget = resolvePlayerTargetOrientation(
            mode = PlayerOrientationMode.Landscape,
            isTv = false,
            inPipMode = true,
        )
        assertNull(pipTarget)

        pipOnlyHost.controller.acquireOrUpdate(pipOnlyOwner, pipTarget)
        pipOnlyHost.controller.release(pipOnlyOwner)
        assertTrue(pipOnlyHost.writes.isEmpty())
        assertEquals(PORTRAIT, pipOnlyHost.current)

        val transitionHost = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()
        transitionHost.controller.acquireOrUpdate(ep1, null)
        assertTrue(transitionHost.writes.isEmpty())
        transitionHost.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        transitionHost.controller.acquireOrUpdate(ep1, null)
        assertEquals(listOf(SENSOR_LANDSCAPE), transitionHost.writes)
        transitionHost.controller.release(ep1)
        assertEquals(listOf(SENSOR_LANDSCAPE, PORTRAIT), transitionHost.writes)
        assertEquals(PORTRAIT, transitionHost.current)
    }

    @Test
    fun inPipModeTopTargetNullDoesNotWriteOnUnderlyingRelease() {
        val host = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()
        val ep2 = Any()

        host.controller.acquireOrUpdate(ep1, null)
        host.controller.acquireOrUpdate(ep2, SENSOR_LANDSCAPE)
        assertEquals(listOf(SENSOR_LANDSCAPE), host.writes)

        host.controller.release(ep2)
        assertEquals(listOf(SENSOR_LANDSCAPE), host.writes)

        host.controller.release(ep1)
        assertEquals(listOf(SENSOR_LANDSCAPE, PORTRAIT), host.writes)
    }

    @Test
    fun tvAndTargetResolutionBehavior() {
        assertNull(resolvePlayerTargetOrientation(PlayerOrientationMode.Landscape, isTv = true, inPipMode = false))
        assertNull(resolvePlayerTargetOrientation(PlayerOrientationMode.Auto, isTv = true, inPipMode = false))
        assertNull(resolvePlayerTargetOrientation(PlayerOrientationMode.Landscape, isTv = true, inPipMode = true))
        assertNull(resolvePlayerTargetOrientation(PlayerOrientationMode.Auto, isTv = false, inPipMode = true))
        assertEquals(
            SENSOR_LANDSCAPE,
            resolvePlayerTargetOrientation(PlayerOrientationMode.Landscape, isTv = false, inPipMode = false),
        )
        assertEquals(
            UNSPECIFIED,
            resolvePlayerTargetOrientation(PlayerOrientationMode.Auto, isTv = false, inPipMode = false),
        )

        // When TV skips registration entirely, releasing is a safe no-op.
        val host = FakeOrientationHost(initial = UNSPECIFIED)
        host.controller.release(Any())
        assertEquals(0, host.readCount)
        assertTrue(host.writes.isEmpty())
    }

    @Test
    fun duplicateReleaseIsNoOp() {
        val host = FakeOrientationHost(initial = PORTRAIT)
        val ep1 = Any()

        host.controller.acquireOrUpdate(ep1, SENSOR_LANDSCAPE)
        host.controller.release(ep1)
        host.controller.release(ep1)

        assertEquals(0, host.controller.activeCount)
        assertEquals(listOf(SENSOR_LANDSCAPE, PORTRAIT), host.writes)
    }
}
