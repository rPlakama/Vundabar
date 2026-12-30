package dev.vundabar.mobile.core.sync

import java.io.ByteArrayOutputStream
import java.util.Arrays

/**
 * Pure-Kotlin, zero-dependency LZ4 block codec wire-compatible with Rust's
 * `lz4_flex::compress_prepend_size` and `lz4_flex::decompress_size_prepended`.
 *
 * Wire format:
 * - Bytes 0..3: uncompressed payload length as unsigned 32-bit little-endian.
 * - Bytes 4..n: standard LZ4 raw block stream.
 *
 * Kept free of Android imports so it stays inside the verified offline Gradle
 * dependency set and is directly JVM-unit-testable against Rust test vectors.
 */
object Lz4BlockCodec {
    const val CONTENT_TYPE: String = "application/vnd.vundabar.lz4"
    const val DEFAULT_MAX_OUTPUT_BYTES: Int = 8 * 1024 * 1024

    private const val MIN_MATCH = 4
    private const val LAST_LITERALS = 5
    private const val MF_LIMIT = 12
    private const val MAX_DISTANCE = 65_535
    private const val HASH_LOG = 12
    private const val HASH_SIZE = 1 shl HASH_LOG
    private const val HASH_MULTIPLIER = -1_640_531_535 // 0x9E3779B1

    /** Compress [input] into the size-prepended LZ4 block format. */
    fun compressPrependSize(input: ByteArray): ByteArray {
        val len = input.size
        val out = ByteArrayOutputStream(len.coerceAtMost(1024) + 16)
        writeLe32(out, len)
        if (len == 0) return out.toByteArray()

        if (len < MF_LIMIT + 1) {
            emitLiteralsOnly(out, input, 0, len)
            return out.toByteArray()
        }

        val hashTable = IntArray(HASH_SIZE)
        Arrays.fill(hashTable, -1)

        var ip = 0
        var anchor = 0
        val matchLimit = len - LAST_LITERALS
        val mflimitPlusOne = len - MF_LIMIT

        hashTable[hash4(input, ip)] = ip
        ip += 1

        while (ip <= mflimitPlusOne) {
            val h = hash4(input, ip)
            val ref = hashTable[h]
            hashTable[h] = ip

            if (ref < 0 || ip - ref > MAX_DISTANCE || !equals4(input, ref, ip)) {
                ip += 1
                continue
            }

            // Compute literal run length and match length (>= MIN_MATCH).
            val litLen = ip - anchor
            var matchLen = MIN_MATCH
            while (ip + matchLen < matchLimit && input[ref + matchLen] == input[ip + matchLen]) {
                matchLen += 1
            }

            val litToken = litLen.coerceAtMost(15)
            val matchToken = (matchLen - MIN_MATCH).coerceAtMost(15)
            out.write((litToken shl 4) or matchToken)

            if (litLen >= 15) writeVarint(out, litLen - 15)
            out.write(input, anchor, litLen)

            val offset = ip - ref
            out.write(offset and 0xFF)
            out.write((offset ushr 8) and 0xFF)

            if (matchLen - MIN_MATCH >= 15) writeVarint(out, matchLen - MIN_MATCH - 15)

            ip += matchLen
            anchor = ip

            if (ip <= mflimitPlusOne) {
                hashTable[hash4(input, ip - 2)] = ip - 2
                hashTable[hash4(input, ip)] = ip
                ip += 1
            }
        }

        // Trailing literals (mandatory final sequence without offset/match).
        emitLiteralsOnly(out, input, anchor, len - anchor)
        return out.toByteArray()
    }

