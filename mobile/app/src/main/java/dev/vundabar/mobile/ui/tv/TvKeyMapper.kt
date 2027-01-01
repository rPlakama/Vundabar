package dev.vundabar.mobile.ui.tv

/** Platform-agnostic remote/keyboard direction (mapped from Compose `Key` in `TvKeyEvents.kt`). */
enum class RemoteKey { UP, DOWN, LEFT, RIGHT, CENTER, BACK }

/** What a player remote press does while the player surface or timeline scrubber holds D-pad focus. */
enum class PlayerRemoteAction { SEEK_BACK, SEEK_FORWARD, TOGGLE_PLAY }

/** Vertical focus tiers inside the Watch player HUD (ordered top-to-bottom). */
enum class PlayerFocusTier {
    TOP_BAR,
    CENTER_TRANSPORT,
    AUXILIARY,
    SCRUBBER,
    BOTTOM_ACTIONS,
}

/** Priority-ordered auxiliary D-pad focus targets in the Watch player overlay. */
enum class PlayerAuxiliaryTarget {
    ERROR_RETRY,
    UP_NEXT_START,
    SKIP_INTRO,
    ENDED_REPLAY,
}

/** Vertical focus tiers inside the Manga/Novel reader HUD (ordered top-to-bottom). */
enum class ReaderFocusTier {
    TOP_BAR,
    SCRUBBER,
    BOTTOM_ACTIONS,
}

/** What a reader remote press does: page turn in paged modes, viewport scroll in scroll modes. */
enum class ReaderRemoteAction { PAGE_PREVIOUS, PAGE_NEXT, SCROLL_UP, SCROLL_DOWN }

/**
 * What a reader remote press does when the reader viewport holds D-pad focus:
 * while menus are retracted directional keys turn pages/scroll and CENTER
 * extends the HUD; while menus are extended CENTER/BACK retract the HUD and
 * directional keys stay available for HUD navigation.
 */
enum class ReaderSurfaceAction {
    PAGE_PREVIOUS,
    PAGE_NEXT,
    SCROLL_UP,
    SCROLL_DOWN,
    TOGGLE_HUD,
    DISMISS_HUD,
}

/** What a reader remote press does while the TV reader scrubber holds D-pad focus. */
enum class ReaderScrubberAction {
    STEP_PREV,
    STEP_NEXT,
    DISMISS_HUD,
}

/**
 * Pure D-pad mapping shared by the player and both readers, kept free of
 * Compose/Android types so the directional logic (including RTL inversion and
 * Webtoon/scroll-mode behaviour) is JVM-testable.
 */
object TvKeyMapper {
    /** Default idle timeout before the Watch player HUD retracts during playback. */
    const val PLAYER_HUD_IDLE_TIMEOUT_MS: Long = 5_000L

    fun playerAction(key: RemoteKey?): PlayerRemoteAction? = when (key) {
        RemoteKey.LEFT -> PlayerRemoteAction.SEEK_BACK
        RemoteKey.RIGHT -> PlayerRemoteAction.SEEK_FORWARD
        RemoteKey.CENTER -> PlayerRemoteAction.TOGGLE_PLAY
        else -> null
    }

    /**
     * Pressing DOWN from the lowest player HUD tier ([PlayerFocusTier.BOTTOM_ACTIONS],
     * e.g. Subtitles/Audio/Settings) would otherwise go nowhere, so it retracts
     * the HUD instead.
     */
    fun shouldDismissPlayerHudOnKey(tier: PlayerFocusTier, key: RemoteKey?): Boolean =
        tier == PlayerFocusTier.BOTTOM_ACTIONS && key == RemoteKey.DOWN

