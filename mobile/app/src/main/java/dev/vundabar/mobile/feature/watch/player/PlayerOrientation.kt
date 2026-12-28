package dev.vundabar.mobile.feature.watch.player

import android.content.pm.ActivityInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode

/**
 * Forces horizontal (sensor-landscape) orientation while the Watch player is
 * active on phones/tablets when [mode] is [PlayerOrientationMode.Landscape],
 * regardless of the system auto-rotate lock. Restores the activity's prior
 * `requestedOrientation` cleanly on dispose. Skips TV and PiP mode.
 */
@Composable
fun PlayerOrientationEffect(
    activity: ComponentActivity?,
    mode: PlayerOrientationMode,
    isTv: Boolean,
    inPipMode: Boolean,
) {
    val initialOrientation = remember(activity) {
        activity?.requestedOrientation ?: ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
    DisposableEffect(activity, mode, isTv, inPipMode) {
        if (activity != null && !isTv && !inPipMode) {
            activity.requestedOrientation = when (mode) {
                PlayerOrientationMode.Landscape -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                PlayerOrientationMode.Auto -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            }
        }
        onDispose { }
    }
    DisposableEffect(activity, isTv) {
        onDispose {
            if (activity != null && !isTv) {
                activity.requestedOrientation = initialOrientation
            }
        }
    }
}
