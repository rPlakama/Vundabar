package dev.vundabar.mobile.core.network.dto

import dev.vundabar.mobile.core.auth.ServerUrlPreference
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

/** Client category sent when initiating a QR Quick Connect pairing session. */
@Serializable
enum class QrClientKind(val wire: String) {
    @SerialName("web")
    Web("web"),

    @SerialName("native")
    Native("native"),

    @SerialName("desktop")
    Desktop("desktop"),
}

@Serializable
data class QrStartRequest(
    @SerialName("client_kind")
    val clientKind: QrClientKind = QrClientKind.Native,
    @SerialName("device_label")
    val deviceLabel: String = "Android",
)

@Serializable
data class QrStartResponse(
    @SerialName("pair_id")
    val pairId: String,
    @SerialName("user_code")
    val userCode: String,
    @SerialName("poll_secret")
    val pollSecret: String,
    @SerialName("expires_at")
    val expiresAt: Long = 0,
    @SerialName("ttl_secs")
    val ttlSecs: Long = 180,
) {
    override fun toString(): String =
        "QrStartResponse(pairId=$pairId, userCode=$userCode, pollSecret=[redacted], expiresAt=$expiresAt, ttlSecs=$ttlSecs)"
}

@Serializable
data class QrLookupResponse(
    @SerialName("pair_id")
    val pairId: String,
    @SerialName("user_code")
    val userCode: String,
    @SerialName("device_label")
    val deviceLabel: String = "",
    @SerialName("client_kind")
    val clientKind: String = "web",
    val status: String = "pending",
    @SerialName("expires_at")
    val expiresAt: Long = 0,
) {
    val clientKindLabel: String
        get() = when (clientKind.lowercase()) {
            "web" -> "Web"
            "native", "mobile" -> "Mobile"
            "desktop" -> "Desktop"
            else -> clientKind.replaceFirstChar { it.uppercase() }.ifBlank { "Client" }
        }
}

@Serializable
data class QrApproveRequest(
    @SerialName("pair_id")
    val pairId: String,
    @SerialName("user_code")
    val userCode: String,
    @SerialName("include_admin")
    val includeAdmin: Boolean = false,
    @SerialName("main_url")
    val mainUrl: String? = null,
    @SerialName("secondary_url")
    val secondaryUrl: String? = null,
    @SerialName("url_preference")
    val urlPreference: ServerUrlPreference = ServerUrlPreference.PreferMain,
)

@Serializable
data class QrRedeemRequest(
    @SerialName("pair_id")
    val pairId: String,
    @SerialName("poll_secret")
    val pollSecret: String,
) {
    override fun toString(): String =
        "QrRedeemRequest(pairId=$pairId, pollSecret=[redacted])"
}

@Serializable
data class QrRedeemResponse(
    val status: String = "pending",
    val account: AccountDto? = null,
    @SerialName("api_key")
    val apiKey: String? = null,
    val scopes: List<String> = emptyList(),
    @SerialName("csrf_token")
    val csrfToken: String? = null,
    @SerialName("main_url")
    val mainUrl: String? = null,
    @SerialName("secondary_url")
    val secondaryUrl: String? = null,
    @SerialName("url_preference")
    val urlPreference: ServerUrlPreference? = null,
    @SerialName("server_instance_id")
    val serverInstanceId: String? = null,
) {
    override fun toString(): String =
        "QrRedeemResponse(status=$status, account=${account?.username}, apiKey=${if (apiKey == null) "null" else "[redacted]"}, scopes=${scopes.size}, mainUrl=$mainUrl, hasSecondary=${!secondaryUrl.isNullOrBlank()}, urlPreference=$urlPreference)"
}
