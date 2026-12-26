package dev.vundabar.mobile.feature.search

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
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
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.SearchHit
import dev.vundabar.mobile.core.network.dto.SearchQueryParser
import dev.vundabar.mobile.core.network.dto.SearchResponse
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.ListThumbRow
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.WideContent
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class SearchUiState(
    val space: MediaSpace = MediaSpace.Watch,
    val query: String = "",
    val parsed: SearchQueryParser.Parsed = SearchQueryParser.Parsed("", emptyList(), emptyList()),
    val loading: Boolean = false,
    val error: String? = null,
    val response: SearchResponse? = null,
    val searchedOnce: Boolean = false,
)

/**
 * Space-scoped hybrid search (`@Library` / `@tag` include, `!@Library` /
 * `!@tag` exclude, Read-only `@AO3`, quoted multi-word names and free text).
 * The parsed chips are derived client-side for instant feedback and kept in
 * sync with the text field; the server performs the actual hybrid ranking and
 * library/ACL resolution.
 */
@HiltViewModel
class SearchViewModel @Inject constructor(
    private val api: VundabarApi,
) : ViewModel() {
    private val _state = MutableStateFlow(SearchUiState())
    val state: StateFlow<SearchUiState> = _state.asStateFlow()

    private var initializedFor: String? = null

    fun init(space: MediaSpace, initialQuery: String) {
        val key = "${space.wire}|${initialQuery.trim()}"
        if (initializedFor == key) return
        initializedFor = key
        val query = initialQuery.trim()
        _state.value = SearchUiState(
            space = space,
            query = query,
            parsed = SearchQueryParser.parse(query),
            loading = query.isNotBlank(),
            searchedOnce = false,
        )
        if (query.isNotBlank()) execute()
    }

    fun onQueryChange(value: String) {
        _state.value = _state.value.copy(
            query = value,
            parsed = SearchQueryParser.parse(value),
            error = null,
        )
    }

    fun onSubmit() {
        if (_state.value.query.isBlank()) {
            // Clearing the query (clear button, or removing the last chip) returns
            // to the initial prompt instead of leaving a blank results area.
            _state.value = _state.value.copy(
                response = null,
                error = null,
                loading = false,
                searchedOnce = false,
            )
            return
        }
        execute()
    }

    /** Toggle an include chip; identical exclusions are kept (`@tag !@tag`). */
    fun toggleIncludeTag(tag: String) {
        applyParsed(SearchQueryParser.toggleInclude(_state.value.parsed, tag))
    }

    /** Toggle an exclude chip; identical inclusions are kept. */
    fun toggleExcludeTag(tag: String) {
        applyParsed(SearchQueryParser.toggleExclude(_state.value.parsed, tag))
    }

    private fun applyParsed(parsed: SearchQueryParser.Parsed) {
        _state.value = _state.value.copy(
            parsed = parsed,
            query = SearchQueryParser.format(parsed),
            error = null,
        )
        onSubmit()
    }

    fun retry() = onSubmit()

    private fun execute() {
        val s = _state.value
        val q = s.query.trim()
        if (q.isEmpty()) return
        _state.value = s.copy(loading = true, error = null, searchedOnce = true)
        viewModelScope.launch {
            try {
                val response = api.search(s.space.wire, q, limit = 40)
                _state.value = _state.value.copy(loading = false, response = response, error = null)
            } catch (e: ApiException) {
                _state.value = _state.value.copy(loading = false, error = e.userMessage())
            }
        }
    }
}

