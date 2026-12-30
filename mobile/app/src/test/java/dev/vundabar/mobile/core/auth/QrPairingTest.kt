package dev.vundabar.mobile.core.auth

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class QrPairingTest {

    @Test
    fun buildAndParseRoundTripWithServerAndPairId() {
        val uri = QrPairingCodec.buildUri(
            serverUrl = "https://media.example.com/vundabar/",
            pairId = "pair_123-abc",
            userCode = "ab-c 7d9",
        )
        assertTrue(uri.startsWith("vundabar-qr://pair?v=1&"))
        assertTrue(uri.contains("id=pair_123-abc"))
        assertTrue(uri.contains("code=ABC7D9"))

        val parsed = QrPairingCodec.parse(uri)
        assertNotNull(parsed)
        assertEquals("https://media.example.com/vundabar", parsed?.serverUrl)
        assertEquals("pair_123-abc", parsed?.pairId)
        assertEquals("ABC7D9", parsed?.userCode)
    }

    @Test
    fun parseNormalizesPlainSixCharCode() {
        val parsed = QrPairingCodec.parse("  ab-c 123 ")
        assertNotNull(parsed)
        assertNull(parsed?.serverUrl)
        assertNull(parsed?.pairId)
        assertEquals("ABC123", parsed?.userCode)
    }

    @Test
    fun parseSupportsUriWithoutServerOrPairId() {
        val parsed = QrPairingCodec.parse("vundabar-qr://pair?v=1&code=k9m-2pq")
        assertNotNull(parsed)
        assertNull(parsed?.serverUrl)
        assertNull(parsed?.pairId)
        assertEquals("K9M2PQ", parsed?.userCode)
    }

    @Test
    fun parseRejectsInvalidInputs() {
        assertNull(QrPairingCodec.parse(""))
        assertNull(QrPairingCodec.parse("   "))
        assertNull(QrPairingCodec.parse("ABC12"))
        assertNull(QrPairingCodec.parse("ABC1234"))
        assertNull(QrPairingCodec.parse("ABC_12"))
        assertNull(QrPairingCodec.parse("https://media.example.com/pair?v=1&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://other?v=1&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair/extra?v=1&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=2&code=ABC123"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=1"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=1&code=BAD!@#"))
        assertNull(QrPairingCodec.parse("vundabar-qr://pair?v=1&server=ftp://bad.host&code=ABC123"))
    }

    @Test
    fun formatCodeDisplayInsertsSpaceInMiddle() {
        assertEquals("ABC DEF", QrPairingCodec.formatCodeDisplay("ABCDEF"))
        assertEquals("ABC 7D9", QrPairingCodec.formatCodeDisplay("ab-c 7d9"))
        assertEquals("AB12", QrPairingCodec.formatCodeDisplay("ab-12"))
    }

    @Test
    fun isSameServerOriginMatchesMainOrSecondary() {
        val creds = ServerCredentials(
            baseUrl = "http://192.168.1.10:8097",
            secondaryBaseUrl = "https://media.example.com",
        )
        assertTrue(QrPairingCodec.isSameServerOrigin("http://192.168.1.10:8097/", creds))
        assertTrue(QrPairingCodec.isSameServerOrigin("https://media.example.com/", creds))
        assertFalse(QrPairingCodec.isSameServerOrigin("https://other.example.com", creds))
        assertFalse(QrPairingCodec.isSameServerOrigin("http://192.168.1.10:8098", creds))
        assertFalse(QrPairingCodec.isSameServerOrigin("not a url", creds))
    }
}
