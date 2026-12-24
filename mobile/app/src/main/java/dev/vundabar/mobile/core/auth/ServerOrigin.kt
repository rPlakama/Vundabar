package dev.vundabar.mobile.core.auth

import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull

/**
 * Pure helpers for normalizing and resolving the user-configured server origin.
 *
 * The server is self-hosted: users type `192.168.1.10:8097`, `http://box:8097`
 * or a reverse-proxied `https://media.example.com/vundabar`. All requests are
 * pinned to that configured origin; credentials are only ever attached to it.
 */
object ServerOrigin {
    /**
     * Normalize user input to an origin string without a trailing slash.
     * Returns `null` when the value cannot form a valid HTTP(S) base URL.
     * Scheme-less input defaults to `http://` (self-hosted LAN default).
     */
    fun normalize(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        val withScheme = if (trimmed.contains("://")) trimmed else "http://$trimmed"
        val url = withScheme.toHttpUrlOrNull() ?: return null
        if (url.scheme != "http" && url.scheme != "https") return null
        if (url.host.isBlank()) return null
        if (!url.encodedQuery.isNullOrEmpty() || !url.encodedFragment.isNullOrEmpty()) return null
        val path = url.encodedPath.trimEnd('/')
        val host = if (url.host.contains(':')) "[${url.host}]" else url.host
        return buildString {
            append(url.scheme).append("://").append(host)
            if (url.port != HttpUrl.defaultPort(url.scheme)) append(':').append(url.port)
            append(path)
        }
    }

    /** True when [url] targets the same scheme, host, port and path prefix as [baseUrl]. */
    fun isSameOriginPath(baseUrl: String, url: HttpUrl): Boolean {
        val base = baseUrl.toHttpUrlOrNull() ?: return false
        if (url.scheme != base.scheme || url.host != base.host || url.port != base.port) return false
        val prefix = base.encodedPath.trimEnd('/')
        return prefix.isEmpty() || url.encodedPath == prefix || url.encodedPath.startsWith("$prefix/")
    }

    /**
     * Resolve an API path (e.g. `/api/v1/watch/home`) or relative artwork URL
     * against the configured server origin. Absolute URLs are returned as-is
     * only when they already target the configured origin; foreign URLs (e.g.
     * AO3 cover candidates) are returned untouched so credentials never leak.
     */
    fun resolve(baseUrl: String, target: String): String {
        val base = baseUrl.trimEnd('/')
        if (base.isEmpty()) return target
        if (target.startsWith("http://") || target.startsWith("https://")) {
            // Already absolute: keep untouched so foreign hosts never receive
            // credentials (AuthInterceptor only attaches to the configured origin).
            return target
        }
        if (target.startsWith("/")) {
            val prefix = base.toHttpUrlOrNull()?.encodedPath?.trimEnd('/') ?: ""
            if (prefix.isEmpty()) return "$base$target"
            // Target already carries the server path prefix: replace the origin
            // only so `/vb/api/v1/health` is not doubled into `/vb/vb/...`.
            if (target == prefix || target.startsWith("$prefix/")) {
                return base.removeSuffix(prefix) + target
            }
            return "$base$target"
        }
        return "$base/$target"
    }

    /** True when the configured origin uses cleartext HTTP (UI shows a caution). */
    fun isCleartext(baseUrl: String): Boolean = baseUrl.trim().startsWith("http://", ignoreCase = true)
}
