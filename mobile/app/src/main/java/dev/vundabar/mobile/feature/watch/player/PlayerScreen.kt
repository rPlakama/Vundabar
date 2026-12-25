package dev.vundabar.mobile.feature.watch.player

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.rounded.Audiotrack
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Forward10
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Replay10
import androidx.compose.material.icons.rounded.SkipNext
import androidx.compose.material.icons.rounded.Subtitles
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.key.KeyEvent
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.Player
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.AspectRatioFrameLayout
import androidx.media3.ui.PlayerView
import dev.vundabar.mobile.core.network.AuthHeaders
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.formatDuration
import dev.vundabar.mobile.ui.theme.LocalIsTelevision
import dev.vundabar.mobile.ui.tv.PlayerRemoteAction
import dev.vundabar.mobile.ui.tv.TvKeyMapper
import dev.vundabar.mobile.ui.tv.toRemoteKey
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive

/**
 * Immersive Media3/ExoPlayer surface (Direct HTTP Range + HLS remux/transcode).
 *
 * - M3 controls: play/pause, ±10s, Skip Intro pill, chapter label, timeline
 *   scrubber, track picker (audio renegotiates `playback-info`, subtitles
 *   switch side-loaded WebVTT), next-episode / replay on completion.
 * - Progress sync is throttled (~5s while playing) and forced on pause/exit
 *   through [PlayerViewModel.reportProgress] → offline queue on network loss.
 * - Playback end marks the item watched and offers the next episode.
 * - Trickplay hover previews and Stats-for-Nerds are Web-only affordances
 *   (noted as mobile divergences in README); chapters/skip-intro are kept.
 */
