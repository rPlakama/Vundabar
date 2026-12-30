package dev.vundabar.mobile.feature.settings

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import dagger.hilt.android.lifecycle.HiltViewModel
import dev.vundabar.mobile.core.auth.QrHandoffTarget
import dev.vundabar.mobile.core.auth.QrPairingCodec
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.auth.ServerUrlPreference
import dev.vundabar.mobile.core.network.ApiException
import dev.vundabar.mobile.core.network.EndpointHealthSnapshot
import dev.vundabar.mobile.core.network.SecondaryVerifyResult
import dev.vundabar.mobile.core.network.ServerEndpointSelector
import dev.vundabar.mobile.core.network.VundabarApi
import dev.vundabar.mobile.core.network.dto.AccountDto
import dev.vundabar.mobile.core.network.dto.AccountRole
import dev.vundabar.mobile.core.network.dto.ApiKeyDto
import dev.vundabar.mobile.core.network.dto.ApiKeyScope
import dev.vundabar.mobile.core.network.dto.ChangePasswordRequest
import dev.vundabar.mobile.core.network.dto.CreateApiKeyRequest
import dev.vundabar.mobile.core.network.dto.DirectHandoffPayload
import dev.vundabar.mobile.core.network.dto.QrApproveRequest
import dev.vundabar.mobile.core.network.dto.QrLookupResponse
import dev.vundabar.mobile.core.network.dto.SessionDto
import dev.vundabar.mobile.core.network.dto.SyncStats
import dev.vundabar.mobile.core.network.dto.VundabarJson
import java.io.IOException
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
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

enum class QrApproveStage { SCAN, LOOKUP, CONFIRM, APPROVING, DONE }

data class QrApproveUiState(
    val open: Boolean = false,
    val stage: QrApproveStage = QrApproveStage.SCAN,
    val manualCode: String = "",
    val lookup: QrLookupResponse? = null,
    val handoffTarget: QrHandoffTarget? = null,
    val includeAdmin: Boolean = false,
    val error: String? = null,
    val scanResetToken: Int = 0,
)

