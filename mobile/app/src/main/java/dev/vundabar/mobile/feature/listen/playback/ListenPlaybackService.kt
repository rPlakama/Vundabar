package dev.vundabar.mobile.feature.listen.playback

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Handler
import android.os.Looper
import android.view.KeyEvent
import androidx.core.app.ServiceCompat
import androidx.core.content.IntentCompat
import androidx.media3.session.MediaSession
import androidx.media3.session.MediaSessionService
import dagger.hilt.android.AndroidEntryPoint
import dev.vundabar.mobile.MainActivity
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.image.ImagePipeline
import javax.inject.Inject
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Foreground playback service for Listen, built on Media3's
 * [MediaSessionService] + [MediaSession] with the in-house Rust engine as the
 * only decode/output backend.
 *
 * Media3 owns the Jetpack media surface:
 *  - [ListenMedia3Player] exposes the controller state as a standard `Player`;
 *  - the [MediaSession] publishes metadata/playback state to the platform
 *    session, Bluetooth/AVRCP, media keys and external `MediaController`s;
 *  - Media3's `MediaNotificationManager` + [ListenMedia3NotificationProvider]
 *    (default `MediaStyle` notification: previous / play-pause / next,
 *    chronometer, artwork, swipe-to-stop) and enters/leaves the foreground
 *    `mediaPlayback` service automatically as playback starts/stops;
 *  - `setSessionActivity` opens [MainActivity] on Now Playing via
 *    [EXTRA_OPEN_ROUTE] = [ROUTE_LISTEN_NOW] (handled by `MainActivity`).
 *
 * Listen keeps owning what Media3 does not provide: Android audio focus (with
 * ducking/transient loss), `ACTION_AUDIO_BECOMING_NOISY` and the partial wake
 * lock live in [ListenPlaybackAudioSession]. The engine handle is released via
 * [ListenPlaybackController.onServiceDestroyed] when the service goes away;
 * the controller keeps the queue mirror so the next play can re-seed it.
 *
 * Foreground-start contract: a `startForegroundService` caller (the playback
 * launcher, or Media3's notification play button while paused) must see
 * `startForeground` promptly. Media3 only calls it once playback is actually
 * ready/ongoing, so for such starts the service first posts a placeholder
 * notification with Media3's own media-notification id/channel (replaced in
 * place by the real media notification) and arms a watchdog; if playback never
 * materialises (engine error, stale notification after process death, audio
 * focus denied) the service tears itself down instead of triggering the
 * system's "startForegroundService did not call startForeground" ANR/crash.
 */
@AndroidEntryPoint
class ListenPlaybackService : MediaSessionService() {
    @Inject
    lateinit var controller: ListenPlaybackController

    @Inject
    lateinit var imagePipeline: ImagePipeline

    private val mainHandler = Handler(Looper.getMainLooper())
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var stateJob: Job? = null
    private var player: ListenMedia3Player? = null
    private var mediaSession: MediaSession? = null
    private var audioSession: ListenPlaybackAudioSession? = null
    private var artworkLoader: ListenArtworkBitmapLoader? = null
    private var foregroundWatchdog: Runnable? = null

    override fun onCreate() {
        super.onCreate()
        clearLegacyNotification()
        ensureNotificationChannel()
        val createdPlayer = ListenMedia3Player(controller, Looper.getMainLooper())
        player = createdPlayer
        // Media3's default notification provider, with Listen copy ("Artist · Album").
        setMediaNotificationProvider(ListenMedia3NotificationProvider(this))
        val loader = ListenArtworkBitmapLoader(this, imagePipeline)
        artworkLoader = loader
        val session = MediaSession.Builder(this, createdPlayer)
            .setId(SESSION_ID)
            .setSessionActivity(contentPendingIntent(this))
            .setBitmapLoader(loader)
            .setCallback(object : MediaSession.Callback {
                override fun onConnect(
                    session: MediaSession,
                    controller: MediaSession.ControllerInfo,
                ): MediaSession.ConnectionResult {
                    val isOwnOrTrusted =
                        controller.packageName == packageName ||
                            controller.isTrusted
                    if (isOwnOrTrusted) {
                        return super.onConnect(session, controller)
                    }
                    // External controllers (Bluetooth / Android Auto / lockscreen)
                    // receive transport controls only — never queue/URL mutation.
                    val playerCommands = androidx.media3.common.Player.Commands.Builder()
                        .addAll(
                            androidx.media3.common.Player.COMMAND_PLAY_PAUSE,
                            androidx.media3.common.Player.COMMAND_PREPARE,
                            androidx.media3.common.Player.COMMAND_STOP,
                            androidx.media3.common.Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
                            androidx.media3.common.Player.COMMAND_SEEK_TO_NEXT,
                            androidx.media3.common.Player.COMMAND_SEEK_TO_PREVIOUS,
                            androidx.media3.common.Player.COMMAND_SEEK_BACK,
                            androidx.media3.common.Player.COMMAND_SEEK_FORWARD,
                            androidx.media3.common.Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
                            androidx.media3.common.Player.COMMAND_GET_METADATA,
                            androidx.media3.common.Player.COMMAND_GET_TIMELINE,
                        )
                        .build()
                    return MediaSession.ConnectionResult.AcceptedResultBuilder(session)
                        .setAvailablePlayerCommands(playerCommands)
                        .build()
                }
            })
            .build()
        mediaSession = session
        // `addSession` makes Media3's notification manager bind its internal
        // controller to the session; that controller is what turns player
        // state changes into the media notification + foreground service.
        addSession(session)
        val audio = ListenPlaybackAudioSession(this, controller, mainHandler)
        audioSession = audio
        audio.start()
        stateJob = serviceScope.launch {
            controller.state.collect { state -> audio.onStateChanged(state) }
        }
    }

