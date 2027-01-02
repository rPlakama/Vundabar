package dev.vundabar.mobile.feature.watch.player

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Pure JVM coverage of the Compose/engine -> Media3 snapshot projection:
 * timeline metadata, native/fallback phase mapping, position clamping and
 * first-frame readiness.
 */
class WatchMedia3SnapshotMappingTest {
    private fun observation(
        positionMs: Long = 12_345L,
        durationMs: Long = 600_000L,
        bufferedAheadMs: Long = 30_000L,
        isPlaying: Boolean = true,
        isBuffering: Boolean = false,
        isEnded: Boolean = false,
        errorMessage: String? = null,
        fallbackActive: Boolean = false,
        playbackSpeed: Float = 1f,
        loadGeneration: Int = 0,
        planDurationMs: Long = 0L,
        baseUrl: String = "https://vb.example",
    ): WatchPlaybackObservation = WatchPlaybackObservation(
        positionMs = positionMs,
        durationMs = durationMs,
        bufferedAheadMs = bufferedAheadMs,
        isPlaying = isPlaying,
        isBuffering = isBuffering,
        isEnded = isEnded,
        errorMessage = errorMessage,
        fallbackActive = fallbackActive,
        playbackSpeed = playbackSpeed,
        loadGeneration = loadGeneration,
        planDurationMs = planDurationMs,
        baseUrl = baseUrl,
    )

    @Test
    fun mapsEpisodeMetadataAndNativeObservation() {
        val snapshot = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(previousEpisodeId = 41L, nextEpisodeId = 43L),
            raw = testRustSnapshot(),
            observation = observation(playbackSpeed = 1.5f, loadGeneration = 7),
        )