data class SettingsUiState(
    val credentials: ServerCredentials? = null,
    val appearance: AppearancePrefs = AppearancePrefs(),
    val subtitles: SubtitlePrefs = SubtitlePrefs(),
    val sessions: List<SessionDto> = emptyList(),
    val apiKeys: List<ApiKeyDto> = emptyList(),
    val downloads: List<DownloadedWork> = emptyList(),
    val watchDownloads: List<RustWatchDownloadRecord> = emptyList(),
    val pendingCount: Int = 0,
    val syncStats: SyncStats? = null,
    val mainUrlInput: String = "",
    val secondaryUrlInput: String = "",
    val urlPreference: ServerUrlPreference = ServerUrlPreference.PreferMain,
    val endpointHealth: EndpointHealthSnapshot = EndpointHealthSnapshot(),
    val urlsBusy: Boolean = false,
    val urlsError: String? = null,
    val urlsMessage: String? = null,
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
    val qrApprove: QrApproveUiState = QrApproveUiState(),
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
    private val endpointSelector: ServerEndpointSelector,
) : ViewModel() {

    private val _state = MutableStateFlow(SettingsUiState())
    val state: StateFlow<SettingsUiState> = _state.asStateFlow()
    private var urlInputsInitialized = false

    init {
        viewModelScope.launch {
            credentials.state.collect { creds ->
                update { cur ->
                    if (!urlInputsInitialized && creds != null && creds.isConfigured) {
                        urlInputsInitialized = true
                        cur.copy(
                            credentials = creds,
                            mainUrlInput = creds.baseUrl,
                            secondaryUrlInput = creds.secondaryBaseUrl.orEmpty(),
                            urlPreference = creds.urlPreference,
                        )
                    } else {
                        cur.copy(credentials = creds)
                    }
                }
            }
        }
        viewModelScope.launch {
            endpointSelector.health.collect { snap -> update { it.copy(endpointHealth = snap) } }
        }
        viewModelScope.launch {
            sync.lastStats.collect { stats -> update { it.copy(syncStats = stats) } }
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
    fun onMainUrlChange(value: String) = update { it.copy(mainUrlInput = value, urlsError = null, urlsMessage = null) }
    fun onSecondaryUrlChange(value: String) = update { it.copy(secondaryUrlInput = value, urlsError = null, urlsMessage = null) }
    fun clearSecondaryUrl() = update { it.copy(secondaryUrlInput = "", urlsError = null, urlsMessage = null) }
    fun onUrlPreferenceChange(pref: ServerUrlPreference) = update { it.copy(urlPreference = pref, urlsError = null, urlsMessage = null) }
    fun dismissCreatedKey() = update { it.copy(createdKeyToken = null, createdKeyName = "") }
    fun clearMessage() = update { it.copy(message = null, error = null) }

    // ---- QR Code Quick Connect approver -----------------------------------

    fun openQrApprove() = update { it.copy(qrApprove = QrApproveUiState(open = true)) }

    fun dismissQrApprove() = update { it.copy(qrApprove = QrApproveUiState(open = false)) }

    fun resetQrToScan() = update {
        it.copy(qrApprove = QrApproveUiState(open = true, stage = QrApproveStage.SCAN))
    }

    fun onQrManualCodeChange(value: String) = update {
        it.copy(qrApprove = it.qrApprove.copy(manualCode = value, error = null))
    }

    fun setQrIncludeAdmin(enabled: Boolean) = update {
        it.copy(qrApprove = it.qrApprove.copy(includeAdmin = enabled))
    }

    fun submitManualQrCode() {
        val raw = _state.value.qrApprove.manualCode.trim()
        if (raw.isEmpty()) {
            update { it.copy(qrApprove = it.qrApprove.copy(error = "Enter the 6-character code shown on the other device.")) }
            return
        }
        lookupQr(raw)
    }

    fun lookupQr(raw: String) {
        val creds = credentials.current() ?: return
        val handoff = QrPairingCodec.parseHandoff(raw)
        if (handoff != null) {
            update {
                it.copy(
                    qrApprove = it.qrApprove.copy(
                        stage = QrApproveStage.CONFIRM,
                        handoffTarget = handoff,
                        lookup = QrLookupResponse(
                            pairId = "",
                            userCode = "",
                            deviceLabel = "${handoff.deviceLabel} (${handoff.host})",
                            clientKind = "native",
                            status = "pending",
                        ),
                        includeAdmin = false,
                        error = null,
                    ),
                )
            }
            return
        }
        val payload = QrPairingCodec.parse(raw)
        if (payload == null) {
            update {
                it.copy(
                    qrApprove = it.qrApprove.copy(
                        stage = QrApproveStage.SCAN,
                        error = "That isn't a valid Vundabar QR code or 6-character pairing code.",
                        scanResetToken = it.qrApprove.scanResetToken + 1,
                    ),
                )
            }
            return
        }
        if (payload.serverUrl != null && !QrPairingCodec.isSameServerOrigin(payload.serverUrl, creds)) {
            update {
                it.copy(
                    qrApprove = it.qrApprove.copy(
                        stage = QrApproveStage.SCAN,
                        error = "This QR code belongs to a different server (${payload.serverUrl}). Switch to that server first.",
                        scanResetToken = it.qrApprove.scanResetToken + 1,
                    ),
                )
            }
            return
        }
        viewModelScope.launch {
            update {
                it.copy(
                    qrApprove = it.qrApprove.copy(
                        stage = QrApproveStage.LOOKUP,
                        error = null,
                        lookup = null,
                    ),
                )
            }
            try {
                val info = api.qrLookup(code = payload.userCode, pairId = payload.pairId)
                if (!info.status.equals("pending", ignoreCase = true)) {
                    update {
                        it.copy(
                            qrApprove = it.qrApprove.copy(
                                stage = QrApproveStage.SCAN,
                                error = "This pairing request is no longer pending (${info.status}).",
                                scanResetToken = it.qrApprove.scanResetToken + 1,
                            ),
                        )
                    }
                    return@launch
                }
                update {
                    it.copy(
                        qrApprove = it.qrApprove.copy(
                            stage = QrApproveStage.CONFIRM,
                            lookup = info,
                            includeAdmin = false,
                            error = null,
                        ),
                    )
                }
            } catch (e: ApiException) {
                update {
                    it.copy(
                        qrApprove = it.qrApprove.copy(
                            stage = QrApproveStage.SCAN,
                            error = e.userMessage(),
                            scanResetToken = it.qrApprove.scanResetToken + 1,
                        ),
                    )
                }
            }
        }
    }

    fun approveQrLogin() {
        val creds = credentials.current() ?: return
        val qr = _state.value.qrApprove
        val lookup = qr.lookup ?: return
        if (qr.stage == QrApproveStage.APPROVING) return
        val includeAdmin = qr.includeAdmin && creds.role.equals("admin", ignoreCase = true)
        val handoff = qr.handoffTarget
        viewModelScope.launch {
            update { it.copy(qrApprove = it.qrApprove.copy(stage = QrApproveStage.APPROVING, error = null)) }
            try {
                if (handoff != null) {
                    val scopes = buildList {
                        add(ApiKeyScope.ReadWatch)
                        add(ApiKeyScope.ReadRead)
                        add(ApiKeyScope.WriteProgress)
                        if (includeAdmin) add(ApiKeyScope.Admin)
                    }
                    val label = "QR Login — ${handoff.deviceLabel}".take(64)
                    val created = api.createApiKey(
                        CreateApiKeyRequest(name = label, scopes = scopes, allowExternal = false),
                    )
                    val account = creds.accountId?.let { id ->
                        AccountDto(
                            id = id,
                            username = creds.username.orEmpty(),
                            role = if (creds.role.equals("admin", ignoreCase = true)) AccountRole.Admin else AccountRole.Member,
                        )
                    }
                    val payload = DirectHandoffPayload(
                        token = handoff.token,
                        account = account,
                        apiKey = created.token,
                        scopes = scopes.map { it.wire },
                        mainUrl = creds.baseUrl,
                        secondaryUrl = creds.secondaryBaseUrl?.takeIf { it.isNotBlank() },
                        urlPreference = creds.urlPreference,
                        serverInstanceId = creds.serverInstanceId,
                    )
                    val delivered = postDirectHandoff(handoff, payload)
                    if (!delivered) {
                        runCatching { api.deleteApiKey(created.key.id) }
                        update {
                            it.copy(
                                qrApprove = it.qrApprove.copy(
                                    stage = QrApproveStage.CONFIRM,
                                    error = "Could not reach ${handoff.host}:${handoff.port} — make sure both devices are on the same Wi-Fi/Tailscale, or enter the server URL on the TV first.",
                                ),
                            )
                        }
                        return@launch
                    }
                    update {
                        it.copy(
                            qrApprove = it.qrApprove.copy(stage = QrApproveStage.DONE, error = null),
                            message = "Device signed in and configured.",
                        )
                    }
                    return@launch
                }
                api.qrApprove(
                    QrApproveRequest(
                        pairId = lookup.pairId,
                        userCode = lookup.userCode,
                        includeAdmin = includeAdmin,
                        mainUrl = creds.baseUrl,
                        secondaryUrl = creds.secondaryBaseUrl?.takeIf { it.isNotBlank() },
                        urlPreference = creds.urlPreference,
                    ),
                )
                update {
                    it.copy(
                        qrApprove = it.qrApprove.copy(stage = QrApproveStage.DONE, error = null),
                        message = "Device sign-in approved.",
                    )
                }
            } catch (e: ApiException) {
                update {
                    it.copy(
                        qrApprove = it.qrApprove.copy(
                            stage = QrApproveStage.CONFIRM,
                            error = e.userMessage(),
                        ),
                    )
                }
            }
        }
    }

    private suspend fun postDirectHandoff(
        target: QrHandoffTarget,
        payload: DirectHandoffPayload,
    ): Boolean = withContext(Dispatchers.IO) {
        val client = OkHttpClient.Builder()
            .connectTimeout(3, TimeUnit.SECONDS)
            .readTimeout(4, TimeUnit.SECONDS)
            .writeTimeout(4, TimeUnit.SECONDS)
            .followRedirects(false)
            .build()
        val json = VundabarJson.encodeToString(DirectHandoffPayload.serializer(), payload)
        val req = Request.Builder()
            .url("http://${target.host}:${target.port}/handoff")
            .post(json.toRequestBody("application/json".toMediaType()))
            .build()
        try {
            client.newCall(req).execute().use { it.isSuccessful }
        } catch (_: IOException) {
            false
        }
    }

    // ---- Actions -----------------------------------------------------------

    fun saveAndTestUrls() {
        val s = _state.value
        val current = credentials.current() ?: return
        val normalizedMain = ServerOrigin.normalize(s.mainUrlInput)
        if (normalizedMain == null) {
            update { it.copy(urlsError = "Enter a valid Main server URL (e.g. http://192.168.1.10:8097).") }
            return
        }
        val rawSec = s.secondaryUrlInput.trim()
        val normalizedSec = if (rawSec.isEmpty()) {
            null
        } else {
            ServerOrigin.normalize(rawSec) ?: run {
                update { it.copy(urlsError = "Enter a valid Secondary server URL or leave it blank.") }
                return
            }
        }
        if (normalizedSec != null && normalizedSec == normalizedMain) {
            update { it.copy(urlsError = "Secondary URL must differ from Main URL.") }
            return
        }
        if (s.urlsBusy) return

        viewModelScope.launch {
            update { it.copy(urlsBusy = true, urlsError = null, urlsMessage = null) }
            val mainProbe = endpointSelector.probe(normalizedMain)
            val mainInstanceId = mainProbe.instanceId ?: current.serverInstanceId
            if (mainProbe.reachable && mainInstanceId != null && current.serverInstanceId != null && mainInstanceId != current.serverInstanceId) {
                update {
                    it.copy(
                        urlsBusy = false,
                        urlsError = "Main URL points to a different Vundabar server instance. Use Switch server instead.",
                    )
                }
                return@launch
            }

            var secondaryNotice: String? = null
            var secProbe: dev.vundabar.mobile.core.network.EndpointProbeResult? = null
            if (normalizedSec != null) {
                when (val check = endpointSelector.verifySecondaryCandidate(mainInstanceId, normalizedSec, current)) {
                    is SecondaryVerifyResult.DifferentServer -> {
                        update { it.copy(urlsBusy = false, urlsError = check.message) }
                        return@launch
                    }
                    is SecondaryVerifyResult.AuthMismatch -> {
                        update { it.copy(urlsBusy = false, urlsError = check.message) }
                        return@launch
                    }
                    is SecondaryVerifyResult.Unreachable -> {
                        secProbe = check.probe
                        val reason = check.probe.error?.let { " ($it)" }.orEmpty()
                        secondaryNotice = "Saved Secondary URL as unverified — unreachable right now$reason"
                    }
                    is SecondaryVerifyResult.Verified -> {
                        secProbe = check.probe
                        secondaryNotice = check.probe.latencyMs?.let { "Secondary verified (${it} ms)." } ?: "Secondary verified."
                    }
                }
            }

            credentials.updateServerUrls(
                mainUrl = normalizedMain,
                secondaryUrl = normalizedSec,
                preference = s.urlPreference,
                serverInstanceId = mainProbe.instanceId ?: current.serverInstanceId,
            )
            val snap = endpointSelector.applyProbeSnapshot(mainProbe, secProbe)
            val slotLabel = if (snap.activeSlot == dev.vundabar.mobile.core.auth.ActiveServerSlot.Secondary) "Secondary" else "Main"
            val summary = buildString {
                append("Active: ").append(slotLabel).append(". ")
                if (secondaryNotice != null) append(secondaryNotice)
                else if (mainProbe.reachable) append("Main reachable").append(mainProbe.latencyMs?.let { " (${it} ms)." } ?: ".")
                else append(mainProbe.error ?: "Main unreachable.")
            }
            update {
                it.copy(
                    urlsBusy = false,
                    mainUrlInput = normalizedMain,
                    secondaryUrlInput = normalizedSec.orEmpty(),
                    endpointHealth = snap,
                    urlsMessage = summary,
                )
            }
        }
    }

    fun syncNow() {
        viewModelScope.launch {
            update { it.copy(busy = true, error = null, message = null) }
            var syncError: String? = null
            val result = try {
                sync.flush(pull = true)
            } catch (e: ApiException) {
                syncError = if (e.isNetwork) "Sync failed — try again when online." else e.userMessage()
                null
            } catch (_: Exception) {
                syncError = "Sync failed — try again when online."
                null
            }
            val pending = runCatching { sync.refreshPendingCount() }.getOrDefault(0)
            val stats = sync.lastStats.value
            val perfSuffix = if (stats != null && stats.usedLz4Ring) {
                " (${stats.compressedBytes} B LZ4 / ${stats.durationMs} ms)"
            } else {
                ""
            }
            update {
                it.copy(
                    busy = false,
                    pendingCount = pending,
                    syncStats = stats,
                    error = syncError,
                    message = when {
                        result == null -> null
                        result.remaining == 0 && result.replayed + result.droppedStale == 0 -> "All caught up$perfSuffix."
                        else -> "Synced ${result.replayed} change(s)" +
                            (if (result.droppedStale > 0) ", kept ${result.droppedStale} newer server value(s)" else "") +
                            (if (result.remaining > 0) ", ${result.remaining} still queued" else "") +
                            "$perfSuffix."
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
