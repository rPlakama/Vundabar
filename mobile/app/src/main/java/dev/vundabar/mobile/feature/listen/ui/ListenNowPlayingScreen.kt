package dev.vundabar.mobile.feature.listen.ui

import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Headphones
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Repeat
import androidx.compose.material.icons.rounded.RepeatOne
import androidx.compose.material.icons.rounded.Shuffle
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.SkipPrevious
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackPermissions
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackState
import dev.vundabar.mobile.feature.listen.playback.ListenQueueTrack
import dev.vundabar.mobile.feature.listen.playback.ListenRepeat
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.MediaScrubber
import dev.vundabar.mobile.ui.components.MediaScrubberColors
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatDuration
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.PlayerRemoteAction
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey

/** D-pad seek step inside Now Playing (mirrors the Watch player's 10 s remote step). */
private const val NOW_PLAYING_SEEK_STEP_MS: Long = 5_000L

/** Focus requesters shared by the explicit D-pad graph inside Now Playing. */
private class NowPlayingFocus {
    val close = FocusRequester()
    val scrubber = FocusRequester()
    val play = FocusRequester()
}

/**
 * Full-screen Now Playing (`listen/now`, immersive shell route).
 *
 * Layout adapts to the window:
 *  - narrow / portrait: single scrolling column (1:1 cover, metadata, transport,
 *    queue);
 *  - landscape compact height (≥520dp wide, <480dp tall): cover+metadata on the
 *    left, transport + queue on the right;
 *  - wide (≥720dp): two panes — cover/metadata/transport left, queue right.
 *
 * All controls are 48dp+ touch targets with visible focus rings; the transport
 * and scrubber are reachable by TV D-pad (explicit left/right seek, center
 * play/pause, up/down between close bar, scrubber, transport and queue). Queue
 * rows support select (tap), remove, reorder (Move up/down via overflow menu)
 * and Clear (confirmed). No Media3 UI, no glass/blur/glow.
 */