    override fun onGetSession(controllerInfo: MediaSession.ControllerInfo): MediaSession? = mediaSession

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopPlaybackAndRelease()
            return START_NOT_STICKY
        }
        val expectsForeground = expectsForegroundStart(intent)
        // Satisfy the startForegroundService contract before anything else can
        // fail; Media3 swaps the placeholder for the real media notification as
        // soon as playback is ongoing (or the watchdog tears everything down).
        if (expectsForeground && !isPlaybackOngoing()) ensurePlaceholderForeground()
        super.onStartCommand(intent, flags, startId)
        if (expectsForeground) scheduleForegroundWatchdog()
        // The queue lives in-process, so a restart with an empty mirror cannot
        // resume playback; never let the system resurrect a zombie service.
        return START_NOT_STICKY
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        val state = controller.state.value
        if (state.isPlaying || state.isBuffering) {
            // Keep playing in the background like a standard media app.
            super.onTaskRemoved(rootIntent)
            return
        }
        // Paused/ended/idle when the task is swiped away: stop playback, release
        // the session (which disconnects Media3's internal notification
        // controller so stopSelf can actually destroy this bound service) and
        // release the engine handle; the queue mirror stays in the controller.
        stopPlaybackAndRelease()
    }

    override fun onDestroy() {
        foregroundWatchdog?.let { mainHandler.removeCallbacks(it) }
        foregroundWatchdog = null
        stateJob?.cancel()
        stateJob = null
        serviceScope.cancel()
        audioSession?.stop()
        audioSession = null
        releaseMediaSession()
        artworkLoader?.release()
        artworkLoader = null
        controller.onServiceDestroyed()
        super.onDestroy()
    }

    // ---------------------------------------------------------------------
    // Media3 session lifecycle helpers
    // ---------------------------------------------------------------------

    private fun releaseMediaSession() {
        val session = mediaSession
        mediaSession = null
        runCatching { session?.release() }
        val currentPlayer = player
        player = null
        runCatching { currentPlayer?.release() }
    }

    /** Tear down a service that must not keep playing (task removed while paused, FGS start failed). */
    private fun stopPlaybackAndRelease() {
        controller.pause()
        audioSession?.stop()
        audioSession = null
        runCatching { ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE) }
        releaseMediaSession()
        controller.onServiceDestroyed()
        stopSelf()
    }

    /**
     * Whether this `onStartCommand` came from a `startForegroundService` call:
     * our launcher's [ACTION_START], or the notification play button (which
     * Media3 sends as `KEYCODE_MEDIA_PLAY_PAUSE` via
     * `PendingIntent.getForegroundService` while paused).
     */
    private fun expectsForegroundStart(intent: Intent?): Boolean {
        if (intent == null) return false
        if (intent.action == ACTION_START) return true
        if (intent.action != Intent.ACTION_MEDIA_BUTTON) return false
        val event = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_KEY_EVENT, KeyEvent::class.java)
        if (event?.keyCode != KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE) return false
        val state = controller.state.value
        return !state.isPlaying && !state.isBuffering
    }

    /**
     * A foreground service must call `startForeground` within a few seconds or
     * the system ANRs. Media3 does that from its notification manager as soon
     * as playback is actually ongoing; if the engine failed to start, the
     * mirror was empty after a process restart or audio focus was denied, the
     * foreground start never materialises. Stop the service before the timeout
     * instead of leaving a stale foreground-service obligation behind.
     */
    private fun scheduleForegroundWatchdog() {
        foregroundWatchdog?.let { mainHandler.removeCallbacks(it) }
        val watchdog = Runnable {
            foregroundWatchdog = null
            if (isPlaybackOngoing()) return@Runnable
            stopPlaybackAndRelease()
        }
        foregroundWatchdog = watchdog
        mainHandler.postDelayed(watchdog, FOREGROUND_WATCHDOG_MS)
    }

    /**
     * Placeholder foreground notification for a `startForegroundService` start:
     * uses Media3's default media-notification id and channel so the real
     * `MediaStyle` notification replaces it in place milliseconds later. If
     * playback never starts, the watchdog removes it and tears the service down.
     */
    private fun ensurePlaceholderForeground() {
        ensureNotificationChannel()
        val notification = Notification.Builder(this, ListenMedia3NotificationProvider.MEDIA_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(ListenMedia3NotificationProvider.DEFAULT_TITLE)
            .setContentText("Starting playback…")
            .setContentIntent(contentPendingIntent(this))
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setShowWhen(false)
            .setVisibility(Notification.VISIBILITY_PUBLIC)
            .setCategory(Notification.CATEGORY_TRANSPORT)
            .build()
        runCatching {
            ServiceCompat.startForeground(
                this,
                ListenMedia3NotificationProvider.MEDIA_NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK,
            )
        }
    }

    /**
     * Create Media3's default notification channel under the old "Listen
     * playback" name before either the placeholder or Media3's provider needs
     * it; Media3 reuses an existing channel with the same id (keeps this name).
     */
    private fun ensureNotificationChannel() {
        val manager = getSystemService(NotificationManager::class.java) ?: return
        if (manager.getNotificationChannel(ListenMedia3NotificationProvider.MEDIA_CHANNEL_ID) != null) return
        val channel = NotificationChannel(
            ListenMedia3NotificationProvider.MEDIA_CHANNEL_ID,
            CHANNEL_NAME,
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = CHANNEL_DESCRIPTION
            setShowBadge(false)
            lockscreenVisibility = Notification.VISIBILITY_PUBLIC
            enableVibration(false)
            setSound(null, null)
        }
        runCatching { manager.createNotificationChannel(channel) }
    }

    /**
     * Remove the pre-Media3 notification/channel from upgraded installs so only
     * the Media3 media notification can ever be shown (no double notification).
     */
    private fun clearLegacyNotification() {
        val manager = getSystemService(NotificationManager::class.java) ?: return
        runCatching {
            manager.cancel(LEGACY_NOTIFICATION_ID)
            manager.deleteNotificationChannel(LEGACY_CHANNEL_ID)
        }
    }

    companion object {
        /** Extra placed on the content intent so the app can route to Now Playing. */
        const val EXTRA_OPEN_ROUTE: String = "dev.vundabar.mobile.extra.OPEN_ROUTE"
        const val ROUTE_LISTEN_NOW: String = "listen/now"

        /** Action used by [startIntent]: the caller expects a foreground playback start. */
        const val ACTION_START: String = "dev.vundabar.mobile.listen.action.START"
        private const val ACTION_STOP: String = "dev.vundabar.mobile.listen.action.STOP"

        private const val SESSION_ID: String = "VundabarListen"
        private const val REQUEST_CONTENT: Int = 1
        private const val FOREGROUND_WATCHDOG_MS: Long = 3_500L
        private const val CHANNEL_NAME: String = "Listen playback"
        private const val CHANNEL_DESCRIPTION: String = "Playback controls for Listen music"
        private const val LEGACY_CHANNEL_ID: String = "vundabar_listen_playback"
        private const val LEGACY_NOTIFICATION_ID: Int = 0x4C4953

        /** Intent that starts the playback service (foreground start expected). */
        fun startIntent(context: Context): Intent =
            Intent(context, ListenPlaybackService::class.java).setAction(ACTION_START)

        /** Intent that stops the playback service (the controller already released the engine). */
        fun stopIntent(context: Context): Intent =
            Intent(context, ListenPlaybackService::class.java).setAction(ACTION_STOP)

        /**
         * Content intent for the media notification and session: open
         * [MainActivity] with [EXTRA_OPEN_ROUTE] = [ROUTE_LISTEN_NOW], which
         * `MainActivity` consumes once and routes to Now Playing.
         */
        fun contentPendingIntent(context: Context): PendingIntent {
            val intent = Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                putExtra(EXTRA_OPEN_ROUTE, ROUTE_LISTEN_NOW)
            }
            return PendingIntent.getActivity(
                context,
                REQUEST_CONTENT,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        }
    }
}
