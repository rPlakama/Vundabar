package dev.vundabar.mobile.core.auth

import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.nio.charset.StandardCharsets

/** Parsed QR pairing payload from either a `vundabar-qr://pair?...` URI or a 6-char manual code. */
data class QrPairPayload(
    val serverUrl: String?,
    val pairId: String?,
    val userCode: String,
)

/**
 * Pure Kotlin codec for Vundabar QR Code Quick Connect URIs and pairing codes.
 *
 * Wire format:
 * `vundabar-qr://pair?v=1&server=<url-encoded origin>&id=<pair_id>&code=<user_code>`
 *
 * Free of Android framework imports so it is directly JVM-unit-testable.
 */
object QrPairingCodec {
    const val SCHEME = "vundabar-qr"
    const val HOST = "pair"
    const val VERSION = "1"
    const val CODE_LENGTH = 6

    /**
     * Normalize a user-entered or decoded pairing code by stripping whitespace and
     * hyphens, uppercasing, and validating exact 6-character alphanumeric length.
     */
    fun normalizeCode(raw: String): String? {
        val cleaned = raw
            .filterNot { it.isWhitespace() || it == '-' }
            .uppercase()
        if (cleaned.length != CODE_LENGTH) return null
        if (!cleaned.all { it in 'A'..'Z' || it in '0'..'9' }) return null
        return cleaned
    }

    /** Build a canonical `vundabar-qr://pair?v=1&...` URI. */
    fun buildUri(
        serverUrl: String?,
        pairId: String?,
        userCode: String,
    ): String {
        val code = normalizeCode(userCode) ?: userCode.trim().uppercase()
        val params = mutableListOf("v=$VERSION")
        serverUrl
            ?.takeIf { it.isNotBlank() }
            ?.let { ServerOrigin.normalize(it) ?: it.trim().trimEnd('/') }
            ?.let { params += "server=${encode(it)}" }
        pairId
            ?.trim()
            ?.takeIf { it.isNotEmpty() }
            ?.let { params += "id=${encode(it)}" }
        params += "code=${encode(code)}"
        return "$SCHEME://$HOST?${params.joinToString("&")}"
    }

    /**
     * Parse either a full `vundabar-qr://pair?...` URI or a plain 6-character code.
     * Returns `null` for malformed, unsupported-version, or non-pairing inputs.
     */
    fun parse(raw: String): QrPairPayload? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null

        if (trimmed.startsWith("$SCHEME://", ignoreCase = true)) {
            val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
            if (!SCHEME.equals(uri.scheme, ignoreCase = true)) return null
            if (!HOST.equals(uri.host, ignoreCase = true)) return null
            val path = uri.rawPath.orEmpty()
            if (path.isNotEmpty() && path != "/") return null

            val params = parseQuery(uri.rawQuery.orEmpty())
            val version = params["v"]
            if (version != null && version != VERSION) return null

            val codeRaw = params["code"] ?: return null
            val code = normalizeCode(codeRaw) ?: return null

            val pairId = params["id"]?.trim()?.takeIf { it.isNotEmpty() }
            val serverRaw = params["server"]?.trim()?.takeIf { it.isNotEmpty() }
            val serverUrl = if (serverRaw != null) {
                ServerOrigin.normalize(serverRaw) ?: return null
            } else {
                null
            }

            return QrPairPayload(
                serverUrl = serverUrl,
                pairId = pairId,
                userCode = code,
            )
        }

        // Reject arbitrary URIs such as https://... or other custom schemes.
        if (trimmed.contains("://")) return null

        val code = normalizeCode(trimmed) ?: return null
        return QrPairPayload(
            serverUrl = null,
            pairId = null,
            userCode = code,
        )
    }

    /** Format a 6-character pairing code for human reading (e.g. `"ABCDEF"` -> `"ABC DEF"`). */
    fun formatCodeDisplay(code: String): String {
        val cleaned = code
            .filterNot { it.isWhitespace() || it == '-' }
            .uppercase()
        return if (cleaned.length == CODE_LENGTH) {
            "${cleaned.substring(0, 3)} ${cleaned.substring(3, 6)}"
        } else {
            cleaned
        }
    }

    /**
     * True when [candidateServerUrl] matches either the configured Main URL or
     * Secondary URL of [credentials] after origin normalization.
     */
    fun isSameServerOrigin(candidateServerUrl: String, credentials: ServerCredentials): Boolean {
        val candidate = ServerOrigin.normalize(candidateServerUrl) ?: return false
        val main = ServerOrigin.normalize(credentials.baseUrl)
        val secondary = credentials.secondaryBaseUrl
            ?.takeIf { it.isNotBlank() }
            ?.let { ServerOrigin.normalize(it) }
        return candidate == main || (secondary != null && candidate == secondary)
    }

    private fun parseQuery(rawQuery: String): Map<String, String> {
        if (rawQuery.isEmpty()) return emptyMap()
        val result = LinkedHashMap<String, String>()
        for (pair in rawQuery.split('&')) {
            if (pair.isEmpty()) continue
            val idx = pair.indexOf('=')
            val key = if (idx >= 0) decode(pair.substring(0, idx)) else decode(pair)
            val value = if (idx >= 0) decode(pair.substring(idx + 1)) else ""
            if (key.isNotEmpty()) {
                result[key] = value
            }
        }
        return result
    }

    private fun encode(value: String): String =
        URLEncoder.encode(value, StandardCharsets.UTF_8.name())

    private fun decode(value: String): String =
        runCatching { URLDecoder.decode(value, StandardCharsets.UTF_8.name()) }.getOrDefault(value)
}
