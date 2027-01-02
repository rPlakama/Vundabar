package dev.vundabar.mobile.ui.shell

import android.content.Context
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.image.ImagePipeline
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ActiveScan
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.ServerEndpointSelector
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.BrandingDto
import dev.vundabar.mobile.core.sync.PreferencesSyncManager
import dev.vundabar.mobile.core.sync.ProgressSyncManager
import dev.vundabar.mobile.feature.listen.playback.ListenPlaybackController
import dev.vundabar.mobile.ui.theme.AppearanceStore
import javax.inject.Inject
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * App-level state holder: credentials gate, server branding, SSE/offline
 * status, scan HUD and offline progress sync lifecycle.
 *
 * Root UI shows [ConnectScreen] when no usable credential exists and the
 * adaptive shell otherwise. `auth/me` is validated on startup/server change;
 * network failures keep the stored credentials so the offline mode works,
 * while a definitive 401 clears the session and returns to Connect.
 */
@HiltViewModel
class AppViewModel @Inject constructor(
    @ApplicationContext private val appContext: Context,
    private val credentials: ServerCredentialsStore,
    private val api: VundabarApi,
    private val connectivity: ConnectivityMonitor,
    private val endpointSelector: ServerEndpointSelector,
    private val sync: ProgressSyncManager,
    private val preferencesSync: PreferencesSyncManager,
    private val imagePipeline: ImagePipeline,
    val appearance: AppearanceStore,
    private val listenPlayback: ListenPlaybackController,
) : ViewModel() {

    val credentialsState: StateFlow<ServerCredentials?> = credentials.state
    val online: StateFlow<Boolean> = connectivity.online
    val activeScan: StateFlow<ActiveScan?> = connectivity.activeScan

    private val _branding = MutableStateFlow(BrandingDto())
    val branding: StateFlow<BrandingDto> = _branding.asStateFlow()

    val pendingCount: StateFlow<Int> = sync.pendingCount

    init {
        viewModelScope.launch {
            credentials.state
                .map { creds ->
                    if (creds == null || !creds.isConfigured) {
                        null
                    } else {
                        Triple(creds.baseUrl, creds.secondaryBaseUrl, creds.hasCredential)
                    }
                }
                .distinctUntilChanged()
                .collect { identity ->
                    if (identity == null) {
                        connectivity.stop()
                        return@collect
                    }
                    endpointSelector.evaluateAndApply()
                    runCatching { api.meta().branding }.onSuccess { _branding.value = it }
                    if (identity.third) {
                        connectivity.start()
                        validateSession()
                    } else {
                        connectivity.stop()
                    }
                }
        }
        viewModelScope.launch {
            connectivity.online.collect { isOnline ->
                if (isOnline) {
                    // Reconnect edge: replay queued offline progress & pull delta in one LZ4 RTT.
                    runCatching { sync.flush(pull = true) }
                    runCatching { preferencesSync.pullAndFlush() }
                } else {
                    runCatching { sync.refreshPendingCount() }
                }
            }
        }
        viewModelScope.launch {
            connectivity.events.collect { event ->
                if (event is dev.vundabar.mobile.core.network.dto.SseEvent.LibraryUpdated) {
                    // A catalog mutation landed; screens refresh on (re)entry and via
                    // the scan HUD completion. Kept as a no-op hook for pull refresh.
                }
            }
        }
    }

    private suspend fun validateSession() {
        val current = credentials.current() ?: return
        var sessionValid = false
        try {
            val me = api.me()
            credentials.update { existing ->
                existing.copy(
                    csrfToken = me.csrfToken.ifBlank { existing.csrfToken },
                    username = me.account.username,
                    role = me.account.role.name.lowercase(),
                    accountId = me.account.id,
                    scopes = me.scopes,
                )
            }
            sessionValid = true
        } catch (e: ApiException) {
            if (e.isUnauthorized) {
                // Session/API key no longer valid: drop tokens so the user reconnects.
                credentials.clearTokens()
                listenPlayback.clear()
                connectivity.stop()
                preferencesSync.clearSyncState()
            }
            // Network/offline: keep credentials; the shell stays usable offline.
        }
        runCatching { sync.refreshPendingCount() }
        if (current.hasCredential && connectivity.online.value) {
            runCatching { sync.flush() }
            if (sessionValid) {
                runCatching { preferencesSync.pullAndFlush() }
            }
        }
    }

    /** Refresh pending count from SQLite (called after a screen queues progress). */
    fun refreshPending() {
        viewModelScope.launch {
            runCatching { sync.refreshPendingCount() }
        }
    }

    /** Manually replay offline progress (Settings → Sync now). */
    fun syncNow(onDone: (String) -> Unit = {}) {
        viewModelScope.launch {
            val message = try {
                val result = sync.flush()
                result.toUserMessage()
            } catch (e: ApiException) {
                if (e.isNetwork) "Sync failed — try again when online." else e.userMessage()
            } catch (_: Exception) {
                "Sync failed — try again when online."
            }
            onDone(message)
        }
    }

    /** Sign out: best-effort server logout (revokes session) then clear local tokens and cursor. */
    fun signOut() {
        viewModelScope.launch {
            runCatching { api.logout() }
            credentials.clearTokens()
            listenPlayback.clear()
            connectivity.stop()
            preferencesSync.clearSyncState()
            runCatching { sync.clearCursorOnSignOut() }
        }
    }

    /** Forget the configured server entirely, clear queued sync state & image cache, and return to Connect. */
    fun switchServer() {
        viewModelScope.launch {
            credentials.clear()
            listenPlayback.clear()
            connectivity.stop()
            _branding.value = BrandingDto()
            preferencesSync.clearSyncState()
            runCatching { sync.clearForAccountSwitch() }
            withContext(Dispatchers.IO) {
                runCatching { imagePipeline.clearCache(appContext) }
            }
        }
    }
}
