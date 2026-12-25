package dev.vundabar.mobile.ui.shell

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.ActiveScan
import dev.vundabar.mobile.core.network.ConnectivityMonitor
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.BrandingDto
import dev.vundabar.mobile.core.sync.ProgressSyncManager
import dev.vundabar.mobile.ui.theme.AppearanceStore
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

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
    private val credentials: ServerCredentialsStore,
    private val api: VundabarApi,
    private val connectivity: ConnectivityMonitor,
    private val sync: ProgressSyncManager,
    val appearance: AppearanceStore,
) : ViewModel() {

    val credentialsState: StateFlow<ServerCredentials?> = credentials.state
    val online: StateFlow<Boolean> = connectivity.online
    val activeScan: StateFlow<ActiveScan?> = connectivity.activeScan

    private val _branding = MutableStateFlow(BrandingDto())
    val branding: StateFlow<BrandingDto> = _branding.asStateFlow()

    private val _pendingCount = MutableStateFlow(0)
    val pendingCount: StateFlow<Int> = _pendingCount.asStateFlow()

    init {
        viewModelScope.launch {
            credentials.state.collect { creds ->
                if (creds != null && creds.isConfigured) {
                    // Branding is public; fetch whenever the origin is known.
                    runCatching { api.meta().branding }.onSuccess { _branding.value = it }
                }
                if (creds != null && creds.isConfigured && creds.hasCredential) {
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
                    // Reconnect edge: replay queued offline progress silently.
                    val result = runCatching { sync.flush() }.getOrNull()
                    _pendingCount.value = result?.remaining ?: runCatching { sync.refreshPendingCount() }.getOrDefault(0)
                } else {
                    _pendingCount.value = runCatching { sync.refreshPendingCount() }.getOrDefault(_pendingCount.value)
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
        } catch (e: ApiException) {
            if (e.isUnauthorized) {
                // Session/API key no longer valid: drop tokens so the user reconnects.
                credentials.clearTokens()
                connectivity.stop()
            }
            // Network/offline: keep credentials; the shell stays usable offline.
        }
        _pendingCount.value = runCatching { sync.refreshPendingCount() }.getOrDefault(_pendingCount.value)
        if (current.hasCredential && connectivity.online.value) {
            runCatching { sync.flush() }
            _pendingCount.value = runCatching { sync.refreshPendingCount() }.getOrDefault(_pendingCount.value)
        }
    }

    /** Refresh pending count from SQLite (called after a screen queues progress). */
    fun refreshPending() {
        viewModelScope.launch {
            _pendingCount.value = runCatching { sync.refreshPendingCount() }.getOrDefault(_pendingCount.value)
        }
    }

    /** Manually replay offline progress (Settings → Sync now). */
    fun syncNow(onDone: (String) -> Unit = {}) {
        viewModelScope.launch {
            val result = runCatching { sync.flush() }.getOrNull()
            _pendingCount.value = runCatching { sync.refreshPendingCount() }.getOrDefault(0)
            onDone(
                when {
                    result == null -> "Sync failed — try again when online."
                    result.remaining == 0 && result.replayed + result.droppedStale == 0 -> "Nothing to sync."
                    else -> "Synced ${result.replayed} item(s)" +
                        (if (result.droppedStale > 0) ", kept ${result.droppedStale} newer server value(s)" else "") +
                        (if (result.remaining > 0) ", ${result.remaining} still queued" else "") + "."
                },
            )
        }
    }

    /** Sign out: best-effort server logout (revokes session) then clear local tokens. */
    fun signOut() {
        viewModelScope.launch {
            runCatching { api.logout() }
            credentials.clearTokens()
            connectivity.stop()
            sync.cancelBackgroundSync()
            _pendingCount.value = 0
        }
    }

    /** Forget the configured server entirely and return to the Connect screen. */
    fun switchServer() {
        viewModelScope.launch {
            credentials.clear()
            connectivity.stop()
            sync.cancelBackgroundSync()
            _pendingCount.value = 0
        }
    }
}
