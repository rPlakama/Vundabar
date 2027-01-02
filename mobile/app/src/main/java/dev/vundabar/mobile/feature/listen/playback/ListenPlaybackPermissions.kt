package dev.vundabar.mobile.feature.listen.playback

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.content.ContextCompat

/**
 * Android 13+ notification permission helpers for the Listen UI.
 *
 * The playback service never shows a permission dialog itself; callers (Now
 * Playing / first play action) may request [POST_NOTIFICATIONS] using these
 * helpers. Playback still works without the grant — the foreground service
 * runs, but its notification is hidden from the drawer (it remains visible in
 * the system task manager on Android 13+).
 */
object ListenPlaybackPermissions {
    const val POST_NOTIFICATIONS: String = Manifest.permission.POST_NOTIFICATIONS

    /** `true` when the notification permission is granted or not required (API < 33). */
    fun hasNotificationPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    /** Permissions the Now Playing screen should request before/at first playback on API 33+. */
    fun requiredRuntimePermissions(): Array<String> =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            arrayOf(Manifest.permission.POST_NOTIFICATIONS)
        } else {
            emptyArray()
        }
}
