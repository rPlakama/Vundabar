package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.network.dto.ApiErrorEnvelope
import dev.vundabar.mobile.core.network.dto.VundabarJson
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonElement
import retrofit2.HttpException

/**
 * Normalized error for every API failure. The server's typed envelope
 * `{ "error": { "code", "message", "details" } }` is decoded when present;
 * transport failures map to `code = "network"` so the UI can show the calm
 * offline state instead of a raw exception.
 */
class ApiException(
    val code: String,
    override val message: String,
    val status: Int = 0,
    val details: JsonElement? = null,
) : Exception(message) {
    val isUnauthorized: Boolean
        get() = status == 401 || code == "unauthorized" || code == "invalid_credentials" || code == "invalid_csrf"

    val isForbidden: Boolean
        get() = status == 403 || code == "forbidden" || code == "account_disabled"

    val isNotFound: Boolean
        get() = status == 404 || code == "not_found"

    val isConflict: Boolean
        get() = status == 409 || code == "conflict" || code == "setup_completed"

    val isSetupRequired: Boolean
        get() = status == 428 || code == "setup_required"

    val isNetwork: Boolean
        get() = code == "network"

    val isRateLimited: Boolean
        get() = status == 429 || code == "rate_limited"

    /** Short actionable text for inline error states. */
    fun userMessage(): String = when {
        isNetwork -> "Can't reach the server. Check that it's running and that you're on the same network."
        isUnauthorized -> "Your session expired or the credentials are not valid. Reconnect to continue."
        isForbidden -> message.ifBlank { "You don't have access to this library." }
        isNotFound -> message.ifBlank { "Not found." }
        isSetupRequired -> "Finish setting up the server first."
        isRateLimited -> "Too many requests — try again in a moment."
        else -> message.ifBlank { "Request failed ($code)." }
    }

    companion object {
        fun network(cause: Throwable? = null): ApiException = ApiException(
            code = "network",
            message = cause?.message?.takeIf { it.isNotBlank() } ?: "network request failed",
        )

        fun from(throwable: Throwable): ApiException {
            if (throwable is ApiException) return throwable
            if (throwable is HttpException) {
                val status = throwable.code()
                val raw = runCatching { throwable.response()?.errorBody()?.string() }.getOrNull()
                val envelope = raw?.let { body ->
                    runCatching { VundabarJson.decodeFromString(ApiErrorEnvelope.serializer(), body) }.getOrNull()
                }
                val code = envelope?.error?.code ?: defaultCodeFor(status)
                val message = envelope?.error?.message?.takeIf { it.isNotBlank() } ?: defaultMessageFor(status)
                return ApiException(code = code, message = message, status = status, details = envelope?.error?.details)
            }
            if (throwable is IOException) return network(throwable)
            if (throwable is SerializationException) {
                return ApiException(code = "invalid_response", message = "The server returned an unexpected response.", status = 0)
            }
            return ApiException(
                code = "internal",
                message = throwable.message?.takeIf { it.isNotBlank() } ?: "Something went wrong.",
                status = 0,
            )
        }

        private fun defaultCodeFor(status: Int): String = when (status) {
            400 -> "bad_request"
            401 -> "unauthorized"
            403 -> "forbidden"
            404 -> "not_found"
            409 -> "conflict"
            413 -> "payload_too_large"
            422 -> "validation_failed"
            428 -> "setup_required"
            429 -> "rate_limited"
            502 -> "upstream_error"
            503 -> "service_unavailable"
            else -> if (status >= 500) "internal" else "bad_request"
        }

        private fun defaultMessageFor(status: Int): String = when (status) {
            401 -> "Authentication required."
            403 -> "You don't have permission to do that."
            404 -> "Not found."
            409 -> "That conflicts with the current server state."
            422 -> "The server rejected the request."
            429 -> "Rate limited — try again shortly."
            502 -> "An upstream provider failed."
            503 -> "The service is temporarily unavailable."
            else -> if (status >= 500) "The server hit an internal error." else "Request failed."
        }
    }
}

/** Result wrapper used by ViewModels for cancellable API calls. */
sealed interface ApiResult<out T> {
    data class Success<T>(val value: T) : ApiResult<T>
    data class Failure(val error: ApiException) : ApiResult<Nothing>
}

/** Run one API call, preserving coroutine cancellation and normalizing errors. */
suspend fun <T> apiCall(block: suspend () -> T): ApiResult<T> = try {
    ApiResult.Success(block())
} catch (e: CancellationException) {
    throw e
} catch (t: Throwable) {
    ApiResult.Failure(ApiException.from(t))
}

/** Run one API call and rethrow a normalized [ApiException]. */
suspend fun <T> apiCallOrThrow(block: suspend () -> T): T = try {
    block()
} catch (e: CancellationException) {
    throw e
} catch (t: Throwable) {
    throw ApiException.from(t)
}
