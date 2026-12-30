package dev.vundabar.mobile.core.auth

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** How the Android client authenticates to the Vundabar server. */
@Serializable
enum class AuthMode {
    /** Browser-style cookie session (`vundabar_session`) + double-submit CSRF header. */
    @SerialName("cookie")
    Cookie,

    /** Scoped API key sent as `Authorization: Bearer vnd_...` (no CSRF required). */
    @SerialName("api_key")
    ApiKey,
}

/** Which endpoint URL to try first when both Main and Secondary are configured. */
@Serializable
enum class ServerUrlPreference {
    /** Try Main first; automatically fall back to Secondary if Main does not ping. */
    @SerialName("prefer_main")
    PreferMain,

    /** Try Secondary first; automatically fall back to Main if Secondary does not ping. */
    @SerialName("prefer_secondary")
    PreferSecondary,
}

/** Which configured endpoint slot currently carries live app traffic. */
@Serializable
enum class ActiveServerSlot {
    @SerialName("main")
    Main,

    @SerialName("secondary")
    Secondary,
}

/**
 * Everything the client needs to reach one Vundabar server. Persisted encrypted
 * (Android Keystore AES-256-GCM) by [ServerCredentialsStore].
 *
 * Secrets (`session_token`, `csrf_token`, `api_key`) must never appear in logs,
 * crash reports or `toString()` output; [redacted] and [redactedSummary] are
 * the only safe renderings.
 */
@Serializable
data class ServerCredentials(
    @SerialName("schema_version")
    val schemaVersion: Int = SCHEMA_VERSION,
    @SerialName("base_url")
    val baseUrl: String = "",
    @SerialName("secondary_base_url")
    val secondaryBaseUrl: String? = null,
    @SerialName("url_preference")
    val urlPreference: ServerUrlPreference = ServerUrlPreference.PreferMain,
    @SerialName("active_slot")
    val activeSlot: ActiveServerSlot = ActiveServerSlot.Main,
    @SerialName("server_instance_id")
    val serverInstanceId: String? = null,
    @SerialName("auth_mode")
    val authMode: AuthMode = AuthMode.Cookie,
    @SerialName("session_token")
    val sessionToken: String? = null,
    @SerialName("csrf_token")
    val csrfToken: String? = null,
    @SerialName("api_key")
    val apiKey: String? = null,
    val username: String? = null,
    val role: String? = null,
    @SerialName("account_id")
    val accountId: Long? = null,
    val scopes: List<String> = emptyList(),
) {
    val isConfigured: Boolean
        get() = baseUrl.isNotBlank()

    /** Currently active origin URL (falls back safely to Main [baseUrl]). */
    val activeBaseUrl: String
        get() = if (activeSlot == ActiveServerSlot.Secondary && !secondaryBaseUrl.isNullOrBlank()) {
            secondaryBaseUrl
        } else {
            baseUrl
        }

    val hasSecondary: Boolean
        get() = !secondaryBaseUrl.isNullOrBlank()

    val hasCredential: Boolean
        get() = when (authMode) {
            AuthMode.Cookie -> !sessionToken.isNullOrBlank()
            AuthMode.ApiKey -> !apiKey.isNullOrBlank()
        }

    /** Copy with every secret replaced by the literal `[redacted]` marker. */
    fun redacted(): ServerCredentials = copy(
        sessionToken = sessionToken?.let { REDACTED },
        csrfToken = csrfToken?.let { REDACTED },
        apiKey = apiKey?.let { REDACTED },
    )

    /** Log-safe one-line summary: never includes secret material. */
    fun redactedSummary(): String = buildString {
        append("baseUrl=").append(baseUrl)
        append(", secondary=").append(secondaryBaseUrl ?: "-")
        append(", pref=").append(urlPreference.name)
        append(", activeSlot=").append(activeSlot.name)
        append(", mode=").append(if (authMode == AuthMode.ApiKey) "api_key" else "cookie")
        append(", session=").append(if (sessionToken.isNullOrBlank()) "-" else REDACTED)
        append(", csrf=").append(if (csrfToken.isNullOrBlank()) "-" else REDACTED)
        append(", apiKey=").append(if (apiKey.isNullOrBlank()) "-" else REDACTED)
        append(", user=").append(username ?: "-")
        append(", role=").append(role ?: "-")
        append(", scopes=").append(scopes.size)
    }

    override fun toString(): String = "ServerCredentials(${redactedSummary()})"

    companion object {
        const val SCHEMA_VERSION: Int = 1
        const val REDACTED: String = "[redacted]"
    }
}

/**
 * Pure JSON codec for [ServerCredentials]. Kept free of Android imports so the
 * serialization contract is JVM-unit-testable. Encoding is explicit (nulls and
 * defaults included) so the encrypted blob is self-describing; decoding is
 * tolerant of unknown future fields.
 */
object CredentialCodec {
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        explicitNulls = true
    }

    fun encode(credentials: ServerCredentials): String = json.encodeToString(ServerCredentials.serializer(), credentials)

    fun decode(raw: String?): ServerCredentials? {
        if (raw.isNullOrBlank()) return null
        return runCatching { json.decodeFromString(ServerCredentials.serializer(), raw) }.getOrNull()
    }

    /** Log-safe rendering of a raw credential blob (never throws, never leaks). */
    fun redactRaw(raw: String?): String {
        val parsed = decode(raw) ?: return if (raw.isNullOrBlank()) "<empty>" else "<unreadable credentials>"
        return parsed.redactedSummary()
    }
}