    /**
     * Vertical D-pad tier navigation in the player HUD.
     * Ensures pressing DOWN from center transport always reaches the progress
     * bar ([PlayerFocusTier.SCRUBBER]) and pressing DOWN again always reaches
     * the buttons below it ([PlayerFocusTier.BOTTOM_ACTIONS]: Subtitles, Audio,
     * Speed, Aspect, Settings, Next chapter). When an auxiliary row (Skip intro
     * or Ended actions) is visible, vertical traversal passes through it so no
     * visible control is ever unreachable.
     */
    fun nextPlayerTier(
        current: PlayerFocusTier,
        key: RemoteKey?,
        hasAuxiliary: Boolean,
    ): PlayerFocusTier? = when (key) {
        RemoteKey.DOWN -> when (current) {
            PlayerFocusTier.TOP_BAR -> PlayerFocusTier.CENTER_TRANSPORT
            PlayerFocusTier.CENTER_TRANSPORT ->
                if (hasAuxiliary) PlayerFocusTier.AUXILIARY else PlayerFocusTier.SCRUBBER
            PlayerFocusTier.AUXILIARY -> PlayerFocusTier.SCRUBBER
            PlayerFocusTier.SCRUBBER -> PlayerFocusTier.BOTTOM_ACTIONS
            PlayerFocusTier.BOTTOM_ACTIONS -> null
        }
        RemoteKey.UP -> when (current) {
            PlayerFocusTier.TOP_BAR -> null
            PlayerFocusTier.CENTER_TRANSPORT -> PlayerFocusTier.TOP_BAR
            PlayerFocusTier.AUXILIARY -> PlayerFocusTier.CENTER_TRANSPORT
            PlayerFocusTier.SCRUBBER ->
                if (hasAuxiliary) PlayerFocusTier.AUXILIARY else PlayerFocusTier.CENTER_TRANSPORT
            PlayerFocusTier.BOTTOM_ACTIONS -> PlayerFocusTier.SCRUBBER
        }
        else -> null
    }

    /** Whether any auxiliary action (error retry, Up Next banner, Skip intro, or ended actions) is reachable. */
    fun hasPlayerAuxiliary(
        controlsLocked: Boolean,
        hasError: Boolean,
        upNextBannerVisible: Boolean,
        hasSkipIntro: Boolean,
        ended: Boolean,
    ): Boolean = !controlsLocked && (hasError || upNextBannerVisible || hasSkipIntro || ended)

    /**
     * Deterministic D-pad focus priority for [PlayerFocusTier.AUXILIARY]:
     * error Retry -> Up Next Start episode -> Skip intro -> ended Replay.
     */
    fun primaryPlayerAuxiliaryTarget(
        controlsLocked: Boolean,
        hasError: Boolean,
        upNextBannerVisible: Boolean,
        hasSkipIntro: Boolean,
        ended: Boolean,
    ): PlayerAuxiliaryTarget? = when {
        controlsLocked -> null
        hasError -> PlayerAuxiliaryTarget.ERROR_RETRY
        upNextBannerVisible -> PlayerAuxiliaryTarget.UP_NEXT_START
        hasSkipIntro -> PlayerAuxiliaryTarget.SKIP_INTRO
        ended -> PlayerAuxiliaryTarget.ENDED_REPLAY
        else -> null
    }

    /**
     * Pressing DOWN from the lowest reader HUD tier ([ReaderFocusTier.BOTTOM_ACTIONS])
     * retracts the HUD so D-pad immediately returns to page/scroll controls.
     */
    fun shouldDismissReaderHudOnKey(tier: ReaderFocusTier, key: RemoteKey?): Boolean =
        tier == ReaderFocusTier.BOTTOM_ACTIONS && key == RemoteKey.DOWN

    /**
     * Vertical D-pad tier navigation in the reader HUD (mirrors [nextPlayerTier]).
     * Passes through [ReaderFocusTier.SCRUBBER] whenever the TV scrubber is shown.
     */
    fun nextReaderTier(
        current: ReaderFocusTier,
        key: RemoteKey?,
        hasScrubber: Boolean,
    ): ReaderFocusTier? = when (key) {
        RemoteKey.DOWN -> when (current) {
            ReaderFocusTier.TOP_BAR ->
                if (hasScrubber) ReaderFocusTier.SCRUBBER else ReaderFocusTier.BOTTOM_ACTIONS
            ReaderFocusTier.SCRUBBER -> ReaderFocusTier.BOTTOM_ACTIONS
            ReaderFocusTier.BOTTOM_ACTIONS -> null
        }
        RemoteKey.UP -> when (current) {
            ReaderFocusTier.TOP_BAR -> null
            ReaderFocusTier.SCRUBBER -> ReaderFocusTier.TOP_BAR
            ReaderFocusTier.BOTTOM_ACTIONS ->
                if (hasScrubber) ReaderFocusTier.SCRUBBER else ReaderFocusTier.TOP_BAR
        }
        else -> null
    }

