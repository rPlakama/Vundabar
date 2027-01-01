package dev.vundabar.mobile.ui.shell

import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.Headphones
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.LibraryMusic
import androidx.compose.material.icons.rounded.QueueMusic
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.navArgument
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.SearchHit
import dev.vundabar.mobile.feature.ao3.Ao3Screen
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
import dev.vundabar.mobile.ui.components.EmptyState
import dev.vundabar.mobile.ui.navigation.Routes
import dev.vundabar.mobile.ui.navigation.appRouteFromServerRoute
import dev.vundabar.mobile.ui.navigation.spaceForRoute

/** Route table for the Vundabar NavHost, search-hit routing and space-memory route resolution. */
internal sealed interface TopNavAction {
    data object NoOp : TopNavAction
    data class PopTo(val route: String) : TopNavAction
    data class Navigate(val target: String, val popUpTo: String, val inclusive: Boolean) : TopNavAction
}

internal fun planTopNavigation(
    target: String,
    currentRoute: String?,
    activeSpace: MediaSpace,
    hasWatchHome: Boolean,
    hasReadHome: Boolean,
    hasListenHome: Boolean = false,
): TopNavAction {
    if (currentRoute == target) return TopNavAction.NoOp
    if (target == Routes.WATCH_HOME && hasWatchHome) return TopNavAction.PopTo(Routes.WATCH_HOME)
    if (target == Routes.READ_HOME && hasReadHome) return TopNavAction.PopTo(Routes.READ_HOME)
    if (target == Routes.LISTEN_HOME && hasListenHome) return TopNavAction.PopTo(Routes.LISTEN_HOME)
    val targetSpace = spaceForRoute(target) ?: activeSpace
    val anchor = when (targetSpace) {
        MediaSpace.Read -> if (hasReadHome) Routes.READ_HOME else Routes.WATCH_HOME
        MediaSpace.Listen -> if (hasListenHome) Routes.LISTEN_HOME else Routes.WATCH_HOME
        MediaSpace.Watch -> Routes.WATCH_HOME
    }
    return TopNavAction.Navigate(target = target, popUpTo = anchor, inclusive = target == anchor)
}

/**
 * Resolves the target route when the user selects Watch/Read/Listen in the SpaceSwitcher.
 * Uses the live back-stack route (never a stale recomposition snapshot) to mirror
 * Web's `activeSpaceForPath(window.location.pathname)`.
 */
internal fun planSpaceSwitch(
    requestedSpace: MediaSpace,
    liveRoute: String?,
    fallbackSpace: MediaSpace,
    lastWatchRoute: String,
    lastReadRoute: String,
    lastListenRoute: String = Routes.LISTEN_HOME,
): String? {
    val liveSpace = liveRoute?.let(::spaceForRoute) ?: fallbackSpace
    if (requestedSpace == liveSpace) return null
    val rawTarget = when (requestedSpace) {
        MediaSpace.Watch -> lastWatchRoute
        MediaSpace.Read -> lastReadRoute
        MediaSpace.Listen -> lastListenRoute
    }
    val targetSpace = spaceForRoute(rawTarget)
    return if (targetSpace == requestedSpace) {
        rawTarget
    } else {
        when (requestedSpace) {
            MediaSpace.Watch -> Routes.WATCH_HOME
            MediaSpace.Read -> Routes.READ_HOME
            MediaSpace.Listen -> Routes.LISTEN_HOME
        }
    }
}

internal fun hasBackStackRoute(navController: NavHostController, route: String): Boolean =
    runCatching { navController.getBackStackEntry(route) }.isSuccess

