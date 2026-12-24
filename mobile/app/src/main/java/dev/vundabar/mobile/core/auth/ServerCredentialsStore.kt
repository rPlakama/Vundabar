package dev.vundabar.mobile.core.auth

import android.content.Context
import android.content.SharedPreferences
import android.util.Base64
import android.util.Log
import dagger.hilt.android.qualifiers.ApplicationContext
import java.security.GeneralSecurityException
import javax.inject.Inject
import javax.inject.Singleton
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Encrypted single-server credential store.
 *
 * The credential JSON blob is encrypted with [CredentialCipher] (Android
 * Keystore AES-256-GCM) and written to private SharedPreferences. The store
 * caches the decoded snapshot in memory as a [StateFlow] so interceptors and
 * ViewModels read it synchronously without blocking the main thread.
 *
 * Only the configured origin ever receives the credential headers; see
 * `AuthInterceptor`. Secrets are never logged: [ServerCredentials.toString]
 * and [CredentialCodec.redactRaw] emit `[redacted]`.
 */
@Singleton
class ServerCredentialsStore @Inject constructor(
    @ApplicationContext context: Context,
    private val cipher: AndroidKeystoreCipher,
) {
    private val prefs: SharedPreferences =
        context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    private val lock = Any()
    private val _state = MutableStateFlow(load())
    val state: StateFlow<ServerCredentials?> = _state.asStateFlow()

    /** Current snapshot (thread-safe, fast path for OkHttp interceptors). */
    fun current(): ServerCredentials? = _state.value

    fun isConfigured(): Boolean = _state.value?.isConfigured == true

    fun save(credentials: ServerCredentials) {
        val normalized = credentials.copy(
            baseUrl = ServerOrigin.normalize(credentials.baseUrl) ?: credentials.baseUrl.trim().trimEnd('/'),
        )
        synchronized(lock) {
            write(normalized)
            _state.value = normalized
        }
    }

    /** Update fields on the current snapshot (no-op when nothing is configured). */
    fun update(transform: (ServerCredentials) -> ServerCredentials): ServerCredentials? {
        synchronized(lock) {
            val current = _state.value ?: return null
            val next = transform(current)
            if (next != current) {
                write(next)
                _state.value = next
            }
            return next
        }
    }

    /** Persist session + CSRF tokens captured from `Set-Cookie` headers. */
    fun updateTokens(sessionToken: String?, csrfToken: String?) {
        val current = _state.value ?: return
        val next = current.copy(
            sessionToken = sessionToken?.takeIf { it.isNotBlank() } ?: current.sessionToken,
            csrfToken = csrfToken?.takeIf { it.isNotBlank() } ?: current.csrfToken,
            authMode = if (!sessionToken.isNullOrBlank()) AuthMode.Cookie else current.authMode,
        )
        if (next == current) return
        synchronized(lock) {
            write(next)
            _state.value = next
        }
    }

    /** Switch to Bearer API-key auth and drop the cookie session. */
    fun useApiKey(apiKey: String): ServerCredentials? {
        val key = apiKey.trim()
        if (key.isEmpty()) return null
        return update {
            it.copy(
                authMode = AuthMode.ApiKey,
                apiKey = key,
                sessionToken = null,
                csrfToken = null,
            )
        }
    }

    /** Clear tokens but keep the server origin (e.g. after sign-out). */
    fun clearTokens() {
        update {
            it.copy(
                authMode = AuthMode.Cookie,
                sessionToken = null,
                csrfToken = null,
                apiKey = null,
                username = null,
                role = null,
                accountId = null,
                scopes = emptyList(),
            )
        }
    }

    /** Forget the server entirely (reconnect flow). */
    fun clear() {
        synchronized(lock) {
            prefs.edit().remove(KEY_BLOB).apply()
            _state.value = null
        }
    }

    /** True when a stored blob exists but cannot be decrypted (key invalidated). */
    fun hadUnreadableBlob(): Boolean = _unreadable

    private var _unreadable: Boolean = false

    private fun load(): ServerCredentials? {
        val encoded = prefs.getString(KEY_BLOB, null) ?: return null
        return try {
            val ciphertext = Base64.decode(encoded, Base64.NO_WRAP)
            val plaintext = cipher.decrypt(ciphertext)
            CredentialCodec.decode(String(plaintext, Charsets.UTF_8))
        } catch (e: GeneralSecurityException) {
            // Keystore key invalidated / blob corrupted: discard rather than
            // fall back to anything insecure. Never log the blob itself.
            _unreadable = true
            prefs.edit().remove(KEY_BLOB).apply()
            null
        } catch (e: IllegalArgumentException) {
            _unreadable = true
            prefs.edit().remove(KEY_BLOB).apply()
            null
        } catch (e: RuntimeException) {
            _unreadable = true
            prefs.edit().remove(KEY_BLOB).apply()
            null
        }
    }

    private fun write(credentials: ServerCredentials) {
        try {
            val encoded = CredentialCodec.encode(credentials)
            val ciphertext = cipher.encrypt(encoded.toByteArray(Charsets.UTF_8))
            val blob = Base64.encodeToString(ciphertext, Base64.NO_WRAP)
            prefs.edit().putString(KEY_BLOB, blob).apply()
        } catch (e: GeneralSecurityException) {
            // Do not crash the app if the Keystore is temporarily unavailable;
            // keep the in-memory snapshot and surface a log-safe warning.
            Log.w(TAG, "could not persist encrypted credentials: ${e.javaClass.simpleName}")
        }
    }

    private companion object {
        const val TAG = "VundabarCredentials"
        const val PREFS_NAME = "vundabar_credentials"
        const val KEY_BLOB = "credentials_v1"
    }
}
