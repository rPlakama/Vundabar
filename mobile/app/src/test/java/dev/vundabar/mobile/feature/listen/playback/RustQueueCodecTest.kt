package dev.vundabar.mobile.feature.listen.playback

import dev.vundabar.mobile.core.network.dto.VundabarJson
import dev.vundabar.mobile.core.rust.RustPlayerBridge
import dev.vundabar.mobile.core.rust.RustPlayerSnapshot
import dev.vundabar.mobile.core.rust.RustQueueCodec
import dev.vundabar.mobile.core.rust.RustQueueCommand
import dev.vundabar.mobile.core.rust.RustQueueItem
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Wire-contract tests for the JNI queue models: every command action must
 * encode exactly the top-level keys the Rust `nativeQueueCommand` handler
 * reads, queue items must carry the 20 contract fields, and snapshot parsing
 * must accept the new queue fields with backward-compatible defaults.
 */
class RustQueueCodecTest {
    private val itemKeys = listOf(
        "item_id", "url", "is_hls", "is_local_file", "title", "artist", "album",
        "cover_url", "duration_ms", "mime_type", "tier", "codecs", "session_id",
        "base_url", "auth_header_name", "auth_header_value", "csrf_token",
        "start_position_ms", "hls_start_ms", "prefer_software_decode",
    )
    private val optionalItemKeys = setOf(
        "cover_url", "mime_type", "tier", "codecs", "session_id",
        "base_url", "auth_header_name", "auth_header_value", "csrf_token",
    )

    private fun parse(json: String): JsonObject = RustQueueCodec.json.parseToJsonElement(json).jsonObject

    private fun fullItem(): RustQueueItem = RustQueueItem(
        itemId = 42L,
        url = "https://host/api/v1/listen/stream/direct/7",
        isHls = false,
        isLocalFile = false,
        title = "Song",
        artist = "Artist",
        album = "Album",
        coverUrl = "https://host/cover.jpg",
        durationMs = 210_000L,
        mimeType = "audio/flac",
        tier = "direct",
        codecs = "flac",
        sessionId = "sess-1",
        baseUrl = "https://host",
        authHeaderName = "Authorization",
        authHeaderValue = "Bearer vnd_x",
        csrfToken = "csrf-1",
        startPositionMs = 1_500L,
        hlsStartMs = 0L,
        preferSoftwareDecode = true,
    )

    @Test
    fun queueItemEncodesAllTwentyContractFields() {
        val json = parse(RustQueueCodec.encodeItem(fullItem()))
        assertEquals(itemKeys, json.keys.toList())
        assertEquals(42L, json["item_id"]!!.jsonPrimitive.long)
        assertEquals("https://host/api/v1/listen/stream/direct/7", json["url"]!!.jsonPrimitive.content)
        assertFalse(json["is_hls"]!!.jsonPrimitive.boolean)
        assertFalse(json["is_local_file"]!!.jsonPrimitive.boolean)
        assertEquals("Song", json["title"]!!.jsonPrimitive.content)
        assertEquals("Artist", json["artist"]!!.jsonPrimitive.content)
        assertEquals("Album", json["album"]!!.jsonPrimitive.content)
        assertEquals("https://host/cover.jpg", json["cover_url"]!!.jsonPrimitive.content)
        assertEquals(210_000L, json["duration_ms"]!!.jsonPrimitive.long)
        assertEquals("audio/flac", json["mime_type"]!!.jsonPrimitive.content)
        assertEquals("direct", json["tier"]!!.jsonPrimitive.content)
        assertEquals("flac", json["codecs"]!!.jsonPrimitive.content)
        assertEquals("sess-1", json["session_id"]!!.jsonPrimitive.content)
        assertEquals("https://host", json["base_url"]!!.jsonPrimitive.content)
        assertEquals("Authorization", json["auth_header_name"]!!.jsonPrimitive.content)
        assertEquals("Bearer vnd_x", json["auth_header_value"]!!.jsonPrimitive.content)
        assertEquals("csrf-1", json["csrf_token"]!!.jsonPrimitive.content)
        assertEquals(1_500L, json["start_position_ms"]!!.jsonPrimitive.long)
        assertEquals(0L, json["hls_start_ms"]!!.jsonPrimitive.long)
        assertTrue(json["prefer_software_decode"]!!.jsonPrimitive.boolean)
    }

    @Test
    fun queueItemAlwaysEmitsRequiredAndNonOptionalFieldsAndOmitsNullOptionals() {
        val minimal = RustQueueItem(
            itemId = 9L,
            url = "/data/music/a.flac",
            isLocalFile = true,
            title = "Local",
            artist = "A",
            album = "B",
            durationMs = 1_000L,
        )
        val json = parse(RustQueueCodec.encodeItem(minimal))
        val required = listOf(
            "item_id", "url", "is_hls", "is_local_file", "title", "artist", "album",
            "duration_ms", "start_position_ms", "hls_start_ms", "prefer_software_decode",
        )
        assertTrue(json.keys.containsAll(required))
        assertTrue(json.keys.none { it in optionalItemKeys })
        assertTrue(json["is_local_file"]!!.jsonPrimitive.boolean)
        assertTrue(json["prefer_software_decode"]!!.jsonPrimitive.boolean.not())
    }

