package dev.vundabar.mobile.feature.watch.player

import android.view.Surface
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM coverage of [WatchVideoOutputController]: classification of the objects
 * Media3's `handleSetVideoOutput` can receive, `SurfaceHolder` callback
 * lifecycle (created -> bind, destroyed -> clear), identity-matched clearing
 * and stale-callback safety. `PlayerView` passes its internal `SurfaceView`,
 * which shares the `SurfaceHolder` path exercised here with [FakeSurfaceHolder].
 */
class WatchVideoOutputControllerTest {
    private val surfaceEvents = mutableListOf<Surface?>()
    private val controller = WatchVideoOutputController { surface -> surfaceEvents += surface }

    @Test
    fun classifiesMedia3VideoOutputs() {
        assertEquals(WatchVideoOutputKind.None, classifyWatchVideoOutput(null))
        assertEquals(WatchVideoOutputKind.Surface, classifyWatchVideoOutput(stubSurface()))
        assertEquals(WatchVideoOutputKind.SurfaceHolder, classifyWatchVideoOutput(FakeSurfaceHolder()))
        assertEquals(WatchVideoOutputKind.Unsupported, classifyWatchVideoOutput("not-a-view"))
    }

    @Test
    fun holderLifecycleBindsCreatedSurfaceAndClearsOnDestroy() {
        val surface = stubSurface()
        val holder = FakeSurfaceHolder(surface = surface)
        controller.setOutput(holder)

        assertEquals(1, holder.callbacks.size)
        assertTrue("invalid/not-yet-created surface is not published immediately", surfaceEvents.isEmpty())

        val callback = holder.callbacks.single()
        callback.surfaceCreated(holder)
        assertEquals(1, surfaceEvents.size)
        assertSame(surface, surfaceEvents[0])

        callback.surfaceChanged(holder, 1, 1920, 1080)
        assertEquals("format/size changes do not re-bind", 1, surfaceEvents.size)

        callback.surfaceDestroyed(holder)
        assertEquals(2, surfaceEvents.size)
        assertNull("destroy detaches the engine surface", surfaceEvents[1])
    }

    @Test
    fun clearOutputOnlyMatchesItsOwnOutput() {
        val holderA = FakeSurfaceHolder(surface = stubSurface())
        val holderB = FakeSurfaceHolder(surface = stubSurface())
        controller.setOutput(holderA)
        val callbackA = holderA.callbacks.single()

        controller.clearOutput(holderB)
        assertEquals("mismatched clear is ignored", 1, holderA.callbacks.size)
        assertTrue(surfaceEvents.isEmpty())

        controller.clearOutput(holderA)
        assertTrue("callback removed on clear", holderA.callbacks.isEmpty())
        assertEquals(1, holderA.removedCallbacks.size)
        assertEquals(1, surfaceEvents.size)
        assertNull(surfaceEvents[0])

        // A stale callback that fires after clear must not touch the engine.
        callbackA.surfaceCreated(holderA)
        callbackA.surfaceDestroyed(holderA)
        assertEquals(1, surfaceEvents.size)

        // Clearing when nothing is active is a no-op.
        controller.clearOutput(null)
        assertEquals(1, surfaceEvents.size)
    }

    @Test
    fun clearAllDetachesAnyActiveOutput() {
        val holder = FakeSurfaceHolder(surface = stubSurface())
        controller.setOutput(holder)
        controller.clearOutput(null)
        assertEquals(1, holder.removedCallbacks.size)
        assertEquals(1, surfaceEvents.size)
        assertNull(surfaceEvents[0])
    }

    @Test
    fun setOutputReplacesPreviousOutput() {
        val surfaceA = stubSurface()
        val surfaceB = stubSurface()
        val holderA = FakeSurfaceHolder(surface = surfaceA)
        val holderB = FakeSurfaceHolder(surface = surfaceB)
        controller.setOutput(holderA)
        controller.setOutput(holderB)

        assertTrue("previous holder callback removed", holderA.callbacks.isEmpty())
        assertEquals(1, holderA.removedCallbacks.size)
        assertEquals(1, holderB.callbacks.size)
        assertEquals("replacing clears the old surface first", 1, surfaceEvents.size)
        assertNull(surfaceEvents[0])

        holderB.callbacks.single().surfaceCreated(holderB)
        assertEquals(2, surfaceEvents.size)
        assertSame(surfaceB, surfaceEvents[1])
    }

    @Test
    fun sameOutputIdentityIsIgnored() {
        val holder = FakeSurfaceHolder(surface = stubSurface())
        controller.setOutput(holder)
        controller.setOutput(holder)
        assertEquals(1, holder.callbacks.size)
        assertTrue(holder.removedCallbacks.isEmpty())
        assertTrue(surfaceEvents.isEmpty())
    }

    @Test
    fun duplicateDestroyStaysIdempotent() {
        val surface = stubSurface()
        val holder = FakeSurfaceHolder(surface = surface)
        controller.setOutput(holder)
        val callback = holder.callbacks.single()
        callback.surfaceCreated(holder)
        callback.surfaceDestroyed(holder)
        callback.surfaceDestroyed(holder)

        assertEquals(3, surfaceEvents.size)
        assertSame(surface, surfaceEvents[0])
        assertNull(surfaceEvents[1])
        assertNull(surfaceEvents[2])
    }

    @Test
    fun directSurfaceOutputBindsAndClears() {
        val surface = stubSurface()
        controller.setOutput(surface)
        assertEquals(1, surfaceEvents.size)
        assertSame(surface, surfaceEvents[0])

        controller.clearOutput("other")
        assertEquals(1, surfaceEvents.size)

        controller.clearOutput(surface)
        assertEquals(2, surfaceEvents.size)
        assertNull(surfaceEvents[1])

        controller.clearOutput(null)
        assertEquals("already cleared output does not re-publish", 2, surfaceEvents.size)
    }

    @Test
    fun holderWithoutSurfaceIsTolerated() {
        val holder = FakeSurfaceHolder(surface = null)
        controller.setOutput(holder)
        assertEquals(1, holder.callbacks.size)
        holder.callbacks.single().surfaceCreated(holder)
        assertEquals(1, surfaceEvents.size)
        assertNull(surfaceEvents[0])
    }

    @Test
    fun unsupportedOutputIsIgnored() {
        controller.setOutput("bogus")
        assertTrue(surfaceEvents.isEmpty())
        controller.clearOutput(null)
        assertTrue(surfaceEvents.isEmpty())
    }
}
