package dev.vundabar.mobile.feature.connect

import android.os.Build
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.auth.AuthMode
import dev.vundabar.mobile.core.auth.QrHandoffReceiver
import dev.vundabar.mobile.core.auth.QrPairingCodec
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.auth.ServerUrlPreference
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.AccountDto
import dev.vundabar.mobile.core.network.dto.AuthMeResponse
import dev.vundabar.mobile.core.network.dto.LoginRequest
import dev.vundabar.mobile.core.network.dto.QrClientKind
import dev.vundabar.mobile.core.network.dto.QrRedeemRequest
import dev.vundabar.mobile.core.network.dto.QrStartRequest
import dev.vundabar.mobile.core.network.dto.ServerMetaResponse
import dev.vundabar.mobile.core.network.dto.SetupRequest
import javax.inject.Inject
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

enum class ConnectStep { SERVER, SETUP, LOGIN, API_KEY, QR_LOGIN, READY }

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
    val qrPairId: String? = null,
    val qrUserCode: String = "",
    val qrUri: String = "",
    val qrRemainingSecs: Int = 0,
    val qrExpired: Boolean = false,
    val qrLoading: Boolean = false,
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

    private var qrPollJob: Job? = null
    private var qrTimerJob: Job? = null
    private var qrHandoffReceiver: QrHandoffReceiver? = null

    fun onServerUrlChange(value: String) = update { it.copy(serverUrl = value, error = null) }
    fun onUsernameChange(value: String) = update { it.copy(username = value, error = null) }
    fun onPasswordChange(value: String) = update { it.copy(password = value, error = null) }
    fun onConfirmPasswordChange(value: String) = update { it.copy(confirmPassword = value, error = null) }
    fun onApiKeyChange(value: String) = update { it.copy(apiKey = value, error = null) }
    fun toggleShowPassword() = update { it.copy(showPassword = !it.showPassword) }
    fun backToServer() {
        cancelQrJobs()
        update {
            it.copy(
                step = ConnectStep.SERVER,
                externalLogin = false,
                error = null,
                password = "",
                confirmPassword = "",
                apiKey = "",
                qrLoading = false,
                qrExpired = false,
                qrPairId = null,
                qrUserCode = "",
                qrUri = "",
                qrRemainingSecs = 0,
            )
        }
    }
    fun clearError() = update { it.copy(error = null) }

    override fun onCleared() {
        cancelQrJobs()
        super.onCleared()
    }

    /**
     * Probe `/meta` + `/auth/status` for the entered origin and pick the next step.
     * If `/meta` returns 404 but `/health` responds `ok`, falls back directly to
     * external API-key login (matching `vundabar-external`).
     */
    fun checkServer() {
        cancelQrJobs()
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
        cancelQrJobs()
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

    fun switchToApiKey() {
        cancelQrJobs()
        update { it.copy(step = ConnectStep.API_KEY, externalLogin = false, error = null, password = "") }
    }

    fun switchToLogin() {
        cancelQrJobs()
        update {
            it.copy(
                step = ConnectStep.LOGIN,
                externalLogin = false,
                error = null,
                apiKey = "",
                qrLoading = false,
                qrExpired = false,
                qrRemainingSecs = 0,
            )
        }
    }

    /**
     * Start a QR Quick Connect pairing session.
     *
     * - When a server URL is entered: uses server-brokered `/api/v1/auth/qr/start`.
     * - When no server URL is entered: opens an ephemeral single-shot LAN/Tailscale
     *   receiver (`vundabar-qr://handoff?...`) so a signed-in phone can push a fresh
     *   API key plus its Main/Secondary server URLs directly without typing on TV.
     */
    fun startQrLogin() {
        cancelQrJobs()
        val rawUrl = _state.value.serverUrl.trim()
        if (rawUrl.isEmpty()) {
            startZeroUrlQrHandoff()
            return
        }
        val normalized = normalizeServerUrl() ?: return
        update {
            it.copy(
                step = ConnectStep.QR_LOGIN,
                serverUrl = normalized,
                externalLogin = false,
                busy = false,
                error = null,
                qrLoading = true,
                qrExpired = false,
                qrPairId = null,
                qrUserCode = "",
                qrUri = "",
                qrRemainingSecs = 0,
            )
        }
        viewModelScope.launch {
            try {
                saveOriginIfChanged(normalized)
                val deviceLabel = Build.MODEL?.takeIf { it.isNotBlank() } ?: "Android"
                val start = api.qrStart(QrStartRequest(clientKind = QrClientKind.Native, deviceLabel = deviceLabel))
                val uri = QrPairingCodec.buildUri(
                    serverUrl = normalized,
                    pairId = start.pairId,
                    userCode = start.userCode,
                )
                val ttl = start.ttlSecs.coerceAtLeast(1L).toInt()
                update {
                    it.copy(
                        qrLoading = false,
                        qrPairId = start.pairId,
                        qrUserCode = start.userCode,
                        qrUri = uri,
                        qrRemainingSecs = ttl,
                        qrExpired = false,
                        error = null,
                    )
                }
                startQrCountdown(ttl)
                startQrPolling(pairId = start.pairId, pollSecret = start.pollSecret)
            } catch (e: CancellationException) {
                throw e
            } catch (e: ApiException) {
                update {
                    it.copy(
                        qrLoading = false,
                        qrExpired = true,
                        error = friendly(e, checkingServer = true),
                    )
                }
            }
        }
    }

    private fun startZeroUrlQrHandoff() {
        val receiver = QrHandoffReceiver()
        val ip = receiver.localIp
        if (ip == null || !receiver.bind()) {
            receiver.close()
            update {
                it.copy(
                    step = ConnectStep.QR_LOGIN,
                    qrLoading = false,
                    qrExpired = true,
                    qrUri = "",
                    qrUserCode = "",
                    error = "No local Wi-Fi or Tailscale network found. Enter your server address instead.",
                )
            }
            return
        }
        qrHandoffReceiver = receiver
        val deviceLabel = Build.MODEL?.takeIf { it.isNotBlank() } ?: "Android"
        val uri = QrPairingCodec.buildHandoffUri(
            host = ip,
            port = receiver.port,
            token = receiver.token,
            deviceLabel = deviceLabel,
        )
        val ttl = 300
        update {
            it.copy(
                step = ConnectStep.QR_LOGIN,
                externalLogin = false,
                busy = false,
                error = null,
                qrLoading = false,
                qrExpired = false,
                qrPairId = null,
                qrUserCode = "",
                qrUri = uri,
                qrRemainingSecs = ttl,
            )
        }
        startQrCountdown(ttl)
        qrPollJob = viewModelScope.launch {
            val payload = receiver.awaitPayload()
            if (payload != null) {
                cancelQrJobs()
                completeQrAuth(
                    apiKey = payload.apiKey,
                    account = payload.account,
                    scopes = payload.scopes,
                    mainUrl = payload.mainUrl,
                    secondaryUrl = payload.secondaryUrl,
                    urlPreference = payload.urlPreference,
                    serverInstanceId = payload.serverInstanceId,
                )
            }
        }
    }

    private fun completeQrAuth(
        apiKey: String,
        account: AccountDto?,
        scopes: List<String>,
        mainUrl: String?,
        secondaryUrl: String?,
        urlPreference: ServerUrlPreference?,
        serverInstanceId: String?,
    ) {
        if (!mainUrl.isNullOrBlank()) {
            val normalizedMain = ServerOrigin.normalize(mainUrl) ?: mainUrl.trim().trimEnd('/')
            if (credentials.current() == null) {
                credentials.save(
                    ServerCredentials(
                        baseUrl = normalizedMain,
                        secondaryBaseUrl = secondaryUrl,
                        urlPreference = urlPreference ?: ServerUrlPreference.PreferMain,
                        serverInstanceId = serverInstanceId,
                    ),
                )
            } else {
                credentials.updateServerUrls(
                    mainUrl = normalizedMain,
                    secondaryUrl = secondaryUrl,
                    preference = urlPreference ?: ServerUrlPreference.PreferMain,
                    serverInstanceId = serverInstanceId,
                )
            }
        } else if (!serverInstanceId.isNullOrBlank()) {
            credentials.updateServerInstanceId(serverInstanceId)
        }
        credentials.update { existing ->
            if (account != null) {
                existing.copy(
                    username = account.username,
                    role = account.role.name.lowercase(),
                    accountId = account.id,
                    scopes = scopes,
                )
            } else {
                existing.copy(scopes = scopes)
            }
        }
        credentials.useApiKey(apiKey)
        update {
            it.copy(
                step = ConnectStep.READY,
                error = null,
                qrExpired = false,
                qrRemainingSecs = 0,
            )
        }
    }

    private fun startQrCountdown(initialSecs: Int) {
        qrTimerJob?.cancel()
        qrTimerJob = viewModelScope.launch {
            var remaining = initialSecs
            while (remaining > 0) {
                delay(1_000L)
                remaining -= 1
                update { it.copy(qrRemainingSecs = remaining) }
            }
            qrPollJob?.cancel()
            update { it.copy(qrExpired = true, qrRemainingSecs = 0) }
        }
    }

    private fun startQrPolling(pairId: String, pollSecret: String) {
        qrPollJob?.cancel()
        qrPollJob = viewModelScope.launch {
            while (true) {
                delay(QR_POLL_INTERVAL_MS)
                try {
                    val res = api.qrRedeem(QrRedeemRequest(pairId = pairId, pollSecret = pollSecret))
                    when (res.status.lowercase()) {
                        "approved" -> {
                            val apiKey = res.apiKey?.takeIf { it.isNotBlank() }
                            if (apiKey == null) {
                                cancelQrJobs()
                                update {
                                    it.copy(
                                        qrExpired = true,
                                        qrRemainingSecs = 0,
                                        error = "The server approved sign-in, but did not return an API key.",
                                    )
                                }
                                return@launch
                            }
                            cancelQrJobs()
                            completeQrAuth(
                                apiKey = apiKey,
                                account = res.account,
                                scopes = res.scopes,
                                mainUrl = res.mainUrl,
                                secondaryUrl = res.secondaryUrl,
                                urlPreference = res.urlPreference,
                                serverInstanceId = res.serverInstanceId,
                            )
                            return@launch
                        }
                        "expired", "consumed", "denied", "cancelled" -> {
                            cancelQrJobs()
                            update {
                                it.copy(
                                    qrExpired = true,
                                    qrRemainingSecs = 0,
                                    error = if (res.status.equals("denied", ignoreCase = true)) {
                                        "That pairing request was denied."
                                    } else {
                                        null
                                    },
                                )
                            }
                            return@launch
                        }
                        else -> Unit
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: ApiException) {
                    if (e.isNotFound || e.status == 410 || e.code == "expired") {
                        cancelQrJobs()
                        update { it.copy(qrExpired = true, qrRemainingSecs = 0) }
                        return@launch
                    }
                    if (e.isUnauthorized || e.isForbidden) {
                        cancelQrJobs()
                        update { it.copy(qrExpired = true, qrRemainingSecs = 0, error = e.userMessage()) }
                        return@launch
                    }
                }
            }
        }
    }

    private fun cancelQrJobs() {
        qrPollJob?.cancel()
        qrPollJob = null
        qrTimerJob?.cancel()
        qrTimerJob = null
        qrHandoffReceiver?.close()
        qrHandoffReceiver = null
    }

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

    private companion object {
        const val QR_POLL_INTERVAL_MS = 2_000L
    }
}
