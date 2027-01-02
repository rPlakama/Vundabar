package dev.vundabar.mobile.ui.shell

import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.PermanentDrawerSheet
import androidx.compose.material3.PermanentNavigationDrawer
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.network.ActiveScan
import dev.vundabar.mobile.core.network.dto.BrandingDto
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.PendingRoute
import dev.vundabar.mobile.feature.connect.ConnectScreen
import dev.vundabar.mobile.feature.listen.ui.ListenMiniPlayer
import dev.vundabar.mobile.feature.listen.ui.ListenPlayerViewModel
import dev.vundabar.mobile.ui.components.LocalServerBaseUrl
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.navigation.Routes
import dev.vundabar.mobile.ui.navigation.activeDestinationId
import dev.vundabar.mobile.ui.navigation.extendedDestinations
import dev.vundabar.mobile.ui.navigation.primaryDestinations
import dev.vundabar.mobile.ui.navigation.spaceForRoute
import dev.vundabar.mobile.ui.theme.AppearancePrefs
import dev.vundabar.mobile.ui.theme.ProvideAppLocale
import dev.vundabar.mobile.ui.theme.VundabarTheme
import kotlinx.coroutines.launch

/** Adaptive M3 shell: credential gate, bottom bar / rail / drawer chrome and route memory. */
@Composable
fun VundabarRoot() {
    val app: AppViewModel = hiltViewModel()
    val credentials by app.credentialsState.collectAsStateWithLifecycle()
    val appearance by app.appearance.state.collectAsStateWithLifecycle()
    val branding by app.branding.collectAsStateWithLifecycle()
    val online by app.online.collectAsStateWithLifecycle()
    val pending by app.pendingCount.collectAsStateWithLifecycle()
    val scan by app.activeScan.collectAsStateWithLifecycle()

    ProvideAppLocale(language = appearance.language) {
        VundabarTheme(appearance = appearance, brandAccentHex = branding.accent) {
            val active = credentials
            if (active == null || !active.isConfigured || !active.hasCredential) {
                ConnectScreen()
            } else {
                CompositionLocalProvider(LocalServerBaseUrl provides active.activeBaseUrl) {
                    MainShell(
                        app = app,
                        credentials = active,
                        appearance = appearance,
                        branding = branding,
                        online = online,
                        pendingCount = pending,
                        scan = scan,
                    )
                }
            }
        }
    }
}

private fun isImmersiveRoute(route: String): Boolean =
    route.startsWith("watch/play/") ||
        route.startsWith("read/open/") ||
        route == Routes.LISTEN_NOW ||
        route == Routes.SETTINGS

private fun mediaSpaceFromWire(wire: String): MediaSpace =
    MediaSpace.entries.firstOrNull { it.wire == wire } ?: MediaSpace.Watch

