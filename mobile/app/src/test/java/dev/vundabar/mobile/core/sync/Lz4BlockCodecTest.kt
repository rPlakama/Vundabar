package dev.vundabar.mobile.core.sync

import kotlin.random.Random
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class Lz4BlockCodecTest {
    @Test
    fun roundTripsEmptyAndTinyPayloads() {
        val empty = ByteArray(0)
        val emptyCompressed = Lz4BlockCodec.compressPrependSize(empty)
        assertArrayEquals(byteArrayOf(0, 0, 0, 0), emptyCompressed)
        assertArrayEquals(empty, Lz4BlockCodec.decompressSizePrepended(emptyCompressed))

        for (size in listOf(1, 3, 5, 12, 13, 15, 16, 270)) {
            val data = ByteArray(size) { (it * 7 + 3).toByte() }
            val compressed = Lz4BlockCodec.compressPrependSize(data)
            assertArrayEquals(data, Lz4BlockCodec.decompressSizePrepended(compressed))
        }
    }

    @Test
    fun compressesRepetitiveSyncJsonAndRoundTrips() {
        val items = (0 until 50).joinToString(",") { i ->
            """{"item_id":$i,"position_ms":${i * 15000},"duration_ms":1800000,"watched":false,"client_updated_at":1700000000000}"""
        }
        val raw = """{"watch":[$items]}""".toByteArray(Charsets.UTF_8)
        val compressed = Lz4BlockCodec.compressPrependSize(raw)
        assertTrue(
            "Expected meaningful LZ4 compression (got ${compressed.size} vs ${raw.size})",
            compressed.size < raw.size / 3,
        )
        assertArrayEquals(raw, Lz4BlockCodec.decompressSizePrepended(compressed))
    }

    @Test
    fun roundTripsIncompressibleRandomBytesAndOverlappingRle() {
        val rng = Random(42)
        val randomBytes = rng.nextBytes(4096)
        val compressedRandom = Lz4BlockCodec.compressPrependSize(randomBytes)
        assertArrayEquals(randomBytes, Lz4BlockCodec.decompressSizePrepended(compressedRandom))

        val rle = ByteArray(10_000) { 'A'.code.toByte() }
        val compressedRle = Lz4BlockCodec.compressPrependSize(rle)
        assertTrue(compressedRle.size < 100)
        assertArrayEquals(rle, Lz4BlockCodec.decompressSizePrepended(compressedRle))
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectsTruncatedHeader() {
        Lz4BlockCodec.decompressSizePrepended(byteArrayOf(1, 2))
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectsDecompressionBombPrefix() {
        val bomb = byteArrayOf(0x01, 0x00, 0x80.toByte(), 0x00, 0x00) // 8 MiB + 1
        Lz4BlockCodec.decompressSizePrepended(bomb, maxOutputBytes = 8 * 1024 * 1024)
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectsZeroMatchOffset() {
        // Declared len = 10, token = 0x10 (1 literal + 4 match), 1 literal byte, offset = 0x0000
        val bad = byteArrayOf(10, 0, 0, 0, 0x10, 0x41, 0x00, 0x00)
        Lz4BlockCodec.decompressSizePrepended(bad)
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectsTruncatedTrailingMatch() {
        // Declared len = 1, token = 0x11 (1 literal + non-zero match nibble), 1 literal byte, EOF
        val bad = byteArrayOf(1, 0, 0, 0, 0x11, 0x41)
        Lz4BlockCodec.decompressSizePrepended(bad)
    }

    @Test
    fun decompressesKnownLz4BlockWithSizePrefix() {
        // Hand-verified LZ4 block for "ABCABCABCABCABC" (15 bytes):
        // header: 0F 00 00 00
        // seq: token=0x38 (3 literals, match=4+8=12), "ABC", offset=0x0003
        val expected = "ABCABCABCABCABC".toByteArray(Charsets.UTF_8)
        val encoded = byteArrayOf(
            0x0F, 0x00, 0x00, 0x00,
            0x38, 'A'.code.toByte(), 'B'.code.toByte(), 'C'.code.toByte(),
            0x03, 0x00,
        )
        assertArrayEquals(expected, Lz4BlockCodec.decompressSizePrepended(encoded))
        assertEquals(15, expected.size)
    }
}
