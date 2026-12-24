package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.network.dto.SearchQueryParser
import dev.vundabar.mobile.core.network.dto.SseEvent
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** JVM tests for SSE framing, `@tag`/`!@tag` query parsing and API error mapping. */
class SseAndQueryTest {
    @Test
    fun parserEmitsDataPayloadOnBlankLine() {
        val parser = SseFrameParser()
        assertNull(parser.feedLine("data: {\"type\":\"heartbeat\"}"))
        assertEquals("{\"type\":\"heartbeat\"}", parser.feedLine(""))
        // Consecutive blank lines produce nothing.
        assertNull(parser.feedLine(""))
    }

    @Test
    fun parserIgnoresCommentsAndControlFields() {
        val parser = SseFrameParser()
        assertNull(parser.feedLine(":keep-alive"))
        assertNull(parser.feedLine("event: message"))
        assertNull(parser.feedLine("id: 42"))
        assertNull(parser.feedLine("retry: 5000"))
        assertNull(parser.feedLine("data: {\"type\":\"hello\"}"))
        assertEquals("{\"type\":\"hello\"}", parser.feedLine(""))
    }

    @Test
    fun parserJoinsMultilineDataAndToleratesCrlf() {
        val parser = SseFrameParser()
        assertNull(parser.feedLine("data: {\"type\":\"scan_progress\",\r"))
        assertNull(parser.feedLine("data: \"library_id\":1}\r"))
        assertEquals("{\"type\":\"scan_progress\",\n\"library_id\":1}", parser.feedLine("\r"))
        // A fresh event after the reset is independent.
        assertNull(parser.feedLine("data: second"))
        assertEquals("second", parser.feedLine(""))
    }

    @Test
    fun parserHandlesDataWithoutSpaceAfterColon() {
        val parser = SseFrameParser()
        assertNull(parser.feedLine("data:{\"type\":\"heartbeat\",\"server_time_ms\":1}"))
        assertEquals("{\"type\":\"heartbeat\",\"server_time_ms\":1}", parser.feedLine(""))
    }

    @Test
    fun parserResetDropsPartialEvent() {
        val parser = SseFrameParser()
        assertNull(parser.feedLine("data: partial"))
        parser.reset()
        assertNull(parser.feedLine(""))
        assertNull(parser.feedLine("data: fresh"))
        assertEquals("fresh", parser.feedLine(""))
    }

    @Test
    fun decodeMapsKnownEventsAndIgnoresUnknownPayloads() {
        val hello = SseFrameParser.decode("{\"type\":\"hello\",\"version\":\"1\"}")
        assertNotNull(hello)
        assertTrue(hello is SseEvent.Hello)
        assertNull(SseFrameParser.decode("{\"type\":\"nope\"}"))
        assertNull(SseFrameParser.decode("not json"))
        assertNull(SseFrameParser.decode(""))
    }

    @Test
    fun endToEndStreamOfFramesDecodes() {
        val stream = listOf(
            ":keep-alive",
            "",
            "data: {\"type\":\"hello\",\"version\":\"0.1.0\",\"git_rev\":\"abc\",\"capabilities\":[\"watch\"],\"server_time_ms\":10}",
            "",
            "data: {\"type\":\"heartbeat\",\"server_time_ms\":20}",
            "",
        )
        val parser = SseFrameParser()
        val events = mutableListOf<SseEvent>()
        for (line in stream) {
            val payload = parser.feedLine(line) ?: continue
            SseFrameParser.decode(payload)?.let { events.add(it) }
        }
        assertEquals(2, events.size)
        assertTrue(events[0] is SseEvent.Hello)
        assertTrue(events[1] is SseEvent.Heartbeat)
    }

    @Test
    fun searchQueryParserExtractsIncludeExcludeAndText() {
        val parsed = SearchQueryParser.parse("@isekai dungeon !@harem @slow-life")
        assertEquals("dungeon", parsed.text)
        assertEquals(listOf("isekai", "slow-life"), parsed.includeTags)
        assertEquals(listOf("harem"), parsed.excludeTags)
        assertFalse(parsed.isEmpty)
    }

    @Test
    fun searchQueryParserIncludeWinsOverExcludeAndDedupes() {
        val parsed = SearchQueryParser.parse("@Isekai !@isekai @isekai @Slow-Burn")
        // Include wins: the conflict with !@isekai removes the exclusion.
        assertEquals(listOf("isekai", "slow-burn"), parsed.includeTags)
        assertTrue(parsed.excludeTags.isEmpty())
        assertEquals("", parsed.text)
    }

    @Test
    fun searchQueryParserHandlesBareAtAndBangTokensAsText() {
        val parsed = SearchQueryParser.parse("@ !@ email@example.com plain")
        assertEquals("@ !@ email@example.com plain", parsed.text)
        assertTrue(parsed.includeTags.isEmpty())
        assertTrue(parsed.excludeTags.isEmpty())
    }

    @Test
    fun searchQueryParserEmptyInput() {
        val empty = SearchQueryParser.parse("   ")
        assertTrue(empty.isEmpty)
        assertEquals("", empty.text)
        assertTrue(SearchQueryParser.parse("!@tag-only").isEmpty == false)
        assertEquals(listOf("tag-only"), SearchQueryParser.parse("!@tag-only").excludeTags)
    }

    @Test
    fun searchQueryParserFormatsForChipSync() {
        val parsed = SearchQueryParser.Parsed(
            text = "dungeon",
            includeTags = listOf("isekai"),
            excludeTags = listOf("harem"),
        )
        assertEquals("@isekai !@harem dungeon", SearchQueryParser.format(parsed))
        // Round-trip.
        val reparsed = SearchQueryParser.parse(SearchQueryParser.format(parsed))
        assertEquals(parsed.text, reparsed.text)
        assertEquals(parsed.includeTags, reparsed.includeTags)
        assertEquals(parsed.excludeTags, reparsed.excludeTags)
        // Text-only query keeps plain formatting.
        assertEquals("just words", SearchQueryParser.format(SearchQueryParser.Parsed("just words", emptyList(), emptyList())))
    }

    @Test
    fun apiExceptionMapsErrorEnvelopeAndTransportFailures() {
        val fromNetwork = ApiException.from(java.io.IOException("connection refused"))
        assertTrue(fromNetwork.isNetwork)
        assertEquals("network", fromNetwork.code)
        assertTrue(fromNetwork.userMessage().contains("Can't reach the server"))

        val custom = ApiException.from(ApiException("not_found", "Library not found", 404))
        assertTrue(custom.isNotFound)
        assertEquals("Library not found", custom.userMessage())

        val unauthorized = ApiException("unauthorized", "", 401)
        assertTrue(unauthorized.isUnauthorized)
        assertTrue(unauthorized.userMessage().contains("session expired"))

        val forbidden = ApiException("forbidden", "", 403)
        assertTrue(forbidden.isForbidden)
        assertTrue(forbidden.userMessage().contains("don't have access"))

        val forbiddenWithMessage = ApiException("forbidden", "admin required", 403)
        assertEquals("admin required", forbiddenWithMessage.userMessage())

        val setup = ApiException("setup_required", "", 428)
        assertTrue(setup.isSetupRequired)

        val rate = ApiException("rate_limited", "", 429)
        assertTrue(rate.isRateLimited)
        assertTrue(rate.userMessage().contains("Too many requests"))

        val internal = ApiException.from(IllegalStateException("boom"))
        assertEquals("internal", internal.code)
        assertEquals("boom", internal.message)
    }
}
