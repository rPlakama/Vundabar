package dev.vundabar.mobile.core.network

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import dagger.hilt.android.qualifiers.ApplicationContext
import dev.vundabar.mobile.core.auth.ActiveServerSlot
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import dev.vundabar.mobile.core.auth.ServerUrlPreference
import dev.vundabar.mobile.core.network.dto.AuthMeResponse
import dev.vundabar.mobile.core.network.dto.HealthResponse
import dev.vundabar.mobile.core.network.dto.VundabarJson
import java.io.IOException
import java.util.concurrent.TimeUnit
import javax.inject.Inject
import javax.inject.Singleton
import javax.net.ssl.SSLException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

/** Outcome of one unauthenticated `GET /api/v1/health` probe. */
data class EndpointProbeResult(
    val url: String = "",
    val reachable: Boolean = false,
    val latencyMs: Long? = null,
    val instanceId: String? = null,
    val error: String? = null,
)

/** Live health summary for both Main and Secondary server URLs. */
data class EndpointHealthSnapshot(
    val main: EndpointProbeResult = EndpointProbeResult(),
    val secondary: EndpointProbeResult? = null,
    val activeSlot: ActiveServerSlot = ActiveServerSlot.Main,
    val instanceMismatch: Boolean = false,
    val secondaryUnverified: Boolean = false,
    val lastCheckedAtMs: Long = 0L,
)

/** Result of strictly validating a Secondary URL before saving it. */
sealed interface SecondaryVerifyResult {
    data class Verified(val probe: EndpointProbeResult) : SecondaryVerifyResult
    data class Unreachable(val probe: EndpointProbeResult) : SecondaryVerifyResult
    data class DifferentServer(val message: String) : SecondaryVerifyResult
    data class AuthMismatch(val message: String) : SecondaryVerifyResult
}

/**
 * Pure slot-selection logic, kept free of Android APIs for JVM unit testing.
 *
 * `secondaryEligible` MUST be `true` only when the Secondary endpoint passed
 * both reachability AND strict `instance_id` verification against Main.
 */
object EndpointSelectionPolicy {
    fun resolveSlot(
        preference: ServerUrlPreference,
        hasSecondary: Boolean,
        mainOk: Boolean,
        secondaryEligible: Boolean,
        current: ActiveServerSlot,
    ): ActiveServerSlot = when (preference) {
        ServerUrlPreference.PreferMain -> when {
            mainOk -> ActiveServerSlot.Main
            hasSecondary && secondaryEligible -> ActiveServerSlot.Secondary
            else -> current
        }
        ServerUrlPreference.PreferSecondary -> when {
            hasSecondary && secondaryEligible -> ActiveServerSlot.Secondary
            mainOk -> ActiveServerSlot.Main
            else -> current
        }
    }

    fun isSecondaryInstanceEligible(
        mainInstanceId: String?,
        secondaryInstanceId: String?,
    ): Boolean {
        if (mainInstanceId.isNullOrBlank()) {
            // Main did not advertise an instance_id (e.g. external bridge): allow only
            // when Secondary also does not claim a conflicting instance_id.
            return secondaryInstanceId.isNullOrBlank()
        }
        return secondaryInstanceId == mainInstanceId
    }
}

/**
 * Probes Main and Secondary URLs with a dedicated short-timeout OkHttp client
 * (no `BaseUrlInterceptor` / `AuthInterceptor` so credentials are never leaked
 * to an unverified origin) and switches [ServerCredentialsStore.setActiveSlot]
 * seamlessly on outage, recovery, or network transitions.
 */