    @Test
    fun queueItemRoundTripsThroughCodec() {
        val item = fullItem()
        val decoded = RustQueueCodec.json.decodeFromString(RustQueueItem.serializer(), RustQueueCodec.encodeItem(item))
        assertEquals(item, decoded)
    }

    @Test
    fun setQueueEncodesExactlySetQueuePayload() {
        val command = RustQueueCommand.setQueue(
            items = listOf(fullItem()),
            startIndex = 0,
            shuffle = false,
            repeat = "all",
            autoplay = true,
        )
        val json = parse(RustQueueCodec.encodeCommand(command))
        assertEquals(listOf("action", "items", "start_index", "shuffle", "repeat", "autoplay"), json.keys.toList())
        assertEquals("set_queue", json["action"]!!.jsonPrimitive.content)
        assertEquals(1, json["items"]!!.jsonArray.size)
        assertEquals(0, json["start_index"]!!.jsonPrimitive.int)
        assertFalse(json["shuffle"]!!.jsonPrimitive.boolean)
        assertEquals("all", json["repeat"]!!.jsonPrimitive.content)
        assertTrue(json["autoplay"]!!.jsonPrimitive.boolean)
        assertEquals(itemKeys, json["items"]!!.jsonArray[0].jsonObject.keys.toList())
    }

    @Test
    fun setQueueEncodesFalseFlagsExplicitly() {
        val json = parse(
            RustQueueCodec.encodeCommand(
                RustQueueCommand.setQueue(
                    items = listOf(fullItem()),
                    startIndex = 2,
                    shuffle = false,
                    repeat = "off",
                    autoplay = false,
                ),
            ),
        )
        assertEquals(2, json["start_index"]!!.jsonPrimitive.int)
        assertFalse(json["shuffle"]!!.jsonPrimitive.boolean)
        assertEquals("off", json["repeat"]!!.jsonPrimitive.content)
        assertFalse(json["autoplay"]!!.jsonPrimitive.boolean)
    }

    @Test
    fun enqueueAndPlayNextCarryOnlyTheItemPayload() {
        val item = fullItem()
        val enqueue = parse(RustQueueCodec.encodeCommand(RustQueueCommand.enqueue(item)))
        assertEquals(listOf("action", "item"), enqueue.keys.toList())
        assertEquals("enqueue", enqueue["action"]!!.jsonPrimitive.content)
        assertEquals(42L, enqueue["item"]!!.jsonObject["item_id"]!!.jsonPrimitive.long)

        val playNext = parse(RustQueueCodec.encodeCommand(RustQueueCommand.playNext(item)))
        assertEquals(listOf("action", "item"), playNext.keys.toList())
        assertEquals("play_next", playNext["action"]!!.jsonPrimitive.content)
        assertEquals("Song", playNext["item"]!!.jsonObject["title"]!!.jsonPrimitive.content)
    }

    @Test
    fun playIndexRemoveAtMoveAndSetShuffleEncodeOnlyTheirPayloads() {
        val playIndex = parse(RustQueueCodec.encodeCommand(RustQueueCommand.playIndex(3)))
        assertEquals(listOf("action", "index"), playIndex.keys.toList())
        assertEquals("play_index", playIndex["action"]!!.jsonPrimitive.content)
        assertEquals(3, playIndex["index"]!!.jsonPrimitive.int)

        val playIndexZero = parse(RustQueueCodec.encodeCommand(RustQueueCommand.playIndex(0)))
        assertEquals(0, playIndexZero["index"]!!.jsonPrimitive.int)

        val removeAt = parse(RustQueueCodec.encodeCommand(RustQueueCommand.removeAt(1)))
        assertEquals(listOf("action", "index"), removeAt.keys.toList())
        assertEquals("remove_at", removeAt["action"]!!.jsonPrimitive.content)
        assertEquals(1, removeAt["index"]!!.jsonPrimitive.int)

        val move = parse(RustQueueCodec.encodeCommand(RustQueueCommand.move(0, 2)))
        assertEquals(listOf("action", "from", "to"), move.keys.toList())
        assertEquals("move", move["action"]!!.jsonPrimitive.content)
        assertEquals(0, move["from"]!!.jsonPrimitive.int)
        assertEquals(2, move["to"]!!.jsonPrimitive.int)

        val shuffleOn = parse(RustQueueCodec.encodeCommand(RustQueueCommand.setShuffle(true)))
        assertEquals(listOf("action", "enabled"), shuffleOn.keys.toList())
        assertEquals("set_shuffle", shuffleOn["action"]!!.jsonPrimitive.content)
        assertTrue(shuffleOn["enabled"]!!.jsonPrimitive.boolean)
        val shuffleOff = parse(RustQueueCodec.encodeCommand(RustQueueCommand.setShuffle(false)))
        assertFalse(shuffleOff["enabled"]!!.jsonPrimitive.boolean)
    }

