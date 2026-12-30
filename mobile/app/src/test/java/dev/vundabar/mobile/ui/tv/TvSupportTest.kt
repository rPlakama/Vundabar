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

    // ---- Reader surface & HUD tiered D-pad mapping ------------------------

    @Test
    fun readerRetractedCenterExtendsHudAndBackExits() {
        assertEquals(
            ReaderSurfaceAction.TOGGLE_HUD,
            TvKeyMapper.readerSurfaceAction(RemoteKey.CENTER, hudVisible = false, scrollMode = false, rtl = false),
        )
        assertEquals(
            ReaderSurfaceAction.TOGGLE_HUD,
            TvKeyMapper.readerSurfaceAction(RemoteKey.CENTER, hudVisible = false, scrollMode = false, rtl = true),
        )
        assertEquals(
            ReaderSurfaceAction.TOGGLE_HUD,
            TvKeyMapper.readerSurfaceAction(RemoteKey.CENTER, hudVisible = false, scrollMode = true, rtl = false),
        )
        assertNull(
            TvKeyMapper.readerSurfaceAction(RemoteKey.BACK, hudVisible = false, scrollMode = false, rtl = false),
        )
        assertNull(
            TvKeyMapper.readerSurfaceAction(RemoteKey.BACK, hudVisible = false, scrollMode = true, rtl = false),
        )
    }

    @Test
    fun readerRetractedDirectionalKeysPageOrScrollAndHonourRtl() {
        assertEquals(
            ReaderSurfaceAction.PAGE_PREVIOUS,
            TvKeyMapper.readerSurfaceAction(RemoteKey.LEFT, hudVisible = false, scrollMode = false, rtl = false),
        )
        assertEquals(
            ReaderSurfaceAction.PAGE_NEXT,
            TvKeyMapper.readerSurfaceAction(RemoteKey.RIGHT, hudVisible = false, scrollMode = false, rtl = false),
        )
        assertEquals(
            ReaderSurfaceAction.PAGE_NEXT,
            TvKeyMapper.readerSurfaceAction(RemoteKey.LEFT, hudVisible = false, scrollMode = false, rtl = true),
        )
        assertEquals(
            ReaderSurfaceAction.PAGE_PREVIOUS,
            TvKeyMapper.readerSurfaceAction(RemoteKey.RIGHT, hudVisible = false, scrollMode = false, rtl = true),
        )
        assertNull(
            TvKeyMapper.readerSurfaceAction(RemoteKey.UP, hudVisible = false, scrollMode = false, rtl = false),
        )
        assertNull(
            TvKeyMapper.readerSurfaceAction(RemoteKey.DOWN, hudVisible = false, scrollMode = false, rtl = false),
        )

        assertEquals(
            ReaderSurfaceAction.SCROLL_UP,
            TvKeyMapper.readerSurfaceAction(RemoteKey.UP, hudVisible = false, scrollMode = true, rtl = false),
        )
        assertEquals(
            ReaderSurfaceAction.SCROLL_DOWN,
            TvKeyMapper.readerSurfaceAction(RemoteKey.DOWN, hudVisible = false, scrollMode = true, rtl = false),
        )
        assertNull(
            TvKeyMapper.readerSurfaceAction(RemoteKey.LEFT, hudVisible = false, scrollMode = true, rtl = false),
        )
        assertNull(
            TvKeyMapper.readerSurfaceAction(RemoteKey.RIGHT, hudVisible = false, scrollMode = true, rtl = false),
        )
    }

    @Test
    fun readerExtendedHudRetractsOnCenterOrBackAndLeavesDirectionsForMenus() {
        for (scroll in listOf(false, true)) {
            for (rtl in listOf(false, true)) {
                assertEquals(
                    ReaderSurfaceAction.DISMISS_HUD,
                    TvKeyMapper.readerSurfaceAction(RemoteKey.CENTER, hudVisible = true, scrollMode = scroll, rtl = rtl),
                )
                assertEquals(
                    ReaderSurfaceAction.DISMISS_HUD,
                    TvKeyMapper.readerSurfaceAction(RemoteKey.BACK, hudVisible = true, scrollMode = scroll, rtl = rtl),
                )
                assertNull(TvKeyMapper.readerSurfaceAction(RemoteKey.LEFT, hudVisible = true, scrollMode = scroll, rtl = rtl))
                assertNull(TvKeyMapper.readerSurfaceAction(RemoteKey.RIGHT, hudVisible = true, scrollMode = scroll, rtl = rtl))
                assertNull(TvKeyMapper.readerSurfaceAction(RemoteKey.UP, hudVisible = true, scrollMode = scroll, rtl = rtl))
                assertNull(TvKeyMapper.readerSurfaceAction(RemoteKey.DOWN, hudVisible = true, scrollMode = scroll, rtl = rtl))
            }
        }
    }

    @Test
    fun readerVerticalTiersPassThroughScrubberAndDismissOnDownFromBottom() {
        assertEquals(
            ReaderFocusTier.SCRUBBER,
            TvKeyMapper.nextReaderTier(ReaderFocusTier.TOP_BAR, RemoteKey.DOWN, hasScrubber = true),
        )
        assertEquals(
            ReaderFocusTier.BOTTOM_ACTIONS,
            TvKeyMapper.nextReaderTier(ReaderFocusTier.SCRUBBER, RemoteKey.DOWN, hasScrubber = true),
        )
        assertNull(
            TvKeyMapper.nextReaderTier(ReaderFocusTier.BOTTOM_ACTIONS, RemoteKey.DOWN, hasScrubber = true),
        )
        assertEquals(
            ReaderFocusTier.SCRUBBER,
            TvKeyMapper.nextReaderTier(ReaderFocusTier.BOTTOM_ACTIONS, RemoteKey.UP, hasScrubber = true),
        )
        assertEquals(
            ReaderFocusTier.TOP_BAR,
            TvKeyMapper.nextReaderTier(ReaderFocusTier.SCRUBBER, RemoteKey.UP, hasScrubber = true),
        )
        assertEquals(
            ReaderFocusTier.BOTTOM_ACTIONS,
            TvKeyMapper.nextReaderTier(ReaderFocusTier.TOP_BAR, RemoteKey.DOWN, hasScrubber = false),
        )
        assertEquals(
            ReaderFocusTier.TOP_BAR,
            TvKeyMapper.nextReaderTier(ReaderFocusTier.BOTTOM_ACTIONS, RemoteKey.UP, hasScrubber = false),
        )

        assertTrue(TvKeyMapper.shouldDismissReaderHudOnKey(ReaderFocusTier.BOTTOM_ACTIONS, RemoteKey.DOWN))
        assertFalse(TvKeyMapper.shouldDismissReaderHudOnKey(ReaderFocusTier.BOTTOM_ACTIONS, RemoteKey.UP))
        assertFalse(TvKeyMapper.shouldDismissReaderHudOnKey(ReaderFocusTier.SCRUBBER, RemoteKey.DOWN))
        assertFalse(TvKeyMapper.shouldDismissReaderHudOnKey(ReaderFocusTier.TOP_BAR, RemoteKey.DOWN))
    }

    @Test
    fun readerScrubberStepsWithRtlMirroringAndDismissesOnCenter() {
        assertEquals(ReaderScrubberAction.STEP_PREV, TvKeyMapper.readerScrubberAction(RemoteKey.LEFT, rtl = false))
        assertEquals(ReaderScrubberAction.STEP_NEXT, TvKeyMapper.readerScrubberAction(RemoteKey.RIGHT, rtl = false))
        assertEquals(ReaderScrubberAction.STEP_NEXT, TvKeyMapper.readerScrubberAction(RemoteKey.LEFT, rtl = true))
        assertEquals(ReaderScrubberAction.STEP_PREV, TvKeyMapper.readerScrubberAction(RemoteKey.RIGHT, rtl = true))
        assertEquals(ReaderScrubberAction.DISMISS_HUD, TvKeyMapper.readerScrubberAction(RemoteKey.CENTER, rtl = false))
        assertEquals(ReaderScrubberAction.DISMISS_HUD, TvKeyMapper.readerScrubberAction(RemoteKey.CENTER, rtl = true))
        assertNull(TvKeyMapper.readerScrubberAction(RemoteKey.UP, rtl = false))
        assertNull(TvKeyMapper.readerScrubberAction(RemoteKey.DOWN, rtl = false))
        assertNull(TvKeyMapper.readerScrubberAction(RemoteKey.BACK, rtl = false))

        assertEquals(0, TvKeyMapper.readerScrubTarget(currentIndex = 0, itemCount = 5, action = ReaderScrubberAction.STEP_PREV))
        assertEquals(2, TvKeyMapper.readerScrubTarget(currentIndex = 3, itemCount = 5, action = ReaderScrubberAction.STEP_PREV))
        assertEquals(4, TvKeyMapper.readerScrubTarget(currentIndex = 3, itemCount = 5, action = ReaderScrubberAction.STEP_NEXT))
        assertEquals(4, TvKeyMapper.readerScrubTarget(currentIndex = 4, itemCount = 5, action = ReaderScrubberAction.STEP_NEXT))
        assertEquals(2, TvKeyMapper.readerScrubTarget(currentIndex = 2, itemCount = 5, action = ReaderScrubberAction.DISMISS_HUD))
        assertEquals(0, TvKeyMapper.readerScrubTarget(currentIndex = 0, itemCount = 1, action = ReaderScrubberAction.STEP_NEXT))
    }
}
