package dev.vundabar.mobile.feature.watch

import dev.vundabar.mobile.core.network.PagedUiState
import dev.vundabar.mobile.core.network.dto.LibraryDto
import dev.vundabar.mobile.core.network.dto.LibraryKind
import dev.vundabar.mobile.core.network.dto.MediaSpace
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.network.dto.WatchSeriesPage
import dev.vundabar.mobile.core.network.dto.formatWatchSeriesMeta
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Pure JVM tests for Watch library Web-parity tab ordering, defaults, series DTO & helpers. */
class WatchLibraryTabsTest {
    private fun library(kind: LibraryKind, entryCount: Long? = 42) = LibraryDto(
        id = 1L,
        name = "Test",
        space = MediaSpace.Watch,
        kind = kind,
        entryCount = entryCount,
    )

    @Test
    fun seriesAndAnimeLibrariesDefaultToSeriesFirstTabOrder() {
        val expectedOrder = listOf(
            WatchLibraryTab.Series,
            WatchLibraryTab.Filters,
            WatchLibraryTab.Unwatched,
            WatchLibraryTab.Items,
        )
        for (kind in listOf(LibraryKind.Series, LibraryKind.Anime)) {
            val lib = library(kind)
            assertTrue(isSeriesWatchLibrary(lib))
            assertEquals(WatchLibraryTab.Series, defaultWatchLibraryTab(lib))
            assertEquals(expectedOrder, watchLibraryTabsFor(lib))
        }
    }

    @Test
    fun filmsAndUnknownLibrariesDefaultToItemsFirstTabOrder() {
        val expectedOrder = listOf(
            WatchLibraryTab.Items,
            WatchLibraryTab.Series,
            WatchLibraryTab.Filters,
            WatchLibraryTab.Unwatched,
        )
        val films = library(LibraryKind.Films)
        assertFalse(isSeriesWatchLibrary(films))
        assertEquals(WatchLibraryTab.Items, defaultWatchLibraryTab(films))
        assertEquals(expectedOrder, watchLibraryTabsFor(films))

        assertFalse(isSeriesWatchLibrary(null))
        assertEquals(WatchLibraryTab.Items, defaultWatchLibraryTab(null))
        assertEquals(expectedOrder, watchLibraryTabsFor(null))
    }

    @Test
    fun seriesSortMapsUnsupportedDurationToTitle() {
        assertEquals("title", watchSeriesSortFor("duration"))
        assertEquals("title", watchSeriesSortFor("title"))
        assertEquals("year", watchSeriesSortFor("year"))
        assertEquals("added", watchSeriesSortFor("added"))
        assertEquals("rating", watchSeriesSortFor("rating"))
    }

    @Test
    fun seriesMetaUsesCorrectPluralization() {
        assertEquals("1 season · 1 episode", formatWatchSeriesMeta(1, 1))
        assertEquals("3 seasons · 60 episodes", formatWatchSeriesMeta(3, 60))
        assertEquals("0 seasons · 0 episodes", formatWatchSeriesMeta(0, 0))
    }

    @Test
    fun librarySubtitleUsesPreferredTotalAndPluralization() {
        assertEquals("Series · 2032 titles", watchLibrarySubtitle(library(LibraryKind.Series, 2032), null))
        assertEquals("Films · 1 title", watchLibrarySubtitle(library(LibraryKind.Films, 1), null))
        assertEquals("Anime · 60 titles", watchLibrarySubtitle(library(LibraryKind.Anime, 2032), 60))
        assertEquals("Films", watchLibrarySubtitle(library(LibraryKind.Films, null), null))
    }

    @Test
    fun watchSeriesPageDecodesFlattenedServerJson() {
        val json = """
            {
              "library": {"id":2,"name":"Anime","space":"watch","kind":"anime","entry_count":60},
              "items": [
                {
                  "id": 10,
                  "library_id": 2,
                  "title": "The Apothecary Diaries",
                  "sort_title": "apothecary diaries",
                  "year": 2023,
                  "overview": "Maomao solves court mysteries.",
                  "rating": 8.9,
                  "poster_url": "/api/v1/watch/artwork/10/poster",
                  "backdrop_url": null,
                  "palette_seed": 4281575065,
                  "season_count": 3,
                  "episode_count": 60,
                  "added_at": 100,
                  "updated_at": 200,
                  "watched_count": 12,
                  "progress_pct": 20.0
                }
              ],
              "page": {"limit": 24, "next_cursor": "abc", "total": 1},
              "next_cursor": "abc"
            }
        """.trimIndent()
        val page = VundabarJson.decodeFromString<WatchSeriesPage>(json)
        assertEquals(LibraryKind.Anime, page.library?.kind)
        assertEquals("abc", page.nextCursor)
        assertEquals(1, page.items.size)
        val series = page.items.first()
        assertEquals(10L, series.id)
        assertEquals("The Apothecary Diaries", series.title)
        assertEquals("3 seasons · 60 episodes", series.countSubtitle)
        assertEquals(12L, series.watchedCount)
        assertEquals(20.0, series.progressPct, 0.001)
    }

    @Test
    fun watchItemsCountTextMatchesWebStates() {
        val base = WatchLibraryUiState(
            library = library(LibraryKind.Series, 2032),
            tab = WatchLibraryTab.Items,
            resolvingTab = false,
            itemsTotal = 2032,
            page = PagedUiState(loading = false),
        )
        assertEquals("Loading titles…", watchItemsCountText(base.copy(page = PagedUiState(loading = true))))
        assertEquals("2032 titles", watchItemsCountText(base))
        assertEquals("2032 titles unwatched", watchItemsCountText(base.copy(tab = WatchLibraryTab.Unwatched)))
        assertEquals(
            "2032 titles · 2 filters active",
            watchItemsCountText(base.copy(genre = "Drama", year = 2024)),
        )
        assertEquals(
            "2032 titles · 1 filter active",
            watchItemsCountText(base.copy(genre = "Drama")),
        )
    }
}
