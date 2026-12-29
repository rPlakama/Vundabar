package dev.vundabar.mobile.feature.watch.player

import android.content.Context
import android.media.AudioManager
import androidx.activity.ComponentActivity
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.unit.IntSize

/**
 * Shared touch-gesture modifier for [PlayerScreen]:
 * - Single tap toggles HUD visibility.
 * - Double tap left/right seeks ±10s via [onStepSeek] (which also flushes progress).
 * - Double tap center toggles play/pause.
 * - Vertical drags adjust screen brightness (left half) or media volume (right half).
 */
@Composable
internal fun Modifier.playerTouchGestures(
    controlsLocked: Boolean,
    tv: Boolean,
    viewportSize: IntSize,
    context: Context,
    activity: ComponentActivity?,
    isPlaying: Boolean,
    onToggleControls: () -> Unit,
    onStepSeek: (Long) -> Unit,
    onTogglePlayback: () -> Unit,
    onShowOsd: (String, Float?) -> Unit,
): Modifier {
    var brightnessFraction by remember { mutableFloatStateOf(0.5f) }
    val audioManager = remember(context) { context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager }
    var dragStartX by remember { mutableFloatStateOf(0f) }

    return this
        .pointerInput(controlsLocked, tv, viewportSize) {
            if (tv) return@pointerInput
            detectTapGestures(
                onTap = { onToggleControls() },
                onDoubleTap = { offset ->
                    if (controlsLocked) return@detectTapGestures
                    val w = viewportSize.width.coerceAtLeast(1)
                    when {
                        offset.x < w * 0.35f -> onStepSeek(-10_000L)
                        offset.x > w * 0.65f -> onStepSeek(10_000L)
                        else -> {
                            onTogglePlayback()
                            onShowOsd(if (isPlaying) "Paused" else "Playing", null)
                        }
                    }
                },
            )
        }
        .pointerInput(controlsLocked, tv, viewportSize) {
            if (tv || controlsLocked) return@pointerInput
            detectVerticalDragGestures(
                onDragStart = { start -> dragStartX = start.x },
                onVerticalDrag = { _, dragAmount ->
                    val h = viewportSize.height.coerceAtLeast(1).toFloat()
                    val delta = -dragAmount / (h * 0.7f)
                    val w = viewportSize.width.coerceAtLeast(1)
                    if (dragStartX < w * 0.5f) {
                        brightnessFraction = (brightnessFraction + delta).coerceIn(0.05f, 1f)
                        activity?.window?.let { win ->
                            val lp = win.attributes
                            lp.screenBrightness = brightnessFraction
                            win.attributes = lp
                        }
                        onShowOsd("Brightness ${(brightnessFraction * 100).toInt()}%", brightnessFraction)
                    } else {
                        val am = audioManager ?: return@detectVerticalDragGestures
                        val maxVol = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                        val curVol = am.getStreamVolume(AudioManager.STREAM_MUSIC)
                        val nextVol = (curVol + (delta * maxVol * 1.4f)).toInt().coerceIn(0, maxVol)
                        am.setStreamVolume(AudioManager.STREAM_MUSIC, nextVol, 0)
                        val volFrac = nextVol.toFloat() / maxVol.toFloat()
                        onShowOsd("Volume ${(volFrac * 100).toInt()}%", volFrac)
                    }
                },
            )
        }
}
