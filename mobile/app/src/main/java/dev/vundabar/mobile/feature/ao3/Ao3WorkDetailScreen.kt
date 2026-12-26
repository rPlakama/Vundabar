package dev.vundabar.mobile.feature.ao3

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.StatusChip

/** Remote AO3 work detail: metadata, summary, tags, chapters, and offline import. */
@Composable
fun Ao3WorkDetailView(
    viewModel: Ao3ViewModel,
    state: Ao3UiState,
    onBack: () -> Unit,
    onOpenAo3Tag: (String) -> Unit,
    onOpenLocalWork: (Long) -> Unit,
) {
    val detail = state.workDetail
    when {
        state.workLoading && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "AO3 work", onBack = onBack)
            LoadingState("Loading AO3 work…")
        }
        state.workError != null && detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "AO3 work", onBack = onBack)
            ErrorState(
                message = state.workError,
                onRetry = { state.workId?.let(viewModel::loadWork) },
                title = "Couldn't load this AO3 work",
            )
        }
        detail == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "AO3 work", onBack = onBack)
            LoadingState("Loading AO3 work…")
        }
        else -> LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
                PageHeading(
                    title = detail.work.title.ifBlank { "AO3 work" },
                    subtitle = detail.work.authors.takeIf { it.isNotEmpty() }?.joinToString(", ")?.let { "by $it" },
                    onBack = onBack,
                )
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
            item {
                Column(modifier = Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        StatusChip(text = "AO3 #${detail.work.ao3Id}")
                        StatusChip(text = "${detail.work.words} words")
                        StatusChip(text = "${detail.work.chapters} ch")
                        StatusChip(text = "${detail.work.kudos} kudos")
                        detail.work.rating?.takeIf { it.isNotBlank() }?.let { StatusChip(text = it) }
                        detail.work.category?.takeIf { it.isNotBlank() }?.let { StatusChip(text = it) }
                    }
                    if (detail.work.warnings.isNotEmpty()) {
                        Text(
                            "Warnings: ${detail.work.warnings.joinToString(", ")}",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    if (!detail.work.summary.isNullOrBlank()) {
                        Text("Summary", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                        Text(detail.work.summary, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    if (detail.work.fandoms.isNotEmpty()) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            detail.work.fandoms.forEach { fandom ->
                                AssistChip(
                                    onClick = { onOpenAo3Tag(fandom) },
                                    label = { Text(fandom, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                                )
                            }
                        }
                    }
                    if (detail.work.tags.isNotEmpty()) {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            detail.work.tags.take(24).forEach { tag ->
                                AssistChip(
                                    onClick = { onOpenAo3Tag(tag) },
                                    label = { Text("#$tag", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                                )
                            }
                        }
                    }
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        val localId = state.importedWorkId ?: detail.localWorkId
                        if (localId != null) {
                            Button(onClick = { onOpenLocalWork(localId) }) { Text("Open in reader") }
                        }
                        FilledTonalButton(onClick = viewModel::importWork, enabled = !state.importing) {
                            Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(6.dp))
                            Text(
                                when {
                                    state.importing -> "Importing…"
                                    localId != null -> "Re-import for offline"
                                    else -> "Import for offline reading"
                                },
                            )
                        }
                    }
                    Text(
                        "Importing fetches the work and all published chapters via the server's rate-governed AO3 client for offline reading.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (detail.chapterTitles.isNotEmpty()) {
                item {
                    SectionHeader(
                        title = "Chapters",
                        subtitle = "${detail.chapterTitles.size} chapter${if (detail.chapterTitles.size == 1) "" else "s"}",
                    )
                }
                items(detail.chapterTitles.withIndex().toList(), key = { it.index }) { (index, title) ->
                    Row(
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = "${index + 1}",
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.width(28.dp),
                        )
                        Text(
                            text = title.ifBlank { "Chapter ${index + 1}" },
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}
