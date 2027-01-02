package dev.vundabar.mobile.feature.listen.playback

import android.net.Uri
import androidx.media3.common.AudioAttributes
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer

/**
 * Pure mapping between the Listen controller model ([ListenPlaybackState]) and
 * the Media3 player model (`SimpleBasePlayer.State`, `MediaItem`, `MediaMetadata`).
 *
 * Everything here is plain JVM code: no Android `Looper`/`Service` is needed, so
 * the state/timeline mapping and the repeat/shuffle conversion are unit-testable
 * without an instrumented device. The in-house Rust engine remains the only
 * decoder/output backend; Media3 only sees this projected view of its state.
 */
object ListenMedia3Mapping {
    /** Seek-back/forward increments exposed to Media3 controllers and media keys. */
    const val SEEK_BACK_INCREMENT_MS: Long = 10_000L
    const val SEEK_FORWARD_INCREMENT_MS: Long = 10_000L

    /** Media3 forwards `seekToPrevious` to the engine before this position; matches the engine's 3s restart rule. */
    const val MAX_SEEK_TO_PREVIOUS_POSITION_MS: Long = LISTEN_RESTART_THRESHOLD_MS

    /**
     * Media3 player commands this player actually handles.
     *
     * Deliberately does NOT advertise volume, speed, track selection or video
     * surface commands: audio focus ducking is owned by the service, and the
     * native engine has no speed/track-selection surface.
     *
     * Exposed as a plain code list because `Player.Commands` is backed by the
     * Android `SparseBooleanArray` (a stub on the JVM), so tests assert this
     * list while [availableCommands] builds the real Media3 command set.
     */
    val availableCommandCodes: List<Int> = listOf(
        Player.COMMAND_PLAY_PAUSE,
        Player.COMMAND_PREPARE,
        Player.COMMAND_STOP,
        Player.COMMAND_SEEK_TO_DEFAULT_POSITION,
        Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
        Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM,
        Player.COMMAND_SEEK_TO_PREVIOUS,
        Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM,
        Player.COMMAND_SEEK_TO_NEXT,
        Player.COMMAND_SEEK_TO_MEDIA_ITEM,
        Player.COMMAND_SEEK_BACK,
        Player.COMMAND_SEEK_FORWARD,
        Player.COMMAND_SET_SHUFFLE_MODE,
        Player.COMMAND_SET_REPEAT_MODE,
        Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
        Player.COMMAND_GET_TIMELINE,
        Player.COMMAND_GET_METADATA,
        Player.COMMAND_GET_AUDIO_ATTRIBUTES,
        Player.COMMAND_SET_MEDIA_ITEM,
        Player.COMMAND_CHANGE_MEDIA_ITEMS,
        Player.COMMAND_RELEASE,
    )

    private val COMMANDS: Player.Commands = Player.Commands.Builder()
        .addAll(*availableCommandCodes.toIntArray())
        .build()

    private val AUDIO_ATTRIBUTES: AudioAttributes = AudioAttributes.Builder()
        .setUsage(C.USAGE_MEDIA)
        .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
        .build()

    /** Player commands advertised to MediaSession controllers and the notification provider. */
    fun availableCommands(): Player.Commands = COMMANDS

    /** Media attributes reported to MediaSession (music usage, for focus/ducking policies). */
    fun audioAttributes(): AudioAttributes = AUDIO_ATTRIBUTES

    /** Map the engine repeat string (`off`/`all`/`one`) to a Media3 `Player.REPEAT_MODE_*`. */
    fun repeatMode(repeat: String): Int = when (ListenRepeat.normalize(repeat)) {
        ListenRepeat.ALL -> Player.REPEAT_MODE_ALL
        ListenRepeat.ONE -> Player.REPEAT_MODE_ONE
        else -> Player.REPEAT_MODE_OFF
    }

    /** Map a Media3 `Player.REPEAT_MODE_*` to the engine repeat string; unknown values fall back to `off`. */
    fun repeatString(mode: Int): String = when (mode) {
        Player.REPEAT_MODE_ALL -> ListenRepeat.ALL
        Player.REPEAT_MODE_ONE -> ListenRepeat.ONE
        else -> ListenRepeat.OFF
    }

    /**
     * Stable playlist UID for a queue item: track id plus its occurrence among
     * earlier items with the same id (same scheme as the Compose queue key), so
     * duplicate tracks stay unique while moves keep their identity.
     */
    fun queueKey(track: ListenQueueTrack, index: Int, queue: List<ListenQueueTrack>): String {
        val occurrence = if (index in queue.indices) queue.subList(0, index).count { it.id == track.id } else 0
        return "queue-${track.id}-$occurrence"
    }