        assertEquals(42L, snapshot.itemId)
        assertTrue(snapshot.hasMedia)
        assertEquals(7, snapshot.loadGeneration)
        assertEquals("The Long Night", snapshot.title)
        assertEquals("Winterfall · S01E02", snapshot.artist)
        assertEquals("", snapshot.album)
        assertEquals("https://vb.example/api/v1/watch/items/42/poster", snapshot.artworkUrl)
        assertEquals(600_000L, snapshot.durationMs)
        assertEquals(12_345L, snapshot.positionMs)
        assertEquals(30_000L, snapshot.bufferedAheadMs)
        assertEquals(1.5f, snapshot.playbackSpeed)
        assertEquals(WatchEnginePhase.Ready, snapshot.phase)
        assertTrue(snapshot.isPlaying)
        assertNull(snapshot.errorMessage)
        assertEquals(1920, snapshot.videoWidth)
        assertEquals(1080, snapshot.videoHeight)
        assertTrue(snapshot.surfaceAttached)
        assertFalse(snapshot.isAudioOnly)
        assertTrue(snapshot.hasPreviousEpisode)
        assertTrue(snapshot.hasNextEpisode)
        assertTrue("surface + video + ready must arm the first-frame signal", snapshot.firstFrameReady)
    }

    @Test
    fun metadataFallsBackToNativeQueueFieldsAndKeepsAbsoluteArtwork() {
        val snapshot = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = null,
            raw = testRustSnapshot(
                positionMs = 5_000L,
                durationMs = 60_000L,
                currentTitle = "Raw Title",
                currentArtist = "Raw Artist",
                currentAlbum = "Raw Album",
                currentCoverUrl = "https://cdn.example/cover.jpg",
            ),
            observation = observation(positionMs = 90_000L, durationMs = 0L, isPlaying = true),
        )

        assertTrue(snapshot.hasMedia)
        assertEquals("Raw Title", snapshot.title)
        assertEquals("Raw Artist", snapshot.artist)
        assertEquals("Raw Album", snapshot.album)
        assertEquals("https://cdn.example/cover.jpg", snapshot.artworkUrl)
        assertEquals("native duration fallback", 60_000L, snapshot.durationMs)
        assertEquals("position clamps to duration", 60_000L, snapshot.positionMs)
        assertEquals(WatchEnginePhase.Ready, snapshot.phase)
        assertFalse(snapshot.hasPreviousEpisode)
        assertFalse(snapshot.hasNextEpisode)
    }

    @Test
    fun relativeArtworkResolvesAgainstBaseUrlAndDetailWinsOverRaw() {
        val fromDetail = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(posterUrl = "/poster.jpg"),
            raw = testRustSnapshot(currentCoverUrl = "https://raw.example/x.jpg"),
            observation = observation(baseUrl = "https://vb.example/"),
        )
        assertEquals("https://vb.example/poster.jpg", fromDetail.artworkUrl)

        val fromRaw = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(posterUrl = null),
            raw = testRustSnapshot(currentCoverUrl = "/rel.jpg"),
            observation = observation(baseUrl = "https://vb.example"),
        )
        assertEquals("https://vb.example/rel.jpg", fromRaw.artworkUrl)

        val noArtwork = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(posterUrl = null),
            raw = testRustSnapshot(currentCoverUrl = null),
            observation = observation(baseUrl = "https://vb.example"),
        )
        assertNull(noArtwork.artworkUrl)
    }

    @Test
    fun rawStateMapsToPhaseTable() {
        data class Case(
            val rawState: String?,
            val raw: Boolean,
            val isPlaying: Boolean = false,
            val isBuffering: Boolean = false,
            val isEnded: Boolean = false,
            val error: String? = null,
            val fallbackActive: Boolean = false,
            val expected: WatchEnginePhase,
            val expectedPlaying: Boolean = false,
            val expectedFirstFrame: Boolean = false,
        )

        val cases = listOf(
            Case(rawState = "idle", raw = true, expected = WatchEnginePhase.Idle),
            Case(rawState = "loading", raw = true, expected = WatchEnginePhase.Buffering),
            Case(rawState = "opening", raw = true, expected = WatchEnginePhase.Buffering),
            Case(rawState = "buffering", raw = true, expected = WatchEnginePhase.Buffering),
            Case(rawState = "playing", raw = true, expected = WatchEnginePhase.Ready, expectedPlaying = true, expectedFirstFrame = true),
            Case(rawState = "paused", raw = true, expected = WatchEnginePhase.Ready, expectedFirstFrame = true),
            Case(rawState = "ended", raw = true, expected = WatchEnginePhase.Ended),
            Case(rawState = "error", raw = true, expected = WatchEnginePhase.Idle),
            Case(rawState = "playing", raw = true, isEnded = true, expected = WatchEnginePhase.Ended),
            Case(rawState = "playing", raw = true, error = "Decoder died", expected = WatchEnginePhase.Error),
            Case(rawState = "playing", raw = true, isBuffering = true, expected = WatchEnginePhase.Buffering),
            Case(rawState = null, raw = false, fallbackActive = true, expected = WatchEnginePhase.Ready),
            Case(rawState = null, raw = false, fallbackActive = true, isPlaying = true, expected = WatchEnginePhase.Ready, expectedPlaying = true),
            Case(rawState = null, raw = false, fallbackActive = true, isBuffering = true, expected = WatchEnginePhase.Buffering),
            Case(rawState = null, raw = false, fallbackActive = true, isEnded = true, expected = WatchEnginePhase.Ended),
            Case(rawState = null, raw = false, fallbackActive = true, error = "boom", expected = WatchEnginePhase.Error),
            Case(rawState = null, raw = false, isPlaying = true, expected = WatchEnginePhase.Ready, expectedPlaying = true),
            Case(rawState = null, raw = false, expected = WatchEnginePhase.Idle),
        )

        cases.forEach { case ->
            val raw = if (case.raw) {
                testRustSnapshot(state = case.rawState.orEmpty(), surfaceAttached = true)
            } else {
                null
            }
            val snapshot = buildWatchMedia3Snapshot(
                itemId = 42L,
                detail = testWatchDetail(),
                raw = raw,
                observation = observation(
                    isPlaying = case.isPlaying,
                    isBuffering = case.isBuffering,
                    isEnded = case.isEnded,
                    errorMessage = case.error,
                    fallbackActive = case.fallbackActive,
                ),
            )
            val label = "state=${case.rawState} fallback=${case.fallbackActive} ended=${case.isEnded} buffering=${case.isBuffering} error=${case.error}"
            assertEquals(label, case.expected, snapshot.phase)
            assertEquals(label, case.expectedPlaying, snapshot.isPlaying)
            assertEquals(label, case.expectedFirstFrame, snapshot.firstFrameReady)
            assertEquals(label, case.error, snapshot.errorMessage)
        }
    }

    @Test
    fun firstFrameRequiresReadySurfaceAndVideoOrAudioOnly() {
        val playing = testWatchSnapshot(phase = WatchEnginePhase.Ready, isPlaying = true)
        assertTrue(playing.firstFrameReady)

        assertFalse("no surface attached", playing.copy(surfaceAttached = false).firstFrameReady)
        assertFalse("no video size", playing.copy(videoWidth = 0, videoHeight = 0).firstFrameReady)
        assertFalse("buffering is not ready", playing.copy(phase = WatchEnginePhase.Buffering).firstFrameReady)
        assertFalse("ended is not ready", playing.copy(phase = WatchEnginePhase.Ended).firstFrameReady)
        assertFalse("error is not ready", playing.copy(phase = WatchEnginePhase.Error).firstFrameReady)
        assertTrue(
            "audio-only media has no video size to wait for",
            playing.copy(videoWidth = 0, videoHeight = 0, isAudioOnly = true).firstFrameReady,
        )
    }

    @Test
    fun durationFallsBackThroughPlanAndRaw() {
        val fromPlan = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(),
            raw = testRustSnapshot(state = "loading", durationMs = 0L),
            observation = observation(durationMs = 0L, planDurationMs = 420_000L),
        )
        assertEquals(420_000L, fromPlan.durationMs)

        val fromRaw = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(),
            raw = testRustSnapshot(state = "loading", durationMs = 45_000L),
            observation = observation(durationMs = 0L, planDurationMs = 0L),
        )
        assertEquals(45_000L, fromRaw.durationMs)

        val fromObservation = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(),
            raw = testRustSnapshot(state = "loading", durationMs = 45_000L),
            observation = observation(durationMs = 123_456L),
        )
        assertEquals(123_456L, fromObservation.durationMs)
    }

    @Test
    fun positionAndSpeedAreSanitised() {
        val negative = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(),
            raw = testRustSnapshot(state = "playing", positionMs = -100L),
            observation = observation(positionMs = -500L, bufferedAheadMs = -10L, playbackSpeed = 0f),
        )
        assertEquals(0L, negative.positionMs)
        assertEquals(0L, negative.bufferedAheadMs)
        assertEquals("non-positive speed falls back to 1x", 1f, negative.playbackSpeed)

        val overflow = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(),
            raw = testRustSnapshot(state = "playing", durationMs = 600_000L),
            observation = observation(positionMs = 700_000L, durationMs = 600_000L, playbackSpeed = Float.NaN),
        )
        assertEquals(600_000L, overflow.positionMs)
        assertEquals(1f, overflow.playbackSpeed)

        val noDuration = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = testWatchDetail(),
            raw = testRustSnapshot(state = "playing", durationMs = 0L, positionMs = 9_000L),
            observation = observation(positionMs = 9_000L, durationMs = 0L),
        )
        assertEquals("unknown duration keeps position", 9_000L, noDuration.positionMs)
    }

    @Test
    fun noMediaWhenNothingObserved() {
        val snapshot = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = null,
            raw = null,
            observation = WatchPlaybackObservation(),
        )
        assertFalse(snapshot.hasMedia)
        assertEquals(WatchEnginePhase.Idle, snapshot.phase)
        assertEquals("", snapshot.title)
        assertNull(snapshot.artworkUrl)
        assertFalse(snapshot.isPlaying)
        assertFalse(snapshot.surfaceAttached)
        assertFalse(snapshot.hasPreviousEpisode)
        assertFalse(snapshot.hasNextEpisode)
        assertFalse(snapshot.firstFrameReady)
    }

    @Test
    fun planOnlyObservationStillMarksMediaAvailable() {
        val snapshot = buildWatchMedia3Snapshot(
            itemId = 42L,
            detail = null,
            raw = null,
            observation = observation(durationMs = 0L, planDurationMs = 300_000L, isPlaying = false),
        )
        assertTrue(snapshot.hasMedia)
        assertEquals(300_000L, snapshot.durationMs)
        assertEquals(WatchEnginePhase.Idle, snapshot.phase)
    }
}
