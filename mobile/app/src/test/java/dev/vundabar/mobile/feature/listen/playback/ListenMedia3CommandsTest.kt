package dev.vundabar.mobile.feature.listen.playback

import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure JVM tests for [ListenMedia3Commands]: Media3 Player commands are
 * translated into the controller operations that drive the in-house engine.
 *
 * A [FakeListenMedia3Target] records every call and replays queue edits with
 * the same [ListenQueueMath] / [ListenPlaybackStateMapper] transforms as the
 * real controller, so tests assert both the command sequence and the resulting
 * queue order / current track (e.g. that next/previous go through the engine
 * and that range edits produce the exact Media3 `Util.moveItems` permutation).
 */
class ListenMedia3CommandsTest {
    private val one = testTrack(1L, title = "One", artist = "Artist 1", album = "Album 1", durationMs = 120_000L)
    private val two = testTrack(2L, title = "Two", artist = "Artist 2", album = "Album 2", durationMs = 180_000L)
    private val three = testTrack(3L, title = "Three", artist = "Artist 3", album = "Album 3", durationMs = 200_000L)
    private val four = testTrack(4L, title = "Four", artist = "Artist 4", album = "Album 4", durationMs = 160_000L)
    private val five = testTrack(5L, title = "Five", artist = "Artist 5", album = "Album 5", durationMs = 140_000L)
    private val queueFive = listOf(one, two, three, four, five)

    private fun state(
        queue: List<ListenQueueTrack>,
        currentIndex: Int = if (queue.isEmpty()) -1 else 0,
        isPlaying: Boolean = false,
        isBuffering: Boolean = false,
        isEnded: Boolean = false,
        positionMs: Long = 0L,
        contextLabel: String? = null,
    ): ListenPlaybackState = ListenPlaybackState(
        queue = queue,
        currentIndex = currentIndex,
        current = queue.getOrNull(currentIndex),
        isPlaying = isPlaying,
        isBuffering = isBuffering,
        positionMs = positionMs,
        durationMs = queue.getOrNull(currentIndex)?.durationMs ?: 0L,
        contextLabel = contextLabel,
        isEnded = isEnded,
        isNative = true,
    )

    private fun items(vararg tracks: ListenQueueTrack): List<MediaItem> =
        tracks.map { ListenMedia3Mapping.toMediaItem(it) }

    private fun harness(
        queue: List<ListenQueueTrack> = queueFive,
        currentIndex: Int = if (queue.isEmpty()) -1 else 0,
        isPlaying: Boolean = false,
        isBuffering: Boolean = false,
        isEnded: Boolean = false,
        positionMs: Long = 0L,
        contextLabel: String? = null,
    ): Pair<FakeListenMedia3Target, ListenMedia3Commands> {
        val target = FakeListenMedia3Target(
            state(
                queue = queue,
                currentIndex = currentIndex,
                isPlaying = isPlaying,
                isBuffering = isBuffering,
                isEnded = isEnded,
                positionMs = positionMs,
                contextLabel = contextLabel,
            ),
        )
        return target to ListenMedia3Commands(target)
    }

    /** Reference for Media3 `Util.moveItems`: remove [from, to), insert at min(newIndex, remaining). */
    private fun referenceMove(ids: List<Long>, from: Int, to: Int, newIndex: Int): List<Long> {
        val items = ids.toMutableList()
        val removed = items.subList(from, to).toList()
        items.subList(from, to).clear()
        items.addAll(minOf(newIndex, items.size), removed)
        return items
    }

    // ---------------------------------------------------------------------
    // Transport
    // ---------------------------------------------------------------------

    @Test
    fun setPlayWhenReadyMapsToControllerPlayAndPause() {
        val (target, commands) = harness(queue = listOf(one), isPlaying = false)
        commands.setPlayWhenReady(true)
        assertTrue(target.state.isPlaying)
        commands.setPlayWhenReady(false)
        assertFalse(target.state.isPlaying)
        assertEquals(listOf("play", "pause"), target.calls)
    }

