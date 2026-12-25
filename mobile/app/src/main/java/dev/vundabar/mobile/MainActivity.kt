package dev.vundabar.mobile

import android.app.PictureInPictureParams
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.util.Rational
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import dagger.hilt.android.AndroidEntryPoint
import dev.vundabar.mobile.ui.shell.VundabarRoot
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Shared Picture-in-Picture coordination between [PlayerScreen] and [MainActivity].
 *
 * When video playback is active, leaving the app enters PiP (auto-enter on API 31+,
 * `onUserLeaveHint` on API 26–30). Background audio playback is intentionally not
 * enabled: pausing or locking the screen pauses playback cleanly.
 */
object PipStateHolder {
    @Volatile
    var canEnterPip: Boolean = false

    @Volatile
    var aspectRatio: Rational = Rational(16, 9)

    private val _inPipMode = MutableStateFlow(false)
    val inPipMode: StateFlow<Boolean> = _inPipMode.asStateFlow()

    internal fun setInPipMode(inPip: Boolean) {
        _inPipMode.value = inPip
    }

    fun updateActivityPipParams(activity: ComponentActivity?, enabled: Boolean, ratio: Rational = aspectRatio) {
        canEnterPip = enabled
        aspectRatio = ratio
        if (activity == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (!activity.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return
        val clamped = clampPipAspectRatio(ratio)
        val builder = PictureInPictureParams.Builder().setAspectRatio(clamped)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(enabled)
            builder.setSeamlessResizeEnabled(true)
        }
        runCatching { activity.setPictureInPictureParams(builder.build()) }
    }

    fun requestEnterPip(activity: ComponentActivity?): Boolean {
        if (activity == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return false
        if (!activity.packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return false
        val clamped = clampPipAspectRatio(aspectRatio)
        val builder = PictureInPictureParams.Builder().setAspectRatio(clamped)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(canEnterPip)
        }
        return runCatching { activity.enterPictureInPictureMode(builder.build()) }.getOrDefault(false)
    }

    private fun clampPipAspectRatio(raw: Rational): Rational {
        val value = if (raw.denominator > 0) raw.numerator.toFloat() / raw.denominator.toFloat() else 16f / 9f
        return when {
            value < 0.42f -> Rational(42, 100)
            value > 2.38f -> Rational(238, 100)
            else -> raw
        }
    }
}

/**
 * Single-activity entry point. The adaptive Material 3 shell (bottom bar /
 * rail / permanent drawer + space switcher) and all feature routes live in
 * `ui/shell/AppShell.kt`; edge-to-edge is enabled so immersive reader and
 * player surfaces draw behind the system bars.
 */
@AndroidEntryPoint
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        setContent {
            VundabarRoot()
        }
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (Build.VERSION.SDK_INT in Build.VERSION_CODES.O until Build.VERSION_CODES.S && PipStateHolder.canEnterPip) {
            PipStateHolder.requestEnterPip(this)
        }
    }

    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        PipStateHolder.setInPipMode(isInPictureInPictureMode)
    }
}
