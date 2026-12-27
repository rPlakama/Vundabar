package dev.vundabar.mobile.ui.tv

import android.content.res.Configuration
import dev.vundabar.mobile.ui.components.shouldShowFocusHighlight
import dev.vundabar.mobile.ui.theme.isTelevisionMode
import dev.vundabar.mobile.ui.theme.isTelevisionViewport
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Pure JVM tests for television detection and D-pad → player/reader action mapping. */
class TvSupportTest {

    // ---- isTelevisionMode -------------------------------------------------

    @Test
    fun televisionUiModeIsDetectedWithoutLeanbackFeature() {
        assertTrue(isTelevisionMode(Configuration.UI_MODE_TYPE_TELEVISION, hasLeanbackFeature = false))
    }

    @Test
    fun leanbackFeatureDetectedOnNormalUiMode() {
        assertTrue(isTelevisionMode(Configuration.UI_MODE_TYPE_NORMAL, hasLeanbackFeature = true))
    }

    @Test
    fun phoneAndTabletAreNotTelevision() {
        assertFalse(isTelevisionMode(Configuration.UI_MODE_TYPE_NORMAL, hasLeanbackFeature = false))
        assertFalse(isTelevisionMode(Configuration.UI_MODE_TYPE_APPLIANCE, hasLeanbackFeature = false))
        assertFalse(isTelevisionMode(Configuration.UI_MODE_TYPE_DESK, hasLeanbackFeature = false))
    }

    @Test
    fun uiModeTypeMaskIgnoresNightAndOtherBits() {
        val tvNight = Configuration.UI_MODE_TYPE_TELEVISION or Configuration.UI_MODE_NIGHT_YES
        assertTrue(isTelevisionMode(tvNight, hasLeanbackFeature = false))
        val normalNight = Configuration.UI_MODE_TYPE_NORMAL or Configuration.UI_MODE_NIGHT_YES
        assertFalse(isTelevisionMode(normalNight, hasLeanbackFeature = false))
    }

    @Test
    fun waydroidTvViewport960x540IsRecognised() {
        assertTrue(isTelevisionViewport(widthDp = 960, heightDp = 540))
    }

    @Test
    fun phoneAndTabletViewportsStayNonTv() {
        assertFalse(isTelevisionViewport(widthDp = 360, heightDp = 800))
        assertFalse(isTelevisionViewport(widthDp = 411, heightDp = 891))
        assertFalse(isTelevisionViewport(widthDp = 640, heightDp = 360))
        assertFalse(isTelevisionViewport(widthDp = 800, heightDp = 1280))
        assertFalse(isTelevisionViewport(widthDp = 1280, heightDp = 800))
        assertFalse(isTelevisionViewport(widthDp = 1280, heightDp = 720))
        assertFalse(isTelevisionViewport(widthDp = 1920, heightDp = 1080))
    }

    // ---- Player D-pad mapping ---------------------------------------------

    @Test
    fun playerLeftAndRightSeekAndCenterToggles() {
        assertEquals(PlayerRemoteAction.SEEK_BACK, TvKeyMapper.playerAction(RemoteKey.LEFT))
        assertEquals(PlayerRemoteAction.SEEK_FORWARD, TvKeyMapper.playerAction(RemoteKey.RIGHT))
        assertEquals(PlayerRemoteAction.TOGGLE_PLAY, TvKeyMapper.playerAction(RemoteKey.CENTER))
    }

    @Test
    fun playerUpDownAndBackAreNotConsumed() {
        assertNull(TvKeyMapper.playerAction(RemoteKey.UP))
        assertNull(TvKeyMapper.playerAction(RemoteKey.DOWN))
        assertNull(TvKeyMapper.playerAction(RemoteKey.BACK))
    }