@Singleton
class ServerEndpointSelector @Inject constructor(
    @ApplicationContext private val context: Context,
    private val credentials: ServerCredentialsStore,
) {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val mutex = Mutex()
    private var networkCallbackRegistered = false
    private var debounceJob: Job? = null

    private val probeClient: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(PROBE_CONNECT_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            .readTimeout(PROBE_READ_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            .callTimeout(PROBE_CALL_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            .retryOnConnectionFailure(false)
            .followRedirects(false)
            .build()
    }

    private val _health = MutableStateFlow(EndpointHealthSnapshot())
    val health: StateFlow<EndpointHealthSnapshot> = _health.asStateFlow()

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = scheduleNetworkReprobe()
        override fun onLost(network: Network) = scheduleNetworkReprobe()
        override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) = scheduleNetworkReprobe()
    }

    fun startNetworkMonitoring() {
        if (networkCallbackRegistered) return
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
        runCatching {
            cm.registerDefaultNetworkCallback(networkCallback)
            networkCallbackRegistered = true
        }
    }

    fun stopNetworkMonitoring() {
        if (!networkCallbackRegistered) return
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
        runCatching { cm.unregisterNetworkCallback(networkCallback) }
        networkCallbackRegistered = false
        debounceJob?.cancel()
        debounceJob = null
    }

    private fun scheduleNetworkReprobe() {
        debounceJob?.cancel()
        debounceJob = scope.launch {
            delay(NETWORK_DEBOUNCE_MS)
            if (credentials.current()?.isConfigured == true) {
                evaluateAndApply()
            }
        }
    }

    /** Probe one URL's unauthenticated `/api/v1/health` endpoint. */
    suspend fun probe(baseUrl: String): EndpointProbeResult = withContext(Dispatchers.IO) {
        val normalized = ServerOrigin.normalize(baseUrl)
            ?: return@withContext EndpointProbeResult(url = baseUrl, reachable = false, error = "Invalid server URL.")
        val url = ServerOrigin.resolve(normalized, "/api/v1/health")
        val request = Request.Builder()
            .url(url)
            .header("Accept", "application/json")
            .header("User-Agent", AuthHeaders.USER_AGENT)
            .build()
        val startNs = System.nanoTime()
        try {
            probeClient.newCall(request).execute().use { response ->
                val rttMs = ((System.nanoTime() - startNs) / 1_000_000L).coerceAtLeast(1L)
                if (!response.isSuccessful) {
                    return@withContext EndpointProbeResult(
                        url = normalized,
                        reachable = false,
                        latencyMs = rttMs,
                        error = "Health check returned HTTP ${response.code}.",
                    )
                }
                val raw = response.body?.string().orEmpty()
                val parsed = runCatching { VundabarJson.decodeFromString(HealthResponse.serializer(), raw) }.getOrNull()
                if (parsed == null || parsed.status != "ok") {
                    return@withContext EndpointProbeResult(
                        url = normalized,
                        reachable = false,
                        latencyMs = rttMs,
                        error = "URL did not return a valid Vundabar health response.",
                    )
                }
                EndpointProbeResult(
                    url = normalized,
                    reachable = true,
                    latencyMs = rttMs,
                    instanceId = parsed.instanceId?.trim()?.takeIf { it.isNotEmpty() },
                )
            }
        } catch (_: SSLException) {
            EndpointProbeResult(
                url = normalized,
                reachable = false,
                error = "TLS certificate not trusted — use a trusted certificate or HTTP over Tailscale/WireGuard.",
            )
        } catch (e: IOException) {
            EndpointProbeResult(
                url = normalized,
                reachable = false,
                error = e.message?.takeIf { it.isNotBlank() } ?: "Could not reach server.",
            )
        }
    }

    /**
     * Strictly verify a candidate Secondary URL before saving it:
     * 1. Ping `/api/v1/health` unauthenticated.
     * 2. Require matching `instance_id` against Main (hard error if missing/different).
     * 3. Only *after* `instance_id` matches, confirm existing session/API key via
     *    `/api/v1/auth/me` so credentials can never leak to another server.
     */
    suspend fun verifySecondaryCandidate(
        mainInstanceId: String?,
        secondaryUrl: String,
        currentCreds: ServerCredentials,
    ): SecondaryVerifyResult = withContext(Dispatchers.IO) {
        val secProbe = probe(secondaryUrl)
        if (!secProbe.reachable) {
            return@withContext SecondaryVerifyResult.Unreachable(secProbe)
        }
        if (!EndpointSelectionPolicy.isSecondaryInstanceEligible(mainInstanceId, secProbe.instanceId)) {
            val detail = if (secProbe.instanceId == null) {
                "Secondary URL did not report a server instance_id matching Main."
            } else {
                "Secondary URL points to a different Vundabar server instance."
            }
            return@withContext SecondaryVerifyResult.DifferentServer(detail)
        }
        if (!currentCreds.hasCredential) {
            return@withContext SecondaryVerifyResult.Verified(secProbe)
        }
        val meUrl = ServerOrigin.resolve(secProbe.url, "/api/v1/auth/me")
        val req = AuthHeaders.apply(
            Request.Builder().url(meUrl),
            currentCreds,
            "GET",
        ).build()
        try {
            probeClient.newCall(req).execute().use { resp ->
                if (resp.code == 401 || resp.code == 403) {
                    return@withContext SecondaryVerifyResult.AuthMismatch(
                        "Current account/API key was rejected by Secondary URL (HTTP ${resp.code}).",
                    )
                }
                if (!resp.isSuccessful) {
                    return@withContext SecondaryVerifyResult.AuthMismatch(
                        "Could not verify account on Secondary URL (HTTP ${resp.code}).",
                    )
                }
                val raw = resp.body?.string().orEmpty()
                val me = runCatching { VundabarJson.decodeFromString(AuthMeResponse.serializer(), raw) }.getOrNull()
                    ?: return@withContext SecondaryVerifyResult.AuthMismatch("Invalid /auth/me response from Secondary URL.")
                if (currentCreds.accountId != null && me.account.id != currentCreds.accountId) {
                    return@withContext SecondaryVerifyResult.AuthMismatch(
                        "Secondary URL authenticated a different account than Main.",
                    )
                }
                SecondaryVerifyResult.Verified(secProbe)
            }
        } catch (_: SSLException) {
            SecondaryVerifyResult.Unreachable(
                secProbe.copy(
                    reachable = false,
                    error = "TLS certificate not trusted — use a trusted certificate or HTTP over Tailscale/WireGuard.",
                ),
            )
        } catch (e: IOException) {
            SecondaryVerifyResult.Unreachable(
                secProbe.copy(
                    reachable = false,
                    error = e.message?.takeIf { it.isNotBlank() } ?: "Could not reach Secondary URL.",
                ),
            )
        }
    }

    /**
     * Concurrently probe Main and (if configured) Secondary, apply strict
     * `instance_id` gating, and update the active endpoint slot.
     */
    suspend fun evaluateAndApply(): EndpointHealthSnapshot = mutex.withLock {
        val creds = credentials.current() ?: return@withLock EndpointHealthSnapshot()
        if (!creds.isConfigured) return@withLock EndpointHealthSnapshot()

        val mainUrl = creds.baseUrl
        val secondaryUrl = creds.secondaryBaseUrl?.takeIf { it.isNotBlank() }

        val (mainProbe, secProbe) = coroutineScope {
            val mainDeferred = async { probe(mainUrl) }
            val secDeferred = secondaryUrl?.let { sec -> async { probe(sec) } }
            mainDeferred.await() to secDeferred?.await()
        }

        if (mainProbe.reachable && !mainProbe.instanceId.isNullOrBlank()) {
            credentials.updateServerInstanceId(mainProbe.instanceId)
        }
        val expectedInstanceId = mainProbe.instanceId ?: creds.serverInstanceId

        val instanceMismatch = secProbe != null &&
            secProbe.reachable &&
            !EndpointSelectionPolicy.isSecondaryInstanceEligible(expectedInstanceId, secProbe.instanceId)

        val secondaryEligible = secProbe != null && secProbe.reachable && !instanceMismatch
        val secondaryUnverified = secProbe != null && !secProbe.reachable

        val chosen = EndpointSelectionPolicy.resolveSlot(
            preference = creds.urlPreference,
            hasSecondary = secondaryUrl != null,
            mainOk = mainProbe.reachable,
            secondaryEligible = secondaryEligible,
            current = creds.activeSlot,
        )
        // If Secondary was active but just failed instance_id check, force Main.
        val safeSlot = if (chosen == ActiveServerSlot.Secondary && !secondaryEligible && mainProbe.reachable) {
            ActiveServerSlot.Main
        } else if (chosen == ActiveServerSlot.Secondary && instanceMismatch) {
            ActiveServerSlot.Main
        } else {
            chosen
        }

        credentials.setActiveSlot(safeSlot)

        val snapshot = EndpointHealthSnapshot(
            main = mainProbe,
            secondary = secProbe,
            activeSlot = safeSlot,
            instanceMismatch = instanceMismatch,
            secondaryUnverified = secondaryUnverified,
            lastCheckedAtMs = System.currentTimeMillis(),
        )
        _health.value = snapshot
        snapshot
    }

    /** True when currently running on the non-preferred fallback slot. */
    fun isOnFallbackSlot(): Boolean {
        val creds = credentials.current() ?: return false
        if (!creds.hasSecondary) return false
        return when (creds.urlPreference) {
            ServerUrlPreference.PreferMain -> creds.activeSlot == ActiveServerSlot.Secondary
            ServerUrlPreference.PreferSecondary -> creds.activeSlot == ActiveServerSlot.Main
        }
    }

    companion object {
        const val PROBE_CONNECT_TIMEOUT_MS = 2_500L
        const val PROBE_READ_TIMEOUT_MS = 2_500L
        const val PROBE_CALL_TIMEOUT_MS = 3_500L
        const val NETWORK_DEBOUNCE_MS = 1_000L
    }
}
