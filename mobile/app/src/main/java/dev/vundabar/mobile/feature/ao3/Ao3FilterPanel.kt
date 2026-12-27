package dev.vundabar.mobile.feature.ao3

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp

/** Rating and sort options matching AO3's search query contract. */
object Ao3FilterOptions {
    val ratings: List<Pair<String, String>> = listOf(
        "General Audiences" to "General",
        "Teen And Up Audiences" to "Teen",
        "Mature" to "Mature",
        "Explicit" to "Explicit",
        "Not Rated" to "Not Rated",
    )

    val sorts: List<Pair<String, String>> = listOf(
        "revised_at" to "Updated",
        "kudos_count" to "Kudos",
        "word_count" to "Words",
        "bookmarks_count" to "Bookmarks",
        "hits" to "Hits",
    )
}

@Composable
fun Ao3FilterPanel(
    state: Ao3UiState,
    viewModel: Ao3ViewModel,
    modifier: Modifier = Modifier,
) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    if (state.activeTag != null) "Filter Tag: ${state.activeCanonicalTag ?: state.activeTag}" else "Search & Filter AO3",
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                )
                if (state.activeTag != null) {
                    TextButton(onClick = { viewModel.browseTag(state.activeTag, page = 1, refresh = true) }) {
                        Icon(Icons.Rounded.Refresh, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                        Text("Refresh")
                    }
                }
                if (state.hasActiveFilters) {
                    TextButton(onClick = viewModel::clearFilters) { Text("Clear") }
                }
            }
            OutlinedTextField(
                value = state.query,
                onValueChange = viewModel::onQueryChange,
                label = { Text("Query") },
                placeholder = { Text("Title, author, keyword…") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(onSearch = { viewModel.search(page = 1) }),
                modifier = Modifier.fillMaxWidth(),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (state.activeTag == null) {
                    OutlinedTextField(
                        value = state.fandom,
                        onValueChange = viewModel::onFandomChange,
                        label = { Text("Fandom") },
                        singleLine = true,
                        modifier = Modifier.weight(1f),
                    )
                }
                OutlinedTextField(
                    value = state.tagInput,
                    onValueChange = viewModel::onTagChange,
                    label = { Text(if (state.activeTag != null) "Include tag" else "Tag") },
                    placeholder = { Text("e.g. Fluff") },
                    singleLine = true,
                    trailingIcon = {
                        if (state.tagInput.isNotBlank()) {
                            IconButton(onClick = viewModel::commitTag) {
                                Icon(Icons.Rounded.Add, contentDescription = "Add tag")
                            }
                        }
                    },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { viewModel.commitTag() }),
                    modifier = Modifier.weight(1f),
                )
            }
            if (state.tags.isNotEmpty()) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    state.tags.forEach { tag ->
                        FilterChip(
                            selected = true,
                            onClick = { viewModel.removeTag(tag) },
                            label = { Text(tag, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            trailingIcon = {
                                Icon(
                                    Icons.Rounded.Close,
                                    contentDescription = "Remove tag $tag",
                                    modifier = Modifier.size(14.dp),
                                )
                            },
                        )
                    }
                }
            }
            if (state.tagSuggestionsTerm.length >= 2) {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = when {
                            state.tagSuggestionsBusy -> "Looking up tags…"
                            state.tagSuggestionsSource == "remote" -> "Live AO3 tags (cached locally)"
                            else -> "Cached tags (${state.tagSuggestions.size})"
                        },
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.weight(1f),
                    )
                    if (state.tagSuggestionsSource != "remote" && !state.tagSuggestionsBusy) {
                        TextButton(onClick = viewModel::fetchLiveSuggestions) {
                            Text("Search AO3 live")
                        }
                    }
                }
                if (state.tagSuggestions.isNotEmpty()) {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        state.tagSuggestions.take(10).forEach { entry ->
                            AssistChip(
                                onClick = { viewModel.pickSuggestion(entry) },
                                label = { Text(entry.name) },
                            )
                        }
                    }
                }
            }
            Text("Rating", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Ao3FilterOptions.ratings.forEach { (wire, label) ->
                    FilterChip(
                        selected = state.rating == wire,
                        onClick = { viewModel.onRatingSelected(wire) },
                        label = { Text(label) },
                    )
                }
            }
            Text("Sort by", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Ao3FilterOptions.sorts.forEach { (wire, label) ->
                    FilterChip(
                        selected = state.sort == wire,
                        onClick = { viewModel.onSortSelected(wire) },
                        label = { Text(label) },
                    )
                }
            }
            Button(
                onClick = { viewModel.search(page = 1) },
                enabled = !state.searchBusy,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Icon(Icons.Rounded.Search, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text(if (state.searchBusy) "Searching AO3…" else "Search AO3")
            }
        }
    }
}
