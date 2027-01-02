package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.core.rust.RustQueueCommand
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/**
 * App-singleton Listen playback coordinator.
 *
 * Owns the native Rust engine handle, mirrors the queue for Compose, maps
 * polled snapshots into [ListenPlaybackState], and keeps
 * [ListenPlaybackService] alive while playback is active. It is also the
 * command backend behind the Media3 player adapter ([ListenMedia3Target]):
 * Media3 exposes the standard Jetpack `Player`/`MediaSession` surface, while
 * this controller and the Rust engine remain the single decoder/output/queue
 * implementation.
 *
 * Threading: every mutation and poll runs on a single serial dispatcher
 * (provided by `ListenPlaybackModule`), so public methods are safe to call
 * from the main thread and commands never race snapshots. [state] is a
 * `StateFlow` safe to collect from Compose or the service.
 *
 * Graceful degradation: when `libvundabar_mobile_core.so` is absent (`isNative
 * = false`) the queue still mirrors every edit for UI visibility, playback
 * commands never throw, and play attempts surface a readable `error` instead.
 */
@Singleton
class ListenPlaybackController @Inject constructor(
    private val engine: ListenPlaybackEngine,
    private val credentialsSource: ListenCredentialsSource,
    private val serviceLauncher: ListenPlaybackServiceLauncher,
    @ListenPlaybackDispatcher private val dispatcher: CoroutineDispatcher,
) : ListenMedia3Target {
    private val scope = CoroutineScope(SupervisorJob() + dispatcher)

    private val _state = MutableStateFlow(ListenPlaybackStateMapper.initial(engine.isAvailable))
    val state: StateFlow<ListenPlaybackState> = _state.asStateFlow()

    /** Latest snapshot for the Media3 adapter (read on the main thread). */
    override fun currentState(): ListenPlaybackState = _state.value

    private var mirror = ListenQueueMirror()
    private var handle: Long = 0L
    private var nativeReady: Boolean = engine.isAvailable
    private var pollJob: Job? = null
    private var serviceRequested: Boolean = false
    private var lastSnapshotState: String = "idle"

    // ---------------------------------------------------------------------
    // Public UI API (stable names)
    // ---------------------------------------------------------------------

    /**
     * Replace the queue with [tracks] and start playing at [startIndex]
     * (clamped). `shuffle`/`repeat` preferences persist across queue loads,
     * matching the web Listen engine; [contextLabel] labels the source.
     */
    fun playQueue(tracks: List<ListenQueueTrack>, startIndex: Int = 0, contextLabel: String? = null) {
        scope.launch {
            if (tracks.isEmpty()) {
                clearInternal()
                return@launch
            }
            val previousMirror = mirror
            mirror = ListenQueueMath.setQueue(mirror, tracks, startIndex, contextLabel)
            if (!engine.isAvailable) {
                nativeReady = false
                _state.value = ListenPlaybackStateMapper.unavailable(
                    _state.value,
                    mirror,
                    ListenPlaybackErrors.NATIVE_UNAVAILABLE,
                )
                return@launch
            }
            val hadHandle = handle > 0L
            val h = ensureHandle()
            if (h <= 0L) {
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = true)
                    .copy(isNative = false, error = ListenPlaybackErrors.ENGINE_START_FAILED)
                return@launch
            }
            val accepted = sendSetQueue(h, autoplay = true)
            if (!accepted) {
                if (!hadHandle) releaseHandle()
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = false)
                    .copy(isNative = nativeReady, error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = true)
                .copy(isNative = true, error = null)
            startPolling()
            refreshSnapshot()
            ensureServiceStarted()
        }
    }

    /**
     * Replace the queue from the Media3 adapter (`Player.setMediaItems`).
     *
     * [autoplay] mirrors Media3's `playWhenReady`: a playing/buffering player
     * starts the new queue immediately (like [playQueue]), while a paused
     * player only mirrors it and seeds the engine on the next [play]. When an
     * engine handle already exists the native queue is swapped in paused; when
     * none exists yet the mirror is seeded lazily by [play].
     */
    override fun replaceQueue(
        tracks: List<ListenQueueTrack>,
        startIndex: Int,
        contextLabel: String?,
        autoplay: Boolean,
        startPositionMs: Long,
    ) {
        if (autoplay) {
            playQueue(tracks, startIndex, contextLabel)
            if (startPositionMs > 0L) seekTo(startPositionMs)
            return
        }
        scope.launch { replaceQueuePausedInternal(tracks, startIndex, contextLabel, startPositionMs) }
    }

    /** Toggle between play and pause based on the current transport state. */
    fun togglePlayPause() {
        scope.launch {
            val current = _state.value
            if (current.isPlaying || current.isBuffering) pauseInternal() else playInternal()
        }
    }

    /**
     * Resume playback. If the engine handle was released (e.g. after the
     * foreground service was stopped), the mirrored queue is re-seeded first.
     */
    override fun play() {
        scope.launch { playInternal() }
    }

    override fun pause() {
        scope.launch { pauseInternal() }
    }

    /** Seek the active stream, clamped to the known duration. */
    override fun seekTo(ms: Long) {
        scope.launch {
            if (mirror.queue.isEmpty()) return@launch
            val target = ListenPlaybackEncoding.clampPosition(ms, _state.value)
            if (!engine.isAvailable) {
                nativeReady = false
                _state.value = _state.value.copy(isNative = false, positionMs = target)
                return@launch
            }
            val h = handle
            if (h <= 0L) {
                _state.value = _state.value.copy(positionMs = target)
                return@launch
            }
            if (!engine.seekTo(h, target)) {
                _state.value = _state.value.copy(error = ListenPlaybackErrors.SEEK_FAILED)
                return@launch
            }
            _state.value = _state.value.copy(
                positionMs = target,
                error = _state.value.error?.takeUnless { it == ListenPlaybackErrors.SEEK_FAILED },
            )
            refreshSnapshot()
        }
    }

    /** Manual next track using the native queue's repeat/shuffle rules. */
    override fun next() {
        scope.launch { stepQueue(forward = true) }
    }

    /** Previous track, or restart the current track when past the 3s threshold. */
    override fun previous() {
        scope.launch { stepQueue(forward = false) }
    }

    /** Select and play the queue item at [index] (native `play_index`). */
    override fun playIndex(index: Int) {
        scope.launch {
            if (index !in mirror.queue.indices) return@launch
            val previousMirror = mirror
            mirror = ListenQueueMath.playIndex(mirror, index)
            if (!engine.isAvailable) {
                nativeReady = false
                _state.value = ListenPlaybackStateMapper.unavailable(
                    _state.value,
                    mirror,
                    ListenPlaybackErrors.NATIVE_UNAVAILABLE,
                )
                return@launch
            }
            val hadHandle = handle > 0L
            val h = ensureHandle()
            if (h <= 0L) {
                mirror = previousMirror
                _state.value = _state.value.copy(isNative = false, error = ListenPlaybackErrors.ENGINE_START_FAILED)
                return@launch
            }
            val accepted = if (hadHandle) {
                engine.queueCommand(h, RustQueueCommand.playIndex(index))
            } else {
                sendSetQueue(h, autoplay = true)
            }
            if (!accepted) {
                if (!hadHandle) releaseHandle()
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = false)
                    .copy(isNative = nativeReady, error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = true)
                .copy(isNative = true, error = null)
            startPolling()
            refreshSnapshot()
            ensureServiceStarted()
        }
    }

    /** Enable/disable shuffle while keeping the current track selected. */
    override fun setShuffle(enabled: Boolean) {
        scope.launch {
            val previousMirror = mirror
            val nextMirror = ListenQueueMath.setShuffle(mirror, enabled)
            if (!engine.isAvailable) {
                nativeReady = false
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = false)
                return@launch
            }
            val h = handle
            if (h <= 0L) {
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = nativeReady)
                return@launch
            }
            if (!engine.queueCommand(h, RustQueueCommand.setShuffle(enabled))) {
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror)
                    .copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            mirror = nextMirror
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = true)
            refreshSnapshot()
        }
    }

    /** Cycle repeat `off -> all -> one -> off` (native `cycle_repeat`). */
    fun cycleRepeat() {
        scope.launch {
            val previousMirror = mirror
            val nextMirror = ListenQueueMath.cycleRepeat(mirror)
            if (!engine.isAvailable) {
                nativeReady = false
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = false)
                return@launch
            }
            val h = handle
            if (h <= 0L) {
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = nativeReady)
                return@launch
            }
            if (!engine.queueCommand(h, RustQueueCommand.cycleRepeat())) {
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror)
                    .copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            mirror = nextMirror
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = true)
            refreshSnapshot()
        }
    }

    /**
     * Set repeat mode directly (`off`/`all`/`one`) for Media3 `setRepeatMode`.
     * The native contract only exposes `cycle_repeat`, so the controller walks
     * the cycle (at most two steps) until it reaches [mode].
     */
    override fun setRepeat(mode: String) {
        scope.launch { setRepeatInternal(ListenRepeat.normalize(mode)) }
    }

    /** Append a track to the queue (if nothing is playing yet it is only mirrored until [play]). */
    override fun enqueue(track: ListenQueueTrack) {
        scope.launch {
            val previousMirror = mirror
            val nextMirror = ListenQueueMath.enqueue(mirror, track)
            if (!engine.isAvailable) {
                nativeReady = false
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = false)
                return@launch
            }
            val h = handle
            if (h <= 0L) {
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = nativeReady)
                return@launch
            }
            val accepted = engine.queueCommand(
                h,
                RustQueueCommand.enqueue(ListenPlaybackEncoding.toRustItem(track, credentialsSource.current())),
            )
            if (!accepted) {
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror)
                    .copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            mirror = nextMirror
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = true)
            refreshSnapshot()
        }
    }

    /** Insert a track immediately after the current one (or at the front when idle). */
    fun playNext(track: ListenQueueTrack) {
        scope.launch {
            val previousMirror = mirror
            val nextMirror = ListenQueueMath.playNext(mirror, track)
            if (!engine.isAvailable) {
                nativeReady = false
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = false)
                return@launch
            }
            val h = handle
            if (h <= 0L) {
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = nativeReady)
                return@launch
            }
            val accepted = engine.queueCommand(
                h,
                RustQueueCommand.playNext(ListenPlaybackEncoding.toRustItem(track, credentialsSource.current())),
            )
            if (!accepted) {
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror)
                    .copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            mirror = nextMirror
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = true)
            refreshSnapshot()
        }
    }

    /** Remove the queue item at [index]; removing the current item advances to the next. */
    override fun removeAt(index: Int) {
        scope.launch {
            if (index !in mirror.queue.indices) return@launch
            val previousMirror = mirror
            val nextMirror = ListenQueueMath.removeAt(mirror, index)
            if (!engine.isAvailable) {
                nativeReady = false
                mirror = nextMirror
                if (mirror.queue.isEmpty()) {
                    releaseHandle()
                    stopService()
                }
                _state.value = ListenPlaybackStateMapper.applyQueue(
                    _state.value,
                    mirror,
                    resetPlayback = mirror.queue.isEmpty(),
                ).copy(isNative = false)
                return@launch
            }
            val h = handle
            if (h <= 0L) {
                mirror = nextMirror
                if (mirror.queue.isEmpty()) stopService()
                _state.value = ListenPlaybackStateMapper.applyQueue(
                    _state.value,
                    mirror,
                    resetPlayback = mirror.queue.isEmpty(),
                ).copy(isNative = nativeReady)
                return@launch
            }
            if (!engine.queueCommand(h, RustQueueCommand.removeAt(index))) {
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror)
                    .copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            mirror = nextMirror
            if (mirror.queue.isEmpty()) {
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = true)
                    .copy(isNative = true, error = null)
                releaseHandle()
                stopService()
                return@launch
            }
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = true)
            refreshSnapshot()
        }
    }

    /** Move the item at [from] to [to], keeping the current selection on the same track. */
    override fun move(from: Int, to: Int) {
        scope.launch {
            if (from !in mirror.queue.indices || to !in mirror.queue.indices || from == to) return@launch
            val previousMirror = mirror
            val nextMirror = ListenQueueMath.move(mirror, from, to)
            if (!engine.isAvailable) {
                nativeReady = false
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = false)
                return@launch
            }
            val h = handle
            if (h <= 0L) {
                mirror = nextMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = nativeReady)
                return@launch
            }
            if (!engine.queueCommand(h, RustQueueCommand.move(from, to))) {
                mirror = previousMirror
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror)
                    .copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return@launch
            }
            mirror = nextMirror
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = true)
            refreshSnapshot()
        }
    }

    /** Stop playback, clear the queue, release the native handle and stop the service. */
    override fun clear() {
        scope.launch { clearInternal() }
    }

    /** Set output volume (0f..1f); used by audio-focus ducking in the service. */
    fun setVolume(volume: Float) {
        scope.launch {
            if (!volume.isFinite()) return@launch
            val clamped = volume.coerceIn(0f, 1f)
            val h = handle
            if (h <= 0L || !engine.isAvailable || !nativeReady) return@launch
            if (!engine.setVolume(h, clamped)) {
                _state.value = _state.value.copy(error = ListenPlaybackErrors.VOLUME_FAILED)
            }
        }
    }

    /**
     * Release native resources and cancel polling; the singleton is terminal
     * afterwards (sign-out / tests). [clear] is the non-terminal stop action.
     */
    fun release() {
        scope.launch {
            clearInternal()
            scope.cancel()
        }
    }

    /**
     * Called by [ListenPlaybackService] in `onDestroy`: destroys the engine
     * handle and stops polling while keeping the queue mirror so the next
     * [play] can re-seed a fresh handle.
     */
    fun onServiceDestroyed() {
        scope.launch {
            serviceRequested = false
            releaseHandle()
            _state.value = _state.value.copy(isPlaying = false, isBuffering = false)
        }
    }

    // ---------------------------------------------------------------------
    // Internal command helpers
    // ---------------------------------------------------------------------

    private suspend fun playInternal() {
        if (mirror.queue.isEmpty()) return
        if (!engine.isAvailable) {
            nativeReady = false
            _state.value = ListenPlaybackStateMapper.unavailable(
                _state.value,
                mirror,
                ListenPlaybackErrors.NATIVE_UNAVAILABLE,
            )
            return
        }
        val hadHandle = handle > 0L
        val h = ensureHandle()
        if (h <= 0L) {
            _state.value = _state.value.copy(isNative = false, error = ListenPlaybackErrors.ENGINE_START_FAILED)
            return
        }
        val accepted = when {
            !hadHandle -> sendSetQueue(h, autoplay = true)
            _state.value.isEnded || lastSnapshotState == "ended" -> {
                val index = mirror.currentIndex.coerceAtLeast(0)
                engine.queueCommand(h, RustQueueCommand.playIndex(index)) || engine.play(h)
            }
            else -> engine.play(h)
        }
        if (!accepted) {
            _state.value = _state.value.copy(isNative = nativeReady, error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
            return
        }
        _state.value = _state.value.copy(isNative = true, error = null, isEnded = false)
        startPolling()
        refreshSnapshot()
        ensureServiceStarted()
    }

    private suspend fun pauseInternal() {
        if (!engine.isAvailable) {
            nativeReady = false
            _state.value = _state.value.copy(isNative = false, isPlaying = false, isBuffering = false)
            return
        }
        val h = handle
        if (h <= 0L) {
            _state.value = _state.value.copy(isPlaying = false, isBuffering = false)
            return
        }
        if (!engine.pause(h)) {
            _state.value = _state.value.copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
            return
        }
        _state.value = _state.value.copy(isPlaying = false, isBuffering = false)
        refreshSnapshot()
    }

    private suspend fun stepQueue(forward: Boolean) {
        if (mirror.queue.isEmpty()) return
        val previous = _state.value
        if (!engine.isAvailable) {
            nativeReady = false
            val target = if (forward) {
                ListenQueueMath.nextIndex(mirror)
            } else {
                ListenQueueMath.previousIndex(mirror, previous.positionMs)
            }
            if (target < 0) {
                _state.value = ListenPlaybackStateMapper.applyQueue(previous, mirror)
                    .copy(isNative = false, isEnded = true, isPlaying = false, isBuffering = false)
                return
            }
            mirror = mirror.copy(currentIndex = target)
            _state.value = ListenPlaybackStateMapper.applyQueue(previous, mirror, resetPlayback = true)
                .copy(isNative = false, isEnded = false, error = previous.error)
            return
        }
        val hadHandle = handle > 0L
        val h = ensureHandle()
        if (h <= 0L) {
            _state.value = _state.value.copy(isNative = false, error = ListenPlaybackErrors.ENGINE_START_FAILED)
            return
        }
        if (!hadHandle) {
            if (!sendSetQueue(h, autoplay = true)) {
                releaseHandle()
                _state.value = _state.value.copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return
            }
            startPolling()
            refreshSnapshot()
        }
        val command = if (forward) RustQueueCommand.next() else RustQueueCommand.previous()
        if (!engine.queueCommand(h, command)) {
            _state.value = _state.value.copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
            return
        }
        _state.value = _state.value.copy(isNative = true, error = null)
        refreshSnapshot()
        ensureServiceStarted()
    }

    private fun clearInternal() {
        mirror = ListenQueueMath.clear(mirror)
        val h = handle
        if (h > 0L && engine.isAvailable) {
            engine.queueCommand(h, RustQueueCommand.clear())
        }
        releaseHandle()
        stopService()
        _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = true).copy(
            isNative = nativeReady,
            error = null,
            isEnded = false,
            isAudioOnly = false,
            positionMs = 0L,
            durationMs = 0L,
        )
    }

    private suspend fun replaceQueuePausedInternal(
        tracks: List<ListenQueueTrack>,
        startIndex: Int,
        contextLabel: String?,
        startPositionMs: Long,
    ) {
        if (tracks.isEmpty()) {
            clearInternal()
            return
        }
        val previousMirror = mirror
        mirror = ListenQueueMath.setQueue(mirror, tracks, startIndex, contextLabel)
        if (!engine.isAvailable) {
            nativeReady = false
            _state.value = ListenPlaybackStateMapper.unavailable(
                _state.value,
                mirror,
                ListenPlaybackErrors.NATIVE_UNAVAILABLE,
            )
            return
        }
        val h = handle
        if (h <= 0L) {
            // No engine session yet: mirror only; play() seeds the native queue from it.
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = true)
                .copy(isNative = nativeReady, error = null)
            return
        }
        if (!sendSetQueue(h, autoplay = false)) {
            mirror = previousMirror
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = false)
                .copy(isNative = nativeReady, error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
            return
        }
        _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror, resetPlayback = true)
            .copy(isNative = true, error = null)
        refreshSnapshot()
        if (startPositionMs > 0L) {
            val target = ListenPlaybackEncoding.clampPosition(startPositionMs, _state.value)
            if (engine.seekTo(h, target)) {
                _state.value = _state.value.copy(positionMs = target)
            }
        }
    }

    private suspend fun setRepeatInternal(target: String) {
        if (ListenRepeat.normalize(mirror.repeat) == target) {
            if (_state.value.repeat != target) _state.value = _state.value.copy(repeat = target)
            return
        }
        if (!engine.isAvailable) {
            nativeReady = false
            mirror = mirror.copy(repeat = target)
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = false)
            return
        }
        val h = handle
        if (h <= 0L) {
            mirror = mirror.copy(repeat = target)
            _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = nativeReady)
            return
        }
        var next = mirror.copy(repeat = ListenRepeat.normalize(mirror.repeat))
        while (ListenRepeat.normalize(next.repeat) != target) {
            if (!engine.queueCommand(h, RustQueueCommand.cycleRepeat())) {
                // Keep the mirror aligned with any cycle step the engine already accepted.
                mirror = next
                _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror)
                    .copy(error = ListenPlaybackErrors.NATIVE_COMMAND_FAILED)
                return
            }
            next = next.copy(repeat = ListenRepeat.cycle(next.repeat))
        }
        mirror = next
        _state.value = ListenPlaybackStateMapper.applyQueue(_state.value, mirror).copy(isNative = true, error = null)
        refreshSnapshot()
    }

    // ---------------------------------------------------------------------
    // Engine / snapshot plumbing
    // ---------------------------------------------------------------------

    private fun ensureHandle(): Long {
        if (handle > 0L) return handle
        if (!engine.isAvailable) {
            nativeReady = false
            return 0L
        }
        val created = runCatching { engine.create() }.getOrDefault(0L)
        if (created <= 0L) {
            nativeReady = false
            return 0L
        }
        handle = created
        nativeReady = true
        return handle
    }

    private fun releaseHandle() {
        val h = handle
        handle = 0L
        stopPolling()
        lastSnapshotState = "idle"
        if (h > 0L) runCatching { engine.destroy(h) }
    }

    private fun startPolling() {
        if (pollJob?.isActive == true) return
        pollJob = scope.launch {
            while (isActive) {
                refreshSnapshot()
                delay(POLL_INTERVAL_MS)
            }
        }
    }

    private fun stopPolling() {
        pollJob?.cancel()
        pollJob = null
    }

    /** Read one snapshot and publish the mapped state (also called after each command). */
    internal fun refreshSnapshot() {
        val h = handle
        val snapshot = if (h > 0L && nativeReady) engine.snapshot(h) else null
        if (snapshot != null) {
            lastSnapshotState = snapshot.state.trim().lowercase()
            adoptQueueFromSnapshot(snapshot)
        }
        _state.value = ListenPlaybackStateMapper.applySnapshot(
            previous = _state.value,
            mirror = mirror,
            snapshot = snapshot,
            isNative = nativeReady,
        )
    }

    private fun adoptQueueFromSnapshot(snapshot: RustPlayerSnapshot) {
        var next = mirror
        val snapIndex = snapshot.queueIndex
        if (snapIndex in next.queue.indices) {
            next = next.copy(currentIndex = snapIndex)
        } else if (next.queue.isEmpty()) {
            next = next.copy(currentIndex = -1)
        }
        if (snapshot.queueLen > 0 || snapshot.queueIndex >= 0) {
            next = next.copy(
                shuffle = snapshot.shuffle,
                repeat = ListenRepeat.normalize(snapshot.repeat),
            )
        }
        mirror = next
    }

    private fun sendSetQueue(handle: Long, autoplay: Boolean): Boolean {
        val command = ListenPlaybackEncoding.setQueueCommand(
            mirror = mirror,
            credentials = credentialsSource.current(),
            autoplay = autoplay,
        )
        return engine.queueCommand(handle, command)
    }

    private fun ensureServiceStarted() {
        val current = _state.value
        if (serviceRequested || !nativeReady || current.queue.isEmpty() || current.isEnded) return
        serviceRequested = runCatching { serviceLauncher.start() }.getOrDefault(false)
    }

    private fun stopService() {
        val wasRequested = serviceRequested
        serviceRequested = false
        if (wasRequested) runCatching { serviceLauncher.stop() }
    }

    private companion object {
        const val POLL_INTERVAL_MS: Long = 250L
    }
}