    /**
     * Decompress a size-prepended LZ4 block payload with strict bounds checks
     * and an allocation cap ([maxOutputBytes]) checked before allocating.
     */
    fun decompressSizePrepended(
        input: ByteArray,
        maxOutputBytes: Int = DEFAULT_MAX_OUTPUT_BYTES,
    ): ByteArray {
        require(input.size >= 4) { "Truncated LZ4 header" }
        val declaredLong = readLe32Unsigned(input, 0)
        require(declaredLong <= maxOutputBytes.toLong()) {
            "Decompressed LZ4 payload exceeds cap ($declaredLong > $maxOutputBytes)"
        }
        val expectedLen = declaredLong.toInt()
        if (expectedLen == 0) {
            require(input.size == 4) { "Unexpected trailing bytes for empty LZ4 payload" }
            return ByteArray(0)
        }

        val output = ByteArray(expectedLen)
        var inPos = 4
        var outPos = 0

        while (inPos < input.size) {
            val token = input[inPos++].toInt() and 0xFF

            // Literal run.
            var litLen = token ushr 4
            if (litLen == 15) {
                while (true) {
                    require(inPos < input.size) { "Truncated LZ4 literal length" }
                    val extra = input[inPos++].toInt() and 0xFF
                    litLen = addLengthChecked(litLen, extra, maxOutputBytes)
                    if (extra != 255) break
                }
            }
            require(litLen <= input.size - inPos) { "Truncated LZ4 literal bytes" }
            require(litLen <= expectedLen - outPos) { "LZ4 literal overflows declared size" }
            System.arraycopy(input, inPos, output, outPos, litLen)
            inPos += litLen
            outPos += litLen

            if (inPos >= input.size) {
                require((token and 0x0F) == 0) { "Truncated LZ4 match sequence" }
                break
            }

            // Match offset (16-bit LE).
            require(2 <= input.size - inPos) { "Truncated LZ4 match offset" }
            val offset = (input[inPos].toInt() and 0xFF) or ((input[inPos + 1].toInt() and 0xFF) shl 8)
            inPos += 2
            require(offset in 1..outPos) { "Invalid LZ4 match offset: $offset (outPos=$outPos)" }

            // Match length.
            var matchLen = (token and 0x0F) + MIN_MATCH
            if ((token and 0x0F) == 15) {
                while (true) {
                    require(inPos < input.size) { "Truncated LZ4 match length" }
                    val extra = input[inPos++].toInt() and 0xFF
                    matchLen = addLengthChecked(matchLen, extra, maxOutputBytes)
                    if (extra != 255) break
                }
            }
            require(matchLen <= expectedLen - outPos) { "LZ4 match overflows declared size" }

            // Byte-by-byte copy handles overlapping RLE matches correctly.
            var src = outPos - offset
            for (i in 0 until matchLen) {
                output[outPos++] = output[src++]
            }
        }

        require(outPos == expectedLen) { "LZ4 output size mismatch ($outPos != $expectedLen)" }
        return output
    }

    private fun emitLiteralsOnly(out: ByteArrayOutputStream, input: ByteArray, start: Int, len: Int) {
        val litToken = len.coerceAtMost(15)
        out.write(litToken shl 4)
        if (len >= 15) writeVarint(out, len - 15)
        out.write(input, start, len)
    }

    private fun writeVarint(out: ByteArrayOutputStream, remainingInit: Int) {
        var rem = remainingInit
        while (rem >= 255) {
            out.write(255)
            rem -= 255
        }
        out.write(rem)
    }

    private fun writeLe32(out: ByteArrayOutputStream, value: Int) {
        out.write(value and 0xFF)
        out.write((value ushr 8) and 0xFF)
        out.write((value ushr 16) and 0xFF)
        out.write((value ushr 24) and 0xFF)
    }

    private fun readLe32Unsigned(input: ByteArray, pos: Int): Long =
        (input[pos].toLong() and 0xFFL) or
            ((input[pos + 1].toLong() and 0xFFL) shl 8) or
            ((input[pos + 2].toLong() and 0xFFL) shl 16) or
            ((input[pos + 3].toLong() and 0xFFL) shl 24)

    private fun readLe32Int(input: ByteArray, pos: Int): Int =
        (input[pos].toInt() and 0xFF) or
            ((input[pos + 1].toInt() and 0xFF) shl 8) or
            ((input[pos + 2].toInt() and 0xFF) shl 16) or
            ((input[pos + 3].toInt() and 0xFF) shl 24)

    private fun hash4(input: ByteArray, pos: Int): Int =
        (readLe32Int(input, pos) * HASH_MULTIPLIER) ushr (32 - HASH_LOG)

    private fun equals4(input: ByteArray, a: Int, b: Int): Boolean =
        input[a] == input[b] &&
            input[a + 1] == input[b + 1] &&
            input[a + 2] == input[b + 2] &&
            input[a + 3] == input[b + 3]

    private fun addLengthChecked(base: Int, extra: Int, maxOutputBytes: Int): Int {
        val sum = base.toLong() + extra.toLong()
        require(sum <= maxOutputBytes.toLong()) { "LZ4 length exceeds cap" }
        return sum.toInt()
    }
}
