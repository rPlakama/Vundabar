package dev.vundabar.mobile.feature.connect

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.auth.AuthMode
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.AuthMeResponse
import dev.vundabar.mobile.core.network.dto.LoginRequest
import dev.vundabar.mobile.core.network.dto.ServerMetaResponse
import dev.vundabar.mobile.core.network.dto.SetupRequest
import javax.inject.Inject
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

enum class ConnectStep { SERVER, SETUP, LOGIN, API_KEY, READY }

data class ConnectUiState(
    val serverUrl: String = "",
    val step: ConnectStep = ConnectStep.SERVER,
    val busy: Boolean = false,
    val error: String? = null,
    val meta: ServerMetaResponse? = null,
    val externalLogin: Boolean = false,
    val username: String = "",
    val password: String = "",
    val confirmPassword: String = "",
    val apiKey: String = "",
    val showPassword: Boolean = false,
)

/**
 * Connect/setup/login flow for one self-hosted Vundabar server or an
 * API-key-only `vundabar-external` bridge.
 *
 * The configured origin is saved before probing so `BaseUrlInterceptor` can
 * reach `/api/v1/meta` + `/api/v1/auth/status` (full server) or `/api/v1/health`
 * (external bridge) without a credential. Cookie sessions are captured from
 * `Set-Cookie` by `AuthInterceptor`; API-key mode sends `Authorization: Bearer`.
 */
