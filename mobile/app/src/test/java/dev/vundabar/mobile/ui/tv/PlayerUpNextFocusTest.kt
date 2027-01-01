package dev.vundabar.mobile.ui.tv

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PlayerUpNextFocusTest {

    @Test
    fun hasPlayerAuxiliary_includesUpNextBannerWhenUnlocked() {
        assertTrue(
            TvKeyMapper.hasPlayerAuxiliary(
                controlsLocked = false,
                hasError = false,
                upNextBannerVisible = true,
                hasSkipIntro = false,
                ended = false,
            ),
        )
        assertFalse(
            TvKeyMapper.hasPlayerAuxiliary(
                controlsLocked = true,
                hasError = true,
                upNextBannerVisible = true,
                hasSkipIntro = true,
                ended = true,
            ),
        )
        assertFalse(
            TvKeyMapper.hasPlayerAuxiliary(
                controlsLocked = false,
                hasError = false,
                upNextBannerVisible = false,
                hasSkipIntro = false,
                ended = false,
            ),
        )
    }

    @Test
    fun primaryPlayerAuxiliaryTarget_followsDeterministicPriority() {
        assertEquals(
            PlayerAuxiliaryTarget.ERROR_RETRY,
            TvKeyMapper.primaryPlayerAuxiliaryTarget(
                controlsLocked = false,
                hasError = true,
                upNextBannerVisible = true,
                hasSkipIntro = true,
                ended = true,
            ),
        )
        assertEquals(
            PlayerAuxiliaryTarget.UP_NEXT_START,
            TvKeyMapper.primaryPlayerAuxiliaryTarget(
                controlsLocked = false,
                hasError = false,
                upNextBannerVisible = true,
                hasSkipIntro = true,
                ended = true,
            ),
        )
        assertEquals(
            PlayerAuxiliaryTarget.SKIP_INTRO,
            TvKeyMapper.primaryPlayerAuxiliaryTarget(
                controlsLocked = false,
                hasError = false,
                upNextBannerVisible = false,
                hasSkipIntro = true,
                ended = true,
            ),
        )
        assertEquals(
            PlayerAuxiliaryTarget.ENDED_REPLAY,
            TvKeyMapper.primaryPlayerAuxiliaryTarget(
                controlsLocked = false,
                hasError = false,
                upNextBannerVisible = false,
                hasSkipIntro = false,
                ended = true,
            ),
        )
        assertNull(
            TvKeyMapper.primaryPlayerAuxiliaryTarget(
                controlsLocked = false,
                hasError = false,
                upNextBannerVisible = false,
                hasSkipIntro = false,
                ended = false,
            ),
        )
        assertNull(
            TvKeyMapper.primaryPlayerAuxiliaryTarget(
                controlsLocked = true,
                hasError = true,
                upNextBannerVisible = true,
                hasSkipIntro = true,
                ended = true,
            ),
        )
    }

    @Test
    fun nextPlayerTier_routesThroughAuxiliaryWhenUpNextBannerIsVisible() {
        val hasAux = TvKeyMapper.hasPlayerAuxiliary(
            controlsLocked = false,
            hasError = false,
            upNextBannerVisible = true,
            hasSkipIntro = false,
            ended = false,
        )
        assertEquals(
            PlayerFocusTier.AUXILIARY,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.CENTER_TRANSPORT, RemoteKey.DOWN, hasAux),
        )
        assertEquals(
            PlayerFocusTier.AUXILIARY,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.SCRUBBER, RemoteKey.UP, hasAux),
        )
        assertEquals(
            PlayerFocusTier.SCRUBBER,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.AUXILIARY, RemoteKey.DOWN, hasAux),
        )
        assertEquals(
            PlayerFocusTier.CENTER_TRANSPORT,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.AUXILIARY, RemoteKey.UP, hasAux),
        )
    }
}
