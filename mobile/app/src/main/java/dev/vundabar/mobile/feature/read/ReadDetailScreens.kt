package dev.vundabar.mobile.feature.read

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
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
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Check
import androidx.compose.material.icons.rounded.Collections
import androidx.compose.material.icons.rounded.DoneAll
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.DownloadDone
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.FavoriteBorder
import androidx.compose.material.icons.rounded.KeyboardArrowDown
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.RestartAlt
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.ReadWorkCard
import dev.vundabar.mobile.core.network.dto.ReadWorkDetail
import dev.vundabar.mobile.core.network.dto.ReaderKind
import dev.vundabar.mobile.ui.components.ArtworkImage
import dev.vundabar.mobile.ui.components.CollectionPickerDialog
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.ListThumbRow
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.rememberHeroHeight
import dev.vundabar.mobile.ui.components.formatPct
import dev.vundabar.mobile.ui.theme.CoverThemeScope
import dev.vundabar.mobile.ui.theme.LocalDynamicCoverPalette

/**
 * Read work detail: dynamic HCT hero, Read/Resume, Like, Translate, Download
 * for offline, add to collection, chapter list (reflowable), neighbor works
 * and series link.
 */
@Composable
fun ReadDetailScreen(
    onBack: () -> Unit,
    onOpenReader: (workId: Long, chapterIdx: Int) -> Unit,
    onOpenSeries: (Long) -> Unit,
    onOpenWork: (Long) -> Unit,
    onOpenTranslations: () -> Unit,
    viewModel: ReadDetailViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    var pickerOpen by remember { mutableStateOf(false) }
    val dynamicPalette = LocalDynamicCoverPalette.current

    LaunchedEffect(state.translationStarted) {
        if (state.translationStarted) {
            viewModel.consumeTranslationStarted()
            onOpenTranslations()
        }
    }

    when {
        state.loading && state.detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Work", onBack = onBack)
            LoadingState("Loading work…")
        }
        state.error != null && state.detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Work", onBack = onBack)
            ErrorState(message = state.error.orEmpty(), onRetry = viewModel::load, title = "Couldn't load this work")
        }
        state.detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Work", onBack = onBack)
            LoadingState("Loading work…")
        }
        else -> {
            val detail = state.detail!!
            CoverThemeScope(palette = detail.palette, seed = detail.work.paletteSeed, enabled = dynamicPalette) {
                ReadDetailContent(
                    detail = detail,
                    liked = state.liked,
                    busy = state.busy,
                    isDownloaded = state.isDownloaded,
                    downloading = state.downloading,
                    downloadProgress = state.downloadProgress,
                    message = state.message,
                    actionError = state.actionError,
                    onBack = onBack,
                    onRead = { chapterIdx -> onOpenReader(detail.work.id, chapterIdx) },
                    onMarkRead = viewModel::markRead,
                    onMarkUnread = viewModel::markUnread,
                    onMarkReadUpTo = viewModel::markReadUpTo,
                    onToggleLike = viewModel::toggleLike,
                    onTranslate = viewModel::translate,
                    onDownload = viewModel::download,
                    onOpenSeries = onOpenSeries,
                    onOpenWork = onOpenWork,
                    onOpenPicker = {
                        viewModel.loadCollections()
                        pickerOpen = true
                    },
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
private fun ReadDetailContent(
    detail: ReadWorkDetail,
    liked: Boolean,
    busy: Boolean,
    isDownloaded: Boolean,
    downloading: Boolean,
    downloadProgress: Float,
    message: String?,
    actionError: String?,
    onBack: () -> Unit,
    onRead: (chapterIdx: Int) -> Unit,
    onMarkRead: () -> Unit,
    onMarkUnread: () -> Unit,
    onMarkReadUpTo: (Int) -> Unit,
    onToggleLike: () -> Unit,
    onTranslate: () -> Unit,
    onDownload: () -> Unit,
    onOpenSeries: (Long) -> Unit,
    onOpenWork: (Long) -> Unit,
    onOpenPicker: () -> Unit,
) {
    val work = detail.work
    val progress = work.progress
    val completed = work.progressPct >= 99.5 || (progress?.pct ?: 0.0) >= 0.995
    val resumable = !completed && progress != null && (progress.chapterIdx > 0 || progress.pageIdx > 0 || progress.pct > 0.0)
    val readLabel = when {
        completed -> "Read again"
        !resumable -> "Read"
        work.readerKind == ReaderKind.FixedPage -> "Resume · page ${progress.pageIdx + 1}"
        progress.chapterIdx > 0 -> "Resume · Ch. ${progress.chapterIdx + 1}"
        else -> "Resume"
    }
    var readMenuOpen by remember { mutableStateOf(false) }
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
                    path = work.coverUrl,
                    contentDescription = work.title,
                    seed = work.paletteSeed,
                    modifier = Modifier.fillMaxSize(),
                    cornerRadius = 0.dp,
                    monogram = work.title,
                    contentScale = androidx.compose.ui.layout.ContentScale.Crop,
                )
                Surface(
                    shape = CircleShape,
                    color = MaterialTheme.colorScheme.surfaceContainerHigh,
                    modifier = Modifier.align(Alignment.TopStart).padding(12.dp),
                ) {
                    IconButton(onClick = onBack) {
                        Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                    }
                }
                if (work.progressPct > 0.0) {
                    LinearProgressIndicator(
                        progress = { (work.progressPct / 100.0).toFloat().coerceIn(0f, 1f) },
                        modifier = Modifier.align(Alignment.BottomCenter).fillMaxWidth().height(5.dp),
                    )
                }
            }
        }
        item {
            Column(modifier = Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(work.title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    StatusChip(text = work.kind.label)
                    StatusChip(text = work.format.wire.uppercase())
                    work.year?.let { Text(it.toString(), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                    if (work.progressPct > 0.0) {
                        Text(formatPct(work.progressPct), style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
                    }
                }
                if (!work.author.isNullOrBlank()) {
                    Text(work.author, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                if (actionError != null) ErrorBanner(message = actionError)
                if (message != null) {
                    Surface(
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth().clickable(onClick = { /* dismissed on next action */ }),
                    ) {
                        Text(message, modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall)
                    }
                }
                if (downloading) {
                    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        LinearProgressIndicator(
                            progress = { downloadProgress.coerceIn(0f, 1f) },
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Text(
                            "Downloading for offline reading — ${(downloadProgress * 100).toInt()}%",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Box {
                        SplitButtonLayout(
                            leadingButton = {
                                SplitButtonDefaults.LeadingButton(onClick = { onRead(-1) }) {
                                    Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(SplitButtonDefaults.LeadingIconSize))
                                    Spacer(Modifier.width(6.dp))
                                    Text(readLabel, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                            },
                            trailingButton = {
                                SplitButtonDefaults.TrailingButton(
                                    checked = readMenuOpen,
                                    onCheckedChange = { readMenuOpen = it },
                                    enabled = !busy,
                                ) {
                                    Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = "Reading actions", modifier = Modifier.size(SplitButtonDefaults.TrailingIconSize))
                                }
                            },
                        )
                        DropdownMenu(expanded = readMenuOpen, onDismissRequest = { readMenuOpen = false }) {
                            DropdownMenuItem(
                                text = { Text("Mark as read") },
                                leadingIcon = { Icon(Icons.Rounded.Check, contentDescription = null) },
                                onClick = {
                                    readMenuOpen = false
                                    onMarkRead()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text(if (completed) "Mark as unread" else "Reset progress") },
                                leadingIcon = { Icon(Icons.Rounded.RestartAlt, contentDescription = null) },
                                onClick = {
                                    readMenuOpen = false
                                    onMarkUnread()
                                },
                            )
                        }
                    }
                    FilledTonalButton(onClick = onToggleLike, enabled = !busy) {
                        Icon(
                            imageVector = if (liked) Icons.Rounded.Favorite else Icons.Rounded.FavoriteBorder,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(if (liked) "Liked" else "Like")
                    }
                    FilledTonalButton(onClick = onTranslate, enabled = !busy) {
                        Icon(Icons.Rounded.Translate, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Translate")
                    }
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilledTonalButton(onClick = onDownload, enabled = !downloading) {
                        Icon(
                            imageVector = if (isDownloaded) Icons.Rounded.DownloadDone else Icons.Rounded.Download,
                            contentDescription = null,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            when {
                                downloading -> "Downloading…"
                                isDownloaded -> "Downloaded"
                                else -> "Download"
                            },
                        )
                    }
                    FilledTonalButton(onClick = onOpenPicker, enabled = !busy) {
                        Icon(Icons.Rounded.Collections, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text("Collection")
                    }
                }
            }
        }
        val overview = detail.work.overview?.takeIf { it.isNotBlank() }
        if (!overview.isNullOrBlank()) {
            item {
                Column(modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("Overview", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    Text(overview, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
        if (work.tags.isNotEmpty()) {
            item {
                LazyRow(
                    contentPadding = PaddingValues(horizontal = 16.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(work.tags) { tag -> StatusChip(text = "#$tag") }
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
                                "${series.workCount} volume${if (series.workCount == 1L) "" else "s"}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        Icon(Icons.AutoMirrored.Rounded.KeyboardArrowRight, contentDescription = null)
                    }
                }
            }
        }
        if (detail.chapters.isNotEmpty()) {
            item {
                SectionHeader(
                    title = "Chapters",
                    subtitle = "${detail.chapters.size} chapter${if (detail.chapters.size == 1) "" else "s"} · ${work.wordCount} words",
                )
            }
            items(detail.chapters, key = { "ch-${it.index}" }) { chapter ->
                val chRead = completed || (progress != null && progress.chapterIdx > chapter.index)
                FocusableSurface(
                    onClick = { onRead(chapter.index.toInt()) },
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 3.dp),
                ) {
                    Row(modifier = Modifier.padding(start = 12.dp, top = 8.dp, bottom = 8.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            text = "${chapter.index + 1}",
                            style = MaterialTheme.typography.labelLarge,
                            color = if (chRead) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.primary,
                            modifier = Modifier.width(32.dp),
                        )
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = chapter.title.ifBlank { "Chapter ${chapter.index + 1}" },
                                style = MaterialTheme.typography.titleSmall,
                                color = if (chRead) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                "${chapter.wordCount} words" +
                                    (if (chRead) " · read" else "") +
                                    (if (chapter.hasTranslation) " · translation cached" else ""),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (chapter.hasTranslation) {
                            StatusChip(text = "Translated")
                        }
                        IconButton(
                            onClick = { onMarkReadUpTo(chapter.index.toInt()) },
                            enabled = !busy,
                        ) {
                            Icon(
                                imageVector = if (chRead) Icons.Rounded.Check else Icons.Rounded.DoneAll,
                                contentDescription = "Mark read up to chapter ${chapter.index + 1}",
                                tint = if (chRead) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
        val prev = detail.neighbors.prevWork
        val next = detail.neighbors.nextWork
        if (prev != null || next != null) {
            item { SectionHeader(title = "In this library sequence") }
            if (prev != null) {
                item {
                    ListThumbRow(
                        title = prev.title,
                        subtitle = "Previous · " + (prev.author ?: prev.kind.label),
                        artworkPath = prev.coverUrl,
                        seed = prev.paletteSeed,
                        onClick = { onOpenWork(prev.id) },
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 3.dp),
                        leadingBadge = "Prev",
                    )
                }
            }
            if (next != null) {
                item {
                    ListThumbRow(
                        title = next.title,
                        subtitle = "Next · " + (next.author ?: next.kind.label),
                        artworkPath = next.coverUrl,
                        seed = next.paletteSeed,
                        onClick = { onOpenWork(next.id) },
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 3.dp),
                        leadingBadge = "Next",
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

/** Read series detail: resume + ordered works in the series. */
@Composable
fun ReadSeriesScreen(
    onBack: () -> Unit,
    onOpenWork: (Long) -> Unit,
    viewModel: ReadSeriesViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val dynamicPalette = LocalDynamicCoverPalette.current
    when {
        state.loading && state.detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Series", onBack = onBack)
            LoadingState("Loading series…")
        }
        state.error != null && state.detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Series", onBack = onBack)
            ErrorState(message = state.error.orEmpty(), onRetry = viewModel::load, title = "Couldn't load this series")
        }
        state.detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Series", onBack = onBack)
            LoadingState("Loading series…")
        }
        else -> {
            val detail = state.detail!!
            CoverThemeScope(palette = detail.palette, seed = detail.series.paletteSeed, enabled = dynamicPalette) {
                WideContent(maxWidth = 960.dp) {
                LazyColumn(
                    modifier = Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(bottom = 28.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    item {
                        val seriesCover = detail.series.coverUrl?.takeIf { it.isNotBlank() }
                            ?: detail.works.firstOrNull { !it.coverUrl.isNullOrBlank() }?.coverUrl
                        Row(
                            modifier = Modifier.padding(start = 4.dp, end = 16.dp, top = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            IconButton(onClick = onBack) {
                                Icon(Icons.AutoMirrored.Rounded.ArrowBack, contentDescription = "Back")
                            }
                            ArtworkImage(
                                path = seriesCover,
                                contentDescription = detail.series.title,
                                seed = detail.series.paletteSeed ?: detail.works.firstOrNull()?.paletteSeed,
                                modifier = Modifier.size(width = 56.dp, height = 84.dp),
                                cornerRadius = 10.dp,
                                monogram = detail.series.title,
                            )
                            Column(modifier = Modifier.weight(1f)) {
                                Text(detail.series.title, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
                                Text(
                                    buildString {
                                        detail.series.year?.let { append("$it · ") }
                                        append("${detail.series.workCount} volume${if (detail.series.workCount == 1L) "" else "s"}")
                                    },
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                    if (!detail.series.overview.isNullOrBlank()) {
                        item {
                            Text(
                                detail.series.overview,
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(horizontal = 16.dp),
                            )
                        }
                    }
                    if (state.message != null) {
                        item {
                            Surface(
                                color = MaterialTheme.colorScheme.secondaryContainer,
                                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                                shape = RoundedCornerShape(12.dp),
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                            ) {
                                Text(state.message.orEmpty(), modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall)
                            }
                        }
                    }
                    val resume = detail.resumeWork ?: detail.works.firstOrNull()
                    if (resume != null) {
                        item {
                            var seriesMenuOpen by remember { mutableStateOf(false) }
                            Box(modifier = Modifier.padding(horizontal = 16.dp)) {
                                SplitButtonLayout(
                                    leadingButton = {
                                        SplitButtonDefaults.LeadingButton(
                                            onClick = { onOpenWork(resume.id) },
                                            enabled = !state.busy,
                                        ) {
                                            Icon(Icons.Rounded.PlayArrow, contentDescription = null, modifier = Modifier.size(SplitButtonDefaults.LeadingIconSize))
                                            Spacer(Modifier.width(6.dp))
                                            Text("Resume · ${resume.title}", maxLines = 1, overflow = TextOverflow.Ellipsis)
                                        }
                                    },
                                    trailingButton = {
                                        SplitButtonDefaults.TrailingButton(
                                            checked = seriesMenuOpen,
                                            onCheckedChange = { seriesMenuOpen = it },
                                            enabled = !state.busy,
                                        ) {
                                            Icon(Icons.Rounded.KeyboardArrowDown, contentDescription = "Series reading actions", modifier = Modifier.size(SplitButtonDefaults.TrailingIconSize))
                                        }
                                    },
                                )
                                DropdownMenu(expanded = seriesMenuOpen, onDismissRequest = { seriesMenuOpen = false }) {
                                    DropdownMenuItem(
                                        text = { Text("Mark all read") },
                                        leadingIcon = { Icon(Icons.Rounded.DoneAll, contentDescription = null) },
                                        onClick = {
                                            seriesMenuOpen = false
                                            viewModel.markAll(true)
                                        },
                                    )
                                    DropdownMenuItem(
                                        text = { Text("Reset all progress") },
                                        leadingIcon = { Icon(Icons.Rounded.RestartAlt, contentDescription = null) },
                                        onClick = {
                                            seriesMenuOpen = false
                                            viewModel.markAll(false)
                                        },
                                    )
                                }
                            }
                        }
                    }
                    if (detail.works.isNotEmpty()) {
                        item {
                            val allSelected = state.selectedIds.size == detail.works.size
                            FlowRow(
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                OutlinedButton(onClick = viewModel::toggleSelectAll, enabled = !state.busy) {
                                    Icon(Icons.Rounded.DoneAll, contentDescription = null, modifier = Modifier.size(16.dp))
                                    Spacer(Modifier.width(6.dp))
                                    Text(if (allSelected) "Deselect all" else "Select all")
                                }
                                if (state.selectedIds.isNotEmpty()) {
                                    FilledTonalButton(onClick = { viewModel.markSelected(true) }, enabled = !state.busy) {
                                        Icon(Icons.Rounded.Check, contentDescription = null, modifier = Modifier.size(16.dp))
                                        Spacer(Modifier.width(6.dp))
                                        Text("Mark read (${state.selectedIds.size})")
                                    }
                                    OutlinedButton(onClick = { viewModel.markSelected(false) }, enabled = !state.busy) {
                                        Icon(Icons.Rounded.RestartAlt, contentDescription = null, modifier = Modifier.size(16.dp))
                                        Spacer(Modifier.width(6.dp))
                                        Text("Reset (${state.selectedIds.size})")
                                    }
                                }
                            }
                        }
                    }
                    items(detail.works, key = { it.id }) { work: ReadWorkCard ->
                        val completed = work.progressPct >= 99.5
                        val checked = work.id in state.selectedIds
                        var rowMenuOpen by remember(work.id) { mutableStateOf(false) }
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Checkbox(
                                checked = checked,
                                onCheckedChange = { viewModel.toggleSelect(work.id) },
                                enabled = !state.busy,
                            )
                            ListThumbRow(
                                title = work.title,
                                subtitle = buildString {
                                    work.author?.takeIf { it.isNotBlank() }?.let { append(it).append(" · ") }
                                    append(work.kind.label)
                                    if (completed) append(" · Read")
                                    else if (work.progressPct > 0.0) append(" · ${formatPct(work.progressPct)} read")
                                },
                                artworkPath = work.coverUrl,
                                seed = work.paletteSeed,
                                onClick = { onOpenWork(work.id) },
                                modifier = Modifier.weight(1f),
                                trailing = {
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        if (completed) {
                                            Icon(Icons.Rounded.Check, contentDescription = "Read", tint = MaterialTheme.colorScheme.primary)
                                        } else if (work.liked) {
                                            Icon(Icons.Rounded.Favorite, contentDescription = "Liked", tint = MaterialTheme.colorScheme.primary)
                                        }
                                        Box {
                                            IconButton(onClick = { rowMenuOpen = true }, enabled = !state.busy) {
                                                Icon(Icons.Rounded.MoreVert, contentDescription = "Work reading actions")
                                            }
                                            DropdownMenu(expanded = rowMenuOpen, onDismissRequest = { rowMenuOpen = false }) {
                                                DropdownMenuItem(
                                                    text = { Text("Mark as read") },
                                                    leadingIcon = { Icon(Icons.Rounded.Check, contentDescription = null) },
                                                    onClick = {
                                                        rowMenuOpen = false
                                                        viewModel.markWork(work, true)
                                                    },
                                                )
                                                DropdownMenuItem(
                                                    text = { Text("Mark read up to here") },
                                                    leadingIcon = { Icon(Icons.Rounded.DoneAll, contentDescription = null) },
                                                    onClick = {
                                                        rowMenuOpen = false
                                                        viewModel.markReadUpTo(work)
                                                    },
                                                )
                                                DropdownMenuItem(
                                                    text = { Text(if (completed) "Mark as unread" else "Reset progress") },
                                                    leadingIcon = { Icon(Icons.Rounded.RestartAlt, contentDescription = null) },
                                                    onClick = {
                                                        rowMenuOpen = false
                                                        viewModel.markWork(work, false)
                                                    },
                                                )
                                            }
                                        }
                                    }
                                },
                            )
                        }
                    }
                }
                }
            }
        }
    }
}
