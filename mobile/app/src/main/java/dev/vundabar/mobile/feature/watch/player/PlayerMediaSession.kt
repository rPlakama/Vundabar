package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import android.content.Intent
import android.util.Rational
import android.view.KeyEvent
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.core.content.IntentCompat
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaSession
import dev.vundabar.mobile.PipStateHolder
import java.util.WeakHashMap

/**
 * Reference-counted PiP lease per [ComponentActivity] so an exiting episode's
 * dispose or trailing playback tick cannot clear or overwrite the next
 * episode's PiP parameters during overlapping NavHost transitions.
 */
private object ActivityPipLeaseRegistry {
    private val ownersByActivity = WeakHashMap<ComponentActivity, MutableList<Any>>()

    fun register(activity: ComponentActivity?, owner: Any) {
        if (activity == null) return
        synchronized(this) {
            val owners = ownersByActivity.getOrPut(activity) { mutableListOf() }
            if (owners.none { it === owner }) {
                owners.add(owner)
            }
        }
    }

    fun update(activity: ComponentActivity?, owner: Any, enabled: Boolean, ratio: Rational) {
        if (activity == null) {
            PipStateHolder.updateActivityPipParams(null, enabled = enabled, ratio = ratio)
            return
        }
        val shouldApply = synchronized(this) {
            val owners = ownersByActivity.getOrPut(activity) { mutableListOf() }
            if (owners.none { it === owner }) {
                owners.add(owner)
            }
            owners.lastOrNull() === owner
        }
        if (shouldApply) {
            PipStateHolder.updateActivityPipParams(activity, enabled = enabled, ratio = ratio)
        }
    }

    fun release(activity: ComponentActivity?, owner: Any) {
        if (activity == null) {
            PipStateHolder.updateActivityPipParams(null, enabled = false)
            return
        }
        val shouldDisable = synchronized(this) {
            val owners = ownersByActivity[activity] ?: return
            owners.removeAll { it === owner }
            if (owners.isEmpty()) {
                ownersByActivity.remove(activity)
                true
            } else {
                false
            }
        }
        if (shouldDisable) {
            PipStateHolder.updateActivityPipParams(activity, enabled = false)
        }
    }
}

/** Media-button commands the Watch session understands (mirrors the old platform callback set). */
internal enum class WatchMediaKeyCommand {
    Play,
    Pause,
    TogglePlay,
    SeekForward,
    SeekBack,
    SkipNext,
    SkipPrevious,
    Stop,
}

/**
 * Pure keycode -> [WatchPlayerActions] routing shared by the Media3
 * `MediaSession.Callback.onMediaButtonEvent` override and plain JVM tests.
 *
 * The old platform `MediaSession` mapped the framework callbacks directly to
 * the ViewModel/screen actions; intercepting every key in Media3's callback
 * reproduces exactly that table (including skip-to-previous/next episode) and
 * avoids Media3's legacy double-tap "play/pause = next" heuristics, which the
 * platform session never had.
 */
internal object WatchMediaKeyRouter {
    fun commandFor(keyCode: Int): WatchMediaKeyCommand? = when (keyCode) {
        KeyEvent.KEYCODE_MEDIA_PLAY -> WatchMediaKeyCommand.Play
        KeyEvent.KEYCODE_MEDIA_PAUSE -> WatchMediaKeyCommand.Pause
        KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE,
        KeyEvent.KEYCODE_HEADSETHOOK,
        -> WatchMediaKeyCommand.TogglePlay
        KeyEvent.KEYCODE_MEDIA_FAST_FORWARD -> WatchMediaKeyCommand.SeekForward
        KeyEvent.KEYCODE_MEDIA_REWIND -> WatchMediaKeyCommand.SeekBack
        KeyEvent.KEYCODE_MEDIA_NEXT,
        KeyEvent.KEYCODE_MEDIA_SKIP_FORWARD,
        -> WatchMediaKeyCommand.SkipNext
        KeyEvent.KEYCODE_MEDIA_PREVIOUS,
        KeyEvent.KEYCODE_MEDIA_SKIP_BACKWARD,
        -> WatchMediaKeyCommand.SkipPrevious
        KeyEvent.KEYCODE_MEDIA_STOP -> WatchMediaKeyCommand.Stop
        else -> null
    }

