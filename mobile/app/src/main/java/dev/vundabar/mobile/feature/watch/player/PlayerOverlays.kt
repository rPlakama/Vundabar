package dev.vundabar.mobile.feature.watch.player

import android.content.res.Configuration
import android.graphics.Bitmap
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.displayCutoutPadding
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AspectRatio
import androidx.compose.material.icons.rounded.Audiotrack
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.HighQuality
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.ScreenLockLandscape
import androidx.compose.material.icons.rounded.ScreenRotation
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Subtitles
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SecondaryTabRow
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Tab
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import coil3.BitmapImage
import coil3.SingletonImageLoader
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import dev.vundabar.mobile.R
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto
import dev.vundabar.mobile.core.network.dto.TrickplayManifestDto
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.formatDuration
import dev.vundabar.mobile.ui.theme.AudioDecodePreference
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import kotlinx.coroutines.delay

/** Telemetry snapshot for the Stats-for-Nerds diagnostic card. */
data class PlayerStatsInfo(
    val engine: String,
    val tier: String,
    val fallbackRung: String,
    val resolution: String,
    val videoCodec: String,
    val audioCodec: String,
    val bufferedAheadMs: Long,
    val droppedFrames: Long,
    val speed: Float,
    val aspectMode: String,
    val hlsSessionId: String?,
    val hdrFormat: String? = null,
    val videoDelivery: String? = null,
    val audioDelivery: String? = null,
    val audioOutputChannels: Int? = null,
    val badges: List<String> = emptyList(),
    val warning: String? = null,
)

@Composable
fun PlayerStatsOverlay(
    stats: PlayerStatsInfo,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh.copy(alpha = 0.94f),
        contentColor = MaterialTheme.colorScheme.onSurface,
        modifier = modifier.width(280.dp),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    text = stringResource(R.string.player_stats_title),
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                IconButton(
                    onClick = onClose,
                    modifier = Modifier.size(48.dp).focusHighlight(CircleShape),
                ) {
                    Icon(Icons.Rounded.Close, contentDescription = stringResource(R.string.player_stats_close), modifier = Modifier.size(18.dp))
                }
            }
            StatLine("Engine", stats.engine)
            StatLine("Tier", stats.tier)
            StatLine("Ladder", stats.fallbackRung)
            StatLine("Video", "${stats.videoCodec.ifBlank { "auto" }} · ${stats.resolution.ifBlank { "—" }}")
            if (!stats.hdrFormat.isNullOrBlank()) {
                StatLine("HDR / DV", stats.hdrFormat)
            }
            if (!stats.videoDelivery.isNullOrBlank()) {
                StatLine("V.Deliv", stats.videoDelivery)
            }
            StatLine("Audio", stats.audioCodec.ifBlank { "auto" })
            if (!stats.audioDelivery.isNullOrBlank()) {
                val chSuffix = stats.audioOutputChannels?.takeIf { it > 0 }?.let { " · ${it}ch" }.orEmpty()
                StatLine("A.Deliv", "${stats.audioDelivery}$chSuffix")
            }
            if (stats.badges.isNotEmpty()) {
                StatLine("Badges", stats.badges.joinToString(" · "))
            }
            StatLine("Buffer", String.format(java.util.Locale.US, "%.1fs ahead", stats.bufferedAheadMs / 1000.0))
            StatLine("Dropped", stats.droppedFrames.toString())
            StatLine("Rate / Fit", String.format(java.util.Locale.US, "%.2g× · %s", stats.speed, stats.aspectMode))
            if (!stats.hlsSessionId.isNullOrBlank()) {
                StatLine("Session", stats.hlsSessionId.take(12))
            }
            if (!stats.warning.isNullOrBlank()) {
                Text(
                    text = stats.warning,
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.error,
                    modifier = Modifier.padding(top = 2.dp),
                )
            }
        }
    }
}

@Composable
private fun StatLine(label: String, value: String) {
    Row(modifier = Modifier.fillMaxWidth()) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.width(72.dp),
        )
        Text(
            text = value,
            style = MaterialTheme.typography.labelSmall.copy(fontFamily = FontFamily.Monospace),
            maxLines = 1,
        )
    }
}

