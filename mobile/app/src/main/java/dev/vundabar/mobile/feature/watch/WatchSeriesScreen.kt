package dev.vundabar.mobile.feature.watch

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.DoneAll
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.RestartAlt
import androidx.compose.material.icons.rounded.Star
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.SplitButtonDefaults
import androidx.compose.material3.SplitButtonLayout
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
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
import dev.vundabar.mobile.core.network.dto.WatchItemCard
import dev.vundabar.mobile.core.network.dto.WatchSeriesDetail
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.CollectionPickerDialog
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.ListThumbRow
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.Shelf
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WatchCard
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.formatRuntime
import dev.vundabar.mobile.ui.components.rememberHeroHeight
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/**
 * Series detail: dynamic hero, Next Up split button, season selector,
 * bulk Select All + episode watched actions, similar titles and collections.
 */
@Composable
fun WatchSeriesScreen(
    onBack: () -> Unit,
    onOpenItem: (Long) -> Unit,
    viewModel: WatchSeriesViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    var pickerOpen by remember { mutableStateOf(false) }
    val dynamicPalette = LocalDynamicCoverPalette.current

    LaunchedEffect(Unit) { viewModel.loadCollections() }

    val detail = state.detail
    when {
        state.loading && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Series", onBack = onBack)
            LoadingState("Loading series…")
        }
        state.error != null && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Series", onBack = onBack)
            ErrorState(message = state.error.orEmpty(), onRetry = viewModel::load, title = "Couldn't load this series")
        }
        detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Series", onBack = onBack)
            LoadingState("Loading series…")
        }
        else -> {
            CoverThemeScope(palette = detail.palette, seed = detail.series.paletteSeed, enabled = dynamicPalette) {
                WatchSeriesContent(
                    detail = detail,
                    selectedSeason = state.selectedSeason,
                    selectedIds = state.selectedIds,
                    busy = state.busy,
                    message = state.message,
                    actionError = state.actionError,
                    onBack = onBack,
                    onSelectSeason = viewModel::selectSeason,
                    onToggleSelect = viewModel::toggleSelect,
                    onToggleSelectAll = viewModel::toggleSelectAll,
                    onMarkSelected = viewModel::markSelected,
                    onMarkEpisode = viewModel::markEpisode,
                    onMarkWatchedUpTo = viewModel::markWatchedUpTo,
                    onMarkSeason = viewModel::markSeason,
                    onMarkAllSeries = viewModel::markAllSeries,
                    onOpenItem = onOpenItem,
                    onOpenPicker = { viewModel.loadCollections(); pickerOpen = true },
                )
            }
            if (pickerOpen) {
                CollectionPickerDialog(
                    collections = state.collections,
                    loading = false,
                    onAdd = { id -> viewModel.addToCollection(id); pickerOpen = false },
                    onCreate = { name -> viewModel.createCollectionAndAdd(name); pickerOpen = false },
                    onDismiss = { pickerOpen = false },
                )
            }
        }
    }
}