internal fun resolvedRoute(entry: NavBackStackEntry?): String? {
    val pattern = entry?.destination?.route ?: return null
    val args = entry.arguments
    return when (pattern) {
        Routes.WATCH_HOME, Routes.WATCH_LIBRARIES, Routes.WATCH_COLLECTIONS, Routes.WATCH_LIKES,
        Routes.WATCH_HISTORY, Routes.READ_HOME, Routes.READ_LIBRARIES, Routes.READ_COLLECTIONS,
        Routes.READ_LIKES, Routes.READ_HISTORY, Routes.READ_AO3, Routes.READ_TRANSLATIONS,
        Routes.LISTEN_HOME, Routes.LISTEN_LIBRARIES, Routes.LISTEN_LISTS, Routes.LISTEN_LIKES,
        Routes.LISTEN_HISTORY, Routes.LISTEN_NOW,
        Routes.SETTINGS -> pattern
        Routes.WATCH_LIBRARY_PATTERN -> args?.getLong("libraryId")?.let { Routes.watchLibrary(it) }
        Routes.WATCH_ITEM_PATTERN -> args?.getLong("itemId")?.let { Routes.watchItem(it) }
        Routes.WATCH_SERIES_PATTERN -> args?.getLong("seriesId")?.let { Routes.watchSeries(it) }
        Routes.WATCH_COLLECTION_PATTERN -> args?.getLong("collectionId")?.let { Routes.watchCollection(it) }
        Routes.WATCH_PLAY_PATTERN -> args?.getLong("itemId")?.let { Routes.watchPlay(it) }
        Routes.SEARCH -> Routes.search(args?.getString("q").orEmpty())
        Routes.WATCH_SEARCH -> Routes.watchSearch(args?.getString("q").orEmpty())
        Routes.READ_LIBRARY_PATTERN -> args?.getLong("libraryId")?.let { Routes.readLibrary(it) }
        Routes.READ_WORK_PATTERN -> args?.getLong("workId")?.let { Routes.readWork(it) }
        Routes.READ_SERIES_PATTERN -> args?.getLong("seriesId")?.let { Routes.readSeries(it) }
        Routes.READ_COLLECTION_PATTERN -> args?.getLong("collectionId")?.let { Routes.readCollection(it) }
        Routes.READ_AO3_WORK_PATTERN -> args?.getString("ao3Id")?.let { Routes.readAo3Work(it) }
        Routes.READ_AO3_TAG_PATTERN -> args?.getString("ao3Tag")?.let { Routes.readAo3Tag(it) }
        Routes.READ_SEARCH -> Routes.readSearch(args?.getString("q").orEmpty())
        Routes.READ_OPEN_PATTERN -> args?.getLong("workId")?.let {
            Routes.readOpen(it, args.getBoolean("atEnd"), args.getInt("chapter"))
        }
        else -> null
    }
}

internal fun hitRoute(hit: SearchHit): String {
    appRouteFromServerRoute(hit.route)?.let { return it }
    return when (hit.space) {
        MediaSpace.Watch -> if (hit.kind == "series") Routes.watchSeries(hit.entryId) else Routes.watchItem(hit.entryId)
        MediaSpace.Read -> if (hit.kind == "series") Routes.readSeries(hit.entryId) else Routes.readWork(hit.entryId)
        MediaSpace.Listen -> Routes.LISTEN_HOME
    }
}

