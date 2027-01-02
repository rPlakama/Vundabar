package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.PendingRoute
import dev.vundabar.mobile.ui.navigation.Routes
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Listen detail route table + the notification entry-intent pending-route hand-off. */
class ListenRoutesAndPendingRouteTest {
    @Test
    fun detailRouteBuildersMatchNavPatterns() {
        assertEquals("listen/library/{libraryId}", ListenRoutes.LIBRARY_PATTERN)
        assertEquals("listen/album/{albumId}", ListenRoutes.ALBUM_PATTERN)
        assertEquals("listen/artist/{artistId}", ListenRoutes.ARTIST_PATTERN)
        assertEquals("listen/track/{trackId}", ListenRoutes.TRACK_PATTERN)

        assertEquals("listen/library/42", ListenRoutes.library(42L))
        assertEquals("listen/album/7", ListenRoutes.album(7L))
        assertEquals("listen/artist/3", ListenRoutes.artist(3L))
        assertEquals("listen/track/9", ListenRoutes.track(9L))

        // `activeDestinationId` matches the Listen Libraries destination by these prefixes.
        for (prefix in listOf("listen/library/", "listen/album/", "listen/artist/", "listen/track/")) {
            assertTrue(
                "pattern $prefix must match the Destinations library prefix",
                listOf(
                    ListenRoutes.LIBRARY_PATTERN,
                    ListenRoutes.ALBUM_PATTERN,
                    ListenRoutes.ARTIST_PATTERN,
                    ListenRoutes.TRACK_PATTERN,
                ).any { it.startsWith(prefix) },
            )
        }
        // Immersive Now Playing is the shell-owned route; the overlay must not shadow it.
        assertEquals("listen/now", Routes.LISTEN_NOW)
    }

    @Test
    fun pendingRouteIgnoresBlankValuesAndConsumesOnce() {
        PendingRoute.consume()
        assertNull(PendingRoute.route.value)

        PendingRoute.request(null)
        assertNull(PendingRoute.route.value)
        PendingRoute.request("   ")
        assertNull(PendingRoute.route.value)

        PendingRoute.request(Routes.LISTEN_NOW)
        assertEquals(Routes.LISTEN_NOW, PendingRoute.route.value)

        PendingRoute.consume()
        assertNull(PendingRoute.route.value)
    }

    @Test
    fun pendingRouteLastRequestWinsAndStaysUntilConsumed() {
        PendingRoute.consume()
        PendingRoute.request("listen/album/2")
        PendingRoute.request(Routes.LISTEN_NOW)
        assertEquals(Routes.LISTEN_NOW, PendingRoute.route.value)
        // Reading the route (shell effect) does not clear it; only consume() does.
        assertEquals(Routes.LISTEN_NOW, PendingRoute.route.value)
        PendingRoute.consume()
        assertNull(PendingRoute.route.value)
    }
}