@Composable
private fun WatchSeriesContent(
    detail: WatchSeriesDetail,
    selectedSeason: Int,
    selectedIds: Set<Long>,
    busy: Boolean,
    message: String?,
    actionError: String?,
    onBack: () -> Unit,
    onSelectSeason: (Int) -> Unit,
    onToggleSelect: (Long) -> Unit,
    onToggleSelectAll: () -> Unit,
    onMarkSelected: (Boolean) -> Unit,
    onMarkEpisode: (WatchItemCard, Boolean) -> Unit,
    onMarkWatchedUpTo: (WatchItemCard) -> Unit,
    onMarkSeason: (Boolean) -> Unit,
    onMarkAllSeries: (Boolean) -> Unit,
    onOpenItem: (Long) -> Unit,
    onOpenPicker: () -> Unit,
) {
    val series = detail.series
    val currentGroup = detail.seasons.getOrNull(selectedSeason.coerceIn(0, (detail.seasons.size - 1).coerceAtLeast(0)))
    val currentSeasonLabel = currentGroup?.season?.let { s -> s.title.ifBlank { "Season ${s.seasonNumber}" } } ?: "Season"
    val primaryEpisode = detail.nextUp ?: detail.seasons.firstOrNull()?.episodes?.firstOrNull()
    val heroHeight = rememberHeroHeight()
    var heroMenuOpen by remember { mutableStateOf(false) }

    WideContent(maxWidth = 960.dp) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            item {
                Box(modifier = Modifier.fillMaxWidth().height(heroHeight)) {
                    ArtworkImage(
                        path = series.backdropUrl ?: series.posterUrl,
                        contentDescription = series.title,
                        seed = series.paletteSeed,
                        modifier = Modifier.fillMaxSize(),
                        cornerRadius = 0.dp,
                        monogram = series.title,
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
                }
            }
            item {
                Column(modifier = Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(series.title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        series.year?.let { Text(it.toString(), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                        StatusChip(text = "${series.seasonCount} season${if (series.seasonCount == 1L) "" else "s"}")
                        StatusChip(text = "${series.episodeCount} episodes")
                        series.rating?.let { r ->
                            Icon(Icons.Rounded.Star, contentDescription = "Rating", modifier = Modifier.size(16.dp), tint = MaterialTheme.colorScheme.primary)
                            Text("%.1f".format(r), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                    if (actionError != null) ErrorBanner(message = actionError)
                    if (message != null) {
                        Surface(
                            color = MaterialTheme.colorScheme.secondaryContainer,
                            contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                            shape = RoundedCornerShape(12.dp),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(message, modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall)
                        }
                    }
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        if (primaryEpisode != null) {
                            val ctaLabel = if (detail.nextUp != null) {
                                "Next up" + (primaryEpisode.episodeLabel?.let { " · $it" } ?: "")
                            } else {
                                "Play" + (primaryEpisode.episodeLabel?.let { " · $it" } ?: "")
                            }
                            Box {
                                SplitButtonLayout(
                                    leadingButton = {
                                        SplitButtonDefaults.LeadingButton(
                                            onClick = { onOpenItem(primaryEpisode.id) },
                                            enabled = !busy,
                                            modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                        ) {
                                            Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(SplitButtonDefaults.LeadingIconSize))
                                            Spacer(Modifier.width(6.dp))
                                            Text(ctaLabel, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                        }
                                    },
                                    trailingButton = {
                                        SplitButtonDefaults.TrailingButton(
                                            checked = heroMenuOpen,
                                            onCheckedChange = { heroMenuOpen = it },
                                            enabled = !busy,
                                            modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                                        ) {
                                            Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = "Series watch actions", modifier = Modifier.size(SplitButtonDefaults.TrailingIconSize))
                                        }
                                    },
                                )
                                DropdownMenu(expanded = heroMenuOpen, onDismissRequest = { heroMenuOpen = false }) {
                                    if (detail.seasons.size > 1) {
                                        DropdownMenuItem(
                                            text = { Text("Mark $currentSeasonLabel watched") },
                                            leadingIcon = { Icon(Icons.Rounded.Check, contentDescription = null) },
                                            onClick = {
                                                heroMenuOpen = false
                                                onMarkSeason(true)
                                            },
                                        )
                                    }
                                    DropdownMenuItem(
                                        text = { Text("Mark all watched") },
                                        leadingIcon = { Icon(Icons.Rounded.DoneAll, contentDescription = null) },
                                        onClick = {
                                            heroMenuOpen = false
                                            onMarkAllSeries(true)
                                        },
                                    )
                                    DropdownMenuItem(
                                        text = { Text("Reset all progress") },
                                        leadingIcon = { Icon(Icons.Rounded.RestartAlt, contentDescription = null) },
                                        onClick = {
                                            heroMenuOpen = false
                                            onMarkAllSeries(false)
                                        },
                                    )
                                }
                            }
                        }
                        FilledTonalButton(
                            onClick = onOpenPicker,
                            enabled = !busy,
                            modifier = Modifier.focusHighlight(FocusHighlightDefaults.ButtonShape),
                        ) {
                            Icon(Icons.Rounded.Add, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Collection")
                        }
                    }
                    if (!series.overview.isNullOrBlank()) {
                        Text(series.overview, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
            if (detail.seasons.isNotEmpty()) {
                item {
                    LazyRow(
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 4.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        items(detail.seasons.size) { index ->
                            val season = detail.seasons[index].season
                            FilterChip(
                                selected = index == selectedSeason,
                                onClick = { onSelectSeason(index) },
                                modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                                label = {
                                    Text(
                                        season.title.ifBlank { "Season ${season.seasonNumber}" },
                                        maxLines = 1,
                                    )
                                },
                            )
                        }
                    }
                }
            }
            val episodes = currentGroup?.episodes.orEmpty()
            if (episodes.isEmpty()) {
                item {
                    Text(
                        "No episodes listed for this season yet.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(16.dp),
                    )
                }
            } else {
                item {
                    val seasonIds = episodes.map { it.id }.toSet()
                    val selectedInSeason = selectedIds.count { it in seasonIds }
                    val allSelected = selectedInSeason > 0 && selectedInSeason == seasonIds.size
                    FlowRow(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        OutlinedButton(onClick = onToggleSelectAll, enabled = !busy) {
                            Icon(Icons.Rounded.DoneAll, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(if (allSelected) "Deselect all" else "Select all")
                        }
                        if (selectedInSeason > 0) {
                            FilledTonalButton(onClick = { onMarkSelected(true) }, enabled = !busy) {
                                Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Mark watched ($selectedInSeason)")
                            }
                            OutlinedButton(onClick = { onMarkSelected(false) }, enabled = !busy) {
                                Icon(Icons.Rounded.RestartAlt, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(Modifier.width(6.dp))
                                Text("Reset ($selectedInSeason)")
                            }
                        }
                    }
                }
                items(episodes, key = { "ep-${it.id}" }) { episode ->
                    EpisodeRow(
                        episode = episode,
                        checked = episode.id in selectedIds,
                        busy = busy,
                        onToggleSelect = { onToggleSelect(episode.id) },
                        onMarkWatched = { onMarkEpisode(episode, true) },
                        onMarkWatchedUpTo = { onMarkWatchedUpTo(episode) },
                        onResetProgress = { onMarkEpisode(episode, false) },
                        onClick = { onOpenItem(episode.id) },
                    )
                }
            }
            if (detail.similar.isNotEmpty()) {
                item {
                    Shelf(
                        title = "Similar titles",
                        itemCount = detail.similar.size,
                    ) {
                        items(detail.similar, key = { "sim-${it.id}" }) { similar ->
                            WatchCard(item = similar, onClick = { onOpenItem(similar.id) })
                        }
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
private fun EpisodeRow(
    episode: WatchItemCard,
    checked: Boolean,
    busy: Boolean,
    onToggleSelect: () -> Unit,
    onMarkWatched: () -> Unit,
    onMarkWatchedUpTo: () -> Unit,
    onResetProgress: () -> Unit,
    onClick: () -> Unit,
) {
    val watched = episode.progress?.watched == true || episode.progressPct >= 99.5
    var menuOpen by remember(episode.id) { mutableStateOf(false) }
    Row(
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Checkbox(
            checked = checked,
            onCheckedChange = { onToggleSelect() },
            enabled = !busy,
        )
        ListThumbRow(
            title = episode.title,
            subtitle = buildString {
                episode.episodeLabel?.let { append(it).append(" · ") }
                append(formatRuntime(episode.durationMs))
                if (watched) append(" · Watched")
                else if (episode.progressPct > 0.0) append(" · ${episode.progressPct.toInt()}% watched")
                if (episode.favorite) append(" · favorite")
            },
            artworkPath = episode.posterUrl,
            seed = episode.paletteSeed,
            onClick = onClick,
            modifier = Modifier.weight(1f),
            leadingBadge = episode.episodeLabel,
            trailing = {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (watched) {
                        Icon(Icons.Rounded.Check, contentDescription = "Watched", tint = MaterialTheme.colorScheme.primary)
                    }
                    Box {
                        IconButton(onClick = { menuOpen = true }, enabled = !busy) {
                            Icon(Icons.Rounded.MoreVert, contentDescription = "Episode watch actions")
                        }
                        DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                            DropdownMenuItem(
                                text = { Text("Mark as watched") },
                                leadingIcon = { Icon(Icons.Rounded.Check, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onMarkWatched()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("Mark watched up to here") },
                                leadingIcon = { Icon(Icons.Rounded.DoneAll, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onMarkWatchedUpTo()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(if (watched) "Mark as unwatched" else "Reset progress") },
                                leadingIcon = { Icon(Icons.Rounded.RestartAlt, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onResetProgress()
                                },
                            )
                        }
                    }
                }
            },
        )
    }
}