    /** Returns `true` when the key was consumed. */
    fun dispatch(keyCode: Int, actions: WatchPlayerActions): Boolean {
        val command = commandFor(keyCode) ?: return false
        when (command) {
            WatchMediaKeyCommand.Play -> actions.onPlay()
            WatchMediaKeyCommand.Pause -> actions.onPause()
            WatchMediaKeyCommand.TogglePlay -> actions.onTogglePlay()
            WatchMediaKeyCommand.SeekForward -> actions.onStepSeek(WATCH_SEEK_STEP_MS)
            WatchMediaKeyCommand.SeekBack -> actions.onStepSeek(-WATCH_SEEK_STEP_MS)
            WatchMediaKeyCommand.SkipNext -> actions.onSkipNext()
            WatchMediaKeyCommand.SkipPrevious -> actions.onSkipPrevious()
            WatchMediaKeyCommand.Stop -> actions.onStop()
        }
        return true
    }
}

/**
 * Media3 `MediaSession.Callback` for the Watch player. Media button intents are
 * decoded here and dispatched through [WatchMediaKeyRouter] to the existing
 * Watch actions; all other controller interactions flow through the bound
 * [Player] ([WatchMedia3Player]) commands.
 */
@UnstableApi
internal class WatchMediaSessionCallback(
    private val actionsProvider: () -> WatchPlayerActions,
) : MediaSession.Callback {
    override fun onMediaButtonEvent(
        session: MediaSession,
        controllerInfo: MediaSession.ControllerInfo,
        intent: Intent,
    ): Boolean {
        val event = IntentCompat.getParcelableExtra(intent, Intent.EXTRA_KEY_EVENT, KeyEvent::class.java)
            ?: return false
        if (event.action != KeyEvent.ACTION_DOWN) return true
        return WatchMediaKeyRouter.dispatch(event.keyCode, actionsProvider())
    }
}

/**
 * Wires the Media3 [MediaSession] (Bluetooth, lock-screen, and TV media
 * controls including skip-to-previous / skip-to-next episode) on top of the
 * Watch [Player], and keeps PiP eligibility in sync with playback state.
 *
 * The session's playback state, actions, metadata and position are derived by
 * Media3 from the bound [WatchMedia3Player]; PiP parameters stay owned here
 * via [ActivityPipLeaseRegistry] / [PipStateHolder] so overlapping episode
 * transitions keep their existing reference-counted lease behaviour.
 */
@Composable
internal fun PlayerMediaSessionEffect(
    context: Context,
    activity: ComponentActivity?,
    player: Player,
    state: PlayerUiState,
    isPlaying: Boolean,
    actions: WatchPlayerActions,
) {
    val currentActions by rememberUpdatedState(actions)
    val mediaSession = remember(context, player) {
        MediaSession.Builder(context, player)
            .setId("$SESSION_ID-${WATCH_SESSION_SEQ.incrementAndGet()}")
            .setCallback(WatchMediaSessionCallback { currentActions })
            .build()
    }
    DisposableEffect(mediaSession) {
        onDispose { mediaSession.release() }
    }

    val pipOwner = remember { Any() }
    val videoStream = state.playback?.videoStreams?.firstOrNull()
    val videoWidth = videoStream?.width
    val videoHeight = videoStream?.height
    LaunchedEffect(
        isPlaying,
        state.ended,
        videoWidth,
        videoHeight,
        state.detail?.previousEpisode?.id,
        state.detail?.nextEpisode?.id,
        activity,
    ) {
        val ratio = if (videoWidth != null && videoHeight != null && videoWidth > 0 && videoHeight > 0) {
            Rational(videoWidth, videoHeight)
        } else {
            Rational(16, 9)
        }
        ActivityPipLeaseRegistry.update(activity, pipOwner, enabled = isPlaying && !state.ended, ratio = ratio)
    }
    DisposableEffect(activity) {
        ActivityPipLeaseRegistry.register(activity, pipOwner)
        onDispose {
            ActivityPipLeaseRegistry.release(activity, pipOwner)
        }
    }
}

private const val SESSION_ID = "VundabarWatchPlayer"
private val WATCH_SESSION_SEQ = java.util.concurrent.atomic.AtomicLong(0L)
