package dev.vundabar.mobile.ui.shell

import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.navigation.NavBackStackEntry
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.navArgument
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.SearchHit
import dev.vundabar.mobile.feature.ao3.Ao3Screen
import dev.vundabar.mobile.feature.listen.ui.ListenAlbumScreen
import dev.vundabar.mobile.feature.listen.ui.ListenArtistScreen
import dev.vundabar.mobile.feature.listen.ui.ListenHistoryScreen
import dev.vundabar.mobile.feature.listen.ui.ListenHomeScreen
import dev.vundabar.mobile.feature.listen.ui.ListenLibrariesScreen
import dev.vundabar.mobile.feature.listen.ui.ListenLibraryScreen
import dev.vundabar.mobile.feature.listen.ui.ListenLikesScreen
import dev.vundabar.mobile.feature.listen.ui.ListenListsScreen
import dev.vundabar.mobile.feature.listen.ui.ListenNowPlayingScreen
import dev.vundabar.mobile.feature.listen.ui.ListenPlayerViewModel
import dev.vundabar.mobile.feature.listen.ui.ListenRoutes
import dev.vundabar.mobile.feature.listen.ui.ListenTrackScreen
import dev.vundabar.mobile.feature.read.ReadDetailScreen
import dev.vundabar.mobile.feature.read.ReadHomeScreen
import dev.vundabar.mobile.feature.read.ReadLibrariesScreen
import dev.vundabar.mobile.feature.read.ReadLibraryScreen
import dev.vundabar.mobile.feature.read.ReadListMode
import dev.vundabar.mobile.feature.read.ReadListsScreen
import dev.vundabar.mobile.feature.read.ReadSeriesScreen
import dev.vundabar.mobile.feature.reader.ReaderHostScreen
import dev.vundabar.mobile.feature.search.SearchScreen
import dev.vundabar.mobile.feature.downloads.DownloadsScreen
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
        ListenRoutes.LIBRARY_PATTERN -> args?.getLong("libraryId")?.let { ListenRoutes.library(it) }
        ListenRoutes.ALBUM_PATTERN -> args?.getLong("albumId")?.let { ListenRoutes.album(it) }
        ListenRoutes.ARTIST_PATTERN -> args?.getLong("artistId")?.let { ListenRoutes.artist(it) }
        ListenRoutes.TRACK_PATTERN -> args?.getLong("trackId")?.let { ListenRoutes.track(it) }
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
    listenPlayer: ListenPlayerViewModel,
    modifier: Modifier = Modifier,
) {
    val longArg = listOf(navArgument("libraryId") { type = NavType.LongType })
    val openNowPlaying: () -> Unit = {
        navController.navigate(Routes.LISTEN_NOW) { launchSingleTop = true }
    }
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

        // ---- Listen Space --------------------------------------------------
        composable(Routes.LISTEN_HOME) {
            ListenHomeScreen(
                player = listenPlayer,
                onOpenAlbum = { navController.navigate(ListenRoutes.album(it)) },
                onOpenLibrary = { navController.navigate(ListenRoutes.library(it)) },
                onOpenLibraries = { navController.navigate(Routes.LISTEN_LIBRARIES) },
                onOpenHistory = { navController.navigate(Routes.LISTEN_HISTORY) },
                onOpenNow = openNowPlaying,
            )
        }
        composable(Routes.LISTEN_LIBRARIES) {
            ListenLibrariesScreen(
                onOpenLibrary = { navController.navigate(ListenRoutes.library(it)) },
                onBack = { navController.popBackStack() },
            )
        }
        composable(ListenRoutes.LIBRARY_PATTERN, arguments = longArg) {
            ListenLibraryScreen(
                player = listenPlayer,
                onOpenAlbum = { navController.navigate(ListenRoutes.album(it)) },
                onOpenArtist = { navController.navigate(ListenRoutes.artist(it)) },
                onOpenNow = openNowPlaying,
                onBack = { navController.popBackStack() },
            )
        }
        composable(
            ListenRoutes.ALBUM_PATTERN,
            arguments = listOf(navArgument("albumId") { type = NavType.LongType }),
        ) {
            ListenAlbumScreen(
                player = listenPlayer,
                onOpenArtist = { navController.navigate(ListenRoutes.artist(it)) },
                onOpenNow = openNowPlaying,
                onBack = { navController.popBackStack() },
            )
        }
        composable(
            ListenRoutes.ARTIST_PATTERN,
            arguments = listOf(navArgument("artistId") { type = NavType.LongType }),
        ) {
            ListenArtistScreen(
                player = listenPlayer,
                onOpenAlbum = { navController.navigate(ListenRoutes.album(it)) },
                onOpenNow = openNowPlaying,
                onBack = { navController.popBackStack() },
            )
        }
        composable(
            ListenRoutes.TRACK_PATTERN,
            arguments = listOf(navArgument("trackId") { type = NavType.LongType }),
        ) {
            ListenTrackScreen(
                player = listenPlayer,
                onOpenAlbum = { navController.navigate(ListenRoutes.album(it)) },
                onOpenArtist = { navController.navigate(ListenRoutes.artist(it)) },
                onOpenNow = openNowPlaying,
                onBack = { navController.popBackStack() },
            )
        }
        composable(Routes.LISTEN_LISTS) {
            ListenListsScreen(
                onOpenLikes = { navController.navigate(Routes.LISTEN_LIKES) { launchSingleTop = true } },
                onOpenHistory = { navController.navigate(Routes.LISTEN_HISTORY) { launchSingleTop = true } },
                onBack = { navController.popBackStack() },
            )
        }
        composable(Routes.LISTEN_LIKES) {
            ListenLikesScreen(
                player = listenPlayer,
                onOpenNow = openNowPlaying,
                onBack = { navController.popBackStack() },
            )
        }
        composable(Routes.LISTEN_HISTORY) {
            ListenHistoryScreen(
                player = listenPlayer,
                onOpenNow = openNowPlaying,
                onBack = { navController.popBackStack() },
            )
        }
        composable(Routes.LISTEN_NOW) {
            ListenNowPlayingScreen(
                player = listenPlayer,
                onClose = {
                    if (!navController.popBackStack()) {
                        navController.navigate(Routes.LISTEN_HOME) { launchSingleTop = true }
                    }
                },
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
        composable(Routes.DOWNLOADS) {
            DownloadsScreen(onBack = { navController.popBackStack() })
        }
        composable(Routes.SETTINGS) {
            SettingsScreen(
                onBack = { navController.popBackStack() },
                onSignOut = app::signOut,
                onSwitchServer = app::switchServer,
                onOpenDownloads = { navController.navigate(Routes.DOWNLOADS) { launchSingleTop = true } },
            )
        }
    }
}
