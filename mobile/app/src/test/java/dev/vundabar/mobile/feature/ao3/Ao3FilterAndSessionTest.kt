package dev.vundabar.mobile.feature.ao3

import dev.vundabar.mobile.core.network.dto.Ao3SearchQuery
import dev.vundabar.mobile.core.network.dto.Ao3SessionStatus
import dev.vundabar.mobile.core.network.dto.ReadHomeDto
import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.network.dto.WatchHomeDto
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class Ao3FilterAndSessionTest {

    @Test
    fun handoffParserHandlesHeaderPrefixAndMultiline() {
        val raw = "Cookie: _otwarchive_session=abc123; user_credentials=1\nremember_user_token=xyz"
        val cookies = Ao3HandoffParser.parse(raw)
        assertEquals(3, cookies.size)
        assertEquals("_otwarchive_session", cookies[0].name)
        assertEquals("abc123", cookies[0].value)
        assertEquals("remember_user_token", cookies[2].name)
    }

    @Test
    fun searchQuerySerializesRatingSortAndPage() {
        val map = Ao3SearchQuery(
            q = "fate",
            fandom = "Fate/stay night",
            rating = "Teen And Up Audiences",
            sort = "kudos_count",
            page = 2,
            limit = 20,
        ).toQueryMap()
        assertEquals("fate", map["q"])
        assertEquals("Fate/stay night", map["fandom"])
        assertEquals("Teen And Up Audiences", map["rating"])
        assertEquals("kudos_count", map["sort"])
        assertEquals("2", map["page"])
    }

    @Test
    fun luthescaAo3SessionAndLibraryShelvesDecodeCleanly() {
        val sessionJson = """
            {
              "configured": true,
              "authenticated": true,
              "username": "archivist",
              "has_session": true,
              "state": "active",
              "pseuds": ["archivist", "alt"],
              "verified_at": 1700000000000,
              "source": "login",
              "has_user_agent": true
            }
        """.trimIndent()
        val session = VundabarJson.decodeFromString<Ao3SessionStatus>(sessionJson)
        assertTrue(session.hasSession)
        assertEquals("active", session.state)
        assertEquals(listOf("archivist", "alt"), session.pseuds)
        assertEquals("login", session.source)
        assertTrue(session.hasUserAgent)

        val watchHomeJson = """
            {
              "libraries": [],
              "library_shelves": [
                {
                  "library": {"id": 1, "name": "Films", "space": "watch", "kind": "films"},
                  "items": [{"id": 42, "title": "Blade Runner"}]
                }
              ]
            }
        """.trimIndent()
        val watchHome = VundabarJson.decodeFromString<WatchHomeDto>(watchHomeJson)
        assertEquals(1, watchHome.libraryShelves.size)
        assertEquals("Films", watchHome.libraryShelves[0].library.name)
        assertEquals(42L, watchHome.libraryShelves[0].items[0].id)

        val readHomeJson = """
            {
              "libraries": [],
              "library_shelves": [
                {
                  "library": {"id": 2, "name": "Manga", "space": "read", "kind": "manga"},
                  "works": [{"id": 99, "title": "Trigun"}]
                }
              ]
            }
        """.trimIndent()
        val readHome = VundabarJson.decodeFromString<ReadHomeDto>(readHomeJson)
        assertEquals(1, readHome.libraryShelves.size)
        assertEquals("Manga", readHome.libraryShelves[0].library.name)
        assertEquals(99L, readHome.libraryShelves[0].works[0].id)
    }
}