    @Test
    fun prepareIsANoOpBecauseTheControllerSeedsTheEngineLazily() {
        val (target, commands) = harness(queue = listOf(one))
        commands.prepare()
        assertTrue(target.calls.isEmpty())
    }

    @Test
    fun stopClearsTheQueue() {
        val (target, commands) = harness(
            queue = listOf(one, two),
            currentIndex = 1,
            isPlaying = true,
            contextLabel = "Mix",
        )
        commands.stop()
        assertEquals(listOf("clear"), target.calls)
        assertTrue(target.state.queue.isEmpty())
        assertFalse(target.state.isPlaying)
        assertNull(target.state.contextLabel)
    }

    // ---------------------------------------------------------------------
    // Seek commands
    // ---------------------------------------------------------------------

    @Test
    fun nextAndPreviousAlwaysGoThroughEngineQueueRules() {
        val (target, commands) = harness(currentIndex = 2, isPlaying = true)
        // Media3 computes a timeline index for seekToNext/seekToPrevious, but the
        // engine owns shuffle/repeat order, so every variant maps to next/previous.
        commands.seek(3, C.TIME_UNSET, Player.COMMAND_SEEK_TO_NEXT)
        commands.seek(C.INDEX_UNSET, C.TIME_UNSET, Player.COMMAND_SEEK_TO_NEXT) // ignoreSeek at end
        commands.seek(0, C.TIME_UNSET, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM)
        commands.seek(1, C.TIME_UNSET, Player.COMMAND_SEEK_TO_PREVIOUS)
        commands.seek(C.INDEX_UNSET, C.TIME_UNSET, Player.COMMAND_SEEK_TO_PREVIOUS)
        commands.seek(1, C.TIME_UNSET, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM)
        assertEquals(
            listOf("next", "next", "next", "previous", "previous", "previous"),
            target.calls,
        )
    }

    @Test
    fun seekBackAndForwardSendTheComputedPositionAndIgnoreUnknownPositions() {
        val (target, commands) = harness(currentIndex = 1, isPlaying = true, positionMs = 60_000L)
        commands.seek(1, 5_000L, Player.COMMAND_SEEK_BACK)
        commands.seek(1, 125_000L, Player.COMMAND_SEEK_FORWARD)
        commands.seek(1, C.TIME_UNSET, Player.COMMAND_SEEK_BACK)
        commands.seek(1, -1L, Player.COMMAND_SEEK_FORWARD)
        assertEquals(listOf("seekTo(5000)", "seekTo(125000)", "seekTo(0)"), target.calls)
        assertEquals(0L, target.state.positionMs)
    }

