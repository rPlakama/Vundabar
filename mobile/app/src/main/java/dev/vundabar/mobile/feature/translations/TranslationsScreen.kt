package dev.vundabar.mobile.feature.translations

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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.CreateTranslationJobRequest
import dev.vundabar.mobile.core.network.dto.SseEvent
import dev.vundabar.mobile.core.network.dto.TranslationAuditDto
import dev.vundabar.mobile.core.network.dto.TranslationJobDto
import dev.vundabar.mobile.core.network.dto.TranslationJobStatus
import dev.vundabar.mobile.core.network.dto.TranslationPrefsDto
import dev.vundabar.mobile.core.network.dto.TranslationPrefsUpdate
import dev.vundabar.mobile.core.network.dto.TranslationProvider
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.components.ErrorBanner
import dev.vundabar.mobile.ui.components.ErrorState
import dev.vundabar.mobile.ui.components.FocusHighlightDefaults
import dev.vundabar.mobile.ui.components.LoadingState
import dev.vundabar.mobile.ui.components.MessageBanner
import dev.vundabar.mobile.ui.components.PageHeading
import dev.vundabar.mobile.ui.components.SectionHeader
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.WideContent
import dev.vundabar.mobile.ui.components.focusHighlight
import javax.inject.Inject
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

data class TranslationsUiState(
    val loading: Boolean = true,
    val error: String? = null,
    val saving: Boolean = false,
    val busy: Boolean = false,
    val message: String? = null,
    val actionError: String? = null,
    val prefs: TranslationPrefsDto? = null,
    val jobs: List<TranslationJobDto> = emptyList(),
    val audit: List<TranslationAuditDto> = emptyList(),
    // Editable preferences (never echo the stored API key).
    val provider: TranslationProvider = TranslationProvider.LibreTranslate,
    val sourceLanguage: String = "auto",
    val targetLanguage: String = "en",
    val model: String = "",
    val endpoint: String = "",
    val apiKeyInput: String = "",
    val clearApiKey: Boolean = false,
    // Per-language routing rules.
    val routes: List<TranslationRouteDraft> = emptyList(),
    val editingRouteId: Long? = null,
    val savingRoutes: Boolean = false,
    // New job form (null provider = follow server language routing rules).
    val newWorkId: String = "",
    val newChapter: String = "",
    val newTargetLanguage: String = "",
    val newProviderOverride: TranslationProvider? = null,
)

/**
 * Translation pipeline screen: provider preferences (write-only API key),
 * job queue with live SSE/poll progress, cancel/retry, and audit trail.
 */
