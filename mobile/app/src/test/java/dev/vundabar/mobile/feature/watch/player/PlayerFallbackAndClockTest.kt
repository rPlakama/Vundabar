package dev.vundabar.mobile.feature.watch.player

import dev.vundabar.mobile.core.auth.AuthMode
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.network.dto.HlsInfoDto
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.PlaybackTier
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerFallbackAndClockTest {

    @Test
    fun fallbackLadderWalksOnlineAndStopsAtSwTranscode() {
        val r1 = PlayerMediaFactory.nextFallbackRung(PlaybackFallbackRung.DirectPlayHw, isLocalFile = false)
        assertEquals(PlaybackFallbackRung.DirectPlaySw, r1)
        val r2 = PlayerMediaFactory.nextFallbackRung(r1!!, isLocalFile = false)
        assertEquals(PlaybackFallbackRung.HlsRemux, r2)
        val r3 = PlayerMediaFactory.nextFallbackRung(r2!!, isLocalFile = false)
        assertEquals(PlaybackFallbackRung.HlsHwTranscode, r3)
        val r4 = PlayerMediaFactory.nextFallbackRung(r3!!, isLocalFile = false)
        assertEquals(PlaybackFallbackRung.HlsSwTranscode, r4)
        assertNull(PlayerMediaFactory.nextFallbackRung(r4!!, isLocalFile = false))
    }

    @Test
    fun fallbackLadderForOfflineFilesOnlyStepsToSwDecode() {
        assertEquals(
            PlaybackFallbackRung.DirectPlaySw,
            PlayerMediaFactory.nextFallbackRung(PlaybackFallbackRung.DirectPlayHw, isLocalFile = true),
        )
        assertNull(PlayerMediaFactory.nextFallbackRung(PlaybackFallbackRung.DirectPlaySw, isLocalFile = true))
    }

    @Test
    fun computeAbsolutePositionAddsHlsOffsetAndClamps() {
        assertEquals(
            135_000L,
            PlayerMediaFactory.computeAbsolutePositionMs(
                isHls = true,
                hlsStartMs = 120_000L,
                playerPositionMs = 15_000L,
                durationMs = 300_000L,
            ),
        )
        assertEquals(
            300_000L,
            PlayerMediaFactory.computeAbsolutePositionMs(
                isHls = true,
                hlsStartMs = 290_000L,
                playerPositionMs = 30_000L,
                durationMs = 300_000L,
            ),
        )
        assertEquals(
            42_000L,
            PlayerMediaFactory.computeAbsolutePositionMs(
                isHls = false,
                hlsStartMs = 120_000L,
                playerPositionMs = 42_000L,
                durationMs = 300_000L,
            ),
        )
    }

    @Test
    fun shouldReportProgressBlocksZeroWipeAfterError() {
        assertFalse(
            PlayerMediaFactory.shouldReportProgress(
                positionMs = 0L,
                durationMs = 180_000L,
                hadPlaybackError = true,
                lastKnownGoodPositionMs = 45_000L,
            ),
        )
        assertTrue(
            PlayerMediaFactory.shouldReportProgress(
                positionMs = 48_000L,
                durationMs = 180_000L,
                hadPlaybackError = false,
                lastKnownGoodPositionMs = 45_000L,
            ),
        )
    }

    @Test
    fun buildRustOpenRequestCoversOfflineAndHls() {
        val local = PlayerMediaFactory.buildRustOpenRequest(
            itemId = 7L,
            playback = null,
            localFilePath = "/data/offline/ep1.mkv",
            credentials = null,
            startPositionMs = 10_000L,
            preferSoftwareDecode = false,
        )
        assertNotNull(local)
        assertTrue(local!!.isLocalFile)
        assertFalse(local.isHls)
        assertEquals(10_000L, local.startPositionMs)

        val hlsPlan = PlaybackInfo(
            itemId = 9L,
            mediaFileId = 99L,
            tier = PlaybackTier.Remux,
            durationMs = 1_440_000L,
            hls = HlsInfoDto(
                sessionId = "sess-1",
                playlistUrl = "/api/v1/watch/hls/sess-1/index.m3u8",
                codecs = "avc1.640028,mp4a.40.2",
            ),
            hlsStartMs = 60_000L,
        )
        val creds = ServerCredentials(
            baseUrl = "https://vundabar.example",
            authMode = AuthMode.ApiKey,
            apiKey = "vnd_test_token",
        )
        val remote = PlayerMediaFactory.buildRustOpenRequest(
            itemId = 9L,
            playback = hlsPlan,
            localFilePath = null,
            credentials = creds,
            startPositionMs = 60_000L,
            preferSoftwareDecode = true,
        )
        assertNotNull(remote)
        assertTrue(remote!!.isHls)
        assertEquals("https://vundabar.example/api/v1/watch/hls/sess-1/index.m3u8", remote.url)
        assertEquals("Authorization", remote.authHeaderName)
        assertEquals(60_000L, remote.hlsStartMs)
        assertTrue(remote.preferSoftwareDecode)
    }

    @Test
    fun nativeAndroidContainersIncludeMkvMp4Webm() {
        assertTrue(DeviceMediaCapabilities.NATIVE_ANDROID_CONTAINERS.contains("mkv"))
        assertTrue(DeviceMediaCapabilities.NATIVE_ANDROID_CONTAINERS.contains("mp4"))
        assertTrue(DeviceMediaCapabilities.NATIVE_ANDROID_CONTAINERS.contains("webm"))
    }
}
