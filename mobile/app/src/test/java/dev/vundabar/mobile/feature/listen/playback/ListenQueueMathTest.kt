package dev.vundabar.mobile.feature.listen.playback

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure queue-mirror tests matching the web Listen queue semantics (items order,
 * selection mapping, insert/move/remove positions, shuffle/repeat flags).
 */
class ListenQueueMathTest {
    private val a = testTrack(1L, "A")
    private val b = testTrack(2L, "B")
    private val c = testTrack(3L, "C")
    private val d = testTrack(4L, "D")

    @Test
    fun repeatNormalizationAndCycleFollowWireValues() {
        assertEquals("off", ListenRepeat.normalize(null))
        assertEquals("off", ListenRepeat.normalize(""))
        assertEquals("off", ListenRepeat.normalize("bogus"))
        assertEquals("all", ListenRepeat.normalize("ALL"))
        assertEquals("one", ListenRepeat.normalize(" One "))
        assertEquals("all", ListenRepeat.cycle("off"))
        assertEquals("one", ListenRepeat.cycle("all"))
        assertEquals("off", ListenRepeat.cycle("one"))
        assertEquals("all", ListenRepeat.cycle("unknown"))
    }

    @Test
    fun setQueueReplacesItemsClampsStartIndexAndKeepsModes() {
        val base = ListenQueueMirror(shuffle = true, repeat = "all", contextLabel = "Old")
        val next = ListenQueueMath.setQueue(base, listOf(a, b, c), startIndex = 9, contextLabel = "Album")
        assertEquals(listOf(a, b, c), next.queue)
        assertEquals(2, next.currentIndex)
        assertEquals(c, next.current)
        assertTrue(next.shuffle)
        assertEquals("all", next.repeat)
        assertEquals("Album", next.contextLabel)

        val negative = ListenQueueMath.setQueue(base, listOf(a, b), startIndex = -3)
        assertEquals(0, negative.currentIndex)
        assertNull(negative.contextLabel)
    }

    @Test
    fun setQueueEmptyClearsSelectionButKeepsShuffleRepeat() {
        val base = ListenQueueMirror(queue = listOf(a), currentIndex = 0, shuffle = true, repeat = "one", contextLabel = "X")
        val next = ListenQueueMath.setQueue(base, emptyList(), startIndex = 0, contextLabel = null)
        assertTrue(next.queue.isEmpty())
        assertEquals(-1, next.currentIndex)
        assertTrue(next.shuffle)
        assertEquals("one", next.repeat)
        assertNull(next.contextLabel)
    }

    @Test
    fun enqueueAppendsAndSelectsFirstItemWhenEmpty() {
        val empty = ListenQueueMirror()
        val one = ListenQueueMath.enqueue(empty, a)
        assertEquals(listOf(a), one.queue)
        assertEquals(0, one.currentIndex)

        val two = ListenQueueMath.enqueue(one, b)
        assertEquals(listOf(a, b), two.queue)
        assertEquals(0, two.currentIndex)
    }

    @Test
    fun playNextInsertsImmediatelyAfterCurrent() {
        val mirror = ListenQueueMirror(queue = listOf(a, b, c), currentIndex = 1)
        val next = ListenQueueMath.playNext(mirror, d)
        assertEquals(listOf(a, b, d, c), next.queue)
        assertEquals(1, next.currentIndex)
        assertEquals(b, next.current)

        // At the end of the queue.
        val atEnd = ListenQueueMath.playNext(ListenQueueMirror(queue = listOf(a, b), currentIndex = 1), c)
        assertEquals(listOf(a, b, c), atEnd.queue)
        assertEquals(1, atEnd.currentIndex)
    }

    @Test
    fun playNextOnEmptyQueueInsertsAndSelectsIt() {
        val next = ListenQueueMath.playNext(ListenQueueMirror(), a)
        assertEquals(listOf(a), next.queue)
        assertEquals(0, next.currentIndex)
    }

    @Test
    fun playNextWithoutSelectionInsertsAtFront() {
        val mirror = ListenQueueMirror(queue = listOf(a, b), currentIndex = -1)
        val next = ListenQueueMath.playNext(mirror, c)
        assertEquals(listOf(c, a, b), next.queue)
        assertEquals(0, next.currentIndex)
    }

    @Test
    fun playIndexSelectsValidIndexAndIgnoresInvalid() {
        val mirror = ListenQueueMirror(queue = listOf(a, b, c), currentIndex = 0)
        val selected = ListenQueueMath.playIndex(mirror, 2)
        assertEquals(2, selected.currentIndex)
        assertEquals(c, selected.current)
        assertEquals(mirror, ListenQueueMath.playIndex(mirror, -1))
        assertEquals(mirror, ListenQueueMath.playIndex(mirror, 3))
    }

    @Test
    fun removeAtKeepsCurrentWhenRemovingBeforeOrAfterIt() {
        val mirror = ListenQueueMirror(queue = listOf(a, b, c, d), currentIndex = 2)
        val before = ListenQueueMath.removeAt(mirror, 0)
        assertEquals(listOf(b, c, d), before.queue)
        assertEquals(1, before.currentIndex)
        assertEquals(c, before.current)

        val after = ListenQueueMath.removeAt(mirror, 3)
        assertEquals(listOf(a, b, c), after.queue)
        assertEquals(2, after.currentIndex)
        assertEquals(c, after.current)
    }

    @Test
    fun removeAtCurrentSelectsSlotOrClampsToLast() {
        val mirror = ListenQueueMirror(queue = listOf(a, b, c), currentIndex = 1)
        val middle = ListenQueueMath.removeAt(mirror, 1)
        assertEquals(listOf(a, c), middle.queue)
        assertEquals(1, middle.currentIndex)
        assertEquals(c, middle.current)

        val last = ListenQueueMath.removeAt(mirror, 2)
        assertEquals(listOf(a, b), last.queue)
        assertEquals(1, last.currentIndex)
        assertEquals(b, last.current)
    }

