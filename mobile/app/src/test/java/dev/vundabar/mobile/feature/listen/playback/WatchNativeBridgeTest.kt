package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.auth.AuthMode
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.network.dto.HlsInfoDto
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.PlaybackTier
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.core.rust.RustQueueCodec
import dev.vundabar.mobile.feature.watch.player.PlayerMediaFactory
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Watch native-path contract tests: the single-item queue command built from a
 * Watch playback plan, the snapshot mapping used by the poll loop (`loading` /
 * `error` states, ended detection, queue fields) and safe degradation when the
 * native library/handle is unavailable.
 */
class WatchNativeBridgeTest {
    private val apiKeyCreds = ServerCredentials(
        baseUrl = "https://media.example",
        authMode = AuthMode.ApiKey,
        apiKey = "vnd_watch",
    )

    private fun directPlan() = PlaybackInfo(
        itemId = 7L,
        mediaFileId = 70L,
        tier = PlaybackTier.DirectPlay,
        durationMs = 1_500_000L,
        directUrl = "/api/v1/watch/stream/direct/70",
        sessionId = "sess-direct",
        hlsStartMs = 12_000L,
    )

    private fun hlsPlan() = PlaybackInfo(
        itemId = 9L,
        mediaFileId = 99L,
        tier = PlaybackTier.Remux,
        durationMs = 1_440_000L,
        hls = HlsInfoDto(
            sessionId = "sess-hls",
            playlistUrl = "/api/v1/watch/hls/sess-hls/index.m3u8",
            codecs = "avc1.640028,mp4a.40.2",
        ),
        hlsStartMs = 60_000L,
    )

    @Test
    fun directWatchPlanBuildsSingleItemQueueCommandWithAuthAndResolvedUrls() {
        val command = PlayerMediaFactory.buildRustWatchQueueCommand(
            itemId = 7L,
            playback = directPlan(),
            localFilePath = null,
            credentials = apiKeyCreds,
            startPositionMs = 42_000L,
            preferSoftwareDecode = true,
            title = "Pilot",
            artist = "Show",
            album = "S01",
            coverUrl = "/api/v1/watch/artwork/7/poster",
        )
        assertNotNull(command)
        command!!
        assertEquals("set_queue", command.action)
        assertEquals(0, command.startIndex)
        assertFalse(command.shuffle!!)
        assertEquals("off", command.repeat)
        assertTrue(command.autoplay!!)
        val item = command.items!!.single()
        assertEquals(7L, item.itemId)
        assertEquals("https://media.example/api/v1/watch/stream/direct/70", item.url)
        assertEquals("https://media.example/api/v1/watch/artwork/7/poster", item.coverUrl)
        assertFalse(item.isHls)
        assertFalse(item.isLocalFile)
        assertEquals("Pilot", item.title)
        assertEquals("Show", item.artist)
        assertEquals("S01", item.album)
        assertEquals(1_500_000L, item.durationMs)
        assertEquals("direct_play", item.tier)
        assertEquals("sess-direct", item.sessionId)
        assertEquals(42_000L, item.startPositionMs)
        assertEquals(12_000L, item.hlsStartMs)
        assertTrue(item.preferSoftwareDecode)
        assertEquals("https://media.example", item.baseUrl)
        assertEquals("Authorization", item.authHeaderName)
        assertEquals("Bearer vnd_watch", item.authHeaderValue)
        assertNull(item.csrfToken)

        val json = RustQueueCodec.json.parseToJsonElement(RustQueueCodec.encodeCommand(command)).jsonObject
        assertEquals("set_queue", json["action"]!!.jsonPrimitive.content)
        assertTrue(json["autoplay"]!!.jsonPrimitive.boolean)
        val itemJson = json["items"]!!.jsonArray.single().jsonObject
        assertEquals("https://media.example/api/v1/watch/stream/direct/70", itemJson["url"]!!.jsonPrimitive.content)
        assertEquals("Pilot", itemJson["title"]!!.jsonPrimitive.content)
        assertEquals(1_500_000L, itemJson["duration_ms"]!!.jsonPrimitive.long)
        assertFalse(itemJson["is_hls"]!!.jsonPrimitive.boolean)
        assertEquals(12_000L, itemJson["hls_start_ms"]!!.jsonPrimitive.long)
    }

