package dev.vundabar.mobile.feature.settings

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.ApiKeyDto
import dev.vundabar.mobile.core.network.dto.ApiKeyScope
import dev.vundabar.mobile.core.network.dto.ChangePasswordRequest
import dev.vundabar.mobile.core.network.dto.CreateApiKeyRequest
import dev.vundabar.mobile.core.network.dto.SessionDto
import dev.vundabar.mobile.core.rust.RustWatchDownloadRecord
import dev.vundabar.mobile.core.sync.DownloadedWork
import dev.vundabar.mobile.core.sync.OfflineStore
import dev.vundabar.mobile.core.sync.ProgressSyncManager
import dev.vundabar.mobile.core.sync.WatchDownloadManager
import dev.vundabar.mobile.feature.watch.player.SubtitlePrefs
import dev.vundabar.mobile.feature.watch.player.SubtitlePrefsStore
import dev.vundabar.mobile.ui.theme.AppLanguage
import dev.vundabar.mobile.ui.theme.AppThemeMode
import dev.vundabar.mobile.ui.theme.AppearancePrefs
import dev.vundabar.mobile.ui.theme.AppearanceStore
import dev.vundabar.mobile.ui.theme.AudioDecodePreference
import dev.vundabar.mobile.ui.theme.PlayerOrientationMode
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

data class SettingsUiState(
    val credentials: ServerCredentials? = null,
    val appearance: AppearancePrefs = AppearancePrefs(),
    val subtitles: SubtitlePrefs = SubtitlePrefs(),
    val sessions: List<SessionDto> = emptyList(),
    val apiKeys: List<ApiKeyDto> = emptyList(),
    val downloads: List<DownloadedWork> = emptyList(),
    val watchDownloads: List<RustWatchDownloadRecord> = emptyList(),
    val pendingCount: Int = 0,
    val loading: Boolean = false,
    val busy: Boolean = false,
    val message: String? = null,
    val error: String? = null,
    /** One-time API key token shown in a copy dialog; never persisted or logged. */
    val createdKeyToken: String? = null,
    val createdKeyName: String = "",
    val newKeyName: String = "",
    val newKeyScopes: Set<ApiKeyScope> = setOf(ApiKeyScope.ReadWatch, ApiKeyScope.ReadRead, ApiKeyScope.WriteProgress),
    val newKeyAllowExternal: Boolean = false,
    val currentPassword: String = "",
    val newPassword: String = "",
)

/**
 * Settings & account management: appearance, offline sync/downloads, active
 * sessions, scoped API keys (one-time token display), password change and
 * sign-out. Mutations require the cookie session + CSRF (attached by
 * `AuthInterceptor`); API-key management is intentionally unavailable in
 * API-key auth mode (server enforces browser-session-only there).
 */
