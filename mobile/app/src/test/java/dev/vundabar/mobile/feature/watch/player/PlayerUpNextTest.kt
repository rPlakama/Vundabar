package dev.vundabar.mobile.feature.watch.player

import dev.vundabar.mobile.core.network.dto.WatchChapterDto
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchItemKind
import dev.vundabar.mobile.core.network.dto.WatchSegmentDto
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerUpNextTest {

    @Test
    fun outroSegmentTakesPriorityAndRespectsMaxLead() {
        val duration = 1_440_000L // 24 min
        val segments = listOf(WatchSegmentDto(kind = "outro", startMs = 1_350_000L, endMs = 1_440_000L))
        assertEquals(1_350_000L, PlayerUpNextLogic.triggerStartMs(duration, segments, emptyList()))

        val veryEarlyOutro = listOf(WatchSegmentDto(kind = "outro", startMs = 1_000_000L, endMs = 1_440_000L))
        assertEquals(duration - PlayerUpNextLogic.PRE_END_MAX_LEAD_MS, PlayerUpNextLogic.triggerStartMs(duration, veryEarlyOutro, emptyList()))
    }

    @Test
    fun endingChapterFallbackTriggersWhenNoOutroSegment() {
        val duration = 1_200_000L // 20 min
        val chapters = listOf(
            WatchChapterDto(startMs = 0L, title = "Opening"),
            WatchChapterDto(startMs = 1_110_000L, title = "End Credits"),
        )
        assertEquals(1_110_000L, PlayerUpNextLogic.triggerStartMs(duration, emptyList(), chapters))
    }

    @Test
    fun fallbackTriggersAtThirtySecondsBeforeEnd() {
        val duration = 300_000L // 5 min
        assertEquals(270_000L, PlayerUpNextLogic.triggerStartMs(duration, emptyList(), emptyList()))
        assertNull(PlayerUpNextLogic.computePreEndProgress(269_999L, duration, emptyList(), emptyList()))
        val mid = PlayerUpNextLogic.computePreEndProgress(285_000L, duration, emptyList(), emptyList())
        assertNotNull(mid)
        assertEquals(0.5f, mid!!, 0.01f)
    }

    @Test
    fun shortClipsSkipPreEndBanner() {
        assertNull(PlayerUpNextLogic.triggerStartMs(45_000L, emptyList(), emptyList()))
        assertNull(PlayerUpNextLogic.computePreEndProgress(40_000L, 45_000L, emptyList(), emptyList()))
    }

    @Test
    fun episodeLabelFormatsCodeAndTitle() {
        val ep = WatchItemCard(
            id = 42L,
            kind = WatchItemKind.Episode,
            seasonNumber = 1,
            episodeNumber = 3,
            title = "Departure",
        )
        assertEquals("S01E03 · Departure", PlayerUpNextLogic.episodeLabel(ep))
    }

    @Test
    fun orientationModeTogglesBetweenLandscapeAndAuto() {
        assertEquals(PlayerOrientationMode.Auto, PlayerOrientationMode.Landscape.toggled())
        assertEquals(PlayerOrientationMode.Landscape, PlayerOrientationMode.Auto.toggled())
        assertTrue(PlayerUpNextLogic.isEndingChapterTitle("Ending"))
        assertTrue(PlayerUpNextLogic.isEndingChapterTitle("ED 1"))
        assertFalse(PlayerUpNextLogic.isEndingChapterTitle("Opening"))
    }
}
