package dev.vundabar.mobile.core.auth

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * JVM tests for credential serialization, secret redaction, and server-origin
 * normalization (W6-M1). The Android Keystore encryption layer is exercised on
 * device; the codec/redaction contract is pure and covered here.
 */
class CredentialStoreTest {
    private val rawSession = "session-secret-value-abc123"
    private val rawCsrf = "csrf-secret-value-xyz789"
    private val rawApiKey = "vnd_livekey_0123456789abcdef"

    private fun cookieCreds() = ServerCredentials(
        baseUrl = "http://192.168.1.10:8097",
        authMode = AuthMode.Cookie,
        sessionToken = rawSession,
        csrfToken = rawCsrf,
        username = "admin",
        role = "admin",
        accountId = 1L,
        scopes = listOf("read:watch", "read:read", "write:progress"),
    )

    private fun apiKeyCreds() = ServerCredentials(
        baseUrl = "https://media.example.com/vundabar",
        authMode = AuthMode.ApiKey,
        apiKey = rawApiKey,
        username = "reader",
        role = "member",
        accountId = 2L,
        scopes = listOf("read:watch", "read:read"),
    )

    @Test
    fun cookieCredentialsRoundTripThroughJson() {
        val original = cookieCreds()
        val encoded = CredentialCodec.encode(original)
        assertTrue(encoded.contains("\"schema_version\":1"))
        assertTrue(encoded.contains("\"auth_mode\":\"cookie\""))
        val decoded = CredentialCodec.decode(encoded)
        assertNotNull(decoded)
        assertEquals(original, decoded)
    }

    @Test
    fun apiKeyCredentialsRoundTripThroughJson() {
        val original = apiKeyCreds()
        val encoded = CredentialCodec.encode(original)
        assertTrue(encoded.contains("\"auth_mode\":\"api_key\""))
        val decoded = CredentialCodec.decode(encoded)
        assertEquals(original, decoded)
    }

    @Test
    fun decodeToleratesMissingOptionalFieldsAndUnknownFields() {
        val minimal = """{"base_url":"http://box:8097"}"""
        val decoded = CredentialCodec.decode(minimal)
        assertNotNull(decoded)
        assertEquals("http://box:8097", decoded!!.baseUrl)
        assertEquals(AuthMode.Cookie, decoded.authMode)
        assertNull(decoded.sessionToken)
        assertNull(decoded.apiKey)
        assertFalse(decoded.hasCredential)

        val future = """{"base_url":"http://box:8097","auth_mode":"api_key","api_key":"$rawApiKey","future_field":{"x":1}}"""
        val fromFuture = CredentialCodec.decode(future)
        assertNotNull(fromFuture)
        assertTrue(fromFuture!!.hasCredential)
        assertEquals(rawApiKey, fromFuture.apiKey)
    }

    @Test
    fun decodeRejectsGarbageAndBlank() {
        assertNull(CredentialCodec.decode(null))
        assertNull(CredentialCodec.decode(""))
        assertNull(CredentialCodec.decode("   "))
        assertNull(CredentialCodec.decode("not json at all"))
        assertNull(CredentialCodec.decode("{\"base_url\": 42}"))
    }

    @Test
    fun redactedCopyReplacesEverySecret() {
        val redacted = cookieCreds().redacted()
        assertEquals(ServerCredentials.REDACTED, redacted.sessionToken)
        assertEquals(ServerCredentials.REDACTED, redacted.csrfToken)
        assertNull(redacted.apiKey) // unset secret stays unset
        val redactedKey = apiKeyCreds().redacted()
        assertEquals(ServerCredentials.REDACTED, redactedKey.apiKey)
        assertNull(redactedKey.sessionToken)
        // Non-secret metadata is preserved for diagnostics.
        assertEquals("http://192.168.1.10:8097", redacted.baseUrl)
        assertEquals("admin", redacted.username)
        assertEquals("admin", redacted.role)
        assertFalse(redacted.redactedSummary().contains(rawSession))
        assertFalse(redacted.redactedSummary().contains(rawCsrf))
    }