@Composable
fun PlayerScreen(
    onBack: () -> Unit,
    onOpenNext: (Long) -> Unit,
    viewModel: PlayerViewModel = hiltViewModel(),
) {
    val state by viewModel.state.collectAsStateWithLifecycle()
    val context = LocalContext.current

    var player by remember { mutableStateOf<ExoPlayer?>(null) }
    var playerError by remember { mutableStateOf<String?>(null) }
    var positionMs by remember { mutableLongStateOf(0L) }
    var durationMs by remember { mutableLongStateOf(0L) }
    var isPlaying by remember { mutableStateOf(false) }
    var endedReported by remember { mutableStateOf(false) }
    var showTracks by remember { mutableStateOf(false) }
    var scrubFraction by remember { mutableStateOf<Float?>(null) }

    val currentPlayback by rememberUpdatedState(state.playback)
    val currentVm by rememberUpdatedState(viewModel)

    // Television / D-pad / keyboard focus: the player surface itself is a focus
    // target that handles seek ±10s and play/pause while it holds focus; moving
    // focus down/up reaches the on-screen controls, which keep their native keys.
    val tv = LocalIsTelevision.current
    val rootFocus = remember { FocusRequester() }
    var rootFocused by remember { mutableStateOf(false) }

    fun togglePlayback() {
        val exo = player ?: return
        if (exo.isPlaying) {
            exo.pause()
            viewModel.reportProgress(exo.currentPosition, durationMs, force = true)
        } else {
            if (exo.playbackState == Player.STATE_ENDED) exo.seekTo(0L)
            exo.play()
        }
    }

    val onRemoteKey: (KeyEvent) -> Boolean = { event ->
        if (!tv || !rootFocused || event.type != KeyEventType.KeyDown) {
            false
        } else {
            when (TvKeyMapper.playerAction(event.key.toRemoteKey())) {
                PlayerRemoteAction.SEEK_BACK -> {
                    val exo = player
                    if (exo != null) {
                        exo.seekTo((exo.currentPosition - 10_000L).coerceAtLeast(0L))
                        true
                    } else {
                        false
                    }
                }
                PlayerRemoteAction.SEEK_FORWARD -> {
                    val exo = player
                    if (exo != null) {
                        exo.seekTo((exo.currentPosition + 10_000L).coerceAtMost(durationMs.coerceAtLeast(0L)))
                        true
                    } else {
                        false
                    }
                }
                PlayerRemoteAction.TOGGLE_PLAY -> {
                    togglePlayback()
                    true
                }
                null -> false
            }
        }
    }

    // Build/release the ExoPlayer with authenticated data-source headers.
    DisposableEffect(state.authHeaders, state.baseUrl) {
        val headers = mapOf("User-Agent" to AuthHeaders.USER_AGENT) + state.authHeaders
        val dataSourceFactory = DefaultHttpDataSource.Factory()
            .setDefaultRequestProperties(headers)
            .setConnectTimeoutMs(10_000)
            .setReadTimeoutMs(30_000)
            .setAllowCrossProtocolRedirects(true)
        val exo = ExoPlayer.Builder(context)
            .setMediaSourceFactory(DefaultMediaSourceFactory(dataSourceFactory))
            .build()
        exo.addListener(object : Player.Listener {
            override fun onPlayerError(error: PlaybackException) {
                playerError = error.errorCodeName + (error.message?.let { ": $it" } ?: "")
            }
        })
        player = exo
        onDispose {
            runCatching { exo.release() }
            if (player === exo) player = null
        }
    }

    // (Re)load the media item whenever the playback plan or subtitle changes.
    var lastPlayback by remember { mutableStateOf<PlaybackInfo?>(null) }
    LaunchedEffect(state.playback, state.selectedSubtitle?.index, player) {
        val exo = player ?: return@LaunchedEffect
        val plan = state.playback ?: return@LaunchedEffect
        val item = PlayerMediaFactory.buildMediaItem(plan, state.selectedSubtitle, state.baseUrl) ?: return@LaunchedEffect
        playerError = null
        val isNewPlan = lastPlayback != plan
        val target = if (isNewPlan) state.startPositionMs else exo.currentPosition
        lastPlayback = plan
        if (isNewPlan) endedReported = false
        exo.setMediaItem(item, target.coerceAtLeast(0L))
        exo.prepare()
        exo.playWhenReady = true
    }

    // Position/duration/ended polling.
    LaunchedEffect(player) {
        val exo = player ?: return@LaunchedEffect
        while (isActive) {
            positionMs = exo.currentPosition.coerceAtLeast(0L)
            val d = exo.duration.takeIf { it != C.TIME_UNSET && it > 0L } ?: currentPlayback?.durationMs ?: 0L
            durationMs = d
            isPlaying = exo.isPlaying
            if (exo.playbackState == Player.STATE_ENDED && !endedReported) {
                endedReported = true
                currentVm.reportEnded(positionMs, d)
            }
            delay(250)
        }
    }

    // Throttled progress sync while playing.
    LaunchedEffect(player) {
        val exo = player ?: return@LaunchedEffect
        while (isActive) {
            delay(5_000)
            if (exo.isPlaying) {
                val d = exo.duration.takeIf { it != C.TIME_UNSET && it > 0L } ?: currentPlayback?.durationMs ?: 0L
                if (d > 0L) currentVm.reportProgress(exo.currentPosition, d)
            }
        }
    }

    LaunchedEffect(tv, player) {
        if (tv && player != null) {
            delay(150)
            runCatching { rootFocus.requestFocus() }
        }
    }

    val leave: () -> Unit = {
        val exo = player
        if (exo != null && durationMs > 0L) {
            viewModel.reportProgress(exo.currentPosition, durationMs, force = true)
        }
        viewModel.stopSession()
        onBack()
    }
    BackHandler(onBack = leave)

    val playback = state.playback
    when {
        state.loading && playback == null -> Box(modifier = Modifier.fillMaxSize()) {
            Column(modifier = Modifier.fillMaxSize()) {
                PageHeading(title = "Player", onBack = leave)
                LoadingState("Preparing playback…")
            }
        }
        state.error != null && playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Player", onBack = leave)
            ErrorState(
                message = state.error.orEmpty(),
                onRetry = viewModel::load,
                title = "Couldn't start playback",
            )
        }
        playback == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Player", onBack = leave)
            LoadingState("Preparing playback…")
        }
        else -> {
            val plan = playback!!
            val intro = PlayerMediaFactory.activeIntroSegment(plan, positionMs)
            val chapter = PlayerMediaFactory.currentChapter(plan, positionMs)
            val nextChapterStart = PlayerMediaFactory.nextChapterStart(plan, positionMs)
            val fraction = scrubFraction ?: if (durationMs > 0L) (positionMs.toFloat() / durationMs.toFloat()).coerceIn(0f, 1f) else 0f

            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black)
                    .onPreviewKeyEvent(onRemoteKey)
                    .onFocusChanged { rootFocused = it.isFocused }
                    .focusRequester(rootFocus)
                    .focusable(),
            ) {
                AndroidView(
                    factory = { ctx ->
                        PlayerView(ctx).apply {
                            useController = false
                            resizeMode = AspectRatioFrameLayout.RESIZE_MODE_FIT
                            setShutterBackgroundColor(android.graphics.Color.BLACK)
                            player = player
                        }
                    },
                    update = { view -> view.player = player },
                    modifier = Modifier.fillMaxSize(),
                )

                Column(
                    modifier = Modifier
                        .fillMaxSize()
                        .statusBarsPadding()
                        .navigationBarsPadding()
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
                            IconButton(onClick = leave) {
                                Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                            }
                        }
                        Surface(
                            shape = RoundedCornerShape(14.dp),
                            color = MaterialTheme.colorScheme.surfaceContainerHigh,
                            modifier = Modifier.weight(1f),
                        ) {
                            Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)) {
                                Text(
                                    text = state.detail?.item?.title ?: "Now playing",
                                    style = MaterialTheme.typography.titleSmall,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = buildString {
                                        append(state.tierLabel.ifBlank { plan.tier.label })
                                        chapter?.let { ch ->
                                            append(" · ")
                                            append(ch.label)
                                        }
                                    },
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }

                    Spacer(Modifier.weight(1f))

                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (playerError != null) {
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.errorContainer,
                                contentColor = MaterialTheme.colorScheme.onErrorContainer,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(modifier = Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Text(
                                        text = "Playback problem: ${playerError}",
                                        style = MaterialTheme.typography.bodySmall,
                                        modifier = Modifier.weight(1f),
                                    )
                                    TextButton(onClick = { playerError = null; viewModel.load() }) { Text("Retry") }
                                }
                            }
                        }
                        if (state.message != null) {
                            Surface(
                                shape = RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Text(
                                    text = state.message.orEmpty(),
                                    style = MaterialTheme.typography.bodySmall,
                                    modifier = Modifier.padding(10.dp),
                                )
                            }
                        }
                        if (state.ended) {
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                                val next = state.detail?.nextEpisode
                                if (next != null) {
                                    FilledTonalButton(onClick = {
                                        val exo = player
                                        if (exo != null && durationMs > 0L) viewModel.reportProgress(durationMs, durationMs, force = true)
                                        onOpenNext(next.id)
                                    }) {
                                        Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(18.dp))
                                        Spacer(Modifier.width(6.dp))
                                        Text("Next episode")
                                    }
                                }
                                FilledTonalButton(onClick = {
                                    viewModel.dismissEnded()
                                    endedReported = false
                                    player?.seekTo(0L)
                                    player?.play()
                                }) { Text("Replay") }
                            }
                        }
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            if (intro != null) {
                                FilledTonalButton(onClick = {
                                    player?.seekTo(intro.endMs)
                                    viewModel.reportProgress(intro.endMs, durationMs, force = true)
                                }) {
                                    Icon(Icons.Rounded.SkipNext, contentDescription = null, modifier = Modifier.size(18.dp))
                                    Spacer(Modifier.width(6.dp))
                                    Text("Skip intro")
                                }
                            }
                            if (nextChapterStart != null && !state.ended) {
                                FilledTonalButton(onClick = { player?.seekTo(nextChapterStart) }) {
                                    Spacer(Modifier.width(2.dp))
                                    Text("Next chapter")
                                }
                            }
                        }
                        Slider(
                            value = fraction,
                            onValueChange = { scrubFraction = it },
                            onValueChangeFinished = {
                                val exo = player
                                val target = scrubFraction
                                if (exo != null && target != null && durationMs > 0L) {
                                    exo.seekTo((target * durationMs).toLong())
                                }
                                scrubFraction = null
                            },
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(
                                text = formatDuration(if (scrubFraction != null) (scrubFraction!! * durationMs).toLong() else positionMs),
                                style = MaterialTheme.typography.labelMedium,
                                color = Color.White,
                            )
                            Spacer(Modifier.weight(1f))
                            Text(
                                text = formatDuration(durationMs),
                                style = MaterialTheme.typography.labelMedium,
                                color = Color.White,
                            )
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceEvenly,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            IconButton(onClick = {
                                val exo = player ?: return@IconButton
                                exo.seekTo((exo.currentPosition - 10_000L).coerceAtLeast(0L))
                            }) {
                                Icon(Icons.Rounded.Replay10, contentDescription = "Back 10 seconds", tint = Color.White, modifier = Modifier.size(30.dp))
                            }
                            FilledTonalIconButton(
                                onClick = { togglePlayback() },
                                modifier = Modifier.size(60.dp),
                            ) {
                                Icon(
                                    imageVector = if (isPlaying) Icons.Rounded.Pause else Icons.Rounded.PlayArrow,
                                    contentDescription = if (isPlaying) "Pause" else "Play",
                                    modifier = Modifier.size(32.dp),
                                )
                            }
                            IconButton(onClick = {
                                val exo = player ?: return@IconButton
                                exo.seekTo((exo.currentPosition + 10_000L).coerceAtMost(durationMs.coerceAtLeast(0L)))
                            }) {
                                Icon(Icons.Rounded.Forward10, contentDescription = "Forward 10 seconds", tint = Color.White, modifier = Modifier.size(30.dp))
                            }
                            IconButton(onClick = { showTracks = true }) {
                                Icon(Icons.Rounded.Subtitles, contentDescription = "Audio and subtitle tracks", tint = Color.White, modifier = Modifier.size(28.dp))
                            }
                        }
                    }
                }
            }

            if (showTracks) {
                TrackPickerSheet(
                    playback = plan,
                    selectedAudio = state.selectedAudioIndex,
                    selectedSubtitleIndex = state.selectedSubtitle?.index,
                    onSelectAudio = { index ->
                        viewModel.chooseAudio(index, player?.currentPosition ?: positionMs)
                        showTracks = false
                    },
                    onSelectSubtitle = { track ->
                        viewModel.chooseSubtitle(track)
                        showTracks = false
                    },
                    onDismiss = { showTracks = false },
                )
            }
        }
    }
}