@Composable
fun ListenNowPlayingScreen(
    player: ListenPlayerViewModel,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    BackHandler(onBack = onClose)
    val state by player.state.collectAsStateWithLifecycle()
    val pendingPlay by player.pendingPlay.collectAsStateWithLifecycle()
    val lyricsCache by player.lyricsCache.collectAsStateWithLifecycle()
    var showLyrics by rememberSaveable { mutableStateOf(false) }
    val tv = LocalIsTelevision.current
    val context = LocalContext.current

    // Android 13+ media notification permission: ask once when playback starts.
    var askedNotificationPermission by rememberSaveable { mutableStateOf(false) }
    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions(),
    ) { }
    LaunchedEffect(state.isPlaying) {
        if (
            state.isPlaying &&
            !askedNotificationPermission &&
            !ListenPlaybackPermissions.hasNotificationPermission(context)
        ) {
            val required = ListenPlaybackPermissions.requiredRuntimePermissions()
            if (required.isNotEmpty()) {
                askedNotificationPermission = true
                permissionLauncher.launch(required)
            }
        }
    }

    val focus = remember { NowPlayingFocus() }
    val pendingSeekMs = remember { mutableLongStateOf(-1L) }
    val pendingDpadTargetMs = remember { mutableLongStateOf(-1L) }
    val scrubbing = remember { mutableStateOf(false) }
    val latestState by rememberUpdatedState(state)
    var confirmClear by remember { mutableStateOf(false) }
    val current = state.current

    LaunchedEffect(current?.id) {
        pendingSeekMs.longValue = -1L
        pendingDpadTargetMs.longValue = -1L
        scrubbing.value = false
    }
    // D-pad seeks can arrive faster than the controller publishes its new position;
    // clear the queued target once the state catches up so the next press steps from it.
    LaunchedEffect(state.positionMs, current?.id) {
        val queued = pendingDpadTargetMs.longValue
        if (queued >= 0L && kotlin.math.abs(state.positionMs - queued) <= 750L) {
            pendingDpadTargetMs.longValue = -1L
        }
    }
    // TV: land focus on Play so D-pad users can immediately toggle transport.
    LaunchedEffect(tv, current?.id) {
        if (tv && current != null) {
            withFrameNanos { }
            runCatching { focus.play.requestFocus() }
        }
    }

    val seekBy: (Long) -> Unit = { delta ->
        val latest = latestState
        val maxDuration = latest.durationMs.takeIf { it > 0L } ?: (latest.current?.durationMs ?: 0L)
        val base = pendingDpadTargetMs.longValue.takeIf { it >= 0L } ?: latest.positionMs
        val target = (base + delta).coerceAtLeast(0L)
        val clamped = if (maxDuration > 0L) target.coerceAtMost(maxDuration) else target
        pendingDpadTargetMs.longValue = clamped
        player.seekTo(clamped)
    }
    val onScrubFraction: (Float) -> Unit = { fraction ->
        val latest = latestState
        val maxDuration = latest.durationMs.takeIf { it > 0L } ?: (latest.current?.durationMs ?: 0L)
        if (maxDuration > 0L) {
            pendingSeekMs.longValue = (fraction.coerceIn(0f, 1f) * maxDuration).toLong()
            scrubbing.value = true
        }
    }
    val onScrubFinish: () -> Unit = {
        val target = pendingSeekMs.longValue
        if (target >= 0L) {
            val latest = latestState
            val maxDuration = latest.durationMs.takeIf { it > 0L } ?: (latest.current?.durationMs ?: 0L)
            player.seekTo(if (maxDuration > 0L) target.coerceIn(0L, maxDuration) else target)
        }
        pendingSeekMs.longValue = -1L
        scrubbing.value = false
    }

    LaunchedEffect(showLyrics, current?.id) {
        val id = current?.id
        if (showLyrics && id != null && id > 0L) player.loadLyricsFor(id)
    }

    Surface(
        modifier = modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.surface,
        contentColor = MaterialTheme.colorScheme.onSurface,
    ) {
        Box(modifier = Modifier.fillMaxSize().safeDrawingPadding()) {
            Column(modifier = Modifier.fillMaxSize()) {
                NowPlayingTopBar(
                    state = state,
                    focus = focus,
                    showLyrics = showLyrics,
                    onToggleLyrics = { showLyrics = !showLyrics },
                    onClose = onClose,
                )
                val error = state.error
                if (!error.isNullOrBlank()) {
                    ErrorBanner(
                        message = error,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
                when {
                    current == null && pendingPlay -> LoadingState(
                        label = "Starting playback…",
                        modifier = Modifier.weight(1f),
                    )
                    current == null || state.queue.isEmpty() -> Box(
                        modifier = Modifier.weight(1f).fillMaxWidth(),
                        contentAlignment = Alignment.Center,
                    ) {
                        EmptyState(
                            title = "Nothing playing",
                            message = "Pick an album, artist or track from your library to start listening.",
                            icon = Icons.Rounded.Headphones,
                            actionLabel = "Back",
                            onAction = onClose,
                        )
                    }
                    else -> {
                        val durationMs = state.durationMs.takeIf { it > 0L } ?: current.durationMs.coerceAtLeast(0L)
                        val pendingValue = pendingSeekMs.longValue
                        val displayPositionMs = when {
                            scrubbing.value && durationMs > 0L -> pendingValue.coerceIn(0L, durationMs)
                            scrubbing.value -> pendingValue.coerceAtLeast(0L)
                            durationMs > 0L -> state.positionMs.coerceIn(0L, durationMs)
                            else -> state.positionMs.coerceAtLeast(0L)
                        }
                        val scrubFraction = if (durationMs > 0L) {
                            (displayPositionMs.toFloat() / durationMs.toFloat()).coerceIn(0f, 1f)
                        } else {
                            0f
                        }
                        val onPlayIndex: (Int) -> Unit = { index -> player.playIndex(index) }
                        val onRemoveAt: (Int) -> Unit = { index -> player.removeAt(index) }
                        val onMove: (Int, Int) -> Unit = { from, to -> player.move(from, to) }
                        val requestClear: () -> Unit = { confirmClear = true }
                        val controls: @Composable (Modifier) -> Unit = { controlsModifier ->
                            NowPlayingControls(
                                state = state,
                                displayPositionMs = displayPositionMs,
                                durationMs = durationMs,
                                scrubFraction = scrubFraction,
                                focus = focus,
                                onScrubFraction = onScrubFraction,
                                onScrubFinish = onScrubFinish,
                                onSeekBy = seekBy,
                                onTogglePlayPause = player::togglePlayPause,
                                onPrevious = player::previous,
                                onNext = player::next,
                                onToggleShuffle = { player.setShuffle(!state.shuffle) },
                                onCycleRepeat = player::cycleRepeat,
                                modifier = controlsModifier,
                            )
                        }

                        BoxWithConstraints(modifier = Modifier.weight(1f).fillMaxWidth()) {
                            val twoPane = maxWidth >= 720.dp
                            val compactRow = !twoPane && maxWidth >= 520.dp && maxHeight >= 250.dp && maxHeight < 480.dp
                            when {
                                twoPane -> Row(modifier = Modifier.fillMaxSize()) {
                                    // Left pane scrolls if large font scale / an error banner push content past
                                    // the viewport, so transport controls are never clipped.
                                    val coverReserve = if (tv) 305.dp else 270.dp
                                    BoxWithConstraints(
                                        modifier = Modifier
                                            .weight(0.9f)
                                            .fillMaxHeight()
                                            .padding(start = 24.dp, end = 16.dp, top = 8.dp, bottom = 16.dp),
                                    ) {
                                        val coverSize = minOf(maxWidth, maxHeight - coverReserve).coerceIn(96.dp, 360.dp)
                                        Column(
                                            modifier = Modifier
                                                .fillMaxSize()
                                                .verticalScroll(rememberScrollState()),
                                            horizontalAlignment = Alignment.CenterHorizontally,
                                        ) {
                                            NowPlayingInfo(track = current, coverSize = coverSize)
                                            Spacer(Modifier.height(12.dp))
                                            controls(Modifier.fillMaxWidth())
                                        }
                                    }
                                    VerticalDivider(
                                        modifier = Modifier.fillMaxHeight().padding(vertical = 8.dp),
                                        color = MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.6f),
                                    )
                                    LazyColumn(
                                        modifier = Modifier.weight(1.1f).fillMaxHeight(),
                                        contentPadding = PaddingValues(top = 8.dp, bottom = 16.dp),
                                    ) {
                                        if (showLyrics) {
                                            item(key = "lyrics-wide") {
                                                NowPlayingLyricsPane(lyrics = lyricsCache[current.id])
                                            }
                                        } else {
                                            nowPlayingQueueItems(
                                                state = state,
                                                onPlayIndex = onPlayIndex,
                                                onRemoveAt = onRemoveAt,
                                                onMove = onMove,
                                                onRequestClear = requestClear,
                                            )
                                        }
                                    }
                                }
                                compactRow -> BoxWithConstraints(
                                    modifier = Modifier.fillMaxSize().padding(horizontal = 16.dp, vertical = 8.dp),
                                ) {
                                    val coverSize = minOf(
                                        maxWidth * 0.32f,
                                        (maxHeight - 120.dp).coerceAtLeast(96.dp),
                                        180.dp,
                                    )
                                    Row(
                                        modifier = Modifier.fillMaxSize(),
                                        horizontalArrangement = Arrangement.spacedBy(16.dp),
                                    ) {
                                        Column(
                                            modifier = Modifier
                                                .weight(0.42f)
                                                .fillMaxHeight()
                                                .verticalScroll(rememberScrollState()),
                                            horizontalAlignment = Alignment.Start,
                                        ) {
                                            NowPlayingInfo(
                                                track = current,
                                                coverSize = coverSize,
                                                compact = true,
                                                alignStart = true,
                                            )
                                        }
                                        Column(
                                            modifier = Modifier.weight(0.58f).fillMaxHeight(),
                                            verticalArrangement = Arrangement.spacedBy(2.dp),
                                        ) {
                                            controls(Modifier.fillMaxWidth())
                                            LazyColumn(
                                                modifier = Modifier.weight(1f).fillMaxWidth(),
                                                contentPadding = PaddingValues(bottom = 4.dp),
                                            ) {
                                                if (showLyrics) {
                                                    item(key = "lyrics-compact") {
                                                        NowPlayingLyricsPane(lyrics = lyricsCache[current.id])
                                                    }
                                                } else {
                                                    nowPlayingQueueItems(
                                                        state = state,
                                                        onPlayIndex = onPlayIndex,
                                                        onRemoveAt = onRemoveAt,
                                                        onMove = onMove,
                                                        onRequestClear = requestClear,
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                                else -> LazyColumn(
                                    modifier = Modifier.fillMaxSize(),
                                    contentPadding = PaddingValues(top = 8.dp, bottom = 24.dp),
                                    verticalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    item(key = "info") {
                                        BoxWithConstraints(
                                            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                                            contentAlignment = Alignment.Center,
                                        ) {
                                            val coverSize = minOf(maxWidth - 16.dp, 320.dp)
                                            NowPlayingInfo(track = current, coverSize = coverSize)
                                        }
                                    }
                                    item(key = "controls") {
                                        controls(Modifier.fillMaxWidth().padding(horizontal = 16.dp))
                                    }
                                    if (showLyrics) {
                                        item(key = "lyrics-portrait") {
                                            NowPlayingLyricsPane(
                                                lyrics = lyricsCache[current.id],
                                                modifier = Modifier.padding(horizontal = 16.dp),
                                            )
                                        }
                                    } else {
                                        nowPlayingQueueItems(
                                            state = state,
                                            onPlayIndex = onPlayIndex,
                                            onRemoveAt = onRemoveAt,
                                            onMove = onMove,
                                            onRequestClear = requestClear,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (confirmClear) {
        ClearQueueDialog(
            onConfirm = {
                confirmClear = false
                player.clear()
            },
            onDismiss = { confirmClear = false },
        )
    }
}

@Composable
private fun NowPlayingTopBar(
    state: ListenPlaybackState,
    focus: NowPlayingFocus,
    showLyrics: Boolean,
    onToggleLyrics: () -> Unit,
    onClose: () -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 4.dp, end = 12.dp, top = 4.dp, bottom = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(
            onClick = onClose,
            modifier = Modifier
                .focusRequester(focus.close)
                .focusProperties { down = focus.scrubber }
                .focusHighlight(CircleShape),
        ) {
            Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Close Now Playing")
        }
        Column(modifier = Modifier.weight(1f).padding(horizontal = 4.dp)) {
            Text(
                text = "Now Playing",
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val contextLabel = state.contextLabel
            if (!contextLabel.isNullOrBlank()) {
                Text(
                    text = contextLabel,
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        if (state.queue.isNotEmpty()) {
            androidx.compose.material3.FilterChip(
                selected = showLyrics,
                onClick = onToggleLyrics,
                label = { Text(if (showLyrics) "Queue" else "Lyrics") },
                modifier = Modifier.focusHighlight(CircleShape),
            )
        }
    }
}

@Composable
private fun NowPlayingLyricsPane(
    lyrics: ListenLyricsUiState?,
    modifier: Modifier = Modifier,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(14.dp),
        modifier = modifier.fillMaxWidth().padding(vertical = 8.dp),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Lyrics", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                lyrics?.sourceLabel?.let { StatusChip(text = it) }
            }
            when {
                lyrics == null || lyrics.loading -> Text(
                    text = "Loading lyrics…",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                lyrics.instrumental -> Text(
                    text = "Instrumental",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                !lyrics.text.isNullOrBlank() -> Text(
                    text = lyrics.text,
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                )
                else -> Text(
                    text = lyrics.error ?: "No lyrics found for this track.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun NowPlayingInfo(
    track: ListenQueueTrack,
    coverSize: Dp,
    modifier: Modifier = Modifier,
    compact: Boolean = false,
    alignStart: Boolean = false,
) {
    val alignment = if (alignStart) Alignment.Start else Alignment.CenterHorizontally
    val textAlign = if (alignStart) TextAlign.Start else TextAlign.Center
    Column(modifier = modifier, horizontalAlignment = alignment) {
        ArtworkImage(
            path = track.coverUrl,
            contentDescription = "Cover art for ${track.title}",
            seed = listenFallbackSeed(track.id),
            modifier = Modifier.size(coverSize),
            cornerRadius = 18.dp,
            monogram = track.title,
        )
        Spacer(Modifier.height(if (compact) 8.dp else 14.dp))
        Text(
            text = track.title,
            style = if (compact) MaterialTheme.typography.titleLarge else MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.Bold,
            textAlign = textAlign,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth(),
        )
        Spacer(Modifier.height(2.dp))
        Text(
            text = track.artist.trim().ifBlank { "Unknown Artist" },
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = textAlign,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.fillMaxWidth(),
        )
        if (track.album.isNotBlank()) {
            Text(
                text = track.album,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = textAlign,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

@Composable
private fun NowPlayingControls(
    state: ListenPlaybackState,
    displayPositionMs: Long,
    durationMs: Long,
    scrubFraction: Float,
    focus: NowPlayingFocus,
    onScrubFraction: (Float) -> Unit,
    onScrubFinish: () -> Unit,
    onSeekBy: (Long) -> Unit,
    onTogglePlayPause: () -> Unit,
    onPrevious: () -> Unit,
    onNext: () -> Unit,
    onToggleShuffle: () -> Unit,
    onCycleRepeat: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = formatDuration(displayPositionMs),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(
                text = formatDuration(durationMs),
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        MediaScrubber(
            fraction = scrubFraction,
            contentDescription = "Playback position, ${formatDuration(displayPositionMs)} of ${formatDuration(durationMs)}",
            focusRequester = focus.scrubber,
            upTarget = focus.close,
            downTarget = focus.play,
            colors = MediaScrubberColors(
                active = MaterialTheme.colorScheme.primary,
                inactive = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.32f),
            ),
            onRemoteKey = { event ->
                if (event.type != KeyEventType.KeyDown) return@MediaScrubber false
                when (TvKeyMapper.playerAction(event.key.toRemoteKey())) {
                    PlayerRemoteAction.SEEK_BACK -> {
                        onSeekBy(-NOW_PLAYING_SEEK_STEP_MS)
                        true
                    }
                    PlayerRemoteAction.SEEK_FORWARD -> {
                        onSeekBy(NOW_PLAYING_SEEK_STEP_MS)
                        true
                    }
                    PlayerRemoteAction.TOGGLE_PLAY -> {
                        onTogglePlayPause()
                        true
                    }
                    null -> false
                }
            },
            onScrubFraction = onScrubFraction,
            onScrubFinish = onScrubFinish,
            height = 48.dp,
            horizontalPadding = 0.dp,
            focusShape = RoundedCornerShape(12.dp),
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceEvenly,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ToggleControl(
                icon = Icons.Rounded.Shuffle,
                label = "Shuffle",
                stateText = if (state.shuffle) "On" else "Off",
                active = state.shuffle,
                onClick = onToggleShuffle,
                modifier = Modifier.focusProperties { up = focus.scrubber },
            )
            IconButton(
                onClick = onPrevious,
                modifier = Modifier
                    .size(52.dp)
                    .focusProperties { up = focus.scrubber }
                    .focusHighlight(CircleShape),
            ) {
                Icon(
                    imageVector = Icons.Rounded.SkipPrevious,
                    contentDescription = "Previous track",
                    modifier = Modifier.size(28.dp),
                )
            }
            val playLabel = when {
                state.isBuffering -> "Buffering — pause"
                state.isPlaying -> "Pause"
                else -> "Play"
            }
            FilledIconButton(
                onClick = onTogglePlayPause,
                modifier = Modifier
                    .size(64.dp)
                    .focusRequester(focus.play)
                    .focusProperties { up = focus.scrubber }
                    .focusHighlight(CircleShape),
            ) {
                if (state.isBuffering) {
                    CircularProgressIndicator(
                        modifier = Modifier
                            .size(26.dp)
                            .semantics { contentDescription = playLabel },
                        strokeWidth = 3.dp,
                        color = MaterialTheme.colorScheme.onPrimary,
                    )
                } else {
                    Icon(
                        imageVector = if (state.isPlaying) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                        contentDescription = playLabel,
                        modifier = Modifier.size(32.dp),
                    )
                }
            }
            IconButton(
                onClick = onNext,
                modifier = Modifier
                    .size(52.dp)
                    .focusProperties { up = focus.scrubber }
                    .focusHighlight(CircleShape),
            ) {
                Icon(
                    imageVector = Icons.Rounded.SkipNext,
                    contentDescription = "Next track",
                    modifier = Modifier.size(28.dp),
                )
            }
            ToggleControl(
                icon = if (state.repeat == ListenRepeat.ONE) Icons.Rounded.RepeatOne else Icons.Rounded.Repeat,
                label = "Repeat",
                stateText = listenRepeatLabel(state.repeat),
                active = state.repeat != ListenRepeat.OFF,
                onClick = onCycleRepeat,
                modifier = Modifier.focusProperties { up = focus.scrubber },
            )
        }
    }
}

@Composable
private fun ToggleControl(
    icon: ImageVector,
    label: String,
    stateText: String,
    active: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    IconButton(
        onClick = onClick,
        colors = IconButtonDefaults.iconButtonColors(
            containerColor = if (active) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent,
            contentColor = if (active) {
                MaterialTheme.colorScheme.onSecondaryContainer
            } else {
                MaterialTheme.colorScheme.onSurfaceVariant
            },
        ),
        modifier = modifier
            .size(48.dp)
            .focusHighlight(CircleShape),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            modifier = Modifier.size(24.dp).semantics { stateDescription = stateText },
        )
    }
}
