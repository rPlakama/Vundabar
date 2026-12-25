package dev.vundabar.mobile.ui.tv

import androidx.compose.ui.input.key.Key

/** Map a Compose key press to the pure [RemoteKey] understood by [TvKeyMapper]. */
fun Key.toRemoteKey(): RemoteKey? = when (this) {
    Key.DirectionUp -> RemoteKey.UP
    Key.DirectionDown -> RemoteKey.DOWN
    Key.DirectionLeft -> RemoteKey.LEFT
    Key.DirectionRight -> RemoteKey.RIGHT
    Key.DirectionCenter, Key.Enter -> RemoteKey.CENTER
    Key.Back -> RemoteKey.BACK
    else -> null
}
