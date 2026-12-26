package dev.vundabar.mobile.ui.shell

import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.ui.navigation.Routes
import org.junit.Assert.assertEquals
import org.junit.Test

class TopNavigationTest {
    @Test
    fun switchFromWatchHomeToReadHomeNavigatesAboveWatchHome() {
        val action = planTopNavigation(
            target = Routes.READ_HOME,
            currentRoute = Routes.WATCH_HOME,
            activeSpace = MediaSpace.Watch,
            hasWatchHome = true,
            hasReadHome = false,
        )
        assertEquals(
            TopNavAction.Navigate(
                target = Routes.READ_HOME,
                popUpTo = Routes.WATCH_HOME,
                inclusive = false,
            ),
            action,
        )
    }

    @Test
    fun switchBackFromReadHomeToWatchHomePopsBackToWatchHome() {
        val action = planTopNavigation(
            target = Routes.WATCH_HOME,
            currentRoute = Routes.READ_HOME,
            activeSpace = MediaSpace.Read,
            hasWatchHome = true,
            hasReadHome = true,
        )
        assertEquals(TopNavAction.PopTo(Routes.WATCH_HOME), action)
    }

    @Test
    fun switchBackFromReadToDeepWatchRouteNavigatesAboveWatchHome() {
        val target = Routes.watchLibrary(7L)
        val action = planTopNavigation(
            target = target,
            currentRoute = Routes.READ_HOME,
            activeSpace = MediaSpace.Read,
            hasWatchHome = true,
            hasReadHome = true,
        )
        assertEquals(
            TopNavAction.Navigate(
                target = target,
                popUpTo = Routes.WATCH_HOME,
                inclusive = false,
            ),
            action,
        )
    }

    @Test
    fun tapReadHomeFromReadSubrouteWithoutReadHomeOnStackReplacesAboveWatchHome() {
        val action = planTopNavigation(
            target = Routes.READ_HOME,
            currentRoute = Routes.READ_LIBRARIES,
            activeSpace = MediaSpace.Read,
            hasWatchHome = true,
            hasReadHome = false,
        )
        assertEquals(
            TopNavAction.Navigate(
                target = Routes.READ_HOME,
                popUpTo = Routes.WATCH_HOME,
                inclusive = false,
            ),
            action,
        )
    }

    @Test
    fun tapReadHomeFromReadSubrouteWithReadHomeOnStackPopsToReadHome() {
        val action = planTopNavigation(
            target = Routes.READ_HOME,
            currentRoute = Routes.READ_LIBRARIES,
            activeSpace = MediaSpace.Read,
            hasWatchHome = true,
            hasReadHome = true,
        )
        assertEquals(TopNavAction.PopTo(Routes.READ_HOME), action)
    }

    @Test
    fun tapCurrentDestinationIsNoOp() {
        val action = planTopNavigation(
            target = Routes.WATCH_HOME,
            currentRoute = Routes.WATCH_HOME,
            activeSpace = MediaSpace.Watch,
            hasWatchHome = true,
            hasReadHome = false,
        )
        assertEquals(TopNavAction.NoOp, action)
    }
}
