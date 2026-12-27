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

/** What a reader remote press does: page turn in paged modes, viewport scroll in scroll modes. */
enum class ReaderRemoteAction { PAGE_PREVIOUS, PAGE_NEXT, SCROLL_UP, SCROLL_DOWN }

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

    /**
     * Paged mode: LEFT/RIGHT (and CENTER as "next") turn pages; in RTL the
     * horizontal directions invert so "forward" stays the reading direction.
     * Scroll mode (Webtoon / continuous novel): UP/DOWN scroll the viewport.
     */
    fun readerAction(key: RemoteKey?, scrollMode: Boolean, rtl: Boolean): ReaderRemoteAction? {
        if (key == RemoteKey.BACK) return null
        if (scrollMode) {
            return when (key) {
                RemoteKey.UP -> ReaderRemoteAction.SCROLL_UP
                RemoteKey.DOWN, RemoteKey.CENTER -> ReaderRemoteAction.SCROLL_DOWN
                else -> null
            }
        }
        return when (key) {
            // Center/Enter is direction-independent "advance".
            RemoteKey.CENTER -> ReaderRemoteAction.PAGE_NEXT
            RemoteKey.RIGHT ->
                if (rtl) ReaderRemoteAction.PAGE_PREVIOUS else ReaderRemoteAction.PAGE_NEXT
            RemoteKey.LEFT ->
                if (rtl) ReaderRemoteAction.PAGE_NEXT else ReaderRemoteAction.PAGE_PREVIOUS
            else -> null
        }
    }
}
