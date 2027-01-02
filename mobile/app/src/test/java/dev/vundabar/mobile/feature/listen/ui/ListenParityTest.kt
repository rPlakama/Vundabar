package dev.vundabar.mobile.feature.listen.ui

import dev.vundabar.mobile.core.network.dto.ListenLyricsDto
import dev.vundabar.mobile.core.network.dto.VundabarJson
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ListenParityTest {

    @Test
    fun lyricsDtoDecodesLocalLrcAndLrclibFallback() {
        val local: ListenLyricsDto = VundabarJson.decodeFromString(
            """{"track_id":7,"source":"local","instrumental":false,"plain_lyrics":"Hello world","synced_lyrics":"[00:01.00]Hello world"}""",
        )
        assertNull(local.provider)
        assertEquals("Local .lrc", local.sourceLabel)
        assertEquals("Hello world", local.displayText)

        val remote: ListenLyricsDto = VundabarJson.decodeFromString(
            """{"track_id":8,"provider":"lrclib","source":"lrclib","instrumental":false,"plain_lyrics":"Remote line"}""",
        )
        assertEquals("LRCLIB", remote.sourceLabel)
        assertEquals("Remote line", remote.displayText)

        val instrumental: ListenLyricsDto = VundabarJson.decodeFromString(
            """{"track_id":9,"source":"lrclib","instrumental":true}""",
        )
        assertTrue(instrumental.instrumental)
        assertNull(instrumental.displayText)
    }

    @Test
    fun listenQueriesIncludeSortOrderSearchAndFilters() {
        val albums = listenAlbumsQuery(
            cursor = "c1",
            limit = 24,
            sort = "year",
            order = "desc",
            q = "Dawn",
            year = "2024",
            genre = "Rock",
        )
        assertEquals("c1", albums["cursor"])
        assertEquals("24", albums["limit"])
        assertEquals("year", albums["sort"])
        assertEquals("desc", albums["order"])
        assertEquals("Dawn", albums["q"])
        assertEquals("2024", albums["year"])
        assertEquals("Rock", albums["genre"])

        val tracks = listenTracksQuery(
            sort = "duration",
            order = "asc",
            q = " ",
            liked = true,
        )
        assertEquals("duration", tracks["sort"])
        assertEquals("asc", tracks["order"])
        assertEquals("true", tracks["liked"])
        assertNull(tracks["q"])

        val artists = listenArtistsQuery(sort = "albums", order = "desc", q = "Ada")
        assertEquals("albums", artists["sort"])
        assertEquals("desc", artists["order"])
        assertEquals("Ada", artists["q"])
    }
}
