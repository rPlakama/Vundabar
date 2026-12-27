package dev.vundabar.mobile.feature.watch

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Collections
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.DownloadDone
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.SplitButtonDefaults
import androidx.compose.material3.SplitButtonLayout
import androidx.compose.material3.Surface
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.WatchItemDetail
import dev.vundabar.mobile.core.rust.RustWatchDownloadRecord
import dev.vundabar.mobile.core.sync.WatchDownloadQuality
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.CollectionPickerDialog
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.ListThumbRow
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.rememberHeroHeight
import dev.vundabar.mobile.ui.components.formatDuration
import dev.vundabar.mobile.ui.components.formatRuntime
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/**
 * Film/episode detail: dynamic HCT hero, Play/Resume, Favorite, mark played,
 * add to collection, next episode, chapters, cast and library collections.
 */
@Composable
fun WatchDetailScreen(
    onBack: () -> Unit,
    onOpenSeries: (Long) -> Unit,
    onOpenItem: (Long) -> Unit,
    onOpenPlay: (Long) -> Unit,
    viewModel: WatchDetailViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    var pickerOpen by remember { mutableStateOf(false) }
    var downloadPickerOpen by remember { mutableStateOf(false) }
    val dynamicPalette = LocalDynamicCoverPalette.current

    val detail = state.detail
    when {
        state.loading && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Loading…", onBack = onBack)
            LoadingState("Loading title…")
        }
        state.error != null && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Title", onBack = onBack)
            ErrorState(message = state.error.orEmpty(), onRetry = viewModel::load, title = "Couldn't load this title")
        }
        detail == null -> EmptyDetail(onBack)
        else -> {
            CoverThemeScope(
                palette = detail.palette,
                seed = detail.item.paletteSeed,
                enabled = dynamicPalette,
            ) {
                WatchDetailContent(
                    detail = detail,
                    favorite = state.favorite,
                    played = state.played,
                    busy = state.busy,
                    download = state.download,
                    downloading = state.downloading,
                    message = state.message,
                    actionError = state.actionError,
                    onBack = onBack,
                    onPlay = { onOpenPlay(detail.item.id) },
                    onToggleFavorite = viewModel::toggleFavorite,
                    onTogglePlayed = viewModel::togglePlayed,
                    onOpenSeries = onOpenSeries,
                    onOpenItem = onOpenItem,
                    onOpenPicker = {
                        viewModel.loadCollections()
                        pickerOpen = true
                    },
                    onRequestDownload = { downloadPickerOpen = true },
                    onDeleteDownload = viewModel::deleteOfflineDownload,
                    onDismissMessages = viewModel::clearMessage,
                )
            }
            if (downloadPickerOpen) {
                WatchDownloadQualitySheet(
                    onPick = { quality ->
                        downloadPickerOpen = false
                        viewModel.downloadOffline(quality)
                    },
                    onDismiss = { downloadPickerOpen = false },
                )
            }
            if (pickerOpen) {
                CollectionPickerDialog(
                    collections = state.collections,
                    loading = state.loadingCollections,
                    onAdd = { id -> viewModel.addToCollection(id); pickerOpen = false },
                    onCreate = { name -> viewModel.createCollectionAndAdd(name); pickerOpen = false },
                    onDismiss = { pickerOpen = false },
                )
            }
        }
    }
}

@Composable
private fun EmptyDetail(onBack: () -> Unit) {
    Column(modifier = Modifier.fillMaxSize()) {
        PageHeading(title = "Title", onBack = onBack)
        LoadingState("Loading title…")
    }
}