    @Test
    fun playerVerticalTiersReachScrubberAndBottomActionsBelowProgressBar() {
        assertEquals(
            PlayerFocusTier.CENTER_TRANSPORT,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.TOP_BAR, RemoteKey.DOWN, hasAuxiliary = false),
        )
        assertEquals(
            PlayerFocusTier.SCRUBBER,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.CENTER_TRANSPORT, RemoteKey.DOWN, hasAuxiliary = false),
        )
        assertEquals(
            PlayerFocusTier.BOTTOM_ACTIONS,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.SCRUBBER, RemoteKey.DOWN, hasAuxiliary = false),
        )
        assertNull(
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.BOTTOM_ACTIONS, RemoteKey.DOWN, hasAuxiliary = false),
        )
        assertEquals(
            PlayerFocusTier.SCRUBBER,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.BOTTOM_ACTIONS, RemoteKey.UP, hasAuxiliary = false),
        )
        assertEquals(
            PlayerFocusTier.CENTER_TRANSPORT,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.SCRUBBER, RemoteKey.UP, hasAuxiliary = false),
        )
        assertEquals(
            PlayerFocusTier.TOP_BAR,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.CENTER_TRANSPORT, RemoteKey.UP, hasAuxiliary = false),
        )
    }

    @Test
    fun playerVerticalTiersIncludeAuxiliaryRowWhenVisible() {
        assertEquals(
            PlayerFocusTier.AUXILIARY,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.CENTER_TRANSPORT, RemoteKey.DOWN, hasAuxiliary = true),
        )
        assertEquals(
            PlayerFocusTier.SCRUBBER,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.AUXILIARY, RemoteKey.DOWN, hasAuxiliary = true),
        )
        assertEquals(
            PlayerFocusTier.AUXILIARY,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.SCRUBBER, RemoteKey.UP, hasAuxiliary = true),
        )
        assertEquals(
            PlayerFocusTier.CENTER_TRANSPORT,
            TvKeyMapper.nextPlayerTier(PlayerFocusTier.AUXILIARY, RemoteKey.UP, hasAuxiliary = true),
        )
    }

    @Test
    fun focusHighlightRuleMatchesDirectAndDescendantFocusAppropriately() {
        assertTrue(shouldShowFocusHighlight(isFocused = true, hasFocus = true, matchDescendants = true))
        assertTrue(shouldShowFocusHighlight(isFocused = false, hasFocus = true, matchDescendants = true))
        assertFalse(shouldShowFocusHighlight(isFocused = false, hasFocus = false, matchDescendants = true))

        assertTrue(shouldShowFocusHighlight(isFocused = true, hasFocus = true, matchDescendants = false))
        assertFalse(shouldShowFocusHighlight(isFocused = false, hasFocus = true, matchDescendants = false))
    }

    @Test
    fun downFromBottomPlayerBarRetractsHudAndIdleTimeoutIsFiveSeconds() {
        assertEquals(5_000L, TvKeyMapper.PLAYER_HUD_IDLE_TIMEOUT_MS)
        assertTrue(TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.BOTTOM_ACTIONS, RemoteKey.DOWN))
        assertFalse(TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.BOTTOM_ACTIONS, RemoteKey.UP))
        assertFalse(TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.BOTTOM_ACTIONS, RemoteKey.LEFT))
        assertFalse(TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.BOTTOM_ACTIONS, RemoteKey.RIGHT))
        assertFalse(TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.BOTTOM_ACTIONS, RemoteKey.CENTER))
        assertFalse(TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.SCRUBBER, RemoteKey.DOWN))
        assertFalse(TvKeyMapper.shouldDismissPlayerHudOnKey(PlayerFocusTier.CENTER_TRANSPORT, RemoteKey.DOWN))
    }

    // ---- Reader D-pad mapping: paged LTR ---------------------------------

    @Test
    fun pagedLtrLeftIsPreviousAndRightIsNext() {
        assertEquals(
            ReaderRemoteAction.PAGE_PREVIOUS,
            TvKeyMapper.readerAction(RemoteKey.LEFT, scrollMode = false, rtl = false),
        )
        assertEquals(
            ReaderRemoteAction.PAGE_NEXT,
            TvKeyMapper.readerAction(RemoteKey.RIGHT, scrollMode = false, rtl = false),
        )
    }

    @Test
    fun pagedCenterAdvancesLikeNextPage() {
        assertEquals(
            ReaderRemoteAction.PAGE_NEXT,
            TvKeyMapper.readerAction(RemoteKey.CENTER, scrollMode = false, rtl = false),
        )
    }

    // ---- Reader D-pad mapping: paged RTL ---------------------------------

    @Test
    fun pagedRtlInvertsLeftAndRight() {
        assertEquals(
            ReaderRemoteAction.PAGE_NEXT,
            TvKeyMapper.readerAction(RemoteKey.LEFT, scrollMode = false, rtl = true),
        )
        assertEquals(
            ReaderRemoteAction.PAGE_PREVIOUS,
            TvKeyMapper.readerAction(RemoteKey.RIGHT, scrollMode = false, rtl = true),
        )
    }

    @Test
    fun pagedRtlCenterStillAdvances() {
        assertEquals(
            ReaderRemoteAction.PAGE_NEXT,
            TvKeyMapper.readerAction(RemoteKey.CENTER, scrollMode = false, rtl = true),
        )
    }

    @Test
    fun pagedUpDownAreUnmapped() {
        assertNull(TvKeyMapper.readerAction(RemoteKey.UP, scrollMode = false, rtl = false))
        assertNull(TvKeyMapper.readerAction(RemoteKey.DOWN, scrollMode = false, rtl = false))
    }

    // ---- Reader D-pad mapping: scroll mode (Webtoon / continuous novel) ---

    @Test
    fun scrollModeUpDownScrollAndCenterScrollsDown() {
        assertEquals(
            ReaderRemoteAction.SCROLL_UP,
            TvKeyMapper.readerAction(RemoteKey.UP, scrollMode = true, rtl = false),
        )
        assertEquals(
            ReaderRemoteAction.SCROLL_DOWN,
            TvKeyMapper.readerAction(RemoteKey.DOWN, scrollMode = true, rtl = false),
        )
        assertEquals(
            ReaderRemoteAction.SCROLL_DOWN,
            TvKeyMapper.readerAction(RemoteKey.CENTER, scrollMode = true, rtl = false),
        )
    }

    @Test
    fun scrollModeIgnoresHorizontalKeysAndBack() {
        assertNull(TvKeyMapper.readerAction(RemoteKey.LEFT, scrollMode = true, rtl = false))
        assertNull(TvKeyMapper.readerAction(RemoteKey.RIGHT, scrollMode = true, rtl = false))
        assertNull(TvKeyMapper.readerAction(RemoteKey.BACK, scrollMode = true, rtl = false))
        assertNull(TvKeyMapper.readerAction(RemoteKey.BACK, scrollMode = false, rtl = false))
    }

    @Test
    fun scrollModeIsIndependentOfReadingDirection() {
        assertEquals(
            TvKeyMapper.readerAction(RemoteKey.UP, scrollMode = true, rtl = false),
            TvKeyMapper.readerAction(RemoteKey.UP, scrollMode = true, rtl = true),
        )
        assertEquals(
            TvKeyMapper.readerAction(RemoteKey.DOWN, scrollMode = true, rtl = false),
            TvKeyMapper.readerAction(RemoteKey.DOWN, scrollMode = true, rtl = true),
        )
    }
}
