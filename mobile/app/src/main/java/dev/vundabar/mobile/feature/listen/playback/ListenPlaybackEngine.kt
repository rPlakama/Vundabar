package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.rust.RustPlayerBridge
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.core.rust.RustQueueCommand

/**
 * Thin seam over the native Rust player so [ListenPlaybackController] stays
 * pure-JVM testable with a fake engine while production uses [NativeListenPlaybackEngine].
 */
interface ListenPlaybackEngine {
    val isAvailable: Boolean
    fun create(): Long
    fun destroy(handle: Long)
    fun queueCommand(handle: Long, command: RustQueueCommand): Boolean
    fun play(handle: Long): Boolean
    fun pause(handle: Long): Boolean
    fun seekTo(handle: Long, positionMs: Long): Boolean
    fun setVolume(handle: Long, volume: Float): Boolean
    fun snapshot(handle: Long): RustPlayerSnapshot?
}

/** Production engine backed by `libvundabar_mobile_core.so` JNI exports. */
object NativeListenPlaybackEngine : ListenPlaybackEngine {
    override val isAvailable: Boolean get() = RustPlayerBridge.isNativeLoaded

    override fun create(): Long = RustPlayerBridge.createSafe()

    override fun destroy(handle: Long) = RustPlayerBridge.destroySafe(handle)

    override fun queueCommand(handle: Long, command: RustQueueCommand): Boolean =
        RustPlayerBridge.queueCommandSafe(handle, command)

    override fun play(handle: Long): Boolean = RustPlayerBridge.playSafe(handle)

    override fun pause(handle: Long): Boolean = RustPlayerBridge.pauseSafe(handle)

    override fun seekTo(handle: Long, positionMs: Long): Boolean = RustPlayerBridge.seekSafe(handle, positionMs)

    override fun setVolume(handle: Long, volume: Float): Boolean = RustPlayerBridge.setVolumeSafe(handle, volume)

    override fun snapshot(handle: Long): RustPlayerSnapshot? = RustPlayerBridge.snapshotSafe(handle)
}

/** Reads the current server credentials snapshot (auth headers, base URL, CSRF token). */
fun interface ListenCredentialsSource {
    fun current(): ServerCredentials?
}

/**
 * Starts/stops the foreground [ListenPlaybackService]. The controller only
 * asks the launcher to start once playback is accepted by the engine; a failed
 * start (e.g. background FGS restriction) is reported as `false` and never
 * crashes playback that is already running in the foreground.
 */
interface ListenPlaybackServiceLauncher {
    fun start(): Boolean
    fun stop()
}