/** The single route table for Watch, Read, Listen, search, AO3, translations, settings and readers. */
@Composable
internal fun ShellNavHost(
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
                onOpenSeries = { navController.navigate(Routes.watchSeries(it)) },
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
                initialQuery = entry.arguments?.getString("q").orEmpty(),
                onBack = { navController.popBackStack() },
                onOpenHit = { hit -> navController.navigate(hitRoute(hit)) },
            )
        }
        composable(
            Routes.WATCH_PLAY_PATTERN,
            arguments = listOf(navArgument("itemId") { type = NavType.LongType }),
            enterTransition = {
                if (initialState.destination.route == Routes.WATCH_PLAY_PATTERN &&
                    targetState.destination.route == Routes.WATCH_PLAY_PATTERN
                ) {
                    EnterTransition.None
                } else {
                    null
                }
            },
            exitTransition = {
                if (initialState.destination.route == Routes.WATCH_PLAY_PATTERN &&
                    targetState.destination.route == Routes.WATCH_PLAY_PATTERN
                ) {
                    ExitTransition.None
                } else {
                    null
                }
            },
        ) { entry ->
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
                onOpenHistory = { navController.navigate(Routes.READ_HISTORY) },
                onOpenSearch = { navController.navigate(Routes.readSearch()) },
            )
        }
        composable(Routes.READ_LIBRARIES) {
            ReadLibrariesScreen(onOpenLibrary = { navController.navigate(Routes.readLibrary(it)) })
        }
        composable(Routes.READ_LIBRARY_PATTERN, arguments = longArg) {
            ReadLibraryScreen(
                onOpenWork = { navController.navigate(Routes.readWork(it)) },
                onOpenSeries = { navController.navigate(Routes.readSeries(it)) },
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
                initialQuery = entry.arguments?.getString("q").orEmpty(),
                onBack = { navController.popBackStack() },
                onOpenHit = { hit -> navController.navigate(hitRoute(hit)) },
            )
        }
        composable(Routes.READ_AO3) {
            Ao3Screen(
                onBack = { navController.popBackStack() },
                onOpenAo3Work = { navController.navigate(Routes.readAo3Work(it)) },
                onOpenAo3Tag = { navController.navigate(Routes.readAo3Tag(it)) },
                onOpenLocalWork = { navController.navigate(Routes.readWork(it)) },
            )
        }
        composable(
            Routes.READ_AO3_TAG_PATTERN,
            arguments = listOf(navArgument("ao3Tag") { type = NavType.StringType; defaultValue = "" }),
        ) {
            Ao3Screen(
                onBack = { navController.popBackStack() },
                onOpenAo3Work = { navController.navigate(Routes.readAo3Work(it)) },
                onOpenAo3Tag = { navController.navigate(Routes.readAo3Tag(it)) },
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
                onOpenAo3Tag = { navController.navigate(Routes.readAo3Tag(it)) },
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

        // ---- Listen Space (groundwork) ------------------------------------
        composable(Routes.LISTEN_HOME) {
            ListenPlaceholderScreen(
                title = "Listen",
                message = "Music library, playback queue, and audio controls are coming soon.",
                icon = Icons.Rounded.Headphones,
            )
        }
        composable(Routes.LISTEN_LIBRARIES) {
            ListenPlaceholderScreen(
                title = "Music Libraries",
                message = "Your music libraries will appear here once Listen support is enabled.",
                icon = Icons.Rounded.LibraryMusic,
            )
        }
        composable(Routes.LISTEN_LISTS) {
            ListenPlaceholderScreen(
                title = "Playlists",
                message = "Your playlists will appear here once Listen support is enabled.",
                icon = Icons.Rounded.QueueMusic,
            )
        }
        composable(Routes.LISTEN_LIKES) {
            ListenPlaceholderScreen(
                title = "Liked Music",
                message = "Your liked albums and tracks will appear here once Listen support is enabled.",
                icon = Icons.Rounded.Favorite,
            )
        }
        composable(Routes.LISTEN_HISTORY) {
            ListenPlaceholderScreen(
                title = "Listen History",
                message = "Recently played tracks will appear here once Listen support is enabled.",
                icon = Icons.Rounded.History,
            )
        }
        composable(Routes.LISTEN_NOW) {
            ListenPlaceholderScreen(
                title = "Now Playing",
                message = "Full-screen audio playback controls are coming soon.",
                icon = Icons.Rounded.Headphones,
                actionLabel = "Back",
                onAction = { navController.popBackStack() },
            )
        }

        // ---- Shared -------------------------------------------------------
        composable(
            Routes.SEARCH,
            arguments = listOf(navArgument("q") { type = NavType.StringType; nullable = true; defaultValue = null }),
        ) { entry ->
            SearchScreen(
                initialQuery = entry.arguments?.getString("q").orEmpty(),
                onBack = { navController.popBackStack() },
                onOpenHit = { hit -> navController.navigate(hitRoute(hit)) },
            )
        }
        composable(Routes.SETTINGS) {
            SettingsScreen(
                onBack = { navController.popBackStack() },
                onSignOut = app::signOut,
                onSwitchServer = app::switchServer,
            )
        }
    }
}

@Composable
private fun ListenPlaceholderScreen(
    title: String,
    message: String,
    icon: ImageVector,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
) {
    Surface(
        modifier = Modifier.fillMaxSize(),
        color = MaterialTheme.colorScheme.background,
    ) {
        Box(
            modifier = Modifier.fillMaxSize(),
            contentAlignment = Alignment.Center,
        ) {
            EmptyState(
                title = title,
                message = message,
                icon = icon,
                actionLabel = actionLabel,
                onAction = onAction,
            )
        }
    }
}

