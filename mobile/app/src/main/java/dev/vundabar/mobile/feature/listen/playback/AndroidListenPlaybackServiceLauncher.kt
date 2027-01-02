package dev.vundabar.mobile.feature.listen.playback

import android.content.Context
import android.util.Log
import androidx.core.content.ContextCompat

/**
 * Production [ListenPlaybackServiceLauncher]: starts the foreground playback
 * service via `startForegroundService` and catches every rejection path
 * (Android 12+ background FGS restrictions, missing permission, OEM policy) so
 * playback control never crashes the app. If the start is rejected while the
 * app is in the foreground, audio still plays for the lifetime of the process;
 * the service is retried on the next controller action.
 */
class AndroidListenPlaybackServiceLauncher(private val context: Context) : ListenPlaybackServiceLauncher {
    override fun start(): Boolean = runCatching {
        ContextCompat.startForegroundService(context, ListenPlaybackService.startIntent(context))
        true
    }.getOrElse { error ->
        // Log only the exception class: never arguments or client secrets.
        Log.w(TAG, "foreground service start rejected: ${error.javaClass.simpleName}")
        false
    }

    override fun stop() {
        runCatching { context.stopService(ListenPlaybackService.stopIntent(context)) }
    }

    private companion object {
        const val TAG = "VundabarListen"
    }
}
