package dev.vundabar.mobile.ui.tv

/** Platform-agnostic remote/keyboard direction (mapped from Compose `Key` in `TvKeyEvents.kt`). */
enum class RemoteKey { UP, DOWN, LEFT, RIGHT, CENTER, BACK }

/** What a player remote press does while the player surface itself holds D-pad focus. */
enum class PlayerRemoteAction { SEEK_BACK, SEEK_FORWARD, TOGGLE_PLAY }

/** What a reader remote press does: page turn in paged modes, viewport scroll in scroll modes. */
enum class ReaderRemoteAction { PAGE_PREVIOUS, PAGE_NEXT, SCROLL_UP, SCROLL_DOWN }

/**
 * Pure D-pad mapping shared by the player and both readers, kept free of
 * Compose/Android types so the directional logic (including RTL inversion and
 * Webtoon/scroll-mode behaviour) is JVM-testable.
 */
object TvKeyMapper {
    fun playerAction(key: RemoteKey?): PlayerRemoteAction? = when (key) {
        RemoteKey.LEFT -> PlayerRemoteAction.SEEK_BACK
        RemoteKey.RIGHT -> PlayerRemoteAction.SEEK_FORWARD
        RemoteKey.CENTER -> PlayerRemoteAction.TOGGLE_PLAY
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
