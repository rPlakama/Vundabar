package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.ApiException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Like toggle coordinator: success confirmation, in-flight dedupe, error and cancellation handling. */
class ListenLikeControllerTest {
    private fun scope() = CoroutineScope(SupervisorJob() + Dispatchers.Unconfined)

    @Test
    fun successReportsServerConfirmedValue() {
        val scope = scope()
        val submitted = mutableListOf<Pair<Long, Boolean>>()
        val changed = mutableListOf<Pair<Long, Boolean>>()
        val errors = mutableListOf<String>()
        val controller = ListenLikeController(
            scope = scope,
            submit = { id, liked -> submitted += id to liked },
            onChanged = { id, liked -> changed += id to liked },
            onError = { errors += it },
        )
        controller.toggle(trackId = 7L, currentLiked = false)
        assertEquals(listOf(7L to true), submitted)
        assertEquals(listOf(7L to true), changed)
        assertTrue(errors.isEmpty())

        controller.toggle(trackId = 7L, currentLiked = true)
        assertEquals(listOf(7L to true, 7L to false), submitted)
        assertEquals(listOf(7L to true, 7L to false), changed)
        scope.cancel()
    }

    @Test
    fun repeatedTapsWhileRequestIsInFlightAreIgnored() = runBlocking {
        val scope = scope()
        val gate = CompletableDeferred<Unit>()
        var submits = 0
        val changed = mutableListOf<Pair<Long, Boolean>>()
        val controller = ListenLikeController(
            scope = scope,
            submit = { _, _ ->
                submits += 1
                gate.await()
            },
            onChanged = { id, liked -> changed += id to liked },
            onError = { error("unexpected error: $it") },
        )
        controller.toggle(7L, currentLiked = false)
        controller.toggle(7L, currentLiked = false)
        controller.toggle(7L, currentLiked = false)
        assertEquals("in-flight requests are deduped per track", 1, submits)
        assertTrue(changed.isEmpty())

        gate.complete(Unit)
        assertEquals(listOf(7L to true), changed)
        // Once settled the track can be toggled again.
        controller.toggle(7L, currentLiked = true)
        assertEquals(2, submits)
        assertEquals(listOf(7L to true, 7L to false), changed)
        scope.cancel()
    }

    @Test
    fun failureSurfacesApiMessageAndLeavesLocalStateUntouched() {
        val scope = scope()
        val changed = mutableListOf<Pair<Long, Boolean>>()
        val errors = mutableListOf<String>()
        val controller = ListenLikeController(
            scope = scope,
            submit = { _, _ -> throw ApiException(code = "network", message = "offline") },
            onChanged = { id, liked -> changed += id to liked },
            onError = { errors += it },
        )
        controller.toggle(9L, currentLiked = true)
        assertTrue(changed.isEmpty())
        assertEquals(1, errors.size)
        assertTrue(errors.single().contains("Can't reach the server"))

        // The in-flight slot is released after failure, so a retry is allowed.
        controller.toggle(9L, currentLiked = true)
        assertEquals(2, errors.size)
        scope.cancel()
    }

    @Test
    fun unexpectedFailureUsesGenericFallbackMessage() {
        val scope = scope()
        val errors = mutableListOf<String>()
        val controller = ListenLikeController(
            scope = scope,
            submit = { _, _ -> throw IllegalArgumentException("bad payload") },
            onChanged = { _, _ -> error("must not confirm") },
            onError = { errors += it },
        )
        controller.toggle(3L, currentLiked = false)
        assertEquals(listOf("bad payload"), errors)
        scope.cancel()
    }

    @Test
    fun cancellationIsNotReportedAsAnErrorAndReleasesTheTrack() {
        val scope = scope()
        var submits = 0
        val errors = mutableListOf<String>()
        val changed = mutableListOf<Long>()
        var failNext = true
        val controller = ListenLikeController(
            scope = scope,
            submit = { _, _ ->
                submits += 1
                if (failNext) {
                    failNext = false
                    throw CancellationException("cancelled")
                }
            },
            onChanged = { id, _ -> changed += id },
            onError = { errors += it },
        )
        controller.toggle(5L, currentLiked = false)
        assertTrue(errors.isEmpty())
        assertTrue(changed.isEmpty())
        // The in-flight guard was cleared, so a later tap still works.
        controller.toggle(5L, currentLiked = false)
        assertEquals(2, submits)
        assertTrue(errors.isEmpty())
        assertEquals(listOf(5L), changed)
        scope.cancel()
    }

    @Test
    fun invalidTrackIdsAreIgnored() {
        val scope = scope()
        var submits = 0
        val errors = mutableListOf<String>()
        val controller = ListenLikeController(
            scope = scope,
            submit = { _, _ -> submits += 1 },
            onChanged = { _, _ -> error("must not confirm") },
            onError = { errors += it },
        )
        controller.toggle(0L, currentLiked = false)
        controller.toggle(-2L, currentLiked = false)
        assertEquals(0, submits)
        assertTrue(errors.isEmpty())
        assertNull(errors.firstOrNull())
        scope.cancel()
    }
}
