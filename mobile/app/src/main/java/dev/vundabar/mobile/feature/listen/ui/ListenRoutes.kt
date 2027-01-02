package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.ui.navigation.Routes

/**
 * Listen detail route patterns and builders.
 *
 * Top-level Listen destinations (`listen/home`, `listen/libraries`,
 * `listen/likes`, `listen/history`, `listen/now`) live in [Routes]; the detail
 * routes below are owned by the Listen UI so `ui/navigation/Destinations.kt`
 * stays untouched while still matching its `listen/library/`, `listen/album/`,
 * `listen/artist/` and `listen/track/` active-destination prefixes.
 */
object ListenRoutes {
    const val LIBRARY_PATTERN = "listen/library/{libraryId}"
    const val ALBUM_PATTERN = "listen/album/{albumId}"
    const val ARTIST_PATTERN = "listen/artist/{artistId}"
    const val TRACK_PATTERN = "listen/track/{trackId}"

    fun library(id: Long): String = "listen/library/$id"

    fun album(id: Long): String = "listen/album/$id"

    fun artist(id: Long): String = "listen/artist/$id"

    fun track(id: Long): String = "listen/track/$id"
}
