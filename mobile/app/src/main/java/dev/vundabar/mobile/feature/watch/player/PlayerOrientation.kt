package dev.vundabar.mobile.feature.watch.player

import android.content.pm.ActivityInfo
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.remember
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import java.util.WeakHashMap

/**
 * Pure-Kotlin reference-counted orientation lease for a single host activity.
 *
 * Captures the host's initial orientation only on the `0 -> 1` transition,
 * applies writes only for the topmost active lease with a non-null target,
 * and restores the saved orientation only on the `1 -> 0` transition (and only
 * if at least one orientation write occurred during the lease lifetime).
 */
internal class PlayerOrientationController(
    private val readOrientation: () -> Int,
    private val writeOrientation: (Int) -> Unit,
) {
    private data class Lease(
        val owner: Any,
        var targetOrientation: Int?,
    )

    private val leases = mutableListOf<Lease>()
    private var savedOrientation: Int? = null
    private var hasWrittenOrientation: Boolean = false

    val activeCount: Int
        get() = leases.size

    fun acquireOrUpdate(owner: Any, targetOrientation: Int?) {
        val existingIndex = leases.indexOfFirst { it.owner === owner }
        if (existingIndex >= 0) {
            leases[existingIndex].targetOrientation = targetOrientation
            if (existingIndex == leases.lastIndex && targetOrientation != null) {
                writeOrientation(targetOrientation)
                hasWrittenOrientation = true
            }
            return
        }

        if (leases.isEmpty()) {
            savedOrientation = readOrientation()
            hasWrittenOrientation = false
        }
        leases.add(Lease(owner = owner, targetOrientation = targetOrientation))
        if (targetOrientation != null) {
            writeOrientation(targetOrientation)
            hasWrittenOrientation = true
        }
    }

    fun release(owner: Any) {
        val removedIndex = leases.indexOfFirst { it.owner === owner }
        if (removedIndex < 0) return

        val wasTop = removedIndex == leases.lastIndex
        leases.removeAt(removedIndex)

        if (leases.isEmpty()) {
            val saved = savedOrientation
            val shouldRestore = hasWrittenOrientation
            savedOrientation = null
            hasWrittenOrientation = false
            if (shouldRestore && saved != null) {
                writeOrientation(saved)
            }
            return
        }

        if (wasTop) {
            val topTarget = leases.last().targetOrientation
            if (topTarget != null) {
                writeOrientation(topTarget)
                hasWrittenOrientation = true
            }
        }
    }
}

internal fun resolvePlayerTargetOrientation(
    mode: PlayerOrientationMode,
    isTv: Boolean,
    inPipMode: Boolean,
): Int? {
    if (isTv || inPipMode) return null
    return when (mode) {
        PlayerOrientationMode.Landscape -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        PlayerOrientationMode.Auto -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
    }
}

private object ActivityOrientationRegistry {
    private val controllers = WeakHashMap<ComponentActivity, PlayerOrientationController>()

    fun acquireOrUpdate(activity: ComponentActivity, owner: Any, targetOrientation: Int?) {
        synchronized(this) {
            val controller = controllers.getOrPut(activity) {
                PlayerOrientationController(
                    readOrientation = { activity.requestedOrientation },
                    writeOrientation = { orientation -> activity.requestedOrientation = orientation },
                )
            }
            controller.acquireOrUpdate(owner, targetOrientation)
        }
    }

    fun release(activity: ComponentActivity, owner: Any) {
        synchronized(this) {
            val controller = controllers[activity] ?: return
            controller.release(owner)
            if (controller.activeCount == 0) {
                controllers.remove(activity)
            }
        }
    }
}

/**
 * Forces horizontal (sensor-landscape) orientation while the Watch player is
 * active on phones/tablets when [mode] is [PlayerOrientationMode.Landscape],
 * regardless of the system auto-rotate lock. Uses a reference-counted lease
 * per [ComponentActivity] so overlapping episode transitions never capture
 * or leak a forced landscape orientation, and restores the prior
 * `requestedOrientation` only when the last player leaves. Skips TV and PiP.
 */
@Composable
fun PlayerOrientationEffect(
    activity: ComponentActivity?,
    mode: PlayerOrientationMode,
    isTv: Boolean,
    inPipMode: Boolean,
) {
    val owner = remember { Any() }
    val targetOrientation = resolvePlayerTargetOrientation(
        mode = mode,
        isTv = isTv,
        inPipMode = inPipMode,
    )

    DisposableEffect(activity, isTv) {
        if (activity == null || isTv) {
            return@DisposableEffect onDispose { }
        }
        onDispose {
            ActivityOrientationRegistry.release(activity, owner)
        }
    }

    DisposableEffect(activity, isTv, targetOrientation) {
        if (activity != null && !isTv) {
            ActivityOrientationRegistry.acquireOrUpdate(activity, owner, targetOrientation)
        }
        onDispose { }
    }
}