    @Test
    fun seekWithinCurrentItemMapsToControllerSeek() {
        val (target, commands) = harness(currentIndex = 1, isPlaying = true)
        commands.seek(1, 42_000L, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        commands.seek(1, C.TIME_UNSET, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        commands.seek(1, 7_500L, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM)
        commands.seek(1, C.TIME_UNSET, Player.COMMAND_SEEK_TO_DEFAULT_POSITION)
        assertEquals(
            listOf("seekTo(42000)", "seekTo(0)", "seekTo(7500)", "seekTo(0)"),
            target.calls,
        )
        assertEquals(0L, target.state.positionMs)
    }

    @Test
    fun seekToAnotherItemSelectsItFirstThenSeeksInsideIt() {
        val (target, commands) = harness(currentIndex = 0, isPlaying = true)
        commands.seek(2, 30_000L, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        assertEquals(listOf("playIndex(2)", "seekTo(30000)"), target.calls)
        assertEquals(2, target.state.currentIndex)
        assertEquals(three, target.state.current)

        commands.seek(3, 0L, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        commands.seek(4, C.TIME_UNSET, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        commands.seek(1, 10_000L, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        assertEquals(
            listOf(
                "playIndex(2)",
                "seekTo(30000)",
                "playIndex(3)",
                "playIndex(4)",
                "playIndex(1)",
                "seekTo(10000)",
            ),
            target.calls,
        )
        assertEquals(1, target.state.currentIndex)
        assertEquals(two, target.state.current)
    }

    @Test
    fun seekOutOfRangeOrOnEmptyQueueIsIgnored() {
        val (target, commands) = harness(currentIndex = 1, isPlaying = true)
        commands.seek(9, 1_000L, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        commands.seek(99, C.TIME_UNSET, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        assertTrue(target.calls.isEmpty())
        assertEquals(1, target.state.currentIndex)

        val (emptyTarget, emptyCommands) = harness(queue = emptyList())
        emptyCommands.seek(0, 1_000L, Player.COMMAND_SEEK_TO_MEDIA_ITEM)
        emptyCommands.seek(0, C.TIME_UNSET, Player.COMMAND_SEEK_TO_DEFAULT_POSITION)
        assertTrue(emptyTarget.calls.isEmpty())
    }

    @Test
    fun seekWithUnsetIndexResolvesToCurrentItem() {
        val (target, commands) = harness(currentIndex = 2, isPlaying = true)
        // A seek command that carries no index (other than next/previous) applies
        // to the current item.
        commands.seek(C.INDEX_UNSET, 15_000L, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM)
        assertEquals(listOf("seekTo(15000)"), target.calls)
        assertEquals(2, target.state.currentIndex)
    }

    // ---------------------------------------------------------------------
    // setMediaItems -> replaceQueue
    // ---------------------------------------------------------------------

    @Test
    fun setMediaItemsWhilePlayingReplacesQueueAutoplaysAndClearsStaleLabel() {
        val (target, commands) = harness(
            queue = listOf(one, two, three),
            currentIndex = 1,
            isPlaying = true,
            positionMs = 5_000L,
            contextLabel = "Album · Mix",
        )
        commands.setMediaItems(items(four, five), C.INDEX_UNSET, C.TIME_UNSET)

        val call = target.replaceCalls.single()
        assertEquals(listOf(4L, 5L), call.tracks.map { it.id })
        assertEquals(listOf("Four", "Five"), call.tracks.map { it.title })
        assertEquals(0, call.startIndex)
        assertNull(call.contextLabel)
        assertTrue(call.autoplay)
        assertEquals(0L, call.startPositionMs)
        assertTrue(target.state.isPlaying)
        assertEquals(0, target.state.currentIndex)
        assertEquals(4L, target.state.current?.id)
        assertEquals("Four", target.state.current?.title)
    }

    @Test
    fun setMediaItemsWhilePausedStaysPausedAndKeepsLabelForSameQueue() {
        val (target, commands) = harness(
            queue = listOf(one, two, three),
            currentIndex = 1,
            isPlaying = false,
            contextLabel = "Album · Mix",
        )
        commands.setMediaItems(items(one, two, three), 1, 0L)

        val call = target.replaceCalls.single()
        assertEquals(listOf(one, two, three), call.tracks)
        assertEquals(1, call.startIndex)
        assertEquals("Album · Mix", call.contextLabel)
        assertFalse(call.autoplay)
        assertEquals(0L, call.startPositionMs)
        assertFalse(target.state.isPlaying)
        assertEquals(1, target.state.currentIndex)
        assertEquals(two, target.state.current)
    }

    @Test
    fun setMediaItemsWhileBufferingStillAutoplaysAndDuringEndedDoesNot() {
        val (bufferingTarget, bufferingCommands) = harness(
            queue = listOf(one),
            currentIndex = 0,
            isBuffering = true,
        )
        bufferingCommands.setMediaItems(items(two, three), 0, C.TIME_UNSET)
        assertTrue(bufferingTarget.replaceCalls.single().autoplay)
        assertTrue(bufferingTarget.state.isPlaying)

        val (endedTarget, endedCommands) = harness(
            queue = listOf(one, two),
            currentIndex = 1,
            isEnded = true,
            positionMs = 180_000L,
        )
        endedCommands.setMediaItems(items(three, four), 1, C.TIME_UNSET)
        val call = endedTarget.replaceCalls.single()
        assertFalse(call.autoplay)
        assertEquals(1, call.startIndex)
        assertFalse(endedTarget.state.isPlaying)
        assertEquals(1, endedTarget.state.currentIndex)
    }

    @Test
    fun setMediaItemsClampsStartIndexAndAppliesStartPosition() {
        val (target, commands) = harness(
            queue = listOf(one),
            currentIndex = 0,
            isPlaying = true,
            contextLabel = "Mix",
        )
        commands.setMediaItems(items(two, three), 9, 12_000L)
        val call = target.replaceCalls.single()
        assertEquals(1, call.startIndex)
        assertEquals(12_000L, call.startPositionMs)
        assertTrue(call.autoplay)
        assertNull(call.contextLabel)
        assertEquals(12_000L, target.state.positionMs)
        assertEquals(1, target.state.currentIndex)
        assertEquals(3L, target.state.current?.id)
        assertEquals("Three", target.state.current?.title)
    }

    @Test
    fun setMediaItemsPreservesNativeHintsForKnownTracks() {
        val hinted = ListenQueueTrack(
            id = 7L,
            title = "Hinted",
            artist = "Artist",
            album = "Album",
            coverUrl = "/cover/7",
            durationMs = 99_000L,
            url = "/stream/7",
            isHls = true,
            mimeType = "audio/mpeg",
            tier = "high",
            codecs = "aac",
            sessionId = "sess-7",
            startPositionMs = 5_000L,
            hlsStartMs = 1_000L,
            preferSoftwareDecode = true,
        )
        val (target, commands) = harness(queue = listOf(one, hinted), currentIndex = 0, isPlaying = true)
        commands.setMediaItems(items(hinted, one), 0, C.TIME_UNSET)
        val call = target.replaceCalls.single()
        assertEquals(listOf(hinted, one), call.tracks)
        assertNull(call.contextLabel)
    }

    @Test
    fun setMediaItemsEmptyClearsTheQueue() {
        val (target, commands) = harness(queue = listOf(one), isPlaying = true)
        commands.setMediaItems(emptyList(), 0, C.TIME_UNSET)
        assertEquals(listOf("clear"), target.calls)
        assertTrue(target.state.queue.isEmpty())
        assertFalse(target.state.isPlaying)
    }

    // ---------------------------------------------------------------------
    // addMediaItems -> enqueue + move
    // ---------------------------------------------------------------------

    @Test
    fun addMediaItemsInsertsAtRequestedIndexAndKeepsCurrentTrack() {
        val extra = testTrack(9L, title = "Extra")
        val (target, commands) = harness(
            queue = listOf(one, two, three),
            currentIndex = 0,
            isPlaying = true,
        )
        commands.addMediaItems(1, items(extra))

        assertEquals(listOf("enqueue(9)", "move(3,1)"), target.calls)
        assertEquals(listOf(1L, 9L, 2L, 3L), target.state.queue.map { it.id })
        assertEquals("Extra", target.state.queue[1].title)
        assertEquals(9L, target.state.queue[1].id)
        assertEquals(0, target.state.currentIndex)
        assertEquals(one, target.state.current)
        assertTrue(target.state.isPlaying)
    }

    @Test
    fun addMediaItemsAtFrontShiftsCurrentSelectionAfterNewBlock() {
        val eight = testTrack(8L)
        val nine = testTrack(9L)
        val (target, commands) = harness(
            queue = listOf(one, two, three),
            currentIndex = 0,
            isPlaying = true,
        )
        commands.addMediaItems(0, items(eight, nine))

        assertEquals(
            listOf("enqueue(8)", "enqueue(9)", "move(3,0)", "move(4,1)"),
            target.calls,
        )
        assertEquals(listOf(8L, 9L, 1L, 2L, 3L), target.state.queue.map { it.id })
        assertEquals(2, target.state.currentIndex)
        assertEquals(one, target.state.current)
        assertTrue(target.state.isPlaying)
    }

    @Test
    fun addMediaItemsAtEndOnlyEnqueues() {
        val eight = testTrack(8L)
        val nine = testTrack(9L)
        val (target, commands) = harness(
            queue = listOf(one, two, three),
            currentIndex = 1,
            isPlaying = true,
        )
        commands.addMediaItems(99, items(eight, nine))

        assertEquals(listOf("enqueue(8)", "enqueue(9)"), target.calls)
        assertEquals(listOf(1L, 2L, 3L, 8L, 9L), target.state.queue.map { it.id })
        assertEquals(1, target.state.currentIndex)
        assertEquals(two, target.state.current)
    }

    @Test
    fun addMediaItemsOnEmptyQueueStartsAReplacedPausedQueue() {
        val (target, commands) = harness(queue = emptyList())
        commands.addMediaItems(0, items(one, two))

        assertEquals(1, target.replaceCalls.size)
        val call = target.replaceCalls.single()
        assertEquals(listOf(1L, 2L), call.tracks.map { it.id })
        assertEquals(listOf("One", "Two"), call.tracks.map { it.title })
        assertEquals(0, call.startIndex)
        assertNull(call.contextLabel)
        assertFalse(call.autoplay)
        assertEquals(0L, call.startPositionMs)
        assertFalse(target.state.isPlaying)
        assertEquals(0, target.state.currentIndex)
        assertEquals(1L, target.state.current?.id)
    }

    @Test
    fun addMediaItemsIgnoresEmptyInput() {
        val (target, commands) = harness(queue = listOf(one), isPlaying = true)
        commands.addMediaItems(0, emptyList())
        assertTrue(target.calls.isEmpty())
    }

    // ---------------------------------------------------------------------
    // moveMediaItems
    // ---------------------------------------------------------------------

    @Test
    fun moveMediaItemsReplaysMedia3RangeMovePermutationAndKeepsCurrentTrack() {
        val cases = listOf(
            Triple(1, 2, 3),
            Triple(2, 3, 1),
            Triple(0, 2, 3),
            Triple(3, 5, 1),
            Triple(1, 4, 2),
            Triple(4, 5, 0),
            Triple(0, 1, 4),
            Triple(2, 4, 0),
            Triple(1, 3, 3),
            Triple(0, 5, 0),
            Triple(2, 3, 2),
        )
        val ids = queueFive.map { it.id }
        for ((from, to, newIndex) in cases) {
            val (target, commands) = harness(currentIndex = 2, isPlaying = true)
            val expected = referenceMove(ids, from, to, newIndex)
            val reference = if (from in ids.indices && to > from) expected else ids
            commands.moveMediaItems(from, to, newIndex)
            val label = "from=$from to=$to newIndex=$newIndex calls=${target.calls}"
            assertEquals(label, reference, target.state.queue.map { it.id })
            // The current track (id 3) stays selected through every move.
            assertEquals(label, three, target.state.current)
            assertEquals(label, reference.indexOf(3L), target.state.currentIndex)
            assertTrue(label, target.calls.all { it.startsWith("move(") })
        }
    }

    @Test
    fun moveMediaItemsIgnoresNoOpAndOutOfBoundsRanges() {
        val (target, commands) = harness(currentIndex = 1, isPlaying = true)
        commands.moveMediaItems(1, 2, 1) // same position
        commands.moveMediaItems(2, 2, 0) // empty range
        commands.moveMediaItems(9, 10, 0) // out of bounds
        assertTrue(target.calls.isEmpty())
        assertEquals(5, target.state.queue.size)

        commands.moveMediaItems(0, 3, 9) // newIndex is clamped to size - count = 2
        assertEquals(listOf("move(3,0)", "move(4,1)"), target.calls)
        assertEquals(
            referenceMove(queueFive.map { it.id }, 0, 3, 9),
            target.state.queue.map { it.id },
        )
        assertEquals(two, target.state.current)
        assertEquals(3, target.state.currentIndex)
    }

    @Test
    fun moveMediaItemsOnEmptyQueueIsIgnored() {
        val (target, commands) = harness(queue = emptyList())
        commands.moveMediaItems(0, 1, 0)
        assertTrue(target.calls.isEmpty())
    }

    // ---------------------------------------------------------------------
    // removeMediaItems
    // ---------------------------------------------------------------------

    @Test
    fun removeMediaItemsRemovesRangeFrontToBack() {
        val (target, commands) = harness(currentIndex = 0, isPlaying = true)
        commands.removeMediaItems(1, 3)
        assertEquals(listOf("removeAt(1)", "removeAt(1)"), target.calls)
        assertEquals(listOf(1L, 4L, 5L), target.state.queue.map { it.id })
        assertEquals(0, target.state.currentIndex)
        assertEquals(one, target.state.current)
        assertTrue(target.state.isPlaying)
    }

    @Test
    fun removeMediaItemsAtTailKeepsEarlierSelection() {
        val (target, commands) = harness(currentIndex = 1, isPlaying = true)
        commands.removeMediaItems(2, 99)
        assertEquals(listOf("removeAt(2)", "removeAt(2)", "removeAt(2)"), target.calls)
        assertEquals(listOf(1L, 2L), target.state.queue.map { it.id })
        assertEquals(1, target.state.currentIndex)
        assertEquals(two, target.state.current)
    }

    @Test
    fun removeMediaItemsCoveringWholeQueueClearsIt() {
        val (target, commands) = harness(
            queue = listOf(one, two),
            currentIndex = 1,
            isPlaying = true,
            contextLabel = "Mix",
        )
        commands.removeMediaItems(0, 2)
        assertEquals(listOf("clear"), target.calls)
        assertTrue(target.state.queue.isEmpty())
        assertFalse(target.state.isPlaying)
    }

    @Test
    fun removeMediaItemsIgnoresEmptyRangesAndEmptyQueue() {
        val (target, commands) = harness(currentIndex = 0, isPlaying = true)
        commands.removeMediaItems(2, 2)
        commands.removeMediaItems(4, 2)
        assertTrue(target.calls.isEmpty())
        assertEquals(5, target.state.queue.size)

        val (emptyTarget, emptyCommands) = harness(queue = emptyList())
        emptyCommands.removeMediaItems(0, 1)
        assertTrue(emptyTarget.calls.isEmpty())
    }

    // ---------------------------------------------------------------------
    // replaceMediaItems
    // ---------------------------------------------------------------------

    @Test
    fun replaceWholeQueueResetsToFirstNewItemAndKeepsLabelOnlyWhenUnchanged() {
        val (target, commands) = harness(
            queue = listOf(one, two),
            currentIndex = 1,
            isPlaying = true,
            contextLabel = "Mix",
        )
        commands.replaceMediaItems(0, 2, items(one, two))
        val same = target.replaceCalls.single()
        assertEquals(listOf(one, two), same.tracks)
        assertEquals(0, same.startIndex)
        assertEquals("Mix", same.contextLabel)
        assertTrue(same.autoplay)
        assertEquals(0L, same.startPositionMs)
        assertEquals(0, target.state.currentIndex)

        val (changedTarget, changedCommands) = harness(
            queue = listOf(one, two),
            currentIndex = 1,
            isPlaying = true,
            contextLabel = "Mix",
        )
        changedCommands.replaceMediaItems(0, 2, items(three, four))
        val changed = changedTarget.replaceCalls.single()
        assertEquals(listOf(3L, 4L), changed.tracks.map { it.id })
        assertNull(changed.contextLabel)
        assertEquals(0, changed.startIndex)
        assertEquals(3L, changedTarget.state.current?.id)
        assertEquals("Three", changedTarget.state.current?.title)
    }

    @Test
    fun replaceWholeQueueWithEmptyListClears() {
        val (target, commands) = harness(queue = listOf(one, two), currentIndex = 0, isPlaying = true)
        commands.replaceMediaItems(0, 2, emptyList())
        assertEquals(listOf("clear"), target.calls)
        assertTrue(target.state.queue.isEmpty())
    }

    @Test
    fun replacePartialRangeRemovesOldRangeAndMovesNewBlockIntoGap() {
        val nine = testTrack(9L)
        val (target, commands) = harness(
            queue = listOf(one, two, three, four),
            currentIndex = 0,
            isPlaying = true,
            contextLabel = "Mix",
        )
        commands.replaceMediaItems(1, 3, items(nine))
        assertEquals(
            listOf("removeAt(1)", "removeAt(1)", "enqueue(9)", "move(2,1)"),
            target.calls,
        )
        assertEquals(listOf(1L, 9L, 4L), target.state.queue.map { it.id })
        assertEquals(0, target.state.currentIndex)
        assertEquals(one, target.state.current)
        assertEquals("Mix", target.state.contextLabel)
    }

    @Test
    fun replacePartialRangeWithMultipleItemsKeepsOrderAndCurrentTrack() {
        val eight = testTrack(8L)
        val nine = testTrack(9L)
        val (target, commands) = harness(
            queue = listOf(one, two, three),
            currentIndex = 0,
            isPlaying = true,
        )
        commands.replaceMediaItems(1, 2, items(eight, nine))
        assertEquals(
            listOf("removeAt(1)", "enqueue(8)", "enqueue(9)", "move(2,1)", "move(3,2)"),
            target.calls,
        )
        assertEquals(listOf(1L, 8L, 9L, 3L), target.state.queue.map { it.id })
        assertEquals(0, target.state.currentIndex)
        assertEquals(one, target.state.current)
    }

    @Test
    fun replacePartialRangeWithNoItemsOnlyRemoves() {
        val (target, commands) = harness(
            queue = listOf(one, two, three, four),
            currentIndex = 2,
            isPlaying = true,
        )
        commands.replaceMediaItems(1, 3, emptyList())
        assertEquals(listOf("removeAt(1)", "removeAt(1)"), target.calls)
        assertEquals(listOf(1L, 4L), target.state.queue.map { it.id })
        assertEquals(four, target.state.current)
        assertEquals(1, target.state.currentIndex)
    }

    // ---------------------------------------------------------------------
    // Repeat / shuffle
    // ---------------------------------------------------------------------

    @Test
    fun setRepeatModeMapsMedia3ModesToEngineStrings() {
        val (target, commands) = harness(queue = listOf(one), isPlaying = true)
        commands.setRepeatMode(Player.REPEAT_MODE_ONE)
        commands.setRepeatMode(Player.REPEAT_MODE_ALL)
        commands.setRepeatMode(Player.REPEAT_MODE_OFF)
        commands.setRepeatMode(999)
        assertEquals(
            listOf("repeat(one)", "repeat(all)", "repeat(off)", "repeat(off)"),
            target.calls,
        )
        assertEquals(ListenRepeat.OFF, target.state.repeat)
    }

    @Test
    fun setShuffleModeEnabledMapsToControllerShuffle() {
        val (target, commands) = harness(queue = listOf(one), isPlaying = true)
        commands.setShuffleModeEnabled(true)
        assertTrue(target.state.shuffle)
        commands.setShuffleModeEnabled(false)
        assertFalse(target.state.shuffle)
        assertEquals(listOf("shuffle(true)", "shuffle(false)"), target.calls)
    }
}
