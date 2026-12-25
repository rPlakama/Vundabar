package dev.vundabar.mobile.feature.ao3

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.Ao3Cookie
import dev.vundabar.mobile.core.network.dto.Ao3HandoffRequest
import dev.vundabar.mobile.core.network.dto.Ao3ImportRequest
import dev.vundabar.mobile.core.network.dto.Ao3SearchQuery
import dev.vundabar.mobile.core.network.dto.Ao3SearchResponse
import dev.vundabar.mobile.core.network.dto.Ao3SessionStatus
import dev.vundabar.mobile.core.network.dto.Ao3WorkCard
import dev.vundabar.mobile.core.network.dto.Ao3WorkDetail
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.FocusableSurface
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/**
 * Parse a pasted browser Cookie header into the server's handoff payload.
 * Accepts `name=value; name2=value2`, optional `Cookie:` prefix and newlines;
 * empty names/values are skipped. Pure and JVM-testable.
 */
object Ao3HandoffParser {
    fun parse(raw: String): List<Ao3Cookie> {
        val cleaned = raw.trim().removePrefix("Cookie:").removePrefix("cookie:")
        if (cleaned.isBlank()) return emptyList()
        val out = LinkedHashMap<String, Ao3Cookie>()
        for (part in cleaned.split(';', '\n', '\r')) {
            val pair = part.trim()
            if (pair.isEmpty()) continue
            val idx = pair.indexOf('=')
            if (idx <= 0) continue
            val name = pair.substring(0, idx).trim()
            val value = pair.substring(idx + 1).trim()
            if (name.isEmpty() || value.isEmpty()) continue
            if (!name.matches(Regex("[A-Za-z0-9_.\\-]+"))) continue
            out[name] = Ao3Cookie(name = name, value = value)
        }
        return out.values.toList()
    }
}

data class Ao3UiState(
    val session: Ao3SessionStatus? = null,
    val sessionLoading: Boolean = true,
    val handoffText: String = "",
    val handoffBusy: Boolean = false,
    val query: String = "",
    val fandom: String = "",
    val tag: String = "",
    val searchBusy: Boolean = false,
    val results: Ao3SearchResponse? = null,
    val searchError: String? = null,
    val searched: Boolean = false,
    val workId: String? = null,
    val workDetail: Ao3WorkDetail? = null,
    val workLoading: Boolean = false,
    val workError: String? = null,
    val importing: Boolean = false,
    val importedWorkId: Long? = null,
    val message: String? = null,
    val error: String? = null,
)

/**
 * AO3 Hub + remote work detail: session handoff status, search, work details
 * and import into the local Read catalog (openable in the reader).
 */
