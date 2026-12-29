package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.network.dto.SearchQueryParser
import dev.vundabar.mobile.core.network.dto.SseEvent
import okhttp3.ResponseBody.Companion.toResponseBody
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
    fun searchQueryParserKeepsBothListsAndDedupesWithinEach() {
        val parsed = SearchQueryParser.parse("@Isekai !@isekai @isekai @Slow-Burn !@slow-burn")
        // Same tag in both lists is preserved (the server excludes on conflict).
        assertEquals(listOf("isekai", "slow-burn"), parsed.includeTags)
        assertEquals(listOf("isekai", "slow-burn"), parsed.excludeTags)
        assertEquals("", parsed.text)
    }

    @Test
    fun searchQueryParserDropsBareMarkersAndKeepsEmbeddedAtSignsAsText() {
        val parsed = SearchQueryParser.parse("@ !@ foo@bar !important email@example.com @")
        // Bare `@`/`!@` are empty directives; embedded `@`/`!` stay free text.
        assertEquals("foo@bar !important email@example.com", parsed.text)
        assertTrue(parsed.includeTags.isEmpty())
        assertTrue(parsed.excludeTags.isEmpty())
        assertTrue(SearchQueryParser.parse("@").isEmpty)
        assertTrue(SearchQueryParser.parse("!@").isEmpty)
        assertTrue(SearchQueryParser.parse("@\"\" !@\"\"").isEmpty)
        // `#`/`?` stay in the text; `@tag#1` is one directive value.
        val punct = SearchQueryParser.parse("what? #isekai @tag#1")
        assertEquals("what? #isekai", punct.text)
        assertEquals(listOf("tag#1"), punct.includeTags)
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
    fun searchQueryParserSupportsQuotedMultiWordDirectivesAndFreeText() {
        val parsed = SearchQueryParser.parse(
            "dragon @\"Watch A\" !@\"Read B\" @\"science fiction\" !@\"slow burn\" tail",
        )
        assertEquals("dragon tail", parsed.text)
        assertEquals(listOf("watch a", "science fiction"), parsed.includeTags)
        assertEquals(listOf("read b", "slow burn"), parsed.excludeTags)
        // Quoted free text groups words and strips the quotes.
        val free = SearchQueryParser.parse("\"science fiction\" @tag")
        assertEquals("science fiction", free.text)
        assertEquals(listOf("tag"), free.includeTags)
        // Quotes may cover only part of a token; surrounding characters stay.
        val mixed = SearchQueryParser.parse("foo\" bar\" @\"  spaced  \"")
        assertEquals("foo bar", mixed.text)
        assertEquals(listOf("spaced"), mixed.includeTags)
        // Unicode case folding applies to multi-word names.
        val unicode = SearchQueryParser.parse("@\"Über Alles\" @\"ÄCTION\"")
        assertEquals(listOf("über alles", "äction"), unicode.includeTags)
        assertTrue(unicode.excludeTags.isEmpty())
    }

    @Test
    fun searchQueryParserUnclosedQuotesConsumeToEnd() {
        val tag = SearchQueryParser.parse("@\"science fiction")
        assertEquals(listOf("science fiction"), tag.includeTags)
        assertTrue(tag.text.isEmpty())
        val exclude = SearchQueryParser.parse("dragon !@\"Read B")
        assertEquals("dragon", exclude.text)
        assertEquals(listOf("read b"), exclude.excludeTags)
        val free = SearchQueryParser.parse("\"science fiction")
        assertEquals("science fiction", free.text)
        assertTrue(free.includeTags.isEmpty())
        // A later directive inside the unclosed quote is part of the name/text.
        val swallowed = SearchQueryParser.parse("@\"Watch A @fantasy")
        assertEquals(listOf("watch a @fantasy"), swallowed.includeTags)
        assertTrue(swallowed.text.isEmpty())
        val freeSwallowed = SearchQueryParser.parse("prefix \"free @tag")
        assertEquals("prefix free @tag", freeSwallowed.text)
        assertTrue(freeSwallowed.includeTags.isEmpty())
    }

    @Test
    fun searchQueryParserFormatsMultiWordTagsAndRoundTrips() {
        val parsed = SearchQueryParser.parse(
            "@\"Watch A\" !@\"Read B\" @\"science fiction\" dragon \"free text\"",
        )
        assertEquals(
            "@\"watch a\" @\"science fiction\" !@\"read b\" dragon free text",
            SearchQueryParser.format(parsed),
        )
        assertEquals(parsed, SearchQueryParser.parse(SearchQueryParser.format(parsed)))
        // An unclosed input quote formats closed and still re-parses identically.
        val unclosed = SearchQueryParser.parse("dragon !@\"Read B")
        assertEquals("!@\"read b\" dragon", SearchQueryParser.format(unclosed))
        assertEquals(unclosed, SearchQueryParser.parse(SearchQueryParser.format(unclosed)))
        // Free text that looks like a directive (it came from a quoted span) is
        // quoted as a whole so re-parsing keeps it as text.
        val directiveLikeText = SearchQueryParser.parse("\"@watch\" !important \"!@foo\"")
        assertEquals("@watch !important !@foo", directiveLikeText.text)
        assertTrue(directiveLikeText.includeTags.isEmpty())
        assertTrue(directiveLikeText.excludeTags.isEmpty())
        val formatted = SearchQueryParser.format(directiveLikeText)
        assertEquals("\"@watch !important !@foo\"", formatted)
        assertEquals(directiveLikeText, SearchQueryParser.parse(formatted))
        // A tag present in both lists round-trips through format unchanged.
        val both = SearchQueryParser.parse("@tag !@tag")
        assertEquals("@tag !@tag", SearchQueryParser.format(both))
        assertEquals(both, SearchQueryParser.parse(SearchQueryParser.format(both)))
    }

    @Test
    fun searchQueryParserFormatTagQuotesMultiWordNames() {
        assertEquals("@fantasy", SearchQueryParser.formatTag("fantasy"))
        assertEquals("@\"watch a\"", SearchQueryParser.formatTag("watch a"))
        assertEquals("@\"science fiction\"", SearchQueryParser.formatTag("science fiction"))
        assertEquals("!@harem", SearchQueryParser.formatTag("harem", exclude = true))
        assertEquals("!@\"read b\"", SearchQueryParser.formatTag("read b", exclude = true))
    }

    @Test
    fun searchQueryParserTogglesOnlyEditTheirOwnList() {
        // `@tag !@tag` keeps both; removing the include leaves only the exclusion.
        val both = SearchQueryParser.parse("@tag !@tag")
        assertEquals(listOf("tag"), both.includeTags)
        assertEquals(listOf("tag"), both.excludeTags)
        assertEquals("!@tag", SearchQueryParser.format(SearchQueryParser.toggleInclude(both, "tag")))
        assertEquals("@tag", SearchQueryParser.format(SearchQueryParser.toggleExclude(both, "tag")))
        // Adding an exclusion does not drop an existing inclusion.
        val included = SearchQueryParser.parse("dungeon @isekai")
        val excluded = SearchQueryParser.toggleExclude(included, "Isekai")
        assertEquals(listOf("isekai"), excluded.includeTags)
        assertEquals(listOf("isekai"), excluded.excludeTags)
        assertEquals("@isekai !@isekai dungeon", SearchQueryParser.format(excluded))
        // Adding an include does not drop an existing exclusion.
        val onlyExcluded = SearchQueryParser.parse("!@harem dungeon")
        val withInclude = SearchQueryParser.toggleInclude(onlyExcluded, "Harem")
        assertEquals(listOf("harem"), withInclude.includeTags)
        assertEquals(listOf("harem"), withInclude.excludeTags)
        // Toggling an existing entry removes it; blank tags are a no-op.
        assertEquals("dungeon", SearchQueryParser.format(SearchQueryParser.toggleInclude(included, "isekai")))
        assertEquals("dungeon", SearchQueryParser.format(SearchQueryParser.toggleExclude(onlyExcluded, "harem")))
        assertEquals(included, SearchQueryParser.toggleInclude(included, "  "))
        // Multi-word tags normalize and quote on format.
        val multi = SearchQueryParser.toggleInclude(SearchQueryParser.parse("dungeon"), "  Watch A  ")
        assertEquals("@\"watch a\" dungeon", SearchQueryParser.format(multi))
        assertEquals(multi, SearchQueryParser.parse(SearchQueryParser.format(multi)))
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

        val dns = ApiException.from(java.net.UnknownHostException("media.example.com"))
        assertTrue(dns.isNetwork)
        assertTrue(dns.userMessage().contains("host not found"))

        val tls = ApiException.from(javax.net.ssl.SSLException("handshake failed"))
        assertTrue(tls.isNetwork)
        assertTrue(tls.userMessage().contains("TLS"))

        val timeout = ApiException.from(java.net.SocketTimeoutException("timeout"))
        assertTrue(timeout.isNetwork)
        assertTrue(timeout.userMessage().contains("timed out"))

        val nonJson = ApiException.from(kotlinx.serialization.SerializationException("Unexpected token <"))
        assertEquals("invalid_response", nonJson.code)
        assertTrue(nonJson.userMessage().contains("not JSON"))

        val html502 = retrofit2.Response.error<String>(
            502,
            "<html>Bad Gateway</html>".toResponseBody(null),
        )
        val from502 = ApiException.from(retrofit2.HttpException(html502))
        assertEquals(502, from502.status)
        assertTrue(from502.userMessage().contains("502"))

        val html530 = retrofit2.Response.error<String>(
            530,
            "<html>Tunnel error</html>".toResponseBody(null),
        )
        val from530 = ApiException.from(retrofit2.HttpException(html530))
        assertEquals(530, from530.status)
        assertTrue(from530.userMessage().contains("530"))
    }

    @Test
    fun apiExceptionCallMapsFailuresAndPreservesSuccessAndCancellation() {
        val fakeFailure = fakeCall<String>(onEnqueue = { it.onFailure(this, java.net.UnknownHostException("bad.host")) })
        var caught: Throwable? = null
        ApiExceptionCall(fakeFailure).enqueue(object : retrofit2.Callback<String> {
            override fun onResponse(call: retrofit2.Call<String>, response: retrofit2.Response<String>) = Unit
            override fun onFailure(call: retrofit2.Call<String>, t: Throwable) {
                caught = t
            }
        })
        assertTrue(caught is ApiException)
        assertTrue((caught as ApiException).isNetwork)
        assertTrue((caught as ApiException).userMessage().contains("host not found"))

        val fakeErrorHttp = fakeCall<String>(
            onEnqueue = {
                it.onResponse(
                    this,
                    retrofit2.Response.error(530, "<html>down</html>".toResponseBody(null)),
                )
            },
        )
        caught = null
        ApiExceptionCall(fakeErrorHttp).enqueue(object : retrofit2.Callback<String> {
            override fun onResponse(call: retrofit2.Call<String>, response: retrofit2.Response<String>) = Unit
            override fun onFailure(call: retrofit2.Call<String>, t: Throwable) {
                caught = t
            }
        })
        assertTrue(caught is ApiException)
        assertEquals(530, (caught as ApiException).status)

        val fakeCancel = fakeCall<String>(onEnqueue = { it.onFailure(this, kotlinx.coroutines.CancellationException("cancelled")) })
        caught = null
        ApiExceptionCall(fakeCancel).enqueue(object : retrofit2.Callback<String> {
            override fun onResponse(call: retrofit2.Call<String>, response: retrofit2.Response<String>) = Unit
            override fun onFailure(call: retrofit2.Call<String>, t: Throwable) {
                caught = t
            }
        })
        assertTrue(caught is kotlinx.coroutines.CancellationException)

        var okBody: String? = null
        val fakeOk = fakeCall<String>(onEnqueue = { it.onResponse(this, retrofit2.Response.success("ok")) })
        ApiExceptionCall(fakeOk).enqueue(object : retrofit2.Callback<String> {
            override fun onResponse(call: retrofit2.Call<String>, response: retrofit2.Response<String>) {
                okBody = response.body()
            }
            override fun onFailure(call: retrofit2.Call<String>, t: Throwable) = Unit
        })
        assertEquals("ok", okBody)
    }

    private fun <T> fakeCall(
        onEnqueue: retrofit2.Call<T>.(retrofit2.Callback<T>) -> Unit,
    ): retrofit2.Call<T> = object : retrofit2.Call<T> {
        override fun enqueue(callback: retrofit2.Callback<T>) = onEnqueue(callback)
        override fun isExecuted(): Boolean = false
        override fun clone(): retrofit2.Call<T> = this
        override fun isCanceled(): Boolean = false
        override fun cancel() = Unit
        override fun execute(): retrofit2.Response<T> = throw UnsupportedOperationException()
        override fun request(): okhttp3.Request = okhttp3.Request.Builder().url("http://vundabar.invalid/").build()
        override fun timeout(): okio.Timeout = okio.Timeout.NONE
    }
}
