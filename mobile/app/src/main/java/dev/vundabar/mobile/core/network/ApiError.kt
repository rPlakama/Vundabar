package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.network.dto.ApiErrorEnvelope
import dev.vundabar.mobile.core.network.dto.VundabarJson
import java.io.IOException
import java.lang.reflect.ParameterizedType
import java.lang.reflect.Type
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import javax.net.ssl.SSLException
import kotlinx.coroutines.CancellationException
import kotlinx.serialization.SerializationException
import kotlinx.serialization.json.JsonElement
import okhttp3.Request
import okio.Timeout
import retrofit2.Call
import retrofit2.CallAdapter
import retrofit2.Callback
import retrofit2.HttpException
import retrofit2.Response
import retrofit2.Retrofit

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
    private val displayMessage: String? = null,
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
        isNetwork -> displayMessage ?: "Can't reach the server. Check that it's running and that you're on the same network."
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
            displayMessage = when (cause) {
                is UnknownHostException -> "Can't reach the server — host not found. Check the address and DNS record."
                is SSLException -> "Can't reach the server — secure connection (TLS) failed. Check the HTTPS certificate."
                is SocketTimeoutException -> "Can't reach the server — connection timed out. Check that it's running and reachable."
                else -> null
            },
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
                return ApiException(
                    code = "invalid_response",
                    message = "The server returned an unexpected response (not JSON). Check the URL and any proxy or access page.",
                    status = 0,
                )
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
            in 520..530 -> "upstream_error"
            else -> if (status >= 500) "internal" else "bad_request"
        }

        private fun defaultMessageFor(status: Int): String = when (status) {
            401 -> "Authentication required."
            403 -> "You don't have permission to do that."
            404 -> "Not found."
            409 -> "That conflicts with the current server state."
            422 -> "The server rejected the request."
            429 -> "Rate limited — try again shortly."
            502 -> "Bad gateway (502) — the proxy couldn't reach the server."
            503 -> "The service is temporarily unavailable."
            in 520..530 -> "The tunnel or origin server couldn't be reached ($status)."
            else -> if (status >= 500) "The server hit an internal error." else "Request failed."
        }
    }
}

/**
 * Retrofit [CallAdapter.Factory] that normalizes transport, HTTP, and
 * deserialization failures into [ApiException] at the single network boundary
 * so ViewModels catching [ApiException] never crash on uncaught Retrofit errors.
 */
class ApiExceptionCallAdapterFactory : CallAdapter.Factory() {
    override fun get(
        returnType: Type,
        annotations: Array<out Annotation>,
        retrofit: Retrofit,
    ): CallAdapter<*, *>? {
        if (getRawType(returnType) != Call::class.java || returnType !is ParameterizedType) {
            return null
        }
        val innerType = getParameterUpperBound(0, returnType)
        if (getRawType(innerType) == Response::class.java) {
            return null
        }
        val delegate = retrofit.nextCallAdapter(this, returnType, annotations)
        @Suppress("UNCHECKED_CAST")
        return ApiExceptionCallAdapter(delegate as CallAdapter<Any?, Call<Any?>>)
    }
}

private class ApiExceptionCallAdapter<T>(
    private val delegate: CallAdapter<T, Call<T>>,
) : CallAdapter<T, Call<T>> {
    override fun responseType(): Type = delegate.responseType()
    override fun adapt(call: Call<T>): Call<T> = ApiExceptionCall(delegate.adapt(call))
}

internal class ApiExceptionCall<T>(
    private val delegate: Call<T>,
) : Call<T> {
    override fun enqueue(callback: Callback<T>) {
        delegate.enqueue(object : Callback<T> {
            override fun onResponse(call: Call<T>, response: Response<T>) {
                if (response.isSuccessful) {
                    callback.onResponse(this@ApiExceptionCall, response)
                } else {
                    callback.onFailure(
                        this@ApiExceptionCall,
                        ApiException.from(HttpException(response)),
                    )
                }
            }

            override fun onFailure(call: Call<T>, t: Throwable) {
                val mapped = if (t is CancellationException) t else ApiException.from(t)
                callback.onFailure(this@ApiExceptionCall, mapped)
            }
        })
    }

    override fun execute(): Response<T> = try {
        val response = delegate.execute()
        if (response.isSuccessful) response else throw ApiException.from(HttpException(response))
    } catch (e: CancellationException) {
        throw e
    } catch (t: Throwable) {
        throw ApiException.from(t)
    }

    override fun clone(): Call<T> = ApiExceptionCall(delegate.clone())
    override fun isExecuted(): Boolean = delegate.isExecuted
    override fun cancel() = delegate.cancel()
    override fun isCanceled(): Boolean = delegate.isCanceled
    override fun request(): Request = delegate.request()
    override fun timeout(): Timeout = delegate.timeout()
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
