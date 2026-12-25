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
import dev.vundabar.mobile.ui.navigation.NavDest
import dev.vundabar.mobile.ui.navigation.Routes
import dev.vundabar.mobile.ui.navigation.activeDestinationId
import dev.vundabar.mobile.ui.navigation.appRouteFromServerRoute
import dev.vundabar.mobile.ui.navigation.extendedDestinations
import dev.vundabar.mobile.ui.navigation.primaryDestinations
import dev.vundabar.mobile.ui.navigation.spaceForRoute
import dev.vundabar.mobile.ui.theme.AppearancePrefs
import dev.vundabar.mobile.ui.theme.VundabarTheme
import kotlinx.coroutines.launch

/**
 * Application root: theme + credential gate. Without a usable credential the
 * shared Connect/Setup/Login screen is shown; otherwise the adaptive shell
 * hosts the isolated Watch and Read spaces over the shared `/api/v1` client.
 */
@Composable
fun VundabarRoot() {
    val app: AppViewModel = hiltViewModel()
    val credentials by app.credentialsState.collectAsStateWithLifecycle()
    val appearance by app.appearance.state.collectAsStateWithLifecycle()
    val branding by app.branding.collectAsStateWithLifecycle()
    val online by app.online.collectAsStateWithLifecycle()
    val pending by app.pendingCount.collectAsStateWithLifecycle()
    val scan by app.activeScan.collectAsStateWithLifecycle()

    VundabarTheme(appearance = appearance, brandAccentHex = branding.accent) {
        val active = credentials
        if (active == null || !active.isConfigured || !active.hasCredential) {
            ConnectScreen()
        } else {
            CompositionLocalProvider(LocalServerBaseUrl provides active.baseUrl) {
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
    val immersive = route.startsWith("watch/play/") || route.startsWith("read/open/") || route == Routes.SETTINGS

    var lastWatchRoute by rememberSaveable { mutableStateOf(Routes.WATCH_HOME) }
    var lastReadRoute by rememberSaveable { mutableStateOf(Routes.READ_HOME) }
    var lastSpaceName by rememberSaveable { mutableStateOf("watch") }

    val activeSpace = when {
        route.startsWith("read/") -> MediaSpace.Read
        route.startsWith("watch/") -> MediaSpace.Watch
        lastSpaceName == "read" -> MediaSpace.Read
        else -> MediaSpace.Watch
    }
    val activeDest = activeDestinationId(route, activeSpace)

    LaunchedEffect(route, backStack) {
        val actual = resolvedRoute(backStack) ?: return@LaunchedEffect
        if (actual.startsWith("watch/play/") || actual.startsWith("read/open/") || actual == Routes.SETTINGS) return@LaunchedEffect
        when {
            actual.startsWith("watch/") -> {
                lastWatchRoute = actual
                lastSpaceName = "watch"
            }
            actual.startsWith("read/") -> {
                lastReadRoute = actual
                lastSpaceName = "read"
            }
        }
    }

    fun navigateTop(target: String) {
        val targetSpace = spaceForRoute(target) ?: activeSpace
        if (targetSpace == activeSpace) {
            val home = if (targetSpace == MediaSpace.Watch) Routes.WATCH_HOME else Routes.READ_HOME
            navController.navigate(target) {
                popUpTo(home) { inclusive = target == home }
                launchSingleTop = true
            }
        } else {
            navController.navigate(target) {
                popUpTo(Routes.WATCH_HOME) { saveState = true }
                launchSingleTop = true
                restoreState = true
            }
        }
    }

    fun navigateTo(target: String) {
        navController.navigate(target) { launchSingleTop = true }
    }

    fun onSpaceSelected(space: MediaSpace) {
        if (space == activeSpace) return
        val target = if (space == MediaSpace.Watch) lastWatchRoute else lastReadRoute
        navController.navigate(target) {
            popUpTo(Routes.WATCH_HOME) { saveState = true }
            launchSingleTop = true
            restoreState = true
        }
    }

    val username = credentials.username ?: "Account"
    val onOpenAo3 = { navigateTop(Routes.READ_AO3) }
    val onOpenTranslations = { navigateTop(Routes.READ_TRANSLATIONS) }
    val onOpenSettings = { navigateTo(Routes.SETTINGS) }
    val onSearch = {
        navigateTo(if (activeSpace == MediaSpace.Watch) Routes.watchSearch() else Routes.readSearch())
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
                                            navigateTop(target)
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
                                topBar = {
                                    ShellTopBar(
                                        activeSpace = activeSpace,
                                        onSpaceSelected = ::onSpaceSelected,
                                        online = online,
                                        pendingCount = pendingCount,
                                        scan = scan,
                                        showMenuButton = true,
                                        onMenu = { scope.launch { drawerState.open() } },
                                        onSearch = onSearch,
                                        activeDest = activeDest,
                                        onOpenAo3 = onOpenAo3,
                                        onOpenTranslations = onOpenTranslations,
                                        onSettings = onOpenSettings,
                                        onSyncNow = { app.syncNow() },
                                        onSignOut = app::signOut,
                                        username = username,
                                    )
                                },
                            ) { inner ->
                                ShellNavHost(navController, app, Modifier.padding(inner))
                            }
                        }
                    } else {
                        Scaffold(
                            topBar = {
                                ShellTopBar(
                                    activeSpace = activeSpace,
                                    onSpaceSelected = ::onSpaceSelected,
                                    online = online,
                                    pendingCount = pendingCount,
                                    scan = scan,
                                    showMenuButton = false,
                                    onMenu = {},
                                    onSearch = onSearch,
                                    activeDest = activeDest,
                                    onOpenAo3 = onOpenAo3,
                                    onOpenTranslations = onOpenTranslations,
                                    onSettings = onOpenSettings,
                                    onSyncNow = { app.syncNow() },
                                    onSignOut = app::signOut,
                                    username = username,
                                )
                            },
                            bottomBar = {
                                NavigationBar {
                                    primaryDestinations(activeSpace).forEach { dest ->
                                        NavigationBarItem(
                                            selected = activeDest == dest.id,
                                            onClick = { navigateTop(dest.route) },
                                            icon = { Icon(dest.icon, contentDescription = null) },
                                            label = {
                                                Text(
                                                    text = dest.label,
                                                    style = MaterialTheme.typography.labelSmall,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                            },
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
                                        onClick = { navigateTop(dest.route) },
                                        icon = { Icon(dest.icon, contentDescription = null) },
                                        label = {
                                            Text(
                                                text = dest.label,
                                                style = MaterialTheme.typography.labelSmall,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        },
                                    )
                                }
                            }
                        }
                        Scaffold(
                            modifier = Modifier.weight(1f),
                            topBar = {
                                ShellTopBar(
                                    activeSpace = activeSpace,
                                    onSpaceSelected = ::onSpaceSelected,
                                    online = online,
                                    pendingCount = pendingCount,
                                    scan = scan,
                                    showMenuButton = false,
                                    onMenu = {},
                                    onSearch = onSearch,
                                    activeDest = activeDest,
                                    onOpenAo3 = onOpenAo3,
                                    onOpenTranslations = onOpenTranslations,
                                    onSettings = onOpenSettings,
                                    onSyncNow = { app.syncNow() },
                                    onSignOut = app::signOut,
                                    username = username,
                                )
                            },
                        ) { inner ->
                            ShellNavHost(navController, app, Modifier.padding(inner))
                        }
                    }
                }
                else -> {
                    PermanentNavigationDrawer(
                        drawerContent = {
                            PermanentDrawerSheet(modifier = Modifier.width(280.dp)) {
                                DrawerContent(
                                    activeSpace = activeSpace,
                                    activeDest = activeDest,
                                    username = username,
                                    online = online,
                                    pendingCount = pendingCount,
                                    onNavigate = { target -> navigateTop(target) },
                                    onSettings = onOpenSettings,
                                    onSignOut = app::signOut,
                                )
                            }
                        },
                    ) {
                        Scaffold(
                            topBar = {
                                ShellTopBar(
                                    activeSpace = activeSpace,
                                    onSpaceSelected = ::onSpaceSelected,
                                    online = online,
                                    pendingCount = pendingCount,
                                    scan = scan,
                                    showMenuButton = false,
                                    onMenu = {},
                                    onSearch = onSearch,
                                    activeDest = activeDest,
                                    onOpenAo3 = onOpenAo3,
                                    onOpenTranslations = onOpenTranslations,
                                    onSettings = onOpenSettings,
                                    onSyncNow = { app.syncNow() },
                                    onSignOut = app::signOut,
                                    username = username,
                                )
                            },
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
@Composable
private fun SpaceSwitcher(activeSpace: MediaSpace, onSpaceSelected: (MediaSpace) -> Unit) {
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        MediaSpace.entries.forEach { space ->
            FilterChip(
                selected = activeSpace == space,
                onClick = { onSpaceSelected(space) },
                label = { Text(space.label, fontWeight = if (activeSpace == space) FontWeight.SemiBold else FontWeight.Normal) },
            )
        }
    }
}

@Composable
private fun ShellTopBar(
    activeSpace: MediaSpace,
    onSpaceSelected: (MediaSpace) -> Unit,
    online: Boolean,
    pendingCount: Int,
    scan: ActiveScan?,
    showMenuButton: Boolean,
    onMenu: () -> Unit,
    onSearch: () -> Unit,
    activeDest: String?,
    onOpenAo3: () -> Unit,
    onOpenTranslations: () -> Unit,
    onSettings: () -> Unit,
    onSyncNow: () -> Unit,
    onSignOut: () -> Unit,
    username: String,
) {
    var menuOpen by remember { mutableStateOf(false) }
    Column {
        TopAppBar(
            title = { SpaceSwitcher(activeSpace = activeSpace, onSpaceSelected = onSpaceSelected) },
            navigationIcon = {
                if (showMenuButton) {
                    IconButton(onClick = onMenu) {
                        Icon(Icons.Rounded.MoreVert, contentDescription = "Open navigation")
                    }
                }
            },
            actions = {
                if (!online) {
                    StatusChip(
                        text = if (pendingCount > 0) "Offline · $pendingCount" else "Offline",
                        modifier = Modifier.padding(end = 4.dp),
                    )
                } else if (pendingCount > 0) {
                    StatusChip(text = "$pendingCount sync", modifier = Modifier.padding(end = 4.dp))
                }
                IconButton(onClick = onSearch) {
                    Icon(Icons.Rounded.Search, contentDescription = "Search ${activeSpace.label}")
                }
                Box {
                    IconButton(onClick = { menuOpen = true }) {
                        Icon(Icons.Rounded.MoreVert, contentDescription = "More actions")
                    }
                    DropdownMenu(expanded = menuOpen, onDismissRequest = { menuOpen = false }) {
                        DropdownMenuItem(
                            text = { Text(username) },
                            enabled = false,
                            onClick = {},
                        )
                        DropdownMenuItem(
                            text = { Text("Search ${activeSpace.label}") },
                            leadingIcon = { Icon(Icons.Rounded.Search, contentDescription = null) },
                            onClick = {
                                menuOpen = false
                                onSearch()
                            },
                        )
                        if (activeSpace == MediaSpace.Read) {
                            DropdownMenuItem(
                                text = { Text("AO3 Hub") },
                                leadingIcon = { Icon(Icons.Rounded.Public, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onOpenAo3()
                                },
                            )
                            DropdownMenuItem(
                                text = { Text("Translations") },
                                leadingIcon = { Icon(Icons.Rounded.Translate, contentDescription = null) },
                                onClick = {
                                    menuOpen = false
                                    onOpenTranslations()
                                },
                            )
                        }
                        HorizontalDivider()
                        DropdownMenuItem(
                            text = { Text("Settings & account") },
                            leadingIcon = { Icon(Icons.Rounded.Settings, contentDescription = null) },
                            onClick = {
                                menuOpen = false
                                onSettings()
                            },
                        )
                        if (pendingCount > 0) {
                            DropdownMenuItem(
                                text = { Text("Sync $pendingCount queued change(s)") },
                                onClick = {
                                    menuOpen = false
                                    onSyncNow()
                                },
                            )
                        }
                        DropdownMenuItem(
                            text = { Text("Sign out") },
                            onClick = {
                                menuOpen = false
                                onSignOut()
                            },
                        )
                    }
                }
            },
        )
        if (scan != null) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                androidx.compose.material3.LinearProgressIndicator(
                    progress = { scan.fraction },
                    modifier = Modifier.weight(1f),
                )
                Text(
                    text = "Scanning ${scan.libraryName} · ${scan.phase.name.lowercase()} · ${scan.filesDone}/${scan.filesTotal}",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun DrawerContent(
    activeSpace: MediaSpace,
    activeDest: String?,
    username: String,
    online: Boolean,
    pendingCount: Int,
    onNavigate: (String) -> Unit,
    onSettings: () -> Unit,
    onSignOut: () -> Unit,
) {
    Column(modifier = Modifier.fillMaxHeight().verticalScroll(rememberScrollState()).padding(vertical = 12.dp)) {
        Text(
            text = "Vundabar",
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.Bold,
            modifier = Modifier.padding(horizontal = 24.dp),
        )
        Text(
            text = "Watch & Read library",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp, vertical = 2.dp),
        )
        Spacer(Modifier.height(10.dp))
        (primaryDestinations(activeSpace) + extendedDestinations(activeSpace)).forEach { dest ->
            DrawerDestination(dest = dest, selected = activeDest == dest.id, onClick = { onNavigate(dest.route) })
        }
        HorizontalDivider(modifier = Modifier.padding(vertical = 10.dp, horizontal = 16.dp))
        NavigationDrawerItem(
            label = { Text("Settings & account") },
            icon = { Icon(Icons.Rounded.Settings, contentDescription = null) },
            selected = false,
            onClick = onSettings,
            modifier = Modifier.padding(horizontal = 12.dp),
        )
        NavigationDrawerItem(
            label = { Text("Sign out") },
            icon = { Icon(Icons.Rounded.MoreVert, contentDescription = null) },
            selected = false,
            onClick = onSignOut,
            modifier = Modifier.padding(horizontal = 12.dp),
        )
        Spacer(Modifier.height(12.dp))
        Text(
            text = "$username · ${if (online) "online" else "offline"}" +
                (if (pendingCount > 0) " · $pendingCount queued" else ""),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 24.dp),
        )
    }
}

@Composable
private fun DrawerDestination(dest: NavDest, selected: Boolean, onClick: () -> Unit) {
    NavigationDrawerItem(
        label = { Text(dest.label) },
        icon = { Icon(dest.icon, contentDescription = null) },
        selected = selected,
        onClick = onClick,
        modifier = Modifier.padding(horizontal = 12.dp),
    )
}

/** Map the actual navigated URL from a back-stack entry (for space-route memory). */
private fun resolvedRoute(entry: NavBackStackEntry?): String? {
    val pattern = entry?.destination?.route ?: return null
    val args = entry.arguments
    return when (pattern) {
        Routes.WATCH_HOME, Routes.WATCH_LIBRARIES, Routes.WATCH_COLLECTIONS, Routes.WATCH_LIKES,
        Routes.WATCH_HISTORY, Routes.READ_HOME, Routes.READ_LIBRARIES, Routes.READ_COLLECTIONS,
        Routes.READ_LIKES, Routes.READ_HISTORY, Routes.READ_AO3, Routes.READ_TRANSLATIONS,
        Routes.SETTINGS -> pattern
        Routes.WATCH_LIBRARY_PATTERN -> args?.getLong("libraryId")?.let { Routes.watchLibrary(it) }
        Routes.WATCH_ITEM_PATTERN -> args?.getLong("itemId")?.let { Routes.watchItem(it) }
        Routes.WATCH_SERIES_PATTERN -> args?.getLong("seriesId")?.let { Routes.watchSeries(it) }
        Routes.WATCH_COLLECTION_PATTERN -> args?.getLong("collectionId")?.let { Routes.watchCollection(it) }
        Routes.WATCH_PLAY_PATTERN -> args?.getLong("itemId")?.let { Routes.watchPlay(it) }
        Routes.WATCH_SEARCH -> Routes.watchSearch(args?.getString("q").orEmpty())
        Routes.READ_LIBRARY_PATTERN -> args?.getLong("libraryId")?.let { Routes.readLibrary(it) }
        Routes.READ_WORK_PATTERN -> args?.getLong("workId")?.let { Routes.readWork(it) }
        Routes.READ_SERIES_PATTERN -> args?.getLong("seriesId")?.let { Routes.readSeries(it) }
        Routes.READ_COLLECTION_PATTERN -> args?.getLong("collectionId")?.let { Routes.readCollection(it) }
        Routes.READ_AO3_WORK_PATTERN -> args?.getString("ao3Id")?.let { Routes.readAo3Work(it) }
        Routes.READ_SEARCH -> Routes.readSearch(args?.getString("q").orEmpty())
        Routes.READ_OPEN_PATTERN -> args?.getLong("workId")?.let {
            Routes.readOpen(it, args.getBoolean("atEnd"), args.getInt("chapter"))
        }
        else -> null
    }
}

private fun hitRoute(hit: SearchHit): String {
    appRouteFromServerRoute(hit.route)?.let { return it }
    return when (hit.space) {
        MediaSpace.Watch -> if (hit.kind == "series") Routes.watchSeries(hit.entryId) else Routes.watchItem(hit.entryId)
        MediaSpace.Read -> if (hit.kind == "series") Routes.readSeries(hit.entryId) else Routes.readWork(hit.entryId)
    }
}

/** The single route table for both spaces, search, AO3, translations, settings and readers. */
@Composable
private fun ShellNavHost(
    navController: NavHostController,
    app: AppViewModel,
    modifier: Modifier = Modifier,
) {
    val longArg = listOf(navArgument("libraryId") { type = NavType.LongType })
    NavHost(navController = navController, startDestination = Routes.WATCH_HOME, modifier = modifier) {
        // ---- Watch Space --------------------------------------------------
        composable(Routes.WATCH_HOME) {
            WatchHomeScreen(
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
                onOpenSeries = { navController.navigate(Routes.watchSeries(it)) },
                onOpenLibrary = { navController.navigate(Routes.watchLibrary(it)) },
                onOpenLibraries = { navController.navigate(Routes.WATCH_LIBRARIES) },
                onOpenHistory = { navController.navigate(Routes.WATCH_HISTORY) },
            )
        }
        composable(Routes.WATCH_LIBRARIES) {
            WatchLibrariesScreen(onOpenLibrary = { navController.navigate(Routes.watchLibrary(it)) })
        }
        composable(Routes.WATCH_LIBRARY_PATTERN, arguments = longArg) {
            WatchLibraryScreen(
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
                onBack = { navController.popBackStack() },
            )
        }
        composable(Routes.WATCH_ITEM_PATTERN, arguments = listOf(navArgument("itemId") { type = NavType.LongType })) {
            WatchDetailScreen(
                onBack = { navController.popBackStack() },
                onOpenSeries = { navController.navigate(Routes.watchSeries(it)) },
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
                onOpenPlay = { navController.navigate(Routes.watchPlay(it)) },
            )
        }
        composable(Routes.WATCH_SERIES_PATTERN, arguments = listOf(navArgument("seriesId") { type = NavType.LongType })) {
            WatchSeriesScreen(
                onBack = { navController.popBackStack() },
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
            )
        }
        composable(Routes.WATCH_COLLECTIONS) {
            WatchListsScreen(
                mode = WatchListMode.COLLECTIONS,
                collectionId = null,
                onBack = { navController.popBackStack() },
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
                onOpenSeries = { navController.navigate(Routes.watchSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.watchCollection(it)) },
            )
        }
        composable(Routes.WATCH_COLLECTION_PATTERN, arguments = listOf(navArgument("collectionId") { type = NavType.LongType })) { entry ->
            WatchListsScreen(
                mode = WatchListMode.COLLECTION,
                collectionId = entry.arguments?.getLong("collectionId"),
                onBack = { navController.popBackStack() },
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
                onOpenSeries = { navController.navigate(Routes.watchSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.watchCollection(it)) },
            )
        }
        composable(Routes.WATCH_LIKES) {
            WatchListsScreen(
                mode = WatchListMode.LIKES,
                collectionId = null,
                onBack = { navController.popBackStack() },
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
                onOpenSeries = { navController.navigate(Routes.watchSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.watchCollection(it)) },
            )
        }
        composable(Routes.WATCH_HISTORY) {
            WatchListsScreen(
                mode = WatchListMode.HISTORY,
                collectionId = null,
                onBack = { navController.popBackStack() },
                onOpenItem = { navController.navigate(Routes.watchItem(it)) },
                onOpenSeries = { navController.navigate(Routes.watchSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.watchCollection(it)) },
            )
        }
        composable(
            Routes.WATCH_SEARCH,
            arguments = listOf(navArgument("q") { type = NavType.StringType; nullable = true; defaultValue = null }),
        ) { entry ->
            SearchScreen(
                space = MediaSpace.Watch,
                initialQuery = entry.arguments?.getString("q").orEmpty(),
                onBack = { navController.popBackStack() },
                onOpenHit = { hit -> navController.navigate(hitRoute(hit)) },
            )
        }
        composable(Routes.WATCH_PLAY_PATTERN, arguments = listOf(navArgument("itemId") { type = NavType.LongType })) { entry ->
            PlayerScreen(
                onBack = { navController.popBackStack() },
                onOpenNext = { nextId ->
                    navController.navigate(Routes.watchPlay(nextId)) {
                        popUpTo(entry.destination.id) { inclusive = true }
                    }
                },
            )
        }

        // ---- Read Space ---------------------------------------------------
        composable(Routes.READ_HOME) {
            ReadHomeScreen(
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onOpenLibrary = { navController.navigate(Routes.readLibrary(it)) },
                onOpenLibraries = { navController.navigate(Routes.READ_LIBRARIES) },
                onOpenSearch = { navController.navigate(Routes.readSearch()) },
            )
        }
        composable(Routes.READ_LIBRARIES) {
            ReadLibrariesScreen(onOpenLibrary = { navController.navigate(Routes.readLibrary(it)) })
        }
        composable(Routes.READ_LIBRARY_PATTERN, arguments = longArg) {
            ReadLibraryScreen(
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onBack = { navController.popBackStack() },
            )
        }
        composable(Routes.READ_WORK_PATTERN, arguments = listOf(navArgument("workId") { type = NavType.LongType })) {
            ReadDetailScreen(
                onBack = { navController.popBackStack() },
                onOpenReader = { workId, chapterIdx ->
                    navController.navigate(Routes.readOpen(workId, atEnd = false, chapter = chapterIdx))
                },
                onOpenSeries = { navController.navigate(Routes.readSeries(it)) },
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onOpenTranslations = { navController.navigate(Routes.READ_TRANSLATIONS) },
            )
        }
        composable(Routes.READ_SERIES_PATTERN, arguments = listOf(navArgument("seriesId") { type = NavType.LongType })) {
            ReadSeriesScreen(
                onBack = { navController.popBackStack() },
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
            )
        }
        composable(Routes.READ_COLLECTIONS) {
            ReadListsScreen(
                mode = ReadListMode.COLLECTIONS,
                collectionId = null,
                onBack = { navController.popBackStack() },
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onOpenSeries = { navController.navigate(Routes.readSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.readCollection(it)) },
            )
        }
        composable(Routes.READ_COLLECTION_PATTERN, arguments = listOf(navArgument("collectionId") { type = NavType.LongType })) { entry ->
            ReadListsScreen(
                mode = ReadListMode.COLLECTION,
                collectionId = entry.arguments?.getLong("collectionId"),
                onBack = { navController.popBackStack() },
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onOpenSeries = { navController.navigate(Routes.readSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.readCollection(it)) },
            )
        }
        composable(Routes.READ_LIKES) {
            ReadListsScreen(
                mode = ReadListMode.LIKES,
                collectionId = null,
                onBack = { navController.popBackStack() },
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onOpenSeries = { navController.navigate(Routes.readSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.readCollection(it)) },
            )
        }
        composable(Routes.READ_HISTORY) {
            ReadListsScreen(
                mode = ReadListMode.HISTORY,
                collectionId = null,
                onBack = { navController.popBackStack() },
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onOpenSeries = { navController.navigate(Routes.readSeries(it)) },
                onOpenCollection = { navController.navigate(Routes.readCollection(it)) },
            )
        }
        composable(
            Routes.READ_SEARCH,
            arguments = listOf(navArgument("q") { type = NavType.StringType; nullable = true; defaultValue = null }),
        ) { entry ->
            SearchScreen(
                space = MediaSpace.Read,
                initialQuery = entry.arguments?.getString("q").orEmpty(),
                onBack = { navController.popBackStack() },
                onOpenHit = { hit -> navController.navigate(hitRoute(hit)) },
            )
        }
        composable(Routes.READ_AO3) {
            Ao3Screen(
                onBack = { navController.popBackStack() },
                onOpenAo3Work = { navController.navigate(Routes.readAo3Work(it)) },
                onOpenLocalWork = { navController.navigate(Routes.readWork(it)) },
            )
        }
        composable(
            Routes.READ_AO3_WORK_PATTERN,
            arguments = listOf(navArgument("ao3Id") { type = NavType.StringType }),
        ) {
            Ao3Screen(
                onBack = { navController.popBackStack() },
                onOpenAo3Work = { id -> navController.navigate(Routes.readAo3Work(id)) },
                onOpenLocalWork = { navController.navigate(Routes.readWork(it)) },
            )
        }
        composable(Routes.READ_TRANSLATIONS) {
            TranslationsScreen(onBack = { navController.popBackStack() })
        }
        composable(
            Routes.READ_OPEN_PATTERN,
            arguments = listOf(
                navArgument("workId") { type = NavType.LongType },
                navArgument("atEnd") { type = NavType.BoolType; defaultValue = false },
                navArgument("chapter") { type = NavType.IntType; defaultValue = -1 },
            ),
        ) { entry ->
            ReaderHostScreen(
                onBack = { navController.popBackStack() },
                onNavigateNeighbor = { workId, atEnd ->
                    navController.navigate(Routes.readOpen(workId, atEnd = atEnd, chapter = -1)) {
                        popUpTo(entry.destination.id) { inclusive = true }
                    }
                },
            )
        }

        // ---- Shared -------------------------------------------------------
        composable(Routes.SETTINGS) {
            SettingsScreen(
                onBack = { navController.popBackStack() },
                onSignOut = app::signOut,
                onSwitchServer = app::switchServer,
            )
        }
    }
}