    @Test
    fun hlsWatchPlanCarriesCodecsSessionTierAndHlsStart() {
        val command = PlayerMediaFactory.buildRustWatchQueueCommand(
            itemId = 9L,
            playback = hlsPlan(),
            localFilePath = null,
            credentials = apiKeyCreds,
            startPositionMs = 0L,
            preferSoftwareDecode = false,
        )
        val item = command!!.items!!.single()
        assertEquals("https://media.example/api/v1/watch/hls/sess-hls/index.m3u8", item.url)
        assertTrue(item.isHls)
        assertFalse(item.isLocalFile)
        assertEquals("remux", item.tier)
        assertEquals("avc1.640028,mp4a.40.2", item.codecs)
        assertEquals("sess-hls", item.sessionId)
        assertEquals(60_000L, item.hlsStartMs)
        assertEquals(0L, item.startPositionMs)
        assertEquals(1_440_000L, item.durationMs)
        assertFalse(item.preferSoftwareDecode)
        assertNull(item.coverUrl)
    }

    @Test
    fun offlineWatchFileBuildsLocalQueueItemWithoutAuthOrBaseUrl() {
        val command = PlayerMediaFactory.buildRustWatchQueueCommand(
            itemId = 11L,
            playback = PlaybackInfo(itemId = 11L, durationMs = 1_200_000L),
            localFilePath = "/data/user/0/dev.vundabar.mobile/files/offline/ep1.mkv",
            credentials = apiKeyCreds,
            startPositionMs = 90_000L,
            preferSoftwareDecode = true,
            title = "Offline Episode",
        )
        val item = command!!.items!!.single()
        assertEquals("/data/user/0/dev.vundabar.mobile/files/offline/ep1.mkv", item.url)
        assertTrue(item.isLocalFile)
        assertFalse(item.isHls)
        assertEquals("offline_direct_play", item.tier)
        assertEquals(1_200_000L, item.durationMs)
        assertEquals(90_000L, item.startPositionMs)
        assertNull(item.baseUrl)
        assertNull(item.authHeaderName)
        assertNull(item.authHeaderValue)
        assertNull(item.csrfToken)
        assertNull(item.coverUrl)
        assertEquals("Offline Episode", item.title)
    }

    @Test
    fun watchQueueBuildersReturnNullWithoutPlayableSource() {
        assertNull(
            PlayerMediaFactory.buildRustWatchQueueCommand(
                itemId = 1L,
                playback = null,
                localFilePath = null,
                credentials = apiKeyCreds,
                startPositionMs = 0L,
                preferSoftwareDecode = false,
            ),
        )
        assertNull(
            PlayerMediaFactory.buildRustQueueItem(
                itemId = 1L,
                playback = PlaybackInfo(itemId = 1L, tier = PlaybackTier.DirectPlay),
                localFilePath = null,
                credentials = apiKeyCreds,
                startPositionMs = 0L,
                preferSoftwareDecode = false,
            ),
        )
    }

