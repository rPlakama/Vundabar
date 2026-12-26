package dev.vundabar.mobile.feature.ao3

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material3.AssistChip
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import dev.vundabar.mobile.core.network.dto.Ao3WorkCard
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent

/**
 * AO3 Hub (full Luthesca-parity session management, filtered/sorted/paginated
 * search) and remote AO3 work detail/import.
 */
@Composable
fun Ao3Screen(
    onBack: () -> Unit,
    onOpenAo3Work: (String) -> Unit,
    onOpenAo3Tag: (String) -> Unit = {},
    onOpenLocalWork: (Long) -> Unit,
    viewModel: Ao3ViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val workId = viewModel.ao3Id
    WideContent(maxWidth = 960.dp) {
        if (workId == null) {
            Ao3Hub(viewModel, state, onBack, onOpenAo3Work, onOpenAo3Tag)
        } else {
            Ao3WorkDetailView(viewModel, state, onBack, onOpenAo3Tag, onOpenLocalWork)
        }
    }
}

@Composable
private fun Ao3Hub(
    viewModel: Ao3ViewModel,
    state: Ao3UiState,
    onBack: () -> Unit,
    onOpenAo3Work: (String) -> Unit,
    onOpenAo3Tag: (String) -> Unit,
) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item {
            PageHeading(
                title = state.activeCanonicalTag ?: state.activeTag ?: "AO3 Hub",
                subtitle = if (state.activeTag != null) {
                    "Live AO3 tag browse · tap any tag to jump"
                } else {
                    "Archive of Our Own session, live tag search, filters and offline imports"
                },
                onBack = onBack,
            )
        }
        if (state.activeTag == null) {
            item { Ao3SessionPanel(state = state, viewModel = viewModel) }
        }
        item { Ao3FilterPanel(state = state, viewModel = viewModel) }
        if (state.activeTag == null) {
            item { Ao3KnownTagsPanel(state = state, viewModel = viewModel, onSelectTag = onOpenAo3Tag) }
        }
        if (state.error != null) {
            item { ErrorBanner(message = state.error, modifier = Modifier.padding(horizontal = 16.dp)) }
        }
        if (state.message != null) {
            item {
                Surface(
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                ) {
                    Text(state.message, modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall)
                }
            }
        }
        val results = state.results
        when {
            state.searchBusy && results == null -> item { LoadingState("Searching AO3…") }
            state.searchError != null -> item {
                ErrorBanner(message = state.searchError, modifier = Modifier.padding(16.dp))
            }
            results != null -> {
                if (results.warning != null) {
                    item {
                        Text(
                            results.warning,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.padding(horizontal = 16.dp),
                        )
                    }
                }
                item {
                    SectionHeader(
                        title = "Results",
                        subtitle = "Page ${results.page} · ${results.results.size} shown · source: ${results.source}" +
                            (results.total?.let { " · ~$it total" } ?: ""),
                    )
                }
                if (results.results.isEmpty()) {
                    item {
                        EmptyState(
                            title = "No AO3 works found",
                            message = "Try a broader query or clear the active filters.",
                            icon = Icons.Rounded.Public,
                        )
                    }
                }
                items(results.results, key = { it.ao3Id }) { work ->
                    Ao3ResultRow(
                        work = work,
                        onClick = { onOpenAo3Work(work.ao3Id) },
                        onTagClick = onOpenAo3Tag,
                    )
                }
                if (results.results.isNotEmpty() || results.page > 1) {
                    item {
                        Row(
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            OutlinedButton(
                                onClick = { viewModel.search(page = results.page - 1) },
                                enabled = !state.searchBusy && results.page > 1,
                            ) { Text("Previous") }
                            Spacer(Modifier.weight(1f))
                            Text("Page ${results.page}", style = MaterialTheme.typography.labelLarge)
                            Spacer(Modifier.weight(1f))
                            OutlinedButton(
                                onClick = { viewModel.search(page = results.page + 1) },
                                enabled = !state.searchBusy && results.results.size >= 15,
                            ) { Text("Next") }
                        }
                    }
                }
            }
            state.searched -> item {
                EmptyState(
                    title = "No AO3 results",
                    message = "Search for a title, fandom or tag to browse works on AO3.",
                    icon = Icons.Rounded.Public,
                )
            }
        }
    }
}

@Composable
private fun Ao3KnownTagsPanel(
    state: Ao3UiState,
    viewModel: Ao3ViewModel,
    onSelectTag: (String) -> Unit,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                text = "AO3 Tags (${state.knownTagsTotal} cached)",
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                OutlinedTextField(
                    value = state.knownTagsQuery,
                    onValueChange = viewModel::onKnownTagsQueryChange,
                    label = { Text("Filter cached or search AO3 tags") },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                FilledTonalButton(
                    onClick = viewModel::searchLiveTags,
                    enabled = !state.knownTagsBusy && state.knownTagsQuery.isNotBlank(),
                ) {
                    Text(if (state.knownTagsBusy) "…" else "Live")
                }
            }
            if (state.knownTags.isNotEmpty()) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    state.knownTags.take(24).forEach { entry ->
                        AssistChip(
                            onClick = { onSelectTag(entry.name) },
                            label = {
                                Text(
                                    entry.workCount?.takeIf { it > 0 }?.let { "${entry.name} ($it)" } ?: entry.name,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun Ao3ResultRow(
    work: Ao3WorkCard,
    onClick: () -> Unit,
    onTagClick: (String) -> Unit,
) {
    FocusableSurface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = work.title.ifBlank { "Untitled AO3 work" },
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (work.localWorkId != null) StatusChip(text = "Imported")
            }
            if (work.authors.isNotEmpty()) {
                Text(
                    text = "by ${work.authors.joinToString(", ")}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (work.fandoms.isNotEmpty() || work.tags.isNotEmpty()) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    work.fandoms.take(3).forEach { fandom ->
                        AssistChip(
                            onClick = { onTagClick(fandom) },
                            label = { Text(fandom, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        )
                    }
                    work.tags.take(6).forEach { tag ->
                        AssistChip(
                            onClick = { onTagClick(tag) },
                            label = { Text("#$tag", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        )
                    }
                }
            }
            if (!work.summary.isNullOrBlank()) {
                Text(
                    text = work.summary,
                    style = MaterialTheme.typography.bodySmall,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                text = buildString {
                    append("${work.words} words · ${work.chapters} ch · ${work.kudos} kudos")
                    work.rating?.takeIf { it.isNotBlank() }?.let { append(" · $it") }
                    work.category?.takeIf { it.isNotBlank() }?.let { append(" · $it") }
                },
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
