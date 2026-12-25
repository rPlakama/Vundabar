package dev.vundabar.mobile.feature.reader.shared

import android.provider.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalContext

/**
 * True when the system animator duration scale is 0 (reduced motion enabled).
 * The edge-pull then drops elastic translation/stretch and snaps in place;
 * arming, haptics and navigation semantics stay identical.
 */
@Composable
fun rememberReducedMotion(): Boolean {
    val context = LocalContext.current
    return remember(context) {
        runCatching {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        }.getOrDefault(false)
    }
}
