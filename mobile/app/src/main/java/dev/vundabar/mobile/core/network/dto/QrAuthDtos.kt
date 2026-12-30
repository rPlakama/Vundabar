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
}

/** Lifecycle state of a QR pairing request. */
@Serializable
enum class QrPairingStatus(val wire: String) {
    @SerialName("pending")
    Pending("pending"),

    @SerialName("approved")
    Approved("approved"),

    @SerialName("redeemed")
    Redeemed("redeemed"),

    @SerialName("expired")
    Expired("expired"),
}

@Serializable
data class QrStartRequest(
    @SerialName("client_kind")
    val clientKind: QrClientKind,
    @SerialName("device_label")
    val deviceLabel: String,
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
    val ttlSecs: Long = 300,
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
    val clientKind: QrClientKind = QrClientKind.Web,
    val status: QrPairingStatus = QrPairingStatus.Pending,
    @SerialName("expires_at")
    val expiresAt: Long = 0,
) {
    val clientKindLabel: String
        get() = when (clientKind) {
            QrClientKind.Web -> "Web"
            QrClientKind.Native -> "Mobile"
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
    val urlPreference: ServerUrlPreference,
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

/** Direct LAN/Tailscale handoff payload pushed from a signed-in device to a URL-less TV/phone. */
@Serializable
data class DirectHandoffPayload(
    val token: String,
    val account: AccountDto? = null,
    @SerialName("api_key")
    val apiKey: String,
    val scopes: List<String> = emptyList(),
    @SerialName("main_url")
    val mainUrl: String,
    @SerialName("secondary_url")
    val secondaryUrl: String? = null,
    @SerialName("url_preference")
    val urlPreference: ServerUrlPreference,
    @SerialName("server_instance_id")
    val serverInstanceId: String? = null,
) {
    override fun toString(): String =
        "DirectHandoffPayload(token=[redacted], account=${account?.username}, apiKey=[redacted], scopes=${scopes.size}, mainUrl=$mainUrl, hasSecondary=${!secondaryUrl.isNullOrBlank()}, urlPreference=$urlPreference)"
}
