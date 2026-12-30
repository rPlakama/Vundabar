package dev.vundabar.mobile.ui.shell

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material3.DrawerValue
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalDrawerSheet
import androidx.compose.material3.ModalNavigationDrawer
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.PermanentDrawerSheet
import androidx.compose.material3.PermanentNavigationDrawer
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.rememberDrawerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.hilt.navigation.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import dev.vundabar.mobile.core.auth.ServerCredentials
import dev.vundabar.mobile.core.network.ActiveScan
import dev.vundabar.mobile.core.network.dto.BrandingDto
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.SearchHit
import dev.vundabar.mobile.feature.ao3.Ao3Screen
import dev.vundabar.mobile.feature.connect.ConnectScreen
import dev.vundabar.mobile.feature.read.ReadDetailScreen
import dev.vundabar.mobile.feature.read.ReadHomeScreen
import dev.vundabar.mobile.feature.read.ReadLibrariesScreen
import dev.vundabar.mobile.feature.read.ReadLibraryScreen
import dev.vundabar.mobile.feature.read.ReadListMode
import dev.vundabar.mobile.feature.read.ReadListsScreen
import dev.vundabar.mobile.feature.read.ReadSeriesScreen
import dev.vundabar.mobile.feature.reader.ReaderHostScreen
import dev.vundabar.mobile.feature.search.SearchScreen
import dev.vundabar.mobile.feature.settings.SettingsScreen
import dev.vundabar.mobile.feature.translations.TranslationsScreen
import dev.vundabar.mobile.feature.watch.WatchDetailScreen
import dev.vundabar.mobile.feature.watch.WatchHomeScreen
import dev.vundabar.mobile.feature.watch.WatchLibrariesScreen
import dev.vundabar.mobile.feature.watch.WatchLibraryScreen
import dev.vundabar.mobile.feature.watch.WatchListMode
import dev.vundabar.mobile.feature.watch.WatchListsScreen
import dev.vundabar.mobile.feature.watch.WatchSeriesScreen
import dev.vundabar.mobile.feature.watch.player.PlayerScreen
import dev.vundabar.mobile.ui.components.LocalServerBaseUrl
import dev.vundabar.mobile.ui.components.StatusChip
import dev.vundabar.mobile.ui.components.focusHighlight
import dev.vundabar.mobile.ui.navigation.NavDest
import dev.vundabar.mobile.ui.navigation.Routes
import dev.vundabar.mobile.ui.navigation.activeDestinationId
import dev.vundabar.mobile.ui.navigation.appRouteFromServerRoute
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
    route.startsWith("watch/play/") || route.startsWith("read/open/") || route == Routes.SETTINGS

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

    val lastWatchRouteState = rememberSaveable { mutableStateOf(Routes.WATCH_HOME) }
    val lastReadRouteState = rememberSaveable { mutableStateOf(Routes.READ_HOME) }
    val lastSpaceNameState = rememberSaveable { mutableStateOf("watch") }

    val activeSpace = when {
        route.startsWith("read/") -> MediaSpace.Read
        route.startsWith("watch/") -> MediaSpace.Watch
        lastSpaceNameState.value == "read" -> MediaSpace.Read
        else -> MediaSpace.Watch
    }
    val activeDest = activeDestinationId(route, activeSpace)

    LaunchedEffect(route, backStack) {
        val actual = resolvedRoute(backStack) ?: return@LaunchedEffect
        if (isImmersiveRoute(actual)) return@LaunchedEffect
        when {
            actual.startsWith("watch/") -> {
                lastWatchRouteState.value = actual
                lastSpaceNameState.value = "watch"
            }
            actual.startsWith("read/") -> {
                lastReadRouteState.value = actual
                lastSpaceNameState.value = "read"
            }
        }
    }

    val navigateTopLambda: (String) -> Unit = { target ->
        val currentEntry = navController.currentBackStackEntry
        val liveRoute = resolvedRoute(currentEntry)
        val fallbackSpace = if (lastSpaceNameState.value == "read") MediaSpace.Read else MediaSpace.Watch
        val liveSpace = liveRoute?.let(::spaceForRoute) ?: fallbackSpace
        val action = planTopNavigation(
            target = target,
            currentRoute = liveRoute,
            activeSpace = liveSpace,
            hasWatchHome = hasBackStackRoute(navController, Routes.WATCH_HOME),
            hasReadHome = hasBackStackRoute(navController, Routes.READ_HOME),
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

    val onSpaceSelectedLambda: (MediaSpace) -> Unit = { space ->
        val liveRoute = resolvedRoute(navController.currentBackStackEntry)
        val fallbackSpace = if (lastSpaceNameState.value == "read") MediaSpace.Read else MediaSpace.Watch
        val target = planSpaceSwitch(
            requestedSpace = space,
            liveRoute = liveRoute,
            fallbackSpace = fallbackSpace,
            lastWatchRoute = lastWatchRouteState.value,
            lastReadRoute = lastReadRouteState.value,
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
        ShellNavHost(navController, app, Modifier.fillMaxSize())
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
                            ) { inner ->
                                ShellNavHost(navController, app, Modifier.padding(inner))
                            }
                        }
                    } else {
                        Scaffold(
                            topBar = { topBarContent(false) {} },
                            bottomBar = {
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
                            },
                        ) { inner ->
                            ShellNavHost(navController, app, Modifier.padding(inner))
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
                        ) { inner ->
                            ShellNavHost(navController, app, Modifier.padding(inner))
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
                        ) { inner ->
                            ShellNavHost(navController, app, Modifier.padding(inner))
                        }
                    }
                }
            }
        }
    }
}

/** Space switcher pill (Watch / Read) — never mixes the two domains. */
