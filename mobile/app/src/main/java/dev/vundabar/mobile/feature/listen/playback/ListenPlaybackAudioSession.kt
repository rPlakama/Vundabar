package dev.vundabar.mobile.feature.listen.playback

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Handler
import android.os.PowerManager
import androidx.core.content.ContextCompat

/**
 * Audio focus, becoming-noisy and partial wake-lock policy for Listen playback.
 *
 * Media3's `MediaSessionService` owns the foreground state, the media
 * notification and media-key routing, but it intentionally does not manage
 * Android audio focus or wake locks. This helper preserves the behaviour of
 * the previous platform service:
 *  - focus is requested while playing/buffering and abandoned when paused
 *    (unless paused by a transient focus loss, so focus gain can resume);
 *  - `AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK` ducks the native engine volume to
 *    [DUCK_VOLUME], transient loss pauses and resumes on gain, permanent loss
 *    pauses and abandons focus;
 *  - `ACTION_AUDIO_BECOMING_NOISY` pauses (headphones unplugged);
 *  - a non-reference-counted partial wake lock is held while playing/buffering;
 *  - losing focus (or an unplugged headset) releases the wake lock too.
 */
internal class ListenPlaybackAudioSession(
    context: Context,
    private val controller: ListenPlaybackController,
    private val handler: Handler,
) {
    private val appContext: Context = context.applicationContext
    private val audioManager: AudioManager? = appContext.getSystemService(AudioManager::class.java)
    private val powerManager: PowerManager? = appContext.getSystemService(PowerManager::class.java)
    private var wakeLock: PowerManager.WakeLock? = null
    private var noisyReceiverRegistered: Boolean = false
    private var hasAudioFocus: Boolean = false
    private var pausedByFocusLoss: Boolean = false
    private var resumeOnFocusGain: Boolean = false

    private val noisyReceiver: BroadcastReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action != AudioManager.ACTION_AUDIO_BECOMING_NOISY) return
            val state = controller.state.value
            if (state.isPlaying || state.isBuffering) controller.pause()
        }
    }

    private val audioFocusListener = AudioManager.OnAudioFocusChangeListener { change ->
        onFocusChange(change)
    }

    private val focusRequest: AudioFocusRequest by lazy {
        AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build(),
            )
            .setAcceptsDelayedFocusGain(false)
            .setWillPauseWhenDucked(false)
            .setOnAudioFocusChangeListener(audioFocusListener, handler)
            .build()
    }

    /** Register the noisy receiver; called from the service's `onCreate`. */
    fun start() {
        registerNoisyReceiver()
    }

    /** Unregister the receiver and drop focus/wake lock; called from the service's `onDestroy`. */
    fun stop() {
        if (noisyReceiverRegistered) {
            runCatching { appContext.unregisterReceiver(noisyReceiver) }
            noisyReceiverRegistered = false
        }
        releaseWakeLock()
        abandonAudioFocus()
        pausedByFocusLoss = false
        resumeOnFocusGain = false
    }

    /** React to a controller snapshot: hold focus/wake lock exactly while playing or buffering. */
    fun onStateChanged(state: ListenPlaybackState) {
        if (state.isPlaying || state.isBuffering) {
            acquireWakeLock()
            requestAudioFocusIfNeeded()
        } else {
            releaseWakeLock()
            if (!pausedByFocusLoss) abandonAudioFocus()
        }
    }

    private fun onFocusChange(change: Int) {
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                controller.setVolume(1f)
                if (pausedByFocusLoss) {
                    pausedByFocusLoss = false
                    if (resumeOnFocusGain) {
                        resumeOnFocusGain = false
                        controller.play()
                    }
                }
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> controller.setVolume(DUCK_VOLUME)
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                pausedByFocusLoss = true
                val state = controller.state.value
                resumeOnFocusGain = state.isPlaying || state.isBuffering
                controller.pause()
            }
            AudioManager.AUDIOFOCUS_LOSS -> {
                pausedByFocusLoss = false
                resumeOnFocusGain = false
                abandonAudioFocus()
                controller.pause()
            }
        }
    }

    private fun requestAudioFocusIfNeeded() {
        if (hasAudioFocus) return
        val manager = audioManager ?: return
        val result = runCatching { manager.requestAudioFocus(focusRequest) }
            .getOrDefault(AudioManager.AUDIOFOCUS_REQUEST_FAILED)
        if (result == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) {
            hasAudioFocus = true
            pausedByFocusLoss = false
            controller.setVolume(1f)
        } else {
            controller.pause()
        }
    }

    private fun abandonAudioFocus() {
        if (!hasAudioFocus) return
        hasAudioFocus = false
        runCatching { audioManager?.abandonAudioFocusRequest(focusRequest) }
        controller.setVolume(1f)
    }

    private fun acquireWakeLock() {
        val manager = powerManager ?: return
        val lock = wakeLock ?: runCatching {
            manager.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKE_LOCK_TAG).apply {
                setReferenceCounted(false)
            }
        }.getOrNull()?.also { wakeLock = it } ?: return
        if (!lock.isHeld) runCatching { lock.acquire(WAKE_LOCK_TIMEOUT_MS) }
    }

    private fun releaseWakeLock() {
        val lock = wakeLock ?: return
        if (lock.isHeld) runCatching { lock.release() }
    }

    private fun registerNoisyReceiver() {
        if (noisyReceiverRegistered) return
        noisyReceiverRegistered = runCatching {
            ContextCompat.registerReceiver(
                appContext,
                noisyReceiver,
                IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY),
                ContextCompat.RECEIVER_NOT_EXPORTED,
            )
            true
        }.getOrDefault(false)
    }

    private companion object {
        const val WAKE_LOCK_TAG: String = "vundabar:listen-playback"
        const val WAKE_LOCK_TIMEOUT_MS: Long = 6L * 60L * 60L * 1000L
        const val DUCK_VOLUME: Float = 0.2f
    }
}
