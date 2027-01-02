package dev.vundabar.mobile.core.downloads

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import dagger.hilt.android.AndroidEntryPoint
import dev.vundabar.mobile.MainActivity
import dev.vundabar.mobile.R
import dev.vundabar.mobile.ui.components.formatBytes
import javax.inject.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.launch

/**
 * Android `dataSync` foreground service keeping active downloads alive when
 * the app leaves the foreground. Handles Android 15+ [onTimeout] cleanly by
 * pausing active downloads and calling [stopSelf].
 */
@AndroidEntryPoint
class DownloadForegroundService : Service() {

    @Inject
    lateinit var coordinator: DownloadCoordinator

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var observerJob: Job? = null

    override fun onCreate() {
        super.onCreate()
        ensureChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopSelf()
            return START_NOT_STICKY
        }
        val initial = buildNotification(activeCount = 1, speedBytesPerSec = 0L)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION_ID, initial, ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        } else {
            startForeground(NOTIFICATION_ID, initial)
        }
        if (observerJob == null) {
            observerJob = serviceScope.launch {
                combine(coordinator.tasks, coordinator.liveProgress) { tasks, progress ->
                    val active = tasks.count { it.status == DownloadStatus.Downloading }
                    val speed = progress.values.sumOf { it.speedBytesPerSec }
                    active to speed
                }.collect { (active, speed) ->
                    if (active <= 0) {
                        stopSelf()
                    } else {
                        val nm = getSystemService(NotificationManager::class.java)
                        nm?.notify(NOTIFICATION_ID, buildNotification(active, speed))
                    }
                }
            }
        }
        return START_NOT_STICKY
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        coordinator.pauseAll()
        stopSelf()
    }

    override fun onDestroy() {
        observerJob?.cancel()
        observerJob = null
        serviceScope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun ensureChannel() {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        val existing = nm.getNotificationChannel(CHANNEL_ID)
        if (existing != null) return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Downloads",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = "Active offline media downloads"
            setShowBadge(false)
        }
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(activeCount: Int, speedBytesPerSec: Long): Notification {
        val launchIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        val pi = PendingIntent.getActivity(
            this,
            0,
            launchIntent,
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val title = if (activeCount == 1) "Downloading 1 item" else "Downloading $activeCount items"
        val content = if (speedBytesPerSec > 0L) "${formatBytes(speedBytesPerSec)}/s" else "Transferring offline media…"
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.mipmap.ic_launcher)
            .setContentTitle(title)
            .setContentText(content)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(pi)
            .setProgress(0, 0, true)
            .build()
    }

    companion object {
        const val ACTION_START = "dev.vundabar.mobile.action.DOWNLOADS_START"
        const val ACTION_STOP = "dev.vundabar.mobile.action.DOWNLOADS_STOP"
        private const val CHANNEL_ID = "vundabar_downloads"
        private const val NOTIFICATION_ID = 4201
    }
}