@HiltViewModel
class Ao3ViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val ao3Id: String? = savedStateHandle.get<String>("ao3Id")?.takeIf { it.isNotBlank() }

    private val _state = MutableStateFlow(Ao3UiState(workId = ao3Id))
    val state: StateFlow<Ao3UiState> = _state.asStateFlow()

    init {
        loadSession()
        if (ao3Id != null) {
            loadWork(ao3Id)
        } else {
            search()
        }
    }

    fun onHandoffChange(value: String) = update { it.copy(handoffText = value, error = null) }
    fun onQueryChange(value: String) = update { it.copy(query = value, error = null) }
    fun onFandomChange(value: String) = update { it.copy(fandom = value, error = null) }
    fun onTagChange(value: String) = update { it.copy(tag = value, error = null) }
    fun clearMessages() = update { it.copy(message = null, error = null) }

    fun loadSession() {
        update { it.copy(sessionLoading = true, error = null) }
        viewModelScope.launch {
            try {
                val session = api.ao3Session()
                update { it.copy(session = session, sessionLoading = false) }
            } catch (e: ApiException) {
                update { it.copy(sessionLoading = false, error = e.userMessage()) }
            }
        }
    }

    fun submitHandoff() {
        val cookies = Ao3HandoffParser.parse(_state.value.handoffText)
        if (cookies.isEmpty()) {
            update { it.copy(error = "Paste the AO3 Cookie header — for example `_otwarchive_session=…; user_credentials=…`.") }
            return
        }
        if (_state.value.handoffBusy) return
        update { it.copy(handoffBusy = true, error = null, message = null) }
        viewModelScope.launch {
            try {
                val session = api.ao3Handoff(Ao3HandoffRequest(cookies))
                update {
                    it.copy(
                        handoffBusy = false,
                        session = session,
                        handoffText = "",
                        message = "AO3 session imported (${cookies.size} cookie${if (cookies.size == 1) "" else "s"}).",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(handoffBusy = false, error = e.userMessage()) }
            }
        }
    }

    fun logout() {
        if (_state.value.handoffBusy) return
        update { it.copy(handoffBusy = true, error = null, message = null) }
        viewModelScope.launch {
            try {
                api.ao3Logout()
                update {
                    it.copy(
                        handoffBusy = false,
                        session = it.session?.copy(authenticated = false, username = null, updatedAt = null),
                        message = "AO3 session cleared.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(handoffBusy = false, error = e.userMessage()) }
            }
        }
    }

    fun search() {
        val s = _state.value
        if (s.searchBusy) return
        update { it.copy(searchBusy = true, searchError = null, searched = true) }
        viewModelScope.launch {
            try {
                val query = Ao3SearchQuery(
                    q = s.query.trim().takeIf { it.isNotBlank() },
                    fandom = s.fandom.trim().takeIf { it.isNotBlank() },
                    tag = s.tag.trim().takeIf { it.isNotBlank() },
                    page = 1,
                    limit = 20,
                )
                val response = api.ao3Search(query.toQueryMap())
                update { it.copy(searchBusy = false, results = response, searchError = null) }
            } catch (e: ApiException) {
                update { it.copy(searchBusy = false, searchError = e.userMessage()) }
            }
        }
    }

    fun loadWork(id: String) {
        update { it.copy(workId = id, workLoading = true, workError = null, error = null) }
        viewModelScope.launch {
            try {
                val detail = api.ao3Work(id)
                update {
                    it.copy(
                        workId = id,
                        workLoading = false,
                        workDetail = detail,
                        importedWorkId = detail.localWorkId,
                        workError = null,
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(workLoading = false, workError = e.userMessage()) }
            }
        }
    }

    fun importWork() {
        val id = _state.value.workId ?: return
        if (_state.value.importing) return
        update { it.copy(importing = true, error = null, message = null) }
        viewModelScope.launch {
            try {
                val result = api.ao3Import(id, Ao3ImportRequest())
                update {
                    it.copy(
                        importing = false,
                        importedWorkId = result.localWorkId,
                        message = "Imported “${result.title}” (${result.chapterCount} chapter${if (result.chapterCount == 1L) "" else "s"}) into your Read catalog.",
                        workDetail = it.workDetail?.let { detail ->
                            detail.copy(
                                localWorkId = result.localWorkId,
                                work = detail.work.copy(localWorkId = result.localWorkId),
                            )
                        },
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(importing = false, error = e.userMessage()) }
            }
        }
    }

    private fun update(transform: (Ao3UiState) -> Ao3UiState) {
        _state.value = transform(_state.value)
    }
}

/**
 * AO3 Hub (search + session handoff + status) and AO3 work detail/import.
 * The same composable serves `read/ao3` (no `ao3Id`) and `read/ao3/work/{ao3Id}`.
 */
@Composable
fun Ao3Screen(
    onBack: () -> Unit,
    onOpenAo3Work: (String) -> Unit,
    onOpenLocalWork: (Long) -> Unit,
    viewModel: Ao3ViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    val workId = viewModel.ao3Id
    WideContent(maxWidth = 960.dp) {
        if (workId == null) {
            Ao3Hub(viewModel, state, onBack, onOpenAo3Work)
        } else {
            Ao3WorkDetailView(viewModel, state, onBack, onOpenLocalWork)
        }
    }
}

@Composable
private fun Ao3Hub(
    viewModel: Ao3ViewModel,
    state: Ao3UiState,
    onBack: () -> Unit,
    onOpenAo3Work: (String) -> Unit,
) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 28.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item {
            PageHeading(
                title = "AO3 Hub",
                subtitle = "Archive of Our Own search, session handoff and imports",
                onBack = onBack,
            )
        }
        item {
            Surface(
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                shape = RoundedCornerShape(16.dp),
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            ) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Icon(Icons.Rounded.Public, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                        Text("Session", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                        when {
                            state.sessionLoading -> StatusChip(text = "Checking…")
                            state.session?.authenticated == true -> StatusChip(text = "Signed in")
                            state.session?.configured == true -> StatusChip(text = "Configured")
                            else -> StatusChip(text = "Not configured")
                        }
                    }
                    val session = state.session
                    if (session != null) {
                        Text(
                            text = when {
                                !session.configured -> "AO3 is disabled on the server. Ask an operator to configure the AO3 base URL and enable the hub."
                                session.authenticated -> "AO3 session active${session.username?.let { " for $it" } ?: ""}. Authenticated searches and imports use the stored cookies."
                                else -> "No AO3 session stored. Import cookies to use authenticated AO3 features (public works may still import)."
                            },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    OutlinedTextField(
                        value = state.handoffText,
                        onValueChange = viewModel::onHandoffChange,
                        label = { Text("Paste AO3 cookies") },
                        placeholder = { Text("_otwarchive_session=…; user_credentials=…") },
                        minLines = 2,
                        maxLines = 4,
                        enabled = !state.handoffBusy,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Button(
                            onClick = viewModel::submitHandoff,
                            enabled = !state.handoffBusy && state.handoffText.isNotBlank(),
                        ) { Text(if (state.handoffBusy) "Importing…" else "Import session") }
                        if (state.session?.authenticated == true) {
                            OutlinedButton(onClick = viewModel::logout, enabled = !state.handoffBusy) { Text("Clear session") }
                        }
                    }
                }
            }
        }
        item {
            Surface(
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                shape = RoundedCornerShape(16.dp),
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
            ) {
                Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Search AO3", style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                    OutlinedTextField(
                        value = state.query,
                        onValueChange = viewModel::onQueryChange,
                        label = { Text("Query") },
                        placeholder = { Text("Title, author, keyword…") },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = state.fandom,
                            onValueChange = viewModel::onFandomChange,
                            label = { Text("Fandom") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedTextField(
                            value = state.tag,
                            onValueChange = viewModel::onTagChange,
                            label = { Text("Tag") },
                            singleLine = true,
                            modifier = Modifier.weight(1f),
                        )
                    }
                    Button(
                        onClick = viewModel::search,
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
        if (state.error != null) {
            item { ErrorBanner(message = state.error.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
        }
        if (state.message != null) {
            item {
                Surface(
                    color = MaterialTheme.colorScheme.secondaryContainer,
                    contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                ) { Text(state.message.orEmpty(), modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall) }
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
                        subtitle = "${results.results.size} shown · source: ${results.source}" +
                            (results.total?.let { " · ~$it total" } ?: ""),
                    )
                }
                if (results.results.isEmpty()) {
                    item {
                        EmptyState(
                            title = "No AO3 works found",
                            message = "Try a broader query or clear the fandom/tag filters.",
                            icon = Icons.Rounded.Public,
                        )
                    }
                }
                items(results.results, key = { it.ao3Id }) { work ->
                    Ao3ResultRow(work = work, onClick = { onOpenAo3Work(work.ao3Id) })
                }
            }
            state.searched && state.searchError == null -> item {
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
private fun Ao3ResultRow(work: Ao3WorkCard, onClick: () -> Unit) {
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
            if (work.fandoms.isNotEmpty()) {
                Text(
                    text = work.fandoms.joinToString(" · "),
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.primary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (!work.summary.isNullOrBlank()) {
                Text(
                    text = work.summary,
                    style = MaterialTheme.typography.bodySmall,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (work.tags.isNotEmpty()) {
                Text(
                    text = work.tags.take(5).joinToString(" · ") { "#$it" },
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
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

@Composable
private fun Ao3WorkDetailView(
    viewModel: Ao3ViewModel,
    state: Ao3UiState,
    onBack: () -> Unit,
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
            ErrorState(message = state.workError, onRetry = { state.workId?.let(viewModel::loadWork) }, title = "Couldn't load this AO3 work")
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
                item { ErrorBanner(message = state.error.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
            }
            if (state.message != null) {
                item {
                    Surface(
                        color = MaterialTheme.colorScheme.secondaryContainer,
                        contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                    ) { Text(state.message.orEmpty(), modifier = Modifier.padding(10.dp), style = MaterialTheme.typography.bodySmall) }
                }
            }
            item {
                Column(modifier = Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                        StatusChip(text = "AO3 #${detail.work.ao3Id}")
                        StatusChip(text = "${detail.work.words} words")
                        StatusChip(text = "${detail.work.chapters} chapters")
                        StatusChip(text = "${detail.work.kudos} kudos")
                    }
                    detail.work.rating?.takeIf { it.isNotBlank() }?.let { Text("Rating: $it", style = MaterialTheme.typography.bodySmall) }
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
                        Text(
                            "Fandoms: ${detail.work.fandoms.joinToString(" · ")}",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    }
                    if (detail.work.tags.isNotEmpty()) {
                        Text(
                            detail.work.tags.joinToString("  ") { "#$it" },
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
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
                        "Importing fetches the work and all chapters through the server's rate-limited AO3 client and stores them for offline reading.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            if (detail.chapterTitles.isNotEmpty()) {
                item { SectionHeader(title = "Chapters", subtitle = "${detail.chapterTitles.size} chapter${if (detail.chapterTitles.size == 1) "" else "s"}") }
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

@Suppress("unused")
private fun ao3PreviewJson(work: Ao3WorkCard): String = VundabarJson.encodeToString(Ao3WorkCard.serializer(), work)

@Suppress("unused")
@Composable
private fun Ao3SwitchHint() {
    TextButton(onClick = {}) { Text("AO3") }
}
