package dev.vundabar.mobile.ui.navigation

import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Book
import androidx.compose.material.icons.rounded.Collections
import androidx.compose.material.icons.rounded.Favorite
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Home
import androidx.compose.material.icons.rounded.LibraryMusic
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.QueueMusic
import androidx.compose.material.icons.rounded.Translate
import androidx.compose.material.icons.rounded.VideoLibrary
import androidx.compose.ui.graphics.vector.ImageVector
import dev.vundabar.mobile.core.network.dto.MediaSpace

/** All navigation route patterns/helpers shared by the shell and screens. */
object Routes {
    const val WATCH_HOME = "watch/home"
    const val WATCH_LIBRARIES = "watch/libraries"
    const val WATCH_LIBRARY_PATTERN = "watch/library/{libraryId}"
    const val WATCH_ITEM_PATTERN = "watch/item/{itemId}"
    const val WATCH_SERIES_PATTERN = "watch/series/{seriesId}"
    const val WATCH_COLLECTIONS = "watch/collections"
    const val WATCH_COLLECTION_PATTERN = "watch/collections/{collectionId}"
    const val WATCH_LIKES = "watch/likes"
    const val WATCH_HISTORY = "watch/history"
    const val WATCH_SEARCH = "watch/search?q={q}"
    const val WATCH_PLAY_PATTERN = "watch/play/{itemId}"

    const val READ_HOME = "read/home"
    const val READ_LIBRARIES = "read/libraries"
    const val READ_LIBRARY_PATTERN = "read/library/{libraryId}"
    const val READ_WORK_PATTERN = "read/work/{workId}"
    const val READ_SERIES_PATTERN = "read/series/{seriesId}"
    const val READ_COLLECTIONS = "read/collections"
    const val READ_COLLECTION_PATTERN = "read/collections/{collectionId}"
    const val READ_LIKES = "read/likes"
    const val READ_HISTORY = "read/history"
    const val READ_SEARCH = "read/search?q={q}"
    const val READ_AO3 = "read/ao3"
    const val READ_AO3_TAG_PATTERN = "read/ao3/tag?tag={ao3Tag}"
    const val READ_AO3_WORK_PATTERN = "read/ao3/work/{ao3Id}"
    const val READ_TRANSLATIONS = "read/translations"
    const val READ_OPEN_PATTERN = "read/open/{workId}?atEnd={atEnd}&chapter={chapter}"

    const val LISTEN_HOME = "listen/home"
    const val LISTEN_LIBRARIES = "listen/libraries"
    const val LISTEN_LISTS = "listen/lists"
    const val LISTEN_LIKES = "listen/likes"
    const val LISTEN_HISTORY = "listen/history"
    const val LISTEN_NOW = "listen/now"

    const val SEARCH = "search?q={q}"
    const val DOWNLOADS = "downloads"
    const val SETTINGS = "settings"
    const val CONNECT = "connect"

    fun search(query: String = "") = "search?q=${encodeQuery(query)}"

    fun watchLibrary(id: Long) = "watch/library/$id"
    fun watchItem(id: Long) = "watch/item/$id"
    fun watchSeries(id: Long) = "watch/series/$id"
    fun watchCollection(id: Long) = "watch/collections/$id"
    fun watchPlay(id: Long) = "watch/play/$id"
    fun watchSearch(query: String = "") = "watch/search?q=${encodeQuery(query)}"

    fun readLibrary(id: Long) = "read/library/$id"
    fun readWork(id: Long) = "read/work/$id"
    fun readSeries(id: Long) = "read/series/$id"
    fun readCollection(id: Long) = "read/collections/$id"
    fun readAo3Work(ao3Id: String) = "read/ao3/work/${encodeQuery(ao3Id)}"
    fun readAo3Tag(tag: String) = "read/ao3/tag?tag=${encodeQuery(tag)}"
    fun readSearch(query: String = "") = "read/search?q=${encodeQuery(query)}"
    fun readOpen(workId: Long, atEnd: Boolean = false, chapter: Int = -1) =
        "read/open/$workId?atEnd=$atEnd&chapter=$chapter"

    private fun encodeQuery(value: String): String = java.net.URLEncoder.encode(value, "UTF-8")
}

/** One shell destination (same order/labels across bar, rail and drawer). */
data class NavDest(
    val id: String,
    val label: String,
    val icon: ImageVector,
    val route: String,
    /** Route prefixes that mark this destination active (covers detail sub-routes). */
    val matchPrefixes: List<String>,
)

