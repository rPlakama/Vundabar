package dev.vundabar.mobile.feature.watch.player

import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerSubtitleSelectionTest {

    private fun track(
        index: Int,
        language: String,
        isDefault: Boolean = false,
        isForced: Boolean = false,
        requiresBurnIn: Boolean = false,
    ) = SubtitleTrackDto(
        index = index,
        language = language,
        codec = if (requiresBurnIn) "hdmv_pgs_subtitle" else "subrip",
        isDefault = isDefault,
        isForced = isForced,
        requiresBurnIn = requiresBurnIn,
        url = "/api/v1/watch/subtitles/1/$index",
    )

    private fun plan(tracks: List<SubtitleTrackDto>) =
        PlaybackInfo(itemId = 1L, mediaFileId = 1L, subtitleTracks = tracks)

    @Test
    fun defaultSelectionSkipsImageTracksAndPicksTextFallback() {
        val imageDefault = track(1, "eng", isDefault = true, requiresBurnIn = true)
        val textForced = track(2, "eng", isForced = true)
        val selected = PlayerMediaFactory.defaultSubtitle(
            plan(listOf(imageDefault, textForced)),
            SubtitleSelectionMode.Default,
            "",
        )
        assertEquals(2, selected?.index)
    }

    @Test
    fun alwaysModeNeverAutoSelectsImageSubtitle() {
        val imageDefault = track(1, "eng", isDefault = true, requiresBurnIn = true)
        val selected = PlayerMediaFactory.defaultSubtitle(
            plan(listOf(imageDefault)),
            SubtitleSelectionMode.Always,
            "",
        )
        assertNull(selected)
    }

    @Test
    fun preferredLanguageWinsAmongTextTracks() {
        val englishDefault = track(1, "eng", isDefault = true)
        val portuguese = track(2, "por")
        val selected = PlayerMediaFactory.defaultSubtitle(
            plan(listOf(englishDefault, portuguese)),
            SubtitleSelectionMode.Default,
            "pt",
        )
        assertEquals(2, selected?.index)
    }

    @Test
    fun burnInPlanChangeOnlyWhenEitherSideNeedsIt() {
        val textA = track(1, "eng")
        val textB = track(2, "spa")
        val image = track(3, "eng", requiresBurnIn = true)
        assertFalse(PlayerMediaFactory.requiresBurnInPlanChange(textA, textB))
        assertFalse(PlayerMediaFactory.requiresBurnInPlanChange(null, textA))
        assertFalse(PlayerMediaFactory.requiresBurnInPlanChange(textA, null))
        assertTrue(PlayerMediaFactory.requiresBurnInPlanChange(textA, image))
        assertTrue(PlayerMediaFactory.requiresBurnInPlanChange(image, null))
        assertTrue(PlayerMediaFactory.requiresBurnInPlanChange(null, image))
    }

    @Test
    fun languageTagsMatchAcrossIsoCodesRegionsAndNames() {
        assertTrue(LanguageTags.matches("por", "pt"))
        assertTrue(LanguageTags.matches("pt-BR", "Portuguese"))
        assertTrue(LanguageTags.matches("eng", "en-US"))
        assertTrue(LanguageTags.matches("jpn", "Japanese"))
        assertFalse(LanguageTags.matches("eng", "pt"))
        assertFalse(LanguageTags.matches(null, "en"))
        assertFalse(LanguageTags.matches("eng", ""))
    }

    @Test
    fun sideLoadedSubtitleIdsAreStableAndUnique() {
        assertEquals("vundabar-subtitle:2", PlayerMediaFactory.sideLoadedSubtitleId(2))
        assertNotEquals(
            PlayerMediaFactory.sideLoadedSubtitleId(2),
            PlayerMediaFactory.sideLoadedSubtitleId(3),
        )
    }

    @Test
    fun mergedMedia3SideLoadedSubtitleIdsMatchOnlyPositiveChildPeriods() {
        val trackId = PlayerMediaFactory.sideLoadedSubtitleId(2)
        assertTrue(PlayerTrackSelection.matchesSideLoadedSubtitleId(trackId, trackId))
        assertTrue(PlayerTrackSelection.matchesSideLoadedSubtitleId("1:$trackId", trackId))
        assertTrue(PlayerTrackSelection.matchesSideLoadedSubtitleId("12:$trackId", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId("0:$trackId", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId("01:$trackId", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId("-1:$trackId", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId("abc:$trackId", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId(":$trackId", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId("1:vundabar-subtitle:20", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId("1:vundabar-subtitle:3", trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId(null, trackId))
        assertFalse(PlayerTrackSelection.matchesSideLoadedSubtitleId("", trackId))
    }
}