@Composable
private fun WatchDetailContent(
    detail: WatchItemDetail,
    favorite: Boolean,
    played: Boolean,
    busy: Boolean,
    download: RustWatchDownloadRecord?,
    downloading: Boolean,
    message: String?,
    actionError: String?,
    onBack: () -> Unit,
    onPlay: () -> Unit,
    onToggleFavorite: () -> Unit,
    onTogglePlayed: () -> Unit,
    onOpenSeries: (Long) -> Unit,
    onOpenItem: (Long) -> Unit,
    onOpenPicker: () -> Unit,
    onRequestDownload: () -> Unit,
    onDeleteDownload: () -> Unit,
    onDismissMessages: () -> Unit,
) {
    val item = detail.item
    val progress = item.progress
    val resumable = progress != null && !played && progress.positionMs > 5_000 && item.progressPct < 98.0
    val playLabel = if (resumable && progress != null) "Resume · ${formatDuration(progress.positionMs)}" else "Play"
    val heroHeight = rememberHeroHeight()
    WideContent(maxWidth = 960.dp) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        item {
            Box(modifier = Modifier.fillMaxWidth().height(heroHeight)) {
                ArtworkImage(
                    path = item.backdropUrl ?: item.posterUrl,
                    contentDescription = item.title,
                    seed = item.paletteSeed,
                    modifier = Modifier.fillMaxSize(),
                    cornerRadius = 0.dp,
                    monogram = item.title,
                )
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.align(Alignment.TopStart).padding(12.dp),
                ) {
                    IconButton(onClick = onBack, modifier = Modifier.focusHighlight(CircleShape)) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                }
                if (progress != null && item.progressPct > 0.0) {
                    LinearProgressIndicator(
                        progress = { (item.progressPct / 100.0).toFloat().coerceIn(0f, 1f) },
                        modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(5.dp),
                    )
                }
            }
        }
        item {
            Column(modifier = Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = item.title,
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold,
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    StatusChip(text = if (item.kind == dev.vundabar.mobile.core.network.dto.WatchItemKind.Episode) "Episode" else "Film")
                    item.episodeLabel?.let { StatusChip(text = it) }
                    item.year?.let { Text(it.toString(), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                    detail.rating?.let { rating ->
                        Icon(Icons.Rounded.Star, contentDescription = "Rating", modifier = Modifier.size(16.dp), tint = MaterialTheme.colorScheme.primary)
                        Text("%.1f".format(rating), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    if (item.durationMs > 0) {
                        Text(formatRuntime(item.durationMs), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                if (item.subtitle != null) {
                    Text(
                        text = item.subtitle,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                if (actionError != null) {
                    ErrorBanner(message = actionError)
                }
                if (message != null) {
                    Surface(
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth().clickable(onClick = onDismissMessages),
                    ) {
                        Text(message, modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall)
                    }
                }
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Button(
                        onClick = onPlay,
                        enabled = detail.playable && !busy,
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                    ) {
                        Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(playLabel, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    var actionsMenuOpen by remember { mutableStateOf(false) }
                    Box {
                        SplitButtonLayout(
                            leadingButton = {
                                SplitButtonDefaults.TonalLeadingButton(
                                    onClick = onToggleFavorite,
                                    enabled = !busy,
                                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                ) {
                                    Icon(
                                        imageVector = if (favorite) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                                        contentDescription = null,
                                        modifier = Modifier.size(SplitButtonDefaults.LeadingIconSize),
                                    )
                                    Spacer(Modifier.width(6.dp))
                                    Text(if (favorite) "Liked" else "Like")
                                }
                            },
                            trailingButton = {
                                SplitButtonDefaults.TonalTrailingButton(
                                    checked = actionsMenuOpen,
                                    onCheckedChange = { actionsMenuOpen = it },
                                    enabled = !busy,
                                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                ) {
                                    Icon(
                                        imageVector = Icons.Rounded.KeyboardArrowDown,
                                        contentDescription = "More actions",
                                        modifier = Modifier.size(SplitButtonDefaults.TrailingIconSize),
                                    )
                                }
                            },
                        )
                        DropdownMenu(
                            expanded = actionsMenuOpen,
                            onDismissRequest = { actionsMenuOpen = false },
                        ) {
                            DropdownMenuItem(
                                text = { Text(if (played) "Mark unplayed" else "Mark played") },
                                leadingIcon = {
                                    Icon(
                                        imageVector = if (played) Icons.Rounded.Check else Icons.Rounded.PlayArrow,
                                        contentDescription = null,
                                    )
                                },
                                onClick = {
                                    actionsMenuOpen = false
                                    onTogglePlayed()
                                },
                                enabled = !busy,
                            )
                            DropdownMenuItem(
                                text = { Text("Add to collection") },
                                leadingIcon = { Icon(Icons.Rounded.Collections, contentDescription = null) },
                                onClick = {
                                    actionsMenuOpen = false
                                    onOpenPicker()
                                },
                                enabled = !busy,
                            )
                            if (detail.playable && detail.mediaFile != null) {
                                if (download?.status == "completed") {
                                    DropdownMenuItem(
                                        text = { Text("Remove offline (${download.qualityLabel})") },
                                        leadingIcon = { Icon(Icons.Rounded.DeleteOutline, contentDescription = null) },
                                        onClick = {
                                            actionsMenuOpen = false
                                            onDeleteDownload()
                                        },
                                        enabled = !busy,
                                    )
                                } else {
                                    DropdownMenuItem(
                                        text = {
                                            Text(
                                                if (downloading) {
                                                    val pct = ((download?.progressPct ?: 0f) * 100).toInt()
                                                    if (pct > 0) "Downloading $pct%" else "Downloading…"
                                                } else {
                                                    "Download"
                                                },
                                            )
                                        },
                                        leadingIcon = {
                                            Icon(
                                                imageVector = if (downloading) Icons.Rounded.DownloadDone else Icons.Rounded.Download,
                                                contentDescription = null,
                                            )
                                        },
                                        onClick = {
                                            actionsMenuOpen = false
                                            onRequestDownload()
                                        },
                                        enabled = !busy && !downloading,
                                    )
                                }
                            }
                        }
                    }
                }
                if (!detail.playable) {
                    Text(
                        "This item has no playable media file yet.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
        val overview = detail.overview?.takeIf { it.isNotBlank() } ?: item.overview
        if (!overview.isNullOrBlank()) {
            item {
                Column(modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("Overview", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(overview, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
        val tags = (detail.genres + detail.tags).distinct()
        if (tags.isNotEmpty()) {
            item {
                LazyRow(
                    contentPadding = PaddingValues(horizontal = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(tags) { tag -> StatusChip(text = tag) }
                }
            }
        }
        val series = detail.series
        if (series != null) {
            item {
                FocusableSurface(
                    onClick = { onOpenSeries(series.id) },
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                ) {
                    Row(modifier = Modifier.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text("Series", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            Text(series.title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                            Text(
                                "${series.seasonCount} season${if (series.seasonCount == 1L) "" else "s"} · ${series.episodeCount} episode${if (series.episodeCount == 1L) "" else "s"}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, contentDescription = null)
                    }
                }
            }
        }
        val next = detail.nextEpisode
        if (next != null) {
            item {
                SectionHeader(title = "Next episode")
            }
            item {
                ListThumbRow(
                    title = next.title,
                    subtitle = buildString {
                        next.episodeLabel?.let { append(it).append(" · ") }
                        append(formatRuntime(next.durationMs))
                    },
                    artworkPath = next.posterUrl,
                    seed = next.paletteSeed,
                    onClick = { onOpenItem(next.id) },
                    modifier = Modifier.padding(horizontal = 16.dp),
                    leadingBadge = next.episodeLabel,
                )
            }
        }
        if (detail.chapters.isNotEmpty()) {
            item { SectionHeader(title = "Chapters", subtitle = "${detail.chapters.size} markers") }
            items(detail.chapters) { chapter ->
                Row(
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = formatDuration(chapter.startMs),
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.width(64.dp),
                    )
                    Text(
                        text = chapter.label,
                        style = MaterialTheme.typography.bodyMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        if (detail.people.isNotEmpty()) {
            item { SectionHeader(title = "Cast & crew") }
            items(detail.people.take(12)) { person ->
                Row(modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 3.dp)) {
                    Text(person.name, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
                    Text(
                        text = person.character?.takeIf { it.isNotBlank() } ?: person.role,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        if (detail.collections.isNotEmpty()) {
            item { SectionHeader(title = "In collections") }
            item {
                LazyRow(
                    contentPadding = PaddingValues(horizontal = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(detail.collections, key = { it.id }) { ref -> StatusChip(text = ref.name) }
                }
            }
        }
    }
    }
}

@Composable
private fun WatchDownloadQualitySheet(
    onPick: (WatchDownloadQuality) -> Unit,
    onDismiss: () -> Unit,
) {
    val sheetState = rememberModalBottomSheetState()
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheetState) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text("Download for offline playback", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
            Text(
                "Original keeps the source file directly; transcode presets save a compact MP4.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            WatchDownloadQuality.entries.forEach { preset ->
                FocusableSurface(
                    onClick = { onPick(preset) },
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(20.dp))
                        Spacer(Modifier.width(12.dp))
                        Text(preset.label, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                    }
                }
            }
        }
    }
}