    @Test
    fun toStringNeverLeaksSecrets() {
        val cookie = cookieCreds()
        val cookieText = cookie.toString()
        assertFalse(cookieText.contains(rawSession))
        assertFalse(cookieText.contains(rawCsrf))
        assertTrue(cookieText.contains(ServerCredentials.REDACTED))
        assertTrue(cookieText.contains("http://192.168.1.10:8097"))
        assertTrue(cookieText.contains("mode=cookie"))

        val apiKey = apiKeyCreds()
        val apiText = apiKey.toString()
        assertFalse(apiText.contains(rawApiKey))
        assertTrue(apiText.contains(ServerCredentials.REDACTED))
        assertTrue(apiText.contains("mode=api_key"))
    }

    @Test
    fun redactedSummaryMarksUnsetSecrets() {
        val bare = ServerCredentials(baseUrl = "http://box:8097", authMode = AuthMode.ApiKey)
        val summary = bare.redactedSummary()
        assertTrue(summary.contains("session=-"))
        assertTrue(summary.contains("csrf=-"))
        assertTrue(summary.contains("apiKey=-"))
        assertTrue(summary.contains("user=-"))
    }

    @Test
    fun redactRawNeverLeaksAndNeverThrows() {
        val encoded = CredentialCodec.encode(cookieCreds())
        val safe = CredentialCodec.redactRaw(encoded)
        assertFalse(safe.contains(rawSession))
        assertFalse(safe.contains(rawCsrf))
        assertTrue(safe.contains(ServerCredentials.REDACTED))
        assertEquals("<empty>", CredentialCodec.redactRaw(null))
        assertEquals("<unreadable credentials>", CredentialCodec.redactRaw("{broken"))
        assertFalse(CredentialCodec.redactRaw("{\"session_token\":\"leak\"}").contains("leak"))
    }

    @Test
    fun hasCredentialDependsOnAuthMode() {
        assertFalse(ServerCredentials(baseUrl = "http://box:8097").hasCredential)
        assertTrue(ServerCredentials(baseUrl = "http://box:8097", sessionToken = "tok").hasCredential)
        assertFalse(ServerCredentials(baseUrl = "http://box:8097", authMode = AuthMode.ApiKey).hasCredential)
        assertTrue(ServerCredentials(baseUrl = "http://box:8097", authMode = AuthMode.ApiKey, apiKey = "vnd_x").hasCredential)
        // A session token alone does not authenticate API-key mode.
        assertFalse(
            ServerCredentials(baseUrl = "http://box:8097", authMode = AuthMode.ApiKey, sessionToken = "tok").hasCredential,
        )
        assertFalse(ServerCredentials().isConfigured)
        assertTrue(ServerCredentials(baseUrl = "http://box:8097").isConfigured)
    }

    @Test
    fun authModeWireNamesAreStable() {
        val encodedCookie = CredentialCodec.encode(ServerCredentials(baseUrl = "http://box", authMode = AuthMode.Cookie))
        val encodedKey = CredentialCodec.encode(ServerCredentials(baseUrl = "http://box", authMode = AuthMode.ApiKey))
        assertTrue(encodedCookie.contains("\"auth_mode\":\"cookie\""))
        assertTrue(encodedKey.contains("\"auth_mode\":\"api_key\""))
    }

    // ---- ServerOrigin ------------------------------------------------------

    @Test
    fun normalizeAddsSchemeAndTrimsTrailingSlash() {
        assertEquals("http://192.168.1.10:8097", ServerOrigin.normalize("192.168.1.10:8097"))
        assertEquals("http://192.168.1.10:8097", ServerOrigin.normalize("  http://192.168.1.10:8097/  "))
        assertEquals("http://box", ServerOrigin.normalize("http://box:80/"))
        assertEquals("https://media.example.com", ServerOrigin.normalize("https://media.example.com:443/"))
        assertEquals("https://media.example.com/vundabar", ServerOrigin.normalize("https://media.example.com/vundabar/"))
        assertEquals("http://box:8097/sub/path", ServerOrigin.normalize("http://box:8097/sub/path///"))
        assertEquals("http://[::1]:8097", ServerOrigin.normalize("http://[::1]:8097/"))
    }

    @Test
    fun normalizeRejectsInvalidInput() {
        assertNull(ServerOrigin.normalize(""))
        assertNull(ServerOrigin.normalize("   "))
        assertNull(ServerOrigin.normalize("ftp://box:21"))
        assertNull(ServerOrigin.normalize("http://box:8097?x=1"))
        assertNull(ServerOrigin.normalize("http://box:8097/#frag"))
        assertNull(ServerOrigin.normalize("http://"))
        assertNull(ServerOrigin.normalize("not a url with spaces"))
    }