@HiltViewModel
class SettingsViewModel @Inject constructor(
    private val credentials: ServerCredentialsStore,
    private val api: VundabarApi,
    private val appearance: AppearanceStore,
    private val subtitlePrefs: SubtitlePrefsStore,
    private val sync: ProgressSyncManager,
    private val offlineStore: OfflineStore,
    private val watchDownloads: WatchDownloadManager,
) : ViewModel() {

    private val _state = MutableStateFlow(SettingsUiState())
    val state: StateFlow<SettingsUiState> = _state.asStateFlow()

    init {
        viewModelScope.launch {
            credentials.state.collect { creds -> update { it.copy(credentials = creds) } }
        }
        viewModelScope.launch {
            appearance.state.collect { prefs -> update { it.copy(appearance = prefs) } }
        }
        viewModelScope.launch {
            subtitlePrefs.state.collect { prefs -> update { it.copy(subtitles = prefs) } }
        }
        viewModelScope.launch {
            sync.pendingCount.collect { count -> update { it.copy(pendingCount = count) } }
        }
        viewModelScope.launch {
            watchDownloads.downloads.collect { list -> update { it.copy(watchDownloads = list) } }
        }
        refresh()
    }

    fun refresh() {
        update { it.copy(loading = true, error = null) }
        viewModelScope.launch {
            val creds = credentials.current()
            val isCookieSession = creds?.authMode == dev.vundabar.mobile.core.auth.AuthMode.Cookie
            val downloads = runCatching { offlineStore.downloadedWorks() }.getOrDefault(emptyList())
            val wDownloads = runCatching { watchDownloads.refresh() }.getOrDefault(emptyList())
            val pending = runCatching { sync.refreshPendingCount() }.getOrDefault(0)
            if (creds == null || !creds.hasCredential) {
                update { it.copy(loading = false, downloads = downloads, watchDownloads = wDownloads, pendingCount = pending) }
                return@launch
            }
            try {
                val sessions = api.sessions()
                val keys = if (isCookieSession) runCatching { api.apiKeys() }.getOrDefault(emptyList()) else emptyList()
                update { it.copy(loading = false, sessions = sessions, apiKeys = keys, downloads = downloads, watchDownloads = wDownloads, pendingCount = pending) }
            } catch (e: ApiException) {
                update {
                    it.copy(
                        loading = false,
                        downloads = downloads,
                        watchDownloads = wDownloads,
                        pendingCount = pending,
                        error = if (e.isNetwork) null else e.userMessage(),
                    )
                }
            }
        }
    }

    // ---- Appearance --------------------------------------------------------

    fun setThemeMode(mode: AppThemeMode) = appearance.setThemeMode(mode)
    fun setLanguage(language: AppLanguage) = appearance.setLanguage(language)
    fun setPlayerOrientationMode(mode: PlayerOrientationMode) = appearance.setPlayerOrientationMode(mode)
    fun setDynamicCoverPalette(enabled: Boolean) = appearance.setDynamicCoverPalette(enabled)
    fun setAmoledDark(enabled: Boolean) = appearance.setAmoledDark(enabled)
    fun setUserAccentHex(hex: String?) = appearance.setUserAccentHex(hex)
    fun setAudioDecodePreference(pref: AudioDecodePreference) = appearance.setAudioDecodePreference(pref)
    fun setAudioNightMode(enabled: Boolean) = appearance.setAudioNightMode(enabled)
    fun updateSubtitlePrefs(transform: (SubtitlePrefs) -> SubtitlePrefs) = subtitlePrefs.update(transform)
    fun resetSubtitlePrefs() = subtitlePrefs.reset()

    // ---- Fields ------------------------------------------------------------

    fun onNewKeyNameChange(value: String) = update { it.copy(newKeyName = value, error = null) }
    fun toggleNewKeyScope(scope: ApiKeyScope) = update {
        val next = if (scope in it.newKeyScopes) it.newKeyScopes - scope else it.newKeyScopes + scope
        it.copy(newKeyScopes = next, error = null)
    }
    fun setNewKeyAllowExternal(enabled: Boolean) = update { it.copy(newKeyAllowExternal = enabled, error = null) }
    fun onCurrentPasswordChange(value: String) = update { it.copy(currentPassword = value, error = null) }
    fun onNewPasswordChange(value: String) = update { it.copy(newPassword = value, error = null) }
    fun dismissCreatedKey() = update { it.copy(createdKeyToken = null, createdKeyName = "") }
    fun clearMessage() = update { it.copy(message = null, error = null) }

    // ---- Actions -----------------------------------------------------------

    fun syncNow() {
        viewModelScope.launch {
            update { it.copy(busy = true, error = null, message = null) }
            val result = runCatching { sync.flush() }.getOrNull()
            val pending = runCatching { sync.refreshPendingCount() }.getOrDefault(0)
            update {
                it.copy(
                    busy = false,
                    pendingCount = pending,
                    message = when {
                        result == null -> "Sync failed — try again when online."
                        result.remaining == 0 && result.replayed + result.droppedStale == 0 -> "Nothing to sync."
                        else -> "Synced ${result.replayed} change(s)" +
                            (if (result.droppedStale > 0) ", kept ${result.droppedStale} newer server value(s)" else "") +
                            (if (result.remaining > 0) ", ${result.remaining} still queued" else "") + "."
                    },
                )
            }
        }
    }

    fun revokeSession(sessionId: Long) {
        runAction("Session revoked.") {
            api.deleteSession(sessionId)
            update { it.copy(sessions = it.sessions.filterNot { s -> s.id == sessionId }) }
        }
    }

    fun signOutAll() {
        runAction("Signed out of all other sessions.") {
            val result = api.signOutAll()
            update { it.copy(sessions = it.sessions.filter { s -> s.current }, message = "Revoked ${result.revoked} other session(s).") }
            // The current session cookie may also have been cleared by the
            // server; the shell's next /auth/me validation will reconnect if so.
        }
    }

    fun createApiKey() {
        val s = _state.value
        val name = s.newKeyName.trim()
        when {
            name.isEmpty() -> {
                update { it.copy(error = "Give the API key a name (for example “Android TV”).") }
                return
            }
            s.newKeyScopes.isEmpty() -> {
                update { it.copy(error = "Select at least one scope for the key.") }
                return
            }
            s.busy -> return
        }
        viewModelScope.launch {
            update { it.copy(busy = true, error = null, message = null) }
            try {
                val created = api.createApiKey(
                    CreateApiKeyRequest(
                        name = name,
                        scopes = s.newKeyScopes.toList(),
                        allowExternal = s.newKeyAllowExternal,
                    ),
                )
                update {
                    it.copy(
                        busy = false,
                        apiKeys = (it.apiKeys.filterNot { k -> k.id == created.key.id } + created.key).sortedBy { k -> k.id },
                        newKeyName = "",
                        newKeyAllowExternal = false,
                        createdKeyToken = created.token,
                        createdKeyName = created.key.name,
                        message = "API key created. Copy the token now — it won't be shown again.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(busy = false, error = e.userMessage()) }
            }
        }
    }

    fun revokeApiKey(keyId: Long) {
        runAction("API key revoked.") {
            api.deleteApiKey(keyId)
            update { it.copy(apiKeys = it.apiKeys.filterNot { k -> k.id == keyId }) }
        }
    }

    fun changePassword() {
        val s = _state.value
        when {
            s.currentPassword.isEmpty() -> {
                update { it.copy(error = "Enter your current password.") }
                return
            }
            s.newPassword.length < 8 -> {
                update { it.copy(error = "New password must be at least 8 characters.") }
                return
            }
            s.busy -> return
        }
        viewModelScope.launch {
            update { it.copy(busy = true, error = null, message = null) }
            try {
                api.changePassword(ChangePasswordRequest(currentPassword = s.currentPassword, newPassword = s.newPassword))
                update {
                    it.copy(
                        busy = false,
                        currentPassword = "",
                        newPassword = "",
                        message = "Password changed.",
                    )
                }
            } catch (e: ApiException) {
                update { it.copy(busy = false, error = e.userMessage()) }
            }
        }
    }

    fun deleteDownload(workId: Long) {
        viewModelScope.launch {
            runCatching { offlineStore.deleteDownload(workId) }
            val downloads = runCatching { offlineStore.downloadedWorks() }.getOrDefault(emptyList())
            update { it.copy(downloads = downloads, message = "Offline download removed.") }
        }
    }

    fun deleteWatchDownload(itemId: Long) {
        viewModelScope.launch {
            runCatching { watchDownloads.delete(itemId) }
            val wDownloads = runCatching { watchDownloads.refresh() }.getOrDefault(emptyList())
            update { it.copy(watchDownloads = wDownloads, message = "Offline video removed.") }
        }
    }

    private fun runAction(successMessage: String, block: suspend () -> Unit) {
        if (_state.value.busy) return
        viewModelScope.launch {
            update { it.copy(busy = true, error = null, message = null) }
            try {
                block()
                update { it.copy(busy = false, message = successMessage) }
            } catch (e: ApiException) {
                update { it.copy(busy = false, error = e.userMessage()) }
            }
        }
    }

    private fun update(transform: (SettingsUiState) -> SettingsUiState) {
        _state.value = transform(_state.value)
    }
}
