package dev.vundabar.mobile.core.sync

import dev.vundabar.mobile.core.network.dto.ReadProgressDto
import dev.vundabar.mobile.core.network.dto.ReadProgressUpdate
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.WatchProgressUpdate
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM tests for offline progress reconciliation (W6-M5): timestamp comparison,
 * ordering, dedupe and payload codecs.
 */
class ProgressReconcilerTest {
    private fun queued(
        space: SyncSpace,
        entryId: Long,
        queuedAt: Long,
        payloadJson: String = "{}",
    ) = QueuedProgress(space = space, entryId = entryId, payloadJson = payloadJson, queuedAt = queuedAt)

    @Test
    fun queuedWinsWhenServerHasNoProgress() {
        assertEquals(SyncDecision.PostQueued, ProgressReconciler.decide(queuedAtMs = 1_000L, serverUpdatedAtMs = 0L))
    }

    @Test
    fun queuedWinsWhenNewerThanServer() {
        assertEquals(SyncDecision.PostQueued, ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 4_000L))
    }

    @Test
    fun equalTimestampsPostQueuedIdempotently() {
        // Equal timestamps mean the queued state may be the only copy of a
        // just-finished action; posting it again is idempotent and safe.
        assertEquals(SyncDecision.PostQueued, ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 5_000L))
    }

    @Test
    fun newerServerTimestampWinsStrictly() {
        // Any server timestamp strictly greater than local wins (no skew tolerance).
        assertEquals(
            SyncDecision.DropStale,
            ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 5_001L),
        )
        assertEquals(
            SyncDecision.DropStale,
            ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 6_500L),
        )
        assertEquals(
            SyncDecision.DropStale,
            ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 36_000L),
        )
    }

    @Test
    fun strictBoundaryPostsEqualOrOlderServerTimestamp() {
        assertEquals(
            SyncDecision.PostQueued,
            ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 4_999L),
        )
        assertEquals(
            SyncDecision.PostQueued,
            ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 5_000L),
        )
        assertEquals(
            SyncDecision.DropStale,
            ProgressReconciler.decide(queuedAtMs = 5_000L, serverUpdatedAtMs = 5_001L),
        )
    }

    @Test
    fun invalidQueuedTimestampIsDropped() {
        assertEquals(SyncDecision.DropStale, ProgressReconciler.decide(queuedAtMs = 0L, serverUpdatedAtMs = 0L))
        assertEquals(SyncDecision.DropStale, ProgressReconciler.decide(queuedAtMs = -5L, serverUpdatedAtMs = 100L))
    }

    @Test
    fun planOrdersOldestFirstAndUsesServerTimestamps() {
        val entries = listOf(
            queued(SyncSpace.Read, 7, 3_000L),
            queued(SyncSpace.Watch, 2, 1_000L),
            queued(SyncSpace.Watch, 1, 2_000L),
        )
        val serverTimes = mapOf(
            (SyncSpace.Read to 7L) to 10_000L, // server much newer → drop
            (SyncSpace.Watch to 2L) to 500L, // queued newer → post
            (SyncSpace.Watch to 1L) to 2_000L, // equal → post
        )
        val plan = ProgressReconciler.plan(entries) { serverTimes[it.space to it.entryId] ?: 0L }
        assertEquals(3, plan.size)
        // Oldest queued_at first.
        assertEquals(listOf(1_000L, 2_000L, 3_000L), plan.map { it.queued.queuedAt })
        assertEquals(SyncDecision.PostQueued, plan[0].decision)
        assertEquals(500L, plan[0].serverUpdatedAt)
        assertEquals(SyncDecision.PostQueued, plan[1].decision)
        assertEquals(SyncDecision.DropStale, plan[2].decision)
        assertEquals(10_000L, plan[2].serverUpdatedAt)
    }

    @Test
    fun planNeverOverwritesNewerServerTimestamp() {
        val pending = listOf(
            queued(SyncSpace.Watch, 42, queuedAt = 20_000L),
            queued(SyncSpace.Read, 9, queuedAt = 20_000L),
        )
        // Another device watched item 42 later (server ts 60_000); work 9 only
        // has old server progress (ts 10_000) so the offline read should win.
        val plan = ProgressReconciler.plan(pending) { entry ->
            when {
                entry.space == SyncSpace.Watch && entry.entryId == 42L -> 60_000L
                entry.space == SyncSpace.Read && entry.entryId == 9L -> 10_000L
                else -> 0L
            }
        }
        val watch = plan.first { it.queued.space == SyncSpace.Watch }
        val read = plan.first { it.queued.space == SyncSpace.Read }
        assertEquals(SyncDecision.DropStale, watch.decision)
        assertEquals(SyncDecision.PostQueued, read.decision)
    }

    @Test
    fun dedupeKeepsNewestEntryPerSpaceAndEntryId() {
        val entries = listOf(
            queued(SyncSpace.Watch, 1, 1_000L, payloadJson = "old"),
            queued(SyncSpace.Read, 1, 1_500L, payloadJson = "read"),
            queued(SyncSpace.Watch, 1, 3_000L, payloadJson = "new"),
            queued(SyncSpace.Watch, 2, 2_000L, payloadJson = "other"),
        )
        val deduped = ProgressReconciler.dedupe(entries)
        assertEquals(3, deduped.size)
        assertEquals(listOf(1_500L, 2_000L, 3_000L), deduped.map { it.queuedAt })
        val watchOne = deduped.first { it.space == SyncSpace.Watch && it.entryId == 1L }
        assertEquals("new", watchOne.payloadJson)
        val readOne = deduped.first { it.space == SyncSpace.Read && it.entryId == 1L }
        assertEquals("read", readOne.payloadJson)
    }

    @Test
    fun dedupeKeepsLatestOnEqualTimestamps() {
        val entries = listOf(
            queued(SyncSpace.Watch, 1, 1_000L, payloadJson = "first"),
            queued(SyncSpace.Watch, 1, 1_000L, payloadJson = "second"),
        )
        val deduped = ProgressReconciler.dedupe(entries)
        assertEquals(1, deduped.size)
        assertEquals("second", deduped.first().payloadJson)
    }

    @Test
    fun watchPayloadCodecRoundTrips() {
        val update = WatchProgressUpdate(positionMs = 123_456L, durationMs = 2_400_000L, watched = true)
        val json = QueuedProgressCodec.encodeWatch(update)
        assertTrue(json.contains("position_ms"))
        val decoded = QueuedProgressCodec.decodeWatch(json)
        assertNotNull(decoded)
        assertEquals(update, decoded)
        assertNull(QueuedProgressCodec.decodeWatch("not-json"))
        assertNull(QueuedProgressCodec.decodeWatch(""))
    }

    @Test
    fun readPayloadCodecRoundTrips() {
        val update = ReadProgressUpdate(
            chapterIdx = 3L,
            blockIdx = 12L,
            charOffset = 240L,
            pct = 0.42,
            pageIdx = 7L,
            clientUpdatedAt = 99_000L,
            forceReset = true,
        )
        val json = QueuedProgressCodec.encodeRead(update)
        assertTrue(json.contains("client_updated_at"))
        assertTrue(json.contains("force_reset"))
        val decoded = QueuedProgressCodec.decodeRead(json)
        assertNotNull(decoded)
        assertEquals(update, decoded)
        val minimal = QueuedProgressCodec.decodeRead("{\"chapter_idx\":1,\"page_idx\":2}")
        assertNotNull(minimal)
        assertNull(minimal?.clientUpdatedAt)
        assertNull(minimal?.forceReset)
        assertNull(QueuedProgressCodec.decodeRead("{\"chapter_idx\":\"oops\"}"))
    }

    @Test
    fun readBatchPolicyFlushesEveryThreePagesOrForce() {
        assertFalse(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = 0, nowMs = 60_000L, lastFlushAtMs = 0L, scrollMode = false, force = false))
        assertFalse(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = 2, nowMs = 60_000L, lastFlushAtMs = 1_000L, scrollMode = false, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = ProgressBatchPolicy.READ_PAGE_BATCH_SIZE, nowMs = 2_000L, lastFlushAtMs = 1_000L, scrollMode = false, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = 0, nowMs = 1_000L, lastFlushAtMs = 1_000L, scrollMode = false, force = true))
    }

    @Test
    fun readScrollBatchPolicyFlushesEveryThreeBlocksOrInterval() {
        assertFalse(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = 1, nowMs = 14_999L, lastFlushAtMs = 0L, scrollMode = true, force = false))
        assertFalse(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = 2, nowMs = 20_000L, lastFlushAtMs = 5_001L, scrollMode = true, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = ProgressBatchPolicy.SCROLL_BLOCK_BATCH_SIZE, nowMs = 2_000L, lastFlushAtMs = 1_000L, scrollMode = true, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = 1, nowMs = 20_000L, lastFlushAtMs = 5_000L, scrollMode = true, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushRead(turnsSinceFlush = 0, nowMs = 1_000L, lastFlushAtMs = 1_000L, scrollMode = true, force = true))
    }

    @Test
    fun watchBatchPolicyThrottlesToIntervalOrForce() {
        assertTrue(ProgressBatchPolicy.shouldFlushWatch(nowMs = 1_000L, lastFlushAtMs = 0L, force = false))
        assertFalse(ProgressBatchPolicy.shouldFlushWatch(nowMs = 15_999L, lastFlushAtMs = 1_000L, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushWatch(nowMs = 16_000L, lastFlushAtMs = 1_000L, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushWatch(nowMs = 2_000L, lastFlushAtMs = 1_000L, force = true))
    }

    @Test
    fun serverOverwriteDetectionIsStrict() {
        assertFalse(ProgressBatchPolicy.isServerOverwrite(sentClientUpdatedAtMs = 0L, returnedUpdatedAtMs = 5_000L))
        assertFalse(ProgressBatchPolicy.isServerOverwrite(sentClientUpdatedAtMs = 5_000L, returnedUpdatedAtMs = 4_999L))
        assertFalse(ProgressBatchPolicy.isServerOverwrite(sentClientUpdatedAtMs = 5_000L, returnedUpdatedAtMs = 5_000L))
        assertTrue(ProgressBatchPolicy.isServerOverwrite(sentClientUpdatedAtMs = 5_000L, returnedUpdatedAtMs = 5_001L))
    }

    @Test
    fun applyReadProgressToCardScalesFractionToPercentageAndClamps() {
        val card = ReadWorkCard(id = 10L, title = "Book", progressPct = 0.0)
        val mid = OfflineStore.applyReadProgressToCard(
            card,
            ReadProgressDto(workId = 10L, chapterIdx = 2L, pct = 0.42, pageIdx = 5L, updatedAt = 10_000L),
        )
        assertEquals(42.0, mid.progressPct, 0.0001)
        assertEquals(2L, mid.progress?.chapterIdx)
        val over = OfflineStore.applyReadProgressToCard(
            card,
            ReadProgressDto(workId = 10L, pct = 1.5, updatedAt = 10_000L),
        )
        assertEquals(100.0, over.progressPct, 0.0001)
        val under = OfflineStore.applyReadProgressToCard(
            card,
            ReadProgressDto(workId = 10L, pct = -0.2, updatedAt = 10_000L),
        )
        assertEquals(0.0, under.progressPct, 0.0001)
    }

    @Test
    fun effectiveClientTimestampPrefersPositiveClientUpdatedAt() {
        assertEquals(12_000L, ProgressReconciler.effectiveClientTimestamp(clientUpdatedAt = 12_000L, queuedAt = 20_000L))
        assertEquals(20_000L, ProgressReconciler.effectiveClientTimestamp(clientUpdatedAt = null, queuedAt = 20_000L))
        assertEquals(20_000L, ProgressReconciler.effectiveClientTimestamp(clientUpdatedAt = 0L, queuedAt = 20_000L))
        assertEquals(20_000L, ProgressReconciler.effectiveClientTimestamp(clientUpdatedAt = -5L, queuedAt = 20_000L))
    }

    @Test
    fun removePendingPredicateProtectsNewerInFlightWrites() {
        assertTrue(ProgressReconciler.shouldRemovePending(existingQueuedAt = 9_999L, maxQueuedAt = 10_000L))
        assertTrue(ProgressReconciler.shouldRemovePending(existingQueuedAt = 10_000L, maxQueuedAt = 10_000L))
        assertFalse(ProgressReconciler.shouldRemovePending(existingQueuedAt = 10_001L, maxQueuedAt = 10_000L))
    }

    @Test
    fun watchFiveSecondTickDoesNotFlushEvenWithLargeSeek() {
        // Regression test for the old `moved < 3_000L && elapsed < 15_000L` bug.
        assertFalse(ProgressBatchPolicy.shouldFlushWatch(nowMs = 6_000L, lastFlushAtMs = 1_000L, force = false))
        assertFalse(ProgressBatchPolicy.shouldFlushWatch(nowMs = 11_000L, lastFlushAtMs = 1_000L, force = false))
        assertTrue(ProgressBatchPolicy.shouldFlushWatch(nowMs = 16_000L, lastFlushAtMs = 1_000L, force = false))
    }

    @Test
    fun emptyFlushResultHasNoWork() {
        val result = SyncFlushResult()
        assertFalse(result.didWork)
        assertEquals(0, result.remaining)
        assertTrue(SyncFlushResult(replayed = 1).didWork)
    }
}