/** Cropped Trickplay sprite preview bubble rendered above the timeline scrubber. */
@Composable
fun TrickplayPreviewBubble(
    manifest: TrickplayManifestDto,
    positionMs: Long,
    baseUrl: String,
    modifier: Modifier = Modifier,
) {
    val preview = remember(manifest, positionMs) { manifest.previewFor(positionMs) } ?: return
    val absoluteUrl = remember(baseUrl, preview.url) { ServerOrigin.resolve(baseUrl, preview.url) }
    val context = LocalContext.current
    var bitmap by remember(absoluteUrl) { mutableStateOf<Bitmap?>(null) }

    LaunchedEffect(absoluteUrl) {
        val req = ImageRequest.Builder(context).data(absoluteUrl).build()
        val result = runCatching { SingletonImageLoader.get(context).execute(req) }.getOrNull()
        bitmap = ((result as? SuccessResult)?.image as? BitmapImage)?.bitmap
    }

    Surface(
        shape = RoundedCornerShape(12.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHighest,
        tonalElevation = 4.dp,
        modifier = modifier,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            modifier = Modifier.padding(4.dp),
        ) {
            Box(
                modifier = Modifier
                    .width(160.dp)
                    .height(90.dp)
                    .clip(RoundedCornerShape(8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                val bmp = bitmap
                if (bmp != null) {
                    val img = remember(bmp) { bmp.asImageBitmap() }
                    Canvas(modifier = Modifier.fillMaxSize()) {
                        val srcX = preview.offsetX.coerceIn(0, (bmp.width - 1).coerceAtLeast(0))
                        val srcY = preview.offsetY.coerceIn(0, (bmp.height - 1).coerceAtLeast(0))
                        val srcW = preview.tileWidth.coerceAtMost(bmp.width - srcX).coerceAtLeast(1)
                        val srcH = preview.tileHeight.coerceAtMost(bmp.height - srcY).coerceAtLeast(1)
                        drawImage(
                            image = img,
                            srcOffset = IntOffset(srcX, srcY),
                            srcSize = IntSize(srcW, srcH),
                            dstSize = IntSize(size.width.toInt().coerceAtLeast(1), size.height.toInt().coerceAtLeast(1)),
                        )
                    }
                }
            }
            Text(
                text = formatDuration(positionMs),
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                modifier = Modifier.padding(top = 4.dp, bottom = 2.dp),
            )
        }
    }
}

/** Tonal M3 OSD pill shown during brightness, volume, or double-tap seek gestures. */
@Composable
fun PlayerGestureOsd(
    label: String,
    valueFraction: Float?,
    modifier: Modifier = Modifier,
) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHighest.copy(alpha = 0.92f),
        contentColor = MaterialTheme.colorScheme.onSurface,
        modifier = modifier,
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            modifier = Modifier.padding(horizontal = 18.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(label, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
            if (valueFraction != null) {
                LinearProgressIndicator(
                    progress = { valueFraction.coerceIn(0f, 1f) },
                    modifier = Modifier.width(120.dp).height(6.dp).clip(RoundedCornerShape(3.dp)),
                )
            }
        }
    }
}

/** Subtitle cue overlay for the in-house native Rust player. */
@Composable
fun RustSubtitleCueOverlay(
    cues: List<String>,
    modifier: Modifier = Modifier,
) {
    if (cues.isEmpty()) return
    Column(
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
        modifier = modifier.padding(horizontal = 24.dp),
    ) {
        cues.forEach { text ->
            Surface(
                shape = RoundedCornerShape(8.dp),
                color = Color.Black.copy(alpha = 0.72f),
                contentColor = Color.White,
            ) {
                Text(
                    text = text,
                    style = MaterialTheme.typography.bodyLarge,
                    fontWeight = FontWeight.Medium,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                )
            }
        }
    }
}

/** Category tabs inside the adaptive Player Settings & Tracks panel. */
enum class PlayerSettingsTab(val label: String) {
    Tracks("Tracks"),
    Playback("Playback"),
    Display("Display"),
}

/**
 * Adaptive player settings & track picker:
 * - In landscape: right-edge Material 3 Modal Side Sheet (~360dp wide, full height,
 *   smooth LazyColumn scrolling, zero swipe-to-dismiss conflict with Android gestures).
 * - In portrait: full-expanded Material 3 ModalBottomSheet (`skipPartiallyExpanded = true`).
 */
@Composable
fun TrackAndSettingsSheet(
    playback: PlaybackInfo,
    isOffline: Boolean,
    initialTab: PlayerSettingsTab = PlayerSettingsTab.Tracks,
    selectedAudio: Int?,
    selectedSubtitleIndex: Int?,
    qualityCap: PlayerQualityCap,
    audioDecodePreference: AudioDecodePreference,
    audioNightMode: Boolean,
    playbackSpeed: Float,
    aspectMode: PlayerAspectMode,
    orientationMode: PlayerOrientationMode,
    showOrientationOption: Boolean,
    showStats: Boolean,
    onSelectAudio: (Int?) -> Unit,
    onSelectSubtitle: (SubtitleTrackDto?) -> Unit,
    onSelectQuality: (PlayerQualityCap) -> Unit,
    onSelectAudioDecode: (AudioDecodePreference) -> Unit,
    onToggleAudioNightMode: (Boolean) -> Unit,
    onSelectSpeed: (Float) -> Unit,
    onCycleAspect: () -> Unit,
    onToggleOrientation: () -> Unit,
    onToggleStats: () -> Unit,
    onDismiss: () -> Unit,
) {
    val configuration = LocalConfiguration.current
    val isLandscape = configuration.orientation == Configuration.ORIENTATION_LANDSCAPE ||
        configuration.screenWidthDp > configuration.screenHeightDp
    var activeTab by remember(initialTab) { mutableStateOf(initialTab) }
    val firstFocus = remember { FocusRequester() }
    LaunchedEffect(activeTab) {
        delay(180)
        runCatching { firstFocus.requestFocus() }
    }

    val panelContent: @Composable (Modifier) -> Unit = { contentModifier ->
        Column(modifier = contentModifier) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 20.dp, end = 8.dp, top = 8.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.player_settings),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier.focusHighlight(CircleShape),
                ) {
                    Icon(Icons.Rounded.Close, contentDescription = stringResource(R.string.player_close_settings))
                }
            }
            SecondaryTabRow(selectedTabIndex = activeTab.ordinal) {
                PlayerSettingsTab.entries.forEach { tab ->
                    val tabLabel = when (tab) {
                        PlayerSettingsTab.Tracks -> stringResource(R.string.player_tab_tracks)
                        PlayerSettingsTab.Playback -> stringResource(R.string.player_tab_playback)
                        PlayerSettingsTab.Display -> stringResource(R.string.player_tab_display)
                    }
                    Tab(
                        selected = activeTab == tab,
                        onClick = { activeTab = tab },
                        text = { Text(tabLabel) },
                        modifier = Modifier.focusHighlight(RoundedCornerShape(8.dp)),
                    )
                }
            }
            HorizontalDivider()
            LazyColumn(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f, fill = isLandscape),
                contentPadding = PaddingValues(horizontal = 20.dp, vertical = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                when (activeTab) {
                    PlayerSettingsTab.Tracks -> {
                        item(key = "audio-header") {
                            SectionLabel(Icons.Rounded.Audiotrack, "Audio")
                        }
                        if (playback.audioStreams.isEmpty()) {
                            item(key = "audio-default") {
                                Text(
                                    "Default audio stream",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        } else {
                            itemsIndexed(
                                items = playback.audioStreams,
                                key = { _, stream -> "audio-${stream.index}" },
                            ) { index, stream ->
                                TrackChoiceRow(
                                    icon = Icons.Rounded.Audiotrack,
                                    label = stream.displayLabel,
                                    selected = stream.index == selectedAudio,
                                    onClick = { onSelectAudio(stream.index) },
                                    modifier = if (index == 0) Modifier.focusRequester(firstFocus) else Modifier,
                                )
                            }
                        }
                        item(key = "sub-header") {
                            Spacer(Modifier.height(4.dp))
                            SectionLabel(Icons.Rounded.Subtitles, "Subtitles")
                        }
                        item(key = "sub-off") {
                            TrackChoiceRow(
                                icon = Icons.Rounded.Subtitles,
                                label = "Off",
                                selected = selectedSubtitleIndex == null,
                                onClick = { onSelectSubtitle(null) },
                                modifier = if (playback.audioStreams.isEmpty()) Modifier.focusRequester(firstFocus) else Modifier,
                            )
                        }
                        itemsIndexed(
                            items = playback.subtitleTracks,
                            key = { _, track -> "sub-${track.index}" },
                        ) { _, track ->
                            TrackChoiceRow(
                                icon = Icons.Rounded.Subtitles,
                                label = track.displayLabel,
                                selected = track.index == selectedSubtitleIndex,
                                onClick = { onSelectSubtitle(track) },
                            )
                        }
                    }

                    PlayerSettingsTab.Playback -> {
                        if (!isOffline) {
                            item(key = "quality") {
                                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    SectionLabel(Icons.Rounded.HighQuality, "Quality")
                                    FlowRow(
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                        verticalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        PlayerQualityCap.entries.forEachIndexed { idx, cap ->
                                            FilterChip(
                                                selected = qualityCap == cap,
                                                onClick = { onSelectQuality(cap) },
                                                label = { Text(cap.label) },
                                                modifier = Modifier
                                                    .then(if (idx == 0) Modifier.focusRequester(firstFocus) else Modifier)
                                                    .focusHighlight(FocusHighlightDefaults.ChipShape),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                        item(key = "speed") {
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                SectionLabel(Icons.Rounded.Speed, "Playback speed")
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    PlayerMediaFactory.PLAYBACK_SPEEDS.forEachIndexed { idx, spd ->
                                        FilterChip(
                                            selected = kotlin.math.abs(playbackSpeed - spd) < 0.01f,
                                            onClick = { onSelectSpeed(spd) },
                                            label = { Text(String.format(java.util.Locale.US, "%.2g×", spd)) },
                                            modifier = Modifier
                                                .then(if (isOffline && idx == 0) Modifier.focusRequester(firstFocus) else Modifier)
                                                .focusHighlight(FocusHighlightDefaults.ChipShape),
                                        )
                                    }
                                }
                            }
                        }
                        item(key = "audio-decode") {
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                SectionLabel(Icons.Rounded.Audiotrack, "Audio decode")
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    AudioDecodePreference.entries.forEach { pref ->
                                        FilterChip(
                                            selected = audioDecodePreference == pref,
                                            onClick = { onSelectAudioDecode(pref) },
                                            label = { Text(pref.label) },
                                            modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                                        )
                                    }
                                }
                            }
                        }
                        item(key = "audio-night-mode") {
                            FocusableSurface(
                                onClick = { onToggleAudioNightMode(!audioNightMode) },
                                shape = RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerLow,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text("Night mode (DRC)", style = MaterialTheme.typography.titleSmall)
                                        Text(
                                            "Compress loud peaks when transcoding audio.",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                    Switch(
                                        checked = audioNightMode,
                                        onCheckedChange = null,
                                    )
                                }
                            }
                        }
                    }

                    PlayerSettingsTab.Display -> {
                        item(key = "aspect") {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Icon(Icons.Rounded.AspectRatio, contentDescription = null, modifier = Modifier.size(18.dp))
                                Text(stringResource(R.string.player_aspect_ratio), style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                                FilterChip(
                                    selected = true,
                                    onClick = onCycleAspect,
                                    label = { Text(aspectMode.label) },
                                    modifier = Modifier
                                        .focusRequester(firstFocus)
                                        .focusHighlight(FocusHighlightDefaults.ChipShape),
                                )
                            }
                        }
                        if (showOrientationOption) {
                            item(key = "orientation") {
                                val isLandscape = orientationMode == PlayerOrientationMode.Landscape
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Icon(
                                        if (isLandscape) Icons.Rounded.ScreenLockLandscape else Icons.Rounded.ScreenRotation,
                                        contentDescription = null,
                                        modifier = Modifier.size(18.dp),
                                    )
                                    Text(stringResource(R.string.player_orientation_label), style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                                    FilterChip(
                                        selected = isLandscape,
                                        onClick = onToggleOrientation,
                                        label = {
                                            Text(
                                                stringResource(
                                                    if (isLandscape) R.string.player_orientation_lock else R.string.player_orientation_auto,
                                                ),
                                            )
                                        },
                                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                                    )
                                }
                            }
                        }
                        item(key = "stats") {
                            FocusableSurface(
                                onClick = onToggleStats,
                                shape = RoundedCornerShape(12.dp),
                                color = MaterialTheme.colorScheme.surfaceContainerLow,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(
                                    modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Icon(Icons.Rounded.Info, contentDescription = null, modifier = Modifier.size(18.dp))
                                    Text(stringResource(R.string.player_stats_title), style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                                    Switch(checked = showStats, onCheckedChange = null)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if (isLandscape) {
        BackHandler(onBack = onDismiss)
        Box(modifier = Modifier.fillMaxSize()) {
            // Dimmed backdrop — tap outside to close without letting D-pad focus escape the sheet.
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black.copy(alpha = 0.45f))
                    .pointerInput(Unit) { detectTapGestures { onDismiss() } },
            )
            Surface(
                shape = RoundedCornerShape(topStart = 28.dp, bottomStart = 28.dp),
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                contentColor = MaterialTheme.colorScheme.onSurface,
                tonalElevation = 2.dp,
                modifier = Modifier
                    .align(Alignment.CenterEnd)
                    .fillMaxHeight()
                    .width(360.dp)
                    .displayCutoutPadding()
                    .statusBarsPadding()
                    .navigationBarsPadding(),
            ) {
                panelContent(Modifier.fillMaxSize())
            }
        }
    } else {
        val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
        ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
            panelContent(Modifier.fillMaxWidth().padding(bottom = 16.dp))
        }
    }
}

@Composable
private fun SectionLabel(icon: ImageVector, text: String) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(icon, contentDescription = null, modifier = Modifier.size(18.dp), tint = MaterialTheme.colorScheme.primary)
        Text(text, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
    }
}

@Composable
private fun TrackChoiceRow(
    icon: ImageVector,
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