    @Test
    fun removeAtLastItemClearsQueueAndSelection() {
        val mirror = ListenQueueMirror(queue = listOf(a), currentIndex = 0)
        val next = ListenQueueMath.removeAt(mirror, 0)
        assertTrue(next.queue.isEmpty())
        assertEquals(-1, next.currentIndex)
        assertNull(next.current)
    }

    @Test
    fun removeAtIgnoresInvalidIndices() {
        val mirror = ListenQueueMirror(queue = listOf(a, b), currentIndex = 0)
        assertEquals(mirror, ListenQueueMath.removeAt(mirror, -1))
        assertEquals(mirror, ListenQueueMath.removeAt(mirror, 2))
    }

    @Test
    fun moveForwardRemapsSelection() {
        // [A, B, C, D], current B (1); move B (1) -> 3 => [A, C, D, B], current B at 3.
        val mirror = ListenQueueMirror(queue = listOf(a, b, c, d), currentIndex = 1)
        val next = ListenQueueMath.move(mirror, 1, 3)
        assertEquals(listOf(a, c, d, b), next.queue)
        assertEquals(3, next.currentIndex)
        assertEquals(b, next.current)
    }

    @Test
    fun moveBackwardKeepsSelectionOnSameTrack() {
        // [A, B, C, D], current C (2); move D (3) -> 1 => [A, D, B, C], current C at 3.
        val mirror = ListenQueueMirror(queue = listOf(a, b, c, d), currentIndex = 2)
        val next = ListenQueueMath.move(mirror, 3, 1)
        assertEquals(listOf(a, d, b, c), next.queue)
        assertEquals(3, next.currentIndex)
        assertEquals(c, next.current)

        // Move an item across the current one: [A,B,C,D], current B (1); move D (3) -> 0 => [D,A,B,C], current B at 2.
        val across = ListenQueueMath.move(mirror.copy(currentIndex = 1), 3, 0)
        assertEquals(listOf(d, a, b, c), across.queue)
        assertEquals(2, across.currentIndex)
        assertEquals(b, across.current)
    }

    @Test
    fun moveIgnoresInvalidAndNoOpMoves() {
        val mirror = ListenQueueMirror(queue = listOf(a, b, c), currentIndex = 1)
        assertEquals(mirror, ListenQueueMath.move(mirror, 1, 1))
        assertEquals(mirror, ListenQueueMath.move(mirror, -1, 0))
        assertEquals(mirror, ListenQueueMath.move(mirror, 0, 3))
    }

    @Test
    fun clearEmptiesQueueClearsLabelAndKeepsModes() {
        val mirror = ListenQueueMirror(
            queue = listOf(a, b),
            currentIndex = 1,
            shuffle = true,
            repeat = "all",
            contextLabel = "Album",
        )
        val cleared = ListenQueueMath.clear(mirror)
        assertTrue(cleared.queue.isEmpty())
        assertEquals(-1, cleared.currentIndex)
        assertNull(cleared.contextLabel)
        assertTrue(cleared.shuffle)
        assertEquals("all", cleared.repeat)
        assertFalse(ListenQueueMath.setShuffle(mirror, false).shuffle)
    }

    @Test
    fun cycleRepeatMirrorsNativeOrder() {
        var mirror = ListenQueueMirror(queue = listOf(a), currentIndex = 0)
        mirror = ListenQueueMath.cycleRepeat(mirror)
        assertEquals("all", mirror.repeat)
        mirror = ListenQueueMath.cycleRepeat(mirror)
        assertEquals("one", mirror.repeat)
        mirror = ListenQueueMath.cycleRepeat(mirror)
        assertEquals("off", mirror.repeat)
    }

    @Test
    fun nextIndexFallbackHonorsRepeatAndQueueEnd() {
        val base = ListenQueueMirror(queue = listOf(a, b, c), currentIndex = 0)
        assertEquals(1, ListenQueueMath.nextIndex(base))

        val lastOff = base.copy(currentIndex = 2)
        assertEquals(-1, ListenQueueMath.nextIndex(lastOff))

        val lastAll = base.copy(currentIndex = 2, repeat = "all")
        assertEquals(0, ListenQueueMath.nextIndex(lastAll))

        val lastOne = base.copy(currentIndex = 2, repeat = "one")
        assertEquals(0, ListenQueueMath.nextIndex(lastOne))

        assertEquals(-1, ListenQueueMath.nextIndex(ListenQueueMirror()))
    }

    @Test
    fun previousIndexFallbackRestartsPastThresholdOrStepsBack() {
        val base = ListenQueueMirror(queue = listOf(a, b, c), currentIndex = 2)
        assertEquals(2, ListenQueueMath.previousIndex(base, positionMs = 3_001L))
        // Exactly at the threshold still steps back; only strictly past 3s restarts.
        assertEquals(1, ListenQueueMath.previousIndex(base, positionMs = 3_000L))
        assertEquals(1, ListenQueueMath.previousIndex(base, positionMs = 0L))

        val first = base.copy(currentIndex = 0)
        assertEquals(0, ListenQueueMath.previousIndex(first, positionMs = 0L))
        assertEquals(2, ListenQueueMath.previousIndex(first.copy(repeat = "all"), positionMs = 0L))
        // Repeat-one only restarts the current (first) track on previous; it never wraps.
        assertEquals(0, ListenQueueMath.previousIndex(first.copy(repeat = "one"), positionMs = 0L))
        assertEquals(-1, ListenQueueMath.previousIndex(ListenQueueMirror(), 0L))
    }
}