    @Test
    fun nativeWatchSnapshotMapsTransportStates() {
        val playing = PlayerMediaFactory.nativeWatchSnapshot(
            RustPlayerSnapshot(
                state = "playing",
                positionMs = 12_345L,
                durationMs = 1_500_000L,
                bufferedAheadMs = 9_000L,
                queueIndex = 0,
                queueLen = 1,
                isAudioOnly = false,
                error = null,
            ),
            fallbackDurationMs = 1_000_000L,
        )
        assertTrue(playing.isPlaying)
        assertFalse(playing.isBuffering)
        assertFalse(playing.isEnded)
        assertEquals(12_345L, playing.positionMs)
        assertEquals(1_500_000L, playing.durationMs)
        assertEquals(9_000L, playing.bufferedAheadMs)
        assertNull(playing.error)
        assertEquals(0, playing.queueIndex)
        assertEquals(1, playing.queueLen)

        for (engineState in listOf("buffering", "loading", "opening")) {
            val mapped = PlayerMediaFactory.nativeWatchSnapshot(RustPlayerSnapshot(state = engineState))
            assertTrue("$engineState buffers", mapped.isBuffering)
            assertFalse(mapped.isPlaying)
            assertFalse(mapped.isEnded)
        }
        for (engineState in listOf("paused", "idle")) {
            val mapped = PlayerMediaFactory.nativeWatchSnapshot(RustPlayerSnapshot(state = engineState))
            assertFalse(mapped.isPlaying)
            assertFalse(mapped.isBuffering)
            assertFalse(mapped.isEnded)
        }
        val ended = PlayerMediaFactory.nativeWatchSnapshot(
            RustPlayerSnapshot(state = "ended", positionMs = 1_500_000L, durationMs = 1_500_000L, queueIndex = 0, queueLen = 1),
        )
        assertTrue(ended.isEnded)
        assertFalse(ended.isPlaying)
        assertFalse(ended.isBuffering)
        assertEquals(1_500_000L, ended.positionMs)
    }

    @Test
    fun nativeWatchSnapshotMapsErrorStateDurationFallbackAndClampsNegatives() {
        val withMessage = PlayerMediaFactory.nativeWatchSnapshot(
            RustPlayerSnapshot(state = "error", error = "decoder init failed", positionMs = -5L, bufferedAheadMs = -1L),
            fallbackDurationMs = 1_234_000L,
        )
        assertEquals("decoder init failed", withMessage.error)
        assertFalse(withMessage.isPlaying)
        assertFalse(withMessage.isBuffering)
        assertEquals(0L, withMessage.positionMs)
        assertEquals(0L, withMessage.bufferedAheadMs)
        assertEquals(1_234_000L, withMessage.durationMs)

        val withoutMessage = PlayerMediaFactory.nativeWatchSnapshot(RustPlayerSnapshot(state = "error", error = "  "))
        assertEquals("Playback error", withoutMessage.error)
        assertEquals(0L, withoutMessage.durationMs)

        val withDuration = PlayerMediaFactory.nativeWatchSnapshot(
            RustPlayerSnapshot(state = "playing", durationMs = 2_000_000L),
            fallbackDurationMs = 1_000_000L,
        )
        assertEquals(2_000_000L, withDuration.durationMs)

        val errorWhilePlaying = PlayerMediaFactory.nativeWatchSnapshot(
            RustPlayerSnapshot(state = "playing", error = "soft warning", queueIndex = 0, queueLen = 1),
        )
        assertTrue(errorWhilePlaying.isPlaying)
        assertEquals("soft warning", errorWhilePlaying.error)
    }

    @Test
    fun openAndReplayNativeWatchDegradeWithoutHandleOrLibrary() {
        assertFalse(
            PlayerMediaFactory.openNativeWatch(
                handle = 0L,
                itemId = 7L,
                playback = directPlan(),
                localFilePath = null,
                credentials = apiKeyCreds,
                startPositionMs = 0L,
                preferSoftwareDecode = false,
                rate = 1f,
            ),
        )
        assertFalse(PlayerMediaFactory.replayNativeWatch(0L))
        // JVM tests have no `libvundabar_mobile_core.so`; an unknown handle must return false, never throw.
        assertFalse(
            PlayerMediaFactory.openNativeWatch(
                handle = 123L,
                itemId = 7L,
                playback = directPlan(),
                localFilePath = null,
                credentials = apiKeyCreds,
                startPositionMs = 0L,
                preferSoftwareDecode = false,
                rate = 1f,
                title = "Pilot",
            ),
        )
        assertFalse(PlayerMediaFactory.replayNativeWatch(123L))
    }
}
