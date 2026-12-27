package dev.vundabar.mobile.feature.ao3

import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.Ao3Cookie
import dev.vundabar.mobile.core.network.dto.Ao3HandoffRequest
import dev.vundabar.mobile.core.network.dto.Ao3ImportRequest
import dev.vundabar.mobile.core.network.dto.Ao3LoginRequest
import dev.vundabar.mobile.core.network.dto.Ao3SearchQuery
import dev.vundabar.mobile.core.network.dto.Ao3SearchResponse
import dev.vundabar.mobile.core.network.dto.Ao3SessionStatus
import dev.vundabar.mobile.core.network.dto.Ao3TagEntry
import dev.vundabar.mobile.core.network.dto.Ao3WorkDetail
import javax.inject.Inject
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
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

enum class Ao3AuthTab(val label: String) {
    Password("Sign in"),
    Handoff("Browser handoff / cookies"),
}

data class Ao3UiState(
    val session: Ao3SessionStatus? = null,
    val sessionLoading: Boolean = true,
    val authTab: Ao3AuthTab = Ao3AuthTab.Password,
    val loginUsername: String = "",
    val loginPassword: String = "",
    val handoffText: String = "",
    val handoffUserAgent: String = "",
    val handoffBusy: Boolean = false,
    val query: String = "",
    val fandom: String = "",
    val tagInput: String = "",
    val tags: List<String> = emptyList(),
    val rating: String? = null,
    val sort: String? = null,
    val page: Int = 1,
    val searchBusy: Boolean = false,
    val results: Ao3SearchResponse? = null,
    val searchError: String? = null,
    val searched: Boolean = false,
    val workId: String? = null,
    val activeTag: String? = null,
    val activeCanonicalTag: String? = null,
    val tagSuggestions: List<Ao3TagEntry> = emptyList(),
    val tagSuggestionsSource: String? = null,
    val tagSuggestionsKind: String? = null,
    val tagSuggestionsTerm: String = "",
    val tagSuggestionsBusy: Boolean = false,
    val knownTags: List<Ao3TagEntry> = emptyList(),
    val knownTagsTotal: Long = 0L,
    val knownTagsQuery: String = "",
    val knownTagsBusy: Boolean = false,
    val workDetail: Ao3WorkDetail? = null,
    val workLoading: Boolean = false,
    val workError: String? = null,
    val importing: Boolean = false,
    val importedWorkId: Long? = null,
    val message: String? = null,
    val error: String? = null,
) {
    val hasActiveFilters: Boolean
        get() = query.isNotBlank() || fandom.isNotBlank() || tagInput.isNotBlank() || tags.isNotEmpty() ||
            !rating.isNullOrBlank() || !sort.isNullOrBlank()
}

/**
 * Full Luthesca-parity AO3 ViewModel:
 * - Encrypted AO3 session lifecycle: password login, browser handoff / cookie
 *   file paste, live session ping, CSRF token refresh, and sign-out.
 * - Filtered, sorted, paginated AO3 search with cached fallback.
 * - Remote work detail and chapter import into the local Read catalog.
 */