    /**
     * Build Media3 metadata for one track. [contextLabel] becomes the subtitle so
     * MediaSessions/notifications can show the queue source; [trackNumber] and
     * [totalTracks] are 1-based positions in the current queue.
     */
    fun toMediaMetadata(
        track: ListenQueueTrack,
        contextLabel: String? = null,
        trackNumber: Int? = null,
        totalTracks: Int? = null,
    ): MediaMetadata {
        val builder = MediaMetadata.Builder()
        track.title.takeIf { it.isNotBlank() }?.let { builder.setTitle(it) }
        track.artist.takeIf { it.isNotBlank() }?.let { builder.setArtist(it) }
        track.album.takeIf { it.isNotBlank() }?.let { builder.setAlbumTitle(it) }
        contextLabel?.takeIf { it.isNotBlank() }?.let { builder.setSubtitle(it) }
        if (track.durationMs > 0L) builder.setDurationMs(track.durationMs)
        artworkUri(track.coverUrl)?.let { builder.setArtworkUri(it) }
        if (trackNumber != null && trackNumber > 0) builder.setTrackNumber(trackNumber)
        if (totalTracks != null && totalTracks > 0) builder.setTotalTrackCount(totalTracks)
        return builder.build()
    }

    /**
     * Build the Media3 [MediaItem] for a queue track. The raw (possibly relative)
     * stream URL is carried as the item URI for external controllers; the native
     * engine resolves it with credentials itself when it plays the queue.
     */
    fun toMediaItem(
        track: ListenQueueTrack,
        metadata: MediaMetadata = toMediaMetadata(track),
    ): MediaItem {
        val builder = MediaItem.Builder()
            .setMediaId(track.id.toString())
            .setMediaMetadata(metadata)
        track.url.takeIf { it.isNotBlank() }?.let { builder.setUri(it) }
        return builder.build()
    }

    /**
     * Map a Media3 [MediaItem] back to a queue track.
     *
     * When the media id matches a track already in [known] (whether from the
     * current queue or from the same `setMediaItems` call), the original track
     * is returned verbatim so native-only hints (HLS/tier/session/resume) are
     * preserved. Unknown items are reconstructed from their metadata/URI, which
     * is what an external controller can provide.
     */
    fun toQueueTrack(item: MediaItem, known: List<ListenQueueTrack> = emptyList()): ListenQueueTrack {
        val mediaId = item.mediaId
        known.firstOrNull { it.id.toString() == mediaId }?.let { return it }
        val metadata = item.mediaMetadata
        val uri = item.localConfiguration?.uri?.toString()
            ?: item.requestMetadata.mediaUri?.toString()
            ?: ""
        return ListenQueueTrack(
            id = mediaId.toLongOrNull() ?: 0L,
            title = metadata.title?.toString().orEmpty(),
            artist = metadata.artist?.toString().orEmpty(),
            album = metadata.albumTitle?.toString().orEmpty(),
            coverUrl = metadata.artworkUri?.toString(),
            durationMs = metadata.durationMs ?: 0L,
            url = uri,
        )
    }

    /** Map a batch of Media3 items; [known] is the queue they came from (if any). */
    fun toQueueTracks(items: List<MediaItem>, known: List<ListenQueueTrack> = emptyList()): List<ListenQueueTrack> =
        items.map { toQueueTrack(it, known) }

    /** Map the Listen error string to a Media3 [PlaybackException], or `null` when healthy. */
    fun playbackError(error: String?): PlaybackException? {
        val message = error?.takeIf { it.isNotBlank() } ?: return null
        return PlaybackException(message, null, PlaybackException.ERROR_CODE_UNSPECIFIED)
    }