@Composable
private fun TrackPickerSheet(
    playback: PlaybackInfo,
    selectedAudio: Int?,
    selectedSubtitleIndex: Int?,
    onSelectAudio: (Int?) -> Unit,
    onSelectSubtitle: (SubtitleTrackDto?) -> Unit,
    onDismiss: () -> Unit,
) {
    val sheetState = rememberModalBottomSheetState()
    val firstFocus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        delay(250)
        runCatching { firstFocus.requestFocus() }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text("Audio", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            if (playback.audioStreams.isEmpty()) {
                Text("No selectable audio streams.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            playback.audioStreams.forEachIndexed { index, stream ->
                TrackRow(
                    icon = Icons.Rounded.Audiotrack,
                    label = stream.displayLabel,
                    selected = stream.index == selectedAudio,
                    onClick = { onSelectAudio(stream.index) },
                    modifier = if (index == 0) Modifier.focusRequester(firstFocus) else Modifier,
                )
            }
            Spacer(Modifier.height(6.dp))
            Text("Subtitles", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            TrackRow(
                icon = Icons.Rounded.Subtitles,
                label = "Off",
                selected = selectedSubtitleIndex == null,
                onClick = { onSelectSubtitle(null) },
                modifier = if (playback.audioStreams.isEmpty()) Modifier.focusRequester(firstFocus) else Modifier,
            )
            if (playback.subtitleTracks.isEmpty()) {
                Text("No subtitle tracks for this item.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            playback.subtitleTracks.forEach { track ->
                TrackRow(
                    icon = Icons.Rounded.Subtitles,
                    label = track.displayLabel,
                    selected = track.index == selectedSubtitleIndex,
                    onClick = { onSelectSubtitle(track) },
                )
            }
        }
    }
}

@Composable
private fun TrackRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    FocusableSurface(
        onClick = onClick,
        shape = RoundedCornerShape(12.dp),
        color = if (selected) MaterialTheme.colorScheme.secondaryContainer else MaterialTheme.colorScheme.surfaceContainerLow,
        contentColor = if (selected) MaterialTheme.colorScheme.onSecondaryContainer else MaterialTheme.colorScheme.onSurface,
        modifier = modifier.fillMaxWidth(),
    ) {
        Row(modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, contentDescription = null, modifier = Modifier.size(20.dp))
            Spacer(Modifier.width(10.dp))
            Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
            if (selected) {
                Icon(Icons.Rounded.Check, contentDescription = "Selected", modifier = Modifier.size(18.dp))
            }
        }
    }
}