    @Test
    fun bareActionsEncodeOnlyTheActionField() {
        val expected = mapOf(
            RustQueueCommand.next() to "next",
            RustQueueCommand.previous() to "previous",
            RustQueueCommand.cycleRepeat() to "cycle_repeat",
            RustQueueCommand.clear() to "clear",
        )
        for ((command, action) in expected) {
            val json = parse(RustQueueCodec.encodeCommand(command))
            assertEquals(listOf("action"), json.keys.toList())
            assertEquals(action, json["action"]!!.jsonPrimitive.content)
        }
    }

    @Test
    fun commandRoundTripsThroughCodec() {
        val command = RustQueueCommand.move(1, 4)
        val decoded = RustQueueCodec.json.decodeFromString(RustQueueCommand.serializer(), RustQueueCodec.encodeCommand(command))
        assertEquals(command, decoded)
    }

    @Test
    fun snapshotDecodesNewQueueFields() {
        val json = """
            {"state":"playing","position_ms":1234,"duration_ms":240000,
             "queue_index":2,"queue_len":5,"shuffle":true,"repeat":"all",
             "current_title":"Song 3","current_artist":"Artist 3","current_album":"Album 3",
             "current_cover_url":"https://host/c.jpg","is_audio_only":true}
        """.trimIndent()
        val snap = VundabarJson.decodeFromString<RustPlayerSnapshot>(json)
        assertEquals("playing", snap.state)
        assertEquals(1_234L, snap.positionMs)
        assertEquals(240_000L, snap.durationMs)
        assertEquals(2, snap.queueIndex)
        assertEquals(5, snap.queueLen)
        assertTrue(snap.shuffle)
        assertEquals("all", snap.repeat)
        assertEquals("Song 3", snap.currentTitle)
        assertEquals("Artist 3", snap.currentArtist)
        assertEquals("Album 3", snap.currentAlbum)
        assertEquals("https://host/c.jpg", snap.currentCoverUrl)
        assertTrue(snap.isAudioOnly)
    }

    @Test
    fun legacySnapshotWithoutQueueFieldsUsesContractDefaults() {
        val json = """{"state":"idle","position_ms":0,"duration_ms":0,"error":null}"""
        val snap = VundabarJson.decodeFromString<RustPlayerSnapshot>(json)
        assertEquals("idle", snap.state)
        assertEquals(-1, snap.queueIndex)
        assertEquals(0, snap.queueLen)
        assertFalse(snap.shuffle)
        assertEquals("off", snap.repeat)
        assertEquals("", snap.currentTitle)
        assertEquals("", snap.currentArtist)
        assertEquals("", snap.currentAlbum)
        assertNull(snap.currentCoverUrl)
        assertFalse(snap.isAudioOnly)
        assertNull(snap.error)
    }

    @Test
    fun snapshotIgnoresUnknownFieldsAndAcceptsNullCover() {
        val json = """
            {"state":"paused","position_ms":10,"queue_index":0,"queue_len":1,
             "current_cover_url":null,"future_field":{"nested":true},"is_audio_only":false}
        """.trimIndent()
        val snap = VundabarJson.decodeFromString<RustPlayerSnapshot>(json)
        assertEquals("paused", snap.state)
        assertEquals(0, snap.queueIndex)
        assertEquals(1, snap.queueLen)
        assertNull(snap.currentCoverUrl)
        assertFalse(snap.isAudioOnly)
    }

    @Test
    fun snapshotRoundTripsThroughCodecJson() {
        val snap = RustPlayerSnapshot(
            state = "playing",
            positionMs = 42L,
            durationMs = 100L,
            queueIndex = 1,
            queueLen = 3,
            shuffle = true,
            repeat = "one",
            currentTitle = "T",
            currentArtist = "A",
            currentAlbum = "B",
            currentCoverUrl = "/c.jpg",
            isAudioOnly = true,
        )
        val raw = RustQueueCodec.json.encodeToString(RustPlayerSnapshot.serializer(), snap)
        val decoded = VundabarJson.decodeFromString<RustPlayerSnapshot>(raw)
        assertEquals(snap, decoded)
    }

    @Test
    fun safeBridgeWrappersRejectInvalidHandlesWithoutThrowing() {
        assertFalse(RustPlayerBridge.queueCommandSafe(0L, RustQueueCommand.next()))
        assertFalse(RustPlayerBridge.queueCommandJsonSafe(0L, """{"action":"next"}"""))
        assertFalse(RustPlayerBridge.queueCommandJsonSafe(-1L, """{"action":"next"}"""))
        assertFalse(RustPlayerBridge.playSafe(0L))
        assertFalse(RustPlayerBridge.pauseSafe(0L))
        assertFalse(RustPlayerBridge.seekSafe(0L, 10L))
        assertFalse(RustPlayerBridge.setRateSafe(0L, 1f))
        assertFalse(RustPlayerBridge.setVolumeSafe(0L, 1f))
        assertNull(RustPlayerBridge.snapshotSafe(0L))
        RustPlayerBridge.destroySafe(0L)
        // A positive handle on a JVM without the native `.so` must degrade, never crash.
        assertFalse(RustPlayerBridge.queueCommandJsonSafe(7L, """{"action":"next"}"""))
    }
}
