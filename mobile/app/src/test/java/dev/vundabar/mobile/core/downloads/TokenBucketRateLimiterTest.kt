package dev.vundabar.mobile.core.downloads

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TokenBucketRateLimiterTest {

    @Test
    fun unlimitedNeverSleeps() = runBlocking {
        var sleptMs = 0L
        val limiter = TokenBucketRateLimiter(
            bytesPerSecond = 0L,
            clockNanos = { 0L },
            sleeper = { sleptMs += it },
        )
        repeat(10) { limiter.acquire(64 * 1024) }
        assertEquals(0L, sleptMs)
    }

    @Test
    fun throttlesWhenTokensExhaustedAndRespectsLiveUpdate() = runBlocking {
        var nowNs = 0L
        var totalSleptMs = 0L
        val limiter = TokenBucketRateLimiter(
            bytesPerSecond = 100_000L, // 100 KB/s
            clockNanos = { nowNs },
            sleeper = { ms ->
                totalSleptMs += ms
                nowNs += ms * 1_000_000L
            },
        )
        // First chunk drains initial burst (0 -> allowed after refill).
        limiter.acquire(64_000)
        // Second chunk must wait to refill ~640ms.
        limiter.acquire(64_000)
        assertTrue("expected throttling sleep > 500ms, got $totalSleptMs", totalSleptMs >= 500L)

        // Switching to unlimited stops further sleeping immediately.
        val before = totalSleptMs
        limiter.updateLimit(0L)
        limiter.acquire(128_000)
        assertEquals(before, totalSleptMs)
    }

    @Test
    fun dualLimiterAppliesTighterScopeCap() = runBlocking {
        var nowNs = 0L
        var sleptMs = 0L
        val global = TokenBucketRateLimiter(1_000_000L, { nowNs }) { ms ->
            sleptMs += ms
            nowNs += ms * 1_000_000L
        }
        val scope = TokenBucketRateLimiter(64_000L, { nowNs }) { ms ->
            sleptMs += ms
            nowNs += ms * 1_000_000L
        }
        val dual = DualRateLimiter(global, scope)
        dual.acquire(64_000)
        dual.acquire(64_000)
        assertTrue("expected scope cap sleep >= 900ms, got $sleptMs", sleptMs >= 900L)
    }
}
