package dev.vundabar.mobile.feature.watch.player

import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AspectRatio
import androidx.compose.material.icons.rounded.Audiotrack
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.HighQuality
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Speed
import androidx.compose.material.icons.rounded.Subtitles
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import coil3.BitmapImage
import coil3.SingletonImageLoader
import coil3.request.ImageRequest
import coil3.request.SuccessResult
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.dto.PlaybackInfo
import dev.vundabar.mobile.core.network.dto.SubtitleTrackDto
import dev.vundabar.mobile.core.network.dto.TrickplayManifestDto
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.formatDuration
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
                    text = "Stats for Nerds",
                    style = MaterialTheme.typography.labelLarge,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                IconButton(onClick = onClose, modifier = Modifier.size(28.dp)) {
                    Icon(Icons.Rounded.Close, contentDescription = "Close stats", modifier = Modifier.size(16.dp))
                }
            }
            StatLine("Engine", stats.engine)
            StatLine("Tier", stats.tier)
            StatLine("Ladder", stats.fallbackRung)
            StatLine("Video", "${stats.videoCodec.ifBlank { "auto" }} · ${stats.resolution.ifBlank { "—" }}")
            StatLine("Audio", stats.audioCodec.ifBlank { "auto" })
            StatLine("Buffer", "%.1fs ahead".format(stats.bufferedAheadMs / 1000.0))
            StatLine("Dropped", stats.droppedFrames.toString())
            StatLine("Rate / Fit", "%.2g× · %s".format(stats.speed, stats.aspectMode))
            if (!stats.hlsSessionId.isNullOrBlank()) {
                StatLine("Session", stats.hlsSessionId.take(12))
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

/** Modal bottom sheet for audio, subtitles, quality cap, playback speed, aspect ratio, and stats. */
@Composable
fun TrackAndSettingsSheet(
    playback: PlaybackInfo,
    isOffline: Boolean,
    selectedAudio: Int?,
    selectedSubtitleIndex: Int?,
    qualityCap: PlayerQualityCap,
    playbackSpeed: Float,
    aspectMode: PlayerAspectMode,
    showStats: Boolean,
    onSelectAudio: (Int?) -> Unit,
    onSelectSubtitle: (SubtitleTrackDto?) -> Unit,
    onSelectQuality: (PlayerQualityCap) -> Unit,
    onSelectSpeed: (Float) -> Unit,
    onCycleAspect: () -> Unit,
    onToggleStats: () -> Unit,
    onDismiss: () -> Unit,
) {
    val sheetState = rememberModalBottomSheetState()
    val firstFocus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        delay(200)
        runCatching { firstFocus.requestFocus() }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (!isOffline) {
                SectionLabel(Icons.Rounded.HighQuality, "Quality")
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    PlayerQualityCap.entries.forEach { cap ->
                        FilterChip(
                            selected = qualityCap == cap,
                            onClick = { onSelectQuality(cap) },
                            label = { Text(cap.label) },
                        )
                    }
                }
            }

            SectionLabel(Icons.Rounded.Speed, "Playback speed")
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                PlayerMediaFactory.PLAYBACK_SPEEDS.forEach { spd ->
                    FilterChip(
                        selected = kotlin.math.abs(playbackSpeed - spd) < 0.01f,
                        onClick = { onSelectSpeed(spd) },
                        label = { Text("%.2g×".format(spd)) },
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(Icons.Rounded.AspectRatio, contentDescription = null, modifier = Modifier.size(18.dp))
                Text("Aspect ratio", style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                FilterChip(selected = true, onClick = onCycleAspect, label = { Text(aspectMode.label) })
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Icon(Icons.Rounded.Info, contentDescription = null, modifier = Modifier.size(18.dp))
                Text("Stats for Nerds", style = MaterialTheme.typography.titleSmall, modifier = Modifier.weight(1f))
                Switch(checked = showStats, onCheckedChange = { onToggleStats() })
            }

            SectionLabel(Icons.Rounded.Audiotrack, "Audio")
            if (playback.audioStreams.isEmpty()) {
                Text(
                    "Default audio stream",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            playback.audioStreams.forEachIndexed { index, stream ->
                TrackChoiceRow(
                    icon = Icons.Rounded.Audiotrack,
                    label = stream.displayLabel,
                    selected = stream.index == selectedAudio,
                    onClick = { onSelectAudio(stream.index) },
                    modifier = if (index == 0) Modifier.focusRequester(firstFocus) else Modifier,
                )
            }

            SectionLabel(Icons.Rounded.Subtitles, "Subtitles")
            TrackChoiceRow(
                icon = Icons.Rounded.Subtitles,
                label = "Off",
                selected = selectedSubtitleIndex == null,
                onClick = { onSelectSubtitle(null) },
                modifier = if (playback.audioStreams.isEmpty()) Modifier.focusRequester(firstFocus) else Modifier,
            )
            playback.subtitleTracks.forEach { track ->
                TrackChoiceRow(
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