@Composable
private fun MainShell(
    app: AppViewModel,
    credentials: ServerCredentials,
    appearance: AppearancePrefs,
    branding: BrandingDto,
    online: Boolean,
    pendingCount: Int,
    scan: ActiveScan?,
) {
    val navController = rememberNavController()
    val backStack by navController.currentBackStackEntryAsState()
    val route = backStack?.destination?.route ?: Routes.WATCH_HOME
    val immersive = isImmersiveRoute(route)
    val listenPlayer: ListenPlayerViewModel = hiltViewModel()
    val pendingRoute by PendingRoute.route.collectAsStateWithLifecycle()

    val lastWatchRouteState = rememberSaveable { mutableStateOf(Routes.WATCH_HOME) }
    val lastReadRouteState = rememberSaveable { mutableStateOf(Routes.READ_HOME) }
    val lastListenRouteState = rememberSaveable { mutableStateOf(Routes.LISTEN_HOME) }
    val lastSpaceNameState = rememberSaveable { mutableStateOf(MediaSpace.Watch.wire) }

    val activeSpace = spaceForRoute(route) ?: mediaSpaceFromWire(lastSpaceNameState.value)
    val activeDest = activeDestinationId(route, activeSpace)

    // Notification content-intent taps request `listen/now` via PendingRoute.
    // Outside the Listen space, seed Listen Home first so Back lands in Listen
    // instead of Watch; inside Listen, return to whichever screen opened it.
    LaunchedEffect(pendingRoute, backStack) {
        val target = pendingRoute ?: return@LaunchedEffect
        if (backStack == null) return@LaunchedEffect
        val currentDestination = navController.currentBackStackEntry?.destination?.route.orEmpty()
        if (target == Routes.LISTEN_NOW && !currentDestination.startsWith("listen/")) {
            navController.navigate(Routes.LISTEN_HOME) {
                launchSingleTop = true
                popUpTo(Routes.WATCH_HOME) { inclusive = false }
            }
        }
        navController.navigate(target) { launchSingleTop = true }
        PendingRoute.consume()
    }

    LaunchedEffect(route, backStack) {
        val actual = resolvedRoute(backStack) ?: return@LaunchedEffect
        if (isImmersiveRoute(actual)) return@LaunchedEffect
        when (spaceForRoute(actual)) {
            MediaSpace.Watch -> {
                lastWatchRouteState.value = actual
                lastSpaceNameState.value = MediaSpace.Watch.wire
            }
            MediaSpace.Read -> {
                lastReadRouteState.value = actual
                lastSpaceNameState.value = MediaSpace.Read.wire
            }
            MediaSpace.Listen -> {
                lastListenRouteState.value = actual
                lastSpaceNameState.value = MediaSpace.Listen.wire
            }
            null -> Unit
        }
    }

    val navigateTopLambda: (String) -> Unit = { target ->
        val currentEntry = navController.currentBackStackEntry
        val liveRoute = resolvedRoute(currentEntry)
        val fallbackSpace = mediaSpaceFromWire(lastSpaceNameState.value)
        val liveSpace = liveRoute?.let(::spaceForRoute) ?: fallbackSpace
        val action = planTopNavigation(
            target = target,
            currentRoute = liveRoute,
            activeSpace = liveSpace,
            hasWatchHome = hasBackStackRoute(navController, Routes.WATCH_HOME),
            hasReadHome = hasBackStackRoute(navController, Routes.READ_HOME),
            hasListenHome = hasBackStackRoute(navController, Routes.LISTEN_HOME),
        )
        when (action) {
            TopNavAction.NoOp -> Unit
            is TopNavAction.PopTo -> {
                if (!navController.popBackStack(action.route, inclusive = false)) {
                    navController.navigate(target) {
                        popUpTo(Routes.WATCH_HOME) { inclusive = target == Routes.WATCH_HOME }
                        launchSingleTop = true
                    }
                }
            }
            is TopNavAction.Navigate -> {
                navController.navigate(action.target) {
                    popUpTo(action.popUpTo) { inclusive = action.inclusive }
                    launchSingleTop = true
                }
            }
        }
    }
    val currentNavigateTop by rememberUpdatedState(navigateTopLambda)

    val navigateTo: (String) -> Unit = { target ->
        navController.navigate(target) { launchSingleTop = true }
    }
    val openNowPlaying: () -> Unit = { navigateTo(Routes.LISTEN_NOW) }
    // Collects playback state inside the compact bar (zero height when idle), so
    // 250 ms position updates never recompose the Scaffold / NavHost / top bar.
    val listenMiniPlayer: @Composable (Boolean) -> Unit = { applyNavigationBarInset ->
        ListenMiniPlayer(
            player = listenPlayer,
            onOpen = openNowPlaying,
            applyNavigationBarInset = applyNavigationBarInset,
        )
    }

    val onSpaceSelectedLambda: (MediaSpace) -> Unit = { space ->
        val liveRoute = resolvedRoute(navController.currentBackStackEntry)
        val fallbackSpace = mediaSpaceFromWire(lastSpaceNameState.value)
        val target = planSpaceSwitch(
            requestedSpace = space,
            liveRoute = liveRoute,
            fallbackSpace = fallbackSpace,
            lastWatchRoute = lastWatchRouteState.value,
            lastReadRoute = lastReadRouteState.value,
            lastListenRoute = lastListenRouteState.value,
        )
        if (target != null) {
            currentNavigateTop(target)
        }
    }
    val currentOnSpaceSelected by rememberUpdatedState(onSpaceSelectedLambda)

    val username = credentials.username ?: "Account"
    val onOpenAo3 = { currentNavigateTop(Routes.READ_AO3) }
    val onOpenTranslations = { currentNavigateTop(Routes.READ_TRANSLATIONS) }
    val onOpenSettings = { navigateTo(Routes.SETTINGS) }
    val onSearch = {
        navigateTo(Routes.search())
    }

    val topBarContent: @Composable (showMenuButton: Boolean, onMenu: () -> Unit) -> Unit =
        { showMenuButton, onMenu ->
            ShellTopBar(
                activeSpace = activeSpace,
                onSpaceSelected = currentOnSpaceSelected,
                online = online,
                pendingCount = pendingCount,
                scan = scan,
                showMenuButton = showMenuButton,
                onMenu = onMenu,
                onSearch = onSearch,
                activeDest = activeDest,
                onOpenAo3 = onOpenAo3,
                onOpenTranslations = onOpenTranslations,
                onSettings = onOpenSettings,
                onSyncNow = { app.syncNow() },
                onSignOut = app::signOut,
                username = username,
            )
        }

    if (immersive) {
        ShellNavHost(navController, app, listenPlayer, Modifier.fillMaxSize())
    } else {
        BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
            val width = maxWidth
            val height = maxHeight
            when {
                width < 600.dp -> {
                    if (height < 480.dp) {
                        val drawerState = rememberDrawerState(DrawerValue.Closed)
                        val scope = rememberCoroutineScope()
                        ModalNavigationDrawer(
                            drawerState = drawerState,
                            drawerContent = {
                                ModalDrawerSheet {
                                    DrawerContent(
                                        activeSpace = activeSpace,
                                        activeDest = activeDest,
                                        username = username,
                                        online = online,
                                        pendingCount = pendingCount,
                                        onNavigate = { target ->
                                            scope.launch { drawerState.close() }
                                            currentNavigateTop(target)
                                        },
                                        onSettings = {
                                            scope.launch { drawerState.close() }
                                            onOpenSettings()
                                        },
                                        onSignOut = {
                                            scope.launch { drawerState.close() }
                                            app.signOut()
                                        },
                                    )
                                }
                            },
                        ) {
                            Scaffold(
                                topBar = { topBarContent(true) { scope.launch { drawerState.open() } } },
                                bottomBar = { listenMiniPlayer(true) },
                            ) { inner ->
                                ShellNavHost(navController, app, listenPlayer, Modifier.padding(inner))
                            }
                        }
                    } else {
                        Scaffold(
                            topBar = { topBarContent(false) {} },
                            bottomBar = {
                                Column {
                                    listenMiniPlayer(false)
                                    NavigationBar {
                                        primaryDestinations(activeSpace).forEach { dest ->
                                            NavigationBarItem(
                                                selected = activeDest == dest.id,
                                                onClick = { currentNavigateTop(dest.route) },
                                                icon = { Icon(dest.icon, contentDescription = null) },
                                                label = {
                                                    Text(
                                                        text = dest.label,
                                                        style = MaterialTheme.typography.labelSmall,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                    )
                                                },
                                                modifier = Modifier.focusHighlight(RoundedCornerShape(14.dp)),
                                            )
                                        }
                                    }
                                }
                            },
                        ) { inner ->
                            ShellNavHost(navController, app, listenPlayer, Modifier.padding(inner))
                        }
                    }
                }
                width < 1024.dp -> {
                    Row(modifier = Modifier.fillMaxSize()) {
                        NavigationRail(modifier = Modifier.fillMaxHeight()) {
                            Column(
                                modifier = Modifier.verticalScroll(rememberScrollState()),
                                horizontalAlignment = Alignment.CenterHorizontally,
                            ) {
                                (primaryDestinations(activeSpace) + extendedDestinations(activeSpace)).forEach { dest ->
                                    NavigationRailItem(
                                        selected = activeDest == dest.id,
                                        onClick = { currentNavigateTop(dest.route) },
                                        icon = { Icon(dest.icon, contentDescription = null) },
                                        label = {
                                            Text(
                                                text = dest.label,
                                                style = MaterialTheme.typography.labelSmall,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        },
                                        modifier = Modifier.focusHighlight(RoundedCornerShape(14.dp)),
                                    )
                                }
                            }
                        }
                        Scaffold(
                            modifier = Modifier.weight(1f),
                            topBar = { topBarContent(false) {} },
                            bottomBar = { listenMiniPlayer(true) },
                        ) { inner ->
                            ShellNavHost(navController, app, listenPlayer, Modifier.padding(inner))
                        }
                    }
                }
                else -> {
                    PermanentNavigationDrawer(
                        drawerContent = {
                            PermanentDrawerSheet(modifier = Modifier.width(360.dp)) {
                                DrawerContent(
                                    activeSpace = activeSpace,
                                    activeDest = activeDest,
                                    username = username,
                                    online = online,
                                    pendingCount = pendingCount,
                                    onNavigate = { target -> currentNavigateTop(target) },
                                    onSettings = onOpenSettings,
                                    onSignOut = app::signOut,
                                )
                            }
                        },
                    ) {
                        Scaffold(
                            topBar = { topBarContent(false) {} },
                            bottomBar = { listenMiniPlayer(true) },
                        ) { inner ->
                            ShellNavHost(navController, app, listenPlayer, Modifier.padding(inner))
                        }
                    }
                }
            }
        }
    }
}