    /**
     * Map one controller state snapshot onto a [SimpleBasePlayer.State].
     *
     * Rules mirroring Media3's State invariants:
     *  - empty queue -> `STATE_IDLE` with `INDEX_UNSET` and no position;
     *  - error -> `STATE_IDLE` + `playerError` (Media3 only allows errors in idle);
     *  - ended -> `STATE_ENDED` (play button then restarts the current item);
     *  - buffering -> `STATE_BUFFERING`, `playWhenReady = true`, `isLoading = true`;
     *  - playing -> `STATE_READY`, `playWhenReady = true`;
     *  - paused -> `STATE_READY`, `playWhenReady = false`;
     *  - the current item's duration is the engine-reported `state.durationMs`
     *    so `Player.getDuration()` matches the seek bar / native snapshot.
     */
    fun mapState(state: ListenPlaybackState): SimpleBasePlayer.State {
        val queue = state.queue
        val error = playbackError(state.error)
        val playbackState = when {
            queue.isEmpty() || error != null -> Player.STATE_IDLE
            state.isEnded -> Player.STATE_ENDED
            state.isBuffering -> Player.STATE_BUFFERING
            else -> Player.STATE_READY
        }
        val playWhenReady = playbackState == Player.STATE_BUFFERING ||
            (playbackState == Player.STATE_READY && state.isPlaying)
        val isLoading = state.isBuffering &&
            playbackState != Player.STATE_IDLE &&
            playbackState != Player.STATE_ENDED
        val currentIndex = if (queue.isEmpty()) {
            C.INDEX_UNSET
        } else {
            state.currentIndex.takeIf { it in queue.indices } ?: 0
        }
        val items = queue.mapIndexed { index, track ->
            val uid = queueKey(track, index, queue)
            val metadata = toMediaMetadata(track, state.contextLabel, index + 1, queue.size)
            val durationMs = if (index == currentIndex) state.durationMs else track.durationMs
            SimpleBasePlayer.MediaItemData.Builder(uid)
                .setMediaItem(toMediaItem(track, metadata))
                .setMediaMetadata(metadata)
                .setIsSeekable(true)
                .setDurationUs(if (durationMs > 0L) durationMs * 1_000L else C.TIME_UNSET)
                .build()
        }
        return SimpleBasePlayer.State.Builder()
            .setAvailableCommands(COMMANDS)
            .setPlayWhenReady(playWhenReady, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackState(playbackState)
            .setPlayerError(error)
            .setRepeatMode(repeatMode(state.repeat))
            .setShuffleModeEnabled(state.shuffle)
            .setIsLoading(isLoading)
            .setSeekBackIncrementMs(SEEK_BACK_INCREMENT_MS)
            .setSeekForwardIncrementMs(SEEK_FORWARD_INCREMENT_MS)
            .setMaxSeekToPreviousPositionMs(MAX_SEEK_TO_PREVIOUS_POSITION_MS)
            .setAudioAttributes(AUDIO_ATTRIBUTES)
            .setPlaylist(items)
            .setCurrentMediaItemIndex(currentIndex)
            .setContentPositionMs(state.positionMs.coerceAtLeast(0L))
            .setPlaylistMetadata(playlistMetadata(state.contextLabel))
            .setVolume(1f)
            .build()
    }

    /**
     * Translate a Media3 range move (`moveMediaItems(from, to, newIndex)`) into
     * the single-item [ListenPlaybackController.move] calls the engine supports.
     *
     * Media3 removes `[from, to)` and inserts the block at `newIndex` in the
     * post-removal list (`Util.moveItems`); returning the ordered `(from, to)`
     * pairs lets the adapter replay the exact same permutation. Empty when the
     * move is a no-op or out of bounds.
     *
     * The block is shifted with the smaller number of single-item moves:
     *  - moving left: either move the block items to the left (front to back)
     *    or shift the preceding items to the right (back to front);
     *  - moving right: either shift the following items to the left (front to
     *    back) or move the block items to the right (back to front).
     */
    fun rangeMoveSteps(size: Int, from: Int, to: Int, newIndex: Int): List<Pair<Int, Int>> {
        if (from !in 0 until size || to <= from || to > size) return emptyList()
        val count = to - from
        val insertAt = newIndex.coerceIn(0, size - count)
        if (insertAt == from) return emptyList()
        if (insertAt < from) {
            val leftShift = from - insertAt
            return if (leftShift < count) {
                // Shift the items before the block rightwards, back to front.
                (leftShift - 1 downTo 0).map { offset -> (insertAt + offset) to (insertAt + count + offset) }
            } else {
                // Move the block items leftwards, front to back.
                (0 until count).map { offset -> (from + offset) to (insertAt + offset) }
            }
        }
        val rightShift = insertAt - from
        return if (rightShift < count) {
            // Shift the items after the block leftwards, front to back.
            (0 until rightShift).map { offset -> (to + offset) to (from + offset) }
        } else {
            // Move the block items rightwards, back to front.
            (count - 1 downTo 0).map { offset -> (from + offset) to (insertAt + offset) }
        }
    }

    private fun playlistMetadata(contextLabel: String?): MediaMetadata {
        val label = contextLabel?.takeIf { it.isNotBlank() } ?: return MediaMetadata.EMPTY
        return MediaMetadata.Builder().setTitle(label).build()
    }

    private fun artworkUri(coverUrl: String?): Uri? {
        val raw = coverUrl?.trim().orEmpty()
        if (raw.isEmpty()) return null
        return runCatching { Uri.parse(raw) }.getOrNull()
    }
}
