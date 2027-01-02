package dev.vundabar.mobile

import android.app.PictureInPictureParams
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.Build
import android.os.Bundle
import android.util.Rational
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import dagger.hilt.android.AndroidEntryPoint
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackService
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
 * One-shot in-app route requested by an external entry point, currently the
 * Listen playback notification's content intent (`EXTRA_OPEN_ROUTE = "listen/now"`).
 * [MainActivity] records it from `onCreate` / `onNewIntent`; the shell collects
 * [route], navigates once and calls [consume] so rotation or activity recreation
 * never replays the navigation.
 */
object PendingRoute {
    private val _route = MutableStateFlow<String?>(null)
    val route: StateFlow<String?> = _route.asStateFlow()

    fun request(route: String?) {
        if (!route.isNullOrBlank()) _route.value = route
    }

    fun consume() {
        _route.value = null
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
        handleEntryIntent(intent)
        setContent {
            VundabarRoot()
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleEntryIntent(intent)
    }

    /**
     * Translate a notification content-intent extra into a pending in-app route
     * and strip the extra so configuration changes / recreation do not re-trigger
     * navigation to Now Playing.
     */
    private fun handleEntryIntent(intent: Intent?) {
        val target = intent?.getStringExtra(ListenPlaybackService.EXTRA_OPEN_ROUTE) ?: return
        if (target == ListenPlaybackService.ROUTE_LISTEN_NOW) {
            PendingRoute.request(target)
        }
        intent.removeExtra(ListenPlaybackService.EXTRA_OPEN_ROUTE)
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
