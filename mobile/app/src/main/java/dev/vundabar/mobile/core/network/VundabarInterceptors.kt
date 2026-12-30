package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.BuildConfig
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.auth.ServerCredentialsStore
import dev.vundabar.mobile.core.auth.ServerOrigin
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Interceptor
import okhttp3.Request
import okhttp3.Response

/** Pure auth-header construction shared by the API client, image loader and SSE stream. */
object AuthHeaders {
    val USER_AGENT: String = "Vundabar-Android/${BuildConfig.VERSION_NAME}"
    const val HEADER_CSRF = "X-CSRF-Token"
    const val COOKIE_SESSION = "vundabar_session"
    const val COOKIE_CSRF = "vundabar_csrf"

    /**
     * Build the single auth header `(name, value)` for direct HTTP/native callers
     * (player, offline downloader). Returns `null` when credentials are missing,
     * unconfigured, or carry a blank token — never emits empty auth headers.
     */
    fun authHeaderPair(credentials: ServerCredentials?): Pair<String, String>? {
        if (credentials == null || !credentials.isConfigured) return null
        return when (credentials.authMode) {
            dev.vundabar.mobile.core.auth.AuthMode.ApiKey ->
                credentials.apiKey?.takeIf { it.isNotBlank() }?.let { "Authorization" to "Bearer $it" }
            dev.vundabar.mobile.core.auth.AuthMode.Cookie ->
                credentials.sessionToken?.takeIf { it.isNotBlank() }?.let { "Cookie" to "$COOKIE_SESSION=$it" }
        }
    }

    /**
     * Attach credentials to [builder] for a request against the configured origin.
     * Cookie sessions send `Cookie: vundabar_session=...` plus the CSRF header on
     * mutations; API-key mode sends `Authorization: Bearer ...` and never CSRF.
     */
    fun apply(
        builder: Request.Builder,
        credentials: ServerCredentials,
        method: String,
        accept: String? = "application/json",
    ): Request.Builder {
        builder.header("User-Agent", USER_AGENT)
        if (accept != null) builder.header("Accept", accept)
        authHeaderPair(credentials)?.let { (name, value) -> builder.header(name, value) }
        val mutating = method != "GET" && method != "HEAD" && method != "OPTIONS"
        if (credentials.authMode == dev.vundabar.mobile.core.auth.AuthMode.Cookie && mutating) {
            credentials.csrfToken?.takeIf { it.isNotBlank() }?.let { builder.header(HEADER_CSRF, it) }
        }
        return builder
    }
}

/** Cookies captured from `Set-Cookie` response headers. */
data class CapturedCookies(
    val sessionToken: String?,
    val csrfToken: String?,
)

/**
 * Parses `Set-Cookie` headers for the Vundabar session/CSRF cookies. Pure and
 * JVM-unit-testable. Values are never logged.
 */
object CookieCapture {
    fun parse(setCookieHeaders: List<String>): CapturedCookies? {
        if (setCookieHeaders.isEmpty()) return null
        var session: String? = null
        var csrf: String? = null
        for (header in setCookieHeaders) {
            val first = header.substringBefore(';').trim()
            val name = first.substringBefore('=', "").trim()
            val value = first.substringAfter('=', "").trim()
            when (name) {
                AuthHeaders.COOKIE_SESSION -> if (value.isNotEmpty()) session = value
                AuthHeaders.COOKIE_CSRF -> if (value.isNotEmpty()) csrf = value
                else -> Unit
            }
        }
        if (session == null && csrf == null) return null
        return CapturedCookies(sessionToken = session, csrfToken = csrf)
    }
}

/**
 * Rewrites Retrofit's placeholder origin (`http://vundabar.invalid/...`) onto
 * the configured server origin, preserving path prefix and query. Runs as an
 * application interceptor before [AuthInterceptor].
 */
class BaseUrlInterceptor(private val credentials: ServerCredentialsStore) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        val base = credentials.current()?.activeBaseUrl?.toHttpUrlOrNull()
            ?: return chain.proceed(request)
        val target = resolveApiUrl(base, request.url) ?: return chain.proceed(request)
        return chain.proceed(request.newBuilder().url(target).build())
    }

    companion object {
        /** Resolve an API request URL against [base], preserving any base path prefix. */
        fun resolveApiUrl(base: HttpUrl, requestUrl: HttpUrl): HttpUrl? {
            if (base.host == requestUrl.host && base.port == requestUrl.port && base.scheme == requestUrl.scheme) {
                // Already targeting the configured origin.
                return requestUrl
            }
            val prefix = base.encodedPath.trimEnd('/')
            val path = prefix + requestUrl.encodedPath
            return base.newBuilder()
                .encodedPath(path)
                .encodedQuery(requestUrl.encodedQuery)
                .build()
        }
    }
}

/**
 * Attaches session/API-key credentials to same-origin requests only, captures
 * rotated auth cookies from responses, and never logs secret material.
 */
class AuthInterceptor(private val credentials: ServerCredentialsStore) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val original = chain.request()
        val current = credentials.current()
        val sameOrigin = current != null && current.isConfigured && ServerOrigin.isSameOriginPath(current.activeBaseUrl, original.url)
        val request = if (sameOrigin && current != null) {
            AuthHeaders.apply(original.newBuilder(), current, original.method).build()
        } else {
            original.newBuilder()
                .header("User-Agent", AuthHeaders.USER_AGENT)
                .apply { if (original.header("Accept") == null) header("Accept", "application/json") }
                .build()
        }
        val response = chain.proceed(request)
        if (sameOrigin && current != null) {
            CookieCapture.parse(response.headers("Set-Cookie"))?.let { captured ->
                credentials.updateTokens(captured.sessionToken, captured.csrfToken)
            }
        }
        return response
    }
}