/** Shared Watch/Read hybrid search screen (route-scoped to the active space). */
@Composable
fun SearchScreen(
    space: MediaSpace,
    initialQuery: String,
    onBack: () -> Unit,
    onOpenHit: (SearchHit) -> Unit,
    viewModel: SearchViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    LaunchedEffect(space, initialQuery) { viewModel.init(space, initialQuery) }

    WideContent(maxWidth = 960.dp) {
    Column(modifier = Modifier.fillMaxSize()) {
        PageHeading(
            title = "Search ${if (space == MediaSpace.Watch) "Watch" else "Read"}",
            subtitle = "Use @Library or @tag to filter, and !@Library / !@tag to exclude",
            onBack = onBack,
        )
        OutlinedTextField(
            value = state.query,
            onValueChange = viewModel::onQueryChange,
            placeholder = {
                Text(if (space == MediaSpace.Watch) "Titles, @Films, @genre, !@tag…" else "Titles, @Novels, @AO3, @tag…")
            },
            singleLine = true,
            leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
            trailingIcon = {
                if (state.query.isNotEmpty()) {
                    IconButton(onClick = { viewModel.onQueryChange(""); viewModel.onSubmit() }) {
                        Icon(Icons.Rounded.Close, contentDescription = "Clear search")
                    }
                }
            },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { viewModel.onSubmit() }),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
        )
        if (state.parsed.includeTags.isNotEmpty() || state.parsed.excludeTags.isNotEmpty()) {
            FlowRow(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                state.parsed.includeTags.forEach { tag ->
                    FilterChip(
                        selected = true,
                        onClick = { viewModel.toggleIncludeTag(tag) },
                        label = { Text(SearchQueryParser.formatTag(tag, exclude = false)) },
                        trailingIcon = { Icon(Icons.Rounded.Close, contentDescription = "Remove include tag", modifier = Modifier.size(14.dp)) },
                    )
                }
                state.parsed.excludeTags.forEach { tag ->
                    FilterChip(
                        selected = true,
                        onClick = { viewModel.toggleExcludeTag(tag) },
                        label = { Text(SearchQueryParser.formatTag(tag, exclude = true)) },
                        trailingIcon = { Icon(Icons.Rounded.Close, contentDescription = "Remove exclude tag", modifier = Modifier.size(14.dp)) },
                    )
                }
            }
        }
        when {
            state.loading -> LoadingState("Searching…")
            state.error != null -> ErrorState(message = state.error.orEmpty(), onRetry = viewModel::retry, title = "Search failed")
            state.response == null && !state.searchedOnce -> EmptyState(
                title = "Search your ${if (space == MediaSpace.Watch) "Watch" else "Read"} library",
                message = "Combine free text with @Library or @tag filters and !@Library / !@tag exclusions. Search stays inside the active space.",
                icon = Icons.Rounded.Search,
            )
            state.response != null -> {
                val response = state.response!!
                if (response.warning != null) {
                    ErrorBanner(message = response.warning, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp))
                }
                if (response.results.isEmpty()) {
                    EmptyState(
                        title = "No matches",
                        message = "Nothing in this space matched “${response.query}”. Try fewer tags or a different phrase.",
                        icon = Icons.Rounded.Search,
                    )
                } else {
                    LazyColumn(
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(bottom = 28.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        item {
                            Row(
                                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = "${response.total} result${if (response.total == 1L) "" else "s"}",
                                    style = MaterialTheme.typography.labelLarge,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.weight(1f),
                                )
                                Text(
                                    text = if (response.fallback) "FTS fallback" else response.mode.name.lowercase(),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                        items(response.results, key = { "${it.space}-${it.kind}-${it.entryId}" }) { hit ->
                            ListThumbRow(
                                title = hit.title,
                                subtitle = buildString {
                                    hit.subtitle?.takeIf { it.isNotBlank() }?.let { append(it).append(" · ") }
                                    hit.year?.let { append("$it · ") }
                                    append(hit.libraryName)
                                    if (hit.matchedTags.isNotEmpty()) {
                                        append(" · ")
                                        append(hit.matchedTags.joinToString(" ") { SearchQueryParser.formatTag(it) })
                                    }
                                },
                                artworkPath = hit.posterUrl,
                                seed = hit.paletteSeed,
                                onClick = { onOpenHit(hit) },
                                modifier = Modifier.padding(horizontal = 16.dp),
                                leadingBadge = hit.kind.replaceFirstChar { c -> c.uppercase() },
                            )
                        }
                    }
                }
            }
        }
    }
    }
}

@Suppress("unused")
@Composable
private fun SearchLoadingHint(visible: Boolean) {
    if (visible) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp)
            Spacer(Modifier.width(8.dp))
            Text("Searching…")
        }
    }
}
