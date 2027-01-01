package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.util.Rational
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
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

/**
 * Wires the platform [MediaSession] (Bluetooth, lock-screen, and TV media
 * controls including skip-to-previous / skip-to-next episode) and keeps PiP
 * eligibility in sync with playback state.
 */
@Composable
internal fun PlayerMediaSessionEffect(
    context: Context,
    activity: ComponentActivity?,
    state: PlayerUiState,
    isPlaying: Boolean,
    positionMs: Long,
    onResume: () -> Unit,
    onPause: () -> Unit,
    onSeekTo: (Long) -> Unit,
    onStepSeek: (Long) -> Unit,
    onSkipPrevious: () -> Unit,
    onSkipNext: () -> Unit,
) {
    val curResume by rememberUpdatedState(onResume)
    val curPause by rememberUpdatedState(onPause)
    val curSeekTo by rememberUpdatedState(onSeekTo)
    val curStepSeek by rememberUpdatedState(onStepSeek)
    val curPrev by rememberUpdatedState(onSkipPrevious)
    val curNext by rememberUpdatedState(onSkipNext)

    val mediaSession = remember(context) {
        MediaSession(context, "VundabarWatchPlayer").apply {
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() = curResume()
                override fun onPause() = curPause()
                override fun onSeekTo(pos: Long) = curSeekTo(pos)
                override fun onFastForward() = curStepSeek(10_000L)
                override fun onRewind() = curStepSeek(-10_000L)
                override fun onSkipToPrevious() = curPrev()
                override fun onSkipToNext() = curNext()
            })
            isActive = true
        }
    }
    DisposableEffect(mediaSession) {
        onDispose {
            mediaSession.isActive = false
            mediaSession.release()
        }
    }

    val pipOwner = remember { Any() }

    LaunchedEffect(isPlaying, state.ended, positionMs, state.playbackSpeed, state.detail?.previousEpisode?.id, state.detail?.nextEpisode?.id, activity) {
        val videoStream = state.playback?.videoStreams?.firstOrNull()
        val ratio = if (videoStream?.width != null && videoStream.height != null && videoStream.width > 0 && videoStream.height > 0) {
            Rational(videoStream.width, videoStream.height)
        } else {
            Rational(16, 9)
        }
        ActivityPipLeaseRegistry.update(activity, pipOwner, enabled = isPlaying && !state.ended, ratio = ratio)
        val actions = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_SEEK_TO or
            PlaybackState.ACTION_FAST_FORWARD or PlaybackState.ACTION_REWIND or
            (if (state.detail?.previousEpisode != null) PlaybackState.ACTION_SKIP_TO_PREVIOUS else 0L) or
            (if (state.detail?.nextEpisode != null) PlaybackState.ACTION_SKIP_TO_NEXT else 0L)
        val pbState = if (isPlaying) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED
        mediaSession.setPlaybackState(
            PlaybackState.Builder()
                .setActions(actions)
                .setState(pbState, positionMs, state.playbackSpeed)
                .build(),
        )
    }
    DisposableEffect(activity) {
        ActivityPipLeaseRegistry.register(activity, pipOwner)
        onDispose {
            ActivityPipLeaseRegistry.release(activity, pipOwner)
        }
    }
}