@HiltViewModel
class ConnectViewModel @Inject constructor(
    private val credentials: ServerCredentialsStore,
    private val api: VundabarApi,
) : ViewModel() {

    private val _state = MutableStateFlow(
        ConnectUiState(serverUrl = credentials.current()?.baseUrl.orEmpty()),
    )
    val state: StateFlow<ConnectUiState> = _state.asStateFlow()

    fun onServerUrlChange(value: String) = update { it.copy(serverUrl = value, error = null) }
    fun onUsernameChange(value: String) = update { it.copy(username = value, error = null) }
    fun onPasswordChange(value: String) = update { it.copy(password = value, error = null) }
    fun onConfirmPasswordChange(value: String) = update { it.copy(confirmPassword = value, error = null) }
    fun onApiKeyChange(value: String) = update { it.copy(apiKey = value, error = null) }
    fun toggleShowPassword() = update { it.copy(showPassword = !it.showPassword) }
    fun backToServer() = update {
        it.copy(
            step = ConnectStep.SERVER,
            externalLogin = false,
            error = null,
            password = "",
            confirmPassword = "",
            apiKey = "",
        )
    }
    fun clearError() = update { it.copy(error = null) }

    /**
     * Probe `/meta` + `/auth/status` for the entered origin and pick the next step.
     * If `/meta` returns 404 but `/health` responds `ok`, falls back directly to
     * external API-key login (matching `vundabar-external`).
     */
    fun checkServer() {
        val normalized = normalizeServerUrl() ?: return
        update { it.copy(busy = true, error = null, serverUrl = normalized, externalLogin = false) }
        viewModelScope.launch {
            try {
                saveOriginIfChanged(normalized)
                val meta = try {
                    api.meta()
                } catch (e: ApiException) {
                    if (e.isNotFound && probeExternalBridgeHealth()) {
                        enterExternalApiKeyStep()
                        return@launch
                    }
                    throw e
                }
                val status = api.authStatus()
                if (status.needsSetup) {
                    update { it.copy(busy = false, meta = meta, step = ConnectStep.SETUP, error = null) }
                } else if (status.authenticated && status.account != null) {
                    val saved = credentials.current()
                    credentials.update {
                        it.copy(
                            csrfToken = status.csrfToken ?: it.csrfToken,
                            username = status.account.username,
                            role = status.account.role.name.lowercase(),
                            accountId = status.account.id,
                            scopes = status.scopes,
                        )
                    }
                    val ready = credentials.current()?.hasCredential == true
                    update {
                        it.copy(
                            busy = false,
                            meta = meta,
                            step = if (ready) ConnectStep.READY else ConnectStep.LOGIN,
                            error = if (ready) null else "Your previous session expired — sign in again.",
                        )
                    }
                    if (!ready && saved != null) credentials.clearTokens()
                } else {
                    update { it.copy(busy = false, meta = meta, step = ConnectStep.LOGIN, error = null) }
                }
            } catch (e: ApiException) {
                update { it.copy(busy = false, error = friendly(e, checkingServer = true)) }
            }
        }
    }

    /**
     * External bridge connect flow: probe only `GET /api/v1/health` and jump
     * straight to Bearer API-key login (skips `/meta` and `/auth/status`).
     */
    fun useExternalLogin() {
        val normalized = normalizeServerUrl() ?: return
        update { it.copy(busy = true, error = null, serverUrl = normalized, meta = null, externalLogin = true) }
        viewModelScope.launch {
            try {
                saveOriginIfChanged(normalized)
                val health = api.health()
                if (!health.status.equals("ok", ignoreCase = true)) {
                    update {
                        it.copy(
                            busy = false,
                            externalLogin = false,
                            error = "Server health check returned '${health.status.ifBlank { "unknown" }}'.",
                        )
                    }
                    return@launch
                }
                enterExternalApiKeyStep()
            } catch (e: ApiException) {
                update { it.copy(busy = false, externalLogin = false, error = friendly(e, checkingServer = true)) }
            }
        }
    }

    fun submitSetup() {
        val s = _state.value
        val username = s.username.trim()
        when {
            username.length < 3 -> {
                update { it.copy(error = "Username must be at least 3 characters.") }
                return
            }
            s.password.length < 8 -> {
                update { it.copy(error = "Password must be at least 8 characters.") }
                return
            }
            s.password != s.confirmPassword -> {
                update { it.copy(error = "Passwords do not match.") }
                return
            }
        }
        if (s.busy) return
        update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            try {
                val me = api.setup(SetupRequest(username = username, password = s.password))
                finishAuth(me)
            } catch (e: ApiException) {
                update { it.copy(busy = false, error = friendly(e)) }
            }
        }
    }

    fun submitLogin() {
        val s = _state.value
        val username = s.username.trim()
        if (username.isEmpty() || s.password.isEmpty()) {
            update { it.copy(error = "Enter your username and password.") }
            return
        }
        if (s.busy) return
        update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            try {
                val me = api.login(LoginRequest(username = username, password = s.password))
                finishAuth(me)
            } catch (e: ApiException) {
                update { it.copy(busy = false, error = friendly(e)) }
            }
        }
    }

    fun switchToApiKey() = update { it.copy(step = ConnectStep.API_KEY, externalLogin = false, error = null, password = "") }

    fun switchToLogin() = update { it.copy(step = ConnectStep.LOGIN, externalLogin = false, error = null, apiKey = "") }

    fun submitApiKey() {
        val s = _state.value
        val key = s.apiKey.trim()
        if (key.isEmpty()) {
            update { it.copy(error = "Paste a Vundabar API key (starts with vnd_).") }
            return
        }
        if (s.busy) return
        update { it.copy(busy = true, error = null) }
        viewModelScope.launch {
            val saved = credentials.useApiKey(key)
            if (saved == null) {
                update { it.copy(busy = false, error = "Enter the server address first.") }
                return@launch
            }
            try {
                val me = api.me()
                credentials.update {
                    it.copy(
                        username = me.account.username,
                        role = me.account.role.name.lowercase(),
                        accountId = me.account.id,
                        scopes = me.scopes,
                        authMode = AuthMode.ApiKey,
                    )
                }
                val ready = credentials.current()?.hasCredential == true
                update {
                    it.copy(
                        busy = false,
                        step = if (ready) ConnectStep.READY else ConnectStep.API_KEY,
                        error = if (ready) null else "The server did not accept that API key.",
                    )
                }
                if (!ready) credentials.clearTokens()
            } catch (e: ApiException) {
                credentials.clearTokens()
                update { it.copy(busy = false, error = friendly(e, apiKeyMode = true)) }
            }
        }
    }

    /** Store the account profile + CSRF token; the root shell switches once a credential exists. */
    private fun finishAuth(me: AuthMeResponse) {
        credentials.update { existing ->
            existing.copy(
                authMode = AuthMode.Cookie,
                csrfToken = me.csrfToken.ifBlank { existing.csrfToken },
                username = me.account.username,
                role = me.account.role.name.lowercase(),
                accountId = me.account.id,
                scopes = me.scopes,
            )
        }
        val current = credentials.current()
        if (current != null && current.hasCredential) {
            update { it.copy(busy = false, step = ConnectStep.READY, error = null, password = "", confirmPassword = "") }
        } else {
            // Session cookie missing: never pretend we are signed in.
            credentials.clearTokens()
            update {
                it.copy(
                    busy = false,
                    step = ConnectStep.LOGIN,
                    error = "Signed in, but the server did not set a session cookie. Check the server URL and cookies settings.",
                )
            }
        }
    }

    private fun normalizeServerUrl(): String? {
        val normalized = ServerOrigin.normalize(_state.value.serverUrl)
        if (normalized == null) {
            update { it.copy(error = "Enter a valid server address, for example http://192.168.1.10:8097") }
        }
        return normalized
    }

    private fun saveOriginIfChanged(normalized: String) {
        val existing = credentials.current()
        if (existing == null || existing.baseUrl != normalized) {
            // New origin: discard any tokens that belonged to the old server.
            credentials.save(ServerCredentials(baseUrl = normalized))
        }
    }

    private suspend fun probeExternalBridgeHealth(): Boolean =
        runCatching { api.health().status.equals("ok", ignoreCase = true) }.getOrDefault(false)

    private fun enterExternalApiKeyStep() {
        update {
            it.copy(
                busy = false,
                meta = null,
                externalLogin = true,
                step = ConnectStep.API_KEY,
                error = null,
                password = "",
                confirmPassword = "",
            )
        }
    }

    private fun friendly(
        e: ApiException,
        checkingServer: Boolean = false,
        apiKeyMode: Boolean = false,
    ): String = when {
        e.isNetwork -> e.userMessage()
        e.isUnauthorized || e.code == "invalid_credentials" -> when {
            checkingServer -> "The server required authentication before responding (401). Check for a proxy login page."
            apiKeyMode -> "That API key was rejected (401). Verify the key and that external access is enabled for it."
            else -> "Wrong username or password."
        }
        e.isSetupRequired -> "This server still needs first-run setup."
        e.isConflict -> e.message.ifBlank { "That is already set up." }
        else -> e.userMessage()
    }

    private fun update(transform: (ConnectUiState) -> ConnectUiState) {
        _state.value = transform(_state.value)
    }
}