    /** Single source of truth for reader directional paging/scrolling (no CENTER). */
    private fun readerDirectionalAction(
        key: RemoteKey?,
        scrollMode: Boolean,
        rtl: Boolean,
    ): ReaderRemoteAction? {
        if (scrollMode) {
            return when (key) {
                RemoteKey.UP -> ReaderRemoteAction.SCROLL_UP
                RemoteKey.DOWN -> ReaderRemoteAction.SCROLL_DOWN
                else -> null
            }
        }
        return when (key) {
            RemoteKey.RIGHT ->
                if (rtl) ReaderRemoteAction.PAGE_PREVIOUS else ReaderRemoteAction.PAGE_NEXT
            RemoteKey.LEFT ->
                if (rtl) ReaderRemoteAction.PAGE_NEXT else ReaderRemoteAction.PAGE_PREVIOUS
            else -> null
        }
    }

    /**
     * Paged mode: LEFT/RIGHT (and CENTER as "next") turn pages; in RTL the
     * horizontal directions invert so "forward" stays the reading direction.
     * Scroll mode (Webtoon / continuous novel): UP/DOWN scroll the viewport.
     */
    fun readerAction(key: RemoteKey?, scrollMode: Boolean, rtl: Boolean): ReaderRemoteAction? {
        if (key == RemoteKey.BACK) return null
        if (key == RemoteKey.CENTER) {
            // Center/Enter is direction-independent "advance".
            return if (scrollMode) ReaderRemoteAction.SCROLL_DOWN else ReaderRemoteAction.PAGE_NEXT
        }
        return readerDirectionalAction(key, scrollMode = scrollMode, rtl = rtl)
    }

    /**
     * Viewport-level reader mapping with retracted/extended HUD state:
     * - Retracted (`hudVisible = false`): CENTER extends the HUD; directional keys
     *   page/scroll (honouring RTL and Webtoon/scroll modes); BACK returns null
     *   so the screen exits and flushes progress.
     * - Extended (`hudVisible = true`): CENTER/BACK retract the HUD; directional
     *   keys return null so HUD focus navigation owns them.
     */
    fun readerSurfaceAction(
        key: RemoteKey?,
        hudVisible: Boolean,
        scrollMode: Boolean,
        rtl: Boolean,
    ): ReaderSurfaceAction? {
        if (key == null) return null
        if (key == RemoteKey.BACK) return if (hudVisible) ReaderSurfaceAction.DISMISS_HUD else null
        if (key == RemoteKey.CENTER) {
            return if (hudVisible) ReaderSurfaceAction.DISMISS_HUD else ReaderSurfaceAction.TOGGLE_HUD
        }
        if (hudVisible) return null
        return when (readerDirectionalAction(key, scrollMode = scrollMode, rtl = rtl)) {
            ReaderRemoteAction.PAGE_PREVIOUS -> ReaderSurfaceAction.PAGE_PREVIOUS
            ReaderRemoteAction.PAGE_NEXT -> ReaderSurfaceAction.PAGE_NEXT
            ReaderRemoteAction.SCROLL_UP -> ReaderSurfaceAction.SCROLL_UP
            ReaderRemoteAction.SCROLL_DOWN -> ReaderSurfaceAction.SCROLL_DOWN
            null -> null
        }
    }

    /**
     * Scrubber-level reader mapping inside the extended TV HUD:
     * LEFT/RIGHT step one page or block (honouring RTL mirroring), CENTER
     * retracts the HUD back to reading controls, UP/DOWN/BACK fall through.
     */
    fun readerScrubberAction(key: RemoteKey?, rtl: Boolean): ReaderScrubberAction? = when (key) {
        RemoteKey.LEFT -> if (rtl) ReaderScrubberAction.STEP_NEXT else ReaderScrubberAction.STEP_PREV
        RemoteKey.RIGHT -> if (rtl) ReaderScrubberAction.STEP_PREV else ReaderScrubberAction.STEP_NEXT
        RemoteKey.CENTER -> ReaderScrubberAction.DISMISS_HUD
        else -> null
    }

    /** Clamped target index after applying a [ReaderScrubberAction] step. */
    fun readerScrubTarget(currentIndex: Int, itemCount: Int, action: ReaderScrubberAction): Int {
        if (itemCount <= 1) return 0
        val maxIndex = itemCount - 1
        return when (action) {
            ReaderScrubberAction.STEP_PREV -> (currentIndex - 1).coerceIn(0, maxIndex)
            ReaderScrubberAction.STEP_NEXT -> (currentIndex + 1).coerceIn(0, maxIndex)
            ReaderScrubberAction.DISMISS_HUD -> currentIndex.coerceIn(0, maxIndex)
        }
    }
}
