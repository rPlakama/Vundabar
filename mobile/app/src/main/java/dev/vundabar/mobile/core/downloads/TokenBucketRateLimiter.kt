package dev.vundabar.mobile.core.downloads

import kotlin.math.ceil
import kotlin.math.max
import kotlinx.coroutines.delay

/**
 * Thread-safe, coroutine-friendly token-bucket bandwidth limiter.
 *
 * A limit of `0` disables throttling (unlimited). Limits can be changed live
 * while transfers are running via [updateLimit].
 */
class TokenBucketRateLimiter(
    bytesPerSecond: Long = 0L,
    private val clockNanos: () -> Long = System::nanoTime,
    private val sleeper: suspend (Long) -> Unit = { ms -> delay(ms) },
) {
    private val lock = Any()
    @Volatile
    private var rateBytesPerSec: Long = bytesPerSecond.coerceAtLeast(0L)
    private var availableTokens: Double = 0.0
    private var lastRefillNs: Long = clockNanos()

    fun currentLimit(): Long = rateBytesPerSec

    fun updateLimit(newBytesPerSecond: Long) {
        synchronized(lock) {
            val sanitized = newBytesPerSecond.coerceAtLeast(0L)
            if (sanitized == rateBytesPerSec) return
            rateBytesPerSec = sanitized
            lastRefillNs = clockNanos()
            availableTokens = maxBurst(sanitized)
        }
    }

    /** Wait until [byteCount] bytes may be transferred under the active cap. */
    suspend fun acquire(byteCount: Int) {
        if (byteCount <= 0) return
        while (true) {
            val waitMs = synchronized(lock) {
                val rate = rateBytesPerSec
                if (rate <= 0L) return
                val now = clockNanos()
                val elapsedSec = ((now - lastRefillNs).coerceAtLeast(0L)) / 1_000_000_000.0
                lastRefillNs = now
                val burst = max(byteCount.toDouble(), maxBurst(rate))
                availableTokens = (availableTokens + elapsedSec * rate.toDouble()).coerceAtMost(burst)
                if (availableTokens >= byteCount) {
                    availableTokens -= byteCount
                    0L
                } else {
                    val deficit = byteCount - availableTokens
                    ceil((deficit / rate.toDouble()) * 1000.0).toLong().coerceIn(5L, 250L)
                }
            }
            if (waitMs <= 0L) return
            sleeper(waitMs)
        }
    }

    private fun maxBurst(rate: Long): Double = if (rate <= 0L) 0.0 else max(64_000.0, rate * 0.25)
}

/** Applies both the global limiter and the scope-specific nested limiter. */
class DualRateLimiter(
    private val global: TokenBucketRateLimiter,
    private val scope: TokenBucketRateLimiter,
) {
    suspend fun acquire(byteCount: Int) {
        global.acquire(byteCount)
        scope.acquire(byteCount)
    }
}