@HiltViewModel
class Ao3ViewModel @Inject constructor(
    savedStateHandle: SavedStateHandle,
    private val api: VundabarApi,
) : ViewModel() {
    val ao3Id: String? = savedStateHandle.get<String>("ao3Id")?.takeIf { it.isNotBlank() }
    val initialTag: String? = savedStateHandle.get<String>("ao3Tag")?.takeIf { it.isNotBlank() }

    private val _state = MutableStateFlow(Ao3UiState(workId = ao3Id, activeTag = initialTag))
    val state: StateFlow<Ao3UiState> = _state.asStateFlow()
    private var autocompleteJob: Job? = null

    init {
        loadSession()
        if (ao3Id != null) {
            loadWork(ao3Id)
        } else if (initialTag != null) {
            browseTag(initialTag, page = 1)
        } else {
            search(page = 1)
        }
    }

    fun selectAuthTab(tab: Ao3AuthTab) = update { it.copy(authTab = tab, error = null) }
    fun onLoginUsernameChange(v: String) = update { it.copy(loginUsername = v, error = null) }
    fun onLoginPasswordChange(v: String) = update { it.copy(loginPassword = v, error = null) }
    fun onHandoffChange(value: String) = update { it.copy(handoffText = value, error = null) }
    fun onHandoffUserAgentChange(value: String) = update { it.copy(handoffUserAgent = value, error = null) }
    fun onQueryChange(value: String) = update { it.copy(query = value, error = null) }
    fun onFandomChange(value: String) {
        update { it.copy(fandom = value, error = null) }
        scheduleAutocomplete("fandom", value)
    }
    fun onTagChange(value: String) {
        update { it.copy(tagInput = value, error = null) }
        scheduleAutocomplete("tag", value)
    }
    fun onKnownTagsQueryChange(value: String) {
        update { it.copy(knownTagsQuery = value) }
        loadKnownTags(value)
    }
    fun pickSuggestion(entry: Ao3TagEntry) {
        val kind = _state.value.tagSuggestionsKind
        if (kind == "fandom") {
            update {
                it.copy(
                    fandom = entry.name,
                    tagSuggestions = emptyList(),
                    tagSuggestionsTerm = "",
                    tagSuggestionsSource = null,
                )
            }
        } else {
            addTag(entry.name)
        }
    }

    /** Commit the typed tag into a removable label and clear the input. */
    fun commitTag() {
        val raw = _state.value.tagInput.trim()
        if (raw.isEmpty()) return
        addTag(raw)
    }

    /** Remove one selected tag label. */
    fun removeTag(tag: String) = update {
        it.copy(tags = Ao3TagList.remove(it.tags, tag))
    }

    private fun addTag(raw: String) {
        autocompleteJob?.cancel()
        autocompleteJob = null
        update {
            it.copy(
                tags = Ao3TagList.add(it.tags, raw),
                tagInput = "",
                tagSuggestions = emptyList(),
                tagSuggestionsTerm = "",
                tagSuggestionsSource = null,
                tagSuggestionsBusy = false,
            )
        }
    }
    fun dismissSuggestions() = update {
        it.copy(tagSuggestions = emptyList(), tagSuggestionsTerm = "", tagSuggestionsSource = null)
    }
    fun fetchLiveSuggestions() {
        val s = _state.value
        val term = s.tagSuggestionsTerm.trim().ifEmpty {
            if (s.tagSuggestionsKind == "fandom") s.fandom.trim() else s.tagInput.trim()
        }
        val kind = s.tagSuggestionsKind ?: "tag"
        if (term.length < 2) return
        autocompleteJob?.cancel()
        autocompleteJob = viewModelScope.launch {
            runAutocomplete(kind, term, live = true)
        }
    }
    fun onRatingSelected(rating: String?) = update { it.copy(rating = if (it.rating == rating) null else rating) }
    fun onSortSelected(sort: String?) = update { it.copy(sort = if (it.sort == sort) null else sort) }
    fun clearMessages() = update { it.copy(message = null, error = null) }

    fun clearFilters() {
        val active = _state.value.activeTag
        update {
            it.copy(
                query = "",
                fandom = "",
                tagInput = "",
                tags = emptyList(),
                rating = null,
                sort = null,
                page = 1,
                tagSuggestions = emptyList(),
            )
        }
        if (active != null) browseTag(active, page = 1) else search(page = 1)
    }

    fun clearActiveTag() {
        update { it.copy(activeTag = null, activeCanonicalTag = null, page = 1) }
        search(page = 1)
    }

    private fun scheduleAutocomplete(kind: String, raw: String) {
        autocompleteJob?.cancel()
        val term = raw.trim()
        if (term.length < 2) {
            update { it.copy(tagSuggestions = emptyList(), tagSuggestionsTerm = "", tagSuggestionsSource = null) }
            return
        }
        autocompleteJob = viewModelScope.launch {
            delay(220)
            runAutocomplete(kind, term, live = false)
        }
    }

    private suspend fun runAutocomplete(kind: String, term: String, live: Boolean) {
        update { it.copy(tagSuggestionsKind = kind, tagSuggestionsTerm = term, tagSuggestionsBusy = true) }
        try {
            val resp = api.ao3Autocomplete(kind = kind, term = term, live = if (live) true else null, limit = 10)
            update {
                it.copy(
                    tagSuggestions = resp.hits,
                    tagSuggestionsSource = resp.source,
                    tagSuggestionsBusy = false,
                )
            }
        } catch (_: ApiException) {
            update { it.copy(tagSuggestionsBusy = false) }
        }
    }

    fun loadKnownTags(query: String? = _state.value.knownTagsQuery) {
        val q = query?.trim()?.takeIf { it.isNotBlank() }
        viewModelScope.launch {
            update { it.copy(knownTagsBusy = true) }
            try {
                val resp = api.ao3KnownTags(q = q, limit = 30)
                update {
                    it.copy(
                        knownTags = resp.tags,
                        knownTagsTotal = resp.total,
                        knownTagsBusy = false,
                    )
                }
            } catch (_: ApiException) {
                update { it.copy(knownTagsBusy = false) }
            }
        }
    }

    fun searchLiveTags() {
        val q = _state.value.knownTagsQuery.trim()
        if (q.isEmpty()) {
            loadKnownTags(null)
            return
        }
        viewModelScope.launch {
            update { it.copy(knownTagsBusy = true, error = null) }
            try {
                val resp = api.ao3TagSearch(q = q, live = true, limit = 40)
                update {
                    it.copy(
                        knownTags = resp.tags,
                        knownTagsTotal = resp.tags.size.toLong(),
                        knownTagsBusy = false,
                        message = if (resp.source == "remote") {
                            "Fetched ${resp.tags.size} live AO3 tag(s) for “$q” and cached locally."
                        } else {
                            resp.warning ?: "Showing cached tags for “$q”."
                        },
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(knownTagsBusy = false, error = e.userMessage()) }
            }
        }
    }

    fun browseTag(tag: String, page: Int = 1, refresh: Boolean = false) {
        commitTag()
        val cleanTag = tag.trim()
        if (cleanTag.isEmpty()) return
        val s = _state.value
        val tagQuery = Ao3TagList.join(s.tags).takeIf { it.isNotBlank() }
        if (s.searchBusy) return
        val targetPage = page.coerceAtLeast(1)
        update {
            it.copy(
                activeTag = cleanTag,
                searchBusy = true,
                searchError = null,
                searched = true,
                page = targetPage,
                tagSuggestions = emptyList(),
            )
        }
        viewModelScope.launch {
            try {
                val params = buildMap {
                    s.query.trim().takeIf { it.isNotBlank() }?.let { put("q", it) }
                    tagQuery?.let { put("tag", it) }
                    s.rating?.takeIf { it.isNotBlank() }?.let { put("rating", it) }
                    s.sort?.takeIf { it.isNotBlank() }?.let { put("sort", it) }
                    put("page", targetPage.toString())
                    put("limit", "20")
                    if (refresh) put("refresh", "true")
                }
                val resp = api.ao3TagWorks(cleanTag, params)
                update {
                    it.copy(
                        searchBusy = false,
                        activeCanonicalTag = resp.canonicalTag,
                        results = Ao3SearchResponse(
                            results = resp.results,
                            page = resp.page,
                            total = resp.total,
                            source = resp.source,
                            warning = resp.warning,
                        ),
                        searchError = null,
                        page = resp.page,
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(searchBusy = false, searchError = e.userMessage()) }
            }
        }
    }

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

    fun submitLogin() {
        val s = _state.value
        val user = s.loginUsername.trim()
        if (user.isEmpty() || s.loginPassword.isEmpty()) {
            update { it.copy(error = "Enter both your AO3 username/email and password.") }
            return
        }
        if (s.handoffBusy) return
        update { it.copy(handoffBusy = true, error = null, message = null) }
        viewModelScope.launch {
            try {
                val session = api.ao3Login(Ao3LoginRequest(login = user, password = s.loginPassword))
                update {
                    it.copy(
                        handoffBusy = false,
                        session = session,
                        loginPassword = "",
                        message = "Signed in to AO3${session.username?.let { u -> " as $u" } ?: ""}.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(handoffBusy = false, error = e.userMessage()) }
            }
        }
    }

    fun submitHandoff(cookieFileMode: Boolean = false) {
        val raw = _state.value.handoffText.trim()
        if (raw.isEmpty()) {
            update { it.copy(error = "Paste AO3 cookies, a Netscape cookies.txt file, or a JSON cookie export.") }
            return
        }
        if (_state.value.handoffBusy) return
        update { it.copy(handoffBusy = true, error = null, message = null) }
        viewModelScope.launch {
            try {
                val parsed = Ao3HandoffParser.parse(raw)
                val req = Ao3HandoffRequest(
                    cookies = parsed,
                    payload = raw,
                    userAgent = _state.value.handoffUserAgent.trim().takeIf { it.isNotBlank() },
                    mode = if (cookieFileMode) "cookie_file" else "handoff",
                )
                val session = if (cookieFileMode) api.ao3ImportCookies(req) else api.ao3Handoff(req)
                update {
                    it.copy(
                        handoffBusy = false,
                        session = session,
                        handoffText = "",
                        message = "AO3 session stored (state: ${session.state}). Tap Verify to test live.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(handoffBusy = false, error = e.userMessage()) }
            }
        }
    }

    fun pingSession() {
        if (_state.value.handoffBusy) return
        update { it.copy(handoffBusy = true, error = null, message = null) }
        viewModelScope.launch {
            try {
                val resp = api.ao3Ping()
                update {
                    it.copy(
                        handoffBusy = false,
                        session = resp.status,
                        message = buildString {
                            append(resp.message?.takeIf { m -> m.isNotBlank() } ?: "Verified (${resp.status.state})")
                            if (resp.latencyMs > 0) append(" · ${resp.latencyMs}ms")
                        },
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(handoffBusy = false, error = e.userMessage()) }
            }
        }
    }

    fun refreshCsrfToken() {
        if (_state.value.handoffBusy) return
        update { it.copy(handoffBusy = true, error = null, message = null) }
        viewModelScope.launch {
            try {
                val resp = api.ao3RefreshToken()
                update {
                    it.copy(
                        handoffBusy = false,
                        session = resp.status,
                        message = if (resp.refreshed) "AO3 CSRF token refreshed." else "AO3 session checked.",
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
                val status = api.ao3Logout()
                update {
                    it.copy(
                        handoffBusy = false,
                        session = status,
                        message = "AO3 session cleared.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(handoffBusy = false, error = e.userMessage()) }
            }
        }
    }

    fun search(page: Int = 1) {
        commitTag()
        val active = _state.value.activeTag
        if (active != null) {
            browseTag(active, page = page)
            return
        }
        val s = _state.value
        if (s.searchBusy) return
        val targetPage = page.coerceAtLeast(1)
        val tagQuery = Ao3TagList.join(s.tags).takeIf { it.isNotBlank() }
        update { it.copy(searchBusy = true, searchError = null, searched = true, page = targetPage, tagSuggestions = emptyList()) }
        viewModelScope.launch {
            try {
                val query = Ao3SearchQuery(
                    q = s.query.trim().takeIf { it.isNotBlank() },
                    fandom = s.fandom.trim().takeIf { it.isNotBlank() },
                    tag = tagQuery,
                    rating = s.rating?.takeIf { it.isNotBlank() },
                    sort = s.sort?.takeIf { it.isNotBlank() },
                    page = targetPage,
                    limit = 20,
                )
                val response = api.ao3Search(query.toQueryMap())
                update { it.copy(searchBusy = false, results = response, searchError = null, page = response.page) }
                loadKnownTags()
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