/** Space-scoped global destinations in the locked Web order: Home, Libraries, Collections, Likes, History. */
fun primaryDestinations(space: MediaSpace): List<NavDest> = when (space) {
    MediaSpace.Watch -> listOf(
        NavDest("home", "Home", Icons.Rounded.Home, Routes.WATCH_HOME, listOf(Routes.WATCH_HOME)),
        NavDest(
            "libraries",
            "Libraries",
            Icons.Rounded.VideoLibrary,
            Routes.WATCH_LIBRARIES,
            listOf(Routes.WATCH_LIBRARIES, "watch/library/", "watch/item/", "watch/series/"),
        ),
        NavDest(
            "collections",
            "Collections",
            Icons.Rounded.Collections,
            Routes.WATCH_COLLECTIONS,
            listOf(Routes.WATCH_COLLECTIONS, "watch/collections/"),
        ),
        NavDest("likes", "Likes", Icons.Rounded.Favorite, Routes.WATCH_LIKES, listOf(Routes.WATCH_LIKES)),
        NavDest("history", "History", Icons.Rounded.History, Routes.WATCH_HISTORY, listOf(Routes.WATCH_HISTORY)),
    )
    MediaSpace.Read -> listOf(
        NavDest("home", "Home", Icons.Rounded.Home, Routes.READ_HOME, listOf(Routes.READ_HOME)),
        NavDest(
            "libraries",
            "Libraries",
            Icons.Rounded.Book,
            Routes.READ_LIBRARIES,
            listOf(Routes.READ_LIBRARIES, "read/library/", "read/work/", "read/series/"),
        ),
        NavDest(
            "collections",
            "Collections",
            Icons.Rounded.Collections,
            Routes.READ_COLLECTIONS,
            listOf(Routes.READ_COLLECTIONS, "read/collections/"),
        ),
        NavDest("likes", "Likes", Icons.Rounded.Favorite, Routes.READ_LIKES, listOf(Routes.READ_LIKES)),
        NavDest("history", "History", Icons.Rounded.History, Routes.READ_HISTORY, listOf(Routes.READ_HISTORY)),
    )
    MediaSpace.Listen -> listOf(
        NavDest("home", "Home", Icons.Rounded.Home, Routes.LISTEN_HOME, listOf(Routes.LISTEN_HOME)),
        NavDest(
            "libraries",
            "Library",
            Icons.Rounded.LibraryMusic,
            Routes.LISTEN_LIBRARIES,
            listOf(Routes.LISTEN_LIBRARIES, "listen/library/", "listen/album/", "listen/artist/", "listen/track/"),
        ),
        NavDest(
            "lists",
            "Playlists",
            Icons.Rounded.QueueMusic,
            Routes.LISTEN_LISTS,
            listOf(Routes.LISTEN_LISTS, "listen/lists/", "listen/playlists/"),
        ),
        NavDest("likes", "Likes", Icons.Rounded.Favorite, Routes.LISTEN_LIKES, listOf(Routes.LISTEN_LIKES)),
        NavDest("history", "History", Icons.Rounded.History, Routes.LISTEN_HISTORY, listOf(Routes.LISTEN_HISTORY)),
    )
}

/** Read Space extended destinations (AO3 hub, Translations); empty for Watch and Listen. */
fun extendedDestinations(space: MediaSpace): List<NavDest> = when (space) {
    MediaSpace.Read -> listOf(
        NavDest("ao3", "AO3", Icons.Rounded.Public, Routes.READ_AO3, listOf(Routes.READ_AO3, "read/ao3/")),
        NavDest("translations", "Translations", Icons.Rounded.Translate, Routes.READ_TRANSLATIONS, listOf(Routes.READ_TRANSLATIONS)),
    )
    MediaSpace.Watch, MediaSpace.Listen -> emptyList()
}

/** Active destination id for the current route (null for search/settings/immersive routes). */
fun activeDestinationId(route: String, space: MediaSpace): String? {
    val all = primaryDestinations(space) + extendedDestinations(space)
    return all.firstOrNull { dest ->
        dest.route == route || dest.matchPrefixes.any { prefix ->
            route == prefix || route.startsWith(prefix)
        }
    }?.id
}

/** Space implied by an absolute app route, or null for shared/settings routes. */
fun spaceForRoute(route: String): MediaSpace? = when {
    route.startsWith("watch/") -> MediaSpace.Watch
    route.startsWith("read/") -> MediaSpace.Read
    route.startsWith("listen/") -> MediaSpace.Listen
    else -> null
}

/**
 * Map a server-supplied client route (`/watch/item/1`, `/read/work/3`,
 * `/watch/series/2`, `/read/series/4`, `/listen/library/1`) onto an app
 * navigation route. Returns null for unknown/unsafe routes so callers can fall
 * back gracefully.
 */
fun appRouteFromServerRoute(serverRoute: String?): String? {
    val cleaned = serverRoute?.trim()?.trimStart('/') ?: return null
    val allowed = listOf(
        "watch/item/", "watch/series/", "watch/library/",
        "read/work/", "read/series/", "read/library/",
        "listen/library/", "listen/album/", "listen/artist/", "listen/track/",
    )
    if (allowed.none { cleaned.startsWith(it) }) return null
    if (cleaned.contains("..") || cleaned.contains("//")) return null
    return cleaned
}