    @Test
    fun isCleartextDetectsHttpOnly() {
        assertTrue(ServerOrigin.isCleartext("http://box:8097"))
        assertFalse(ServerOrigin.isCleartext("https://box:8097"))
        assertFalse(ServerOrigin.isCleartext(""))
    }

    @Test
    fun resolveApiAndArtworkPathsAgainstOrigin() {
        val base = "http://192.168.1.10:8097"
        assertEquals(
            "http://192.168.1.10:8097/api/v1/watch/artwork/1/poster",
            ServerOrigin.resolve(base, "/api/v1/watch/artwork/1/poster"),
        )
        assertEquals("http://192.168.1.10:8097/api/v1/health", ServerOrigin.resolve("$base/", "/api/v1/health"))
        val prefixed = "https://example.com/vb"
        assertEquals("https://example.com/vb/api/v1/health", ServerOrigin.resolve(prefixed, "/api/v1/health"))
        // Already prefixed path is not doubled.
        assertEquals("https://example.com/vb/api/v1/health", ServerOrigin.resolve(prefixed, "/vb/api/v1/health"))
        // Foreign absolute URLs are never rewritten.
        assertEquals("https://cdn.example/a.png", ServerOrigin.resolve(base, "https://cdn.example/a.png"))
    }

    @Test
    fun sameOriginPathRequiresSchemeHostPortAndPrefix() {
        val base = "https://example.com/vb"
        assertTrue(ServerOrigin.isSameOriginPath(base, okhttp3.HttpUrl.Companion.run { "https://example.com/vb/api/v1/health".toHttpUrl() }))
        assertTrue(ServerOrigin.isSameOriginPath(base, okhttp3.HttpUrl.Companion.run { "https://example.com/vb".toHttpUrl() }))
        assertFalse(ServerOrigin.isSameOriginPath(base, okhttp3.HttpUrl.Companion.run { "https://example.com/vb2/api".toHttpUrl() }))
        assertFalse(ServerOrigin.isSameOriginPath(base, okhttp3.HttpUrl.Companion.run { "https://example.com/api".toHttpUrl() }))
        assertFalse(ServerOrigin.isSameOriginPath(base, okhttp3.HttpUrl.Companion.run { "https://evil.example/vb/api".toHttpUrl() }))
        assertFalse(ServerOrigin.isSameOriginPath(base, okhttp3.HttpUrl.Companion.run { "http://example.com/vb/api".toHttpUrl() }))
        assertFalse(ServerOrigin.isSameOriginPath(base, okhttp3.HttpUrl.Companion.run { "https://example.com:444/vb/api".toHttpUrl() }))
        assertFalse(ServerOrigin.isSameOriginPath("", okhttp3.HttpUrl.Companion.run { "https://example.com/api".toHttpUrl() }))
    }

    @Test
    fun secondaryUrlAndActiveBaseUrlStayBackwardsCompatible() {
        val legacyJson = """{"base_url":"http://192.168.1.10:8097","session_token":"$rawSession"}"""
        val legacy = CredentialCodec.decode(legacyJson)!!
        assertNull(legacy.secondaryBaseUrl)
        assertEquals(ServerUrlPreference.PreferMain, legacy.urlPreference)
        assertEquals(ActiveServerSlot.Main, legacy.activeSlot)
        assertEquals("http://192.168.1.10:8097", legacy.activeBaseUrl)
        assertFalse(legacy.hasSecondary)

        val dual = legacy.copy(
            secondaryBaseUrl = "https://media.example.com",
            activeSlot = ActiveServerSlot.Secondary,
            serverInstanceId = "uuid-abc",
        )
        assertTrue(dual.hasSecondary)
        assertEquals("https://media.example.com", dual.activeBaseUrl)
        val roundTripped = CredentialCodec.decode(CredentialCodec.encode(dual))
        assertEquals(dual, roundTripped)
        assertFalse(dual.toString().contains(rawSession))
        assertTrue(dual.toString().contains("secondary=https://media.example.com"))
    }
}