@HiltViewModel
class TranslationsViewModel @Inject constructor(
    private val api: VundabarApi,
    private val connectivity: ConnectivityMonitor,
) : ViewModel() {
    private val _state = MutableStateFlow(TranslationsUiState())
    val state: StateFlow<TranslationsUiState> = _state.asStateFlow()
    private var nextRouteLocalId: Long = 1L

    init {
        load()
        viewModelScope.launch {
            connectivity.events.collect { event ->
                if (event is SseEvent.JobProgress && (event.jobId.startsWith("translation-") || event.kind == "translation")) {
                    refreshJobsQuiet()
                }
            }
        }
        viewModelScope.launch {
            while (isActive) {
                delay(4_000)
                if (_state.value.jobs.any { !it.status.isTerminal }) refreshJobsQuiet()
            }
        }
    }

    fun load() {
        update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            try {
                val prefs = api.translationPrefs()
                val jobs = api.translationJobs()
                val audit = runCatching { api.translationAudit() }.getOrDefault(emptyList())
                update {
                    it.copy(
                        loading = false,
                        error = null,
                        prefs = prefs,
                        jobs = jobs,
                        audit = audit,
                        provider = prefs.provider,
                        sourceLanguage = prefs.sourceLanguage,
                        targetLanguage = prefs.targetLanguage,
                        model = prefs.model,
                        endpoint = prefs.endpoint,
                        routes = prefs.languageRoutes.map { it.toDraft(nextRouteLocalId++) },
                        editingRouteId = null,
                        newTargetLanguage = it.newTargetLanguage.ifBlank { prefs.targetLanguage },
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(loading = false, error = e.userMessage()) }
            }
        }
    }

    private fun refreshJobsQuiet() {
        viewModelScope.launch {
            runCatching { api.translationJobs() }.onSuccess { jobs ->
                if (jobs != _state.value.jobs) update { it.copy(jobs = jobs) }
            }
            runCatching { api.translationAudit() }.onSuccess { audit ->
                if (audit != _state.value.audit) update { it.copy(audit = audit) }
            }
        }
    }

    fun onProviderChange(provider: TranslationProvider) = update { it.copy(provider = provider, actionError = null) }
    fun onSourceLanguageChange(value: String) = update { it.copy(sourceLanguage = value, actionError = null) }
    fun onTargetLanguageChange(value: String) = update { it.copy(targetLanguage = value, actionError = null) }
    fun onModelChange(value: String) = update { it.copy(model = value, actionError = null) }
    fun onEndpointChange(value: String) = update { it.copy(endpoint = value, actionError = null) }
    fun onApiKeyChange(value: String) = update { it.copy(apiKeyInput = value, clearApiKey = false, actionError = null) }
    fun toggleClearApiKey() = update { it.copy(clearApiKey = !it.clearApiKey, apiKeyInput = if (!it.clearApiKey) "" else it.apiKeyInput, actionError = null) }
    fun onNewWorkIdChange(value: String) = update { it.copy(newWorkId = value.filter { ch -> ch.isDigit() }, actionError = null) }
    fun onNewChapterChange(value: String) = update { it.copy(newChapter = value.filter { ch -> ch.isDigit() }, actionError = null) }
    fun onNewTargetLanguageChange(value: String) = update { it.copy(newTargetLanguage = value, actionError = null) }
    fun onNewProviderOverrideChange(provider: TranslationProvider?) =
        update { it.copy(newProviderOverride = provider, actionError = null) }
    fun clearMessages() = update { it.copy(message = null, actionError = null) }

    fun addRoute() {
        val id = nextRouteLocalId++
        val base = _state.value
        val draft = TranslationRouteDraft(
            localId = id,
            sourceLanguage = "*",
            targetLanguage = base.targetLanguage.trim(),
            provider = base.provider,
            endpoint = "",
            model = "",
            enabled = true,
        )
        update { it.copy(routes = it.routes + draft, editingRouteId = id, actionError = null, message = null) }
    }

    fun editRoute(id: Long) = update { it.copy(editingRouteId = id, actionError = null) }
    fun collapseRouteEditor() = update { it.copy(editingRouteId = null) }

    fun updateRoute(id: Long, transform: (TranslationRouteDraft) -> TranslationRouteDraft) {
        update { state ->
            state.copy(
                routes = state.routes.map { if (it.localId == id) transform(it) else it },
                actionError = null,
            )
        }
    }

    fun toggleRouteEnabled(id: Long) = updateRoute(id) { it.copy(enabled = !it.enabled) }

    fun deleteRoute(id: Long) {
        update { state ->
            state.copy(
                routes = state.routes.filterNot { it.localId == id },
                editingRouteId = if (state.editingRouteId == id) null else state.editingRouteId,
                actionError = null,
            )
        }
    }

    fun saveRoutes() {
        val s = _state.value
        if (s.saving || s.savingRoutes) return
        val invalidTarget = s.routes.firstOrNull { it.targetLanguage.isBlank() }
        if (invalidTarget != null) {
            update {
                it.copy(
                    editingRouteId = invalidTarget.localId,
                    actionError = "Every routing rule needs a target language (e.g. zh-cn or en).",
                )
            }
            return
        }
        val invalidEndpoint = s.routes.firstOrNull { it.endpoint.isBlank() }
        if (invalidEndpoint != null) {
            update {
                it.copy(
                    editingRouteId = invalidEndpoint.localId,
                    actionError = "Every routing rule needs a provider endpoint URL.",
                )
            }
            return
        }
        update { it.copy(savingRoutes = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                val updated = api.updateTranslationPrefs(
                    TranslationPrefsUpdate(
                        languageRoutes = s.routes.map { it.toUpdateDto() },
                    ),
                )
                update {
                    it.copy(
                        savingRoutes = false,
                        prefs = updated,
                        routes = updated.languageRoutes.map { dto -> dto.toDraft(nextRouteLocalId++) },
                        editingRouteId = null,
                        message = "Saved ${updated.languageRoutes.size} language routing rule(s).",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(savingRoutes = false, actionError = e.userMessage()) }
            }
        }
    }

    fun savePrefs() {
        val s = _state.value
        if (s.saving || s.savingRoutes) return
        if (s.endpoint.isBlank()) {
            update { it.copy(actionError = "Enter the provider endpoint URL.") }
            return
        }
        update { it.copy(saving = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                val updated = api.updateTranslationPrefs(
                    TranslationPrefsUpdate(
                        provider = s.provider,
                        sourceLanguage = s.sourceLanguage.trim().ifBlank { "auto" },
                        targetLanguage = s.targetLanguage.trim().ifBlank { "en" },
                        model = s.model.trim(),
                        endpoint = s.endpoint.trim(),
                        apiKey = s.apiKeyInput.takeIf { it.isNotBlank() },
                        clearApiKey = if (s.clearApiKey) true else null,
                    ),
                )
                update {
                    it.copy(
                        saving = false,
                        prefs = updated,
                        provider = updated.provider,
                        sourceLanguage = updated.sourceLanguage,
                        targetLanguage = updated.targetLanguage,
                        model = updated.model,
                        endpoint = updated.endpoint,
                        apiKeyInput = "",
                        clearApiKey = false,
                        message = if (updated.apiKeyConfigured) "Translation preferences saved (API key stored encrypted)." else "Translation preferences saved.",
                    )
                }
                refreshJobsQuiet()
            } catch (e: ApiException) {
                update { it.copy(saving = false, actionError = e.userMessage()) }
            }
        }
    }

    fun startJob() {
        val s = _state.value
        val workId = s.newWorkId.toLongOrNull()
        if (workId == null || workId <= 0L) {
            update { it.copy(actionError = "Enter the numeric work ID to translate.") }
            return
        }
        if (s.busy) return
        update { it.copy(busy = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                val job = api.createTranslationJob(
                    CreateTranslationJobRequest(
                        workId = workId,
                        chapterIdx = s.newChapter.toLongOrNull(),
                        targetLanguage = s.newTargetLanguage.trim().takeIf { it.isNotBlank() },
                        provider = s.newProviderOverride,
                    ),
                )
                val jobs = runCatching { api.translationJobs() }.getOrDefault(listOf(job))
                update {
                    it.copy(
                        busy = false,
                        jobs = jobs,
                        newWorkId = "",
                        newChapter = "",
                        message = "Translation job queued for “${job.workTitle.ifBlank { "work #$workId" }}” → ${job.targetLanguage}.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    fun cancelJob(jobId: String) = runJobAction(
        successMessage = "Cancelled translation job.",
        action = { api.cancelTranslationJob(jobId) },
    )

    fun retryJob(jobId: String) = runJobAction(
        successMessage = "Retried translation job.",
        action = { api.retryTranslationJob(jobId) },
    )

    private fun runJobAction(
        successMessage: String,
        action: suspend () -> TranslationJobDto,
    ) {
        if (_state.value.busy) return
        update { it.copy(busy = true, actionError = null, message = null) }
        viewModelScope.launch {
            try {
                val job = action()
                update {
                    it.copy(
                        busy = false,
                        jobs = it.jobs.map { existing -> if (existing.id == job.id) job else existing },
                        message = successMessage,
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(busy = false, actionError = e.userMessage()) }
            }
        }
    }

    private fun update(transform: (TranslationsUiState) -> TranslationsUiState) {
        _state.value = transform(_state.value)
    }
}

/** Translations preferences, job queue and audit trail (Read extended tab). */
@Composable
fun TranslationsScreen(
    onBack: () -> Unit,
    viewModel: TranslationsViewModel = hiltViewModel(),
) {
    BackHandler(onBack = onBack)
    val state by viewModel.state.collectAsStateWithLifecycle()
    LaunchedEffect(Unit) { /* VM loads in init; polling runs in VM. */ }

    WideContent(maxWidth = 960.dp) {
    when {
        state.loading && state.prefs == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Translations", onBack = onBack)
            LoadingState("Loading translation pipeline…")
        }
        state.error != null && state.prefs == null -> Column(modifier = Modifier.fillMaxSize()) {
            PageHeading(title = "Translations", onBack = onBack)
            ErrorState(message = state.error.orEmpty(), onRetry = viewModel::load, title = "Couldn't load translations")
        }
        else -> LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            item {
                PageHeading(
                    title = "Translations",
                    subtitle = "Provider preferences, live job progress and audit trail",
                    onBack = onBack,
                )
            }
            if (state.actionError != null) {
                item { ErrorBanner(message = state.actionError.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
            }
            if (state.message != null) {
                item { MessageBanner(message = state.message.orEmpty(), modifier = Modifier.padding(horizontal = 16.dp)) }
            }
            item { SectionHeader(title = "Provider preferences") }
            item { PrefsCard(state, viewModel) }

            item {
                SectionHeader(
                    title = "Language routing rules",
                    subtitle = if (state.routes.isEmpty()) "Using default provider" else "${state.routes.size} rule(s)",
                )
            }
            item {
                TranslationRoutesCard(
                    routes = state.routes,
                    editingRouteId = state.editingRouteId,
                    saving = state.saving || state.savingRoutes,
                    onAdd = viewModel::addRoute,
                    onEdit = viewModel::editRoute,
                    onCollapseEditor = viewModel::collapseRouteEditor,
                    onToggleEnabled = viewModel::toggleRouteEnabled,
                    onUpdate = viewModel::updateRoute,
                    onDelete = viewModel::deleteRoute,
                    onSaveRoutes = viewModel::saveRoutes,
                )
            }

            item { SectionHeader(title = "Start a translation job", subtitle = "Translate one chapter or the whole work") }
            item { StartJobCard(state, viewModel) }

            item {
                SectionHeader(
                    title = "Jobs",
                    subtitle = if (state.jobs.isEmpty()) "No jobs yet" else "${state.jobs.size} job${if (state.jobs.size == 1) "" else "s"}",
                    actionLabel = "Refresh",
                    onAction = viewModel::load,
                )
            }
            if (state.jobs.isEmpty()) {
                item {
                    EmptyState(
                        title = "No translation jobs",
                        message = "Open a Read work and tap Translate, or start a job above. Progress updates live over SSE.",
                        icon = Icons.Rounded.Translate,
                    )
                }
            }
            items(state.jobs, key = { it.id }) { job ->
                JobRow(
                    job = job,
                    busy = state.busy,
                    onCancel = { viewModel.cancelJob(job.id) },
                    onRetry = { viewModel.retryJob(job.id) },
                )
            }

            item {
                SectionHeader(
                    title = "Audit",
                    subtitle = if (state.audit.isEmpty()) "No provider calls recorded" else "Latest ${state.audit.size} provider call(s)",
                )
            }
            items(state.audit.take(20), key = { "audit-${it.id}" }) { entry ->
                AuditRow(entry)
            }
        }
    }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun PrefsCard(state: TranslationsUiState, viewModel: TranslationsViewModel) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("Provider", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TranslationProvider.all.forEach { provider ->
                    FilterChip(
                        selected = state.provider == provider,
                        onClick = { viewModel.onProviderChange(provider) },
                        label = { Text(provider.label) },
                    )
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = state.sourceLanguage,
                    onValueChange = viewModel::onSourceLanguageChange,
                    label = { Text("Source language") },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
                OutlinedTextField(
                    value = state.targetLanguage,
                    onValueChange = viewModel::onTargetLanguageChange,
                    label = { Text("Target language") },
                    singleLine = true,
                    modifier = Modifier.weight(1f),
                )
            }
            OutlinedTextField(
                value = state.endpoint,
                onValueChange = viewModel::onEndpointChange,
                label = { Text("Endpoint URL") },
                placeholder = { Text("http://127.0.0.1:5000 or https://api.openai.com/v1") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = state.model,
                onValueChange = viewModel::onModelChange,
                label = { Text("Model (optional)") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            OutlinedTextField(
                value = state.apiKeyInput,
                onValueChange = viewModel::onApiKeyChange,
                label = { Text("API key (write-only)") },
                placeholder = {
                    Text(
                        if (state.prefs?.apiKeyConfigured == true) "Stored — leave blank to keep" else "Optional provider key",
                    )
                },
                singleLine = true,
                enabled = !state.clearApiKey,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                modifier = Modifier.fillMaxWidth(),
            )
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = state.clearApiKey,
                    onClick = viewModel::toggleClearApiKey,
                    label = { Text("Clear stored API key") },
                )
                Spacer(Modifier.weight(1f))
                StatusChip(
                    text = if (state.prefs?.apiKeyConfigured == true) "Key stored" else "No key stored",
                )
            }
            Text(
                "API keys are write-only: they are encrypted on the server and never returned by the API.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Button(
                onClick = viewModel::savePrefs,
                enabled = !state.saving && !state.savingRoutes,
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text(if (state.saving) "Saving…" else "Save preferences")
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun StartJobCard(state: TranslationsUiState, viewModel: TranslationsViewModel) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(16.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = state.newWorkId,
                    onValueChange = viewModel::onNewWorkIdChange,
                    label = { Text("Work ID") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.weight(1f),
                )
                OutlinedTextField(
                    value = state.newChapter,
                    onValueChange = viewModel::onNewChapterChange,
                    label = { Text("Chapter (blank = all)") },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.weight(1.4f),
                )
            }
            OutlinedTextField(
                value = state.newTargetLanguage,
                onValueChange = viewModel::onNewTargetLanguageChange,
                label = { Text("Target language") },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            Text(
                "Provider override (default uses language routing rules)",
                style = MaterialTheme.typography.labelLarge,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                FilterChip(
                    selected = state.newProviderOverride == null,
                    onClick = { viewModel.onNewProviderOverrideChange(null) },
                    label = { Text("Auto (routing)") },
                    modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                )
                TranslationProvider.all.forEach { provider ->
                    FilterChip(
                        selected = state.newProviderOverride == provider,
                        onClick = { viewModel.onNewProviderOverrideChange(provider) },
                        label = { Text(provider.label) },
                        modifier = Modifier.focusHighlight(FocusHighlightDefaults.ChipShape),
                    )
                }
            }
            Button(onClick = viewModel::startJob, enabled = !state.busy, modifier = Modifier.fillMaxWidth()) {
                Icon(Icons.Rounded.Translate, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(6.dp))
                Text(if (state.busy) "Starting…" else "Start translation job")
            }
        }
    }
}

@Composable
private fun JobRow(job: TranslationJobDto, busy: Boolean, onCancel: () -> Unit, onRetry: () -> Unit) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(14.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = job.workTitle.ifBlank { "Work #${job.workId}" },
                    style = MaterialTheme.typography.titleSmall,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.weight(1f),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                StatusChip(
                    text = job.status.name.lowercase().replaceFirstChar { it.uppercase() },
                    container = when (job.status) {
                        TranslationJobStatus.Completed -> MaterialTheme.colorScheme.primaryContainer
                        TranslationJobStatus.Failed -> MaterialTheme.colorScheme.errorContainer
                        else -> MaterialTheme.colorScheme.secondaryContainer
                    },
                    content = when (job.status) {
                        TranslationJobStatus.Completed -> MaterialTheme.colorScheme.onPrimaryContainer
                        TranslationJobStatus.Failed -> MaterialTheme.colorScheme.onErrorContainer
                        else -> MaterialTheme.colorScheme.onSecondaryContainer
                    },
                )
            }
            Text(
                text = buildString {
                    append(job.provider.label)
                    append(" · ").append(job.sourceLanguage.ifBlank { "auto" }).append(" → ").append(job.targetLanguage)
                    append(" · ").append(job.chapterIdx?.let { "Ch. ${it + 1}" } ?: "all chapters")
                },
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
            if (!job.status.isTerminal) {
                val fraction = if (job.fraction > 0f) job.fraction else null
                if (fraction != null) {
                    LinearProgressIndicator(progress = { fraction }, modifier = Modifier.fillMaxWidth())
                    Text(
                        "${job.progress}/${job.total} chunks",
                        style = MaterialTheme.typography.labelSmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                }
            }
            if (!job.error.isNullOrBlank()) {
                Text(job.error, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                when (job.status) {
                    TranslationJobStatus.Queued, TranslationJobStatus.Running -> OutlinedButton(
                        onClick = onCancel,
                        enabled = !busy,
                    ) { Text("Cancel") }
                    TranslationJobStatus.Failed, TranslationJobStatus.Cancelled -> FilledTonalButton(
                        onClick = onRetry,
                        enabled = !busy,
                    ) { Text("Retry") }
                    TranslationJobStatus.Completed -> Unit
                }
                Spacer(Modifier.weight(1f))
                Text(
                    text = "updated ${epochLabel(job.updatedAt)}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun AuditRow(entry: TranslationAuditDto) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(12.dp),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
    ) {
        Row(modifier = Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    text = "${entry.provider} → ${entry.targetLanguage}" + (entry.workId?.let { " · work #$it" } ?: ""),
                    style = MaterialTheme.typography.bodySmall,
                    fontWeight = FontWeight.Medium,
                )
                Text(
                    text = "${entry.chars} chars · ${if (entry.cached) "cache hit" else "provider call"} · ${entry.status}" +
                        (entry.chapterIdx?.let { " · Ch. ${it + 1}" } ?: ""),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Text(
                text = epochLabel(entry.createdAt),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

private fun epochLabel(ms: Long): String =
    dev.vundabar.mobile.ui.components.formatRelativeAge(ms, zeroLabel = "—")
